use braingraph::audit::cmd_audit;
use braingraph::config::{cmd_init, Config};
use braingraph::eval::cmd_eval;
use braingraph::lint::run_lint;
use braingraph::mcp::handle_jsonrpc_value;
use braingraph::run_refresh;
use braingraph::search::{cmd_recall, fts_bm25_search};
use braingraph::topology::{cmd_context, cmd_explain, cmd_path, cmd_render_html};
use braingraph::traces::{cmd_trace_add, cmd_write_gate};
use chrono::NaiveDate;
use serde_json::json;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn test_init_refresh_search_ppr_contradictions_traces_lint_and_mcp() {
    let td = TempDir::new().unwrap();
    let root = td.path();

    fs::create_dir_all(root.join("docs/architecture")).unwrap();
    fs::create_dir_all(root.join("docs/specs")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    fs::write(
        root.join("src/crypto.py"),
        "def verify_sig(secret, token):\n    return True\n",
    )
    .unwrap();
    fs::write(
        root.join("src/auth.py"),
        "import crypto\n\ndef validate_session(token):\n    return crypto.verify_sig('k', token)\n",
    )
    .unwrap();

    fs::write(
        root.join("docs/architecture/auth-v1.md"),
        "---\ndate: 2026-01-10\ncategory: architecture\nstatus: superseded\nsuperseded_by: [[docs/architecture/auth-v2]]\ntags: [auth, legacy]\n---\n# Auth v1 — Stateless JWT Bearer\nStateless JWT bearer token validation with 24h localStorage expiry.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/architecture/auth-v2.md"),
        "---\ndate: 2026-05-01\ncategory: architecture\nstatus: active\ntags: [auth, canonical]\n---\n# Auth v2 — HttpOnly Opaque Sessions\nServer-side revocation in `src/auth.py` (`validate_session`) replaces [[auth-v1]].\n",
    )
    .unwrap();

    fs::write(
        root.join("docs/specs/sla-draft.md"),
        "---\ndate: 2026-04-01\ncategory: specs\nstatus: active\n---\n# Enterprise Onboarding SLA Policy\n### 2.2 Provisioning\nCommitted enterprise onboarding SLA turnaround is 14 days for dedicated SSO.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/specs/sla-handbook.md"),
        "---\ndate: 2026-05-15\ncategory: specs\nstatus: active\n---\n# Enterprise Onboarding SLA Handbook\nCommitted enterprise onboarding SLA turnaround is 30 days due to security review.\n",
    )
    .unwrap();

    let init_res = cmd_init(root, false).unwrap();
    assert!(init_res.created_config);
    assert!(init_res.created_traces);

    let cfg = Config::load(root).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
    let ref_res = run_refresh(&cfg, false, true, today).unwrap();
    assert_eq!(ref_res.build_graph.doc_nodes, 5);
    assert_eq!(ref_res.build_graph.code_nodes, 2);
    assert_eq!(ref_res.build_graph.imports_edges, 1);
    assert_eq!(ref_res.build_graph.references_code_edges, 1);
    assert_eq!(ref_res.contradictions_candidates, 1);
    assert!(cfg.graph_html_path().is_file());

    let ctext = fs::read_to_string(cfg.contradictions_md_path()).unwrap();
    assert!(ctext.contains("duration_days"));
    assert!(!ctext.to_lowercase().contains("2.2provisioning"));

    // FTS5 search finds both docs and code
    let hits = fts_bm25_search(&cfg.cache_db_path(), "validate_session", 5, None).unwrap();
    assert!(!hits.is_empty());

    // Recall redirects superseded auth-v1 mass onto auth-v2
    let recall = cmd_recall(
        &cfg,
        "stateless JWT bearer 24h localStorage",
        5,
        true,
        false,
    )
    .unwrap();
    let ranked_paths: Vec<&str> = recall.hits.iter().map(|h| h.path.as_str()).collect();
    let pos_v2 = ranked_paths
        .iter()
        .position(|&p| p == "docs/architecture/auth-v2.md")
        .unwrap();
    let pos_v1 = ranked_paths
        .iter()
        .position(|&p| p == "docs/architecture/auth-v1.md");
    assert!(pos_v1.map(|i| pos_v2 < i).unwrap_or(true));

    // Explain, Path, Context, RenderHtml
    let exp = cmd_explain(&cfg.graph_json_path(), "src/auth.py").unwrap();
    assert_eq!(exp.kind, "code");
    assert!(exp.symbols.contains(&"validate_session".to_string()));

    let pth = cmd_path(&cfg.graph_json_path(), "auth-v2", "crypto.py").unwrap();
    assert!(pth.found);
    assert_eq!(pth.weakest_confidence, "INFERRED");

    let ctx = cmd_context(&cfg, "validate_session auth", 5).unwrap();
    assert!(!ctx.docs.is_empty());
    assert!(!ctx.code.is_empty());

    let custom_html = root.join("custom.html");
    let rendered = cmd_render_html(&cfg.graph_json_path(), &custom_html).unwrap();
    assert!(rendered >= 6);

    // Decision trace append + dedup
    let tr1 = cmd_trace_add(
        &cfg,
        "Auth",
        "Stateless JWT",
        "Zero instant revocation",
        "HttpOnly opaque cookies",
        "Edge KV sub-millisecond CRL",
        "[[auth-v2]]",
    )
    .unwrap();
    assert_eq!(tr1.status, "recorded");
    let tr2 = cmd_trace_add(
        &cfg,
        "Auth",
        "Stateless JWT",
        "Zero instant revocation",
        "HttpOnly opaque cookies",
        "Edge KV sub-millisecond CRL",
        "[[auth-v2]]",
    )
    .unwrap();
    assert_eq!(tr2.status, "noop");

    // Write gate
    let wg_update = cmd_write_gate(
        &cfg,
        "HttpOnly Opaque Sessions",
        "Adds Redis token TTL caching",
    )
    .unwrap();
    assert_eq!(wg_update.action, "UPDATE");
    let wg_add = cmd_write_gate(
        &cfg,
        "GraphQL Federation Gateway",
        "New Apollo subgraph router",
    )
    .unwrap();
    assert_eq!(wg_add.action, "ADD");

    // Lint + Audit
    let lint = run_lint(&cfg);
    assert_eq!(lint.total_findings(), 0);
    let audit = cmd_audit(&cfg, today, false, None);
    assert_eq!(audit.doc_nodes, 5);

    // Embedded stdio MCP JSON-RPC protocol verification
    let init_rpc = handle_jsonrpc_value(&cfg, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}})).unwrap();
    assert_eq!(init_rpc["result"]["serverInfo"]["name"], "braingraph");

    let list_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
    .unwrap();
    let tools = list_rpc["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9);

    let health_rpc = handle_jsonrpc_value(&cfg, &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "bg_health", "arguments": {}}})).unwrap();
    let txt = health_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt.contains("\"doc_nodes\": 5"));
}

#[test]
fn test_demo_repo_benchmark_supersession_uplift() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let demo_src = manifest.join("examples").join("demo-repo");
    assert!(demo_src.is_dir());

    let td = TempDir::new().unwrap();
    let copy_root = td.path().join("demo");
    copy_dir_all(&demo_src, &copy_root);

    let cfg = Config::load(&copy_root).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 6, 15).unwrap();
    run_refresh(&cfg, false, true, today).unwrap();
    assert_eq!(run_lint(&cfg).total_findings(), 0);

    let rep = cmd_eval(&cfg, &copy_root.join("benchmark.json")).unwrap();
    assert_eq!(rep.bm25_only.queries, 12);
    assert!(
        rep.braingraph_ppr.trap_rate >= rep.bm25_only.trap_rate,
        "expected PPR traps ({}) >= BM25 ({})",
        rep.braingraph_ppr.trap_rate,
        rep.bm25_only.trap_rate
    );
    assert_eq!(
        rep.braingraph_ppr.trap_passed,
        rep.braingraph_ppr.trap_total
    );
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap().flatten() {
        let p = entry.path();
        let name = entry.file_name();
        if name == ".braingraph" {
            continue;
        }
        let target = dst.join(&name);
        if p.is_dir() {
            copy_dir_all(&p, &target);
        } else {
            fs::copy(&p, &target).unwrap();
        }
    }
}
