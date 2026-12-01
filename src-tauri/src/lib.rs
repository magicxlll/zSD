mod agy_cli;
mod credentials;
mod models;
mod orca;
mod statusline;
mod telemetry;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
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
    app_data_dir, capture_current_login_into_vault, claude_cli_dir, detect_native_login_status,
    gemini_cli_dir, is_valid_account_color, load_vault, now_ms, read_native_agy_credential,
    reorder_vault_accounts, save_vault, write_native_agy_credential,
};
use crate::models::{
    AccountSummary, AppSettings, DashboardState, OrcaAccountStatus, SignInFlowState,
    TelemetrySummary, VaultFileData,
};
use crate::orca::{
    fetch_orca_account_status, find_active_antigravity_terminal, find_google_auth_url_in_text,
    read_orca_terminal_text, select_orca_antigravity_account, send_to_orca_terminal,
    OrcaTabAuthSession,
};
use crate::statusline::{is_orca_statusline_active, set_orca_statusline, write_statusline_cache};
use crate::telemetry::TelemetryScanner;

struct ActiveSignInProcess {
    child: Child,
    previous_credential: Option<String>,
    previous_selected_id: Option<String>,
}

struct SharedInner {
    vault: VaultFileData,
    settings: AppSettings,
    telemetry: TelemetrySummary,
    scanner: TelemetryScanner,
    agy_version: Option<String>,
    orca_detected: bool,
    orca_status: OrcaAccountStatus,
    refreshing: bool,
    last_sync_ms: i64,
    sign_in_state: SignInFlowState,
    sign_in_proc: Option<ActiveSignInProcess>,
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
    pub auto_refresh_on_turn: Option<bool>,
    pub inactive_sync_minutes: Option<u64>,
    pub orca_statusline_enabled: Option<bool>,
    pub font_scale: Option<f64>,
    pub session_step_limit: Option<u64>,
    pub sync_orca_on_switch: Option<bool>,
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
        return AppSettings::default();
    };
    let path = dir.join("settings.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return AppSettings::default();
    };
    let mut settings = serde_json::from_str::<AppSettings>(&raw).unwrap_or_default();
    settings.orca_statusline_enabled = is_orca_statusline_active();
    settings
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
        refreshing: inner.refreshing,
        last_sync_ms: inner.last_sync_ms,
    };
    write_statusline_cache(&state);
    state
}

fn emit_state(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.inner.lock() {
        let payload = build_dashboard_state(&guard);
        let _ = app.emit("zsd://state", payload);
    }
}

fn emit_sign_in_state(app: &AppHandle, state: &AppState) {
    if let Ok(guard) = state.inner.lock() {
        let _ = app.emit("zsd://signin", guard.sign_in_state.clone());
    }
}

fn apply_window_mode(app: &AppHandle, settings: &AppSettings) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.set_always_on_top(settings.pinned);
        let _ = win.set_visible_on_all_workspaces(settings.pinned);
        let scale = settings.font_scale.clamp(0.85, 1.6).max(1.0);
        let (base_w, base_h) = if settings.compact_mode {
            (360.0, 300.0)
        } else {
            (412.0, 560.0)
        };
        let w = (base_w * (1.0 + (scale - 1.0) * 0.65)).min(760.0);
        let h = (base_h * (1.0 + (scale - 1.0) * 0.55)).min(860.0);
        let _ = win.set_size(LogicalSize::new(w, h));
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
    }
    emit_state(app, state);

    let (target_ids, active_id_opt) = {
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

        let ids: Vec<String> = match scope {
            "all" => guard.vault.accounts.iter().map(|a| a.id.clone()).collect(),
            "active" => active_id.iter().cloned().collect(),
            specific => guard
                .vault
                .accounts
                .iter()
                .filter(|a| a.id == specific)
                .map(|a| a.id.clone())
                .collect(),
        };
        (ids, active_id)
    };

    // If no saved accounts yet, probe native agy directly without touching vault
    if target_ids.is_empty() {
        let snap = run_agy_usage();
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        if snap.status == "ok" {
            let _ = capture_current_login_into_vault(&mut guard.vault, None);
            if let Some(acc) = guard.vault.accounts.first_mut() {
                acc.last_quota = Some(snap);
            }
            let _ = save_vault(&guard.vault);
        }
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

    let mut did_swap_away = false;
    for id in ordered_ids {
        let is_active = active_id_opt.as_deref() == Some(id.as_str());
        let creds_opt = state
            .inner
            .lock()
            .ok()
            .and_then(|g| g.vault.accounts.iter().find(|a| a.id == id).map(|a| a.credentials_json.clone()));

        if let Some(creds) = creds_opt {
            if !is_active || original_native.as_deref() != Some(creds.as_str()) {
                if write_native_agy_credential(&creds).is_ok() {
                    if !is_active {
                        did_swap_away = true;
                    }
                }
            }
            let snap = run_agy_usage();
            if let Ok(mut guard) = state.inner.lock() {
                if let Some(acc) = guard.vault.accounts.iter_mut().find(|a| a.id == id) {
                    acc.last_quota = Some(snap);
                    acc.updated_at_ms = now_ms();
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
    let (email, sync_orca, orca_known) = {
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
        let sync = guard.settings.sync_orca_on_switch;
        let known = guard
            .orca_status
            .known_antigravity_emails
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&email));
        (email, sync, known)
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
    let (email, creds, known) = {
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
        (email, creds, known)
    };

    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = write_native_agy_credential(&creds);
        if known && !email.is_empty() {
            let _ = select_orca_antigravity_account(&email);
        }
        let term = find_active_antigravity_terminal()?;
        let _ = send_to_orca_terminal(&term.handle, "\x03", false);
        std::thread::sleep(Duration::from_millis(120));
        let _ = send_to_orca_terminal(&term.handle, "\x04", false);
        std::thread::sleep(Duration::from_millis(650));
        send_to_orca_terminal(&term.handle, "agy --continue", true)?;
        run_refresh_sync(&app_clone, &state_clone, &account_id)
    })
    .await
    .map_err(|e| format!("ORCA quick switch task failed: {e}"))?
}

#[tauri::command]
async fn orca_tab_logout_auth(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<OrcaTabAuthSession, String> {
    let (email, known) = {
        let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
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
        (email, known)
    };

    tauri::async_runtime::spawn_blocking(move || {
        if known && !email.is_empty() {
            let _ = select_orca_antigravity_account(&email);
        }
        let term = find_active_antigravity_terminal()?;
        send_to_orca_terminal(&term.handle, "/logout", true)?;

        let mut found_url: Option<String> = None;
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(450));
            if let Ok(txt) = read_orca_terminal_text(&term.handle) {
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
    code_or_url: String,
) -> Result<DashboardState, String> {
    let trimmed = code_or_url.trim().to_string();
    if trimmed.is_empty() {
        return Err("Vui lòng dán mã xác thực hoặc URL callback.".to_string());
    }
    let app_clone = app.clone();
    let state_clone = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        send_to_orca_terminal(&terminal_handle, &trimmed, true)?;
        std::thread::sleep(Duration::from_millis(1600));
        let account_id = {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            let acc = capture_current_login_into_vault(&mut guard.vault, None)?;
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
        guard.vault.accounts.retain(|a| a.id != account_id);
        if guard.vault.selected_account_id.as_deref() == Some(account_id.as_str()) {
            guard.vault.selected_account_id = guard.vault.accounts.first().map(|a| a.id.clone());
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
    let (out, next_settings) = {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        if let Some(tone) = patch.tone {
            if matches!(
                tone.as_str(),
                "technical" | "austere" | "utilitarian" | "luxury"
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
        if let Some(auto_turn) = patch.auto_refresh_on_turn {
            guard.settings.auto_refresh_on_turn = auto_turn;
        }
        if let Some(mins) = patch.inactive_sync_minutes {
            guard.settings.inactive_sync_minutes = mins.clamp(5, 120);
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
        save_settings(&guard.settings);
        let settings_copy = guard.settings.clone();
        (build_dashboard_state(&guard), settings_copy)
    };
    apply_window_mode(&app, &next_settings);
    let _ = app.emit("zsd://state", out.clone());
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
    apply_window_mode(&app, &next_settings);
    let _ = app.emit("zsd://state", out.clone());
    Ok(out)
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
    let bin = find_agy_binary()
        .ok_or_else(|| "Không tìm thấy lệnh `agy` trên máy.".to_string())?;

    // Backup current native credential before starting new login
    let prev_native = read_native_agy_credential().ok().flatten().map(|c| c.contents);
    {
        let mut guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
        if guard.sign_in_proc.is_some() {
            return Ok(guard.sign_in_state.clone());
        }
        if prev_native.is_some() {
            let _ = capture_current_login_into_vault(&mut guard.vault, None);
            let _ = save_vault(&guard.vault);
        }
        let prev_selected = guard.vault.selected_account_id.clone();

        let mut cmd = Command::new(bin);
        cmd.args(["acp", "--login"])
            .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_hidden_command(&mut cmd);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Không thể chạy `agy acp --login`: {e}"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        guard.sign_in_state = SignInFlowState {
            active: true,
            phase: "starting".to_string(),
            auth_url: None,
            message: Some("Đang mở liên kết đăng nhập Google từ `agy`…".to_string()),
        };
        guard.sign_in_proc = Some(ActiveSignInProcess {
            child,
            previous_credential: prev_native,
            previous_selected_id: prev_selected,
        });

        // Spawn reader threads for stdout & stderr to capture OAuth URL
        for stream_opt in [stdout.map(|s| Box::new(BufReader::new(s)) as Box<dyn BufRead + Send>),
                           stderr.map(|s| Box::new(BufReader::new(s)) as Box<dyn BufRead + Send>)] {
            if let Some(reader) = stream_opt {
                let app_r = app.clone();
                let state_r = state.inner().clone();
                std::thread::spawn(move || {
                    for line in reader.lines().map_while(Result::ok) {
                        if let Some(url) = extract_google_auth_url(&line) {
                            let _ = open_url_in_browser(&url);
                            if let Ok(mut g) = state_r.inner.lock() {
                                g.sign_in_state.phase = "waiting".to_string();
                                g.sign_in_state.auth_url = Some(url);
                                g.sign_in_state.message = Some(
                                    "Hoàn tất đăng nhập Google trong trình duyệt, sau đó dán mã hoặc URL callback vào đây."
                                        .to_string(),
                                );
                            }
                            emit_sign_in_state(&app_r, &state_r);
                        }
                    }
                });
            }
        }
    }

    emit_sign_in_state(&app, &state);
    let guard = state.inner.lock().map_err(|_| "State poisoned".to_string())?;
    Ok(guard.sign_in_state.clone())
}

#[tauri::command]
async fn submit_google_sign_in_code(
    app: AppHandle,
    state: State<'_, AppState>,
    code_or_url: String,
) -> Result<DashboardState, String> {
    let trimmed = code_or_url.trim().to_string();
    if trimmed.is_empty() {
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
            return Err("Không có phiên đăng nhập nào đang chờ.".to_string());
        };

        if let Some(mut stdin) = proc_wrap.child.stdin.take() {
            let _ = writeln!(stdin, "{trimmed}");
            let _ = stdin.flush();
        }

        let status = proc_wrap
            .child
            .wait()
            .map_err(|e| format!("Lỗi chờ `agy acp --login`: {e}"))?;

        if !status.success() {
            if let Some(prev) = proc_wrap.previous_credential {
                let _ = write_native_agy_credential(&prev);
            }
            if let Ok(mut guard) = state_clone.inner.lock() {
                guard.vault.selected_account_id = proc_wrap.previous_selected_id;
                guard.sign_in_state = SignInFlowState {
                    active: false,
                    phase: "failed".to_string(),
                    auth_url: None,
                    message: Some("Đăng nhập thất bại hoặc mã không hợp lệ.".to_string()),
                };
            }
            emit_sign_in_state(&app_clone, &state_clone);
            return Err("Đăng nhập Google với `agy` thất bại.".to_string());
        }

        let new_id = {
            let mut guard = state_clone.inner.lock().map_err(|_| "State poisoned".to_string())?;
            let acc = capture_current_login_into_vault(&mut guard.vault, None)?;
            save_vault(&guard.vault)?;
            guard.sign_in_state = SignInFlowState {
                active: false,
                phase: "signedIn".to_string(),
                auth_url: None,
                message: Some(format!("Đã thêm tài khoản {}", acc.email)),
            };
            acc.id
        };
        emit_sign_in_state(&app_clone, &state_clone);
        run_refresh_sync(&app_clone, &state_clone, &new_id)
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
        let mut last_inactive_sync = Instant::now();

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
                            let active = guard.telemetry.active_sessions;
                            if touches_agy && active == 0 && guard.settings.auto_refresh_on_turn {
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
                            let _ = run_refresh_sync(&app, &state, "active");
                        }
                    }
                    let mins = state
                        .inner
                        .lock()
                        .map(|g| g.settings.inactive_sync_minutes)
                        .unwrap_or(15);
                    if last_inactive_sync.elapsed() >= Duration::from_secs(mins * 60) {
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
                }
            }
        }
    });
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
    let orca_status = fetch_orca_account_status();
    let orca_detected = detect_orca_installed() || orca_status.connected;

    let shared = AppState {
        inner: Arc::new(Mutex::new(SharedInner {
            vault,
            settings: settings.clone(),
            telemetry,
            scanner,
            agy_version: get_agy_version(),
            orca_detected,
            orca_status,
            refreshing: false,
            last_sync_ms: 0,
            sign_in_state: SignInFlowState {
                active: false,
                phase: "idle".to_string(),
                auth_url: None,
                message: None,
            },
            sign_in_proc: None,
        })),
        probe_lock: Arc::new(Mutex::new(())),
    };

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
            let state_for_menu = shared.clone();

            let _tray = TrayIconBuilder::new()
                .icon_templated(tray_icon)
                .tooltip("zSD — Antigravity & Claude Code Monitor")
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
                            if win.is_visible().unwrap_or(false) {
                                let _ = win.hide();
                            } else {
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                    }
                })
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(win) = app.get_webview_window("main") {
                            if win.is_visible().unwrap_or(false) {
                                let _ = win.hide();
                            } else {
                                let _ = win.show();
                                let _ = win.set_focus();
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
                                apply_window_mode(&app_c, &guard.settings);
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

            apply_window_mode(&app_handle, &settings);

            // Initial non-blocking active quota fetch on startup
            let app_boot = app.handle().clone();
            let state_boot = shared.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = run_refresh_sync(&app_boot, &state_boot, "active");
            });

            spawn_background_watcher(app.handle().clone(), shared.clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dashboard_state,
            capture_current_account,
            switch_account,
            sync_account_to_orca,
            orca_quick_switch_tab,
            orca_tab_logout_auth,
            orca_tab_submit_code,
            rename_account,
            reorder_accounts,
            remove_account,
            refresh_quota,
            update_settings,
            toggle_pin,
            get_sign_in_state,
            start_google_sign_in,
            submit_google_sign_in_code,
            cancel_google_sign_in,
            hide_window,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running zSD");
}
