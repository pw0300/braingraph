//! Repository memory, bloat, decay, orphan, and duplicate health audit.

use crate::config::Config;
use crate::graph::is_actionable_orphan_candidate;
use crate::lint::{check_l1_memory, L1Violation};
use crate::scanner::{scan_docs, ScanOutput};
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

static DATE_PREFIX_STRIP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}-").unwrap());
static VER_SUFFIX_STRIP_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[-_]?v\d+$").unwrap());

#[derive(Debug, Serialize)]
pub struct OversizedMd {
    pub path: String,
    pub kb: f64,
}

#[derive(Debug, Serialize)]
pub struct StaleCandidate {
    pub path: String,
    pub score: f64,
    pub date: String,
    pub inbound: usize,
}

#[derive(Debug, Serialize)]
pub struct BinaryFileTop {
    pub mb: f64,
    pub path: String,
}

#[derive(Debug, Serialize)]
pub struct NonMdBloat {
    pub total_mb: Option<f64>,
    pub by_ext_mb: HashMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_10_files_mb: Option<Vec<BinaryFileTop>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuditResult {
    pub date: String,
    pub doc_nodes: usize,
    pub code_nodes: usize,
    pub communities: usize,
    pub explicit_edges: usize,
    pub total_edges: usize,
    pub oversized_md_gt_150kb: Vec<OversizedMd>,
    pub stale_candidates_count: usize,
    pub stale_candidates_top15: Vec<StaleCandidate>,
    pub orphan_count: usize,
    pub duplicate_groups_count: usize,
    pub duplicate_groups_sample: Vec<Vec<String>>,
    pub l1_memory_violations: Vec<L1Violation>,
    pub non_md_bloat: NonMdBloat,
}

fn scan_non_md_bloat(cfg: &Config) -> NonMdBloat {
    let mut ext_sizes: HashMap<String, u64> = HashMap::new();
    let mut top_files: Vec<(u64, String)> = Vec::new();
    for dir in &cfg.docs_dirs {
        if !dir.is_dir() {
            continue;
        }
        let walker = WalkDir::new(dir).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let n = e.file_name().to_string_lossy();
                return !cfg.exclude_dirs.contains(n.as_ref());
            }
            true
        });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("md") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let sz = meta.len();
            let ext = p
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy().to_lowercase()))
                .unwrap_or_else(|| "(no-ext)".to_string());
            *ext_sizes.entry(ext).or_default() += sz;
            if sz >= 10 * 1024 * 1024 {
                let rel = p
                    .strip_prefix(&cfg.root_dir)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                top_files.push((sz, rel));
            }
        }
    }
    top_files.sort_by_key(|a| std::cmp::Reverse(a.0));
    let total: u64 = ext_sizes.values().sum();
    let mut exts: Vec<(String, u64)> = ext_sizes.into_iter().collect();
    exts.sort_by_key(|a| std::cmp::Reverse(a.1));
    exts.truncate(8);
    let by_ext_mb = exts
        .into_iter()
        .map(|(k, v)| (k, (((v as f64) / (1024.0 * 1024.0)) * 10.0).round() / 10.0))
        .collect();

    NonMdBloat {
        total_mb: Some((((total as f64) / (1024.0 * 1024.0)) * 10.0).round() / 10.0),
        by_ext_mb,
        top_10_files_mb: Some(
            top_files
                .into_iter()
                .take(10)
                .map(|(sz, path)| BinaryFileTop {
                    mb: (((sz as f64) / (1024.0 * 1024.0)) * 10.0).round() / 10.0,
                    path,
                })
                .collect(),
        ),
        skipped: None,
        hint: None,
    }
}

pub fn cmd_audit(
    cfg: &Config,
    today: NaiveDate,
    include_binaries: bool,
    pre_scanned: Option<&ScanOutput>,
) -> AuditResult {
    let owned_scan;
    let (nodes, edges) = if let Some(ps) = pre_scanned {
        (&ps.0, &ps.1)
    } else {
        owned_scan = scan_docs(cfg, today, false);
        (&owned_scan.0, &owned_scan.1)
    };

    let mut oversized_md: Vec<OversizedMd> = nodes
        .iter()
        .filter(|n| n.size_bytes > 150 * 1024)
        .map(|n| OversizedMd {
            path: n.rel_path.clone(),
            kb: (((n.size_bytes as f64) / 1024.0) * 10.0).round() / 10.0,
        })
        .collect();
    oversized_md.sort_by(|a, b| b.kb.partial_cmp(&a.kb).unwrap_or(std::cmp::Ordering::Equal));

    let mut stale: Vec<StaleCandidate> = nodes
        .iter()
        .filter(|n| {
            n.status == "active"
                && n.decay_score < 25.0
                && (today - n.date).num_days() > 60
                && n.access_count == 0
                && is_actionable_orphan_candidate(n)
        })
        .map(|n| StaleCandidate {
            path: n.rel_path.clone(),
            score: n.decay_score,
            date: n.date.format("%Y-%m-%d").to_string(),
            inbound: n.inbound_count,
        })
        .collect();
    stale.sort_by(|a, b| {
        a.score
            .partial_cmp(&b.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let orphan_count = nodes
        .iter()
        .filter(|n| n.inbound_count == 0 && is_actionable_orphan_candidate(n))
        .count();

    let mut stem_groups: HashMap<(String, String), Vec<String>> = HashMap::new();
    for n in nodes {
        let parent = Path::new(&n.rel_path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let stem = Path::new(&n.rel_path)
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let s1 = DATE_PREFIX_STRIP_RE.replace(&stem, "");
        let s2 = VER_SUFFIX_STRIP_RE.replace(&s1, "").into_owned();
        stem_groups
            .entry((parent, s2))
            .or_default()
            .push(n.rel_path.clone());
    }
    let dup_groups: Vec<Vec<String>> = stem_groups.into_values().filter(|v| v.len() > 1).collect();

    let l1_findings = check_l1_memory(cfg.memory_dir.as_deref());
    let non_md = if include_binaries {
        scan_non_md_bloat(cfg)
    } else {
        NonMdBloat {
            total_mb: None,
            by_ext_mb: HashMap::new(),
            top_10_files_mb: None,
            skipped: Some(true),
            hint: Some("pass --binaries to scan non-markdown asset sizes".to_string()),
        }
    };

    let (mut code_nodes, mut communities, mut total_edges) = (0usize, 0usize, edges.len());
    if cfg.graph_json_path().is_file() {
        if let Ok(raw) = fs::read_to_string(cfg.graph_json_path()) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(st) = val.get("stats") {
                    code_nodes =
                        st.get("code_nodes").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    communities =
                        st.get("communities").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                    total_edges = st
                        .get("total_edges")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(edges.len() as u64) as usize;
                }
            }
        }
    }

    let stale_cnt = stale.len();
    stale.truncate(15);
    let dup_cnt = dup_groups.len();
    let dup_sample = dup_groups.into_iter().take(10).collect();

    AuditResult {
        date: today.format("%Y-%m-%d").to_string(),
        doc_nodes: nodes.len(),
        code_nodes,
        communities,
        explicit_edges: edges.len(),
        total_edges,
        oversized_md_gt_150kb: oversized_md,
        stale_candidates_count: stale_cnt,
        stale_candidates_top15: stale,
        orphan_count,
        duplicate_groups_count: dup_cnt,
        duplicate_groups_sample: dup_sample,
        l1_memory_violations: l1_findings,
        non_md_bloat: non_md,
    }
}
