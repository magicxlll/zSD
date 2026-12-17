use chrono::DateTime;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::credentials::{claude_cli_dir, gemini_cli_dir};
use crate::telemetry::format_model_display_name;

#[allow(dead_code)]
pub const CTX_WARN: u64 = 150_000;
pub const CTX_CRIT: u64 = 200_000;
pub const USD_TO_VND: f64 = 25_500.0;

#[derive(Debug, Clone, Copy)]
pub struct ModelPricing {
    pub input: f64,
    pub output: f64,
    pub cached: f64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CostBreakdown {
    pub input_cost: f64,
    pub cache_cost: f64,
    pub output_cost: f64,
    pub total_cost: f64,
    pub cache_saved: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct ModelContextProfile {
    pub context_window: u64,
    pub auto_compact_at: u64,
    pub compact_at: u64,
    pub new_session_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CompactionEvent {
    pub step_index: usize,
    pub before_tokens: u64,
    pub after_tokens: u64,
    pub reduction_pct: f64,
    pub explicit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContextTimelinePoint {
    pub step_index: usize,
    pub total_input_tokens: u64,
    pub cached_tokens: u64,
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub window_pct: f64,
    pub cache_hit_pct: f64,
    pub is_compaction: bool,
    pub is_cache_reset: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OptimumSummary {
    pub state: String, // "wait" | "ok" | "near" | "new"
    pub label: String,
    pub score: u8,
    pub current_context: u64,
    pub ctx_pct: f64,
    #[serde(default)]
    pub window_pct: f64,
    #[serde(default)]
    pub recommended_action: String, // "wait" | "continue" | "compact" | "new_session"
    #[serde(default)]
    pub action_title: String,
    #[serde(default)]
    pub action_guide: String,
    #[serde(default)]
    pub context_window_limit: u64,
    #[serde(default)]
    pub auto_compact_at: u64,
    #[serde(default)]
    pub ctx_compact_threshold: u64,
    #[serde(default)]
    pub ctx_new_session_threshold: u64,
    #[serde(default)]
    pub compaction_count: u32,
    #[serde(default)]
    pub avg_ctx_growth_per_step: i64,
    #[serde(default)]
    pub est_steps_to_compact: Option<u32>,
    #[serde(default)]
    pub est_steps_to_new_session: Option<u32>,
    #[serde(default)]
    pub est_steps_to_auto_compact: Option<u32>,
    #[serde(default)]
    pub cache_reset_step: Option<usize>,
    pub marginal_cost: f64,
    pub mean_cost: f64,
    pub recent_cache_pct: f64,
    pub delta_uncached: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CostTrendSummary {
    pub min_cost: f64,
    pub max_cost: f64,
    pub mean_cost: f64,
    pub cv_pct: f64,
    pub volatility_label: String,
    pub slope_per_step: f64,
    pub first_half_avg: f64,
    pub second_half_avg: f64,
    pub half_change_pct: f64,
    pub trend_state: String,
    pub trend_label: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SessionStepPoint {
    pub step_index: usize,
    pub model: String,
    pub uncached_input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub total_input_tokens: u64,
    pub delta_context: i64,
    pub cache_hit_pct: f64,
    pub input_cost: f64,
    pub cache_cost: f64,
    pub output_cost: f64,
    pub total_cost: f64,
    pub cache_saved: f64,
    pub tools: Vec<String>,
    #[serde(default)]
    pub is_explicit_compaction: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModelBreakdown {
    pub model: String,
    pub display_name: String,
    pub steps: usize,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionToolStat {
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAnalyticsReport {
    pub session_id: String,
    pub title: String,
    pub source: String,
    pub primary_model: String,
    pub user_turns: usize,
    pub token_steps: usize,
    pub tool_calls: usize,
    pub error_count: usize,
    pub duration_seconds: i64,
    pub usd_to_vnd: f64,
    pub input_tokens: u64,
    pub uncached_input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_pct: f64,
    pub peak_context: u64,
    pub current_context: u64,
    pub ctx_crit: u64,
    #[serde(default)]
    pub context_window_limit: u64,
    #[serde(default)]
    pub auto_compact_at: u64,
    #[serde(default)]
    pub ctx_compact_threshold: u64,
    #[serde(default)]
    pub ctx_new_session_threshold: u64,
    #[serde(default)]
    pub compaction_count: u32,
    #[serde(default)]
    pub compactions: Vec<CompactionEvent>,
    #[serde(default)]
    pub context_timeline: Vec<ContextTimelinePoint>,
    pub total_cost: f64,
    pub input_cost: f64,
    pub cache_cost: f64,
    pub output_cost: f64,
    pub cache_saved: f64,
    pub cost_per_turn: f64,
    pub optimum: OptimumSummary,
    pub cost_trend: CostTrendSummary,
    pub models: Vec<SessionModelBreakdown>,
    pub tools: Vec<SessionToolStat>,
    pub steps: Vec<SessionStepPoint>,
}

const MODEL_PRICING_TABLE: &[(&str, ModelPricing)] = &[
    ("gemini-3.8-flash", ModelPricing { input: 0.75, output: 3.75, cached: 0.075 }),
    ("gemini-2.0-flash", ModelPricing { input: 0.10, output: 0.40, cached: 0.025 }),
    ("gemini-4-hydrogen", ModelPricing { input: 1.50, output: 7.50, cached: 0.075 }),
    ("gemini-4-carbon", ModelPricing { input: 1.25, output: 10.00, cached: 0.125 }),
    ("gemini-4-argon", ModelPricing { input: 2.00, output: 12.00, cached: 0.20 }),
    ("gemini-4-neon", ModelPricing { input: 3.00, output: 15.00, cached: 0.15 }),
    ("gemini-flash", ModelPricing { input: 0.75, output: 3.75, cached: 0.075 }),
    ("gemini-pro", ModelPricing { input: 2.00, output: 12.00, cached: 0.20 }),
    ("claude-sonnet", ModelPricing { input: 3.00, output: 15.00, cached: 0.30 }),
    ("claude-opus", ModelPricing { input: 5.00, output: 25.00, cached: 0.50 }),
    ("claude-haiku", ModelPricing { input: 0.80, output: 4.00, cached: 0.08 }),
    ("claude-fable", ModelPricing { input: 5.00, output: 25.00, cached: 0.50 }),
    ("deepseek", ModelPricing { input: 0.27, output: 1.10, cached: 0.07 }),
    ("gpt-4o-mini", ModelPricing { input: 0.15, output: 0.60, cached: 0.075 }),
    ("gpt-4o", ModelPricing { input: 2.50, output: 10.00, cached: 1.25 }),
    ("gpt-5", ModelPricing { input: 2.50, output: 10.00, cached: 1.25 }),
    ("o3-mini", ModelPricing { input: 1.10, output: 4.40, cached: 0.55 }),
    ("o1", ModelPricing { input: 15.00, output: 60.00, cached: 7.50 }),
];

const DEFAULT_PRICING: ModelPricing = ModelPricing {
    input: 1.00,
    output: 5.00,
    cached: 0.10,
};

pub fn get_model_pricing(model: &str) -> ModelPricing {
    let low = model.trim().to_ascii_lowercase();
    if low.is_empty() {
        return DEFAULT_PRICING;
    }
    let mut best: Option<(usize, ModelPricing)> = None;
    for &(key, price) in MODEL_PRICING_TABLE {
        if low.contains(key) && best.map(|(len, _)| key.len() > len).unwrap_or(true) {
            best = Some((key.len(), price));
        }
    }
    if let Some((_, price)) = best {
        return price;
    }
    if low.contains("opus") || low.contains("fable") {
        return MODEL_PRICING_TABLE[9].1;
    }
    if low.contains("sonnet") {
        return MODEL_PRICING_TABLE[8].1;
    }
    if low.contains("haiku") {
        return MODEL_PRICING_TABLE[10].1;
    }
    if low.contains("flash") {
        return MODEL_PRICING_TABLE[6].1;
    }
    if low.contains("pro") && low.contains("gemini") {
        return MODEL_PRICING_TABLE[7].1;
    }
    DEFAULT_PRICING
}

pub fn compute_step_cost(model: &str, uncached_in: u64, cached_in: u64, out_tok: u64) -> CostBreakdown {
    let p = get_model_pricing(model);
    let c_in = (uncached_in as f64 / 1_000_000.0) * p.input;
    let c_cache = (cached_in as f64 / 1_000_000.0) * p.cached;
    let c_out = (out_tok as f64 / 1_000_000.0) * p.output;
    let c_saved = (cached_in as f64 / 1_000_000.0) * (p.input - p.cached).max(0.0);
    CostBreakdown {
        input_cost: c_in,
        cache_cost: c_cache,
        output_cost: c_out,
        total_cost: c_in + c_cache + c_out,
        cache_saved: c_saved,
    }
}

fn fmt_tok_short(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn fmt_usd_short(v: f64) -> String {
    if v >= 1.0 {
        format!("${v:.2}")
    } else if v >= 0.01 {
        format!("${v:.3}")
    } else {
        format!("${v:.4}")
    }
}

pub fn get_model_context_profile(model: &str, source: &str) -> ModelContextProfile {
    let low = model.trim().to_ascii_lowercase();
    if low.contains("1m") || low.contains("gemini") {
        return ModelContextProfile {
            context_window: 1_000_000,
            auto_compact_at: 500_000,
            compact_at: 150_000,
            new_session_at: 300_000,
        };
    }
    if low.contains("claude")
        || low.contains("opus")
        || low.contains("sonnet")
        || low.contains("haiku")
        || low.contains("fable")
    {
        return ModelContextProfile {
            context_window: 200_000,
            auto_compact_at: 170_000,
            compact_at: 110_000,
            new_session_at: 155_000,
        };
    }
    if low.contains("gpt-5") || low.contains("o3") || low.contains("o1") {
        return ModelContextProfile {
            context_window: 256_000,
            auto_compact_at: 200_000,
            compact_at: 120_000,
            new_session_at: 180_000,
        };
    }
    if low.contains("gpt-4o") || low.contains("deepseek") {
        return ModelContextProfile {
            context_window: 128_000,
            auto_compact_at: 105_000,
            compact_at: 70_000,
            new_session_at: 100_000,
        };
    }
    if source == "claude-code" {
        return ModelContextProfile {
            context_window: 200_000,
            auto_compact_at: 170_000,
            compact_at: 110_000,
            new_session_at: 155_000,
        };
    }
    if source == "agy-cli" || source == "agy-ide" {
        return ModelContextProfile {
            context_window: 1_000_000,
            auto_compact_at: 500_000,
            compact_at: 150_000,
            new_session_at: 300_000,
        };
    }
    ModelContextProfile {
        context_window: 200_000,
        auto_compact_at: 170_000,
        compact_at: 110_000,
        new_session_at: 155_000,
    }
}

fn detect_compaction_positions(token_steps: &[SessionStepPoint]) -> Vec<(usize, CompactionEvent)> {
    let mut out = Vec::new();
    for i in 1..token_steps.len() {
        let prev = token_steps[i - 1].total_input_tokens;
        let curr = token_steps[i].total_input_tokens;
        if prev == 0 || curr >= prev {
            continue;
        }
        let explicit = token_steps[i].is_explicit_compaction;
        let heuristic_drop = prev >= 60_000
            && (prev - curr) >= 30_000
            && (curr as f64) <= (prev as f64) * 0.62
            && token_steps
                .get(i + 1)
                .map(|next| (next.total_input_tokens as f64) < (prev as f64) * 0.85)
                .unwrap_or(true);
        if explicit || heuristic_drop {
            let reduction_pct =
                (((prev.saturating_sub(curr)) as f64 / prev.max(1) as f64) * 1000.0).round()
                    / 10.0;
            out.push((
                i,
                CompactionEvent {
                    step_index: token_steps[i].step_index,
                    before_tokens: prev,
                    after_tokens: curr,
                    reduction_pct,
                    explicit,
                },
            ));
        }
    }
    out
}

pub fn detect_compactions(token_steps: &[SessionStepPoint]) -> Vec<CompactionEvent> {
    detect_compaction_positions(token_steps)
        .into_iter()
        .map(|(_, ev)| ev)
        .collect()
}

fn select_downsampled_indices(
    token_steps: &[SessionStepPoint],
    compact_positions: &HashSet<usize>,
    max_points: usize,
) -> Vec<usize> {
    let n = token_steps.len();
    if n == 0 || max_points == 0 {
        return Vec::new();
    }
    if n <= max_points {
        return (0..n).collect();
    }
    if max_points == 1 {
        return vec![n - 1];
    }

    let mut mandatory = BTreeSet::new();
    mandatory.insert(0);
    mandatory.insert(n - 1);

    for &idx in compact_positions {
        if idx < n {
            mandatory.insert(idx);
            if idx > 0 {
                mandatory.insert(idx - 1);
            }
        }
    }

    if let Some((peak_idx, _)) = token_steps
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| s.total_input_tokens)
    {
        mandatory.insert(peak_idx);
    }

    let mut reset_budget = 6usize;
    for (idx, s) in token_steps.iter().enumerate() {
        if reset_budget == 0 || mandatory.len() >= max_points {
            break;
        }
        if !compact_positions.contains(&idx)
            && s.total_input_tokens > 30_000
            && s.cache_hit_pct < 20.0
        {
            mandatory.insert(idx);
            reset_budget -= 1;
        }
    }

    let remaining = max_points.saturating_sub(mandatory.len());
    if remaining > 0 {
        for b in 0..remaining {
            let start = (b * n) / remaining;
            let end = (((b + 1) * n) / remaining).min(n).max(start + 1);
            if let Some((best_idx, _)) = token_steps[start..end]
                .iter()
                .enumerate()
                .max_by_key(|(_, s)| s.total_input_tokens)
            {
                mandatory.insert(start + best_idx);
            }
        }
    }

    let chosen: Vec<usize> = mandatory.into_iter().collect();
    if chosen.len() > max_points {
        let mut thinned = Vec::with_capacity(max_points);
        for k in 0..max_points {
            let pos = (k * (chosen.len() - 1)) / (max_points - 1);
            thinned.push(chosen[pos]);
        }
        thinned.dedup();
        return thinned;
    }
    chosen
}

pub fn build_context_timeline(
    token_steps: &[SessionStepPoint],
    _compactions: &[CompactionEvent],
    context_window: u64,
    max_points: usize,
) -> Vec<ContextTimelinePoint> {
    let compact_positions: HashSet<usize> = detect_compaction_positions(token_steps)
        .into_iter()
        .map(|(idx, _)| idx)
        .collect();
    let indices = select_downsampled_indices(token_steps, &compact_positions, max_points);
    let win_denom = context_window.max(1) as f64;
    indices
        .into_iter()
        .map(|idx| {
            let s = &token_steps[idx];
            let is_compaction = compact_positions.contains(&idx);
            let is_cache_reset =
                !is_compaction && s.total_input_tokens > 30_000 && s.cache_hit_pct < 20.0;
            let wp = ((s.total_input_tokens as f64 / win_denom) * 1000.0).round() / 10.0;
            ContextTimelinePoint {
                step_index: s.step_index,
                total_input_tokens: s.total_input_tokens,
                cached_tokens: s.cached_tokens,
                uncached_input_tokens: s.uncached_input_tokens,
                output_tokens: s.output_tokens,
                window_pct: wp,
                cache_hit_pct: s.cache_hit_pct,
                is_compaction,
                is_cache_reset,
            }
        })
        .collect()
}

pub fn build_context_sparkline(
    token_steps: &[SessionStepPoint],
    _compactions: &[CompactionEvent],
    max_points: usize,
) -> Vec<u64> {
    let compact_positions: HashSet<usize> = detect_compaction_positions(token_steps)
        .into_iter()
        .map(|(idx, _)| idx)
        .collect();
    select_downsampled_indices(token_steps, &compact_positions, max_points)
        .into_iter()
        .map(|idx| token_steps[idx].total_input_tokens)
        .collect()
}

fn estimate_steps_until(current: u64, threshold: u64, growth_per_step: i64) -> Option<u32> {
    if current >= threshold || growth_per_step <= 0 {
        return None;
    }
    let steps = ((threshold - current) as f64 / growth_per_step as f64).ceil();
    if steps.is_finite() && steps >= 1.0 {
        Some(steps.min(9_999.0) as u32)
    } else {
        None
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn compute_optimum_score(
    token_steps: &[SessionStepPoint],
    peak_ctx: u64,
    overall_cache_pct: f64,
    user_turns: usize,
) -> OptimumSummary {
    compute_optimum_score_for_model(token_steps, peak_ctx, overall_cache_pct, user_turns, "", "")
}

pub fn compute_optimum_score_for_model(
    token_steps: &[SessionStepPoint],
    peak_ctx: u64,
    overall_cache_pct: f64,
    user_turns: usize,
    model: &str,
    source: &str,
) -> OptimumSummary {
    let profile = get_model_context_profile(model, source);
    let compaction_positions = detect_compaction_positions(token_steps);
    let compactions: Vec<CompactionEvent> = compaction_positions.iter().map(|(_, ev)| ev.clone()).collect();
    let last_compact_pos = compaction_positions.last().map(|(idx, _)| *idx);
    let compaction_count = compactions.len() as u32;

    let n = token_steps.len();
    let c_curr = if n == 0 {
        peak_ctx
    } else if n == 1 {
        token_steps[0].total_input_tokens
    } else {
        let last = token_steps[n - 1].total_input_tokens;
        let prev = token_steps[n - 2].total_input_tokens;
        let last_is_compact =
            last_compact_pos == Some(n - 1) || token_steps[n - 1].is_explicit_compaction;
        if last_is_compact {
            last
        } else if last < 5_000 && prev > 30_000 {
            prev
        } else {
            last
        }
    };

    let total_cost: f64 = token_steps.iter().map(|s| s.total_cost).sum();
    let mean_cost = if n > 0 { total_cost / n as f64 } else { 0.0 };
    let w = if n > 0 {
        ((n as f64) / 4.0).round().clamp(3.0, 12.0) as usize
    } else {
        1
    };
    let marginal_start = if let Some(lc) = last_compact_pos {
        if lc + 1 < n {
            n.saturating_sub(w).max(lc + 1)
        } else {
            lc
        }
    } else {
        n.saturating_sub(w)
    };
    let recent_slice = &token_steps[marginal_start..];
    let marginal = if !recent_slice.is_empty() {
        recent_slice.iter().map(|s| s.total_cost).sum::<f64>() / recent_slice.len() as f64
    } else {
        0.0
    };

    let ctx_pct = ((c_curr as f64 / profile.new_session_at.max(1) as f64) * 1000.0).round() / 10.0;
    let window_pct =
        ((c_curr as f64 / profile.context_window.max(1) as f64) * 1000.0).round() / 10.0;

    if n < 4 && c_curr < profile.compact_at / 3 && compactions.is_empty() {
        let turn_txt = if user_turns > 0 {
            format!(" ({user_turns} lượt hỏi)")
        } else {
            String::new()
        };
        return OptimumSummary {
            state: "wait".to_string(),
            label: "Mới bắt đầu".to_string(),
            score: 100,
            current_context: c_curr,
            ctx_pct,
            window_pct,
            recommended_action: "wait".to_string(),
            action_title: "Mới bắt đầu".to_string(),
            action_guide: format!(
                "Ngữ cảnh còn rất nhẹ ({} / {} window) — cứ tiếp tục làm việc bình thường.",
                fmt_tok_short(c_curr),
                fmt_tok_short(profile.context_window)
            ),
            context_window_limit: profile.context_window,
            auto_compact_at: profile.auto_compact_at,
            ctx_compact_threshold: profile.compact_at,
            ctx_new_session_threshold: profile.new_session_at,
            compaction_count: 0,
            avg_ctx_growth_per_step: 0,
            est_steps_to_compact: None,
            est_steps_to_new_session: None,
            est_steps_to_auto_compact: None,
            cache_reset_step: None,
            marginal_cost: marginal,
            mean_cost,
            recent_cache_pct: (overall_cache_pct * 10.0).round() / 10.0,
            delta_uncached: 0,
            reason: format!(
                "Mới {n} bước{turn_txt}, ngữ cảnh {} — cứ tiếp tục thoải mái.",
                fmt_tok_short(c_curr)
            ),
        };
    }

    let epoch_start = last_compact_pos.unwrap_or(0);
    let epoch_steps = &token_steps[epoch_start..];
    let avg_ctx_growth_per_step = if epoch_steps.len() >= 2 {
        let tail_len = epoch_steps.len().min(13);
        let tail = &epoch_steps[epoch_steps.len() - tail_len..];
        let first_v = tail.first().map(|s| s.total_input_tokens).unwrap_or(0) as i64;
        let last_v = tail.last().map(|s| s.total_input_tokens).unwrap_or(0) as i64;
        (last_v - first_v) / (tail.len().saturating_sub(1).max(1) as i64)
    } else {
        0
    };

    let est_steps_to_compact =
        estimate_steps_until(c_curr, profile.compact_at, avg_ctx_growth_per_step);
    let est_steps_to_new_session =
        estimate_steps_until(c_curr, profile.new_session_at, avg_ctx_growth_per_step);
    let est_steps_to_auto_compact =
        estimate_steps_until(c_curr, profile.auto_compact_at, avg_ctx_growth_per_step);

    let post_compact_start = last_compact_pos
        .map(|p| p + 1)
        .unwrap_or_else(|| usize::from(n > 1));
    let (r_cache, delta_u) = if post_compact_start >= n {
        ((overall_cache_pct / 100.0).clamp(0.0, 1.0), 0.0)
    } else {
        let w_ser = w.min(n).max(3).min(n);
        let start_idx = n.saturating_sub(w_ser).max(post_compact_start);
        let recent = &token_steps[start_idx..];
        let sum_in: u64 = recent.iter().map(|s| s.total_input_tokens).sum();
        let sum_cached: u64 = recent.iter().map(|s| s.cached_tokens).sum();
        let sum_uncached: u64 = recent.iter().map(|s| s.uncached_input_tokens).sum();
        let rc = if sum_in > 0 {
            (sum_cached as f64 / sum_in as f64).clamp(0.0, 1.0)
        } else {
            (overall_cache_pct / 100.0).clamp(0.0, 1.0)
        };
        let du = sum_uncached as f64 / recent.len().max(1) as f64;
        (rc, du)
    };
    let recent_cache_pct = r_cache * 100.0;

    let min_reset_idx = last_compact_pos.map(|p| p + 1).unwrap_or(0);
    let mut cache_reset_step: Option<usize> = None;
    let mut p_reset = 0.0f64;
    for (age, (idx, s)) in token_steps.iter().enumerate().rev().take(3).enumerate() {
        if idx < min_reset_idx {
            break;
        }
        if s.total_input_tokens > 30_000
            && (s.cached_tokens as f64) < 0.2 * (s.total_input_tokens as f64)
        {
            p_reset = match age {
                0 => 1.0,
                1 => 0.7,
                _ => 0.4,
            };
            cache_reset_step = Some(s.step_index);
            break;
        }
    }

    let ctx_crit_eff = profile.new_session_at.max(50_000);
    let u = ((c_curr as f64 - 20_000.0) / (ctx_crit_eff as f64 - 20_000.0)).clamp(0.0, 1.3);
    let p_ctx = u.powf(1.65).clamp(0.0, 1.0);
    let p_miss = ((0.92 - r_cache) / 0.52).clamp(0.0, 1.0);
    let p_creep = ((delta_u - 4_000.0) / 36_000.0).clamp(0.0, 1.0);
    let s_ctx = if c_curr <= 25_000 {
        0.0
    } else {
        (c_curr as f64 / 50_000.0).clamp(0.2, 1.0)
    };
    let p_econ = s_ctx * (0.55 * p_miss + 0.45 * p_creep);
    let p_depth = ((n as f64 - 30.0) / 140.0).clamp(0.0, 1.0);
    let ratio = if mean_cost > 0.0 {
        marginal / mean_cost
    } else {
        1.0
    };
    let p_cost = s_ctx * ((ratio - 1.3) / 1.2).clamp(0.0, 1.0);
    let p_reset_weighted = p_reset * s_ctx;

    let compact_scale =
        0.5 + 0.5 * (c_curr as f64 / profile.compact_at.max(1) as f64).clamp(0.0, 1.0);
    let p_compact = match compactions.len() {
        0 => 0.0,
        1 => 0.18 * compact_scale,
        2 => 0.55 * compact_scale,
        _ => 0.85,
    };

    let w_total = 0.34 * p_ctx
        + 0.18 * p_econ
        + 0.13 * p_cost
        + 0.11 * p_reset_weighted
        + 0.10 * p_depth
        + 0.14 * p_compact;
    let mut p_total = w_total.max(p_ctx.powf(1.15)).clamp(0.0, 1.0);

    let need_new_session = compactions.len() >= 3
        || (compactions.len() >= 2 && c_curr >= (profile.compact_at as f64 * 0.70) as u64)
        || c_curr >= profile.new_session_at
        || (c_curr >= (profile.compact_at as f64 * 0.85) as u64
            && (cache_reset_step.is_some() || recent_cache_pct < 45.0))
        || (compactions.len() >= 1 && c_curr >= (profile.compact_at as f64 * 1.15) as u64);

    if need_new_session {
        p_total = p_total.max(0.77);
    }

    let mut score = (100.0 * (1.0 - p_total)).round().clamp(0.0, 100.0) as u8;
    if score < 25 {
        p_total = p_total.max(0.76);
        score = score.min(24);
    }

    let need_compact = !need_new_session
        && score >= 25
        && (c_curr >= profile.compact_at
            || (c_curr >= (profile.compact_at as f64 * 0.80) as u64
                && (est_steps_to_compact.is_some_and(|e| e <= 8)
                    || recent_cache_pct < 70.0
                    || ratio >= 1.6))
            || score < 58);

    if need_compact {
        score = score.clamp(25, 64);
    }
    let _ = p_total;

    let (recommended_action, state, label, action_title, action_guide) = if need_new_session
        || score < 25
    {
        let guide = if compactions.len() >= 2 {
            format!(
                "Phiên đã nén {compaction_count} lần nên ngữ cảnh gốc đã bị tóm tắt nhiều tầng. Hãy copy prompt bàn giao sang phiên mới để model làm việc sạch, nhanh và chính xác hơn."
            )
        } else if cache_reset_step.is_some() || recent_cache_pct < 45.0 {
            format!(
                "Cache đã rớt còn {recent_cache_pct:.0}% ở mức ngữ cảnh {} — mở phiên mới giúp tái dựng prefix nhỏ và tiết kiệm token hơn giữ phiên cũ.",
                fmt_tok_short(c_curr)
            )
        } else {
            format!(
                "Ngữ cảnh {} đã vượt ngưỡng hiệu quả {} (cửa sổ {}). Nén tiếp sẽ giữ lại nhiều nhiễu — nên copy prompt bàn giao và mở phiên mới.",
                fmt_tok_short(c_curr),
                fmt_tok_short(profile.new_session_at),
                fmt_tok_short(profile.context_window)
            )
        };
        (
            "new_session",
            "new",
            "Đổi phiên",
            "Nên đổi phiên mới",
            guide,
        )
    } else if need_compact {
        let guide = format!(
            "Ngữ cảnh {} đang ở vùng vàng để /compact (giảm ~70–85% token lịch sử, giữ mạch việc và tránh chạm mốc tự nén {}). Chạy /compact ngay sau khi chốt xong bước hiện tại.",
            fmt_tok_short(c_curr),
            fmt_tok_short(profile.auto_compact_at)
        );
        (
            "compact",
            "near",
            "Nên /compact",
            "Nên chạy /compact",
            guide,
        )
    } else {
        let forecast = match est_steps_to_compact {
            Some(steps_left) => format!(
                " Ước tính còn ~{steps_left} bước nữa tới mốc nên /compact ({}).",
                fmt_tok_short(profile.compact_at)
            ),
            None => String::new(),
        };
        let guide = format!(
            "Ngữ cảnh {} ({:.1}% cửa sổ {}) và cache {:.0}% đang trong vùng tối ưu.{forecast}",
            fmt_tok_short(c_curr),
            window_pct,
            fmt_tok_short(profile.context_window),
            recent_cache_pct
        );
        (
            "continue",
            "ok",
            "Tối ưu",
            "Tiếp tục tối ưu",
            guide,
        )
    };

    let mut why = Vec::new();
    if c_curr >= profile.new_session_at {
        why.push(format!(
            "Ngữ cảnh {} vượt ngưỡng đổi phiên {}",
            fmt_tok_short(c_curr),
            fmt_tok_short(profile.new_session_at)
        ));
    } else if c_curr >= profile.compact_at {
        why.push(format!(
            "Ngữ cảnh {} chạm vùng /compact ({})",
            fmt_tok_short(c_curr),
            fmt_tok_short(profile.compact_at)
        ));
    } else {
        why.push(format!(
            "Ngữ cảnh {} ({:.1}% của {})",
            fmt_tok_short(c_curr),
            window_pct,
            fmt_tok_short(profile.context_window)
        ));
    }

    if compaction_count > 0 {
        why.push(format!("đã nén {compaction_count} lần"));
    }

    if delta_u >= 25_000.0 || (c_curr > 40_000 && recent_cache_pct < 65.0) {
        why.push(format!(
            "cache gần đây thấp ({recent_cache_pct:.0}%, nạp mới ~{} tok/bước)",
            fmt_tok_short(delta_u.round() as u64)
        ));
    } else if recent_cache_pct >= 90.0 && delta_u <= 6_000.0 {
        why.push(format!(
            "cache rất tốt ({recent_cache_pct:.0}%, chỉ +{} tok mới/bước)",
            fmt_tok_short(delta_u.round() as u64)
        ));
    } else {
        why.push(format!(
            "cache gần đây {recent_cache_pct:.0}% (+{} tok mới/bước)",
            fmt_tok_short(delta_u.round() as u64)
        ));
    }

    if let Some(reset_step) = cache_reset_step {
        why.push(format!("vừa mất cache ở bước #{reset_step}"));
    }
    why.push(format!(
        "biên {}/bước vs TB {}/bước (x{ratio:.1})",
        fmt_usd_short(marginal),
        fmt_usd_short(mean_cost)
    ));

    OptimumSummary {
        state: state.to_string(),
        label: label.to_string(),
        score,
        current_context: c_curr,
        ctx_pct,
        window_pct,
        recommended_action: recommended_action.to_string(),
        action_title: action_title.to_string(),
        action_guide,
        context_window_limit: profile.context_window,
        auto_compact_at: profile.auto_compact_at,
        ctx_compact_threshold: profile.compact_at,
        ctx_new_session_threshold: profile.new_session_at,
        compaction_count,
        avg_ctx_growth_per_step,
        est_steps_to_compact,
        est_steps_to_new_session,
        est_steps_to_auto_compact,
        cache_reset_step,
        marginal_cost: marginal,
        mean_cost,
        recent_cache_pct: (recent_cache_pct * 10.0).round() / 10.0,
        delta_uncached: delta_u.round() as u64,
        reason: format!("{}.", why.join("; ")),
    }
}

pub fn compute_cost_trend(token_steps: &[SessionStepPoint]) -> CostTrendSummary {
    let n = token_steps.len();
    if n == 0 {
        return CostTrendSummary {
            volatility_label: "Chưa có dữ liệu".to_string(),
            trend_state: "flat".to_string(),
            trend_label: "Chưa đủ bước".to_string(),
            summary: "Chưa có bước gọi model nào.".to_string(),
            ..Default::default()
        };
    }

    let mut min_c = f64::MAX;
    let mut max_c = 0.0f64;
    let mut sum_c = 0.0f64;
    for s in token_steps {
        let c = s.total_cost;
        if c < min_c {
            min_c = c;
        }
        if c > max_c {
            max_c = c;
        }
        sum_c += c;
    }
    let mean_c = sum_c / n as f64;
    let var_c: f64 = token_steps
        .iter()
        .map(|s| {
            let d = s.total_cost - mean_c;
            d * d
        })
        .sum::<f64>()
        / n as f64;
    let std_c = var_c.sqrt();
    let cv_pct = if mean_c > 1e-12 {
        ((std_c / mean_c) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    let vol_label = if n < 3 {
        "Chưa đủ bước"
    } else if cv_pct < 35.0 {
        "Ổn định"
    } else if cv_pct < 75.0 {
        "Dao động vừa"
    } else {
        "Dao động mạnh"
    };

    let slope = if n >= 2 {
        let x_mean = (n - 1) as f64 / 2.0;
        let num: f64 = token_steps
            .iter()
            .enumerate()
            .map(|(i, s)| (i as f64 - x_mean) * (s.total_cost - mean_c))
            .sum();
        let den: f64 = (0..n).map(|i| (i as f64 - x_mean).powi(2)).sum();
        if den > 0.0 { num / den } else { 0.0 }
    } else {
        0.0
    };

    let mid = (n / 2).max(1);
    let first_avg = token_steps[..mid].iter().map(|s| s.total_cost).sum::<f64>() / mid as f64;
    let second_slice = if mid < n { &token_steps[mid..] } else { token_steps };
    let second_avg =
        second_slice.iter().map(|s| s.total_cost).sum::<f64>() / second_slice.len() as f64;
    let half_change_pct = if first_avg > 1e-12 {
        (((second_avg - first_avg) / first_avg) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    let (t_state, t_label) = if n < 4 {
        ("flat", "Chưa đủ bước")
    } else if half_change_pct >= 25.0 && slope > 0.0 {
        ("up_fast", "Tăng nhanh")
    } else if half_change_pct >= 10.0 && slope > 0.0 {
        ("up", "Tăng nhẹ")
    } else if half_change_pct <= -15.0 && slope < 0.0 {
        ("down", "Đang giảm")
    } else {
        ("flat", "Đi ngang")
    };

    let sign = if slope >= 0.0 { "+" } else { "-" };
    let pct_sign = if half_change_pct >= 0.0 { "+" } else { "" };
    let summary = format!(
        "Nửa sau so với nửa đầu {pct_sign}{half_change_pct:.0}% (tốc độ {sign}{}/bước); {} ({}–{}).",
        fmt_usd_short(slope.abs()),
        vol_label.to_lowercase(),
        fmt_usd_short(min_c),
        fmt_usd_short(max_c)
    );

    CostTrendSummary {
        min_cost: min_c,
        max_cost: max_c,
        mean_cost: mean_c,
        cv_pct,
        volatility_label: vol_label.to_string(),
        slope_per_step: slope,
        first_half_avg: first_avg,
        second_half_avg: second_avg,
        half_change_pct,
        trend_state: t_state.to_string(),
        trend_label: t_label.to_string(),
        summary,
    }
}

fn find_transcript_for_session(session_id: &str) -> Option<(PathBuf, &'static str)> {
    if let Ok(cli_dir) = gemini_cli_dir() {
        let p = cli_dir
            .join("brain")
            .join(session_id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if p.is_file() {
            return Some((p, "agy-cli"));
        }
        if let Some(desktop_root) = cli_dir.parent() {
            let p2 = desktop_root
                .join("antigravity")
                .join("brain")
                .join(session_id)
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if p2.is_file() {
                return Some((p2, "agy-ide"));
            }
        }
    }

    if let Ok(claude_dir) = claude_cli_dir() {
        let proj = claude_dir.join("projects");
        if let Ok(entries) = fs::read_dir(proj) {
            for entry in entries.flatten() {
                let candidate = entry.path().join(format!("{session_id}.jsonl"));
                if candidate.is_file() {
                    return Some((candidate, "claude-code"));
                }
            }
        }
    }
    None
}

fn truncate_line(s: &str, max_chars: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let head: String = collapsed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

fn extract_user_prompt(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let rest = &raw[start + "<USER_REQUEST>".len()..];
        let body = if let Some(end) = rest.find("</USER_REQUEST>") {
            &rest[..end]
        } else {
            rest
        };
        return truncate_line(body, 110);
    }
    truncate_line(raw, 110)
}

fn extract_agy_tool_names(val: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = val.get("tool_calls").and_then(|v| v.as_array()) else {
        return out;
    };
    for tc in arr {
        if let Some(name) = tc
            .get("name")
            .or_else(|| tc.get("tool_name"))
            .or_else(|| tc.get("function").and_then(|f| f.get("name")))
            .and_then(|v| v.as_str())
        {
            if !name.is_empty() {
                out.push(name.to_string());
            }
        } else if let Some(s) = tc.as_str() {
            if !s.is_empty() {
                out.push(s.to_string());
            }
        }
    }
    out
}

pub fn analyze_transcript_file(
    path: &Path,
    session_id: &str,
    source: &str,
) -> Result<SessionAnalyticsReport, String> {
    let file = File::open(path).map_err(|e| format!("Không mở được transcript: {e}"))?;
    let reader = BufReader::new(file);

    let mut title = String::new();
    let mut last_model = String::new();
    let mut first_ts: i64 = 0;
    let mut last_ts: i64 = 0;
    let mut user_turns: usize = 0;
    let mut tool_calls: usize = 0;
    let mut error_count: usize = 0;
    let mut prev_ctx: u64 = 0;
    let mut peak_context: u64 = 0;

    let mut total_uncached_in: u64 = 0;
    let mut total_cached_in: u64 = 0;
    let mut total_out: u64 = 0;
    let mut total_in_cost = 0.0f64;
    let mut total_cache_cost = 0.0f64;
    let mut total_out_cost = 0.0f64;
    let mut total_cost = 0.0f64;
    let mut total_saved = 0.0f64;

    let mut tools_map: HashMap<String, usize> = HashMap::new();
    let mut models_map: HashMap<String, (usize, u64, u64, u64, f64)> = HashMap::new();
    let mut token_steps: Vec<SessionStepPoint> = Vec::new();
    let mut pending_compaction = false;

    for (line_no, line_res) in reader.lines().enumerate() {
        let Ok(raw_line) = line_res else { continue };
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };

        let ts_str = val
            .get("created_at")
            .or_else(|| val.get("timestamp"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Ok(dt) = DateTime::parse_from_rfc3339(ts_str) {
            let sec = dt.timestamp();
            if first_ts == 0 || sec < first_ts {
                first_ts = sec;
            }
            if sec > last_ts {
                last_ts = sec;
            }
        }

        if source == "claude-code" {
            let typ = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let subtype = val.get("subtype").and_then(|v| v.as_str()).unwrap_or("");
            let is_compact_marker = subtype == "compact_boundary"
                || val.get("isCompactSummary").and_then(|v| v.as_bool()) == Some(true)
                || typ == "summary";
            if typ == "user" {
                user_turns += 1;
                if title.is_empty() {
                    if let Some(txt) = val
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_str())
                    {
                        title = truncate_line(txt, 110);
                    }
                }
            }
            let Some(msg) = val.get("message") else {
                if is_compact_marker {
                    pending_compaction = true;
                }
                continue;
            };
            if let Some(blocks) = msg.get("content").and_then(|c| c.as_array()) {
                for b in blocks {
                    if b.get("type").and_then(|t| t.as_str()) == Some("tool_use") {
                        if let Some(name) = b.get("name").and_then(|n| n.as_str()) {
                            tool_calls += 1;
                            *tools_map.entry(name.to_string()).or_insert(0) += 1;
                        }
                    }
                }
            }
            let Some(usage) = msg.get("usage") else {
                if is_compact_marker {
                    pending_compaction = true;
                }
                continue;
            };
            let model_raw = msg
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if model_raw.is_empty() || model_raw == "<synthetic>" || model_raw == "unknown" {
                if is_compact_marker {
                    pending_compaction = true;
                }
                continue;
            }
            last_model = model_raw.to_string();
            let uncached_in = usage.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0)
                + usage
                    .get("cache_creation_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
            let cached_in = usage
                .get("cache_read_input_tokens")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let out_tok = usage.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
            let total_in = uncached_in + cached_in;
            if total_in + out_tok == 0 {
                if is_compact_marker {
                    pending_compaction = true;
                }
                continue;
            }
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
            peak_context = peak_context.max(total_in);

            let cb = compute_step_cost(model_raw, uncached_in, cached_in, out_tok);
            total_uncached_in += uncached_in;
            total_cached_in += cached_in;
            total_out += out_tok;
            total_in_cost += cb.input_cost;
            total_cache_cost += cb.cache_cost;
            total_out_cost += cb.output_cost;
            total_cost += cb.total_cost;
            total_saved += cb.cache_saved;

            let m_slot = models_map
                .entry(model_raw.to_string())
                .or_insert((0, 0, 0, 0, 0.0));
            m_slot.0 += 1;
            m_slot.1 += total_in;
            m_slot.2 += cached_in;
            m_slot.3 += out_tok;
            m_slot.4 += cb.total_cost;

            let hit = if total_in > 0 {
                ((cached_in as f64 / total_in as f64) * 1000.0).round() / 10.0
            } else {
                0.0
            };
            token_steps.push(SessionStepPoint {
                step_index: line_no,
                model: model_raw.to_string(),
                uncached_input_tokens: uncached_in,
                cached_tokens: cached_in,
                output_tokens: out_tok,
                total_input_tokens: total_in,
                delta_context: delta_ctx,
                cache_hit_pct: hit,
                input_cost: cb.input_cost,
                cache_cost: cb.cache_cost,
                output_cost: cb.output_cost,
                total_cost: cb.total_cost,
                cache_saved: cb.cache_saved,
                tools: Vec::new(),
                is_explicit_compaction,
            });
            continue;
        }

        // Antigravity CLI / IDE transcript.jsonl
        let step_idx = val
            .get("step_index")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(line_no);
        let step_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let is_agy_compact_marker = step_type == "CHECKPOINT"
            || step_type.to_ascii_uppercase().contains("COMPACT");
        let status = val.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if status.eq_ignore_ascii_case("ERROR") || val.get("error").is_some_and(|e| !e.is_null()) {
            error_count += 1;
        }
        if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
            let clean = m.trim();
            if !clean.is_empty() && clean != "unknown" {
                last_model = clean.to_string();
            }
        }
        if step_type == "USER_INPUT" {
            user_turns += 1;
            if title.is_empty() {
                if let Some(c) = val.get("content") {
                    let s = match c.as_str() {
                        Some(st) => st.to_string(),
                        None => c.to_string(),
                    };
                    title = extract_user_prompt(&s);
                }
            }
        }

        let tool_names = extract_agy_tool_names(&val);
        if !tool_names.is_empty() {
            tool_calls += tool_names.len();
            for tn in &tool_names {
                *tools_map.entry(tn.clone()).or_insert(0) += 1;
            }
        }

        let uncached_in = val.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let cached_in = val
            .get("cache_read_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let out_tok = val.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        let total_in = uncached_in + cached_in;
        let total_tok = total_in + out_tok;
        if total_tok == 0 {
            if is_agy_compact_marker {
                pending_compaction = true;
            }
            continue;
        }

        let model_used = if !last_model.is_empty() {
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
        peak_context = peak_context.max(total_in);

        let cb = compute_step_cost(&model_used, uncached_in, cached_in, out_tok);
        total_uncached_in += uncached_in;
        total_cached_in += cached_in;
        total_out += out_tok;
        total_in_cost += cb.input_cost;
        total_cache_cost += cb.cache_cost;
        total_out_cost += cb.output_cost;
        total_cost += cb.total_cost;
        total_saved += cb.cache_saved;

        let m_slot = models_map
            .entry(model_used.clone())
            .or_insert((0, 0, 0, 0, 0.0));
        m_slot.0 += 1;
        m_slot.1 += total_in;
        m_slot.2 += cached_in;
        m_slot.3 += out_tok;
        m_slot.4 += cb.total_cost;

        let hit = if total_in > 0 {
            ((cached_in as f64 / total_in as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };
        token_steps.push(SessionStepPoint {
            step_index: step_idx,
            model: model_used,
            uncached_input_tokens: uncached_in,
            cached_tokens: cached_in,
            output_tokens: out_tok,
            total_input_tokens: total_in,
            delta_context: delta_ctx,
            cache_hit_pct: hit,
            input_cost: cb.input_cost,
            cache_cost: cb.cache_cost,
            output_cost: cb.output_cost,
            total_cost: cb.total_cost,
            cache_saved: cb.cache_saved,
            tools: tool_names,
            is_explicit_compaction,
        });
        if is_agy_compact_marker {
            pending_compaction = true;
        }
    }

    let total_in_all = total_uncached_in + total_cached_in;
    let total_all = total_in_all + total_out;
    let cache_hit_pct = if total_in_all > 0 {
        ((total_cached_in as f64 / total_in_all as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    let mut models: Vec<SessionModelBreakdown> = models_map
        .into_iter()
        .map(|(model, (steps, input_tokens, cached_tokens, output_tokens, cost))| {
            SessionModelBreakdown {
                display_name: format_model_display_name(&model),
                model,
                steps,
                input_tokens,
                cached_tokens,
                output_tokens,
                cost,
            }
        })
        .collect();
    models.sort_by(|a, b| {
        b.cost
            .partial_cmp(&a.cost)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.steps.cmp(&a.steps))
    });

    let primary_model = models
        .first()
        .map(|m| m.display_name.clone())
        .unwrap_or_else(|| {
            if last_model.is_empty() {
                "—".to_string()
            } else {
                format_model_display_name(&last_model)
            }
        });

    let mut tools: Vec<SessionToolStat> = tools_map
        .into_iter()
        .map(|(name, count)| SessionToolStat { name, count })
        .collect();
    tools.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    tools.truncate(16);

    let primary_raw_model = models
        .first()
        .map(|m| m.model.as_str())
        .filter(|s| !s.is_empty() && *s != "unknown")
        .unwrap_or(last_model.as_str());
    let compactions = detect_compactions(&token_steps);
    let optimum = compute_optimum_score_for_model(
        &token_steps,
        peak_context,
        cache_hit_pct,
        user_turns,
        primary_raw_model,
        source,
    );
    let cost_trend = compute_cost_trend(&token_steps);
    let context_timeline = build_context_timeline(
        &token_steps,
        &compactions,
        optimum.context_window_limit,
        140,
    );
    let total_token_steps = token_steps.len();

    // Keep last 80 token steps for responsive chart IPC while preserving full totals/optimum/trend
    let chart_steps = if token_steps.len() > 80 {
        token_steps.split_off(token_steps.len() - 80)
    } else {
        token_steps
    };

    let cost_per_turn = if user_turns > 0 {
        total_cost / user_turns as f64
    } else {
        total_cost
    };

    Ok(SessionAnalyticsReport {
        session_id: session_id.to_string(),
        title: if title.is_empty() {
            format!("Session {}", &session_id.chars().take(8).collect::<String>())
        } else {
            title
        },
        source: source.to_string(),
        primary_model,
        user_turns,
        token_steps: total_token_steps,
        tool_calls,
        error_count,
        duration_seconds: if first_ts > 0 && last_ts >= first_ts {
            last_ts - first_ts
        } else {
            0
        },
        usd_to_vnd: USD_TO_VND,
        input_tokens: total_in_all,
        uncached_input_tokens: total_uncached_in,
        cached_tokens: total_cached_in,
        output_tokens: total_out,
        total_tokens: total_all,
        cache_hit_pct,
        peak_context,
        current_context: optimum.current_context,
        ctx_crit: optimum.ctx_new_session_threshold.max(CTX_CRIT),
        context_window_limit: optimum.context_window_limit,
        auto_compact_at: optimum.auto_compact_at,
        ctx_compact_threshold: optimum.ctx_compact_threshold,
        ctx_new_session_threshold: optimum.ctx_new_session_threshold,
        compaction_count: compactions.len() as u32,
        compactions,
        context_timeline,
        total_cost,
        input_cost: total_in_cost,
        cache_cost: total_cache_cost,
        output_cost: total_out_cost,
        cache_saved: total_saved,
        cost_per_turn,
        optimum,
        cost_trend,
        models,
        tools,
        steps: chart_steps,
    })
}

pub fn analyze_session_by_id(conversation_id: &str) -> Result<SessionAnalyticsReport, String> {
    let sid = conversation_id.trim();
    if sid.is_empty()
        || !sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err("Session ID không hợp lệ.".to_string());
    }
    let (path, source) = find_transcript_for_session(sid).ok_or_else(|| {
        "Không tìm thấy file transcript cục bộ cho phiên này (có thể phiên rỗng hoặc đã dọn dẹp)."
            .to_string()
    })?;
    analyze_transcript_file(&path, sid, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn resolves_model_pricing_and_cache_savings() {
        let neon = get_model_pricing("gemini-4-neon-high");
        assert!((neon.input - 3.0).abs() < 1e-9);
        assert!((neon.cached - 0.15).abs() < 1e-9);

        let opus = get_model_pricing("claude-opus-4-6");
        assert!((opus.output - 25.0).abs() < 1e-9);

        // 1M uncached @ $3 + 1M cached @ $0.15 + 0.1M output @ $15 = $3.0 + $0.15 + $1.50 = $4.65; saved = $2.85
        let cb = compute_step_cost("gemini-4-neon", 1_000_000, 1_000_000, 100_000);
        assert!((cb.total_cost - 4.65).abs() < 1e-6);
        assert!((cb.cache_saved - 2.85).abs() < 1e-6);
    }

    #[test]
    fn computes_optimum_score_states_and_cache_reset_penalty() {
        let mk_step = |idx: usize, uncached: u64, cached: u64, out: u64| -> SessionStepPoint {
            let total_in = uncached + cached;
            let cb = compute_step_cost("gemini-4-hydrogen", uncached, cached, out);
            SessionStepPoint {
                step_index: idx,
                model: "gemini-4-hydrogen".to_string(),
                uncached_input_tokens: uncached,
                cached_tokens: cached,
                output_tokens: out,
                total_input_tokens: total_in,
                delta_context: 1000,
                cache_hit_pct: if total_in > 0 {
                    (cached as f64 / total_in as f64) * 100.0
                } else {
                    0.0
                },
                input_cost: cb.input_cost,
                cache_cost: cb.cache_cost,
                output_cost: cb.output_cost,
                total_cost: cb.total_cost,
                cache_saved: cb.cache_saved,
                tools: Vec::new(),
                is_explicit_compaction: false,
            }
        };

        // Early wait state
        let early = vec![mk_step(1, 5_000, 0, 200), mk_step(2, 1_000, 5_000, 300)];
        let res_early = compute_optimum_score(&early, 6_000, 45.0, 1);
        assert_eq!(res_early.state, "wait");
        assert_eq!(res_early.score, 100);

        // Healthy high-cache session (>= 6 steps passes "wait" warm-up guard)
        let ok_steps = vec![
            mk_step(1, 3_000, 35_000, 300),
            mk_step(2, 2_500, 38_000, 300),
            mk_step(3, 2_000, 40_000, 300),
            mk_step(4, 2_000, 42_000, 300),
            mk_step(5, 2_000, 44_000, 300),
            mk_step(6, 2_000, 48_000, 300),
        ];
        let res_ok = compute_optimum_score(&ok_steps, 50_000, 92.0, 2);
        assert_eq!(res_ok.state, "ok");
        assert!(res_ok.score >= 55);

        // Over 200K context with cache drop -> new session recommended
        let heavy_steps = vec![
            mk_step(1, 5_000, 180_000, 500),
            mk_step(2, 5_000, 190_000, 500),
            mk_step(3, 5_000, 200_000, 500),
            mk_step(4, 195_000, 15_000, 800), // cache reset!
        ];
        let res_new = compute_optimum_score(&heavy_steps, 210_000, 75.0, 5);
        assert_eq!(res_new.state, "new");
        assert!(res_new.score < 25);
        assert!(res_new.reason.contains("vừa mất cache ở bước #4"));
    }

    #[test]
    fn analyzes_synthetic_agy_transcript_end_to_end() {
        let tmp = std::env::temp_dir().join("zsd-analytics-test.jsonl");
        let mut f = File::create(&tmp).unwrap();
        writeln!(f, r#"{{"step_index":0,"type":"USER_INPUT","created_at":"2026-12-03T01:00:00Z","content":"<USER_REQUEST>Tối ưu zSD</USER_REQUEST>"}}"#).unwrap();
        writeln!(f, r#"{{"step_index":1,"type":"PLANNER_RESPONSE","model":"gemini-4-neon","created_at":"2026-12-03T01:00:05Z","input_tokens":10000,"cache_read_tokens":40000,"output_tokens":500,"tool_calls":[{{"name":"read_file"}}]}}"#).unwrap();
        writeln!(f, r#"{{"step_index":2,"type":"PLANNER_RESPONSE","model":"gemini-4-neon","created_at":"2026-12-03T01:00:25Z","input_tokens":5000,"cache_read_tokens":50000,"output_tokens":600}}"#).unwrap();

        let report = analyze_transcript_file(&tmp, "sess-12345", "agy-cli").unwrap();
        let _ = fs::remove_file(&tmp);

        assert_eq!(report.title, "Tối ưu zSD");
        assert_eq!(report.user_turns, 1);
        assert_eq!(report.token_steps, 2);
        assert_eq!(report.tool_calls, 1);
        assert_eq!(report.peak_context, 55_000);
        assert_eq!(report.tools[0].name, "read_file");
        assert_eq!(report.total_cost > 0.0, true);
        assert!(report.cache_saved > 0.0);
        assert_eq!(report.duration_seconds, 25);
        assert_eq!(report.context_window_limit, 1_000_000);
        assert_eq!(report.context_timeline.len(), 2);
    }

    #[test]
    fn selects_model_context_profiles_accurately() {
        let gem = get_model_context_profile("gemini-4-neon-xhigh", "agy-cli");
        assert_eq!(gem.context_window, 1_000_000);
        assert_eq!(gem.compact_at, 150_000);
        assert_eq!(gem.new_session_at, 300_000);

        let cld = get_model_context_profile("claude-opus-5-5", "claude-code");
        assert_eq!(cld.context_window, 200_000);
        assert_eq!(cld.compact_at, 110_000);
        assert_eq!(cld.new_session_at, 155_000);

        let cld_1m = get_model_context_profile("claude-sonnet-4-6-1m", "claude-code");
        assert_eq!(cld_1m.context_window, 1_000_000);
    }

    #[test]
    fn detects_compaction_checkpoint_and_recommends_continue_compact_or_new() {
        let mk = |idx: usize, uncached: u64, cached: u64, exp_compact: bool| SessionStepPoint {
            step_index: idx,
            model: "gemini-4-neon-xhigh".to_string(),
            uncached_input_tokens: uncached,
            cached_tokens: cached,
            output_tokens: 400,
            total_input_tokens: uncached + cached,
            delta_context: 5_000,
            cache_hit_pct: if uncached + cached > 0 {
                (cached as f64 / (uncached + cached) as f64) * 100.0
            } else {
                0.0
            },
            total_cost: 0.05,
            is_explicit_compaction: exp_compact,
            ..Default::default()
        };

        // 165K on Gemini 1M -> recommend /compact
        let compact_zone = vec![
            mk(1, 10_000, 120_000, false),
            mk(2, 8_000, 138_000, false),
            mk(3, 6_000, 150_000, false),
            mk(4, 5_000, 160_000, false),
        ];
        let opt_compact = compute_optimum_score_for_model(
            &compact_zone,
            165_000,
            92.0,
            4,
            "gemini-4-neon-xhigh",
            "agy-cli",
        );
        assert_eq!(opt_compact.recommended_action, "compact");
        assert_eq!(opt_compact.current_context, 165_000);

        // Post-compaction drop (518K -> 45K) -> must report 45K (not 518K!) & 1 compaction
        let post_compact = vec![
            mk(137, 8_000, 504_000, false),
            mk(138, 6_300, 512_237, false),
            mk(139, 45_202, 0, true),
            mk(140, 2_000, 43_500, false),
            mk(141, 2_500, 44_000, false),
        ];
        let comps = detect_compactions(&post_compact);
        assert_eq!(comps.len(), 1);
        assert_eq!(comps[0].step_index, 139);
        assert!(comps[0].explicit);

        let opt_post = compute_optimum_score_for_model(
            &post_compact,
            518_537,
            90.0,
            10,
            "gemini-4-neon-xhigh",
            "agy-cli",
        );
        assert_eq!(opt_post.current_context, 46_500);
        assert_eq!(opt_post.compaction_count, 1);
        assert_eq!(opt_post.recommended_action, "continue");
        assert!(opt_post.cache_reset_step.is_none());

        // Single-step auxiliary call dip (180K -> 4K -> 185K) must NOT trigger false compaction
        let blip = vec![
            mk(1, 5_000, 175_000, false),
            mk(2, 4_000, 0, false),
            mk(3, 5_000, 180_000, false),
        ];
        assert_eq!(detect_compactions(&blip).len(), 0);

        // 3 compactions -> must recommend new_session
        let triple_compact = vec![
            mk(1, 10_000, 490_000, false),
            mk(2, 45_000, 0, true),
            mk(3, 10_000, 490_000, false),
            mk(4, 43_000, 0, true),
            mk(5, 10_000, 490_000, false),
            mk(6, 48_000, 0, true),
            mk(7, 5_000, 110_000, false),
        ];
        let opt_new = compute_optimum_score_for_model(
            &triple_compact,
            500_000,
            85.0,
            40,
            "gemini-4-neon-xhigh",
            "agy-cli",
        );
        assert_eq!(opt_new.compaction_count, 3);
        assert_eq!(opt_new.recommended_action, "new_session");
    }

    #[test]
    fn downsamples_timeline_while_preserving_compaction_peaks_and_drops() {
        let mut steps = Vec::new();
        for i in 0..200 {
            let total_in = if i < 100 {
                20_000 + i as u64 * 4_500
            } else {
                45_000 + (i - 100) as u64 * 2_000
            };
            steps.push(SessionStepPoint {
                step_index: i,
                total_input_tokens: total_in,
                cached_tokens: if i == 100 { 0 } else { total_in.saturating_sub(2_000) },
                uncached_input_tokens: 2_000,
                is_explicit_compaction: i == 100,
                cache_hit_pct: if i == 100 { 0.0 } else { 90.0 },
                ..Default::default()
            });
        }
        let comps = detect_compactions(&steps);
        assert_eq!(comps.len(), 1);
        let tl = build_context_timeline(&steps, &comps, 1_000_000, 40);
        assert!(tl.len() <= 40);
        assert!(tl.iter().any(|p| p.step_index == 99));
        assert!(tl.iter().any(|p| p.step_index == 100 && p.is_compaction));
        let spark = build_context_sparkline(&steps, &comps, 24);
        assert!(spark.len() <= 24);
        assert!(spark.contains(&steps[99].total_input_tokens));
        assert!(spark.contains(&steps[100].total_input_tokens));
    }
}
