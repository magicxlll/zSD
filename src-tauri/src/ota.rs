use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::agy_cli::configure_hidden_command;
use crate::credentials::now_ms;
use crate::models::OtaUpdateInfo;

const GITHUB_LATEST_API: &str = "https://api.github.com/repos/magicxlll/zSD/releases/latest";

fn parse_semver_tuple(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches('v').split('-').next()?;
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

pub fn select_platform_asset<'a>(assets: &'a [serde_json::Value], os: &str) -> Option<&'a serde_json::Value> {
    let names: Vec<(&serde_json::Value, String)> = assets
        .iter()
        .filter_map(|a| {
            let n = a.get("name")?.as_str()?.to_string();
            Some((a, n))
        })
        .collect();

    if os == "windows" {
        if let Some((a, _)) = names.iter().find(|(_, n)| n.ends_with("-setup.exe")) {
            return Some(a);
        }
        if let Some((a, _)) = names.iter().find(|(_, n)| n.ends_with(".msi")) {
            return Some(a);
        }
        if let Some((a, _)) = names.iter().find(|(_, n)| n.ends_with(".exe")) {
            return Some(a);
        }
    } else if os == "macos" {
        if let Some((a, _)) = names.iter().find(|(_, n)| n.ends_with("_aarch64.dmg")) {
            return Some(a);
        }
        if let Some((a, _)) = names.iter().find(|(_, n)| n.ends_with(".dmg")) {
            return Some(a);
        }
    }
    None
}

pub fn parse_github_release_json(raw: &str, current_version: &str, os: &str) -> OtaUpdateInfo {
    let ts = now_ms();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        return OtaUpdateInfo {
            checked_at_ms: ts,
            current_version: current_version.to_string(),
            error: Some("Không phân tích được phản hồi GitHub Releases.".to_string()),
            ..Default::default()
        };
    };

    if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
        return OtaUpdateInfo {
            checked_at_ms: ts,
            current_version: current_version.to_string(),
            error: Some(format!("GitHub API: {msg}")),
            ..Default::default()
        };
    }

    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let release_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let release_notes = val
        .get("body")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(600).collect::<String>());
    let assets = val
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let picked = select_platform_asset(&assets, os);

    OtaUpdateInfo {
        checked_at_ms: ts,
        current_version: current_version.to_string(),
        latest_version: if tag.is_empty() { None } else { Some(tag.clone()) },
        update_available: is_newer_version(current_version, &tag),
        release_url,
        asset_name: picked
            .and_then(|a| a.get("name"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        asset_size: picked.and_then(|a| a.get("size")).and_then(|v| v.as_u64()),
        download_url: picked
            .and_then(|a| a.get("browser_download_url"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        release_notes,
        error: None,
    }
}

pub fn check_latest_ota() -> OtaUpdateInfo {
    let current = env!("CARGO_PKG_VERSION");
    let mut cmd = Command::new("curl");
    cmd.args([
        "-fsSL",
        "-m",
        "8",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "User-Agent: zSD-Desktop",
        GITHUB_LATEST_API,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    match cmd.output() {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            parse_github_release_json(&text, current, std::env::consts::OS)
        }
        Ok(out) => OtaUpdateInfo {
            checked_at_ms: now_ms(),
            current_version: current.to_string(),
            error: Some(format!(
                "Kiểm tra OTA thất bại: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )),
            ..Default::default()
        },
        Err(e) => OtaUpdateInfo {
            checked_at_ms: now_ms(),
            current_version: current.to_string(),
            error: Some(format!("Không chạy được curl để kiểm tra OTA: {e}")),
            ..Default::default()
        },
    }
}

pub fn download_and_launch_ota(download_url: &str, asset_name: &str) -> Result<bool, String> {
    if !download_url.starts_with("https://github.com/magicxlll/zSD/")
        && !download_url.starts_with("https://objects.githubusercontent.com/")
        && !download_url.starts_with("https://release-assets.githubusercontent.com/")
    {
        return Err("Refused untrusted OTA download URL".to_string());
    }

    let safe_name: String = asset_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if safe_name.is_empty() {
        return Err("Tên file OTA không hợp lệ.".to_string());
    }

    let dest: PathBuf = std::env::temp_dir().join(format!("zsd-ota-{safe_name}"));
    let _ = fs::remove_file(&dest);

    let mut cmd = Command::new("curl");
    cmd.args([
        "-fSL",
        "-m",
        "120",
        "-A",
        "zSD-Desktop",
        "-o",
        &dest.to_string_lossy(),
        download_url,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    configure_hidden_command(&mut cmd);

    let out = cmd
        .output()
        .map_err(|e| format!("Lỗi tải bản cập nhật OTA: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Tải file cập nhật thất bại: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    let meta = fs::metadata(&dest).map_err(|e| format!("Không thấy file đã tải: {e}"))?;
    if meta.len() < 200_000 {
        return Err("File cập nhật tải về quá nhỏ hoặc bị lỗi.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let mut launch = Command::new("cmd");
        launch.args(["/c", "start", "", &dest.to_string_lossy()]);
        configure_hidden_command(&mut launch);
        launch
            .spawn()
            .map_err(|e| format!("Không thể khởi chạy bộ cài OTA: {e}"))?;
        // Return true => caller exits current running zSD so NSIS/MSI installer can replace binaries cleanly
        return Ok(true);
    }

    #[cfg(target_os = "macos")]
    {
        let mount_dir = std::env::temp_dir().join(format!("zsd-ota-mount-{}", now_ms()));
        let _ = fs::create_dir_all(&mount_dir);
        let attach = Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-quiet",
                "-mountpoint",
                &mount_dir.to_string_lossy(),
                &dest.to_string_lossy(),
            ])
            .output()
            .map_err(|e| format!("Không mount được file .dmg OTA: {e}"))?;

        if !attach.status.success() {
            let _ = Command::new("/usr/bin/open").arg(&dest).spawn();
            return Ok(false);
        }

        let src_app = mount_dir.join("zSD.app");
        let dst_app = PathBuf::from("/Applications/zSD.app");
        if src_app.is_dir() {
            let copy_ok = Command::new("/usr/bin/ditto")
                .args([src_app.as_os_str(), dst_app.as_os_str()])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);

            let _ = Command::new("/usr/bin/hdiutil")
                .args(["detach", "-quiet"])
                .arg(&mount_dir)
                .status();
            let _ = fs::remove_dir_all(&mount_dir);

            if copy_ok {
                let _ = Command::new("/usr/bin/open")
                    .args(["-n", "/Applications/zSD.app"])
                    .spawn();
                return Ok(true);
            }
        } else {
            let _ = Command::new("/usr/bin/hdiutil")
                .args(["detach", "-quiet"])
                .arg(&mount_dir)
                .status();
        }
        let _ = Command::new("/usr/bin/open").arg(&dest).spawn();
        Ok(false)
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = Command::new("xdg-open").arg(&dest).spawn();
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_cleanly() {
        assert!(is_newer_version("0.1.1", "v0.1.2"));
        assert!(is_newer_version("0.1.9", "v0.2.0"));
        assert!(!is_newer_version("0.1.2", "v0.1.2"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn picks_expected_platform_release_asset() {
        let sample = r#"{
            "tag_name": "v0.1.2",
            "html_url": "https://github.com/magicxlll/zSD/releases/tag/v0.1.2",
            "assets": [
                {"name": "zSD-portable.exe", "size": 5500000, "browser_download_url": "https://github.com/magicxlll/zSD/releases/download/v0.1.2/zSD-portable.exe"},
                {"name": "zSD_0.1.2_x64-setup.exe", "size": 2600000, "browser_download_url": "https://github.com/magicxlll/zSD/releases/download/v0.1.2/zSD_0.1.2_x64-setup.exe"},
                {"name": "zSD_0.1.2_aarch64.dmg", "size": 3000000, "browser_download_url": "https://github.com/magicxlll/zSD/releases/download/v0.1.2/zSD_0.1.2_aarch64.dmg"}
            ]
        }"#;
        let win = parse_github_release_json(sample, "0.1.1", "windows");
        assert!(win.update_available);
        assert_eq!(win.asset_name.as_deref(), Some("zSD_0.1.2_x64-setup.exe"));

        let mac = parse_github_release_json(sample, "0.1.1", "macos");
        assert!(mac.update_available);
        assert_eq!(mac.asset_name.as_deref(), Some("zSD_0.1.2_aarch64.dmg"));
    }
}
