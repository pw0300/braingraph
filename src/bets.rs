//! Hindsight Calibration Ledger (`prediction-ledger.md`): immutable ex-ante bets,
//! append-only resolution (`hit | miss | partial`), Brier score calibration, and overdue review gaps.

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::diagnose::DiagnosticGap;
use crate::scanner::rel_posix;
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

static BET_NUM_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^BET-(\d+)$").unwrap());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BetEntry {
    pub id: String,
    pub date: String,
    pub domain: String,
    pub prediction: String,
    pub confidence: f64,
    pub kill_criterion: String,
    pub review_date: String,
    pub outcome: String,
    pub actual_date: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationBucket {
    pub label: String,
    pub count: usize,
    pub avg_confidence: f64,
    pub actual_hit_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BetScorecard {
    pub total_bets: usize,
    pub open_bets: usize,
    pub resolved_bets: usize,
    pub hits: usize,
    pub misses: usize,
    pub partials: usize,
    pub hit_rate: f64,
    pub brier_score: Option<f64>,
    pub overdue_bets: Vec<BetEntry>,
    pub calibration_buckets: Vec<CalibrationBucket>,
    pub ledger_path: String,
}

pub fn ledger_path(cfg: &Config) -> PathBuf {
    cfg.traces_file
        .parent()
        .unwrap_or(&cfg.root_dir)
        .join("prediction-ledger.md")
}

fn sanitize_cell(s: &str) -> String {
    s.replace('|', "\\|")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

fn is_open_outcome(raw: &str) -> bool {
    let low = raw.trim().to_lowercase();
    low.is_empty() || matches!(low.as_str(), "open" | "-" | "pending" | "unresolved")
}

fn parse_bet_row(line: &str) -> Option<BetEntry> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|')
        || trimmed.starts_with("|---")
        || trimmed.contains("| ID |")
        || trimmed.contains("| Prediction |")
    {
        return None;
    }
    // Split on unescaped pipes
    let mut cells: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut chars = trimmed
        .trim_start_matches('|')
        .trim_end_matches('|')
        .chars()
        .peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
        } else if c == '|' {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_string());
    if cells.len() < 7 {
        return None;
    }
    let id = cells[0].clone();
    if id.is_empty() {
        return None;
    }
    let conf_str = cells[4].trim().trim_end_matches('%').trim();
    let confidence: f64 = conf_str.parse::<f64>().unwrap_or(50.0).clamp(0.0, 100.0);
    Some(BetEntry {
        id,
        date: cells.get(1).cloned().unwrap_or_default(),
        domain: cells.get(2).cloned().unwrap_or_default(),
        prediction: cells.get(3).cloned().unwrap_or_default(),
        confidence,
        kill_criterion: cells.get(5).cloned().unwrap_or_default(),
        review_date: cells.get(6).cloned().unwrap_or_default(),
        outcome: cells.get(7).cloned().unwrap_or_default(),
        actual_date: cells.get(8).cloned().unwrap_or_default(),
        notes: cells.get(9).cloned().unwrap_or_default(),
    })
}

fn format_bet_row(b: &BetEntry) -> String {
    let conf_str = if (b.confidence.fract()).abs() < 1e-6 {
        format!("{}%", b.confidence as i64)
    } else {
        format!("{:.1}%", b.confidence)
    };
    format!(
        "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
        sanitize_cell(&b.id),
        sanitize_cell(&b.date),
        sanitize_cell(&b.domain),
        sanitize_cell(&b.prediction),
        conf_str,
        sanitize_cell(&b.kill_criterion),
        sanitize_cell(&b.review_date),
        sanitize_cell(&b.outcome),
        sanitize_cell(&b.actual_date),
        sanitize_cell(&b.notes),
    )
}

pub fn load_bets(path: &Path) -> Vec<BetEntry> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines().filter_map(parse_bet_row).collect()
}

fn default_ledger_header() -> String {
    [
        "# Prediction & Hindsight Calibration Ledger",
        "",
        "> Immutable ex-ante bets. Never edit `Prediction` or `Confidence %` after logging — only append resolution in `Outcome`, `Actual Date`, and `Notes`.",
        "",
        "| ID | Date | Domain | Prediction | Confidence % | Kill Criterion | Review Date | Outcome | Actual Date | Notes |",
        "|---|---|---|---|---|---|---|---|---|---|",
        "",
    ]
    .join("\n")
}

pub fn cmd_bet_add(
    cfg: &Config,
    domain: &str,
    prediction: &str,
    confidence: f64,
    kill_criterion: &str,
    review_date: &str,
    today: NaiveDate,
) -> Result<BetEntry, String> {
    if domain.trim().is_empty() {
        return Err("domain must not be empty".to_string());
    }
    if prediction.trim().is_empty() {
        return Err("prediction must not be empty".to_string());
    }
    if !(0.0..=100.0).contains(&confidence) || confidence.is_nan() {
        return Err("confidence must be between 0 and 100".to_string());
    }
    let rev = review_date.trim();
    if NaiveDate::parse_from_str(rev, "%Y-%m-%d").is_err() {
        return Err(format!(
            "review_date `{}` must be valid ISO YYYY-MM-DD",
            review_date
        ));
    }

    let path = ledger_path(cfg);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let existing = load_bets(&path);
    let max_num = existing
        .iter()
        .filter_map(|b| {
            BET_NUM_RE
                .captures(b.id.trim())
                .and_then(|c| c[1].parse::<usize>().ok())
        })
        .max()
        .unwrap_or(0);
    let id = format!("BET-{:03}", max_num + 1);

    let entry = BetEntry {
        id,
        date: today.format("%Y-%m-%d").to_string(),
        domain: domain.trim().to_string(),
        prediction: prediction.trim().to_string(),
        confidence,
        kill_criterion: kill_criterion.trim().to_string(),
        review_date: rev.to_string(),
        outcome: "open".to_string(),
        actual_date: String::new(),
        notes: String::new(),
    };

    let mut content = if path.is_file() {
        fs::read_to_string(&path).map_err(|e| e.to_string())?
    } else {
        default_ledger_header()
    };
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&format_bet_row(&entry));
    content.push('\n');

    atomic_write(&path, &content).map_err(|e| e.to_string())?;
    Ok(entry)
}

pub fn cmd_bet_resolve(
    cfg: &Config,
    id: &str,
    outcome: &str,
    notes: &str,
    today: NaiveDate,
) -> Result<BetEntry, String> {
    let norm_outcome = outcome.trim().to_lowercase();
    if !matches!(norm_outcome.as_str(), "hit" | "miss" | "partial") {
        return Err(format!(
            "invalid outcome `{}`: expected `hit`, `miss`, or `partial`",
            outcome
        ));
    }

    let path = ledger_path(cfg);
    if !path.is_file() {
        return Err(format!(
            "prediction ledger not found at {}; log a bet first with `bet add`",
            path.display()
        ));
    }
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let target_id = id.trim().to_lowercase();

    let mut updated_entry: Option<BetEntry> = None;
    let mut new_lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        if let Some(mut row) = parse_bet_row(line) {
            if row.id.to_lowercase() == target_id {
                if !is_open_outcome(&row.outcome) {
                    return Err(format!(
                        "bet `{}` is immutable and already resolved (`{}` on `{}`)",
                        row.id, row.outcome, row.actual_date
                    ));
                }
                row.outcome = norm_outcome.clone();
                row.actual_date = today.format("%Y-%m-%d").to_string();
                row.notes = notes.trim().to_string();
                let formatted = format_bet_row(&row);
                updated_entry = Some(row);
                new_lines.push(formatted);
                continue;
            }
        }
        new_lines.push(line.to_string());
    }

    let Some(entry) = updated_entry else {
        return Err(format!("bet `{}` not found in {}", id, path.display()));
    };

    let mut out = new_lines.join("\n");
    out.push('\n');
    atomic_write(&path, &out).map_err(|e| e.to_string())?;
    Ok(entry)
}

fn outcome_score(outcome: &str) -> Option<f64> {
    match outcome.trim().to_lowercase().as_str() {
        "hit" => Some(1.0),
        "partial" => Some(0.5),
        "miss" => Some(0.0),
        _ => None,
    }
}

pub fn cmd_bet_scorecard(cfg: &Config, today: NaiveDate) -> BetScorecard {
    let path = ledger_path(cfg);
    let bets = load_bets(&path);
    let total_bets = bets.len();

    let mut open_bets = 0usize;
    let mut resolved_bets = 0usize;
    let mut hits = 0usize;
    let mut misses = 0usize;
    let mut partials = 0usize;
    let mut brier_sum = 0.0f64;
    let mut overdue_bets = Vec::new();

    struct BucketAcc {
        label: &'static str,
        min: f64,
        max: f64,
        count: usize,
        conf_sum: f64,
        hit_sum: f64,
    }
    let mut buckets = vec![
        BucketAcc {
            label: "0-50%",
            min: 0.0,
            max: 50.0,
            count: 0,
            conf_sum: 0.0,
            hit_sum: 0.0,
        },
        BucketAcc {
            label: "51-70%",
            min: 50.0001,
            max: 70.0,
            count: 0,
            conf_sum: 0.0,
            hit_sum: 0.0,
        },
        BucketAcc {
            label: "71-85%",
            min: 70.0001,
            max: 85.0,
            count: 0,
            conf_sum: 0.0,
            hit_sum: 0.0,
        },
        BucketAcc {
            label: "86-100%",
            min: 85.0001,
            max: 100.0,
            count: 0,
            conf_sum: 0.0,
            hit_sum: 0.0,
        },
    ];

    for b in bets {
        if is_open_outcome(&b.outcome) {
            open_bets += 1;
            if let Ok(rd) = NaiveDate::parse_from_str(b.review_date.trim(), "%Y-%m-%d") {
                if rd <= today {
                    overdue_bets.push(b);
                }
            }
            continue;
        }
        if let Some(y) = outcome_score(&b.outcome) {
            resolved_bets += 1;
            match b.outcome.trim().to_lowercase().as_str() {
                "hit" => hits += 1,
                "partial" => partials += 1,
                _ => misses += 1,
            }
            let p = b.confidence.clamp(0.0, 100.0) / 100.0;
            brier_sum += (p - y).powi(2);

            for bk in &mut buckets {
                if b.confidence >= bk.min && b.confidence <= bk.max {
                    bk.count += 1;
                    bk.conf_sum += b.confidence;
                    bk.hit_sum += y * 100.0;
                    break;
                }
            }
        } else {
            open_bets += 1;
        }
    }

    let hit_rate = if resolved_bets > 0 {
        (((hits as f64 + 0.5 * partials as f64) / resolved_bets as f64) * 10000.0).round() / 10000.0
    } else {
        0.0
    };
    let brier_score = if resolved_bets > 0 {
        Some(((brier_sum / resolved_bets as f64) * 10000.0).round() / 10000.0)
    } else {
        None
    };

    let calibration_buckets = buckets
        .into_iter()
        .filter(|bk| bk.count > 0)
        .map(|bk| CalibrationBucket {
            label: bk.label.to_string(),
            count: bk.count,
            avg_confidence: ((bk.conf_sum / bk.count as f64) * 10.0).round() / 10.0,
            actual_hit_rate: ((bk.hit_sum / bk.count as f64) * 10.0).round() / 10.0,
        })
        .collect();

    BetScorecard {
        total_bets,
        open_bets,
        resolved_bets,
        hits,
        misses,
        partials,
        hit_rate,
        brier_score,
        overdue_bets,
        calibration_buckets,
        ledger_path: rel_posix(&cfg.root_dir, &path),
    }
}

pub fn evaluate_overdue_bets(cfg: &Config, today: NaiveDate) -> Vec<DiagnosticGap> {
    let path = ledger_path(cfg);
    let bets = load_bets(&path);
    if bets.is_empty() {
        return Vec::new();
    }
    let rel_ledger = rel_posix(&cfg.root_dir, &path);
    let mut gaps = Vec::new();
    for b in bets {
        if !is_open_outcome(&b.outcome) {
            continue;
        }
        let Ok(rd) = NaiveDate::parse_from_str(b.review_date.trim(), "%Y-%m-%d") else {
            continue;
        };
        if rd <= today {
            gaps.push(DiagnosticGap {
                id: format!("bet-review-due-{}", b.id.to_lowercase()),
                kind: "bet_review_due".to_string(),
                severity: "MEDIUM".to_string(),
                status: "open".to_string(),
                scope: b.domain.clone(),
                expected: format!(
                    "Resolve bet `{}` ('{}', {:.0}% confidence) by {}",
                    b.id, b.prediction, b.confidence, b.review_date
                ),
                actual: format!(
                    "Review date {} reached on {}; bet still `open`",
                    b.review_date,
                    today.format("%Y-%m-%d")
                ),
                gap: format!("Calibration bet `{}` review overdue", b.id),
                fix: format!(
                    "Resolve `{}` via `braingraph bet resolve --id {} --outcome hit|miss|partial --notes \"...\"`",
                    b.id, b.id
                ),
                files: vec![rel_ledger.clone()],
                matched_trace: None,
            });
        }
    }
    gaps
}
