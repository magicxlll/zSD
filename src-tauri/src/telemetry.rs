use chrono::{DateTime, Duration, Local, Utc};
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::credentials::{claude_cli_dir, gemini_cli_dir, now_ms};
use crate::models::{ModelTokenStat, SessionStat, TelemetrySummary};
use crate::session_analytics::{
    build_context_sparkline, compute_optimum_score_for_model, compute_step_cost,
    detect_compactions, SessionStepPoint,
};

#[derive(Debug, Clone)]
struct CachedTranscript {
    mtime_secs: u64,
    size_bytes: u64,
    five_h_turns: u64,
    five_h_in: u64,
    five_h_cache: u64,
    five_h_out: u64,
    five_h_cost: f64,
    today_turns: u64,
    today_in: u64,
    today_cache: u64,
    today_out: u64,
    today_cost: f64,
    week_turns: u64,
    week_in: u64,
    week_cache: u64,
    week_out: u64,
    week_cost: f64,
    week_cache_saved: f64,
    total_in: u64,
    total_cache: u64,
    total_out: u64,
    total_cost: f64,
    total_cache_saved: f64,
    current_context: u64,
    peak_context: u64,
    context_window_limit: u64,
    context_compact_at: u64,
    context_new_session_at: u64,
    context_window_pct: f64,
    compaction_count: u32,
    recent_cache_pct: f64,
    optimum_score: u8,
    optimum_state: String,
    recommended_action: String,
    action_reason: String,
    context_sparkline: Vec<u64>,
    total_turns: i64,
    primary_model: String,
    session_title: Option<String>,
    last_ts: String,
    by_model_week: HashMap<(String, String), (u64, u64, u64, u64)>, // (source, model) -> (turns, in, cache, out)
}

#[derive(Default)]
pub struct TelemetryScanner {
    cache: HashMap<PathBuf, CachedTranscript>,
}

pub fn format_model_display_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "—" || trimmed == "unknown" {
        return "—".to_string();
    }

    // Preserve numeric version segments nicely: e.g. claude-opus-5-5 -> Claude Opus 5.5
    let parts: Vec<&str> = trimmed.split('-').collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let p = parts[i];
        if p.is_empty() {
            i += 1;
            continue;
        }
        // Strip 8-digit YYYYMMDD date suffix in Claude model IDs if present
        if p.len() == 8 && p.starts_with("20") && p.chars().all(|c| c.is_ascii_digit()) {
            i += 1;
            continue;
        }
        // Combine adjacent single/short numeric segments like "5", "5" -> "5.5"
        if p.len() <= 2
            && p.chars().all(|c| c.is_ascii_digit())
            && i + 1 < parts.len()
            && parts[i + 1].len() <= 2
            && parts[i + 1].chars().all(|c| c.is_ascii_digit())
        {
            tokens.push(format!("{}.{}", p, parts[i + 1]));
            i += 2;
            continue;
        }
        let formatted = match p.to_lowercase().as_str() {
            "claude" => "Claude".to_string(),
            "opus" => "Opus".to_string(),
            "sonnet" => "Sonnet".to_string(),
            "haiku" => "Haiku".to_string(),
            "gemini" => "Gemini".to_string(),
            "glm" => "GLM".to_string(),
            "g1" => "G1".to_string(),
            "agy" => "AGY".to_string(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        };
        if !formatted.is_empty() {
            tokens.push(formatted);
        }
        i += 1;
    }

    if tokens.is_empty() {
        trimmed.to_string()
    } else {
        tokens.join(" ")
    }
}

fn read_agy_active_model() -> Option<String> {
    let path = gemini_cli_dir().ok()?.join("settings.json");
    let raw = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_claude_configured_model() -> Option<String> {
    if let Ok(env_m) = std::env::var("ANTHROPIC_MODEL") {
        let t = env_m.trim().to_string();
        if !t.is_empty() {
            return Some(t);
        }
    }
    let path = claude_cli_dir().ok()?.join("settings.json");
    let raw = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    if let Some(env_m) = val
        .get("env")
        .and_then(|e| e.get("ANTHROPIC_MODEL"))
        .and_then(|v| v.as_str())
    {
        let t = env_m.trim().to_string();
        if !t.is_empty() {
            return Some(t);
        }
    }
    val.get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_claude_active_display(configured: Option<String>, observed_claude_models: &[(String, String)]) -> Option<String> {
    let mut latest_model: Option<&str> = None;
    let mut latest_ts = "";
    for (ts, m) in observed_claude_models {
        if m.starts_with("claude-") && ts.as_str() >= latest_ts {
            latest_ts = ts.as_str();
            latest_model = Some(m.as_str());
        }
    }

    match configured {
        Some(cfg) => {
            let lower = cfg.to_lowercase();
            // If settings.json stores an alias like "opus", "sonnet", or "haiku", resolve to actual concrete model observed in Claude Code logs
            if matches!(lower.as_str(), "opus" | "sonnet" | "haiku" | "default") {
                let matched = observed_claude_models
                    .iter()
                    .filter(|(_, m)| {
                        if lower == "default" {
                            m.starts_with("claude-")
                        } else {
                            m.to_lowercase().contains(&lower)
                        }
                    })
                    .max_by(|a, b| a.0.cmp(&b.0))
                    .map(|(_, m)| m.clone());
                if let Some(concrete) = matched {
                    Some(format!("{} ({})", concrete, cfg))
                } else if let Some(m) = latest_model {
                    Some(format!("{} ({})", m, cfg))
                } else {
                    Some(cfg)
                }
            } else {
                Some(cfg)
            }
        }
        None => latest_model.map(|m| m.to_string()),
    }
}

fn extract_workspace_name(workspace_uris: &str) -> String {
    let trimmed = workspace_uris.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let first_uri = serde_json::from_str::<Vec<String>>(trimmed)
        .ok()
        .and_then(|arr| arr.into_iter().find(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| trimmed.to_string());
    let no_scheme = first_uri
        .trim()
        .strip_prefix("file://")
        .unwrap_or(first_uri.trim());
    no_scheme
        .trim_end_matches(|c| c == '/' || c == '\\')
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("")
        .to_string()
}

impl TelemetryScanner {
    pub fn scan(&mut self) -> TelemetrySummary {
        let ts = now_ms();
        let now_utc = Utc::now();
        let today_local = Local::now().date_naive();
        let five_h_cutoff = now_utc - Duration::hours(5);
        let week_cutoff = now_utc - Duration::days(7);
        let week_cutoff_epoch = week_cutoff.timestamp().max(0) as u64 - 86_400;

        let mut db_rows: Vec<(String, String, String, i64, bool, String)> = Vec::new();
        let mut active_sessions: u64 = 0;

        let mut five_h_turns = 0u64;
        let mut five_h_in = 0u64;
        let mut five_h_cache = 0u64;
        let mut five_h_out = 0u64;
        let mut five_h_cost = 0.0f64;

        let mut today_turns = 0u64;
        let mut today_in = 0u64;
        let mut today_cache = 0u64;
        let mut today_out = 0u64;
        let mut today_cost = 0.0f64;

        let mut week_turns = 0u64;
        let mut week_in = 0u64;
        let mut week_cache = 0u64;
        let mut week_out = 0u64;
        let mut week_cost = 0.0f64;
        let mut week_cache_saved = 0.0f64;

        let mut agg_models: HashMap<(String, String), (u64, u64, u64, u64)> = HashMap::new();
        let mut per_conv_totals: HashMap<String, CachedTranscript> = HashMap::new();
        let mut claude_sessions: Vec<SessionStat> = Vec::new();
        let mut observed_claude_models: Vec<(String, String)> = Vec::new();

        // 1. Scan Antigravity CLI (~/.gemini/antigravity-cli) & Antigravity IDE (~/.gemini/antigravity)
        if let Ok(cli_dir) = gemini_cli_dir() {
            let summaries_db = cli_dir.join("conversation_summaries.db");
            let mut brain_roots = vec![cli_dir.join("brain")];
            if let Some(desktop_brain) = cli_dir.parent().map(|p| p.join("antigravity").join("brain")) {
                if desktop_brain.is_dir() {
                    brain_roots.push(desktop_brain);
                }
            }

            if summaries_db.exists() {
                if let Ok(conn) = Connection::open_with_flags(
                    &summaries_db,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                ) {
                    let _ = conn.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 150;");
                    let primary_sql = "SELECT conversation_id, title, last_modified_time, step_count, not_fully_idle, COALESCE(workspace_uris, '')
                         FROM conversation_summaries
                         WHERE COALESCE(nesting_depth, 0) = 0
                         ORDER BY last_modified_time DESC
                         LIMIT 40";
                    if let Ok(mut stmt) = conn.prepare(primary_sql) {
                        if let Ok(rows) = stmt.query_map([], |row| {
                            let cid: String = row.get(0)?;
                            let title: String = row.get(1)?;
                            let modified: String = row.get(2)?;
                            let steps: i64 = row.get(3)?;
                            let busy_val: i64 = row.get(4).unwrap_or(0);
                            let ws_uris: String = row.get(5).unwrap_or_default();
                            Ok((cid, title, modified, steps, busy_val != 0, ws_uris))
                        }) {
                            for r in rows.flatten() {
                                if r.4 {
                                    active_sessions += 1;
                                }
                                db_rows.push(r);
                            }
                        }
                    } else if let Ok(mut stmt) = conn.prepare(
                        "SELECT conversation_id, title, last_modified_time, step_count, not_fully_idle
                         FROM conversation_summaries
                         ORDER BY last_modified_time DESC
                         LIMIT 40",
                    ) {
                        if let Ok(rows) = stmt.query_map([], |row| {
                            let cid: String = row.get(0)?;
                            let title: String = row.get(1)?;
                            let modified: String = row.get(2)?;
                            let steps: i64 = row.get(3)?;
                            let busy_val: i64 = row.get(4).unwrap_or(0);
                            Ok((cid, title, modified, steps, busy_val != 0, String::new()))
                        }) {
                            for r in rows.flatten() {
                                if r.4 {
                                    active_sessions += 1;
                                }
                                db_rows.push(r);
                            }
                        }
                    }
                }
            }

            let db_id_set: std::collections::HashSet<String> =
                db_rows.iter().take(20).map(|r| r.0.clone()).collect();
            let mut seen_convs: HashMap<String, (u64, PathBuf)> = HashMap::new();
            for b_root in brain_roots {
                if !b_root.is_dir() {
                    continue;
                }
                if let Ok(entries) = fs::read_dir(&b_root) {
                    for entry in entries.flatten() {
                        let conv_id = entry.file_name().to_string_lossy().to_string();
                        let transcript = entry
                            .path()
                            .join(".system_generated")
                            .join("logs")
                            .join("transcript.jsonl");
                        if !transcript.is_file() {
                            continue;
                        }
                        let Ok(meta) = fs::metadata(&transcript) else {
                            continue;
                        };
                        let mtime_secs = meta_mtime_secs(&meta);
                        let in_recent_db = db_id_set.contains(&conv_id);
                        if mtime_secs < week_cutoff_epoch && !in_recent_db {
                            continue;
                        }
                        let replace = seen_convs
                            .get(&conv_id)
                            .map(|(old_m, _)| mtime_secs > *old_m)
                            .unwrap_or(true);
                        if replace {
                            seen_convs.insert(conv_id, (mtime_secs, transcript));
                        }
                    }
                }
            }

            for (conv_id, (mtime_secs, transcript)) in seen_convs {
                let Ok(meta) = fs::metadata(&transcript) else {
                    continue;
                };
                let size_bytes = meta.len();

                let parsed = if let Some(hit) = self
                    .cache
                    .get(&transcript)
                    .filter(|c| c.mtime_secs == mtime_secs && c.size_bytes == size_bytes)
                {
                    hit.clone()
                } else {
                    let fresh = parse_agy_transcript(
                        &transcript,
                        mtime_secs,
                        size_bytes,
                        today_local,
                        five_h_cutoff,
                        week_cutoff,
                    );
                    self.cache.insert(transcript.clone(), fresh.clone());
                    fresh
                };

                five_h_turns += parsed.five_h_turns;
                five_h_in += parsed.five_h_in;
                five_h_cache += parsed.five_h_cache;
                five_h_out += parsed.five_h_out;
                five_h_cost += parsed.five_h_cost;

                today_turns += parsed.today_turns;
                today_in += parsed.today_in;
                today_cache += parsed.today_cache;
                today_out += parsed.today_out;
                today_cost += parsed.today_cost;

                week_turns += parsed.week_turns;
                week_in += parsed.week_in;
                week_cache += parsed.week_cache;
                week_out += parsed.week_out;
                week_cost += parsed.week_cost;
                week_cache_saved += parsed.week_cache_saved;

                for (k, (t, i, c, o)) in &parsed.by_model_week {
                    let slot = agg_models.entry(k.clone()).or_insert((0, 0, 0, 0));
                    slot.0 += t;
                    slot.1 += i;
                    slot.2 += c;
                    slot.3 += o;
                }

                per_conv_totals.insert(conv_id, parsed);
            }
        }

        // 2. Scan Claude Code sessions (~/.claude/projects/*/*.jsonl)
        if let Ok(claude_dir) = claude_cli_dir() {
            let projects_dir = claude_dir.join("projects");
            if projects_dir.is_dir() {
                if let Ok(proj_entries) = fs::read_dir(&projects_dir) {
                    for proj_entry in proj_entries.flatten() {
                        let proj_path = proj_entry.path();
                        if !proj_path.is_dir() {
                            continue;
                        }
                        let fallback_title = proj_entry
                            .file_name()
                            .to_string_lossy()
                            .trim_start_matches('-')
                            .replace('-', "/")
                            .rsplit('/')
                            .next()
                            .unwrap_or("Claude session")
                            .to_string();

                        if let Ok(files) = fs::read_dir(&proj_path) {
                            for fentry in files.flatten() {
                                let fpath = fentry.path();
                                if fpath.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                                    continue;
                                }
                                let Ok(meta) = fs::metadata(&fpath) else {
                                    continue;
                                };
                                let mtime_secs = meta_mtime_secs(&meta);
                                let size_bytes = meta.len();
                                // Keep slightly wider window for Claude Code active model resolution (30d)
                                let month_cutoff = now_utc.timestamp().max(0) as u64 - 30 * 86_400;
                                if mtime_secs < month_cutoff {
                                    continue;
                                }

                                let parsed = if let Some(hit) = self
                                    .cache
                                    .get(&fpath)
                                    .filter(|c| c.mtime_secs == mtime_secs && c.size_bytes == size_bytes)
                                {
                                    hit.clone()
                                } else {
                                    let fresh = parse_claude_jsonl(
                                        &fpath,
                                        mtime_secs,
                                        size_bytes,
                                        today_local,
                                        five_h_cutoff,
                                        week_cutoff,
                                    );
                                    self.cache.insert(fpath.clone(), fresh.clone());
                                    fresh
                                };

                                if parsed.primary_model != "—" {
                                    observed_claude_models.push((
                                        parsed.last_ts.clone(),
                                        parsed.primary_model.clone(),
                                    ));
                                }

                                if mtime_secs >= week_cutoff_epoch {
                                    five_h_turns += parsed.five_h_turns;
                                    five_h_in += parsed.five_h_in;
                                    five_h_cache += parsed.five_h_cache;
                                    five_h_out += parsed.five_h_out;
                                    five_h_cost += parsed.five_h_cost;

                                    today_turns += parsed.today_turns;
                                    today_in += parsed.today_in;
                                    today_cache += parsed.today_cache;
                                    today_out += parsed.today_out;
                                    today_cost += parsed.today_cost;

                                    week_turns += parsed.week_turns;
                                    week_in += parsed.week_in;
                                    week_cache += parsed.week_cache;
                                    week_out += parsed.week_out;
                                    week_cost += parsed.week_cost;
                                    week_cache_saved += parsed.week_cache_saved;

                                    for (k, (t, i, c, o)) in &parsed.by_model_week {
                                        let slot = agg_models.entry(k.clone()).or_insert((0, 0, 0, 0));
                                        slot.0 += t;
                                        slot.1 += i;
                                        slot.2 += c;
                                        slot.3 += o;
                                    }

                                    if parsed.total_turns > 0 {
                                        let cid = fpath
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("claude")
                                            .to_string();
                                        let title = parsed
                                            .session_title
                                            .clone()
                                            .unwrap_or_else(|| fallback_title.clone());
                                        claude_sessions.push(SessionStat {
                                            conversation_id: cid,
                                            title,
                                            source: "claude-code".to_string(),
                                            workspace: fallback_title.clone(),
                                            last_modified: parsed.last_ts.clone(),
                                            step_count: parsed.total_turns,
                                            is_busy: false,
                                            input_tokens: parsed.total_in,
                                            cache_read_tokens: parsed.total_cache,
                                            output_tokens: parsed.total_out,
                                            primary_model: parsed.primary_model.clone(),
                                            estimated_cost_usd: parsed.total_cost,
                                            cache_saved_usd: parsed.total_cache_saved,
                                            current_context: parsed.current_context,
                                            peak_context: parsed.peak_context,
                                            context_window_limit: parsed.context_window_limit,
                                            context_compact_at: parsed.context_compact_at,
                                            context_new_session_at: parsed.context_new_session_at,
                                            context_window_pct: parsed.context_window_pct,
                                            compaction_count: parsed.compaction_count,
                                            recent_cache_pct: parsed.recent_cache_pct,
                                            optimum_score: parsed.optimum_score,
                                            optimum_state: parsed.optimum_state.clone(),
                                            recommended_action: parsed.recommended_action.clone(),
                                            action_reason: parsed.action_reason.clone(),
                                            context_sparkline: parsed.context_sparkline.clone(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let denom = (week_in + week_cache) as f64;
        let cache_hit_pct = if denom > 0.0 {
            ((week_cache as f64 / denom) * 1000.0).round() / 10.0
        } else {
            0.0
        };

        let mut models: Vec<ModelTokenStat> = agg_models
            .into_iter()
            .map(
                |((source, model), (turns, input_tokens, cache_read_tokens, output_tokens))| {
                    ModelTokenStat {
                        display_name: format_model_display_name(&model),
                        model,
                        source,
                        turns,
                        input_tokens,
                        cache_read_tokens,
                        output_tokens,
                    }
                },
            )
            .collect();
        models.sort_by(|a, b| {
            (b.input_tokens + b.cache_read_tokens + b.output_tokens)
                .cmp(&(a.input_tokens + a.cache_read_tokens + a.output_tokens))
        });
        models.truncate(12);

        let mut recent_sessions: Vec<SessionStat> = db_rows
            .into_iter()
            .take(12)
            .map(|(cid, title, last_modified, step_count, is_busy, ws_uris)| {
                let workspace = extract_workspace_name(&ws_uris);
                if let Some(p) = per_conv_totals.get(&cid) {
                    SessionStat {
                        conversation_id: cid,
                        title: if title.trim().is_empty() {
                            "Untitled session".to_string()
                        } else {
                            title
                        },
                        source: "agy-cli".to_string(),
                        workspace,
                        last_modified,
                        step_count,
                        is_busy,
                        input_tokens: p.total_in,
                        cache_read_tokens: p.total_cache,
                        output_tokens: p.total_out,
                        primary_model: p.primary_model.clone(),
                        estimated_cost_usd: p.total_cost,
                        cache_saved_usd: p.total_cache_saved,
                        current_context: p.current_context,
                        peak_context: p.peak_context,
                        context_window_limit: p.context_window_limit,
                        context_compact_at: p.context_compact_at,
                        context_new_session_at: p.context_new_session_at,
                        context_window_pct: p.context_window_pct,
                        compaction_count: p.compaction_count,
                        recent_cache_pct: p.recent_cache_pct,
                        optimum_score: p.optimum_score,
                        optimum_state: p.optimum_state.clone(),
                        recommended_action: p.recommended_action.clone(),
                        action_reason: p.action_reason.clone(),
                        context_sparkline: p.context_sparkline.clone(),
                    }
                } else {
                    SessionStat {
                        conversation_id: cid,
                        title: if title.trim().is_empty() {
                            "Untitled session".to_string()
                        } else {
                            title
                        },
                        source: "agy-cli".to_string(),
                        workspace,
                        last_modified,
                        step_count,
                        is_busy,
                        input_tokens: 0,
                        cache_read_tokens: 0,
                        output_tokens: 0,
                        primary_model: "—".to_string(),
                        estimated_cost_usd: 0.0,
                        cache_saved_usd: 0.0,
                        current_context: 0,
                        peak_context: 0,
                        context_window_limit: 1_000_000,
                        context_compact_at: 150_000,
                        context_new_session_at: 300_000,
                        context_window_pct: 0.0,
                        compaction_count: 0,
                        recent_cache_pct: 0.0,
                        optimum_score: 100,
                        optimum_state: "wait".to_string(),
                        recommended_action: "wait".to_string(),
                        action_reason: String::new(),
                        context_sparkline: Vec::new(),
                    }
                }
            })
            .collect();
        recent_sessions.extend(claude_sessions);
        recent_sessions.sort_by(|a, b| b.last_modified.cmp(&a.last_modified));
        recent_sessions.truncate(12);

        let claude_active_model =
            resolve_claude_active_display(read_claude_configured_model(), &observed_claude_models);
        let agy_active_model = read_agy_active_model();

        TelemetrySummary {
            scanned_at_ms: ts,
            five_hour_turns: five_h_turns,
            five_hour_input_tokens: five_h_in,
            five_hour_cache_read_tokens: five_h_cache,
            five_hour_output_tokens: five_h_out,
            five_hour_cost_usd: five_h_cost,
            today_turns,
            today_input_tokens: today_in,
            today_cache_read_tokens: today_cache,
            today_output_tokens: today_out,
            today_cost_usd: today_cost,
            week_turns,
            week_input_tokens: week_in,
            week_cache_read_tokens: week_cache,
            week_output_tokens: week_out,
            week_cost_usd: week_cost,
            week_cache_saved_usd: week_cache_saved,
            cache_hit_pct,
            active_sessions,
            claude_active_model,
            agy_active_model,
            models,
            recent_sessions,
        }
    }
}

fn meta_mtime_secs(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn empty_cached(mtime_secs: u64, size_bytes: u64) -> CachedTranscript {
    CachedTranscript {
        mtime_secs,
        size_bytes,
        five_h_turns: 0,
        five_h_in: 0,
        five_h_cache: 0,
        five_h_out: 0,
        five_h_cost: 0.0,
        today_turns: 0,
        today_in: 0,
        today_cache: 0,
        today_out: 0,
        today_cost: 0.0,
        week_turns: 0,
        week_in: 0,
        week_cache: 0,
        week_out: 0,
        week_cost: 0.0,
        week_cache_saved: 0.0,
        total_in: 0,
        total_cache: 0,
        total_out: 0,
        total_cost: 0.0,
        total_cache_saved: 0.0,
        current_context: 0,
        peak_context: 0,
        context_window_limit: 0,
        context_compact_at: 0,
        context_new_session_at: 0,
        context_window_pct: 0.0,
        compaction_count: 0,
        recent_cache_pct: 0.0,
        optimum_score: 100,
        optimum_state: "wait".to_string(),
        recommended_action: "wait".to_string(),
        action_reason: String::new(),
        context_sparkline: Vec::new(),
        total_turns: 0,
        primary_model: "—".to_string(),
        session_title: None,
        last_ts: String::new(),
        by_model_week: HashMap::new(),
    }
}

fn record_turn_buckets(
    out: &mut CachedTranscript,
    source: &str,
    model: String,
    in_tok: u64,
    cache_tok: u64,
    out_tok: u64,
    ts_str: &str,
    today_local: chrono::NaiveDate,
    five_h_cutoff: DateTime<Utc>,
    week_cutoff: DateTime<Utc>,
) -> f64 {
    let cb = compute_step_cost(&model, in_tok, cache_tok, out_tok);
    out.total_in += in_tok;
    out.total_cache += cache_tok;
    out.total_out += out_tok;
    out.total_cost += cb.total_cost;
    out.total_cache_saved += cb.cache_saved;
    out.total_turns += 1;

    if ts_str > out.last_ts.as_str() {
        out.last_ts = ts_str.to_string();
    }

    if let Ok(dt) = DateTime::parse_from_rfc3339(ts_str) {
        let dt_utc = dt.with_timezone(&Utc);
        let dt_local = dt.with_timezone(&Local);
        if dt_utc >= five_h_cutoff {
            out.five_h_turns += 1;
            out.five_h_in += in_tok;
            out.five_h_cache += cache_tok;
            out.five_h_out += out_tok;
            out.five_h_cost += cb.total_cost;
        }
        if dt_local.date_naive() == today_local {
            out.today_turns += 1;
            out.today_in += in_tok;
            out.today_cache += cache_tok;
            out.today_out += out_tok;
            out.today_cost += cb.total_cost;
        }
        if dt_utc >= week_cutoff {
            out.week_turns += 1;
            out.week_in += in_tok;
            out.week_cache += cache_tok;
            out.week_out += out_tok;
            out.week_cost += cb.total_cost;
            out.week_cache_saved += cb.cache_saved;
            let slot = out
                .by_model_week
                .entry((source.to_string(), model))
                .or_insert((0, 0, 0, 0));
            slot.0 += 1;
            slot.1 += in_tok;
            slot.2 += cache_tok;
            slot.3 += out_tok;
        }
    }
    cb.total_cost
}

fn finalize_cached_optimum(
    out: &mut CachedTranscript,
    step_points: &[SessionStepPoint],
    peak_ctx: u64,
    user_turns: usize,
    source: &str,
) {
    let total_in_all = out.total_in + out.total_cache;
    let overall_cache_pct = if total_in_all > 0 {
        (out.total_cache as f64 / total_in_all as f64) * 100.0
    } else {
        0.0
    };
    let compactions = detect_compactions(step_points);
    let opt = compute_optimum_score_for_model(
        step_points,
        peak_ctx,
        overall_cache_pct,
        user_turns,
        &out.primary_model,
        source,
    );
    out.current_context = opt.current_context;
    out.peak_context = peak_ctx.max(opt.current_context);
    out.context_window_limit = opt.context_window_limit;
    out.context_compact_at = opt.ctx_compact_threshold;
    out.context_new_session_at = opt.ctx_new_session_threshold;
    out.context_window_pct = opt.window_pct;
    out.compaction_count = opt.compaction_count;
    out.recent_cache_pct = opt.recent_cache_pct;
    out.optimum_score = opt.score;
    out.optimum_state = opt.state;
    out.recommended_action = opt.recommended_action;
    out.action_reason = opt.reason;
    out.context_sparkline = build_context_sparkline(step_points, &compactions, 24);
}

fn parse_agy_transcript(
    path: &Path,
    mtime_secs: u64,
    size_bytes: u64,
    today_local: chrono::NaiveDate,
    five_h_cutoff: DateTime<Utc>,
    week_cutoff: DateTime<Utc>,
) -> CachedTranscript {
    let mut out = empty_cached(mtime_secs, size_bytes);
    let Ok(file) = File::open(path) else {
        return out;
    };
    let reader = BufReader::new(file);
    let mut last_model = String::new();
    let mut user_turns = 0usize;
    let mut peak_ctx = 0u64;
    let mut prev_ctx = 0u64;
    let mut pending_compaction = false;
    let mut step_points = Vec::new();

    for (line_no, line) in reader.lines().map_while(Result::ok).enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let step_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let is_agy_compact_marker = step_type == "CHECKPOINT"
            || step_type.to_ascii_uppercase().contains("COMPACT");
        if step_type == "USER_INPUT" {
            user_turns += 1;
        }
        if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
            let clean = m.trim();
            if !clean.is_empty() && clean != "unknown" {
                last_model = clean.to_string();
            }
        }

        let in_tok = val.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let cache_tok = val
            .get("cache_read_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let out_tok = val.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let total_in = in_tok + cache_tok;
        if total_in + out_tok == 0 {
            if is_agy_compact_marker {
                pending_compaction = true;
            }
            continue;
        }

        let model = if !last_model.is_empty() {
            last_model.clone()
        } else {
            "unknown".to_string()
        };
        let delta_ctx = if prev_ctx > 0 {
            total_in as i64 - prev_ctx as i64
        } else {
            total_in as i64
        };
        let is_explicit_compaction = if pending_compaction && prev_ctx > 0 && total_in < prev_ctx {
            pending_compaction = false;
            true
        } else {
            if !is_agy_compact_marker {
                pending_compaction = false;
            }
            false
        };
        prev_ctx = total_in;
        peak_ctx = peak_ctx.max(total_in);

        let ts_str = val.get("created_at").and_then(|v| v.as_str()).unwrap_or("");
        let step_cost = record_turn_buckets(
            &mut out,
            "agy-cli",
            model.clone(),
            in_tok,
            cache_tok,
            out_tok,
            ts_str,
            today_local,
            five_h_cutoff,
            week_cutoff,
        );
        let hit = if total_in > 0 {
            ((cache_tok as f64 / total_in as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };
        step_points.push(SessionStepPoint {
            step_index: val
                .get("step_index")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(line_no),
            model,
            uncached_input_tokens: in_tok,
            cached_tokens: cache_tok,
            output_tokens: out_tok,
            total_input_tokens: total_in,
            delta_context: delta_ctx,
            cache_hit_pct: hit,
            total_cost: step_cost,
            is_explicit_compaction,
            ..Default::default()
        });
        if is_agy_compact_marker {
            pending_compaction = true;
        }
    }

    if !last_model.is_empty() {
        out.primary_model = last_model;
    }
    finalize_cached_optimum(&mut out, &step_points, peak_ctx, user_turns, "agy-cli");
    out
}

fn parse_claude_jsonl(
    path: &Path,
    mtime_secs: u64,
    size_bytes: u64,
    today_local: chrono::NaiveDate,
    five_h_cutoff: DateTime<Utc>,
    week_cutoff: DateTime<Utc>,
) -> CachedTranscript {
    let mut out = empty_cached(mtime_secs, size_bytes);
    let Ok(file) = File::open(path) else {
        return out;
    };
    let reader = BufReader::new(file);
    let mut last_model = String::new();
    let mut user_turns = 0usize;
    let mut peak_ctx = 0u64;
    let mut prev_ctx = 0u64;
    let mut pending_compaction = false;
    let mut step_points = Vec::new();

    for (line_no, line) in reader.lines().map_while(Result::ok).enumerate() {
        if let Some(cwd_idx) = line.find("\"cwd\"") {
            if out.session_title.is_none() && cwd_idx < 1024 {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
                    if let Some(cwd) = val.get("cwd").and_then(|v| v.as_str()) {
                        if let Some(base) = Path::new(cwd).file_name().and_then(|s| s.to_str()) {
                            if !base.is_empty() {
                                out.session_title = Some(base.to_string());
                            }
                        }
                    }
                }
            }
        }
        if line.contains("\"type\":\"user\"") || line.contains("\"type\": \"user\"") {
            user_turns += 1;
        }
        let fast_compact_hint = line.contains("\"compact_boundary\"")
            || line.contains("\"isCompactSummary\"")
            || line.contains("\"type\":\"summary\"")
            || line.contains("\"type\": \"summary\"");
        if !line.contains("\"usage\"") || !line.contains("\"model\"") {
            if fast_compact_hint {
                pending_compaction = true;
            }
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let typ = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let subtype = val.get("subtype").and_then(|v| v.as_str()).unwrap_or("");
        let is_compact_marker = subtype == "compact_boundary"
            || val.get("isCompactSummary").and_then(|v| v.as_bool()) == Some(true)
            || typ == "summary";
        if out.session_title.is_none() {
            if let Some(cwd) = val.get("cwd").and_then(|v| v.as_str()) {
                if let Some(base) = Path::new(cwd).file_name().and_then(|s| s.to_str()) {
                    if !base.is_empty() {
                        out.session_title = Some(base.to_string());
                    }
                }
            }
        }
        let Some(msg) = val.get("message") else {
            if is_compact_marker {
                pending_compaction = true;
            }
            continue;
        };
        let Some(model_raw) = msg.get("model").and_then(|v| v.as_str()) else {
            if is_compact_marker {
                pending_compaction = true;
            }
            continue;
        };
        if model_raw.is_empty() || model_raw == "<synthetic>" || model_raw == "unknown" {
            if is_compact_marker {
                pending_compaction = true;
            }
            continue;
        }
        let Some(usage) = msg.get("usage") else {
            if is_compact_marker {
                pending_compaction = true;
            }
            continue;
        };

        let input_base = usage
            .get("input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cache_create = usage
            .get("cache_creation_input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cache_read = usage
            .get("cache_read_input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let out_tok = usage
            .get("output_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        last_model = model_raw.to_string();
        let uncached_in = input_base + cache_create;
        let total_in = uncached_in + cache_read;
        let delta_ctx = if prev_ctx > 0 {
            total_in as i64 - prev_ctx as i64
        } else {
            total_in as i64
        };
        let is_explicit_compaction = if is_compact_marker && prev_ctx > 0 && total_in < prev_ctx {
            true
        } else if pending_compaction && prev_ctx > 0 && total_in < prev_ctx {
            pending_compaction = false;
            true
        } else {
            if !is_compact_marker {
                pending_compaction = false;
            }
            false
        };
        if is_compact_marker && !is_explicit_compaction {
            pending_compaction = true;
        }
        prev_ctx = total_in;
        peak_ctx = peak_ctx.max(total_in);
        let ts_str = val.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
        let step_cost = record_turn_buckets(
            &mut out,
            "claude-code",
            model_raw.to_string(),
            uncached_in,
            cache_read,
            out_tok,
            ts_str,
            today_local,
            five_h_cutoff,
            week_cutoff,
        );
        let hit = if total_in > 0 {
            ((cache_read as f64 / total_in as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };
        step_points.push(SessionStepPoint {
            step_index: line_no,
            model: model_raw.to_string(),
            uncached_input_tokens: uncached_in,
            cached_tokens: cache_read,
            output_tokens: out_tok,
            total_input_tokens: total_in,
            delta_context: delta_ctx,
            cache_hit_pct: hit,
            total_cost: step_cost,
            is_explicit_compaction,
            ..Default::default()
        });
    }

    if !last_model.is_empty() {
        out.primary_model = last_model;
    }
    finalize_cached_optimum(&mut out, &step_points, peak_ctx, user_turns, "claude-code");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn formats_claude_and_gemini_model_names() {
        assert_eq!(format_model_display_name("claude-opus-5-5"), "Claude Opus 5.5");
        assert_eq!(format_model_display_name("claude-sonnet-4-6-20260101"), "Claude Sonnet 4.6");
        assert_eq!(format_model_display_name("gemini-4-hydrogen-high"), "Gemini 4 Hydrogen High");
        assert_eq!(format_model_display_name("glm-5.2"), "GLM 5.2");
    }

    #[test]
    fn resolves_claude_alias_to_observed_model() {
        let observed = vec![
            ("2026-11-25T10:00:00Z".to_string(), "claude-sonnet-5-5".to_string()),
            ("2026-11-26T10:00:00Z".to_string(), "claude-opus-5-5".to_string()),
        ];
        let resolved = resolve_claude_active_display(Some("opus".to_string()), &observed);
        assert_eq!(resolved.as_deref(), Some("claude-opus-5-5 (opus)"));
    }

    #[test]
    fn parses_claude_code_jsonl_usage() {
        let tmp = std::env::temp_dir().join(format!("zsd-claude-test-{}.jsonl", now_ms()));
        let now_rfc = Utc::now().to_rfc3339();
        let mut f = File::create(&tmp).unwrap();
        writeln!(
            f,
            r#"{{"type":"assistant","cwd":"/tmp/zSD","timestamp":"{}","message":{{"model":"<synthetic>","usage":{{"input_tokens":999,"output_tokens":1}}}}}}"#,
            now_rfc
        )
        .unwrap();
        writeln!(
            f,
            r#"{{"type":"assistant","cwd":"/tmp/zSD","timestamp":"{}","message":{{"model":"claude-opus-5-5","usage":{{"input_tokens":100,"cache_creation_input_tokens":50,"cache_read_input_tokens":200,"output_tokens":40}}}}}}"#,
            now_rfc
        )
        .unwrap();

        let now = Utc::now();
        let parsed = parse_claude_jsonl(
            &tmp,
            100,
            100,
            Local::now().date_naive(),
            now - Duration::hours(5),
            now - Duration::days(7),
        );
        let _ = fs::remove_file(&tmp);

        assert_eq!(parsed.primary_model, "claude-opus-5-5");
        assert_eq!(parsed.five_h_turns, 1);
        assert_eq!(parsed.five_h_in, 150);
        assert_eq!(parsed.five_h_cache, 200);
        assert_eq!(parsed.five_h_out, 40);
        assert_eq!(parsed.session_title.as_deref(), Some("zSD"));
    }
}
