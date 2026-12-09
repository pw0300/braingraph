//! Reproducible retrieval benchmark comparing baseline BM25 (FTS5) vs. BrainGraph PPR.

use crate::config::Config;
use crate::search::{cmd_recall, fts_bm25_search};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize)]
pub struct EvalQuery {
    pub id: String,
    pub category: String,
    pub query: String,
    pub expected_paths: Vec<String>,
    #[serde(default)]
    pub forbidden_superseded_paths: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct EvalSuite {
    pub queries: Vec<EvalQuery>,
}

#[derive(Debug, Serialize)]
pub struct StrategyMetrics {
    pub queries: usize,
    pub hit1: f64,
    pub hit3: f64,
    pub hit5: f64,
    pub mrr5: f64,
    pub trap_passed: usize,
    pub trap_total: usize,
    pub trap_rate: f64,
}

#[derive(Debug, Serialize)]
pub struct EvalReport {
    pub suite_path: String,
    pub bm25_only: StrategyMetrics,
    pub braingraph_ppr: StrategyMetrics,
}

fn score_ranked(
    ranked: &[String],
    expected: &[String],
    forbidden: &[String],
) -> (bool, bool, bool, f64, Option<bool>) {
    let top1 = ranked.iter().take(1).any(|p| expected.contains(p));
    let top3 = ranked.iter().take(3).any(|p| expected.contains(p));
    let top5 = ranked.iter().take(5).any(|p| expected.contains(p));

    let mut rr = 0.0;
    for (idx, p) in ranked.iter().take(5).enumerate() {
        if expected.contains(p) {
            rr = 1.0 / (idx as f64 + 1.0);
            break;
        }
    }

    let trap_ok = if forbidden.is_empty() {
        None
    } else {
        let exp_idx = ranked.iter().position(|p| expected.contains(p));
        let forb_idx = ranked.iter().position(|p| forbidden.contains(p));
        let ok = match (exp_idx, forb_idx) {
            (Some(e), Some(f)) => e < f,
            (Some(_), None) => true,
            _ => false,
        };
        Some(ok)
    };

    (top1, top3, top5, rr, trap_ok)
}

fn finalize_metrics(rows: &[(bool, bool, bool, f64, Option<bool>)]) -> StrategyMetrics {
    let n = rows.len().max(1) as f64;
    let h1 = rows.iter().filter(|r| r.0).count() as f64 / n;
    let h3 = rows.iter().filter(|r| r.1).count() as f64 / n;
    let h5 = rows.iter().filter(|r| r.2).count() as f64 / n;
    let mrr = rows.iter().map(|r| r.3).sum::<f64>() / n;
    let traps: Vec<bool> = rows.iter().filter_map(|r| r.4).collect();
    let trap_passed = traps.iter().filter(|&&b| b).count();
    let trap_total = traps.len();
    let trap_rate = if trap_total > 0 {
        trap_passed as f64 / trap_total as f64
    } else {
        1.0
    };

    let round3 = |x: f64| (x * 1000.0).round() / 1000.0;
    StrategyMetrics {
        queries: rows.len(),
        hit1: round3(h1),
        hit3: round3(h3),
        hit5: round3(h5),
        mrr5: round3(mrr),
        trap_passed,
        trap_total,
        trap_rate: round3(trap_rate),
    }
}

pub fn cmd_eval(cfg: &Config, suite_path: &Path) -> Result<EvalReport, String> {
    let raw = fs::read_to_string(suite_path)
        .map_err(|e| format!("failed to read {}: {}", suite_path.display(), e))?;
    let suite: EvalSuite = serde_json::from_str(&raw)
        .map_err(|e| format!("invalid benchmark JSON {}: {}", suite_path.display(), e))?;

    let mut bm25_rows = Vec::with_capacity(suite.queries.len());
    let mut ppr_rows = Vec::with_capacity(suite.queries.len());

    for q in &suite.queries {
        let bm_hits = fts_bm25_search(&cfg.cache_db_path(), &q.query, 8, None)?;
        let bm_paths: Vec<String> = bm_hits.into_iter().map(|h| h.path).collect();
        bm25_rows.push(score_ranked(
            &bm_paths,
            &q.expected_paths,
            &q.forbidden_superseded_paths,
        ));

        let rec = cmd_recall(cfg, &q.query, 8, false, false, false)?;
        let ppr_paths: Vec<String> = rec.hits.into_iter().map(|h| h.path).collect();
        ppr_rows.push(score_ranked(
            &ppr_paths,
            &q.expected_paths,
            &q.forbidden_superseded_paths,
        ));
    }

    Ok(EvalReport {
        suite_path: suite_path.display().to_string(),
        bm25_only: finalize_metrics(&bm25_rows),
        braingraph_ppr: finalize_metrics(&ppr_rows),
    })
}
