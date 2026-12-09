//! Generate <=25-line Context Capsules under `<output_dir>/capsules/` for fast hierarchical loading.

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::scanner::{scan_docs, DocNode, ScanOutput};
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use rayon::prelude::*;
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

static SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9-]+").unwrap());
static MD_LINK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[([^\]]+)\]\([^\)]+\)").unwrap());
static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static NUM_CLAIM_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:\$|₹|€|\b\d+(?:\.\d+)?\s*(?:%|days?|weeks?|ms|s)\b)").unwrap()
});
static DECISION_CUE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:compromise|tradeoff|invariant|because|constraint|instead|never|must|supersedes?)\b").unwrap()
});

#[derive(Debug, Serialize)]
pub struct CapsulesResult {
    pub domain_capsules: usize,
    pub doc_capsules: usize,
}

fn slugify(raw: &str, max_len: usize) -> String {
    let low = raw.to_lowercase();
    let s = SLUG_RE.replace_all(&low, "-");
    s.trim_matches('-').chars().take(max_len).collect()
}

fn extract_capsule_summary(text: &str) -> (String, Vec<String>, Vec<String>) {
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(pos) = rest.find("\n---") {
            body = &rest[pos + 4..];
        }
    }
    let mut headings = Vec::new();
    let mut summary = String::new();
    let mut scored_lines: Vec<(usize, String, HashSet<String>)> = Vec::new();

    for raw_line in body.lines().take(260) {
        let s = raw_line.trim();
        if let Some(h) = s.strip_prefix("## ") {
            if headings.len() < 6 {
                headings.push(h.trim().chars().take(80).collect());
            }
            continue;
        }
        if s.is_empty()
            || s.starts_with('#')
            || s.starts_with('|')
            || s.starts_with("---")
            || s.starts_with("```")
            || s.starts_with("<!--")
        {
            continue;
        }
        let clean1 = MD_LINK_RE.replace_all(s, "$1");
        let clean2 = clean1.replace("[[", "").replace("]]", "");
        let compact: String = WS_RE
            .replace_all(&clean2, " ")
            .trim()
            .chars()
            .take(220)
            .collect();
        if summary.is_empty() {
            summary = compact.clone();
        }
        if compact.len() < 24 {
            continue;
        }
        let mut sc = 0usize;
        if NUM_CLAIM_RE.is_match(&compact) {
            sc += 3;
        }
        if compact.contains('`') {
            sc += 2;
        }
        if DECISION_CUE_RE.is_match(&compact) {
            sc += 3;
        }
        let toks: HashSet<String> = compact
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 4)
            .map(|w| w.to_string())
            .collect();
        if toks.len() >= 6 {
            sc += 1;
        }
        if sc >= 3 {
            scored_lines.push((sc, compact, toks));
        }
    }

    scored_lines.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut key_signals = Vec::new();
    let mut picked_toks: Vec<HashSet<String>> = Vec::new();
    for (_, cand, toks) in scored_lines {
        if cand == summary {
            continue;
        }
        let redundant = picked_toks.iter().any(|pt| {
            let un = pt.union(&toks).count().max(1);
            (pt.intersection(&toks).count() as f64 / un as f64) >= 0.55
        });
        if !redundant {
            key_signals.push(cand);
            picked_toks.push(toks);
            if key_signals.len() >= 3 {
                break;
            }
        }
    }
    (summary, headings, key_signals)
}

pub fn cmd_build_capsules(
    cfg: &Config,
    min_domain_pages: usize,
    large_doc_bytes: u64,
    today: NaiveDate,
    pre_scanned: Option<&ScanOutput>,
) -> std::io::Result<CapsulesResult> {
    let capsules_dir = cfg.capsules_dir();
    fs::create_dir_all(&capsules_dir)?;

    let owned_scan;
    let nodes = if let Some(ps) = pre_scanned {
        &ps.0
    } else {
        owned_scan = scan_docs(cfg, today, false);
        &owned_scan.0
    };

    let mut by_dom: BTreeMap<String, Vec<&DocNode>> = BTreeMap::new();
    for n in nodes {
        by_dom.entry(n.domain.clone()).or_default().push(n);
    }

    let mut dom_caps = 0usize;
    for (dom, pnodes) in by_dom {
        if pnodes.len() < min_domain_pages {
            continue;
        }
        let active: Vec<&DocNode> = pnodes
            .iter()
            .copied()
            .filter(|n| n.status != "superseded")
            .collect();
        let pool = if active.is_empty() {
            pnodes.clone()
        } else {
            active.clone()
        };

        let mut top_hubs = pool.clone();
        top_hubs.sort_by(|a, b| {
            b.inbound_count.cmp(&a.inbound_count).then_with(|| {
                b.decay_score
                    .partial_cmp(&a.decay_score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        });
        top_hubs.truncate(4);

        let mut latest = pool.clone();
        latest.sort_by(|a, b| {
            b.date
                .cmp(&a.date)
                .then_with(|| b.rel_path.cmp(&a.rel_path))
        });
        latest.truncate(3);

        let slug = slugify(&dom, 80);
        let cpath = capsules_dir.join(format!("domain-{}.md", slug));
        let hubs_str: Vec<String> = top_hubs
            .iter()
            .map(|h| format!("`{}` ({})", h.rel_path, h.title))
            .collect();
        let latest_str: Vec<String> = latest.iter().map(|r| format!("`{}`", r.rel_path)).collect();
        let max_dt = pnodes.iter().map(|n| n.date).max().unwrap_or(today);

        let mut lines = vec![
            format!("# Context Capsule: {}", dom),
            String::new(),
            format!(
                "- **Pages:** {} ({} active) · **Latest:** {}",
                pnodes.len(),
                active.len(),
                max_dt.format("%Y-%m-%d")
            ),
            format!("- **Top Hubs:** {}", hubs_str.join(" · ")),
            format!("- **Recent Docs:** {}", latest_str.join(" · ")),
            String::new(),
        ];
        lines.truncate(25);
        atomic_write(&cpath, &lines.join("\n"))?;
        dom_caps += 1;
    }

    let large_docs: Vec<&DocNode> = nodes
        .iter()
        .filter(|n| n.size_bytes >= large_doc_bytes && n.status != "superseded")
        .collect();

    let written_docs: Vec<usize> = large_docs
        .par_iter()
        .map(|n| {
            let src = cfg.root_dir.join(&n.rel_path);
            let Ok(raw) = fs::read(&src) else {
                return 0;
            };
            let text = String::from_utf8_lossy(&raw);
            let (summary, headings, key_signals) = extract_capsule_summary(&text);
            let stem = Path::new(&n.rel_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let slug = slugify(&stem, 70);
            let cpath = capsules_dir.join(format!("doc-{}.md", slug));
            let title90: String = n.title.chars().take(90).collect();

            let mut lines = vec![
                format!("# Capsule: {}", title90),
                String::new(),
                format!(
                    "- **Source:** `{}` ({:.1} KB) · **Updated:** {}",
                    n.rel_path,
                    (n.size_bytes as f64) / 1024.0,
                    n.date.format("%Y-%m-%d")
                ),
                format!(
                    "- **Summary:** {}",
                    if summary.is_empty() {
                        title90.clone()
                    } else {
                        summary
                    }
                ),
            ];
            if !headings.is_empty() {
                lines.push(format!("- **Sections:** {}", headings.join(" · ")));
            }
            for sig in key_signals {
                lines.push(format!("- **Signal:** {}", sig));
            }
            lines.push(String::new());
            lines.truncate(25);
            if atomic_write(&cpath, &lines.join("\n")).is_ok() {
                1
            } else {
                0
            }
        })
        .collect();

    let doc_caps: usize = written_docs.into_iter().sum();
    Ok(CapsulesResult {
        domain_capsules: dom_caps,
        doc_capsules: doc_caps,
    })
}
