pub mod atomic;
pub mod audit;
pub mod bets;
pub mod capsules;
pub mod code_graph;
pub mod config;
pub mod contradictions;
pub mod diagnose;
pub mod eval;
pub mod graph;
pub mod hypergraph;
pub mod lint;
pub mod mcp;
pub mod memory_ops;
pub mod ppr;
pub mod privacy;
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
    pub open_gaps: usize,
    pub high_gaps: usize,
    pub accepted_compromises: usize,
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
    let con_rep = contradictions::cmd_contradictions_detailed(
        cfg,
        today,
        Some(&scanned),
        Some(&vec_map),
        Some(&graph_res.code_nodes_out),
    )?;
    let con_res = con_rep.open.len() + con_rep.doc_code_drift.len();

    let mut diag_gaps: Vec<diagnose::DiagnosticGap> = Vec::new();
    for (idx, c) in con_rep.open.into_iter().enumerate() {
        diag_gaps.push(diagnose::DiagnosticGap {
            id: format!("contradiction-open-{}", idx + 1),
            kind: "contradiction".to_string(),
            severity: c.conf.to_string(),
            status: "open".to_string(),
            scope: c.domain.clone(),
            expected: format!("{} claims `{}` ({})", c.a, c.claim_a, c.ctx),
            actual: format!("{} claims `{}`", c.b, c.claim_b),
            gap: format!(
                "{} docs disagree on `{}` ({}): `{}` vs `{}`",
                c.domain, c.dim, c.ctx, c.claim_a, c.claim_b
            ),
            fix: format!(
                "Verify canonical source; mark stale doc `status: superseded` + `superseded_by`, or record the intended compromise in `{}` via `bg_record_trace`.",
                cfg.traces_rel
            ),
            files: vec![c.a, c.b],
            matched_trace: None,
        });
    }
    for (idx, (c, tr)) in con_rep.accepted.into_iter().enumerate() {
        diag_gaps.push(diagnose::DiagnosticGap {
            id: format!("contradiction-accepted-{}", idx + 1),
            kind: "contradiction".to_string(),
            severity: c.conf.to_string(),
            status: "accepted_compromise".to_string(),
            scope: c.domain.clone(),
            expected: format!("{} claims `{}` ({})", c.a, c.claim_a, c.ctx),
            actual: format!("{} claims `{}`", c.b, c.claim_b),
            gap: format!(
                "{} tension on `{}` ({}) explained by Decision Trace",
                c.domain, c.dim, c.ctx
            ),
            fix: format!(
                "Explained by trace ({}). Re-evaluate only when its trigger fires.",
                tr
            ),
            files: vec![c.a, c.b],
            matched_trace: Some(tr),
        });
    }
    for (idx, d) in con_rep.doc_code_drift.into_iter().enumerate() {
        diag_gaps.push(diagnose::DiagnosticGap {
            id: format!("sheaf-drift-{}", idx + 1),
            kind: "sheaf_symbol_drift".to_string(),
            severity: "HIGH".to_string(),
            status: "open".to_string(),
            scope: "doc-code".to_string(),
            expected: format!(
                "{} cites `{}` against `{}`",
                d.doc_path, d.missing_symbol, d.code_target
            ),
            actual: format!("`{}` does not define `{}`", d.code_target, d.missing_symbol),
            gap: format!(
                "Missing symbol `{}` referenced by active doc",
                d.missing_symbol
            ),
            fix: format!(
                "Update `{}` to match current symbols in `{}` or restore `{}`.",
                d.doc_path, d.code_target, d.missing_symbol
            ),
            files: vec![d.doc_path, d.code_target],
            matched_trace: None,
        });
    }
    for (idx, h) in graph_res.h1_holes_out.iter().enumerate() {
        let sa = scanner::split_stem_ext(&h.doc_a).0;
        let sd = scanner::split_stem_ext(&h.doc_d).0;
        diag_gaps.push(diagnose::DiagnosticGap {
            id: format!("h1-hole-{}", idx + 1),
            kind: "h1_doc_code_hole".to_string(),
            severity: "MEDIUM".to_string(),
            status: "open".to_string(),
            scope: "topology-h1".to_string(),
            expected: format!(
                "`{}` and `{}` share `{}` --({})--> `{}`",
                h.doc_a, h.doc_d, h.code_b, h.code_relation, h.code_c
            ),
            actual: "No wikilink or trace connects these two active docs".to_string(),
            gap: format!(
                "Unclosed H1 doc<->code cycle across `{}` <-> `{}`",
                h.code_b, h.code_c
            ),
            fix: format!(
                "Cross-link `[[{}]]` <-> `[[{}]]` or document their shared contract.",
                sa, sd
            ),
            files: vec![
                h.doc_a.clone(),
                h.code_b.clone(),
                h.code_c.clone(),
                h.doc_d.clone(),
            ],
            matched_trace: None,
        });
    }
    for (idx, td) in graph_res.ticket_drift_out.iter().enumerate() {
        let (sev, expected, actual, gap, fix, files) = match td.doc.as_deref() {
            Some(doc_path) => (
                "HIGH".to_string(),
                format!(
                    "`{}` ({}) stays synced with ticket `{}` ({}) over `{}`",
                    doc_path,
                    td.doc_date.as_deref().unwrap_or(""),
                    td.ticket,
                    td.ticket_date,
                    td.code
                ),
                format!(
                    "`{}` was updated after `{}` with no link back to the doc",
                    td.ticket, doc_path
                ),
                format!("Stale doc `{}` behind implemented ticket `{}`", doc_path, td.ticket),
                format!(
                    "Review `{}` against `{}` + `{}` and link them (or mark stale spec superseded).",
                    doc_path, td.ticket, td.code
                ),
                vec![td.ticket.clone(), td.code.clone(), doc_path.to_string()],
            ),
            None => (
                "MEDIUM".to_string(),
                format!("Ticket `{}` touching `{}` has an active design/spec doc", td.ticket, td.code),
                format!("Zero active docs reference `{}`", td.code),
                format!("Undocumented ticket implementation across `{}`", td.code),
                format!("Document `{}` behavior in an active spec linking `{}`.", td.code, td.ticket),
                vec![td.ticket.clone(), td.code.clone()],
            ),
        };
        diag_gaps.push(diagnose::DiagnosticGap {
            id: format!("ticket-drift-{}", idx + 1),
            kind: td.drift_kind.clone(),
            severity: sev,
            status: "open".to_string(),
            scope: "tickets-docs-code".to_string(),
            expected,
            actual,
            gap,
            fix,
            files,
            matched_trace: None,
        });
    }
    let lint_res = lint::run_lint(cfg);
    for (idx, cyc) in lint_res.supersession_cycles.into_iter().enumerate() {
        diag_gaps.push(diagnose::DiagnosticGap {
            id: format!("sup-cycle-{}", idx + 1),
            kind: "supersession_cycle".to_string(),
            severity: "HIGH".to_string(),
            status: "open".to_string(),
            scope: "supersession-dag".to_string(),
            expected: "Supersession `superseded_by` chain forms an acyclic DAG".to_string(),
            actual: format!("Cycle: {}", cyc.join(" -> ")),
            gap: "Cyclic `superseded_by` chain prevents canonical convergence".to_string(),
            fix: "Break the cycle so older docs point strictly to one active canonical file."
                .to_string(),
            files: cyc,
            matched_trace: None,
        });
    }
    let traces = diagnose::load_decision_traces(&cfg.traces_file);
    diag_gaps.extend(diagnose::evaluate_prospective_triggers(
        &traces,
        &cfg.traces_rel,
        today,
    ));
    diag_gaps.extend(bets::evaluate_overdue_bets(cfg, today));
    let diag_rep = diagnose::write_diagnostics(cfg, today, diag_gaps)?;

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
        open_gaps: diag_rep.total_open,
        high_gaps: diag_rep.high_open,
        accepted_compromises: diag_rep.accepted_compromises,
        capsules: cap_json,
        html_nodes,
    })
}
