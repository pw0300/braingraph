//! Closed-loop Expected -> Actual -> Gap -> Fix diagnostics, Decision-Trace suppression,
//! recall/context `active_gaps` lookup, and git-diff PR gating (`check-pr`).

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::scanner::split_stem_ext;
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::Command;

static WIKI_REF_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[\[([^\]|#]+?)(?:#[^\]|]*)?(?:\|[^\]]*)?\]\]").unwrap());
static NUM_CORE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d+(?:\.\d+)?").unwrap());
static TOKEN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[a-z0-9]{3,}").unwrap());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticGap {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub status: String,
    pub scope: String,
    pub expected: String,
    pub actual: String,
    pub gap: String,
    pub fix: String,
    pub files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_trace: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticsReport {
    pub generated_at: String,
    pub total_open: usize,
    pub high_open: usize,
    pub accepted_compromises: usize,
    pub gaps: Vec<DiagnosticGap>,
}

#[derive(Debug, Serialize)]
pub struct CheckPrResult {
    pub base: String,
    pub changed_files: Vec<String>,
    pub affected_open_gaps: Vec<DiagnosticGap>,
    pub high_count: usize,
    pub passed: bool,
}

#[derive(Debug, Clone)]
pub struct TraceRow {
    pub domain: String,
    pub compromise: String,
    pub sources_stems: HashSet<String>,
    pub numbers: HashSet<String>,
    pub domain_tokens: HashSet<String>,
}

pub fn load_decision_traces(traces_path: &Path) -> Vec<TraceRow> {
    let Ok(raw) = fs::read_to_string(traces_path) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|')
            || trimmed.starts_with("|---")
            || trimmed.contains("| Domain |")
        {
            continue;
        }
        let cols: Vec<&str> = trimmed
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.len() < 4 {
            continue;
        }
        let domain = cols[0].to_string();
        let compromise = cols[3].to_string();
        let full_low = trimmed.to_lowercase();

        let mut sources_stems = HashSet::new();
        for cap in WIKI_REF_RE.captures_iter(trimmed) {
            if let Some(m) = cap.get(1) {
                let raw_link = m.as_str().trim().replace('\\', "/").to_lowercase();
                let (no_ext, _) = split_stem_ext(&raw_link);
                sources_stems.insert(no_ext.to_string());
                if let Some(base) = no_ext.rsplit('/').next() {
                    sources_stems.insert(base.to_string());
                }
            }
        }

        let numbers: HashSet<String> = NUM_CORE_RE
            .find_iter(&full_low)
            .map(|m| m.as_str().to_string())
            .collect();

        let dom_low = domain.to_lowercase();
        let domain_tokens: HashSet<String> = TOKEN_RE
            .find_iter(&dom_low)
            .map(|m| m.as_str().to_string())
            .filter(|t| {
                !matches!(
                    t.as_str(),
                    "and" | "the" | "for" | "with" | "engine" | "pilot"
                )
            })
            .collect();

        rows.push(TraceRow {
            domain,
            compromise,
            sources_stems,
            numbers,
            domain_tokens,
        });
    }
    rows
}

fn stem_forms(rel_path: &str) -> (String, String) {
    let low = rel_path.replace('\\', "/").to_lowercase();
    let (no_ext, _) = split_stem_ext(&low);
    let base = no_ext.rsplit('/').next().unwrap_or(no_ext);
    (no_ext.to_string(), base.to_string())
}

fn claim_num_cores(claim: &str) -> Vec<String> {
    NUM_CORE_RE
        .find_iter(&claim.replace(',', ""))
        .map(|m| m.as_str().to_string())
        .collect()
}

pub fn match_decision_trace(
    traces: &[TraceRow],
    scope: &str,
    path_a: &str,
    path_b: &str,
    claim_a: &str,
    claim_b: &str,
) -> Option<String> {
    if traces.is_empty() {
        return None;
    }
    let (full_a, base_a) = stem_forms(path_a);
    let (full_b, base_b) = stem_forms(path_b);
    let cores_a = claim_num_cores(claim_a);
    let cores_b = claim_num_cores(claim_b);
    let scope_low = scope.to_lowercase();
    let scope_toks: Vec<String> = TOKEN_RE
        .find_iter(&scope_low)
        .map(|m| m.as_str().to_string())
        .collect();

    for tr in traces {
        let has_a = tr.sources_stems.contains(&full_a) || tr.sources_stems.contains(&base_a);
        let has_b = tr.sources_stems.contains(&full_b) || tr.sources_stems.contains(&base_b);
        let has_num_a = cores_a.iter().any(|c| tr.numbers.contains(c));
        let has_num_b = cores_b.iter().any(|c| tr.numbers.contains(c));
        let shares_scope = scope_toks.iter().any(|t| tr.domain_tokens.contains(t));

        let matched = (has_a && has_b)
            || ((has_a || has_b) && (has_num_a || has_num_b))
            || (shares_scope && has_num_a && has_num_b);
        if matched {
            return Some(format!("{} — {}", tr.domain, tr.compromise));
        }
    }
    None
}

pub fn write_diagnostics(
    cfg: &Config,
    today: NaiveDate,
    mut gaps: Vec<DiagnosticGap>,
) -> std::io::Result<DiagnosticsReport> {
    gaps.sort_by(|a, b| {
        let st_rank = |s: &str| if s == "open" { 0 } else { 1 };
        let sv_rank = |s: &str| match s {
            "HIGH" => 0,
            "MEDIUM" => 1,
            _ => 2,
        };
        st_rank(&a.status)
            .cmp(&st_rank(&b.status))
            .then_with(|| sv_rank(&a.severity).cmp(&sv_rank(&b.severity)))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });

    let total_open = gaps.iter().filter(|g| g.status == "open").count();
    let high_open = gaps
        .iter()
        .filter(|g| g.status == "open" && g.severity == "HIGH")
        .count();
    let accepted_compromises = gaps
        .iter()
        .filter(|g| g.status == "accepted_compromise")
        .count();

    let report = DiagnosticsReport {
        generated_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        total_open,
        high_open,
        accepted_compromises,
        gaps,
    };

    fs::create_dir_all(&cfg.output_dir)?;
    let json_txt = serde_json::to_string_pretty(&report).map_err(std::io::Error::other)?;
    atomic_write(&cfg.diagnostics_json_path(), &json_txt)?;

    let mut md = vec![
        "# Closed-Loop Diagnosis — Expected vs. Actual vs. Gap vs. Fix".to_string(),
        String::new(),
        format!(
            "> Generated on {} · Open gaps: **{}** (`HIGH`: `{}`) · Accepted compromises (Trace-suppressed): **{}**",
            today.format("%Y-%m-%d"),
            report.total_open,
            report.high_open,
            report.accepted_compromises
        ),
        String::new(),
        "## Open Gaps".to_string(),
        String::new(),
        "| Sev | Kind | Scope | Expected | Actual | Gap | Fix | Files |".to_string(),
        "|---|---|---|---|---|---|---|---|".to_string(),
    ];

    let open_items: Vec<&DiagnosticGap> =
        report.gaps.iter().filter(|g| g.status == "open").collect();
    if open_items.is_empty() {
        md.push("| — | — | — | — | — | _No open gaps detected._ | — | — |".to_string());
    } else {
        for g in open_items {
            let fcol = g
                .files
                .iter()
                .map(|f| format!("`{}`", f))
                .collect::<Vec<_>>()
                .join(", ");
            md.push(format!(
                "| **{}** | `{}` | {} | {} | {} | {} | {} | {} |",
                g.severity,
                g.kind,
                g.scope.replace('|', "/"),
                g.expected.replace('|', "/"),
                g.actual.replace('|', "/"),
                g.gap.replace('|', "/"),
                g.fix.replace('|', "/"),
                fcol
            ));
        }
    }

    let acc_items: Vec<&DiagnosticGap> = report
        .gaps
        .iter()
        .filter(|g| g.status == "accepted_compromise")
        .collect();
    md.extend([
        String::new(),
        "## Accepted Compromises (Explained by Decision Traces)".to_string(),
        String::new(),
    ]);
    if acc_items.is_empty() {
        md.push(format!(
            "_No open contradictions matched active traces in `{}`._",
            cfg.traces_rel
        ));
    } else {
        md.push("| Scope | Expected vs. Actual | Matched Decision Trace | Files |".to_string());
        md.push("|---|---|---|---|".to_string());
        for g in acc_items {
            let fcol = g
                .files
                .iter()
                .map(|f| format!("`{}`", f))
                .collect::<Vec<_>>()
                .join(", ");
            md.push(format!(
                "| {} | {} vs. {} | {} | {} |",
                g.scope.replace('|', "/"),
                g.expected.replace('|', "/"),
                g.actual.replace('|', "/"),
                g.matched_trace.as_deref().unwrap_or("—").replace('|', "/"),
                fcol
            ));
        }
    }
    md.push(String::new());

    atomic_write(&cfg.diagnosis_md_path(), &md.join("\n"))?;
    Ok(report)
}

pub fn load_diagnostics(cfg: &Config) -> Result<DiagnosticsReport, String> {
    let p = cfg.diagnostics_json_path();
    let raw = fs::read_to_string(&p).map_err(|e| {
        format!(
            "failed to read {}: {} (run `braingraph refresh` first)",
            p.display(),
            e
        )
    })?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid diagnostics.json: {}", e))
}

pub fn load_active_gaps_for_paths(
    cfg: &Config,
    paths: &[String],
    limit: usize,
) -> Vec<DiagnosticGap> {
    if paths.is_empty() {
        return Vec::new();
    }
    let Ok(rep) = load_diagnostics(cfg) else {
        return Vec::new();
    };
    let set: HashSet<&str> = paths.iter().map(String::as_str).collect();
    rep.gaps
        .into_iter()
        .filter(|g| g.status == "open" && g.files.iter().any(|f| set.contains(f.as_str())))
        .take(limit)
        .collect()
}

pub fn cmd_diagnose(
    cfg: &Config,
    filter: Option<&str>,
    high_only: bool,
    include_accepted: bool,
) -> Result<DiagnosticsReport, String> {
    let rep = load_diagnostics(cfg)?;
    let flt = filter
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let filtered: Vec<DiagnosticGap> = rep
        .gaps
        .into_iter()
        .filter(|g| include_accepted || g.status == "open")
        .filter(|g| !high_only || g.severity == "HIGH")
        .filter(|g| match flt.as_deref() {
            None => true,
            Some(q) => {
                g.scope.to_lowercase().contains(q)
                    || g.gap.to_lowercase().contains(q)
                    || g.expected.to_lowercase().contains(q)
                    || g.actual.to_lowercase().contains(q)
                    || g.files.iter().any(|f| f.to_lowercase().contains(q))
            }
        })
        .collect();

    let total_open = filtered.iter().filter(|g| g.status == "open").count();
    let high_open = filtered
        .iter()
        .filter(|g| g.status == "open" && g.severity == "HIGH")
        .count();
    let accepted_compromises = filtered
        .iter()
        .filter(|g| g.status == "accepted_compromise")
        .count();

    Ok(DiagnosticsReport {
        generated_at: rep.generated_at,
        total_open,
        high_open,
        accepted_compromises,
        gaps: filtered,
    })
}

pub fn cmd_check_pr(cfg: &Config, base: &str) -> Result<CheckPrResult, String> {
    let mut changed: HashSet<String> = HashSet::new();
    if cfg.root_dir.join(".git").exists() {
        let range = format!("{}...HEAD", base);
        let diff_out = Command::new("git")
            .arg("-C")
            .arg(&cfg.root_dir)
            .args(["diff", "--name-only", &range])
            .output();
        let diff_ok = match diff_out {
            Ok(o) if o.status.success() => Some(o.stdout),
            _ => Command::new("git")
                .arg("-C")
                .arg(&cfg.root_dir)
                .args(["diff", "--name-only", "HEAD~1..HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| o.stdout),
        };
        if let Some(bytes) = diff_ok {
            for ln in String::from_utf8_lossy(&bytes).lines() {
                let norm = ln.trim().replace('\\', "/");
                if !norm.is_empty() {
                    changed.insert(norm);
                }
            }
        }
        if let Ok(st) = Command::new("git")
            .arg("-C")
            .arg(&cfg.root_dir)
            .args(["status", "--porcelain"])
            .output()
        {
            if st.status.success() {
                for ln in String::from_utf8_lossy(&st.stdout).lines() {
                    if ln.len() > 3 {
                        let raw_p = ln[3..].trim();
                        let path_part = raw_p.rsplit(" -> ").next().unwrap_or(raw_p);
                        let clean = path_part.trim_matches('"').replace('\\', "/");
                        if !clean.is_empty() {
                            changed.insert(clean);
                        }
                    }
                }
            }
        }
    }

    let mut changed_files: Vec<String> = changed.iter().cloned().collect();
    changed_files.sort();

    // Expand 1-hop across references_code & implements_ticket edges in graph.json
    let mut impacted = changed;
    let gp = cfg.graph_json_path();
    if gp.is_file() {
        if let Ok(raw_g) = fs::read_to_string(&gp) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw_g) {
                if let Some(edges) = val.get("edges").and_then(|v| v.as_array()) {
                    let mut extra: HashMap<String, Vec<String>> = HashMap::new();
                    for e in edges {
                        let rel = e.get("relation").and_then(|v| v.as_str()).unwrap_or("");
                        if matches!(rel, "references_code" | "implements_ticket") {
                            if let (Some(s), Some(t)) = (
                                e.get("source").and_then(|v| v.as_str()),
                                e.get("target").and_then(|v| v.as_str()),
                            ) {
                                extra.entry(t.to_string()).or_default().push(s.to_string());
                                extra.entry(s.to_string()).or_default().push(t.to_string());
                            }
                        }
                    }
                    let seeds: Vec<String> = impacted.iter().cloned().collect();
                    for cf in seeds {
                        if let Some(nbrs) = extra.get(&cf) {
                            for n in nbrs {
                                impacted.insert(n.clone());
                            }
                        }
                    }
                }
            }
        }
    }

    let rep = load_diagnostics(cfg)?;
    let affected_open_gaps: Vec<DiagnosticGap> = rep
        .gaps
        .into_iter()
        .filter(|g| g.status == "open" && g.files.iter().any(|f| impacted.contains(f)))
        .collect();
    let high_count = affected_open_gaps
        .iter()
        .filter(|g| g.severity == "HIGH")
        .count();

    Ok(CheckPrResult {
        base: base.to_string(),
        changed_files,
        affected_open_gaps,
        high_count,
        passed: high_count == 0,
    })
}
