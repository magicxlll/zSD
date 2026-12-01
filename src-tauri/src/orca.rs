use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::agy_cli::{configure_hidden_command, extract_google_auth_url};
use crate::models::OrcaAccountStatus;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrcaTerminalInfo {
    pub handle: String,
    pub title: String,
    pub worktree_path: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrcaTabAuthSession {
    pub terminal_handle: String,
    pub terminal_title: String,
    pub email: String,
    pub auth_url: Option<String>,
    pub message: String,
}

pub fn find_orca_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(target_os = "windows") {
        "orca.exe"
    } else {
        "orca"
    };

    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from("/Applications/Orca.app/Contents/Resources/bin/orca"));
        candidates.push(PathBuf::from("/opt/homebrew/bin/orca"));
        candidates.push(PathBuf::from("/usr/local/bin/orca"));
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
            let lad = PathBuf::from(local_app_data);
            candidates.push(
                lad.join("Programs")
                    .join("Orca")
                    .join("resources")
                    .join("bin")
                    .join("orca.exe"),
            );
            candidates.push(lad.join("Programs").join("orca").join("orca.exe"));
        }
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local").join("bin").join(exe_name));
    }

    candidates.into_iter().find(|p| p.is_file())
}

fn run_orca_json(args: &[&str]) -> Result<String, String> {
    let bin = find_orca_binary().ok_or_else(|| "Không tìm thấy `orca` CLI.".to_string())?;
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    let out = cmd
        .output()
        .map_err(|e| format!("Không thể chạy `orca`: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !out.status.success() && stdout.trim().is_empty() {
        return Err(if stderr.is_empty() {
            format!("`orca` lỗi (exit {:?})", out.status.code())
        } else {
            stderr
        });
    }
    Ok(stdout)
}

pub fn parse_orca_account_list_json(raw: &str) -> OrcaAccountStatus {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return OrcaAccountStatus {
            connected: false,
            error: Some("Invalid JSON from `orca account list`".to_string()),
            ..Default::default()
        };
    };

    if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Orca runtime not ready")
            .to_string();
        return OrcaAccountStatus {
            connected: false,
            error: Some(err),
            ..Default::default()
        };
    }

    let runtime_id = val
        .get("_meta")
        .and_then(|m| m.get("runtimeId"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let Some(result) = val.get("result") else {
        return OrcaAccountStatus {
            connected: true,
            runtime_id,
            ..Default::default()
        };
    };

    let ag = result.get("antigravity");
    let mut known_emails: Vec<String> = Vec::new();
    let mut id_to_email = std::collections::HashMap::<String, String>::new();

    if let Some(arr) = ag.and_then(|a| a.get("accounts")).and_then(|v| v.as_array()) {
        for item in arr {
            let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let email = item.get("email").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !email.is_empty() {
                known_emails.push(email.to_string());
                if !id.is_empty() {
                    id_to_email.insert(id.to_string(), email.to_string());
                }
            }
        }
    }

    let ag_active_id = ag
        .and_then(|a| a.get("activeAccountId"))
        .and_then(|v| v.as_str());
    let ag_selected_id = ag
        .and_then(|a| a.get("selectedAccountId"))
        .and_then(|v| v.as_str());

    let antigravity_active_email = ag_active_id.and_then(|id| id_to_email.get(id).cloned());
    let antigravity_selected_email = ag_selected_id.and_then(|id| id_to_email.get(id).cloned());
    let antigravity_system_email = ag
        .and_then(|a| a.get("currentAccount"))
        .and_then(|c| c.get("email"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let claude_active_id = result
        .get("claude")
        .and_then(|c| c.get("activeAccountId"))
        .and_then(|v| v.as_str());
    let claude_active_label = claude_active_id.and_then(|id| {
        result
            .get("claude")
            .and_then(|c| c.get("accounts"))
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .find(|item| item.get("id").and_then(|x| x.as_str()) == Some(id))
            })
            .and_then(|item| {
                item.get("email")
                    .or_else(|| item.get("label"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            })
    });

    OrcaAccountStatus {
        connected: true,
        runtime_id,
        antigravity_active_email,
        antigravity_selected_email,
        antigravity_system_email,
        claude_active_label,
        known_antigravity_emails: known_emails,
        error: None,
    }
}

pub fn fetch_orca_account_status() -> OrcaAccountStatus {
    let Ok(stdout) = run_orca_json(&["account", "list", "--json"]) else {
        return OrcaAccountStatus::default();
    };
    if stdout.trim().is_empty() {
        return OrcaAccountStatus::default();
    }
    parse_orca_account_list_json(&stdout)
}

pub fn select_orca_antigravity_account(email: &str) -> Result<OrcaAccountStatus, String> {
    let stdout = run_orca_json(&[
        "account",
        "select",
        "--agent",
        "antigravity",
        "--account",
        email,
        "--json",
    ])?;
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Lỗi đọc kết quả ORCA: {e}"))?;
    if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let msg = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Không thể chọn tài khoản trên ORCA");
        return Err(msg.to_string());
    }
    Ok(fetch_orca_account_status())
}

pub fn pick_active_antigravity_terminal(raw: &str) -> Option<OrcaTerminalInfo> {
    let val = serde_json::from_str::<serde_json::Value>(raw.trim()).ok()?;
    let list = val
        .get("result")
        .and_then(|r| r.get("terminals"))
        .and_then(|t| t.as_array())?;

    let mut best: Option<(i64, OrcaTerminalInfo)> = None;
    for item in list {
        let connected = item.get("connected").and_then(|v| v.as_bool()).unwrap_or(false);
        let writable = item.get("writable").and_then(|v| v.as_bool()).unwrap_or(false);
        let orphaned = item.get("orphaned").and_then(|v| v.as_bool()).unwrap_or(false);
        if !connected || !writable || orphaned {
            continue;
        }
        let agent_id = item
            .get("agentIdentity")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !agent_id.is_empty() && agent_id != "antigravity" {
            continue;
        }
        let handle = item.get("handle").and_then(|v| v.as_str()).unwrap_or("").trim();
        if handle.is_empty() {
            continue;
        }
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("ORCA Tab")
            .to_string();
        let worktree_path = item
            .get("worktreePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let last_out = item
            .get("lastOutputAt")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        // Prefer explicitly antigravity-tagged terminals first, then newest output
        let score = if agent_id == "antigravity" {
            last_out.saturating_add(1_000_000_000_000)
        } else {
            last_out
        };
        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((
                score,
                OrcaTerminalInfo {
                    handle: handle.to_string(),
                    title,
                    worktree_path,
                },
            ));
        }
    }
    best.map(|b| b.1)
}

pub fn find_active_antigravity_terminal() -> Result<OrcaTerminalInfo, String> {
    if let Ok(active_out) = run_orca_json(&["terminal", "list", "--worktree", "active", "--json"]) {
        if let Some(t) = pick_active_antigravity_terminal(&active_out) {
            return Ok(t);
        }
    }
    let all_out = run_orca_json(&["terminal", "list", "--json"])?;
    pick_active_antigravity_terminal(&all_out).ok_or_else(|| {
        "Không tìm thấy tab terminal Antigravity nào đang mở & sẵn sàng trên ORCA.".to_string()
    })
}

pub fn send_to_orca_terminal(handle: &str, text: &str, press_enter: bool) -> Result<(), String> {
    let mut args = vec!["terminal", "send", "--terminal", handle, "--text", text];
    if press_enter {
        args.push("--enter");
    }
    args.push("--json");
    let stdout = run_orca_json(&args)?;
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Không gửi được lệnh tới tab ORCA");
            return Err(err.to_string());
        }
    }
    Ok(())
}

pub fn read_orca_terminal_text(handle: &str) -> Result<String, String> {
    let stdout = run_orca_json(&["terminal", "read", "--terminal", handle, "--json"])?;
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Không đọc được nội dung tab ORCA: {e}"))?;
    let text = val
        .get("result")
        .and_then(|r| {
            r.get("text")
                .or_else(|| r.get("content"))
                .or_else(|| r.get("output"))
        })
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(text.to_string())
}

pub fn find_google_auth_url_in_text(text: &str) -> Option<String> {
    for raw_line in text.lines() {
        for token in raw_line.split_whitespace() {
            let clean = token.trim_matches(|c: char| c == '"' || c == '\'' || c == ')' || c == '>');
            if let Some(url) = extract_google_auth_url(clean) {
                return Some(url);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_orca_account_list_payload() {
        let sample = r#"{
            "ok": true,
            "_meta": { "runtimeId": "rt-123" },
            "result": {
                "claude": { "accounts": [{"id": "c1", "email": "work@example.com"}], "activeAccountId": "c1" },
                "antigravity": {
                    "accounts": [
                        { "id": "a1", "email": "one@gmail.com" },
                        { "id": "a2", "email": "two@gmail.com" }
                    ],
                    "activeAccountId": "a2",
                    "selectedAccountId": "a2",
                    "currentAccount": { "email": "one@gmail.com" }
                }
            }
        }"#;
        let st = parse_orca_account_list_json(sample);
        assert!(st.connected);
        assert_eq!(st.runtime_id.as_deref(), Some("rt-123"));
        assert_eq!(st.antigravity_active_email.as_deref(), Some("two@gmail.com"));
        assert_eq!(st.antigravity_selected_email.as_deref(), Some("two@gmail.com"));
        assert_eq!(st.antigravity_system_email.as_deref(), Some("one@gmail.com"));
        assert_eq!(st.claude_active_label.as_deref(), Some("work@example.com"));
        assert_eq!(st.known_antigravity_emails.len(), 2);
    }

    #[test]
    fn picks_connected_antigravity_terminal() {
        let sample = r#"{
            "ok": true,
            "result": {
                "terminals": [
                    { "handle": "t_old", "title": "Shell", "connected": true, "writable": true, "lastOutputAt": 200, "agentIdentity": "" },
                    { "handle": "t_agy", "title": "AGY Tab", "connected": true, "writable": true, "lastOutputAt": 100, "agentIdentity": "antigravity", "worktreePath": "/tmp/zSD" },
                    { "handle": "t_ro", "title": "Dead", "connected": false, "writable": false, "lastOutputAt": 999, "agentIdentity": "antigravity" }
                ]
            }
        }"#;
        let chosen = pick_active_antigravity_terminal(sample).expect("must pick antigravity tab");
        assert_eq!(chosen.handle, "t_agy");
        assert_eq!(chosen.title, "AGY Tab");
    }

    #[test]
    fn extracts_oauth_url_from_terminal_read() {
        let txt = "Open browser:\n  https://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=https://antigravity.google/oauth-callback&state=abc\nPaste code:";
        let found = find_google_auth_url_in_text(txt).expect("must extract oauth url");
        assert!(found.starts_with("https://accounts.google.com/o/oauth2/"));
    }
}
