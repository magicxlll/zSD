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
    pub orca_env: Option<String>,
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
        if let Ok(program_files) = env::var("PROGRAMFILES") {
            let pf = PathBuf::from(program_files);
            candidates.push(pf.join("Orca").join("resources").join("bin").join("orca.exe"));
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

fn is_antigravity_agent_label(label: &str) -> bool {
    let low = label.trim().to_ascii_lowercase();
    low == "antigravity" || low == "agy" || low.contains("antigravity") || low.contains("gemini")
}

fn is_other_cli_agent_label(label: &str) -> bool {
    let low = label.trim().to_ascii_lowercase();
    matches!(low.as_str(), "claude" | "claude-code" | "codex" | "opencode" | "devin")
}

fn preview_looks_like_agy(preview: &str) -> bool {
    let low = preview.to_ascii_lowercase();
    low.contains("gem 7d")
        || low.contains("gem 5h")
        || low.contains("individual quota")
        || low.contains("/logout")
        || low.contains("/usage")
        || low.contains("antigravity")
        || low.contains("agy ")
        || low.contains("claude / 3p")
        || low.contains("auto mode:")
        || low.contains("shift+tab to cycle")
        || low.contains("orchestrator (")
        || low.contains("gemini 4 ")
}

fn pick_active_antigravity_terminal_with_agents(
    raw: &str,
    agents_raw: Option<&str>,
) -> Option<(bool, OrcaTerminalInfo)> {
    let val = serde_json::from_str::<serde_json::Value>(raw.trim()).ok()?;
    let list = val
        .get("result")
        .and_then(|r| r.get("terminals"))
        .and_then(|t| t.as_array())?;

    let mut agy_pane_keys = std::collections::HashSet::<String>::new();
    if let Some(a_raw) = agents_raw {
        if let Ok(aval) = serde_json::from_str::<serde_json::Value>(a_raw.trim()) {
            if let Some(arr) = aval
                .get("result")
                .and_then(|r| r.get("agents"))
                .and_then(|a| a.as_array())
            {
                for item in arr {
                    let agent = item.get("agent").and_then(|v| v.as_str()).unwrap_or("");
                    if is_antigravity_agent_label(agent) {
                        if let Some(pk) = item.get("paneKey").and_then(|v| v.as_str()) {
                            let clean = pk.trim();
                            if !clean.is_empty() {
                                agy_pane_keys.insert(clean.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut best: Option<(i128, bool, OrcaTerminalInfo)> = None;
    for item in list {
        let connected = item.get("connected").and_then(|v| v.as_bool()).unwrap_or(false);
        let orphaned = item.get("orphaned").and_then(|v| v.as_bool()).unwrap_or(false);
        if !connected || orphaned {
            continue;
        }
        let handle = item.get("handle").and_then(|v| v.as_str()).unwrap_or("").trim();
        if handle.is_empty() {
            continue;
        }
        let tid = item.get("tabId").and_then(|v| v.as_str()).unwrap_or("");
        let lid = item.get("leafId").and_then(|v| v.as_str()).unwrap_or("");
        let pane_key = if !tid.is_empty() && !lid.is_empty() {
            Some(format!("{tid}:{lid}"))
        } else {
            None
        };

        let agent_id = item
            .get("agentIdentity")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let matches_agent_id = is_antigravity_agent_label(agent_id);
        let matches_agent_list = pane_key
            .as_ref()
            .map(|k| agy_pane_keys.contains(k))
            .unwrap_or(false);
        if is_other_cli_agent_label(agent_id) && !matches_agent_list {
            continue;
        }

        let preview = item.get("preview").and_then(|v| v.as_str()).unwrap_or("");
        let matches_preview = preview_looks_like_agy(preview);
        let is_explicit_agy = matches_agent_id || matches_agent_list || matches_preview;

        let writable_tier: i128 = match item.get("writable").and_then(|v| v.as_bool()) {
            Some(true) => 2,
            None => 1,
            Some(false) => 0,
        };
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                let wt = item
                    .get("worktreePath")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                std::path::Path::new(wt)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("ORCA Tab")
                    .to_string()
            });
        let worktree_path = item
            .get("worktreePath")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let last_out = item
            .get("lastOutputAt")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i128;

        let score = writable_tier * 100_000_000_000_000_000_i128
            + if matches_agent_id || matches_agent_list {
                10_000_000_000_000_000_i128
            } else {
                0
            }
            + if matches_preview {
                1_000_000_000_000_000_i128
            } else {
                0
            }
            + last_out;

        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((
                score,
                is_explicit_agy,
                OrcaTerminalInfo {
                    handle: handle.to_string(),
                    title,
                    worktree_path,
                    pane_key,
                },
            ));
        }
    }
    best.map(|(_, explicit, info)| (explicit, info))
}

#[allow(dead_code)]
pub fn pick_active_antigravity_terminal(raw: &str) -> Option<OrcaTerminalInfo> {
    pick_active_antigravity_terminal_with_agents(raw, None).map(|(_, info)| info)
}

fn find_terminal_in_env_inner(
    env_sel: Option<&str>,
) -> Result<(bool, OrcaTerminalInfo), String> {
    let clean_env = clean_env_opt(env_sel);
    let agents_out = {
        let mut args = vec!["agent", "list", "--json"];
        if let Some(env_name) = clean_env {
            args.splice(2..2, ["--environment", env_name]);
        }
        run_orca_json(&args).ok()
    };

    let mut active_fallback: Option<OrcaTerminalInfo> = None;
    let active_out = {
        let mut args = vec!["terminal", "list", "--worktree", "active", "--json"];
        if let Some(env_name) = clean_env {
            args.splice(4..4, ["--environment", env_name]);
        }
        run_orca_json(&args).ok()
    };
    if let Some(raw) = active_out.as_deref() {
        if let Some((explicit, t)) =
            pick_active_antigravity_terminal_with_agents(raw, agents_out.as_deref())
        {
            if explicit {
                return Ok((true, t));
            }
            active_fallback = Some(t);
        }
    }

    let mut all_args = vec!["terminal", "list", "--json"];
    if let Some(env_name) = clean_env {
        all_args.splice(2..2, ["--environment", env_name]);
    }
    let all_out = run_orca_json(&all_args)?;
    if let Some((explicit, t)) =
        pick_active_antigravity_terminal_with_agents(&all_out, agents_out.as_deref())
    {
        if explicit || active_fallback.is_none() {
            return Ok((explicit, t));
        }
    }
    if let Some(t) = active_fallback {
        return Ok((false, t));
    }
    Err(match clean_env {
        Some(env_name) => {
            format!("Không tìm thấy tab terminal sẵn sàng trên ORCA ({env_name}).")
        }
        None => "Không tìm thấy tab terminal Antigravity nào đang mở & sẵn sàng trên ORCA."
            .to_string(),
    })
}

pub fn find_active_antigravity_terminal_in_env(
    env_sel: Option<&str>,
) -> Result<OrcaTerminalInfo, String> {
    find_terminal_in_env_inner(env_sel).map(|(_, t)| t)
}

pub fn find_active_antigravity_terminal_smart(
    preferred_env: Option<&str>,
) -> Result<(Option<String>, OrcaTerminalInfo), String> {
    let mut candidates: Vec<Option<String>> = vec![None];
    if let Some(pref) = clean_env_opt(preferred_env) {
        candidates.push(Some(pref.to_string()));
    }
    for env in fetch_orca_environments() {
        if !candidates
            .iter()
            .any(|c| c.as_deref() == Some(env.id.as_str()))
        {
            candidates.push(Some(env.id));
        }
    }

    let mut fallback: Option<(Option<String>, OrcaTerminalInfo)> = None;
    let mut last_err: Option<String> = None;
    for env_opt in candidates {
        match find_terminal_in_env_inner(env_opt.as_deref()) {
            Ok((true, term)) => return Ok((env_opt, term)),
            Ok((false, term)) => {
                if fallback.is_none() {
                    fallback = Some((env_opt, term));
                }
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }
    if let Some(found) = fallback {
        return Ok(found);
    }
    Err(last_err.unwrap_or_else(|| {
        "Không tìm thấy tab terminal Antigravity nào đang mở & sẵn sàng trên ORCA.".to_string()
    }))
}

#[allow(dead_code)]
pub fn find_active_antigravity_terminal() -> Result<OrcaTerminalInfo, String> {
    find_active_antigravity_terminal_in_env(None)
}

fn extract_orca_error_string(stdout: &str) -> Option<(Option<String>, String)> {
    let val = serde_json::from_str::<serde_json::Value>(stdout.trim()).ok()?;
    if val.get("ok").and_then(|v| v.as_bool()) != Some(false) {
        return None;
    }
    let err_obj = val.get("error");
    let code = err_obj
        .and_then(|e| e.get("code"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let msg = err_obj
        .and_then(|v| v.as_str())
        .or_else(|| err_obj.and_then(|e| e.get("message")).and_then(|m| m.as_str()))
        .unwrap_or("Không gửi được lệnh tới tab ORCA")
        .to_string();
    Some((code, msg))
}

fn run_orca_terminal_send(
    env_sel: Option<&str>,
    handle: &str,
    text: Option<&str>,
    press_enter: bool,
) -> Result<(), (Option<String>, String)> {
    let mut args = vec!["terminal", "send", "--terminal", handle];
    if let Some(t) = text {
        args.push("--text");
        args.push(t);
    }
    if press_enter {
        args.push("--enter");
    }
    if let Some(env_name) = clean_env_opt(env_sel) {
        args.push("--environment");
        args.push(env_name);
    }
    args.push("--json");
    let stdout = run_orca_json(&args).map_err(|e| (None, e))?;
    if let Some((code, msg)) = extract_orca_error_string(&stdout) {
        return Err((code, msg));
    }
    Ok(())
}

/// ORCA blocks combined `--text` + `--enter` whenever a permission, trust, or OAuth prompt is open
/// (`agent_prompt_blocked`). Sending raw text first and `--enter` separately satisfies ORCA's human-input rule.
pub fn send_to_orca_terminal_separate_in_env(
    env_sel: Option<&str>,
    handle: &str,
    text: &str,
) -> Result<(), String> {
    if !text.is_empty() {
        run_orca_terminal_send(env_sel, handle, Some(text), false)
            .map_err(|(_, msg)| msg)?;
        std::thread::sleep(std::time::Duration::from_millis(90));
    }
    run_orca_terminal_send(env_sel, handle, None, true).map_err(|(_, msg)| msg)
}

pub fn send_to_orca_terminal_in_env(
    env_sel: Option<&str>,
    handle: &str,
    text: &str,
    press_enter: bool,
) -> Result<(), String> {
    match run_orca_terminal_send(env_sel, handle, Some(text), press_enter) {
        Ok(()) => Ok(()),
        Err((code, msg))
            if press_enter
                && (code.as_deref() == Some("agent_prompt_blocked")
                    || msg.contains("agent_prompt_blocked")) =>
        {
            send_to_orca_terminal_separate_in_env(env_sel, handle, text)
        }
        Err((_, msg)) => Err(msg),
    }
}

/// Exits a running `agy` CLI cleanly back to shell without closing bare shells (`\x04` would close bash/zsh).
pub fn exit_running_agy_in_orca_terminal(env_sel: Option<&str>, handle: &str) -> Result<(), String> {
    let _ = run_orca_terminal_send(env_sel, handle, Some("\x03"), false);
    std::thread::sleep(std::time::Duration::from_millis(180));
    let _ = run_orca_terminal_send(env_sel, handle, Some("\x03"), false);
    std::thread::sleep(std::time::Duration::from_millis(650));
    Ok(())
}

pub fn create_orca_agy_tab_in_env(
    env_sel: Option<&str>,
    command: &str,
    title: Option<&str>,
) -> Result<OrcaTerminalInfo, String> {
    let clean_env = clean_env_opt(env_sel);
    let build_and_run = |with_active_wt: bool| -> Result<String, String> {
        let mut args = vec!["terminal", "create"];
        if with_active_wt {
            args.push("--worktree");
            args.push("active");
        }
        args.push("--command");
        args.push(command);
        args.push("--focus");
        args.push("--keep-open");
        if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
            args.push("--title");
            args.push(t);
        }
        if let Some(env_name) = clean_env {
            args.push("--environment");
            args.push(env_name);
        }
        args.push("--json");
        let stdout = run_orca_json(&args)?;
        if let Some((_, err)) = extract_orca_error_string(&stdout) {
            return Err(err);
        }
        Ok(stdout)
    };

    let stdout = build_and_run(true).or_else(|_| build_and_run(false))?;
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Không parse được kết quả tạo tab ORCA: {e}"))?;
    let term_obj = val
        .get("result")
        .and_then(|r| r.get("terminal"))
        .unwrap_or_else(|| val.get("result").unwrap_or(&val));
    let handle = term_obj
        .get("handle")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if handle.is_empty() {
        return Err("ORCA không trả về handle tab terminal mới.".to_string());
    }
    let resolved_title = term_obj
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| title.unwrap_or("ORCA Tab").to_string());
    let worktree_path = term_obj
        .get("worktreePath")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let tid = term_obj.get("tabId").and_then(|v| v.as_str()).unwrap_or("");
    let lid = term_obj.get("leafId").and_then(|v| v.as_str()).unwrap_or("");
    let pane_key = if !tid.is_empty() && !lid.is_empty() {
        Some(format!("{tid}:{lid}"))
    } else {
        None
    };
    Ok(OrcaTerminalInfo {
        handle,
        title: resolved_title,
        worktree_path,
        pane_key,
    })
}

#[allow(dead_code)]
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

fn extract_terminal_read_text(val: &serde_json::Value) -> String {
    let result = match val.get("result") {
        Some(r) => r,
        None => return String::new(),
    };
    if let Some(tail) = result
        .get("terminal")
        .and_then(|t| t.get("tail"))
        .and_then(|v| v.as_array())
    {
        let lines: Vec<&str> = tail.iter().filter_map(|v| v.as_str()).collect();
        if !lines.is_empty() {
            return lines.join("\n");
        }
    }
    result
        .get("text")
        .or_else(|| result.get("content"))
        .or_else(|| result.get("output"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

pub fn read_orca_terminal_text_in_env(
    env_sel: Option<&str>,
    handle: &str,
) -> Result<String, String> {
    let clean_env = clean_env_opt(env_sel);
    let mut screen_args = vec!["terminal", "read", "--terminal", handle, "--screen", "--json"];
    if let Some(env_name) = clean_env {
        screen_args.splice(5..5, ["--environment", env_name]);
    }
    if let Ok(stdout) = run_orca_json(&screen_args) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
            let txt = extract_terminal_read_text(&val);
            if !txt.trim().is_empty() {
                return Ok(txt);
            }
        }
    }

    let mut args = vec!["terminal", "read", "--terminal", handle, "--json"];
    if let Some(env_name) = clean_env {
        args.splice(4..4, ["--environment", env_name]);
    }
    let stdout = run_orca_json(&args)?;
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("Không đọc được nội dung tab ORCA: {e}"))?;
    Ok(extract_terminal_read_text(&val))
}

#[allow(dead_code)]
pub fn read_orca_terminal_text(handle: &str) -> Result<String, String> {
    read_orca_terminal_text_in_env(None, handle)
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
    let lines: Vec<&str> = text.lines().collect();
    for (idx, raw_line) in lines.iter().enumerate() {
        for token in raw_line.split_whitespace() {
            let clean = token.trim_matches(|c: char| c == '"' || c == '\'' || c == ')' || c == '>');
            if let Some(url) = extract_google_auth_url(clean) {
                return Some(url);
            }
        }
        // Reassemble OAuth URLs wrapped across multiple narrow terminal lines
        if let Some(pos) = raw_line.find("https://accounts.google.com/o/oauth2/") {
            let mut joined = raw_line[pos..].trim().to_string();
            for cont in lines.iter().skip(idx + 1).take(10) {
                let c = cont.trim();
                if c.is_empty() || c.contains(' ') || c.starts_with("Then ") || c.starts_with("Paste ") {
                    break;
                }
                joined.push_str(c);
                if let Some(url) = extract_google_auth_url(&joined) {
                    return Some(url);
                }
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
    fn picks_antigravity_terminal_via_preview_when_identity_missing() {
        let sample = r#"{
            "ok": true,
            "result": {
                "terminals": [
                    { "handle": "t_sh", "title": "", "worktreePath": "/tmp/zSD", "connected": true, "writable": true, "lastOutputAt": 500, "preview": "PS C:\\zSD>" },
                    { "handle": "t_agy_win", "title": "", "worktreePath": "/tmp/zSD", "connected": true, "writable": true, "lastOutputAt": 300, "preview": "◆ meomeopro001 | Gem 7d 74% · Gem 5h 1%" }
                ]
            }
        }"#;
        let chosen = pick_active_antigravity_terminal(sample).expect("must pick via agy preview");
        assert_eq!(chosen.handle, "t_agy_win");
        assert_eq!(chosen.title, "zSD");
    }

    #[test]
    fn picks_antigravity_terminal_via_default_agy_footer_preview() {
        let sample = r#"{
            "ok": true,
            "result": {
                "terminals": [
                    { "handle": "t_sh", "title": "", "worktreePath": "/tmp/zSD", "connected": true, "writable": true, "lastOutputAt": 500, "preview": "zsh %" },
                    { "handle": "t_agy_def", "title": "", "worktreePath": "/tmp/zSD", "connected": true, "writable": true, "lastOutputAt": 300, "preview": "> Auto mode: edits & safe commands auto-approved (shift+tab to cycle)\nOrchestrator (Neon)" }
                ]
            }
        }"#;
        let chosen = pick_active_antigravity_terminal(sample).expect("must pick via default agy footer");
        assert_eq!(chosen.handle, "t_agy_def");
    }

    #[test]
    fn extracts_oauth_url_from_terminal_read() {
        let txt = "Open browser:\n  https://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=https://antigravity.google/oauth-callback&state=abc\nPaste code:";
        let found = find_google_auth_url_in_text(txt).expect("must extract oauth url");
        assert!(found.starts_with("https://accounts.google.com/o/oauth2/"));
    }

    #[test]
    fn extracts_wrapped_oauth_url_from_terminal_read() {
        let txt = "Open browser:\n  https://accounts.google.com/o/oauth2/auth?client_id=123\n  &redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback\n  &response_type=code&state=xyz\n\nThen paste code:";
        let found = find_google_auth_url_in_text(txt).expect("must unwrap multi-line oauth url");
        assert!(found.contains("response_type=code"));
        assert!(found.ends_with("&state=xyz"));
    }

    #[test]
    fn extracts_terminal_tail_lines_from_screen_json() {
        let json: serde_json::Value = serde_json::from_str(
            r#"{"ok":true,"result":{"terminal":{"handle":"t1","tail":["line1","line2"]}}}"#,
        )
        .unwrap();
        assert_eq!(extract_terminal_read_text(&json), "line1\nline2");
    }
}
