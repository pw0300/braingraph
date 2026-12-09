//! Unit-aware cross-document contradiction and numeric drift radar.

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::scanner::{scan_docs, title_tokens, DocNode, ScanOutput};
use crate::vectors::{cosine_dot, load_qmd_doc_vectors};
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

static DATE_PREFIX_STRIP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}-").unwrap());
static VER_SUFFIX_STRIP_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)[-_]?v\d+$").unwrap());

fn norm_stem(rel_path: &str) -> String {
    let stem = Path::new(rel_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let s = DATE_PREFIX_STRIP_RE.replace(&stem, "");
    VER_SUFFIX_STRIP_RE.replace(&s, "").into_owned()
}

struct ConflictMatch {
    dim: String,
    val_a: String,
    val_b: String,
    ctx: Vec<String>,
    score: usize,
}

struct ContradictionRow {
    conf: &'static str,
    rank: f64,
    domain: String,
    dim: String,
    ctx: String,
    a: String,
    b: String,
    claim_a: String,
    claim_b: String,
    sim: f64,
}

pub fn cmd_contradictions(
    cfg: &Config,
    today: NaiveDate,
    pre_scanned: Option<&ScanOutput>,
    pre_vectors: Option<&HashMap<String, Vec<f32>>>,
) -> std::io::Result<usize> {
    let owned_scan;
    let (nodes, claims_by_path) = if let Some(ps) = pre_scanned {
        (&ps.0, &ps.2)
    } else {
        owned_scan = scan_docs(cfg, today, false);
        (&owned_scan.0, &owned_scan.2)
    };

    let active_docs: Vec<&DocNode> = nodes
        .iter()
        .filter(|n| {
            let low = n.rel_path.to_lowercase();
            !matches!(
                n.status.as_str(),
                "superseded" | "archived" | "retired" | "deprecated"
            ) && !low.contains("/archive/")
                && !low.contains("/_archive")
        })
        .collect();

    let valid_paths: HashSet<String> = active_docs.iter().map(|n| n.rel_path.clone()).collect();
    let loaded_vecs;
    let vectors: &HashMap<String, Vec<f32>> = if let Some(pv) = pre_vectors {
        pv
    } else if let Some(db) = cfg.qmd_db.as_deref() {
        if db.is_file() {
            loaded_vecs = load_qmd_doc_vectors(db, &valid_paths);
            &loaded_vecs
        } else {
            loaded_vecs = HashMap::new();
            &loaded_vecs
        }
    } else {
        loaded_vecs = HashMap::new();
        &loaded_vecs
    };

    let mut by_domain: BTreeMap<String, Vec<&DocNode>> = BTreeMap::new();
    for n in &active_docs {
        by_domain.entry(n.domain.clone()).or_default().push(*n);
    }

    let mut candidates: Vec<ContradictionRow> = Vec::new();
    for (dom, mut pnodes) in by_domain {
        pnodes.sort_by(|a, b| {
            b.access_count
                .cmp(&a.access_count)
                .then_with(|| b.date.cmp(&a.date))
        });
        pnodes.truncate(50);

        for i in 0..pnodes.len() {
            let a = pnodes[i];
            let ta = title_tokens(&a.title, &cfg.custom_stopwords);
            for b in pnodes.iter().skip(i + 1) {
                if norm_stem(&a.rel_path) == norm_stem(&b.rel_path) {
                    continue;
                }
                let tb = title_tokens(&b.title, &cfg.custom_stopwords);
                let mut overlap: Vec<String> = ta.intersection(&tb).cloned().collect();
                overlap.sort();
                let union_len = ta.union(&tb).count();
                let jaccard = if union_len > 0 {
                    overlap.len() as f64 / union_len as f64
                } else {
                    0.0
                };

                let sem_sim = match (vectors.get(&a.rel_path), vectors.get(&b.rel_path)) {
                    (Some(va), Some(vb)) => Some(cosine_dot(va, vb) as f64),
                    _ => None,
                };

                if let Some(sim) = sem_sim {
                    if sim < 0.72 && jaccard < 0.25 {
                        continue;
                    }
                } else if jaccard < 0.25 {
                    continue;
                }

                let both_canon = a.status.contains("canonical") && b.status.contains("canonical");
                let ca = claims_by_path.get(&a.rel_path);
                let cb = claims_by_path.get(&b.rel_path);

                let mut best_conflict: Option<ConflictMatch> = None;
                if let (Some(ca_map), Some(cb_map)) = (ca, cb) {
                    for (dim, items_a) in ca_map {
                        let Some(items_b) = cb_map.get(dim) else {
                            continue;
                        };
                        let vals_a: HashSet<&str> =
                            items_a.iter().map(|c| c.val.as_str()).collect();
                        let vals_b: HashSet<&str> =
                            items_b.iter().map(|c| c.val.as_str()).collect();
                        if vals_a == vals_b {
                            continue;
                        }
                        for ia in items_a {
                            for ib in items_b {
                                if ia.val == ib.val {
                                    continue;
                                }
                                let mut shared_ctx: Vec<String> =
                                    ia.ctx.intersection(&ib.ctx).cloned().collect();
                                shared_ctx.sort();
                                let min_ctx = if sem_sim.map(|s| s >= 0.80).unwrap_or(false) {
                                    1
                                } else {
                                    2
                                };
                                if shared_ctx.len() >= min_ctx {
                                    let sc = shared_ctx.len()
                                        + if sem_sim.map(|s| s >= 0.80).unwrap_or(false) {
                                            2
                                        } else {
                                            0
                                        };
                                    if best_conflict
                                        .as_ref()
                                        .map(|bc| sc > bc.score)
                                        .unwrap_or(true)
                                    {
                                        shared_ctx.truncate(4);
                                        best_conflict = Some(ConflictMatch {
                                            dim: dim.clone(),
                                            val_a: ia.val.clone(),
                                            val_b: ib.val.clone(),
                                            ctx: shared_ctx,
                                            score: sc,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }

                if !both_canon && best_conflict.is_none() {
                    continue;
                }

                let conf = if both_canon
                    || best_conflict
                        .as_ref()
                        .map(|bc| bc.score >= 4 || sem_sim.unwrap_or(0.0) >= 0.82)
                        .unwrap_or(false)
                {
                    "HIGH"
                } else {
                    "MEDIUM"
                };

                let (dim_label, ctx_label, claim_a, claim_b, rank) =
                    if both_canon && best_conflict.is_none() {
                        let mut ov = overlap.clone();
                        ov.truncate(4);
                        let cl = if ov.is_empty() {
                            "canonical status".to_string()
                        } else {
                            ov.join(", ")
                        };
                        (
                            "status:canonical".to_string(),
                            cl,
                            a.status.chars().take(25).collect(),
                            b.status.chars().take(25).collect(),
                            10.0 + sem_sim.unwrap_or(0.5),
                        )
                    } else {
                        let bc = best_conflict.unwrap();
                        let r = (if conf == "HIGH" { 4.0 } else { 2.0 })
                            + bc.score as f64
                            + sem_sim.unwrap_or(0.0);
                        (bc.dim, bc.ctx.join(", "), bc.val_a, bc.val_b, r)
                    };

                let sim_val = match sem_sim {
                    Some(s) => (s * 100.0).round() / 100.0,
                    None => (jaccard * 100.0).round() / 100.0,
                };
                candidates.push(ContradictionRow {
                    conf,
                    rank,
                    domain: dom.clone(),
                    dim: dim_label,
                    ctx: ctx_label,
                    a: a.rel_path.clone(),
                    b: b.rel_path.clone(),
                    claim_a,
                    claim_b,
                    sim: sim_val,
                });
            }
        }
    }

    candidates.sort_by(|x, y| {
        let hx = if x.conf == "HIGH" { 1 } else { 0 };
        let hy = if y.conf == "HIGH" { 1 } else { 0 };
        hy.cmp(&hx).then_with(|| {
            y.rank
                .partial_cmp(&x.rank)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });

    let mut findings = Vec::new();
    let mut per_dom: HashMap<String, usize> = HashMap::new();
    for c in candidates {
        let cnt = per_dom.entry(c.domain.clone()).or_default();
        if *cnt >= 6 {
            continue;
        }
        *cnt += 1;
        findings.push(c);
        if findings.len() >= 30 {
            break;
        }
    }

    let mut lines = vec![
        "# Cross-Document Contradiction & Numeric Drift Radar".to_string(),
        String::new(),
        format!("> Auto-scanned across active docs on {} by `braingraph` (unit-aware + context-gated).", today.format("%Y-%m-%d")),
        format!(
            "> Candidate pairs surfaced: **{}** (mark stale docs `status: superseded` + `superseded_by` AND log resolved tensions in `{}`).",
            findings.len(),
            cfg.traces_rel
        ),
        String::new(),
        "| Conf | Domain | Dimension | Shared Context | Doc A (Claim) | Doc B (Claim) | Sim |".to_string(),
        "|---|---|---|---|---|---|---:|".to_string(),
    ];

    for f in &findings {
        lines.push(format!(
            "| **{}** | {} | `{}` | {} | `{}` (`{}`) | `{}` (`{}`) | {:.2} |",
            f.conf, f.domain, f.dim, f.ctx, f.a, f.claim_a, f.b, f.claim_b, f.sim
        ));
    }
    if findings.is_empty() {
        lines.push("| — | — | — | — | — | — | — |".to_string());
    }
    lines.push(String::new());

    fs::create_dir_all(&cfg.output_dir)?;
    atomic_write(&cfg.contradictions_md_path(), &lines.join("\n"))?;
    Ok(findings.len())
}
