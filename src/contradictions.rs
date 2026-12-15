//! Unit-aware cross-document contradiction and numeric drift radar.

use crate::atomic::atomic_write;
use crate::code_graph::CodeNode;
use crate::config::Config;
use crate::diagnose::{load_decision_traces, match_decision_trace};
use crate::scanner::{scan_docs, title_tokens, ClaimsByDim, DocNode, ScanOutput};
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
static DOC_SYMBOL_CALL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"`([A-Za-z_][A-Za-z0-9_]{3,})\(\)`").unwrap());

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

fn best_claim_conflict(
    claims_by_path: &HashMap<String, ClaimsByDim>,
    path_a: &str,
    path_b: &str,
    sem_sim: Option<f64>,
) -> Option<ConflictMatch> {
    let ca_map = claims_by_path.get(path_a)?;
    let cb_map = claims_by_path.get(path_b)?;
    let mut best_conflict: Option<ConflictMatch> = None;
    for (dim, items_a) in ca_map {
        let Some(items_b) = cb_map.get(dim) else {
            continue;
        };
        let vals_a: HashSet<&str> = items_a.iter().map(|c| c.val.as_str()).collect();
        let vals_b: HashSet<&str> = items_b.iter().map(|c| c.val.as_str()).collect();
        if vals_a == vals_b {
            continue;
        }
        for ia in items_a {
            for ib in items_b {
                if ia.val == ib.val {
                    continue;
                }
                let mut shared_ctx: Vec<String> = ia.ctx.intersection(&ib.ctx).cloned().collect();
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
    best_conflict
}

#[derive(Debug, Clone)]
pub struct ContradictionRow {
    pub conf: &'static str,
    pub rank: f64,
    pub domain: String,
    pub dim: String,
    pub ctx: String,
    pub a: String,
    pub b: String,
    pub claim_a: String,
    pub claim_b: String,
    pub sim: f64,
}

#[derive(Debug, Clone)]
pub struct DocCodeDriftRow {
    pub doc_path: String,
    pub code_target: String,
    pub missing_symbol: String,
}

#[derive(Debug, Clone)]
pub struct ContradictionReport {
    pub open: Vec<ContradictionRow>,
    pub accepted: Vec<(ContradictionRow, String)>,
    pub doc_code_drift: Vec<DocCodeDriftRow>,
}

fn detect_doc_code_drift(
    root_dir: &Path,
    nodes: &[&DocNode],
    code_nodes: &[CodeNode],
) -> Vec<DocCodeDriftRow> {
    if code_nodes.is_empty() {
        return Vec::new();
    }
    let mut code_syms: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut all_syms: HashSet<&str> = HashSet::new();
    let mut by_fname: HashMap<&str, Vec<&str>> = HashMap::new();
    for cn in code_nodes {
        let mut sset = HashSet::new();
        for s in &cn.symbols {
            sset.insert(s.as_str());
            all_syms.insert(s.as_str());
        }
        code_syms.insert(cn.rel_path.as_str(), sset);
        let fname = cn
            .rel_path
            .rsplit('/')
            .next()
            .unwrap_or(cn.rel_path.as_str());
        by_fname
            .entry(fname)
            .or_default()
            .push(cn.rel_path.as_str());
    }

    let mut drift = Vec::new();
    for n in nodes {
        if n.code_refs.is_empty() {
            continue;
        }
        let mut matched_code: Vec<&str> = Vec::new();
        for cr in &n.code_refs {
            let clean = cr.trim().replace('\\', "/");
            if let Some((&k, _)) = code_syms.get_key_value(clean.as_str()) {
                matched_code.push(k);
            } else {
                let fname = clean.rsplit('/').next().unwrap_or(clean.as_str());
                if let Some(hits) = by_fname.get(fname) {
                    if hits.len() == 1 {
                        matched_code.push(hits[0]);
                    }
                }
            }
        }
        if matched_code.is_empty() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(root_dir.join(&n.rel_path)) else {
            continue;
        };
        for cap in DOC_SYMBOL_CALL_RE.captures_iter(&raw) {
            let sym = &cap[1];
            if !all_syms.contains(sym)
                && !matched_code
                    .iter()
                    .any(|cp| code_syms.get(cp).map(|s| s.contains(sym)).unwrap_or(false))
            {
                drift.push(DocCodeDriftRow {
                    doc_path: n.rel_path.clone(),
                    code_target: matched_code[0].to_string(),
                    missing_symbol: format!("{}()", sym),
                });
                if drift.len() >= 25 {
                    return drift;
                }
            }
        }
    }
    drift
}

pub fn cmd_contradictions(
    cfg: &Config,
    today: NaiveDate,
    pre_scanned: Option<&ScanOutput>,
    pre_vectors: Option<&HashMap<String, Vec<f32>>>,
    code_nodes: Option<&[CodeNode]>,
) -> std::io::Result<usize> {
    let rep = cmd_contradictions_detailed(cfg, today, pre_scanned, pre_vectors, code_nodes)?;
    Ok(rep.open.len() + rep.doc_code_drift.len())
}

pub fn cmd_contradictions_detailed(
    cfg: &Config,
    today: NaiveDate,
    pre_scanned: Option<&ScanOutput>,
    pre_vectors: Option<&HashMap<String, Vec<f32>>>,
    code_nodes: Option<&[CodeNode]>,
) -> std::io::Result<ContradictionReport> {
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
            ) && !matches!(n.universe.as_str(), "ghost" | "leftover")
                && !low.contains("/archive/")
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
                let best_conflict =
                    best_claim_conflict(claims_by_path, &a.rel_path, &b.rel_path, sem_sim);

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

    // Cross-domain Ticket <-> Doc contradiction radar
    let mut ticket_nodes: Vec<&DocNode> = active_docs
        .iter()
        .copied()
        .filter(|n| n.category == "tickets")
        .collect();
    ticket_nodes.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });
    ticket_nodes.truncate(60);

    let mut non_ticket_docs: Vec<&DocNode> = active_docs
        .iter()
        .copied()
        .filter(|n| n.category != "tickets")
        .collect();
    non_ticket_docs.sort_by(|a, b| {
        b.access_count
            .cmp(&a.access_count)
            .then_with(|| b.date.cmp(&a.date))
    });
    non_ticket_docs.truncate(120);

    for tk in &ticket_nodes {
        let ta = title_tokens(&tk.title, &cfg.custom_stopwords);
        let tk_refs: HashSet<&str> = tk
            .code_refs
            .iter()
            .map(|r| r.rsplit('/').next().unwrap_or(r.as_str()))
            .collect();
        for doc in &non_ticket_docs {
            let tb = title_tokens(&doc.title, &cfg.custom_stopwords);
            let overlap_cnt = ta.intersection(&tb).count();
            let union_len = ta.union(&tb).count();
            let jaccard = if union_len > 0 {
                overlap_cnt as f64 / union_len as f64
            } else {
                0.0
            };
            let shares_code = !tk_refs.is_empty()
                && doc
                    .code_refs
                    .iter()
                    .any(|r| tk_refs.contains(r.rsplit('/').next().unwrap_or(r.as_str())));
            let sem_sim = match (vectors.get(&tk.rel_path), vectors.get(&doc.rel_path)) {
                (Some(va), Some(vb)) => Some(cosine_dot(va, vb) as f64),
                _ => None,
            };
            if jaccard < 0.20 && !shares_code && sem_sim.map(|s| s < 0.72).unwrap_or(true) {
                continue;
            }
            let Some(bc) =
                best_claim_conflict(claims_by_path, &tk.rel_path, &doc.rel_path, sem_sim)
            else {
                continue;
            };
            let conf = if bc.score >= 4 || sem_sim.unwrap_or(0.0) >= 0.82 || shares_code {
                "HIGH"
            } else {
                "MEDIUM"
            };
            let rank =
                (if conf == "HIGH" { 4.5 } else { 2.5 }) + bc.score as f64 + sem_sim.unwrap_or(0.0);
            let sim_val = match sem_sim {
                Some(s) => (s * 100.0).round() / 100.0,
                None => (jaccard * 100.0).round() / 100.0,
            };
            candidates.push(ContradictionRow {
                conf,
                rank,
                domain: "ticket-vs-doc".to_string(),
                dim: bc.dim,
                ctx: bc.ctx.join(", "),
                a: tk.rel_path.clone(),
                b: doc.rel_path.clone(),
                claim_a: bc.val_a,
                claim_b: bc.val_b,
                sim: sim_val,
            });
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

    let traces = load_decision_traces(&cfg.traces_file);
    let mut open_findings: Vec<ContradictionRow> = Vec::new();
    let mut accepted_findings: Vec<(ContradictionRow, String)> = Vec::new();
    for f in findings {
        if let Some(tr_summary) =
            match_decision_trace(&traces, &f.domain, &f.a, &f.b, &f.claim_a, &f.claim_b)
        {
            accepted_findings.push((f, tr_summary));
        } else {
            open_findings.push(f);
        }
    }

    let mut lines = vec![
        "# Cross-Document Contradiction & Numeric Drift Radar".to_string(),
        String::new(),
        format!("> Auto-scanned across active docs on {} by `braingraph` (unit-aware + context-gated).", today.format("%Y-%m-%d")),
        format!(
            "> Open contradictions: **{}** · Trace-suppressed compromises: **{}** (mark stale docs `status: superseded` + `superseded_by` AND log resolved tensions in `{}`).",
            open_findings.len(),
            accepted_findings.len(),
            cfg.traces_rel
        ),
        String::new(),
        "| Conf | Domain | Dimension | Shared Context | Doc A (Claim) | Doc B (Claim) | Sim |".to_string(),
        "|---|---|---|---|---|---|---:|".to_string(),
    ];

    for f in &open_findings {
        lines.push(format!(
            "| **{}** | {} | `{}` | {} | `{}` (`{}`) | `{}` (`{}`) | {:.2} |",
            f.conf, f.domain, f.dim, f.ctx, f.a, f.claim_a, f.b, f.claim_b, f.sim
        ));
    }
    if open_findings.is_empty() {
        lines.push("| — | — | — | — | — | — | — |".to_string());
    }

    if !accepted_findings.is_empty() {
        lines.extend([
            String::new(),
            "## Accepted Compromises (Explained by Decision Traces)".to_string(),
            String::new(),
            "| Domain | Dimension | Doc A (Claim) | Doc B (Claim) | Matched Trace |".to_string(),
            "|---|---|---|---|---|".to_string(),
        ]);
        for (f, tr) in &accepted_findings {
            lines.push(format!(
                "| {} | `{}` | `{}` (`{}`) | `{}` (`{}`) | {} |",
                f.domain,
                f.dim,
                f.a,
                f.claim_a,
                f.b,
                f.claim_b,
                tr.replace('|', "/")
            ));
        }
    }

    let doc_code_drift = code_nodes
        .map(|cn| detect_doc_code_drift(&cfg.root_dir, &active_docs, cn))
        .unwrap_or_default();
    if !doc_code_drift.is_empty() {
        lines.extend([
            String::new(),
            "## Sheaf Doc <-> Code Symbol Drift".to_string(),
            String::new(),
            "| Active Doc | Linked Code File | Missing Cited Symbol |".to_string(),
            "|---|---|---|".to_string(),
        ]);
        for d in &doc_code_drift {
            lines.push(format!(
                "| `{}` | `{}` | `{}` |",
                d.doc_path, d.code_target, d.missing_symbol
            ));
        }
    }
    lines.push(String::new());

    fs::create_dir_all(&cfg.output_dir)?;
    atomic_write(&cfg.contradictions_md_path(), &lines.join("\n"))?;
    Ok(ContradictionReport {
        open: open_findings,
        accepted: accepted_findings,
        doc_code_drift,
    })
}
