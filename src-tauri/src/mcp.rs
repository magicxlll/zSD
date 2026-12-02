use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, Write};
use std::process::{Command, Stdio};

use crate::agy_cli::{configure_hidden_command, find_agy_binary};
use crate::credentials::{app_data_dir, gemini_cli_dir, load_vault};
use crate::host_sync::fetch_remote_host_snapshot;
use crate::models::{AppSettings, McpIntegrationStatus};
use crate::orca::fetch_orca_account_status;
use crate::telemetry::TelemetryScanner;

fn load_settings_for_mcp() -> AppSettings {
    let Ok(dir) = app_data_dir() else {
        return AppSettings::default();
    };
    let Ok(raw) = fs::read_to_string(dir.join("settings.json")) else {
        return AppSettings::default();
    };
    serde_json::from_str::<AppSettings>(&raw).unwrap_or_default()
}

fn find_claude_binary() -> Option<std::path::PathBuf> {
    let exe_name = if cfg!(target_os = "windows") {
        "claude.exe"
    } else {
        "claude"
    };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut candidates = Vec::new();
    #[cfg(target_os = "macos")]
    {
        candidates.push(std::path::PathBuf::from("/opt/homebrew/bin/claude"));
        candidates.push(std::path::PathBuf::from("/usr/local/bin/claude"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local").join("bin").join(exe_name));
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn check_zsd_mcp_status() -> McpIntegrationStatus {
    let executable_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "zsd".to_string());

    let agy_installed = gemini_cli_dir()
        .map(|d| d.join("mcp").join("zsd").exists() || d.join("settings.json").exists() && fs::read_to_string(d.join("settings.json")).map(|s| s.contains("\"zsd\"")).unwrap_or(false))
        .unwrap_or(false);

    let claude_installed = dirs::home_dir()
        .map(|h| h.join(".claude.json"))
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|raw| raw.contains("\"zsd\""))
        .unwrap_or(false);

    McpIntegrationStatus {
        agy_installed,
        claude_installed,
        executable_path,
    }
}

pub fn install_zsd_mcp_servers() -> Result<McpIntegrationStatus, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("Không xác định được đường dẫn zSD: {e}"))?;
    let exe_str = exe.to_string_lossy().to_string();
    let mut registered_any = false;
    let mut errors = Vec::new();

    if let Some(agy) = find_agy_binary() {
        let mut cmd = Command::new(agy);
        cmd.args(["mcp", "add", "zsd", &exe_str, "--", "--mcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_hidden_command(&mut cmd);
        match cmd.output() {
            Ok(out) if out.status.success() => registered_any = true,
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                errors.push(format!("agy mcp add: {err}"));
            }
            Err(e) => errors.push(format!("agy mcp add: {e}")),
        }
    }

    if let Some(claude) = find_claude_binary() {
        let mut cmd = Command::new(claude);
        cmd.args(["mcp", "add", "-s", "user", "zsd", "--", &exe_str, "--mcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_hidden_command(&mut cmd);
        match cmd.output() {
            Ok(out) if out.status.success() => registered_any = true,
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                errors.push(format!("claude mcp add: {err}"));
            }
            Err(e) => errors.push(format!("claude mcp add: {e}")),
        }
    }

    if !registered_any && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    if !registered_any {
        return Err("Không tìm thấy `agy` hoặc `claude` CLI trên PATH để cài MCP.".to_string());
    }
    Ok(check_zsd_mcp_status())
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "zsd_get_quota_budget",
            "description": "Read non-secret multi-account remaining quota percentages, reset timestamps, and ORCA active account.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "zsd_check_session_health",
            "description": "Scan local Antigravity CLI and Claude Code sessions, active models, 5h/7d token usage, and step-limit health warnings.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "zsd_list_remote_sessions",
            "description": "Fetch live telemetry, active models, and recent sessions from the configured Tailscale/LAN remote zSD host (e.g. Mac M4).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "zsd_suggest_backup_account",
            "description": "Rank saved non-secret accounts by highest remaining quota percentage to suggest an alternate account when nearing 0%.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }
    ])
}

fn call_tool(name: &str) -> Result<Value, String> {
    let settings = load_settings_for_mcp();
    match name {
        "zsd_get_quota_budget" => {
            let vault = load_vault().unwrap_or_default();
            let orca = fetch_orca_account_status();
            let accounts: Vec<Value> = vault
                .accounts
                .iter()
                .map(|a| {
                    json!({
                        "label": a.label,
                        "email": a.email,
                        "isActive": vault.selected_account_id.as_deref() == Some(a.id.as_str()),
                        "lastQuota": a.last_quota,
                    })
                })
                .collect();
            Ok(json!({
                "orcaConnected": orca.connected,
                "orcaActiveEmail": orca.antigravity_active_email.or(orca.antigravity_selected_email).or(orca.antigravity_system_email),
                "accounts": accounts,
            }))
        }
        "zsd_check_session_health" => {
            let mut scanner = TelemetryScanner::default();
            let summary = scanner.scan();
            let limit = settings.session_step_limit.max(200);
            let warn_at = (limit as f64 * 0.65).round() as i64;
            let sessions: Vec<Value> = summary
                .recent_sessions
                .iter()
                .map(|s| {
                    let health = if s.step_count >= limit as i64 {
                        "critical_overload"
                    } else if s.step_count >= warn_at {
                        "warning_near_limit"
                    } else {
                        "optimal"
                    };
                    json!({
                        "conversationId": s.conversation_id,
                        "title": s.title,
                        "source": s.source,
                        "primaryModel": s.primary_model,
                        "stepCount": s.step_count,
                        "stepLimit": limit,
                        "health": health,
                        "tokens": s.input_tokens + s.cache_read_tokens + s.output_tokens,
                    })
                })
                .collect();
            Ok(json!({
                "claudeActiveModel": summary.claude_active_model,
                "agyActiveModel": summary.agy_active_model,
                "fiveHourTokens": summary.five_hour_input_tokens + summary.five_hour_cache_read_tokens + summary.five_hour_output_tokens,
                "weekTokens": summary.week_input_tokens + summary.week_cache_read_tokens + summary.week_output_tokens,
                "cacheHitPct": summary.cache_hit_pct,
                "models": summary.models,
                "sessions": sessions,
            }))
        }
        "zsd_list_remote_sessions" => {
            if settings.remote_host_url.trim().is_empty() {
                return Ok(json!({
                    "configured": false,
                    "message": "Remote zSD host URL is not configured in zSD Settings."
                }));
            }
            let snap = fetch_remote_host_snapshot(&settings.remote_host_url, &settings.remote_host_token);
            Ok(serde_json::to_value(snap).unwrap_or_else(|_| json!({ "connected": false })))
        }
        "zsd_suggest_backup_account" => {
            let vault = load_vault().unwrap_or_default();
            let mut ranked: Vec<(f64, Value)> = vault
                .accounts
                .iter()
                .map(|a| {
                    let min_pct = a
                        .last_quota
                        .as_ref()
                        .filter(|q| q.status == "ok")
                        .and_then(|q| {
                            q.groups
                                .iter()
                                .flat_map(|g| g.buckets.iter())
                                .map(|b| b.remaining_pct)
                                .min_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal))
                        })
                        .unwrap_or(0.0);
                    (
                        min_pct,
                        json!({
                            "label": a.label,
                            "email": a.email,
                            "isActive": vault.selected_account_id.as_deref() == Some(a.id.as_str()),
                            "minRemainingPct": min_pct,
                        }),
                    )
                })
                .collect();
            ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let list: Vec<Value> = ranked.into_iter().map(|(_, v)| v).collect();
            Ok(json!({ "candidates": list }))
        }
        other => Err(format!("Unknown tool: {other}")),
    }
}

pub fn handle_mcp_jsonrpc_line(line: &str) -> Option<Value> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let req: Value = serde_json::from_str(trimmed).ok()?;
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");

    // JSON-RPC notifications have no id
    let id_val = id?;

    let resp = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "zsd",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id_val, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "tools/call" => {
            let tool_name = req
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("");
            match call_tool(tool_name) {
                Ok(data) => {
                    let pretty = serde_json::to_string_pretty(&data).unwrap_or_default();
                    json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "result": {
                            "content": [{ "type": "text", "text": pretty }],
                            "isError": false
                        }
                    })
                }
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id_val,
                    "result": {
                        "content": [{ "type": "text", "text": err }],
                        "isError": true
                    }
                }),
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        }),
    };
    Some(resp)
}

pub fn run_mcp_stdio_server() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if let Some(resp) = handle_mcp_jsonrpc_line(&line) {
            if let Ok(text) = serde_json::to_string(&resp) {
                let _ = writeln!(stdout, "{text}");
                let _ = stdout.flush();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_handles_initialize_and_tools_list() {
        let init = handle_mcp_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "zsd");

        let list = handle_mcp_jsonrpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "zsd_get_quota_budget"));
        assert!(tools.iter().any(|t| t["name"] == "zsd_check_session_health"));
        assert!(tools.iter().any(|t| t["name"] == "zsd_list_remote_sessions"));
    }
}
