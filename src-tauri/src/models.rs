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
    pub last_modified: String,
    pub step_count: i64,
    pub is_busy: bool,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub primary_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TelemetrySummary {
    pub scanned_at_ms: i64,
    pub five_hour_turns: u64,
    pub five_hour_input_tokens: u64,
    pub five_hour_cache_read_tokens: u64,
    pub five_hour_output_tokens: u64,
    pub today_turns: u64,
    pub today_input_tokens: u64,
    pub today_cache_read_tokens: u64,
    pub today_output_tokens: u64,
    pub week_turns: u64,
    pub week_input_tokens: u64,
    pub week_cache_read_tokens: u64,
    pub week_output_tokens: u64,
    pub cache_hit_pct: f64,
    pub active_sessions: u64,
    pub claude_active_model: Option<String>,
    pub agy_active_model: Option<String>,
    pub models: Vec<ModelTokenStat>,
    pub recent_sessions: Vec<SessionStat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub tone: String, // "technical" | "austere" | "utilitarian" | "luxury"
    pub pinned: bool,
    pub compact_mode: bool,
    pub auto_refresh_on_turn: bool,
    pub inactive_sync_minutes: u64,
    pub orca_statusline_enabled: bool,
    #[serde(default = "default_font_scale")]
    pub font_scale: f64,
    #[serde(default = "default_session_step_limit")]
    pub session_step_limit: u64,
    #[serde(default = "default_true")]
    pub sync_orca_on_switch: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            tone: "technical".to_string(),
            pinned: false,
            compact_mode: false,
            auto_refresh_on_turn: true,
            inactive_sync_minutes: 15,
            orca_statusline_enabled: false,
            font_scale: 1.0,
            session_step_limit: 800,
            sync_orca_on_switch: true,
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
    pub refreshing: bool,
    pub last_sync_ms: i64,
}
