pub mod atomic;
pub mod audit;
pub mod capsules;
pub mod code_graph;
pub mod config;
pub mod contradictions;
pub mod eval;
pub mod graph;
pub mod hypergraph;
pub mod lint;
pub mod mcp;
pub mod memory_ops;
pub mod ppr;
pub mod scanner;
pub mod search;
pub mod setup;
pub mod tickets;
pub mod topology;
pub mod traces;
pub mod vectors;

use chrono::NaiveDate;
use config::Config;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Serialize)]
pub struct RefreshResult {
    pub elapsed_ms: u128,
    pub elapsed_s: f64,
    pub build_graph: graph::BuildGraphResult,
    pub contradictions_candidates: usize,
    pub capsules: serde_json::Value,
    pub html_nodes: usize,
}

/// Single-pass scan + vector load + graph/contradictions/capsules/HTML compilation.
pub fn run_refresh(
    cfg: &Config,
    skip_capsules: bool,
    include_code: bool,
    today: NaiveDate,
) -> std::io::Result<RefreshResult> {
    let t0 = std::time::Instant::now();

    let scanned = scanner::scan_docs(cfg, today, true);
    let node_set: HashSet<String> = scanned.0.iter().map(|n| n.rel_path.clone()).collect();

    let vec_map = if let Some(db) = cfg.qmd_db.as_deref() {
        if db.is_file() {
            vectors::load_qmd_doc_vectors(db, &node_set)
        } else {
            Default::default()
        }
    } else {
        Default::default()
    };

    let graph_res =
        graph::cmd_build_graph(cfg, today, include_code, Some(&scanned), Some(&vec_map))?;
    let con_res = contradictions::cmd_contradictions(
        cfg,
        today,
        Some(&scanned),
        Some(&vec_map),
        Some(&graph_res.code_nodes_out),
    )?;

    let cap_json = if !skip_capsules {
        let c = capsules::cmd_build_capsules(cfg, 3, 25 * 1024, today, Some(&scanned))?;
        serde_json::to_value(c).unwrap_or_default()
    } else {
        serde_json::json!({ "skipped": true })
    };

    let html_nodes =
        topology::cmd_render_html(&cfg.graph_json_path(), &cfg.graph_html_path()).unwrap_or(0);

    let elapsed_ms = t0.elapsed().as_millis();
    Ok(RefreshResult {
        elapsed_ms,
        elapsed_s: ((elapsed_ms as f64) / 10.0).round() / 100.0,
        build_graph: graph_res,
        contradictions_candidates: con_res,
        capsules: cap_json,
        html_nodes,
    })
}
