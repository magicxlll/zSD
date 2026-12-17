mod agy_cli;
mod credentials;
mod eink_ble;
#[cfg(target_os = "windows")]
mod eink_ble_win;
mod eink_bridge;
mod eink_renderer;
mod host_sync;
mod mcp;
mod models;
mod orca;
mod ota;
mod session_analytics;
mod statusline;
mod telemetry;
mod tls_certs;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, State};

use crate::agy_cli::{
    configure_hidden_command, extract_google_auth_url, find_agy_binary, get_agy_version,
    open_url_in_browser, run_agy_usage,
};
use crate::credentials::{
    app_data_dir, capture_credential_into_vault, capture_current_login_into_vault,
    claude_cli_dir, detect_native_login_status, gemini_cli_dir, is_valid_account_color,
    load_vault, now_ms, pick_newly_logged_in_credential, read_file_agy_credential,
    read_native_agy_credential, reorder_vault_accounts, save_vault, write_native_agy_credential,
};
use crate::eink_bridge::{
    EinkBridgeFramePayload, EinkBridgeReceipt, EinkBridgeServer, FrameProvider, ReceiptHandler,
};
use crate::eink_renderer::{render_zsd_eink_frame, EinkRenderedFrame};
use crate::host_sync::{
    detect_local_ipv4_hints, fetch_remote_host_snapshot, generate_pairing_token,
    spawn_host_server_supervisor, HostServerState,
};
use crate::mcp::{check_zsd_mcp_status, install_zsd_mcp_servers};
use crate::models::{
    AccountSummary, AppSettings, DashboardState, EinkPreviewPayload, EinkScanResult,
    EinkSyncStatus, McpIntegrationStatus, OrcaAccountStatus, OrcaEnvInfo, OrcaLiveAgent,
    OrcaSearchHit, OtaUpdateInfo, QuotaSnapshot, RemoteHostSnapshot, SignInFlowState,
    TelemetrySummary, VaultFileData,
};
use crate::orca::{
    create_orca_agy_tab_in_env, exit_running_agy_in_orca_terminal, fetch_orca_account_status,
    fetch_orca_environments, fetch_orca_live_agents, find_active_antigravity_terminal_in_env,
    find_active_antigravity_terminal_smart, find_google_auth_url_in_text, focus_orca_tab_in_env,
    read_orca_terminal_text_in_env, search_orca_sessions, select_orca_antigravity_account,
    send_to_orca_terminal_in_env, send_to_orca_terminal_separate_in_env, OrcaTabAuthSession,
};
use crate::ota::{check_latest_ota, download_and_launch_ota};
use crate::session_analytics::{analyze_session_by_id, SessionAnalyticsReport};
use crate::statusline::{
    is_orca_statusline_active, set_orca_statusline, sync_and_migrate_statusline_if_active,
    write_statusline_cache,
};
use crate::telemetry::TelemetryScanner;

struct ActiveSignInProcess {
    child: Child,
    previous_credential: Option<String>,
    previous_selected_id: Option<String>,
    pre_file_fp: Option<String>,
    pre_os_fp: Option<String>,
    recent_output: Arc<Mutex<Vec<String>>>,
}

struct SharedInner {
    vault: VaultFileData,
    settings: AppSettings,
    telemetry: TelemetrySummary,
    scanner: TelemetryScanner,
    agy_version: Option<String>,
    orca_detected: bool,
    orca_status: OrcaAccountStatus,
    orca_environments: Vec<OrcaEnvInfo>,
    orca_live_agents: Vec<OrcaLiveAgent>,
    local_ips: Vec<String>,
    remote_host: RemoteHostSnapshot,
    mcp_status: McpIntegrationStatus,
    ota_info: OtaUpdateInfo,
    host_server: HostServerState,
    refreshing: bool,
    last_sync_ms: i64,
    sign_in_state: SignInFlowState,
    sign_in_proc: Option<ActiveSignInProcess>,
    pending_orca_pre_fp: Option<(Option<String>, Option<String>)>,
    rate_limit_backoff: HashMap<String, (i64, u32)>,
    eink_status: EinkSyncStatus,
    last_eink_push_at: Option<Instant>,
    eink_bridge: Option<EinkBridgeServer>,
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Mutex<SharedInner>>,
    probe_lock: Arc<Mutex<()>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsPatch {
    pub tone: Option<String>,
    pub pinned: Option<bool>,
    pub compact_mode: Option<bool>,
    pub grid_view: Option<bool>,
    pub auto_refresh_on_turn: Option<bool>,
    pub inactive_sync_minutes: Option<u64>,
    pub orca_statusline_enabled: Option<bool>,
    pub font_scale: Option<f64>,
    pub session_step_limit: Option<u64>,
    pub sync_orca_on_switch: Option<bool>,
    pub policy_safe_mode: Option<bool>,
    pub host_server_enabled: Option<bool>,
    pub host_server_port: Option<u16>,
    pub remote_host_name: Option<String>,
    pub remote_host_url: Option<String>,
    pub remote_host_token: Option<String>,
    pub remote_orca_env: Option<String>,
    pub eink_enabled: Option<bool>,
    pub eink_device_id: Option<String>,
    pub eink_device_name: Option<String>,
    pub eink_auto_sync_minutes: Option<u64>,
    pub eink_warn_pct: Option<u8>,
    pub eink_flip_180: Option<bool>,
    pub eink_use_flash_slot: Option<bool>,
    pub eink_footer_text: Option<String>,
    pub eink_layout: Option<String>,
    pub custom_ca_cert_path: Option<String>,
}

fn pin_active_account_first(vault: &mut VaultFileData) {
    if let Some(active_id) = vault.selected_account_id.as_deref() {
        if let Some(pos) = vault.accounts.iter().position(|a| a.id == active_id) {
            if pos > 0 {
                let active_acc = vault.accounts.remove(pos);
                vault.accounts.insert(0, active_acc);
            }
        }
    }
}

fn load_settings() -> AppSettings {
    let Ok(dir) = app_data_dir() else {
        let mut d = AppSettings::default();
        d.host_server_token = generate_pairing_token();
        return d;
    };
    let path = dir.join("settings.json");
    let mut settings = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AppSettings>(&raw).ok())
        .unwrap_or_default();
    let mut dirty = false;
    sync_and_migrate_statusline_if_active();
    settings.orca_statusline_enabled = is_orca_statusline_active();
    if settings.remote_host_name.trim().is_empty() || settings.remote_host_name.trim() == "Mac M4" {
        settings.remote_host_name = "Host".to_string();
        dirty = true;
    }
    if settings.inactive_sync_minutes > 0 && settings.inactive_sync_minutes < 30 {
        // Migrate aggressive 5-15m multi-account background cycling to safe Active-only mode (0)
        settings.inactive_sync_minutes = 0;
        dirty = true;
    }
    if settings.policy_safe_mode && settings.inactive_sync_minutes > 0 {
        settings.inactive_sync_minutes = 0;
        dirty = true;
    }
    if settings.host_server_token.trim().is_empty() {
        settings.host_server_token = generate_pairing_token();
        dirty = true;
    }
    if dirty {
        save_settings(&settings);
    }
    settings
}

fn is_quota_auth_error(snap: &Option<QuotaSnapshot>) -> bool {
    let Some(s) = snap.as_ref() else {
        return false;
    };
    if s.status != "error" {
        return false;
    }
    let err = s.error.as_deref().unwrap_or("").to_lowercase();
    if tls_certs::is_tls_cert_error(&err) {
        return false;
    }
    if err.contains("eligibility check failed") || err.contains("not eligible") {
        return false;
    }
    err.contains("authentication")
        || err.contains("not signed in")
        || err.contains("invalid_grant")
        || err.contains("revoked")
        || err.contains("oauth")
        || err.contains("hết hạn xác thực")
        || err.contains("token trong vault")
}

fn is_quota_eligibility_error(snap: &Option<QuotaSnapshot>) -> bool {
    let Some(s) = snap.as_ref() else {
        return false;
    };
    if s.status != "error" {
        return false;
    }
    let err = s.error.as_deref().unwrap_or("").to_lowercase();
    err.contains("eligibility check failed") || err.contains("not eligible")
}

fn is_quota_rate_limit_error(snap: &Option<QuotaSnapshot>) -> bool {
    let Some(s) = snap.as_ref() else {
        return false;
    };
    if s.status != "error" {
        return false;
    }
    let err = s.error.as_deref().unwrap_or("").to_lowercase();
    err.contains("429")
        || err.contains("rate_limit")
        || err.contains("rate limit")
        || err.contains("resource_exhausted")
        || err.contains("too many requests")
}

fn backoff_remaining_ms(backoff: &HashMap<String, (i64, u32)>, account_id: &str, now: i64) -> i64 {
    backoff
        .get(account_id)
        .map(|(until, _)| (until - now).max(0))
        .unwrap_or(0)
}

fn normalize_quota_snapshot(mut snap: QuotaSnapshot) -> QuotaSnapshot {
    if is_quota_auth_error(&Some(snap.clone())) {
        snap.error = Some(
            "Không đọc được /usage (phiên tạm hết hạn hoặc timeout). Token trong Vault vẫn được giữ an toàn — nhấn ↻ để thử lại hoặc Xác thực lại nếu bị thu hồi."
                .to_string(),
        );
    }
    snap
}

fn show_main_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let _ = app.show();
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn save_settings(settings: &AppSettings) {
    let Ok(dir) = app_data_dir() else {
        return;
    };
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(dir.join("settings.json"), format!("{json}\n"));
    }
}

fn detect_orca_installed() -> bool {
    if std::env::var("ORCA_APP_VERSION").is_ok() {
        return true;
    }
    if let Some(cfg) = dirs::config_dir() {
        if cfg.join("orca").exists() {
            return true;
        }
    }
    #[cfg(target_os = "macos")]
    {
        if std::path::Path::new("/Applications/Orca.app").exists() {
            return true;
        }
    }
    false
}

fn build_dashboard_state(inner: &SharedInner) -> DashboardState {
    let native_login = detect_native_login_status(&inner.vault);
    let active_id = inner.vault.selected_account_id.clone().or_else(|| {
        native_login
            .saved_account_id
            .clone()
            .or_else(|| inner.vault.accounts.first().map(|a| a.id.clone()))
    });

    let accounts = inner
        .vault
        .accounts
        .iter()
        .map(|a| AccountSummary {
            id: a.id.clone(),
            email: a.email.clone(),
            label: a.label.clone(),
            auth_method: a.auth_method.clone(),
            color: a.color.clone(),
            is_active: active_id.as_deref() == Some(a.id.as_str()),
            created_at_ms: a.created_at_ms,
            updated_at_ms: a.updated_at_ms,
            last_quota: a.last_quota.clone(),
        })
        .collect();

    let state = DashboardState {
        accounts,
        active_account_id: active_id,
        native_login,
        telemetry: inner.telemetry.clone(),
        settings: inner.settings.clone(),
        agy_version: inner.agy_version.clone(),
        orca_detected: inner.orca_detected,
        orca_status: inner.orca_status.clone(),
        orca_environments: inner.orca_environments.clone(),
        orca_live_agents: inner.orca_live_agents.clone(),
        local_ips: inner.local_ips.clone(),
        remote_host: inner.remote_host.clone(),
        mcp_status: inner.mcp_status.clone(),
        ota_info: inner.ota_info.clone(),
        eink_status: inner.eink_status.clone(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        refreshing: inner.refreshing,
        last_sync_ms: inner.last_sync_ms,
    };
    write_statusline_cache(&state);
    state
}

fn build_active_eink_frame(inner: &SharedInner) -> EinkRenderedFrame {
    let ds = build_dashboard_state(inner);
    let active_acc = ds
        .accounts
        .iter()
        .find(|a| a.is_active)
        .or_else(|| ds.accounts.first());
    render_zsd_eink_frame(
        active_acc,
        &ds.accounts,
        &ds.telemetry,
        &ds.settings,
        inner.eink_status.last_batt_mv,
    )
}

async fn execute_eink_push(app: &AppHandle, state: &AppState) -> Result<DashboardState, String> {
    let (dev_id, dev_name, use_slot, frame) = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        if guard.eink_status.busy {
            return Err("Đang truyền dữ liệu lên màn E-Ink, vui lòng đợi xong.".to_string());
        }
        let dev_id = guard.settings.eink_device_id.trim().to_string();
        let dev_name = guard.settings.eink_device_name.trim().to_string();
        if dev_id.is_empty() && dev_name.is_empty() {
            return Err("Chưa chọn thiết bị E-Ink. Vào Cài đặt → Màn hình E-Ink Bluetooth để quét DIY-2_13C.".to_string());
        }
        let use_slot = guard.settings.eink_use_flash_slot;
        let frame = build_active_eink_frame(&guard);
        guard.eink_status.busy = true;
        guard.eink_status.last_error = None;
        (dev_id, dev_name, use_slot, frame)
    };
    emit_state(app, state);

    let push_res = eink_ble::push_frame_to_eink(
        &dev_id,
        &dev_name,
        &frame.bw_plane,
        &frame.red_plane,
        use_slot,
    )
    .await;

    let out_state = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.eink_status.busy = false;
        match &push_res {
            Ok(receipt) => {
                guard.eink_status.last_push_ms = now_ms();
                guard.eink_status.last_device_name = Some(receipt.device_name.clone());
                if receipt.fw.is_some() {
                    guard.eink_status.last_fw = receipt.fw.clone();
                }
                guard.eink_status.last_mtu = Some(receipt.mtu);
                if receipt.batt_mv.is_some() {
                    guard.eink_status.last_batt_mv = receipt.batt_mv;
                }
                if receipt.temp_c.is_some() {
                    guard.eink_status.last_temp_c = receipt.temp_c;
                }
                guard.eink_status.last_duration_ms = Some(receipt.duration_ms);
                guard.eink_status.last_signature = frame.signature;
                guard.eink_status.last_error = None;
                guard.last_eink_push_at = Some(Instant::now());
            }
            Err(err) => {
                guard.eink_status.last_error = Some(err.clone());
            }
        }
        build_dashboard_state(&guard)
    };
    emit_state(app, state);

    push_res.map(|_| out_state)
}

fn format_tray_tooltip(telemetry: &TelemetrySummary) -> String {
    let busy: Vec<&crate::models::SessionStat> = telemetry
        .recent_sessions
        .iter()
        .filter(|s| s.is_busy)
        .collect();
    let pool: Vec<&crate::models::SessionStat> = if busy.is_empty() {
        telemetry.recent_sessions.iter().take(4).collect()
    } else {
        busy
    };
    let new_n = pool
        .iter()
        .filter(|s| s.recommended_action == "new_session")
        .count();
    let cmp_n = pool
        .iter()
        .filter(|s| s.recommended_action == "compact")
        .count();
    let mut parts = Vec::new();
    if new_n > 0 {
        parts.push(format!("{new_n} phiên nên đổi"));
    }
    if cmp_n > 0 {
        parts.push(format!("{cmp_n} phiên nên /compact"));
    }
    if parts.is_empty() {
        "zSD — Antigravity & Claude Code Monitor".to_string()
    } else {
        format!("zSD — {}", parts.join(" · "))
    }
}

fn emit_state(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.inner.lock() {
        let payload = build_dashboard_state(&guard);
        let tip = format_tray_tooltip(&guard.telemetry);
        let _ = app.emit("zsd://state", payload);
        if let Some(tray) = app.tray_by_id("main-tray") {
            let _ = tray.set_tooltip(Some(tip));
        }
    }
}

fn emit_sign_in_state(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.inner.lock() {
        let _ = app.emit("zsd://signin", guard.sign_in_state.clone());
    }
}

fn apply_window_mode(app: &AppHandle, settings: &AppSettings, force_resize: bool) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_always_on_top(settings.pinned);
        let _ = win.set_visible_on_all_workspaces(settings.pinned);
        if force_resize {
            let (w, h) = if settings.compact_mode {
                (360.0, 300.0)
            } else {
                let saved_w = settings.window_width.unwrap_or(436.0).clamp(320.0, 1400.0);
                let saved_h = settings.window_height.unwrap_or(580.0).clamp(360.0, 1000.0);
                (saved_w, saved_h)
            };
            let _ = win.set_size(LogicalSize::new(w, h));
        }
    }
}

fn run_refresh_sync(app: &AppHandle, state: &AppState, scope: &str) -> Result<DashboardState, String> {
    let _probe_guard = state
        .probe_lock
        .lock()
        .map_err(|_| "Probe mutex poisoned".to_string())?;

    {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.refreshing = true;
        guard.telemetry = guard.scanner.scan();
        guard.host_server.update_telemetry(guard.telemetry.clone());
    }
    emit_state(app, state);

    let (target_ids, active_id_opt, pace_ms, custom_ca_opt) = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        // Auto-sync any active native login into vault if it's already a tracked account
        if let Ok(Some(native)) = read_native_agy_credential() {
            if let Some(acc) = guard.vault.accounts.iter_mut().find(|a| {
                a.fingerprint == native.fingerprint
                    || (!a.email.is_empty() && native.email.as_deref() == Some(a.email.as_str()))
            }) {
                acc.credentials_json = native.contents;
                acc.fingerprint = native.fingerprint;
                let id = acc.id.clone();
                if guard.vault.selected_account_id.is_none() {
                    guard.vault.selected_account_id = Some(id);
                }
            }
        }

        let active_id = guard
            .vault
            .selected_account_id
            .clone()
            .or_else(|| guard.vault.accounts.first().map(|a| a.id.clone()));

        let now = now_ms();
        let ids: Vec<String> = match scope {
            "all" => guard
                .vault
                .accounts
                .iter()
                .filter(|a| {
                    !is_quota_auth_error(&a.last_quota)
                        && !is_quota_eligibility_error(&a.last_quota)
                        && backoff_remaining_ms(&guard.rate_limit_backoff, &a.id, now) == 0
                })
                .map(|a| a.id.clone())
                .collect(),
            "active" => active_id
                .iter()
                .filter(|aid| {
                    let blocked = guard.vault.accounts.iter().find(|a| &a.id == *aid).is_some_and(|a| {
                        is_quota_auth_error(&a.last_quota)
                            || is_quota_eligibility_error(&a.last_quota)
                    }) || backoff_remaining_ms(&guard.rate_limit_backoff, aid, now) > 0;
                    !blocked
                })
                .cloned()
                .collect(),
            specific => guard
                .vault
                .accounts
                .iter()
                .filter(|a| a.id == specific)
                .map(|a| a.id.clone())
                .collect(),
        };
        let pace = if guard.settings.policy_safe_mode {
            3000u64
        } else {
            1400u64
        };
        let custom_ca = {
            let trimmed = guard.settings.custom_ca_cert_path.trim();
            if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
        };
        (ids, active_id, pace, custom_ca)
    };

    // If no saved accounts yet, probe native agy directly without touching vault
    if target_ids.is_empty() {
        let has_vault_accounts = state
            .inner
            .lock()
            .map(|g| !g.vault.accounts.is_empty())
            .unwrap_or(false);
        if !has_vault_accounts {
            let snap = normalize_quota_snapshot(run_agy_usage(custom_ca_opt.as_deref()));
            let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
            if snap.status == "ok" {
                let _ = capture_current_login_into_vault(&mut guard.vault, None);
                if let Some(acc) = guard.vault.accounts.first_mut() {
                    acc.last_quota = Some(snap);
                }
                let _ = save_vault(&guard.vault);
            }
        }
        let next_orca = fetch_orca_account_status();
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.orca_status = next_orca;
        guard.refreshing = false;
        guard.last_sync_ms = now_ms();
        let out = build_dashboard_state(&guard);
        let _ = app.emit("zsd://state", out.clone());
        return Ok(out);
    }

    let original_native = read_native_agy_credential().ok().flatten().map(|c| c.contents);
    let active_creds = active_id_opt.as_ref().and_then(|aid| {
        state
            .inner
            .lock()
            .ok()
            .and_then(|g| g.vault.accounts.iter().find(|a| &a.id == aid).map(|a| a.credentials_json.clone()))
    });

    // Probe active account first if included, then inactive ones sequentially, then always restore active.
    let mut ordered_ids = Vec::new();
    if let Some(aid) = &active_id_opt {
        if target_ids.contains(aid) {
            ordered_ids.push(aid.clone());
        }
    }
    for id in &target_ids {
        if !ordered_ids.contains(id) {
            ordered_ids.push(id.clone());
        }
    }

    let total_targets = ordered_ids.len();
    let mut did_swap_away = false;
    let mut consecutive_auth_errors = 0usize;
    for (idx, id) in ordered_ids.into_iter().enumerate() {
        if idx > 0 {
            // Pace sequential multi-account probes so OAuth endpoints & keyring aren't hammered
            std::thread::sleep(Duration::from_millis(pace_ms));
            if total_targets > 2 && consecutive_auth_errors >= 2 {
                break;
            }
        }
        let is_active = active_id_opt.as_deref() == Some(id.as_str());
        let creds_opt = state
            .inner
            .lock()
            .ok()
            .and_then(|g| g.vault.accounts.iter().find(|a| a.id == id).map(|a| a.credentials_json.clone()));

        if let Some(creds) = creds_opt {
            if !is_active || original_native.as_deref() != Some(creds.as_str()) {
                match write_native_agy_credential(&creds) {
                    Ok(()) => {
                        if !is_active {
                            did_swap_away = true;
                        }
                    }
                    Err(_) => {
                        continue;
                    }
                }
            }
            let snap = normalize_quota_snapshot(run_agy_usage(custom_ca_opt.as_deref()));
            let is_rate_limited = is_quota_rate_limit_error(&Some(snap.clone()));
            if is_quota_auth_error(&Some(snap.clone())) {
                consecutive_auth_errors += 1;
            } else {
                consecutive_auth_errors = 0;
            }
            let is_ok = snap.status == "ok";
            if let Ok(mut guard) = state.inner.lock() {
                if is_ok {
                    guard.rate_limit_backoff.remove(&id);
                } else if is_rate_limited {
                    let prev_strikes = guard
                        .rate_limit_backoff
                        .get(&id)
                        .map(|(_, s)| *s)
                        .unwrap_or(0);
                    let strikes = prev_strikes.saturating_add(1);
                    let cooldown_mins: i64 = match strikes {
                        1 => 5,
                        2 => 15,
                        _ => 30,
                    };
                    guard
                        .rate_limit_backoff
                        .insert(id.clone(), (now_ms() + cooldown_mins * 60_000, strikes));
                }
                if let Some(acc) = guard.vault.accounts.iter_mut().find(|a| a.id == id) {
                    acc.last_quota = Some(snap);
                    acc.updated_at_ms = now_ms();
                    // Never overwrite a saved immutable vault credential on error/timeout
                    if is_ok {
                        if let Ok(Some(updated_native)) = read_native_agy_credential() {
                            if updated_native.fingerprint == acc.fingerprint
                                || (!acc.email.is_empty()
                                    && updated_native.email.as_deref() == Some(acc.email.as_str()))
                            {
                                acc.credentials_json = updated_native.contents;
                            }
                        }
                    }
                }
            }
        }
    }

    if did_swap_away {
        if let Some(restore) = active_creds.or(original_native) {
            let _ = write_native_agy_credential(&restore);
        }
    }

    let next_orca = fetch_orca_account_status();
    let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
    pin_active_account_first(&mut guard.vault);
    let _ = save_vault(&guard.vault);
    guard.orca_status = next_orca;
    if guard.orca_status.connected {
        guard.orca_detected = true;
    }
    guard.refreshing = false;
    guard.last_sync_ms = now_ms();
    let out = build_dashboard_state(&guard);
    drop(guard);
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn get_dashboard_state(state: State<'_, AppState>) -> Result<DashboardState, String> {
    let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
    guard.telemetry = guard.scanner.scan();
    Ok(build_dashboard_state(&guard))
}

#[tauri::command]
async fn capture_current_account(
    app: AppHandle,
    state: State<'_, AppState>,
    label: Option<String>,
) -> Result<DashboardState, String> {
    let account_id = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let acc = capture_current_login_into_vault(&mut guard.vault, label)?;
        pin_active_account_first(&mut guard.vault);
        save_vault(&guard.vault)?;
        acc.id
    };
    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run_refresh_sync(&app_clone, &state_clone, &account_id))
        .await
        .map_err(|e| format!("Refresh task failed: {e}"))?
}

#[tauri::command]
async fn switch_account(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<DashboardState, String> {
    let (email, sync_orca, orca_known, already_auth_expired) = {
        let _probe = state
            .probe_lock
            .lock()
            .map_err(|_| "Probe mutex poisoned".to_string())?;
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let (creds, email, auth_err) = guard
            .vault
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| {
                (
                    a.credentials_json.clone(),
                    a.email.clone(),
                    is_quota_auth_error(&a.last_quota),
                )
            })
            .ok_or_else(|| "Account not found in vault".to_string())?;

        write_native_agy_credential(&creds)?;
        guard.vault.selected_account_id = Some(account_id.clone());
        pin_active_account_first(&mut guard.vault);
        save_vault(&guard.vault)?;
        let sync = guard.settings.sync_orca_on_switch;
        let known = guard
            .orca_status
            .known_antigravity_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&email));
        (email, sync, known, auth_err)
    };
    if sync_orca && orca_known && !email.is_empty() {
        let email_c = email.clone();
        if let Ok(Ok(updated_orca)) =
            tauri::async_runtime::spawn_blocking(move || select_orca_antigravity_account(&email_c))
                .await
        {
            if let Ok(mut guard) = state.inner.lock() {
                guard.orca_status = updated_orca;
            }
        }
    }
    if already_auth_expired {
        let out = {
            let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
            build_dashboard_state(&guard)
        };
        let _ = app.emit("zsd://state", out.clone());
        return Ok(out);
    }
    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run_refresh_sync(&app_clone, &state_clone, &account_id))
        .await
        .map_err(|e| format!("Switch refresh failed: {e}"))?
}

#[tauri::command]
async fn sync_account_to_orca(
    app: AppHandle,
    state: State<'_, AppState>,
    email: String,
) -> Result<DashboardState, String> {
    let email_trim = email.trim().to_string();
    if email_trim.is_empty() {
        return Err("Email không hợp lệ để đồng bộ với ORCA.".to_string());
    }
    let updated = tauri::async_runtime::spawn_blocking(move || {
        select_orca_antigravity_account(&email_trim)
    })
    .await
    .map_err(|e| format!("ORCA sync join failed: {e}"))??;

    let out = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.orca_status = updated;
        guard.orca_detected = true;
        build_dashboard_state(&guard)
    };
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn orca_quick_switch_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<DashboardState, String> {
    let (email, creds, known, preferred_env) = {
        let _probe = state
            .probe_lock
            .lock()
            .map_err(|_| "Probe mutex poisoned".to_string())?;
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let (creds, email) = guard
            .vault
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| (a.credentials_json.clone(), a.email.clone()))
            .ok_or_else(|| "Account not found in vault".to_string())?;

        write_native_agy_credential(&creds)?;
        guard.vault.selected_account_id = Some(account_id.clone());
        pin_active_account_first(&mut guard.vault);
        save_vault(&guard.vault)?;
        let known = guard
            .orca_status
            .known_antigravity_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&email));
        (email, creds, known, guard.settings.remote_orca_env.clone())
    };

    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = write_native_agy_credential(&creds);
        let cmd = "agy --continue --dangerously-skip-permissions";
        match find_active_antigravity_terminal_smart(Some(preferred_env.as_str())) {
            Ok((env_sel, term)) => {
                if known && !email.is_empty() && env_sel.is_none() {
                    let _ = select_orca_antigravity_account(&email);
                }
                let _ = focus_orca_tab_in_env(env_sel.as_deref(), &term.handle);
                let _ = exit_running_agy_in_orca_terminal(env_sel.as_deref(), &term.handle);
                send_to_orca_terminal_separate_in_env(env_sel.as_deref(), &term.handle, cmd)?;
            }
            Err(_) => {
                let env_opt = if preferred_env.trim().is_empty() {
                    None
                } else {
                    Some(preferred_env.as_str())
                };
                if known && !email.is_empty() && env_opt.is_none() {
                    let _ = select_orca_antigravity_account(&email);
                }
                create_orca_agy_tab_in_env(env_opt, cmd, Some("agy"))
                    .or_else(|_| create_orca_agy_tab_in_env(None, cmd, Some("agy")))?;
            }
        }
        run_refresh_sync(&app_clone, &state_clone, &account_id)
    })
    .await
    .map_err(|e| format!("ORCA quick switch task failed: {e}"))?
}

#[tauri::command]
async fn orca_open_new_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<DashboardState, String> {
    let (email, label, creds, known, preferred_env) = {
        let _probe = state
            .probe_lock
            .lock()
            .map_err(|_| "Probe mutex poisoned".to_string())?;
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let (creds, email, label) = guard
            .vault
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| (a.credentials_json.clone(), a.email.clone(), a.label.clone()))
            .ok_or_else(|| "Account not found in vault".to_string())?;

        write_native_agy_credential(&creds)?;
        guard.vault.selected_account_id = Some(account_id.clone());
        pin_active_account_first(&mut guard.vault);
        save_vault(&guard.vault)?;
        let known = guard
            .orca_status
            .known_antigravity_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&email));
        (email, label, creds, known, guard.settings.remote_orca_env.clone())
    };

    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = write_native_agy_credential(&creds);
        let env_opt = if preferred_env.trim().is_empty() {
            None
        } else {
            Some(preferred_env.as_str())
        };
        if known && !email.is_empty() && env_opt.is_none() {
            let _ = select_orca_antigravity_account(&email);
        }
        let cmd = "agy --dangerously-skip-permissions";
        create_orca_agy_tab_in_env(None, cmd, Some(label.as_str()))
            .or_else(|e| {
                if env_opt.is_some() {
                    create_orca_agy_tab_in_env(env_opt, cmd, Some(label.as_str()))
                } else {
                    Err(e)
                }
            })?;
        run_refresh_sync(&app_clone, &state_clone, &account_id)
    })
    .await
    .map_err(|e| format!("ORCA new tab task failed: {e}"))?
}

#[tauri::command]
async fn orca_tab_logout_auth(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<OrcaTabAuthSession, String> {
    let (email, known, preferred_env) = {
        let pre_file_fp = read_file_agy_credential()
            .ok()
            .flatten()
            .map(|c| c.fingerprint);
        let pre_os_fp = read_native_agy_credential()
            .ok()
            .flatten()
            .map(|c| c.fingerprint);
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.pending_orca_pre_fp = Some((pre_file_fp, pre_os_fp));
        let email = guard
            .vault
            .accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.email.clone())
            .ok_or_else(|| "Account not found in vault".to_string())?;
        let known = guard
            .orca_status
            .known_antigravity_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&email));
        (email, known, guard.settings.remote_orca_env.clone())
    };

    tauri::async_runtime::spawn_blocking(move || {
        let (env_sel, term) = find_active_antigravity_terminal_smart(Some(preferred_env.as_str()))?;
        if known && !email.is_empty() && env_sel.is_none() {
            let _ = select_orca_antigravity_account(&email);
        }
        let _ = focus_orca_tab_in_env(env_sel.as_deref(), &term.handle);
        send_to_orca_terminal_in_env(env_sel.as_deref(), &term.handle, "/logout", true)?;

        let mut found_url: Option<String> = None;
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(450));
            if let Ok(txt) = read_orca_terminal_text_in_env(env_sel.as_deref(), &term.handle) {
                if let Some(url) = find_google_auth_url_in_text(&txt) {
                    let _ = open_url_in_browser(&url);
                    found_url = Some(url);
                    break;
                }
            }
        }

        let message = if found_url.is_some() {
            format!(
                "Đã gửi /logout lên tab '{}' và mở trang Google Auth cho {}. Hoàn tất đăng nhập trên trình duyệt hoặc dán mã xác thực vào đây.",
                term.title, email
            )
        } else {
            format!(
                "Đã gửi /logout lên tab '{}'. Nếu tab hiện liên kết hoặc yêu cầu mã xác thực, hoàn tất trên trình duyệt rồi dán mã/URL vào đây.",
                term.title
            )
        };

        Ok(OrcaTabAuthSession {
            terminal_handle: term.handle,
            terminal_title: term.title,
            orca_env: env_sel,
            email,
            auth_url: found_url,
            message,
        })
    })
    .await
    .map_err(|e| format!("ORCA logout auth task failed: {e}"))?
}

#[tauri::command]
async fn orca_tab_submit_code(
    app: AppHandle,
    state: State<'_, AppState>,
    terminal_handle: String,
    orca_env: Option<String>,
    code_or_url: String,
) -> Result<DashboardState, String> {
    let cleaned = code_or_url
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("");
    if cleaned.is_empty() {
        return Err("Vui lòng dán mã xác thực hoặc URL callback.".to_string());
    }
    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (pre_file_fp, pre_os_fp) = state_clone
            .inner
            .lock()
            .ok()
            .and_then(|mut g| g.pending_orca_pre_fp.take())
            .unwrap_or((None, None));

        send_to_orca_terminal_separate_in_env(orca_env.as_deref(), &terminal_handle, &cleaned)?;

        let mut picked = None;
        for attempt in 0..6 {
            std::thread::sleep(Duration::from_millis(if attempt == 0 { 1200 } else { 500 }));
            let file_cred = read_file_agy_credential().ok().flatten();
            let os_cred = read_native_agy_credential().ok().flatten();
            let changed_file = file_cred
                .as_ref()
                .map(|c| pre_file_fp.as_deref() != Some(c.fingerprint.as_str()))
                .unwrap_or(false);
            let changed_os = os_cred
                .as_ref()
                .map(|c| pre_os_fp.as_deref() != Some(c.fingerprint.as_str()))
                .unwrap_or(false);
            if changed_file || changed_os || attempt == 5 {
                picked = pick_newly_logged_in_credential(
                    file_cred,
                    os_cred,
                    pre_file_fp.as_deref(),
                    pre_os_fp.as_deref(),
                );
                if picked.is_some() {
                    break;
                }
            }
        }

        let chosen_cred = picked.ok_or_else(|| {
            "Không đọc được token mới sau khi gửi mã xác thực lên tab ORCA.".to_string()
        })?;
        let _ = write_native_agy_credential(&chosen_cred.contents);

        let account_id = {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            let acc = capture_credential_into_vault(&mut guard.vault, chosen_cred, None);
            pin_active_account_first(&mut guard.vault);
            save_vault(&guard.vault)?;
            acc.id
        };
        run_refresh_sync(&app_clone, &state_clone, &account_id)
    })
    .await
    .map_err(|e| format!("ORCA submit code failed: {e}"))?
}

#[tauri::command]
async fn rename_account(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
    label: String,
    color: Option<String>,
) -> Result<DashboardState, String> {
    let trimmed = label.trim().to_string();
    if trimmed.is_empty() {
        return Err("Tên gợi nhớ không được để trống.".to_string());
    }
    let out = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let acc = guard
            .vault
            .accounts
            .iter_mut()
            .find(|a| a.id == account_id)
            .ok_or_else(|| "Account not found".to_string())?;
        acc.label = trimmed;
        if let Some(c) = color {
            if is_valid_account_color(&c) {
                acc.color = c;
            }
        }
        acc.updated_at_ms = now_ms();
        save_vault(&guard.vault)?;
        build_dashboard_state(&guard)
    };
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn reorder_accounts(
    app: AppHandle,
    state: State<'_, AppState>,
    account_ids: Vec<String>,
) -> Result<DashboardState, String> {
    let out = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        reorder_vault_accounts(&mut guard.vault, &account_ids);
        pin_active_account_first(&mut guard.vault);
        save_vault(&guard.vault)?;
        build_dashboard_state(&guard)
    };
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn remove_account(
    app: AppHandle,
    state: State<'_, AppState>,
    account_id: String,
) -> Result<DashboardState, String> {
    let out = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let was_selected = guard.vault.selected_account_id.as_deref() == Some(account_id.as_str());
        guard.vault.accounts.retain(|a| a.id != account_id);
        if was_selected {
            let next_active = guard.vault.accounts.first().cloned();
            guard.vault.selected_account_id = next_active.as_ref().map(|a| a.id.clone());
            if let Some(next_acc) = next_active {
                let _ = write_native_agy_credential(&next_acc.credentials_json);
            }
        }
        save_vault(&guard.vault)?;
        build_dashboard_state(&guard)
    };
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn refresh_quota(
    app: AppHandle,
    state: State<'_, AppState>,
    scope: String,
) -> Result<DashboardState, String> {
    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || run_refresh_sync(&app_clone, &state_clone, &scope))
        .await
        .map_err(|e| format!("Refresh join failed: {e}"))?
}

#[tauri::command]
async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: AppSettingsPatch,
) -> Result<DashboardState, String> {
    let (out, next_settings, compact_toggled, should_fetch_remote) = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let prev_compact = guard.settings.compact_mode;
        let prev_remote_url = guard.settings.remote_host_url.clone();
        let prev_remote_tok = guard.settings.remote_host_token.clone();

        if let Some(tone) = patch.tone {
            if matches!(
                tone.as_str(),
                "technical" | "austere" | "utilitarian" | "luxury" | "eink" | "analytics"
            ) {
                guard.settings.tone = tone;
            }
        }
        if let Some(pinned) = patch.pinned {
            guard.settings.pinned = pinned;
        }
        if let Some(compact) = patch.compact_mode {
            guard.settings.compact_mode = compact;
        }
        if let Some(grid) = patch.grid_view {
            guard.settings.grid_view = grid;
        }
        if let Some(auto_turn) = patch.auto_refresh_on_turn {
            guard.settings.auto_refresh_on_turn = auto_turn;
        }
        if let Some(mins) = patch.inactive_sync_minutes {
            guard.settings.inactive_sync_minutes = if mins == 0 { 0 } else { mins.clamp(30, 120) };
        }
        if let Some(sl) = patch.orca_statusline_enabled {
            set_orca_statusline(sl)?;
            guard.settings.orca_statusline_enabled = sl;
        }
        if let Some(scale) = patch.font_scale {
            if scale.is_finite() {
                guard.settings.font_scale = scale.clamp(0.85, 1.60);
            }
        }
        if let Some(step_limit) = patch.session_step_limit {
            guard.settings.session_step_limit = step_limit.clamp(200, 5000);
        }
        if let Some(sync_orca) = patch.sync_orca_on_switch {
            guard.settings.sync_orca_on_switch = sync_orca;
        }
        if let Some(safe_mode) = patch.policy_safe_mode {
            guard.settings.policy_safe_mode = safe_mode;
        }
        if guard.settings.policy_safe_mode {
            guard.settings.inactive_sync_minutes = 0;
        }
        if let Some(host_en) = patch.host_server_enabled {
            guard.settings.host_server_enabled = host_en;
        }
        if let Some(port) = patch.host_server_port {
            if port >= 1024 {
                guard.settings.host_server_port = port;
            }
        }
        if let Some(r_name) = patch.remote_host_name {
            let trimmed = r_name.trim().to_string();
            if !trimmed.is_empty() {
                guard.settings.remote_host_name = trimmed;
            }
        }
        if let Some(r_url) = patch.remote_host_url {
            guard.settings.remote_host_url = r_url.trim().to_string();
        }
        if let Some(r_tok) = patch.remote_host_token {
            guard.settings.remote_host_token = r_tok.trim().to_string();
        }
        if let Some(r_env) = patch.remote_orca_env {
            guard.settings.remote_orca_env = r_env.trim().to_string();
        }
        if let Some(eink_en) = patch.eink_enabled {
            guard.settings.eink_enabled = eink_en;
        }
        if let Some(eink_id) = patch.eink_device_id {
            guard.settings.eink_device_id = eink_id.trim().to_string();
        }
        if let Some(eink_name) = patch.eink_device_name {
            guard.settings.eink_device_name = eink_name.trim().to_string();
        }
        if let Some(eink_mins) = patch.eink_auto_sync_minutes {
            guard.settings.eink_auto_sync_minutes = if eink_mins == 0 { 0 } else { eink_mins.clamp(10, 120) };
        }
        if let Some(eink_warn) = patch.eink_warn_pct {
            guard.settings.eink_warn_pct = eink_warn.clamp(5, 60);
        }
        if let Some(eink_flip) = patch.eink_flip_180 {
            guard.settings.eink_flip_180 = eink_flip;
        }
        if let Some(eink_slot) = patch.eink_use_flash_slot {
            guard.settings.eink_use_flash_slot = eink_slot;
        }
        if let Some(eink_ft) = patch.eink_footer_text {
            guard.settings.eink_footer_text = eink_ft.trim().chars().take(32).collect();
        }
        if let Some(layout) = patch.eink_layout {
            if matches!(layout.as_str(), "portrait_calendar" | "landscape_dashboard") {
                guard.settings.eink_layout = layout;
            }
        }
        if let Some(ca_path) = patch.custom_ca_cert_path {
            let trimmed = ca_path.trim().to_string();
            if !trimmed.is_empty() {
                tls_certs::parse_custom_ca_file(std::path::Path::new(&trimmed))?;
            }
            guard.settings.custom_ca_cert_path = trimmed;
            tls_certs::invalidate_ca_bundle_cache();
        }

        guard.host_server.update_config(
            guard.settings.host_server_enabled,
            guard.settings.host_server_port,
            guard.settings.host_server_token.clone(),
        );

        let remote_changed = prev_remote_url != guard.settings.remote_host_url
            || prev_remote_tok != guard.settings.remote_host_token;
        if guard.settings.remote_host_url.is_empty() {
            guard.remote_host = RemoteHostSnapshot::default();
        }

        save_settings(&guard.settings);
        let settings_copy = guard.settings.clone();
        (
            build_dashboard_state(&guard),
            settings_copy,
            prev_compact != guard.settings.compact_mode,
            remote_changed && !guard.settings.remote_host_url.is_empty(),
        )
    };
    apply_window_mode(&app, &next_settings, compact_toggled);
    let _ = app.emit("zsd://state", out.clone());

    if should_fetch_remote {
        let app_r = app.clone();
        let state_r = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let snap = fetch_remote_host_snapshot(
                &next_settings.remote_host_url,
                &next_settings.remote_host_token,
            );
            if let Ok(mut g) = state_r.inner.lock() {
                g.remote_host = snap;
            }
            emit_state(&app_r, &state_r);
        });
    }

    Ok(out)
}

#[tauri::command]
async fn toggle_pin(app: AppHandle, state: State<'_, AppState>) -> Result<DashboardState, String> {
    let (out, next_settings) = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.settings.pinned = !guard.settings.pinned;
        save_settings(&guard.settings);
        (build_dashboard_state(&guard), guard.settings.clone())
    };
    apply_window_mode(&app, &next_settings, false);
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn refresh_remote_host(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    let (url, token, orca_env) = {
        let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        (
            guard.settings.remote_host_url.clone(),
            guard.settings.remote_host_token.clone(),
            guard.settings.remote_orca_env.clone(),
        )
    };
    let state_c = state.inner().clone();
    let app_c = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = fetch_remote_host_snapshot(&url, &token);
        let envs = fetch_orca_environments();
        let env_opt = if orca_env.trim().is_empty() {
            None
        } else {
            Some(orca_env.as_str())
        };
        let agents = fetch_orca_live_agents(env_opt);
        let ips = detect_local_ipv4_hints();
        let out = {
            let mut guard = state_c.inner.lock().map_err(|_| "State poisoned".to_string())?;
            guard.remote_host = snap;
            guard.orca_environments = envs;
            guard.orca_live_agents = agents;
            guard.local_ips = ips;
            build_dashboard_state(&guard)
        };
        let _ = app_c.emit("zsd://state", out.clone());
        Ok(out)
    })
    .await
    .map_err(|e| format!("Remote refresh join failed: {e}"))?
}

#[tauri::command]
async fn regenerate_host_token(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    let out = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        guard.settings.host_server_token = generate_pairing_token();
        guard.host_server.update_config(
            guard.settings.host_server_enabled,
            guard.settings.host_server_port,
            guard.settings.host_server_token.clone(),
        );
        save_settings(&guard.settings);
        build_dashboard_state(&guard)
    };
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
}

#[tauri::command]
async fn resume_session_in_orca(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    source: String,
    mode: String,
    orca_env: Option<String>,
    terminal_handle: Option<String>,
) -> Result<String, String> {
    let sid = session_id.trim().to_string();
    if sid.is_empty() {
        return Err("Phiên này không có ID hợp lệ để mở lại.".to_string());
    }
    let is_safe_id = sid
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if !is_safe_id {
        return Err("Session ID chứa ký tự không hợp lệ.".to_string());
    }

    let default_env = state
        .inner
        .lock()
        .map(|g| g.settings.remote_orca_env.clone())
        .unwrap_or_default();

    let effective_env = orca_env
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            if default_env.trim().is_empty() {
                None
            } else {
                Some(default_env)
            }
        });

    let app_c = app.clone();
    let state_c = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let env_ref = effective_env.as_deref();
        let (handle, title) = if let Some(h) = terminal_handle.filter(|s| !s.trim().is_empty()) {
            (h, "ORCA Tab".to_string())
        } else {
            let term = find_active_antigravity_terminal_in_env(env_ref)?;
            (term.handle, term.title)
        };

        let _ = focus_orca_tab_in_env(env_ref, &handle);

        if mode == "slash" && source != "claude-code" {
            let cmd = format!("/resume {sid}");
            send_to_orca_terminal_in_env(env_ref, &handle, &cmd, true)?;
        } else {
            let _ = exit_running_agy_in_orca_terminal(env_ref, &handle);
            let launch_cmd = if source == "claude-code" {
                format!("claude --dangerously-skip-permissions --resume {sid}")
            } else {
                format!("agy --dangerously-skip-permissions --conversation {sid}")
            };
            send_to_orca_terminal_separate_in_env(env_ref, &handle, &launch_cmd)?;
        }

        let next_agents = fetch_orca_live_agents(env_ref);
        if let Ok(mut g) = state_c.inner.lock() {
            g.orca_live_agents = next_agents;
        }
        emit_state(&app_c, &state_c);
        Ok(format!("Đã mở phiên {sid} lên tab {title}"))
    })
    .await
    .map_err(|e| format!("Resume task failed: {e}"))?
}

#[tauri::command]
async fn focus_orca_agent_tab(
    terminal_handle: String,
    orca_env: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        focus_orca_tab_in_env(orca_env.as_deref(), &terminal_handle)
    })
    .await
    .map_err(|e| format!("Focus tab join failed: {e}"))?
}

#[tauri::command]
async fn send_orca_tab_command(
    terminal_handle: String,
    command_text: String,
    orca_env: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        send_to_orca_terminal_in_env(orca_env.as_deref(), &terminal_handle, &command_text, true)
    })
    .await
    .map_err(|e| format!("Send command join failed: {e}"))?
}

#[tauri::command]
async fn orca_smart_handoff_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    terminal_handle: String,
    orca_env: Option<String>,
) -> Result<DashboardState, String> {
    let best_id = {
        let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let active_id = guard.vault.selected_account_id.as_deref();
        guard
            .vault
            .accounts
            .iter()
            .filter(|a| Some(a.id.as_str()) != active_id)
            .max_by(|a, b| {
                let min_pct = |acc: &crate::models::StoredAccount| {
                    acc.last_quota
                        .as_ref()
                        .filter(|q| q.status == "ok")
                        .and_then(|q| {
                            q.groups
                                .iter()
                                .flat_map(|g| g.buckets.iter())
                                .map(|bk| bk.remaining_pct)
                                .min_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal))
                        })
                        .unwrap_or(-1.0)
                };
                min_pct(a)
                    .partial_cmp(&min_pct(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|a| a.id.clone())
            .ok_or_else(|| "Cần ít nhất 2 tài khoản trong Vault để handoff tự động.".to_string())?
    };

    let (email, creds, known) = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let (creds, email) = guard
            .vault
            .accounts
            .iter()
            .find(|a| a.id == best_id)
            .map(|a| (a.credentials_json.clone(), a.email.clone()))
            .ok_or_else(|| "Account not found".to_string())?;
        write_native_agy_credential(&creds)?;
        guard.vault.selected_account_id = Some(best_id.clone());
        pin_active_account_first(&mut guard.vault);
        save_vault(&guard.vault)?;
        let known = guard
            .orca_status
            .known_antigravity_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&email));
        (email, creds, known)
    };

    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = write_native_agy_credential(&creds);
        if known && !email.is_empty() {
            let _ = select_orca_antigravity_account(&email);
        }
        let env_ref = orca_env.as_deref();
        let _ = focus_orca_tab_in_env(env_ref, &terminal_handle);
        let _ = exit_running_agy_in_orca_terminal(env_ref, &terminal_handle);
        send_to_orca_terminal_separate_in_env(
            env_ref,
            &terminal_handle,
            "agy --continue --dangerously-skip-permissions",
        )?;
        run_refresh_sync(&app_clone, &state_clone, &best_id)
    })
    .await
    .map_err(|e| format!("Smart handoff failed: {e}"))?
}

#[tauri::command]
async fn search_orca_sessions_cmd(
    query: String,
    orca_env: Option<String>,
) -> Result<Vec<OrcaSearchHit>, String> {
    tauri::async_runtime::spawn_blocking(move || search_orca_sessions(&query, orca_env.as_deref()))
        .await
        .map_err(|e| format!("Search join failed: {e}"))?
}

#[tauri::command]
async fn install_zsd_mcp_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    let app_c = app.clone();
    let state_c = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let next_mcp = install_zsd_mcp_servers()?;
        let out = {
            let mut guard = state_c.inner.lock().map_err(|_| "State poisoned".to_string())?;
            guard.mcp_status = next_mcp;
            build_dashboard_state(&guard)
        };
        let _ = app_c.emit("zsd://state", out.clone());
        Ok(out)
    })
    .await
    .map_err(|e| format!("MCP install failed: {e}"))?
}

#[tauri::command]
async fn check_ota_update_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    let app_c = app.clone();
    let state_c = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let info = check_latest_ota();
        let out = {
            let mut guard = state_c.inner.lock().map_err(|_| "State poisoned".to_string())?;
            guard.ota_info = info;
            build_dashboard_state(&guard)
        };
        let _ = app_c.emit("zsd://state", out.clone());
        Ok(out)
    })
    .await
    .map_err(|e| format!("OTA check join failed: {e}"))?
}

#[tauri::command]
async fn install_ota_update_cmd(
    app: AppHandle,
    download_url: String,
    asset_name: String,
) -> Result<bool, String> {
    let should_exit = tauri::async_runtime::spawn_blocking(move || {
        download_and_launch_ota(&download_url, &asset_name)
    })
    .await
    .map_err(|e| format!("OTA install join failed: {e}"))??;

    if should_exit {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            app.exit(0);
        });
    }
    Ok(should_exit)
}

#[tauri::command]
async fn analyze_session_cmd(conversation_id: String) -> Result<SessionAnalyticsReport, String> {
    tauri::async_runtime::spawn_blocking(move || analyze_session_by_id(&conversation_id))
        .await
        .map_err(|e| format!("Analyze session join failed: {e}"))?
}

#[tauri::command]
async fn get_sign_in_state(state: State<'_, AppState>) -> Result<SignInFlowState, String> {
    let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
    Ok(guard.sign_in_state.clone())
}

#[tauri::command]
async fn start_google_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SignInFlowState, String> {
    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bin = find_agy_binary()
            .ok_or_else(|| "Không tìm thấy lệnh `agy` trên máy.".to_string())?;

        // Refresh existing matching account snapshot ONLY; never re-add a previously deleted native token
        let prev_native = read_native_agy_credential().ok().flatten();
        let prev_file = read_file_agy_credential().ok().flatten();
        let pre_os_fp = prev_native.as_ref().map(|n| n.fingerprint.clone());
        let pre_file_fp = prev_file.as_ref().map(|f| f.fingerprint.clone());
        let stale_proc = {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            if let Some(native) = prev_native.as_ref() {
                if let Some(existing) = guard.vault.accounts.iter_mut().find(|a| {
                    a.fingerprint == native.fingerprint
                        || (!a.email.is_empty() && native.email.as_deref() == Some(a.email.as_str()))
                }) {
                    existing.credentials_json = native.contents.clone();
                    existing.fingerprint = native.fingerprint.clone();
                    let _ = save_vault(&guard.vault);
                }
            }
            guard.sign_in_proc.take()
        };
        if let Some(mut stale) = stale_proc {
            let _ = stale.child.kill();
            std::thread::spawn(move || {
                let _ = stale.child.wait();
            });
        }

        let (prev_selected, custom_ca_opt) = state_clone
            .inner
            .lock()
            .map(|g| {
                let ca = g.settings.custom_ca_cert_path.trim();
                let ca_opt = if ca.is_empty() { None } else { Some(ca.to_string()) };
                (g.vault.selected_account_id.clone(), ca_opt)
            })
            .unwrap_or((None, None));

        let mut cmd = Command::new(bin);
        cmd.args(["acp", "--login"])
            .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
            .env("SSH_CONNECTION", "127.0.0.1 1 127.0.0.1 22")
            .env("SSH_CLIENT", "127.0.0.1 1 22")
            .env("SSH_TTY", "zsd-headless")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        tls_certs::apply_agy_tls_env(&mut cmd, custom_ca_opt.as_deref());
        configure_hidden_command(&mut cmd);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Không thể chạy `agy acp --login`: {e}"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let recent_output = Arc::new(Mutex::new(Vec::<String>::new()));

        let flow_state = SignInFlowState {
            active: true,
            phase: "starting".to_string(),
            auth_url: None,
            message: Some("Đang lấy liên kết đăng nhập Google từ `agy`…".to_string()),
        };

        {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            guard.sign_in_state = flow_state.clone();
            guard.sign_in_proc = Some(ActiveSignInProcess {
                child,
                previous_credential: prev_native.map(|n| n.contents),
                previous_selected_id: prev_selected,
                pre_file_fp,
                pre_os_fp,
                recent_output: recent_output.clone(),
            });
        }

        let got_url = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let last_err_line = Arc::new(Mutex::new(Option::<String>::None));

        for stream_opt in [
            stdout.map(|s| Box::new(BufReader::new(s)) as Box<dyn BufRead + Send>),
            stderr.map(|s| Box::new(BufReader::new(s)) as Box<dyn BufRead + Send>),
        ] {
            if let Some(reader) = stream_opt {
                let app_r = app_clone.clone();
                let state_r = state_clone.clone();
                let got_url_r = got_url.clone();
                let last_err_r = last_err_line.clone();
                let out_buf_r = recent_output.clone();
                std::thread::spawn(move || {
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed_raw = line.trim().to_string();
                        if !trimmed_raw.is_empty() {
                            if let Ok(mut buf) = out_buf_r.lock() {
                                buf.push(trimmed_raw.clone());
                                if buf.len() > 25 {
                                    buf.remove(0);
                                }
                            }
                        }
                        if let Some(url) = extract_google_auth_url(&line) {
                            got_url_r.store(true, std::sync::atomic::Ordering::SeqCst);
                            let _ = open_url_in_browser(&url);
                            if let Ok(mut g) = state_r.inner.lock() {
                                g.sign_in_state.phase = "waiting".to_string();
                                g.sign_in_state.auth_url = Some(url);
                                g.sign_in_state.message = Some(
                                    "Chọn tài khoản Google trên trình duyệt, copy đoạn mã ('code into your application') rồi dán vào đây."
                                        .to_string(),
                                );
                            }
                            emit_sign_in_state(&app_r, &state_r);
                        } else if !trimmed_raw.is_empty() {
                            if let Ok(mut le) = last_err_r.lock() {
                                *le = Some(trimmed_raw);
                            }
                        }
                    }

                    // If stream closed before any OAuth URL arrived, release UI out of "starting"
                    if !got_url_r.load(std::sync::atomic::Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(120));
                        if !got_url_r.load(std::sync::atomic::Ordering::SeqCst) {
                            let err_txt = last_err_r.lock().ok().and_then(|g| g.clone());
                            if let Ok(mut g) = state_r.inner.lock() {
                                if g.sign_in_state.active && g.sign_in_state.phase == "starting" {
                                    g.sign_in_state.phase = "waiting".to_string();
                                    g.sign_in_state.message = Some(
                                        err_txt.unwrap_or_else(|| {
                                            "Nếu trình duyệt đã mở trang xác thực Google, hãy copy mã hoặc URL dán vào ô bên trên."
                                                .to_string()
                                        }),
                                    );
                                }
                            }
                            emit_sign_in_state(&app_r, &state_r);
                        }
                    }
                });
            }
        }

        // Wait briefly (~1.8s) so `start_google_sign_in` returns with the OAuth URL & waiting phase when ready
        for _ in 0..45 {
            if got_url.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            if let Ok(g) = state_clone.inner.lock() {
                if g.sign_in_state.phase != "starting" {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }

        let current_flow = state_clone
            .inner
            .lock()
            .map(|g| g.sign_in_state.clone())
            .unwrap_or(flow_state);
        emit_sign_in_state(&app_clone, &state_clone);
        Ok(current_flow)
    })
    .await
    .map_err(|e| format!("Sign-in spawn failed: {e}"))?
}

#[tauri::command]
async fn submit_google_sign_in_code(
    app: AppHandle,
    state: State<'_, AppState>,
    code_or_url: String,
) -> Result<DashboardState, String> {
    let cleaned = code_or_url
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("");
    if cleaned.is_empty() {
        return Err("Vui lòng dán mã xác thực hoặc URL callback từ Google.".to_string());
    }

    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut child_opt = {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            guard.sign_in_proc.take()
        };
        let Some(mut proc_wrap) = child_opt.take() else {
            return Err("Phiên OAuth đã kết thúc — vui lòng bấm Mở lại trình duyệt / Đăng nhập lại để lấy mã mới.".to_string());
        };

        if let Some(mut stdin) = proc_wrap.child.stdin.take() {
            let _ = writeln!(stdin, "{cleaned}");
            let _ = stdin.flush();
        }

        let status = proc_wrap
            .child
            .wait()
            .map_err(|e| format!("Lỗi chờ `agy acp --login`: {e}"))?;

        if !status.success() {
            // Brief wait for reader thread to flush last stderr/stdout line
            std::thread::sleep(Duration::from_millis(80));
            let diag = proc_wrap
                .recent_output
                .lock()
                .ok()
                .and_then(|lines| {
                    lines
                        .iter()
                        .rev()
                        .find(|l| {
                            let lc = l.to_lowercase();
                            lc.contains("error")
                                || lc.contains("failed")
                                || lc.contains("couldn't")
                                || lc.contains("invalid")
                                || lc.contains("cancelled")
                        })
                        .or_else(|| lines.last())
                        .cloned()
                });
            if let Some(prev) = proc_wrap.previous_credential {
                let _ = write_native_agy_credential(&prev);
            }
            let detail_msg = match diag {
                Some(d) if tls_certs::is_tls_cert_error(&d) => format!(
                    "Lỗi chứng chỉ TLS (x509) khi kết nối oauth2.googleapis.com: {d}. Mạng công ty / proxy / antivirus đang chặn hoặc ký lại HTTPS. Hãy chọn/dán file chứng chỉ CA công ty (.pem / .crt) bên dưới để lưu và thử lại, hoặc đăng nhập `agy` qua terminal rồi bấm 'Lưu vào Vault'."
                ),
                Some(d) => format!("Đăng nhập thất bại: {d} (mã Google chỉ dùng 1 lần — hãy bấm Đăng nhập lại để lấy mã mới)."),
                None => "Đăng nhập thất bại hoặc mã không hợp lệ (mã Google chỉ dùng 1 lần — hãy lấy mã mới).".to_string(),
            };
            if let Ok(mut guard) = state_clone.inner.lock() {
                guard.vault.selected_account_id = proc_wrap.previous_selected_id;
                guard.sign_in_state = SignInFlowState {
                    active: false,
                    phase: "failed".to_string(),
                    auth_url: None,
                    message: Some(detail_msg.clone()),
                };
            }
            emit_sign_in_state(&app_clone, &state_clone);
            return Err(detail_msg);
        }

        std::thread::sleep(Duration::from_millis(50));
        let file_cred = read_file_agy_credential().ok().flatten();
        let os_cred = read_native_agy_credential().ok().flatten();
        let chosen_cred = pick_newly_logged_in_credential(
            file_cred,
            os_cred,
            proc_wrap.pre_file_fp.as_deref(),
            proc_wrap.pre_os_fp.as_deref(),
        )
        .ok_or_else(|| "Không đọc được token mới sau khi `agy acp --login` hoàn tất.".to_string())?;
        let _ = write_native_agy_credential(&chosen_cred.contents);

        let (new_id, email, sync_orca, known, saved_state) = {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            let acc = capture_credential_into_vault(&mut guard.vault, chosen_cred, None);
            if let Some(stored) = guard.vault.accounts.iter_mut().find(|a| a.id == acc.id) {
                stored.last_quota = None;
            }
            pin_active_account_first(&mut guard.vault);
            save_vault(&guard.vault)?;
            guard.sign_in_state = SignInFlowState {
                active: false,
                phase: "signedIn".to_string(),
                auth_url: None,
                message: Some(format!("Đã xác thực tài khoản {}", acc.email)),
            };
            let known = guard
                .orca_status
                .known_antigravity_emails
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&acc.email));
            let st = build_dashboard_state(&guard);
            (acc.id, acc.email, guard.settings.sync_orca_on_switch, known, st)
        };
        if sync_orca && known && !email.is_empty() {
            let _ = select_orca_antigravity_account(&email);
        }
        emit_sign_in_state(&app_clone, &state_clone);
        let _ = app_clone.emit("zsd://state", saved_state.clone());
        Ok(run_refresh_sync(&app_clone, &state_clone, &new_id).unwrap_or(saved_state))
    })
    .await
    .map_err(|e| format!("Sign-in task failed: {e}"))?
}

#[tauri::command]
async fn cancel_google_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SignInFlowState, String> {
    let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
    if let Some(mut proc_wrap) = guard.sign_in_proc.take() {
        let _ = proc_wrap.child.kill();
        let _ = proc_wrap.child.wait();
        if let Some(prev) = proc_wrap.previous_credential {
            let _ = write_native_agy_credential(&prev);
        }
        guard.vault.selected_account_id = proc_wrap.previous_selected_id;
    }
    guard.sign_in_state = SignInFlowState {
        active: false,
        phase: "idle".to_string(),
        auth_url: None,
        message: None,
    };
    let res = guard.sign_in_state.clone();
    drop(guard);
    emit_sign_in_state(&app, &state);
    Ok(res)
}

#[tauri::command]
async fn open_auth_url(url: String) -> Result<(), String> {
    open_url_in_browser(url.trim())
}

#[tauri::command]
async fn get_tls_ca_status(state: State<'_, AppState>) -> Result<String, String> {
    let custom_ca = state
        .inner
        .lock()
        .ok()
        .map(|g| g.settings.custom_ca_cert_path.trim().to_string())
        .filter(|s| !s.is_empty());
    let info = tls_certs::ensure_merged_ca_bundle(custom_ca.as_deref())?;
    Ok(format!(
        "CA bundle sẵn sàng: {} chứng chỉ (Mozilla {}, OS {}, bổ sung {}, tuỳ chọn {})",
        info.cert_count, info.webpki_count, info.native_count, info.extra_count, info.custom_loaded
    ))
}

#[tauri::command]
async fn eink_preview_cmd(state: State<'_, AppState>) -> Result<EinkPreviewPayload, String> {
    use base64::Engine as _;
    let frame = {
        let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        build_active_eink_frame(&guard)
    };
    Ok(EinkPreviewPayload {
        width: frame.width,
        height: frame.height,
        signature: frame.signature,
        pixels_b64: base64::engine::general_purpose::STANDARD.encode(&frame.pixels),
    })
}

#[tauri::command]
async fn eink_scan_devices_cmd(
    target_query: Option<String>,
    include_all_ble: Option<bool>,
) -> Result<EinkScanResult, String> {
    let has_target = target_query
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let timeout = if has_target { 15 } else { 12 };
    eink_ble::scan_eink_devices_targeted(
        target_query.as_deref(),
        include_all_ble.unwrap_or(false),
        timeout,
    )
    .await
}

#[tauri::command]
async fn eink_push_now_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DashboardState, String> {
    execute_eink_push(&app, &state).await
}

#[tauri::command]
async fn eink_sync_clock_cmd(
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (dev_id, dev_name, mode) = {
        let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        let dev_id = guard.settings.eink_device_id.trim().to_string();
        let dev_name = guard.settings.eink_device_name.trim().to_string();
        if dev_id.is_empty() && dev_name.is_empty() {
            return Err("Chưa chọn thiết bị E-Ink để đồng bộ giờ.".to_string());
        }
        let mode = if guard.settings.eink_layout == "landscape_dashboard" {
            1
        } else {
            16
        };
        (dev_id, dev_name, mode)
    };
    eink_ble::sync_clock_mode_eink(&dev_id, &dev_name, mode).await
}

#[tauri::command]
async fn eink_open_web_bridge_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let existing_url = state
        .inner
        .lock()
        .ok()
        .and_then(|g| g.eink_bridge.as_ref().map(|b| b.url()));

    let url = if let Some(u) = existing_url {
        u
    } else {
        let st_frame = state.inner().clone();
        let frame_provider: FrameProvider = Arc::new(move || {
            use base64::Engine as _;
            let guard = st_frame
                .inner
                .lock()
                .map_err(|_| "State poisoned".to_string())?;
            let frame = build_active_eink_frame(&guard);
            Ok(EinkBridgeFramePayload {
                width: frame.width,
                height: frame.height,
                signature: frame.signature,
                pixels_b64: base64::engine::general_purpose::STANDARD.encode(&frame.pixels),
                bw_b64: base64::engine::general_purpose::STANDARD.encode(&frame.bw_plane),
                red_b64: base64::engine::general_purpose::STANDARD.encode(&frame.red_plane),
                use_flash_slot: guard.settings.eink_use_flash_slot,
                layout: guard.settings.eink_layout.clone(),
                target_name: guard.settings.eink_device_name.clone(),
            })
        });

        let app_rcpt = app.clone();
        let st_rcpt = state.inner().clone();
        let receipt_handler: ReceiptHandler = Arc::new(move |rcpt: EinkBridgeReceipt| {
            let out_state = {
                let mut guard = st_rcpt
                    .inner
                    .lock()
                    .map_err(|_| "State poisoned".to_string())?;
                if let Some(mac_raw) = rcpt.mac.as_deref() {
                    if let Some(mac_u64) = eink_ble::parse_full_mac_u64(mac_raw) {
                        guard.settings.eink_device_id = eink_ble::format_mac_u64(mac_u64);
                    }
                }
                if !rcpt.device_name.trim().is_empty() {
                    guard.settings.eink_device_name = rcpt.device_name.trim().to_string();
                }
                guard.settings.eink_enabled = true;
                save_settings(&guard.settings);

                guard.eink_status.last_device_name = Some(rcpt.device_name);
                if rcpt.fw.is_some() {
                    guard.eink_status.last_fw = rcpt.fw;
                }
                if rcpt.mtu.is_some() {
                    guard.eink_status.last_mtu = rcpt.mtu;
                }
                if rcpt.batt_mv.is_some() {
                    guard.eink_status.last_batt_mv = rcpt.batt_mv;
                }
                if rcpt.temp_c.is_some() {
                    guard.eink_status.last_temp_c = rcpt.temp_c;
                }
                if rcpt.push_performed {
                    let frame = build_active_eink_frame(&guard);
                    guard.eink_status.last_push_ms = now_ms();
                    guard.eink_status.last_duration_ms = rcpt.duration_ms;
                    guard.eink_status.last_signature = frame.signature;
                    guard.eink_status.last_error = None;
                    guard.last_eink_push_at = Some(Instant::now());
                }
                build_dashboard_state(&guard)
            };
            let _ = app_rcpt.emit("zsd://state", out_state);
            Ok(())
        });

        let srv = EinkBridgeServer::start(frame_provider, receipt_handler)?;
        let url = srv.url();
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        if let Some(existing) = guard.eink_bridge.as_ref() {
            existing.url()
        } else {
            guard.eink_bridge = Some(srv);
            url
        }
    };

    open_url_in_browser(&url)?;
    Ok(url)
}

#[tauri::command]
async fn hide_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
    Ok(())
}

#[tauri::command]
async fn quit_app(app: AppHandle) {
    app.exit(0);
}

fn spawn_background_watcher(app: AppHandle, state: AppState) {
    // Watch ~/.gemini/antigravity-cli & ~/.claude for instant local telemetry + post-turn /usage sync
    std::thread::spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel();
        let Ok(mut watcher) = RecommendedWatcher::new(
            move |res| {
                let _ = tx.send(res);
            },
            notify::Config::default(),
        ) else {
            return;
        };
        if let Ok(cli_dir) = gemini_cli_dir() {
            if cli_dir.exists() {
                let _ = watcher.watch(&cli_dir, RecursiveMode::Recursive);
            }
        }
        if let Ok(claude_dir) = claude_cli_dir() {
            let claude_projects = claude_dir.join("projects");
            if claude_projects.exists() {
                let _ = watcher.watch(&claude_projects, RecursiveMode::Recursive);
            }
            let claude_settings = claude_dir.join("settings.json");
            if claude_settings.exists() {
                let _ = watcher.watch(&claude_settings, RecursiveMode::NonRecursive);
            }
        }

        let mut last_telemetry_scan = Instant::now() - Duration::from_secs(10);
        let mut pending_turn_probe_at: Option<Instant> = None;
        let mut last_auto_turn_probe: Option<Instant> = None;
        let mut last_inactive_sync = Instant::now();
        let mut last_remote_poll = Instant::now();

        loop {
            match rx.recv_timeout(Duration::from_millis(900)) {
                Ok(Ok(event)) => {
                    let touches_agy = event.paths.iter().any(|p| {
                        let s = p.to_string_lossy();
                        s.contains("transcript.jsonl")
                            || s.contains("conversation_summaries.db")
                            || s.contains("antigravity-oauth-token")
                            || s.contains("antigravity-cli/settings.json")
                            || s.contains("antigravity-cli\\settings.json")
                    });
                    let touches_claude = event.paths.iter().any(|p| {
                        let s = p.to_string_lossy();
                        s.contains(".claude") && (s.ends_with(".jsonl") || s.ends_with("settings.json"))
                    });
                    if (touches_agy || touches_claude)
                        && last_telemetry_scan.elapsed() >= Duration::from_millis(800)
                    {
                        last_telemetry_scan = Instant::now();
                        let auto_turn = if let Ok(mut guard) = state.inner.lock() {
                            guard.telemetry = guard.scanner.scan();
                            guard.host_server.update_telemetry(guard.telemetry.clone());
                            let active = guard.telemetry.active_sessions;
                            let cooldown_ok = if guard.settings.policy_safe_mode {
                                last_auto_turn_probe
                                    .map(|t| t.elapsed() >= Duration::from_secs(90))
                                    .unwrap_or(true)
                            } else {
                                true
                            };
                            if touches_agy && active == 0 && guard.settings.auto_refresh_on_turn && cooldown_ok {
                                pending_turn_probe_at = Some(Instant::now() + Duration::from_secs(4));
                            }
                            guard.settings.auto_refresh_on_turn
                        } else {
                            false
                        };
                        if !auto_turn {
                            pending_turn_probe_at = None;
                        }
                        emit_state(&app, &state);
                    }
                }
                _ => {
                    if let Some(due) = pending_turn_probe_at {
                        if Instant::now() >= due {
                            pending_turn_probe_at = None;
                            last_auto_turn_probe = Some(Instant::now());
                            let _ = run_refresh_sync(&app, &state, "active");
                        }
                    }

                    // Periodic lightweight poll (12s) for Remote Tailscale Host & Live ORCA Agents
                    if last_remote_poll.elapsed() >= Duration::from_secs(12) {
                        last_remote_poll = Instant::now();
                        let (r_url, r_tok, orca_env) = state
                            .inner
                            .lock()
                            .map(|g| {
                                (
                                    g.settings.remote_host_url.clone(),
                                    g.settings.remote_host_token.clone(),
                                    g.settings.remote_orca_env.clone(),
                                )
                            })
                            .unwrap_or_default();
                        let env_opt = if orca_env.trim().is_empty() {
                            None
                        } else {
                            Some(orca_env.as_str())
                        };
                        let live_agents = fetch_orca_live_agents(env_opt);
                        let remote_snap = if !r_url.trim().is_empty() {
                            Some(fetch_remote_host_snapshot(&r_url, &r_tok))
                        } else {
                            None
                        };
                        if let Ok(mut guard) = state.inner.lock() {
                            guard.orca_live_agents = live_agents;
                            if let Some(snap) = remote_snap {
                                guard.remote_host = snap;
                            }
                        }
                        emit_state(&app, &state);
                    }

                    let (mins, safe_mode) = state
                        .inner
                        .lock()
                        .map(|g| (g.settings.inactive_sync_minutes, g.settings.policy_safe_mode))
                        .unwrap_or((0, true));
                    if !safe_mode && mins > 0 && last_inactive_sync.elapsed() >= Duration::from_secs(mins * 60) {
                        last_inactive_sync = Instant::now();
                        let has_accounts = state
                            .inner
                            .lock()
                            .map(|g| !g.vault.accounts.is_empty())
                            .unwrap_or(false);
                        if has_accounts {
                            let _ = run_refresh_sync(&app, &state, "all");
                        }
                    }

                    // Auto-push updated AI usage bitmap to connected DIY-2_13C e-ink display
                    let should_eink_push = state
                        .inner
                        .lock()
                        .map(|mut g| {
                            let ok_cfg = g.settings.eink_enabled
                                && (!g.settings.eink_device_id.is_empty()
                                    || !g.settings.eink_device_name.is_empty())
                                && g.settings.eink_auto_sync_minutes >= 10
                                && !g.eink_status.busy;
                            if !ok_cfg {
                                return false;
                            }
                            let interval = Duration::from_secs(g.settings.eink_auto_sync_minutes * 60);
                            let due = g
                                .last_eink_push_at
                                .map(|t| t.elapsed() >= interval)
                                .unwrap_or(true);
                            if !due {
                                return false;
                            }
                            let frame = build_active_eink_frame(&g);
                            if frame.signature == g.eink_status.last_signature {
                                // Skip push when usage signature unchanged to save e-ink battery
                                g.last_eink_push_at = Some(Instant::now());
                                return false;
                            }
                            g.last_eink_push_at = Some(Instant::now());
                            true
                        })
                        .unwrap_or(false);
                    if should_eink_push {
                        let app_eink = app.clone();
                        let state_eink = state.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = execute_eink_push(&app_eink, &state_eink).await;
                        });
                    }
                }
            }
        }
    });
}

pub fn run_mcp() {
    mcp::run_mcp_stdio_server();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut vault = load_vault().unwrap_or_default();
    if vault.accounts.is_empty() {
        if capture_current_login_into_vault(&mut vault, None).is_ok() {
            let _ = save_vault(&vault);
        }
    }
    pin_active_account_first(&mut vault);
    let settings = load_settings();
    let mut scanner = TelemetryScanner::default();
    let telemetry = scanner.scan();
    let orca_detected = detect_orca_installed();

    let host_server = HostServerState::new(
        settings.host_server_enabled,
        settings.host_server_port,
        settings.host_server_token.clone(),
        telemetry.clone(),
    );
    spawn_host_server_supervisor(host_server.clone());

    let shared = AppState {
        inner: Arc::new(Mutex::new(SharedInner {
            vault,
            settings: settings.clone(),
            telemetry,
            scanner,
            agy_version: None,
            orca_detected,
            orca_status: OrcaAccountStatus::default(),
            orca_environments: Vec::new(),
            orca_live_agents: Vec::new(),
            local_ips: Vec::new(),
            remote_host: RemoteHostSnapshot::default(),
            mcp_status: McpIntegrationStatus::default(),
            ota_info: OtaUpdateInfo {
                current_version: env!("CARGO_PKG_VERSION").to_string(),
                ..Default::default()
            },
            host_server,
            refreshing: false,
            last_sync_ms: 0,
            sign_in_state: SignInFlowState {
                active: false,
                phase: "idle".to_string(),
                auth_url: None,
                message: None,
            },
            sign_in_proc: None,
            pending_orca_pre_fp: None,
            rate_limit_backoff: HashMap::new(),
            eink_status: EinkSyncStatus::default(),
            last_eink_push_at: None,
            eink_bridge: None,
        })),
        probe_lock: Arc::new(Mutex::new(())),
    };

    let state_setup = shared.clone();
    tauri::Builder::default()
        .manage(shared.clone())
        .setup(move |app| {
            let show_item = MenuItem::with_id(app, "show", "Show / Hide zSD", true, None::<&str>)?;
            let pin_item = MenuItem::with_id(app, "pin", "Toggle Always on Top", true, None::<&str>)?;
            let refresh_item = MenuItem::with_id(app, "refresh", "Refresh Active Quota", true, None::<&str>)?;
            let refresh_all_item = MenuItem::with_id(app, "refresh_all", "Refresh All Accounts", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(
                app,
                &[&show_item, &pin_item, &refresh_item, &refresh_all_item, &quit_item],
            )?;

            let tray_icon = tauri::include_image!("icons/tray.png");
            let app_handle = app.handle().clone();
            let state_for_menu = state_setup.clone();

            let initial_tip = state_for_menu
                .inner
                .lock()
                .map(|g| format_tray_tooltip(&g.telemetry))
                .unwrap_or_else(|_| "zSD — Antigravity & Claude Code Monitor".to_string());

            let _tray = TrayIconBuilder::with_id("main-tray")
                .icon_templated(tray_icon)
                .tooltip(initial_tip)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            let is_up = win.is_visible().unwrap_or(false)
                                && !win.is_minimized().unwrap_or(false);
                            if is_up {
                                let _ = win.hide();
                            } else {
                                show_main_window(app);
                            }
                        }
                    }
                })
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let is_up = win.is_visible().unwrap_or(false)
                                && !win.is_minimized().unwrap_or(false);
                            if is_up {
                                let _ = win.hide();
                            } else {
                                show_main_window(app);
                            }
                        }
                    }
                    "pin" => {
                        let app_c = app.clone();
                        let st_c = state_for_menu.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Ok(mut guard) = st_c.inner.lock() {
                                guard.settings.pinned = !guard.settings.pinned;
                                save_settings(&guard.settings);
                                apply_window_mode(&app_c, &guard.settings, false);
                            }
                            emit_state(&app_c, &st_c);
                        });
                    }
                    "refresh" => {
                        let app_c = app.clone();
                        let st_c = state_for_menu.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            let _ = run_refresh_sync(&app_c, &st_c, "active");
                        });
                    }
                    "refresh_all" => {
                        let app_c = app.clone();
                        let st_c = state_for_menu.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            let _ = run_refresh_sync(&app_c, &st_c, "all");
                        });
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;

            apply_window_mode(&app_handle, &settings, true);

            // Fast async discovery & initial active quota probe AFTER window is immediately visible
            let app_boot = app.handle().clone();
            let state_boot = state_setup.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let agy_ver = get_agy_version();
                let orca_status = fetch_orca_account_status();
                let orca_envs = fetch_orca_environments();
                let env_str = state_boot
                    .inner
                    .lock()
                    .map(|g| g.settings.remote_orca_env.clone())
                    .unwrap_or_default();
                let env_opt = if env_str.trim().is_empty() {
                    None
                } else {
                    Some(env_str.as_str())
                };
                let orca_agents = fetch_orca_live_agents(env_opt);
                let local_ips = detect_local_ipv4_hints();
                let mcp_status = check_zsd_mcp_status();
                if let Ok(mut g) = state_boot.inner.lock() {
                    g.agy_version = agy_ver;
                    if orca_status.connected {
                        g.orca_detected = true;
                    }
                    g.orca_status = orca_status;
                    g.orca_environments = orca_envs;
                    g.orca_live_agents = orca_agents;
                    g.local_ips = local_ips;
                    g.mcp_status = mcp_status;
                }
                emit_state(&app_boot, &state_boot);

                let _ = run_refresh_sync(&app_boot, &state_boot, "active");
                let ota = check_latest_ota();
                if let Ok(mut g) = state_boot.inner.lock() {
                    g.ota_info = ota;
                }
                emit_state(&app_boot, &state_boot);
            });

            spawn_background_watcher(app.handle().clone(), state_setup.clone());
            Ok(())
        })
        .on_window_event({
            let state_win = shared.clone();
            move |window, event| match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                tauri::WindowEvent::Resized(phys) => {
                    if phys.width > 200 && phys.height > 200 {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        let lw = (phys.width as f64 / scale).round();
                        let lh = (phys.height as f64 / scale).round();
                        if let Ok(mut guard) = state_win.inner.lock() {
                            if !guard.settings.compact_mode {
                                let changed = guard
                                    .settings
                                    .window_width
                                    .map(|w| (w - lw).abs() > 2.0)
                                    .unwrap_or(true)
                                    || guard
                                        .settings
                                        .window_height
                                        .map(|h| (h - lh).abs() > 2.0)
                                        .unwrap_or(true);
                                if changed {
                                    guard.settings.window_width = Some(lw);
                                    guard.settings.window_height = Some(lh);
                                    save_settings(&guard.settings);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard_state,
            capture_current_account,
            switch_account,
            sync_account_to_orca,
            orca_quick_switch_tab,
            orca_open_new_tab,
            orca_tab_logout_auth,
            orca_tab_submit_code,
            rename_account,
            reorder_accounts,
            remove_account,
            refresh_quota,
            update_settings,
            toggle_pin,
            refresh_remote_host,
            regenerate_host_token,
            resume_session_in_orca,
            focus_orca_agent_tab,
            send_orca_tab_command,
            orca_smart_handoff_tab,
            search_orca_sessions_cmd,
            install_zsd_mcp_cmd,
            analyze_session_cmd,
            check_ota_update_cmd,
            install_ota_update_cmd,
            get_sign_in_state,
            start_google_sign_in,
            open_auth_url,
            get_tls_ca_status,
            submit_google_sign_in_code,
            cancel_google_sign_in,
            eink_preview_cmd,
            eink_scan_devices_cmd,
            eink_push_now_cmd,
            eink_sync_clock_cmd,
            eink_open_web_bridge_cmd,
            hide_window,
            quit_app,
        ])
        .build(tauri::generate_context!())
        .expect("error while building zSD")
        .run(|app_handle, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_main_window(app_handle);
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (app_handle, event);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_err_snap(msg: &str) -> Option<QuotaSnapshot> {
        Some(QuotaSnapshot {
            fetched_at_ms: 0,
            status: "error".to_string(),
            error: Some(msg.to_string()),
            description: None,
            groups: Vec::new(),
        })
    }

    #[test]
    fn classifies_rate_limit_and_eligibility_errors_safely() {
        assert!(is_quota_rate_limit_error(&mk_err_snap("HTTP 429 Too Many Requests: RESOURCE_EXHAUSTED")));
        assert!(!is_quota_rate_limit_error(&mk_err_snap("Quota OK")));

        let elig = mk_err_snap("Eligibility check failed: Your current account is not eligible for Antigravity.");
        assert!(is_quota_eligibility_error(&elig));
        assert!(!is_quota_auth_error(&elig));
    }

    #[test]
    fn recognizes_all_supported_theme_tones() {
        let supported = ["technical", "austere", "utilitarian", "luxury", "eink", "analytics"];
        assert!(supported.contains(&"analytics"));
        assert!(supported.contains(&AppSettings::default().tone.as_str()));
    }
}
