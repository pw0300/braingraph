//! Decision Trace ledger writer (Ideal vs. Contradicting Fact vs. Compromise)
//! and Mem0-style pre-write gate (`ADD` / `UPDATE` / `SUPERSEDE` / `NOOP`).

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::search::fts_bm25_search;
use crate::topology::load_full_graph;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

static TOKEN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[a-z0-9]{3,}").unwrap());
static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());

fn clean_cell(val: &str) -> String {
    WS_RE
        .replace_all(&val.replace('|', "/"), " ")
        .trim()
        .to_string()
}

#[derive(Debug, Serialize)]
pub struct TraceAddResult {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    pub traces_file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

const DEFAULT_TRACES_HEADER: &str = "\
# Decision Traces — Contradictions vs. Facts & Ideal vs. Real-Life Compromises\n\n\
| Domain | Ideal / Initial Claim | Contradicting Fact / Constraint | Compromise Shipped | Re-eval Trigger | Sources |\n\
|---|---|---|---|---|---|\n";

/// Append a decision trace row idempotently into `cfg.traces_file`.
pub fn cmd_trace_add(
    cfg: &Config,
    domain: &str,
    ideal_claim: &str,
    contradicting_fact: &str,
    compromise_shipped: &str,
    reeval_trigger: &str,
    sources: &str,
) -> Result<TraceAddResult, String> {
    let dom = clean_cell(domain);
    let ideal = clean_cell(ideal_claim);
    let fact = clean_cell(contradicting_fact);
    let comp = clean_cell(compromise_shipped);
    let trig = clean_cell(reeval_trigger);
    let src = {
        let c = clean_cell(sources);
        if c.is_empty() {
            "—".to_string()
        } else {
            c
        }
    };

    for (name, val) in [
        ("domain", &dom),
        ("ideal_claim", &ideal),
        ("contradicting_fact", &fact),
        ("compromise_shipped", &comp),
        ("reeval_trigger", &trig),
    ] {
        if val.is_empty() {
            return Err(format!("field `{}` must be non-empty", name));
        }
    }

    let existing = if cfg.traces_file.is_file() {
        fs::read_to_string(&cfg.traces_file).map_err(|e| e.to_string())?
    } else {
        DEFAULT_TRACES_HEADER.to_string()
    };

    if existing.to_lowercase().contains(&dom.to_lowercase())
        && existing.to_lowercase().contains(&comp.to_lowercase())
    {
        return Ok(TraceAddResult {
            status: "noop".to_string(),
            row: None,
            traces_file: cfg.traces_rel.clone(),
            message: Some("Matching decision trace already recorded.".to_string()),
        });
    }

    let row = format!(
        "| {} | {} | {} | {} | {} | {} |",
        dom, ideal, fact, comp, trig, src
    );
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();

    let insert_at = lines
        .iter()
        .enumerate()
        .skip(8)
        .find(|(_, l)| l.trim() == "---")
        .map(|(idx, _)| idx);

    if let Some(mut idx) = insert_at {
        while idx > 0 && lines[idx - 1].trim().is_empty() {
            idx -= 1;
        }
        lines.insert(idx, row.clone());
        lines.insert(idx + 1, String::new());
    } else {
        lines.push(row.clone());
    }

    let out = format!("{}\n", lines.join("\n").trim_end());
    atomic_write(&cfg.traces_file, &out).map_err(|e| e.to_string())?;

    Ok(TraceAddResult {
        status: "recorded".to_string(),
        row: Some(row),
        traces_file: cfg.traces_rel.clone(),
        message: None,
    })
}

#[derive(Debug, Serialize)]
pub struct GateMatch {
    pub path: String,
    pub title: String,
    pub status: String,
    pub score: f64,
}

#[derive(Debug, Serialize)]
pub struct WriteGateResult {
    pub action: String,
    pub reason: String,
    pub top_matches: Vec<GateMatch>,
}

fn tokset(text: &str) -> HashSet<String> {
    TOKEN_RE
        .find_iter(&text.to_lowercase())
        .map(|m| m.as_str().to_string())
        .collect()
}

pub fn cmd_write_gate(
    cfg: &Config,
    topic: &str,
    proposed_summary: &str,
) -> Result<WriteGateResult, String> {
    let t_toks = tokset(topic);
    let sum_toks = tokset(proposed_summary);
    let mut matches: Vec<GateMatch> = Vec::new();
    let mut seen = HashSet::new();

    if cfg.graph_json_path().is_file() {
        let gf = load_full_graph(&cfg.graph_json_path())?;
        for n in gf.nodes {
            if n.kind != "doc" {
                continue;
            }
            let stem = Path::new(&n.path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let n_toks = tokset(&format!("{} {}", n.title, stem));
            if t_toks.is_empty() || n_toks.is_empty() {
                continue;
            }
            let ov = t_toks.intersection(&n_toks).count();
            if ov == 0 {
                continue;
            }
            let un = t_toks.union(&n_toks).count().max(1);
            let sim = ov as f64 / un as f64;
            if sim >= 0.30 || t_toks.is_subset(&n_toks) {
                seen.insert(n.path.clone());
                matches.push(GateMatch {
                    path: n.path,
                    title: n.title,
                    status: n.status,
                    score: (sim * 1000.0).round() / 1000.0,
                });
            }
        }
    }

    if let Ok(bm25) = fts_bm25_search(&cfg.cache_db_path(), topic, 5, Some("doc")) {
        let max_s = bm25.iter().map(|h| h.score).fold(0.0f64, f64::max).max(1.0);
        for h in bm25 {
            if seen.insert(h.path.clone()) {
                matches.push(GateMatch {
                    path: h.path,
                    title: h.title,
                    status: "active".to_string(),
                    score: ((h.score / max_s) * 0.55 * 1000.0).round() / 1000.0,
                });
            }
        }
    }

    matches.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    matches.truncate(5);

    let active: Vec<&GateMatch> = matches
        .iter()
        .filter(|m| {
            !matches!(
                m.status.to_lowercase().as_str(),
                "superseded" | "retired" | "deprecated"
            )
        })
        .collect();

    let (action, reason) = if let Some(best) = active.first() {
        if best.score >= 0.65 {
            let title_toks = tokset(&best.title);
            let novel = sum_toks.difference(&title_toks).count();
            if !sum_toks.is_empty() && novel <= 2 {
                (
                    "NOOP".to_string(),
                    format!("Substantially covered by active page `{}`.", best.path),
                )
            } else {
                (
                    "UPDATE".to_string(),
                    format!(
                        "Strong active match `{}` exists; update it in place (or mark it `superseded` + `superseded_by` if replacing architecture).",
                        best.path
                    ),
                )
            }
        } else if best.score >= 0.38 {
            (
                "UPDATE".to_string(),
                format!(
                    "Related active doc `{}` found; inspect before creating a duplicate.",
                    best.path
                ),
            )
        } else {
            (
                "ADD".to_string(),
                "Low overlap with active docs; safe to create a new document.".to_string(),
            )
        }
    } else {
        (
            "ADD".to_string(),
            "No active overlapping page found; safe to create a new document.".to_string(),
        )
    };

    Ok(WriteGateResult {
        action,
        reason,
        top_matches: matches,
    })
}
