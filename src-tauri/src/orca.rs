use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::agy_cli::{configure_hidden_command, extract_google_auth_url};
use crate::models::{OrcaAccountStatus, OrcaEnvInfo, OrcaLiveAgent, OrcaSearchHit};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrcaTerminalInfo {
    pub handle: String,
    pub title: String,
    pub worktree_path: String,
    pub pane_key: Option<String>,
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

fn clean_env_opt(env_sel: Option<&str>) -> Option<&str> {
    env_sel
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("local"))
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

pub fn parse_orca_environments_json(raw: &str) -> Vec<OrcaEnvInfo> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return Vec::new();
    };
    let Some(arr) = val
        .get("result")
        .and_then(|r| r.get("environments"))
        .and_then(|e| e.as_array())
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.trim().to_string();
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .trim()
                .to_string();
            if id.is_empty() {
                None
            } else {
                Some(OrcaEnvInfo { id, name })
            }
        })
        .collect()
}

pub fn fetch_orca_environments() -> Vec<OrcaEnvInfo> {
    let Ok(stdout) = run_orca_json(&["environment", "list", "--json"]) else {
        return Vec::new();
    };
    parse_orca_environments_json(&stdout)
}

pub fn parse_orca_agents_and_terminals_json(
    agents_raw: &str,
    terminals_raw: Option<&str>,
) -> Vec<OrcaLiveAgent> {
    let mut pane_to_handle = std::collections::HashMap::<String, String>::new();
    let mut worktree_to_handle = std::collections::HashMap::<String, String>::new();

    if let Some(traw) = terminals_raw {
        if let Ok(tval) = serde_json::from_str::<serde_json::Value>(traw.trim()) {
            if let Some(tlist) = tval
                .get("result")
                .and_then(|r| r.get("terminals"))
                .and_then(|t| t.as_array())
            {
                for t in tlist {
                    let connected = t.get("connected").and_then(|v| v.as_bool()).unwrap_or(false);
                    let writable = t.get("writable").and_then(|v| v.as_bool()).unwrap_or(false);
                    let handle = t.get("handle").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if !connected || !writable || handle.is_empty() {
                        continue;
                    }
                    let wid = t.get("worktreeId").and_then(|v| v.as_str()).unwrap_or("");
                    let tid = t.get("tabId").and_then(|v| v.as_str()).unwrap_or("");
                    let lid = t.get("leafId").and_then(|v| v.as_str()).unwrap_or("");
                    if !tid.is_empty() && !lid.is_empty() {
                        pane_to_handle.insert(format!("{tid}:{lid}"), handle.to_string());
                    }
                    if !wid.is_empty() {
                        worktree_to_handle
                            .entry(wid.to_string())
                            .or_insert_with(|| handle.to_string());
                    }
                }
            }
        }
    }

    let Ok(aval) = serde_json::from_str::<serde_json::Value>(agents_raw.trim()) else {
        return Vec::new();
    };
    let Some(list) = aval
        .get("result")
        .and_then(|r| r.get("agents"))
        .and_then(|a| a.as_array())
    else {
        return Vec::new();
    };

    list.iter()
        .map(|item| {
            let pane_key = item.get("paneKey").and_then(|v| v.as_str()).unwrap_or("");
            let wid = item.get("worktreeId").and_then(|v| v.as_str()).unwrap_or("");
            let handle = pane_to_handle
                .get(pane_key)
                .cloned()
                .or_else(|| worktree_to_handle.get(wid).cloned());

            OrcaLiveAgent {
                orca_session_id: item
                    .get("orcaSessionId")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                terminal_handle: handle,
                kind: item
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("terminal")
                    .to_string(),
                agent: item
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string(),
                state: item
                    .get("state")
                    .and_then(|v| v.as_str())
                    .unwrap_or("done")
                    .to_string(),
                workspace: item
                    .get("workspace")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                repo: item
                    .get("repo")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                last_message: item
                    .get("lastAssistantMessage")
                    .and_then(|v| v.as_str())
                    .map(|s| s.chars().take(120).collect()),
                updated_at: item.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0),
            }
        })
        .collect()
}

pub fn fetch_orca_live_agents(env_sel: Option<&str>) -> Vec<OrcaLiveAgent> {
    let mut agent_args = vec!["agent", "list", "--json"];
    let mut term_args = vec!["terminal", "list", "--json"];
    if let Some(env_name) = clean_env_opt(env_sel) {
        agent_args.splice(2..2, ["--environment", env_name]);
        term_args.splice(2..2, ["--environment", env_name]);
    }
    let Ok(agents_raw) = run_orca_json(&agent_args) else {
        return Vec::new();
    };
    let terms_raw = run_orca_json(&term_args).ok();
    parse_orca_agents_and_terminals_json(&agents_raw, terms_raw.as_deref())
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
    let val: serde_json::Value =
        serde_json::from_str(stdout.trim()).map_err(|e| format!("Lỗi đọc kết quả ORCA: {e}"))?;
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
        let tid = item.get("tabId").and_then(|v| v.as_str()).unwrap_or("");
        let lid = item.get("leafId").and_then(|v| v.as_str()).unwrap_or("");
        let pane_key = if !tid.is_empty() && !lid.is_empty() {
            Some(format!("{tid}:{lid}"))
        } else {
            None
        };
        let last_out = item
            .get("lastOutputAt")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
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
                    pane_key,
                },
            ));
        }
    }
    best.map(|b| b.1)
}

pub fn find_active_antigravity_terminal_in_env(
    env_sel: Option<&str>,
) -> Result<OrcaTerminalInfo, String> {
    if let Some(env_name) = clean_env_opt(env_sel) {
        if let Ok(active_out) = run_orca_json(&[
            "terminal",
            "list",
            "--worktree",
            "active",
            "--environment",
            env_name,
            "--json",
        ]) {
            if let Some(t) = pick_active_antigravity_terminal(&active_out) {
                return Ok(t);
            }
        }
        let all_out = run_orca_json(&["terminal", "list", "--environment", env_name, "--json"])?;
        return pick_active_antigravity_terminal(&all_out).ok_or_else(|| {
            format!("Không tìm thấy tab terminal sẵn sàng trên ORCA ({env_name}).")
        });
    }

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

#[allow(dead_code)]
pub fn find_active_antigravity_terminal() -> Result<OrcaTerminalInfo, String> {
    find_active_antigravity_terminal_in_env(None)
}

pub fn send_to_orca_terminal_in_env(
    env_sel: Option<&str>,
    handle: &str,
    text: &str,
    press_enter: bool,
) -> Result<(), String> {
    let mut args = vec!["terminal", "send", "--terminal", handle, "--text", text];
    if press_enter {
        args.push("--enter");
    }
    if let Some(env_name) = clean_env_opt(env_sel) {
        args.push("--environment");
        args.push(env_name);
    }
    args.push("--json");
    let stdout = run_orca_json(&args)?;
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .or_else(|| {
                    val.get("error")
                        .and_then(|e| e.get("message"))
                        .and_then(|m| m.as_str())
                })
                .unwrap_or("Không gửi được lệnh tới tab ORCA");
            return Err(err.to_string());
        }
    }
    Ok(())
}

pub fn send_to_orca_terminal(handle: &str, text: &str, press_enter: bool) -> Result<(), String> {
    send_to_orca_terminal_in_env(None, handle, text, press_enter)
}

pub fn focus_orca_tab_in_env(env_sel: Option<&str>, handle: &str) -> Result<(), String> {
    let mut args = vec!["terminal", "switch", "--terminal", handle];
    if let Some(env_name) = clean_env_opt(env_sel) {
        args.push("--environment");
        args.push(env_name);
    }
    args.push("--json");
    let _ = run_orca_json(&args)?;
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

pub fn parse_orca_search_json(raw: &str) -> Vec<OrcaSearchHit> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return Vec::new();
    };
    let arr = val
        .get("result")
        .and_then(|r| r.get("hits").or_else(|| r.get("results")).or_else(|| r.get("sessions")))
        .and_then(|v| v.as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| OrcaSearchHit {
            session_id: item
                .get("sessionId")
                .or_else(|| item.get("conversationId"))
                .or_else(|| item.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            agent: item
                .get("agent")
                .and_then(|v| v.as_str())
                .unwrap_or("agy")
                .to_string(),
            title: item
                .get("title")
                .or_else(|| item.get("workspaceName"))
                .and_then(|v| v.as_str())
                .unwrap_or("Session")
                .to_string(),
            snippet: item
                .get("snippet")
                .or_else(|| item.get("preview"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .chars()
                .take(140)
                .collect(),
            updated_at: item
                .get("updatedAt")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            workspace: item
                .get("path")
                .or_else(|| item.get("workspace"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        })
        .collect()
}

pub fn search_orca_sessions(query: &str, env_sel: Option<&str>) -> Result<Vec<OrcaSearchHit>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["search", q, "--limit", "15", "--json"];
    if let Some(env_name) = clean_env_opt(env_sel) {
        args.splice(4..4, ["--environment", env_name]);
    }
    let stdout = run_orca_json(&args)?;
    Ok(parse_orca_search_json(&stdout))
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
    fn parses_orca_live_agents_and_matches_terminal() {
        let agents = r#"{
            "ok": true,
            "result": {
                "agents": [{
                    "orcaSessionId": "s-1",
                    "kind": "terminal",
                    "agent": "antigravity",
                    "state": "working",
                    "workspace": "main",
                    "repo": "zSD",
                    "paneKey": "tab1:leaf1",
                    "updatedAt": 1000
                }]
            }
        }"#;
        let terms = r#"{
            "ok": true,
            "result": {
                "terminals": [{
                    "handle": "term_abc",
                    "tabId": "tab1",
                    "leafId": "leaf1",
                    "connected": true,
                    "writable": true
                }]
            }
        }"#;
        let list = parse_orca_agents_and_terminals_json(agents, Some(terms));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].terminal_handle.as_deref(), Some("term_abc"));
        assert_eq!(list[0].state, "working");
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
