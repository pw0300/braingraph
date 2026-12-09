use braingraph::audit::cmd_audit;
use braingraph::config::{cmd_init, Config};
use braingraph::eval::cmd_eval;
use braingraph::hypergraph::extract_git_co_change_edges;
use braingraph::lint::run_lint;
use braingraph::mcp::handle_jsonrpc_value;
use braingraph::ppr::{apply_lateral_inhibition, GraphFileEdge};
use braingraph::run_refresh;
use braingraph::scanner::compute_decay_score;
use braingraph::search::{cmd_recall, fts_bm25_search};
use braingraph::topology::{cmd_context, cmd_explain, cmd_path, cmd_render_html};
use braingraph::traces::{cmd_trace_add, cmd_write_gate};
use chrono::NaiveDate;
use serde_json::json;
use std::collections::HashSet;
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
        true,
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

#[test]
fn test_bio_math_hypergraph_fsrs_inhibition_sheaf_and_cycles() {
    let td = TempDir::new().unwrap();
    let root = td.path();
    fs::create_dir_all(root.join("docs/specs")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    // 1. FSRS + 14-day Synaptic Tagging & Capture
    let d_old = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
    let uncaptured = compute_decay_score("specs", "active", d_old, 0, true, false, today, 0);
    let captured = compute_decay_score("specs", "active", d_old, 4, true, true, today, 5);
    assert!(captured > uncaptured + 20.0);

    // 2. Cortical lateral inhibition damps 1-hop neighbor
    let ranked = vec![
        ("a.md".to_string(), 1.0),
        ("b.md".to_string(), 0.9),
        ("c.md".to_string(), 0.8),
    ];
    let edges = vec![GraphFileEdge {
        source: "a.md".to_string(),
        target: "b.md".to_string(),
        relation: "links_to".to_string(),
        confidence: "EXTRACTED".to_string(),
        weight: Some(1.0),
    }];
    let div = apply_lateral_inhibition(ranked, &edges, 2, 0.35);
    assert_eq!(div[0].0, "a.md");
    assert_eq!(div[1].0, "c.md");

    // 3. Git commit co-change hypergraph
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("init")
        .output();
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "user.name", "Test"])
        .output();
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "user.email", "t@example.com"])
        .output();

    fs::write(
        root.join("src/worker.py"),
        "def process_batch(n):\n    return n\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/specs/worker.md"),
        "---\ndate: 2026-12-01\ncategory: specs\nstatus: active\ntags: [demo]\n---\n# Worker Spec\nCalls `src/worker.py` via `deprecated_removed_fn()`.\n",
    )
    .unwrap();
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["add", "-A"])
        .output();
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["commit", "-m", "init"])
        .output();

    let known: HashSet<String> = [
        "docs/specs/worker.md".to_string(),
        "src/worker.py".to_string(),
    ]
    .into_iter()
    .collect();
    let co = extract_git_co_change_edges(root, &known, &HashSet::new(), 10);
    assert_eq!(co.len(), 1);
    assert_eq!(co[0].relation, "co_change");

    // 4. Sheaf Doc<->Code drift detects `deprecated_removed_fn()`
    let cfg = Config::load(root).unwrap();
    let res = run_refresh(&cfg, false, true, today).unwrap();
    assert!(res.contradictions_candidates >= 1);
    let ctext = fs::read_to_string(cfg.contradictions_md_path()).unwrap();
    assert!(ctext.contains("Sheaf Doc <-> Code Symbol Drift"));
    assert!(ctext.contains("deprecated_removed_fn()"));

    // 5. Supersession cycle detection in lint
    fs::write(
        root.join("docs/specs/cyc-a.md"),
        "---\ndate: 2026-12-02\ncategory: specs\nsuperseded_by: [[cyc-b]]\n---\n# Cyc A\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/specs/cyc-b.md"),
        "---\ndate: 2026-12-03\ncategory: specs\nsuperseded_by: [[cyc-a]]\n---\n# Cyc B\n",
    )
    .unwrap();
    let lint_res = run_lint(&cfg);
    assert_eq!(lint_res.supersession_cycles.len(), 1);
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
