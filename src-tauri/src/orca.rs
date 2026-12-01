use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::agy_cli::configure_hidden_command;
use crate::models::OrcaAccountStatus;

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
                arr.iter().find(|item| item.get("id").and_then(|x| x.as_str()) == Some(id))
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
    let Some(bin) = find_orca_binary() else {
        return OrcaAccountStatus::default();
    };

    let mut cmd = Command::new(bin);
    cmd.args(["account", "list", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    let Ok(out) = cmd.output() else {
        return OrcaAccountStatus {
            connected: false,
            error: Some("Không thể gọi lệnh `orca`.".to_string()),
            ..Default::default()
        };
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    if stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return OrcaAccountStatus {
            connected: false,
            error: if stderr.is_empty() { None } else { Some(stderr) },
            ..Default::default()
        };
    }

    parse_orca_account_list_json(&stdout)
}

pub fn select_orca_antigravity_account(email: &str) -> Result<OrcaAccountStatus, String> {
    let bin = find_orca_binary().ok_or_else(|| "Không tìm thấy `orca` CLI.".to_string())?;
    let mut cmd = Command::new(bin);
    cmd.args([
        "account",
        "select",
        "--agent",
        "antigravity",
        "--account",
        email,
        "--json",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    let out = cmd
        .output()
        .map_err(|e| format!("Không thể chạy `orca account select`: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Err(if !err.is_empty() { err } else { stdout });
    }
    Ok(fetch_orca_account_status())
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
}
