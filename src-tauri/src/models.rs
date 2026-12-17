use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaBucket {
    pub id: String,
    pub name: String,
    pub window: String,
    pub remaining_fraction: f64,
    pub remaining_pct: f64,
    pub reset_time: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaGroup {
    pub name: String,
    pub description: Option<String>,
    pub buckets: Vec<QuotaBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSnapshot {
    pub fetched_at_ms: i64,
    pub status: String, // "ok" | "error" | "stale" | "pending"
    pub error: Option<String>,
    pub description: Option<String>,
    pub groups: Vec<QuotaGroup>,
}

fn default_account_color() -> String {
    "cobalt".to_string()
}

fn default_font_scale() -> f64 {
    1.0
}

fn default_session_step_limit() -> u64 {
    800
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAccount {
    pub id: String,
    pub email: String,
    pub label: String,
    pub auth_method: String,
    #[serde(default = "default_account_color")]
    pub color: String,
    pub credentials_json: String,
    pub fingerprint: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub last_quota: Option<QuotaSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub email: String,
    pub label: String,
    pub auth_method: String,
    #[serde(default = "default_account_color")]
    pub color: String,
    pub is_active: bool,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub last_quota: Option<QuotaSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VaultFileData {
    pub selected_account_id: Option<String>,
    pub accounts: Vec<StoredAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTokenStat {
    pub model: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub source: String, // "claude-code" | "agy-cli"
    pub turns: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStat {
    pub conversation_id: String,
    pub title: String,
    #[serde(default)]
    pub source: String, // "claude-code" | "agy-cli"
    #[serde(default)]
    pub workspace: String,
    pub last_modified: String,
    pub step_count: i64,
    pub is_busy: bool,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub primary_model: String,
    #[serde(default)]
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub cache_saved_usd: f64,
    #[serde(default)]
    pub current_context: u64,
    #[serde(default)]
    pub peak_context: u64,
    #[serde(default)]
    pub context_window_limit: u64,
    #[serde(default)]
    pub context_compact_at: u64,
    #[serde(default)]
    pub context_new_session_at: u64,
    #[serde(default)]
    pub context_window_pct: f64,
    #[serde(default)]
    pub compaction_count: u32,
    #[serde(default)]
    pub recent_cache_pct: f64,
    #[serde(default)]
    pub optimum_score: u8,
    #[serde(default)]
    pub optimum_state: String,
    #[serde(default)]
    pub recommended_action: String, // "wait" | "continue" | "compact" | "new_session"
    #[serde(default)]
    pub action_reason: String,
    #[serde(default)]
    pub context_sparkline: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySummary {
    pub scanned_at_ms: i64,
    pub five_hour_turns: u64,
    pub five_hour_input_tokens: u64,
    pub five_hour_cache_read_tokens: u64,
    pub five_hour_output_tokens: u64,
    #[serde(default)]
    pub five_hour_cost_usd: f64,
    pub today_turns: u64,
    pub today_input_tokens: u64,
    pub today_cache_read_tokens: u64,
    pub today_output_tokens: u64,
    #[serde(default)]
    pub today_cost_usd: f64,
    pub week_turns: u64,
    pub week_input_tokens: u64,
    pub week_cache_read_tokens: u64,
    pub week_output_tokens: u64,
    #[serde(default)]
    pub week_cost_usd: f64,
    #[serde(default)]
    pub week_cache_saved_usd: f64,
    pub cache_hit_pct: f64,
    pub active_sessions: u64,
    pub claude_active_model: Option<String>,
    pub agy_active_model: Option<String>,
    pub models: Vec<ModelTokenStat>,
    pub recent_sessions: Vec<SessionStat>,
}

fn default_host_port() -> u16 {
    39471
}

fn default_remote_host_name() -> String {
    "Host".to_string()
}

fn default_eink_interval() -> u64 {
    15
}

fn default_eink_warn_pct() -> u8 {
    25
}

fn default_eink_layout() -> String {
    "portrait_calendar".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub tone: String, // "technical" | "austere" | "utilitarian" | "luxury" | "eink" | "analytics"
    pub pinned: bool,
    pub compact_mode: bool,
    #[serde(default)]
    pub grid_view: bool,
    pub auto_refresh_on_turn: bool,
    pub inactive_sync_minutes: u64,
    pub orca_statusline_enabled: bool,
    #[serde(default = "default_font_scale")]
    pub font_scale: f64,
    #[serde(default = "default_session_step_limit")]
    pub session_step_limit: u64,
    #[serde(default = "default_true")]
    pub sync_orca_on_switch: bool,
    #[serde(default = "default_true")]
    pub policy_safe_mode: bool,
    #[serde(default)]
    pub window_width: Option<f64>,
    #[serde(default)]
    pub window_height: Option<f64>,
    #[serde(default)]
    pub host_server_enabled: bool,
    #[serde(default = "default_host_port")]
    pub host_server_port: u16,
    #[serde(default)]
    pub host_server_token: String,
    #[serde(default = "default_remote_host_name")]
    pub remote_host_name: String,
    #[serde(default)]
    pub remote_host_url: String,
    #[serde(default)]
    pub remote_host_token: String,
    #[serde(default)]
    pub remote_orca_env: String,
    #[serde(default)]
    pub eink_enabled: bool,
    #[serde(default)]
    pub eink_device_id: String,
    #[serde(default)]
    pub eink_device_name: String,
    #[serde(default = "default_eink_interval")]
    pub eink_auto_sync_minutes: u64,
    #[serde(default = "default_eink_warn_pct")]
    pub eink_warn_pct: u8,
    #[serde(default)]
    pub eink_flip_180: bool,
    #[serde(default)]
    pub eink_use_flash_slot: bool,
    #[serde(default)]
    pub eink_footer_text: String,
    #[serde(default = "default_eink_layout")]
    pub eink_layout: String, // "portrait_calendar" | "landscape_dashboard"
    #[serde(default)]
    pub custom_ca_cert_path: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            tone: "technical".to_string(),
            pinned: false,
            compact_mode: false,
            grid_view: false,
            auto_refresh_on_turn: true,
            inactive_sync_minutes: 0,
            orca_statusline_enabled: false,
            font_scale: 1.0,
            session_step_limit: 800,
            sync_orca_on_switch: true,
            policy_safe_mode: true,
            window_width: None,
            window_height: None,
            host_server_enabled: false,
            host_server_port: 39471,
            host_server_token: String::new(),
            remote_host_name: "Host".to_string(),
            remote_host_url: String::new(),
            remote_host_token: String::new(),
            remote_orca_env: String::new(),
            eink_enabled: false,
            eink_device_id: String::new(),
            eink_device_name: String::new(),
            eink_auto_sync_minutes: 15,
            eink_warn_pct: 25,
            eink_flip_180: false,
            eink_use_flash_slot: false,
            eink_footer_text: String::new(),
            eink_layout: "portrait_calendar".to_string(),
            custom_ca_cert_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeLoginStatus {
    pub signed_in: bool,
    pub email: Option<String>,
    pub auth_method: Option<String>,
    pub source: String, // "keychain" | "credential-manager" | "file" | "none"
    pub saved_account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInFlowState {
    pub active: bool,
    pub phase: String, // "idle" | "starting" | "waiting" | "signedIn" | "failed"
    pub auth_url: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OrcaAccountStatus {
    pub connected: bool,
    pub runtime_id: Option<String>,
    pub antigravity_active_email: Option<String>,
    pub antigravity_selected_email: Option<String>,
    pub antigravity_system_email: Option<String>,
    pub claude_active_label: Option<String>,
    pub known_antigravity_emails: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OrcaEnvInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OrcaLiveAgent {
    pub orca_session_id: Option<String>,
    pub terminal_handle: Option<String>,
    pub kind: String,
    pub agent: String,
    pub state: String,
    pub workspace: String,
    pub repo: String,
    pub title: Option<String>,
    pub last_message: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OrcaSearchHit {
    pub session_id: String,
    pub agent: String,
    pub title: String,
    pub snippet: String,
    pub updated_at: String,
    pub workspace: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHostSnapshot {
    pub configured: bool,
    pub connected: bool,
    pub host_name: Option<String>,
    pub host_os: Option<String>,
    pub fetched_at_ms: i64,
    pub error: Option<String>,
    pub telemetry: Option<TelemetrySummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct McpIntegrationStatus {
    pub agy_installed: bool,
    pub claude_installed: bool,
    pub executable_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OtaUpdateInfo {
    pub checked_at_ms: i64,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub download_url: Option<String>,
    pub release_notes: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EinkDeviceInfo {
    pub id: String,
    pub name: String,
    pub rssi: Option<i16>,
    pub device_kind: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub matched_target: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EinkScanResult {
    pub adapter_state: String,
    pub total_ble_seen: usize,
    pub devices: Vec<EinkDeviceInfo>,
    pub diagnostic: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EinkSyncStatus {
    pub busy: bool,
    pub last_push_ms: i64,
    pub last_device_name: Option<String>,
    pub last_fw: Option<String>,
    pub last_mtu: Option<u16>,
    pub last_batt_mv: Option<u16>,
    pub last_temp_c: Option<i16>,
    pub last_duration_ms: Option<u64>,
    pub last_signature: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EinkPreviewPayload {
    pub width: usize,
    pub height: usize,
    pub signature: String,
    pub pixels_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardState {
    pub accounts: Vec<AccountSummary>,
    pub active_account_id: Option<String>,
    pub native_login: NativeLoginStatus,
    pub telemetry: TelemetrySummary,
    pub settings: AppSettings,
    pub agy_version: Option<String>,
    pub orca_detected: bool,
    pub orca_status: OrcaAccountStatus,
    pub orca_environments: Vec<OrcaEnvInfo>,
    pub orca_live_agents: Vec<OrcaLiveAgent>,
    pub local_ips: Vec<String>,
    pub remote_host: RemoteHostSnapshot,
    pub mcp_status: McpIntegrationStatus,
    pub ota_info: OtaUpdateInfo,
    pub eink_status: EinkSyncStatus,
    pub app_version: String,
    pub refreshing: bool,
    pub last_sync_ms: i64,
}
