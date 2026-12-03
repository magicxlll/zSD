use std::fs;
use std::path::PathBuf;

use crate::credentials::{app_data_dir, gemini_cli_dir};
use crate::models::DashboardState;

const STATUSLINE_MARKER: &str = "zsd-statusline.mjs";
const LEGACY_STATUSLINE_MARKER: &str = "agy-meter-statusline.mjs";

const STATUSLINE_SCRIPT: &str = r#"#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const cfgDir = process.platform === 'win32'
  ? path.join(process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming'), 'zSD')
  : process.platform === 'darwin'
    ? path.join(os.homedir(), 'Library', 'Application Support', 'zSD')
    : path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'zSD');

function fmtReset(iso, fallback) {
  if (iso) {
    const ms = Date.parse(iso) - Date.now();
    if (!Number.isNaN(ms)) {
      if (ms <= 0) return 'now';
      const minsTotal = Math.floor(ms / 60000);
      const hours = Math.floor(minsTotal / 60);
      const mins = minsTotal % 60;
      if (hours >= 24) return `${Math.floor(hours / 24)}d${hours % 24}h`;
      if (hours > 0) return `${hours}h${mins}m`;
      return `${mins}m`;
    }
  }
  return fallback || '';
}

const cacheFile = path.join(cfgDir, 'statusline-cache.json');
try {
  const raw = fs.readFileSync(cacheFile, 'utf8');
  const data = JSON.parse(raw);
  const label = data.activeLabel || data.activeEmail || 'agy';
  const pools = Array.isArray(data.pools) ? data.pools : [];
  const summary = pools.map(p => `${p.tag} ${p.pct}%`).join(' · ');
  const resetTxt = fmtReset(data.nextResetIso, data.nextReset);
  const reset = resetTxt ? ` ↻ ${resetTxt}` : '';
  const line = summary ? `> ${label} | ${summary}${reset}` : `> ${label}`;
  process.stdout.write(line);
} catch {
  // Silent fallback when zSD cache has not been written yet
}
"#;

pub fn is_zsd_or_legacy_statusline_cmd(cmd: &str) -> bool {
    cmd.contains(STATUSLINE_MARKER) || cmd.contains(LEGACY_STATUSLINE_MARKER)
}

pub fn statusline_script_path() -> Result<PathBuf, String> {
    Ok(app_data_dir()?.join(STATUSLINE_MARKER))
}

pub fn write_statusline_cache(state: &DashboardState) {
    let Ok(dir) = app_data_dir() else {
        return;
    };
    let active = state
        .active_account_id
        .as_ref()
        .and_then(|id| state.accounts.iter().find(|a| &a.id == id))
        .or_else(|| state.accounts.first());

    let mut pools = Vec::new();
    let mut next_reset: Option<String> = None;
    let mut next_reset_iso: Option<String> = None;

    if let Some(acc) = active {
        if let Some(q) = &acc.last_quota {
            for g in &q.groups {
                for b in &g.buckets {
                    let short_group = if g.name.to_lowercase().contains("gemini") {
                        "Gem"
                    } else if g.name.to_lowercase().contains("claude") {
                        "3P"
                    } else {
                        g.name.split_whitespace().next().unwrap_or("Pool")
                    };
                    let win = if b.window == "5h" { "5h" } else { "7d" };
                    pools.push(serde_json::json!({
                        "tag": format!("{short_group} {win}"),
                        "pct": b.remaining_pct.round() as i64
                    }));
                    if next_reset.is_none() {
                        if let Some(rt) = &b.reset_time {
                            next_reset_iso = Some(rt.clone());
                            next_reset = format_short_reset(rt);
                        }
                    }
                }
            }
        }
    }

    let payload = serde_json::json!({
        "activeLabel": active.map(|a| a.label.as_str()).unwrap_or(""),
        "activeEmail": active.map(|a| a.email.as_str()).unwrap_or(""),
        "pools": pools,
        "nextReset": next_reset,
        "nextResetIso": next_reset_iso,
        "updatedAt": state.last_sync_ms
    });

    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = fs::write(dir.join("statusline-cache.json"), &bytes);
        if let Some(legacy_dir) = dir.parent().map(|p| p.join("agy-meter")) {
            if legacy_dir.is_dir() {
                let _ = fs::write(legacy_dir.join("statusline-cache.json"), &bytes);
            }
        }
    }
}

fn format_short_reset(iso: &str) -> Option<String> {
    let dt = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
    let secs = (dt.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    if secs <= 0 {
        return Some("now".to_string());
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if hours >= 24 {
        Some(format!("{}d{}h", hours / 24, hours % 24))
    } else if hours > 0 {
        Some(format!("{}h{}m", hours, mins))
    } else {
        Some(format!("{}m", mins))
    }
}

pub fn set_orca_statusline(enabled: bool) -> Result<(), String> {
    let script_path = statusline_script_path()?;
    if enabled {
        fs::write(&script_path, STATUSLINE_SCRIPT)
            .map_err(|e| format!("Failed writing statusline script: {e}"))?;
    }

    let settings_path = gemini_cli_dir()?.join("settings.json");
    let mut root = if settings_path.exists() {
        let raw = fs::read_to_string(&settings_path)
            .map_err(|e| format!("Cannot read agy settings.json: {e}"))?;
        serde_json::from_str::<serde_json::Value>(&raw)
            .unwrap_or_else(|_| serde_json::json!({}))
    } else {
        serde_json::json!({})
    };

    let Some(obj) = root.as_object_mut() else {
        return Err("agy settings.json root is not a JSON object".to_string());
    };

    let existing_cmd = obj
        .get("statusLine")
        .and_then(|s| s.get("command"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();

    if enabled {
        if !existing_cmd.is_empty() && !is_zsd_or_legacy_statusline_cmd(&existing_cmd) {
            return Err("agy settings.json đã có statusLine của bên thứ 3; giữ nguyên để tránh ghi đè.".to_string());
        }
        let path_str = script_path.to_string_lossy().replace('\\', "/");
        let cmd = format!("node \"{}\"", path_str);
        obj.insert(
            "statusLine".to_string(),
            serde_json::json!({
                "type": "command",
                "command": cmd
            }),
        );
    } else if is_zsd_or_legacy_statusline_cmd(&existing_cmd) {
        obj.remove("statusLine");
    }

    let formatted = serde_json::to_string_pretty(&root).map_err(|e| format!("{e}"))?;
    fs::write(&settings_path, format!("{formatted}\n"))
        .map_err(|e| format!("Failed updating agy settings.json: {e}"))?;
    Ok(())
}

fn read_configured_statusline_command() -> Option<String> {
    let settings_path = gemini_cli_dir().ok()?.join("settings.json");
    let raw = fs::read_to_string(settings_path).ok()?;
    let val = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
    val.get("statusLine")
        .and_then(|s| s.get("command"))
        .and_then(|c| c.as_str())
        .map(|s| s.to_string())
}

pub fn sync_and_migrate_statusline_if_active() {
    if let Some(cmd) = read_configured_statusline_command() {
        if is_zsd_or_legacy_statusline_cmd(&cmd) {
            let _ = set_orca_statusline(true);
        }
    }
}

pub fn is_orca_statusline_active() -> bool {
    read_configured_statusline_command()
        .map(|c| is_zsd_or_legacy_statusline_cmd(&c))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_zsd_and_legacy_statusline_commands() {
        assert!(is_zsd_or_legacy_statusline_cmd(
            "node \"/Users/dev/Library/Application Support/zSD/zsd-statusline.mjs\""
        ));
        assert!(is_zsd_or_legacy_statusline_cmd(
            "node \"C:/Users/dev/AppData/Roaming/agy-meter/agy-meter-statusline.mjs\""
        ));
        assert!(!is_zsd_or_legacy_statusline_cmd("starship prompt --statusline"));
    }
}
