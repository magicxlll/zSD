use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

use crate::credentials::now_ms;
use crate::models::{QuotaBucket, QuotaGroup, QuotaSnapshot};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

pub fn find_agy_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(target_os = "windows") {
        "agy.exe"
    } else {
        "agy"
    };

    // 1. Check standard PATH first
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // 2. Check standard Antigravity CLI install locations
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local").join("bin").join(exe_name));
        candidates.push(home.join(".gemini").join("antigravity-cli").join("bin").join(exe_name));
        candidates.push(home.join(".gemini").join("bin").join(exe_name));
    }
    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin/agy"));
        candidates.push(PathBuf::from("/usr/local/bin/agy"));
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
            let lad = PathBuf::from(local_app_data);
            candidates.push(lad.join("Programs").join("agy").join("agy.exe"));
            candidates.push(lad.join("agy").join("agy.exe"));
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

pub fn get_agy_version() -> Option<String> {
    let bin = find_agy_binary()?;
    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if err.is_empty() { None } else { Some(err) }
    } else {
        Some(text)
    }
}

pub fn run_agy_usage(custom_ca_path: Option<&str>) -> QuotaSnapshot {
    let ts = now_ms();
    let Some(bin) = find_agy_binary() else {
        return QuotaSnapshot {
            fetched_at_ms: ts,
            status: "error".to_string(),
            error: Some("Không tìm thấy lệnh `agy` trên máy.".to_string()),
            description: None,
            groups: Vec::new(),
        };
    };

    let mut cmd = Command::new(bin);
    cmd.args(["-p", "/usage", "--output-format", "json", "--print-timeout", "12s"])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .env("SSH_CONNECTION", "127.0.0.1 1 127.0.0.1 22")
        .env("SSH_CLIENT", "127.0.0.1 1 22")
        .env("SSH_TTY", "zsd-headless")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::tls_certs::apply_agy_tls_env(&mut cmd, custom_ca_path);
    configure_hidden_command(&mut cmd);

    let out = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            return QuotaSnapshot {
                fetched_at_ms: ts,
                status: "error".to_string(),
                error: Some(format!("Không thể khởi chạy `agy`: {e}")),
                description: None,
                groups: Vec::new(),
            }
        }
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(parsed) = parse_usage_stdout(&stdout, ts) {
        return parsed;
    }

    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let err_msg = extract_error_envelope(&stdout)
        .or_else(|| if stderr.is_empty() { None } else { Some(stderr) })
        .unwrap_or_else(|| format!("`agy /usage` không trả về dữ liệu (exit {:?})", out.status.code()));

    QuotaSnapshot {
        fetched_at_ms: ts,
        status: "error".to_string(),
        error: Some(err_msg),
        description: None,
        groups: Vec::new(),
    }
}

pub fn parse_usage_stdout(stdout: &str, fetched_at_ms: i64) -> Option<QuotaSnapshot> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if val.get("status").and_then(|s| s.as_str()) != Some("SUCCESS") {
            continue;
        }
        let Some(cmd) = val.get("command") else {
            continue;
        };
        if cmd.get("name").and_then(|n| n.as_str()) != Some("usage") {
            continue;
        }
        let Some(data) = cmd.get("data") else {
            continue;
        };
        let description = data
            .get("description")
            .and_then(|d| d.as_str())
            .map(|s| s.to_string());
        let raw_groups = data.get("groups").and_then(|g| g.as_array())?;

        let mut groups = Vec::new();
        for g in raw_groups {
            let Some(g_name) = g.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let g_desc = g
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.to_string());
            let mut buckets = Vec::new();
            if let Some(raw_buckets) = g.get("buckets").and_then(|b| b.as_array()) {
                for b in raw_buckets {
                    if b.get("disabled").and_then(|d| d.as_bool()) == Some(true) {
                        continue;
                    }
                    let id = b
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let name = b
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Limit")
                        .to_string();
                    let window = b
                        .get("window")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    let remaining_fraction = b
                        .get("remaining_fraction")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .clamp(0.0, 1.0);
                    let remaining_pct = (remaining_fraction * 1000.0).round() / 10.0;
                    let reset_time = b
                        .get("reset_time")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let b_desc = b
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());

                    buckets.push(QuotaBucket {
                        id,
                        name,
                        window,
                        remaining_fraction,
                        remaining_pct,
                        reset_time,
                        description: b_desc,
                    });
                }
            }
            if !buckets.is_empty() {
                groups.push(QuotaGroup {
                    name: g_name.to_string(),
                    description: g_desc,
                    buckets,
                });
            }
        }

        return Some(QuotaSnapshot {
            fetched_at_ms,
            status: "ok".to_string(),
            error: None,
            description,
            groups,
        });
    }
    None
}

fn extract_error_envelope(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if val.get("status").and_then(|s| s.as_str()) == Some("ERROR") {
                if let Some(err) = val.get("error").and_then(|e| e.as_str()) {
                    return Some(err.to_string());
                }
            }
        }
    }
    None
}

pub fn is_allowed_google_url(url: &str) -> bool {
    url.starts_with("https://accounts.google.com/")
        || url.starts_with("https://developers.google.com/")
        || url.starts_with("https://support.google.com/")
}

pub fn is_allowed_external_url(url: &str) -> bool {
    is_allowed_google_url(url)
        || url.starts_with("https://elink-config.github.io")
        || url.starts_with("http://127.0.0.1:")
}

pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    if !is_allowed_external_url(url) {
        return Err("Refused disallowed external URL".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        // PowerShell Start-Process uses ShellExecuteEx cleanly without cmd.exe `&` parsing or rundll32 length limits
        let ps_script = format!("Start-Process -FilePath '{}'", url.replace('\'', "''"));
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps_script]);
        configure_hidden_command(&mut cmd);
        if cmd.spawn().is_ok() {
            return Ok(());
        }
        let mut fallback = Command::new("rundll32");
        fallback.args(["url.dll,FileProtocolHandler", url]);
        configure_hidden_command(&mut fallback);
        fallback
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
        return Ok(());
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open browser: {e}"))?;
        Ok(())
    }
}

pub fn extract_google_auth_url(line: &str) -> Option<String> {
    let idx = line.find("https://accounts.google.com/o/oauth2/")?;
    let url = line[idx..]
        .split(|c: char| c.is_whitespace() || c == '\x1b' || c == '"' || c == '\'')
        .next()
        .unwrap_or("")
        .trim();
    if url.contains("response_type=code")
        && (url.contains("antigravity.google/oauth-callback")
            || url.contains("antigravity.google%2Foauth-callback")
            || url.contains("antigravity.google%2foauth-callback"))
    {
        Some(url.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_official_agy_usage_json() {
        let sample = r#"{"conversation_id":"","status":"SUCCESS","num_turns":0,"usage":{"total_tokens":0},"command":{"name":"usage","data":{"description":"Pool limits","groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.8489,"reset_time":"2026-12-08T07:54:07Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1,"reset_time":"2026-12-01T20:19:23Z"}]}]}}}"#;
        let parsed = parse_usage_stdout(sample, 1000).expect("must parse usage json");
        assert_eq!(parsed.status, "ok");
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0].buckets.len(), 2);
        assert_eq!(parsed.groups[0].buckets[0].remaining_pct, 84.9);
        assert_eq!(parsed.groups[0].buckets[1].remaining_pct, 100.0);
    }

    #[test]
    fn extracts_google_oauth_url_inline() {
        let noisy = "  Open: https://accounts.google.com/o/oauth2/auth?response_type=code&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&state=abc\x1b[0m\n";
        let extracted = extract_google_auth_url(noisy).unwrap();
        assert!(extracted.starts_with("https://accounts.google.com/o/oauth2/"));
        assert!(extracted.contains("response_type=code"));
    }

    #[test]
    fn validates_allowed_google_verification_urls() {
        assert!(is_allowed_google_url("https://accounts.google.com/v3/signin/continue?plt=abc"));
        assert!(is_allowed_google_url("https://developers.google.com/gemini-code-assist/auth/auth_success_gemini"));
        assert!(is_allowed_google_url("https://support.google.com/accounts/answer/123"));
        assert!(!is_allowed_google_url("http://accounts.google.com/v3/signin/continue"));
        assert!(!is_allowed_google_url("https://evil.example.com/phish"));
    }

    #[test]
    fn validates_allowed_external_urls() {
        assert!(is_allowed_external_url("https://elink-config.github.io/"));
        assert!(is_allowed_external_url("http://127.0.0.1:45678/?token=abc"));
        assert!(is_allowed_external_url("https://accounts.google.com/v3/signin/continue"));
        assert!(!is_allowed_external_url("http://evil.com"));
        assert!(!is_allowed_external_url("https://evil.com"));
        assert!(!is_allowed_external_url("file:///etc/passwd"));
    }
}
