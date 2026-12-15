use braingraph::audit::cmd_audit;
use braingraph::bets::{cmd_bet_add, cmd_bet_resolve, cmd_bet_scorecard};
use braingraph::config::{cmd_init, cmd_init_with_profile, Config};
use braingraph::diagnose::{cmd_check_pr, cmd_diagnose};
use braingraph::eval::cmd_eval;
use braingraph::hypergraph::{extract_git_co_change_edges, extract_git_ticket_edges};
use braingraph::lint::run_lint;
use braingraph::mcp::handle_jsonrpc_value;
use braingraph::memory_ops::{cmd_forget, cmd_remember};
use braingraph::ppr::{apply_lateral_inhibition, GraphFileEdge, GraphFileNode};
use braingraph::privacy::cmd_check_privacy;
use braingraph::run_refresh;
use braingraph::scanner::{compute_decay_score, compute_decay_score_with_loops, count_open_loops};
use braingraph::search::{cmd_recall, cmd_recall_with_lens, fts_bm25_search};
use braingraph::setup::cmd_setup;
use braingraph::tickets::{
    cmd_sync_tickets, parse_generic_json, parse_github_json, parse_jira_json, parse_linear_json,
    SyncRequest,
};
use braingraph::topology::{
    cmd_context, cmd_explain, cmd_path, cmd_render_html, compute_forman_ricci,
    detect_h1_doc_code_holes,
};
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
    assert_eq!(ref_res.build_graph.doc_nodes, 6);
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
    assert_eq!(audit.doc_nodes, 6);

    // Embedded stdio MCP JSON-RPC protocol verification
    let init_rpc = handle_jsonrpc_value(&cfg, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}})).unwrap();
    assert_eq!(init_rpc["result"]["serverInfo"]["name"], "braingraph");

    let list_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
    .unwrap();
    let tools = list_rpc["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16);

    let health_rpc = handle_jsonrpc_value(&cfg, &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "bg_health", "arguments": {}}})).unwrap();
    let txt = health_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(txt.contains("\"doc_nodes\": 6"));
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
        curvature: None,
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

#[test]
fn test_v03_topology_and_day1_ergonomics() {
    // 1. Forman-Ricci Curvature: bridge between two triangles gets FRC < 0
    let mk_edge = |s: &str, t: &str, rel: &str| GraphFileEdge {
        source: s.to_string(),
        target: t.to_string(),
        relation: rel.to_string(),
        confidence: "EXTRACTED".to_string(),
        weight: Some(1.0),
        curvature: None,
    };
    let frc_edges = vec![
        mk_edge("a", "a1", "links_to"),
        mk_edge("a", "a2", "links_to"),
        mk_edge("a1", "a2", "links_to"),
        mk_edge("b", "b1", "links_to"),
        mk_edge("b", "b2", "links_to"),
        mk_edge("b1", "b2", "links_to"),
        mk_edge("a", "b", "links_to"),
    ];
    let (curvs, bridges) = compute_forman_ricci(&frc_edges);
    assert!(curvs[&("a".to_string(), "b".to_string())] < 0);
    assert!(bridges
        .iter()
        .any(|br| br.source == "a" && br.target == "b" && br.frc < 0));

    // 2. Homological H1 Doc <-> Code holes
    let mk_node = |p: &str, kind: &str| GraphFileNode {
        path: p.to_string(),
        kind: kind.to_string(),
        category: "specs".to_string(),
        lang: None,
        status: "active".to_string(),
        universe: "live".to_string(),
        open_loops: 0,
        date: String::new(),
        decay_score: 80.0,
        title: p.to_string(),
        inbound: 0,
        outbound: 0,
        symbols: Vec::new(),
    };
    let h1_nodes = vec![
        mk_node("docs/a.md", "doc"),
        mk_node("docs/d.md", "doc"),
        mk_node("src/b.rs", "code"),
        mk_node("src/c.rs", "code"),
    ];
    let h1_edges = vec![
        mk_edge("docs/a.md", "src/b.rs", "references_code"),
        mk_edge("src/b.rs", "src/c.rs", "imports"),
        mk_edge("docs/d.md", "src/c.rs", "references_code"),
    ];
    let holes = detect_h1_doc_code_holes(&h1_nodes, &h1_edges);
    assert_eq!(holes.len(), 1);

    let mut closed_edges = h1_edges;
    closed_edges.push(mk_edge("docs/a.md", "docs/d.md", "links_to"));
    assert!(detect_h1_doc_code_holes(&h1_nodes, &closed_edges).is_empty());

    // 3. Day-1 remember, forget, setup, and MCP tools
    let td = TempDir::new().unwrap();
    let root = td.path();
    fs::create_dir_all(root.join("docs")).unwrap();
    let cfg = Config::load(root).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
    run_refresh(&cfg, false, false, today).unwrap();

    let r1 = cmd_remember(
        &cfg,
        "Rate limiter uses token bucket 120 rpm in API gateway",
        Some("Rate Limiter"),
        &["gateway".to_string()],
        today,
    )
    .unwrap();
    assert_eq!(r1.status, "created");
    assert!(r1.fts_updated);

    let hits = fts_bm25_search(&cfg.cache_db_path(), "bucket", 5, Some("doc")).unwrap();
    assert!(hits.iter().any(|h| h.path == r1.path));

    let r2 = cmd_remember(
        &cfg,
        "Rate limiter uses token bucket 120 rpm in API gateway",
        Some("Rate Limiter"),
        &[],
        today,
    )
    .unwrap();
    assert_eq!(r2.status, "noop");

    let fg = cmd_forget(&cfg, &r1.path, "Migrated to adaptive quota", None, today).unwrap();
    assert_eq!(fg.status, "updated");
    assert_eq!(fg.new_status, "retired");

    // 4. One-command setup preserves existing sibling MCP servers
    fs::write(
        root.join(".mcp.json"),
        r#"{"mcpServers":{"other":{"command":"other-bin"}}}"#,
    )
    .unwrap();
    let setup_res = cmd_setup(root, "claude", true, true).unwrap();
    assert!(setup_res.written);
    let mcp_cfg: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join(".mcp.json")).unwrap()).unwrap();
    assert!(mcp_cfg["mcpServers"]["other"].is_object());
    assert_eq!(mcp_cfg["mcpServers"]["braingraph"]["command"], "braingraph");

    // 5. MCP bg_remember & bg_forget
    let rem_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "bg_remember",
                "arguments": {"fact": "Cache TTL is 300 seconds for session tokens", "topic": "Cache TTL"}
            }
        }),
    )
    .unwrap();
    let rem_txt = rem_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(rem_txt.contains("\"status\": \"created\""));

    let fgt_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "bg_forget",
                "arguments": {"target": "cache-ttl", "reason": "Moved to sliding expiry"}
            }
        }),
    )
    .unwrap();
    let fgt_txt = fgt_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(fgt_txt.contains("\"new_status\": \"retired\""));
}

#[test]
fn test_v04_tickets_sync_commit_links_contradictions_and_3way_drift() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();

    // 1. Offline multi-provider adapters (Jira ADF, Linear, GitHub, Generic)
    let jira_val = json!({
        "issues": [
            {
                "key": "PROJ-101",
                "fields": {
                    "summary": "Reduce checkout refund grace window",
                    "status": {"name": "Done"},
                    "updated": "2026-12-08T10:00:00Z",
                    "labels": ["billing"],
                    "description": {
                        "type": "doc",
                        "content": [{
                            "type": "paragraph",
                            "content": [{
                                "type": "text",
                                "text": "Checkout refund grace window is 14 days for enterprise billing accounts."
                            }]
                        }]
                    }
                }
            },
            {
                "key": "PROJ-102",
                "fields": {
                    "summary": "Legacy refund proposal",
                    "status": {"name": "Closed"},
                    "resolution": {"name": "Duplicate"},
                    "updated": "2026-12-01T09:00:00Z",
                    "description": "Replaced by PROJ-101",
                    "issuelinks": [{
                        "type": {"name": "Duplicate", "outward": "duplicates"},
                        "outwardIssue": {"key": "PROJ-101"}
                    }]
                }
            }
        ]
    });
    let jira_recs = parse_jira_json(&jira_val, today).unwrap();
    assert_eq!(jira_recs.len(), 2);
    assert_eq!(jira_recs[0].lifecycle_status, "active");
    assert!(jira_recs[0].body.contains("14 days"));
    assert_eq!(jira_recs[1].lifecycle_status, "superseded");
    assert_eq!(jira_recs[1].superseded_by.as_deref(), Some("PROJ-101"));

    let linear_val = json!({
        "data": {
            "issues": {
                "nodes": [{
                    "identifier": "ENG-7",
                    "title": "Archive old webhook runner",
                    "state": {"name": "Canceled", "type": "canceled"},
                    "updatedAt": "2026-12-05T08:00:00Z",
                    "labels": {"nodes": [{"name": "infra"}]}
                }]
            }
        }
    });
    let lin_recs = parse_linear_json(&linear_val, today).unwrap();
    assert_eq!(lin_recs[0].id, "ENG-7");
    assert_eq!(lin_recs[0].lifecycle_status, "retired");

    let gh_val = json!([{
        "number": 42,
        "title": "Fix retry backoff cap",
        "body": "Duplicate of #40",
        "state": "closed",
        "stateReason": "not_planned",
        "updatedAt": "2026-12-04T00:00:00Z",
        "labels": [{"name": "bug"}]
    }]);
    let gh_recs = parse_github_json(&gh_val, "GH", today).unwrap();
    assert_eq!(gh_recs[0].id, "GH-42");
    assert_eq!(gh_recs[0].superseded_by.as_deref(), Some("GH-40"));

    let gen_val = json!([{
        "id": "OPS-9",
        "title": "Rotate signing key quarterly",
        "status": "open",
        "updated": "2026-12-06",
        "body": "Keys rotate every 90 days."
    }]);
    let gen_recs = parse_generic_json(&gen_val, today).unwrap();
    assert_eq!(gen_recs[0].id, "OPS-9");
    assert_eq!(gen_recs[0].lifecycle_status, "active");

    // 2. Full 3-way integration: Jira Ticket <-> Git Commit <-> Code <-> PRD
    let td = TempDir::new().unwrap();
    let root = td.path();
    fs::create_dir_all(root.join("docs/specs")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    fs::write(
        root.join("docs/specs/billing.md"),
        "---\ndate: 2026-10-01\ncategory: specs\nstatus: active\ntags: [billing]\n---\n\n# Checkout Refund Grace Policy\n\nCheckout refund grace window is 30 days for enterprise billing accounts in `src/billing.py` via `apply_refund()`.\n",
    )
    .unwrap();
    fs::write(
        root.join("src/billing.py"),
        "def apply_refund(days):\n    return days <= 14\n",
    )
    .unwrap();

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
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["add", "-A"])
        .output();
    let _ = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "commit",
            "-m",
            "feat(billing): implement PROJ-101 refund grace limit",
        ])
        .output();

    let cfg = Config::load(root).unwrap();
    let jira_file = root.join("jira.json");
    fs::write(&jira_file, serde_json::to_string_pretty(&jira_val).unwrap()).unwrap();

    let sync_res = cmd_sync_tickets(
        &cfg,
        &SyncRequest {
            provider: "jira",
            file_path: Some(&jira_file),
            payload_json: None,
            jql: None,
            repo: None,
            prefix: "GH",
            auto_refresh: true,
        },
        today,
    )
    .unwrap();
    assert_eq!(sync_res.synced, 2);
    assert_eq!(sync_res.retired_or_superseded, 1);
    assert!(root.join(".braingraph/sources/jira/PROJ-101.md").is_file());

    // Verify commit-to-ticket edge helper directly + graph.json output
    let mut id_map = std::collections::HashMap::new();
    id_map.insert(
        "PROJ-101".to_string(),
        ".braingraph/sources/jira/PROJ-101.md".to_string(),
    );
    let mut code_set = HashSet::new();
    code_set.insert("src/billing.py".to_string());
    let tk_edges = extract_git_ticket_edges(root, &id_map, &code_set, 10);
    assert_eq!(tk_edges.len(), 1);
    assert_eq!(tk_edges[0].relation, "implements_ticket");

    // Verify graph.json stats, 3-way drift in HUBS.md, ticket-vs-doc contradiction, and clean lint/audit
    let g_txt = fs::read_to_string(cfg.graph_json_path()).unwrap();
    let g_val: serde_json::Value = serde_json::from_str(&g_txt).unwrap();
    assert_eq!(g_val["stats"]["ticket_nodes"], 2);
    assert!(g_val["stats"]["implements_ticket_edges"].as_u64().unwrap() >= 1);
    assert!(g_val["stats"]["ticket_drift_holes"].as_u64().unwrap() >= 1);

    let hubs_txt = fs::read_to_string(cfg.hubs_md_path()).unwrap();
    assert!(hubs_txt.contains("3-Way Drift Radar"));
    assert!(hubs_txt.contains("stale_doc_for_ticket"));

    let contra_txt = fs::read_to_string(cfg.contradictions_md_path()).unwrap();
    assert!(contra_txt.contains("ticket-vs-doc"));
    assert!(contra_txt.contains("`14d`"));
    assert!(contra_txt.contains("`30d`"));

    let lint_res = run_lint(&cfg);
    assert_eq!(lint_res.total_findings(), 0);
    let audit_res = cmd_audit(&cfg, today, false, None);
    // Only docs/specs/billing.md has 0 inbound links; synced Jira tickets are excluded from editorial orphans.
    assert_eq!(audit_res.orphan_count, 1);

    // 3. MCP bg_sync_tickets inline payload
    let sync_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "bg_sync_tickets",
                "arguments": {
                    "provider": "linear",
                    "payload_json": serde_json::to_string(&linear_val).unwrap(),
                    "refresh": false
                }
            }
        }),
    )
    .unwrap();
    let sync_txt = sync_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(sync_txt.contains("\"synced\": 1"));
}

#[test]
fn test_v05_closed_loop_diagnose_trace_suppression_recall_gaps_and_check_pr() {
    let td = TempDir::new().unwrap();
    let root = td.path();
    fs::create_dir_all(root.join("docs/alpha")).unwrap();
    fs::create_dir_all(root.join("docs/beta")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    fs::write(
        root.join("docs/decision-traces.md"),
        "---\ndate: 2026-12-09\ncategory: meta\nstatus: active\n---\n\n# Decision Traces\n\n| Domain | Ideal / Initial Claim | Contradicting Fact / Constraint | Compromise Shipped | Re-eval Trigger | Sources |\n|---|---|---|---|---|---|\n| alpha | 45 items quarterly plan | Engineering capacity limit | Narrowed to 30 committed items | Next quarter | [[alpha-cut]] |\n",
    )
    .unwrap();

    fs::write(
        root.join("docs/alpha/alpha-full.md"),
        "---\ndate: 2026-12-01\ncategory: specs\nstatus: active\ntags: [alpha]\n---\n\n# Alpha Roadmap Full Plan\n\nAlpha roadmap commits 45 items in Q4 scope review.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/alpha/alpha-cut.md"),
        "---\ndate: 2026-12-05\ncategory: specs\nstatus: active\ntags: [alpha]\n---\n\n# Alpha Roadmap Cut Plan\n\nAlpha roadmap commits 30 items in Q4 scope review.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/beta/beta-tier.md"),
        "---\ndate: 2026-12-01\ncategory: specs\nstatus: active\ntags: [beta]\n---\n\n# Beta Enterprise Pricing Tier\n\nEnterprise seat license billing rate is $100 per user monthly.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/beta/beta-schedule.md"),
        "---\ndate: 2026-12-05\ncategory: specs\nstatus: active\ntags: [beta]\n---\n\n# Beta Enterprise Pricing Schedule\n\nEnterprise seat license billing rate is $150 per user monthly.\n",
    )
    .unwrap();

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

    let cfg = Config::load(root).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
    let res = run_refresh(&cfg, false, false, today).unwrap();
    assert_eq!(res.accepted_compromises, 1);
    assert_eq!(res.open_gaps, 1);
    assert!(cfg.diagnosis_md_path().is_file());
    assert!(cfg.diagnostics_json_path().is_file());

    let rec = cmd_recall(&cfg, "beta enterprise pricing", 5, false, false, false).unwrap();
    assert_eq!(rec.active_gaps.len(), 1);
    assert!(rec.active_gaps[0].gap.contains("$100"));

    let ctx = cmd_context(&cfg, "beta enterprise pricing", 5).unwrap();
    assert_eq!(ctx.active_gaps.len(), 1);

    let diag = cmd_diagnose(&cfg, Some("beta"), false, true).unwrap();
    assert_eq!(diag.total_open, 1);

    // Dirty edit triggers check-pr scoped finding
    fs::write(
        root.join("docs/beta/beta-schedule.md"),
        "---\ndate: 2026-12-05\ncategory: specs\nstatus: active\ntags: [beta]\n---\n\n# Beta Enterprise Pricing Schedule\n\nEnterprise seat license billing rate is $150 per user monthly (updated note).\n",
    )
    .unwrap();
    let pr = cmd_check_pr(&cfg, "main").unwrap();
    assert!(pr
        .changed_files
        .iter()
        .any(|p| p.contains("beta-schedule.md")));
    assert_eq!(pr.affected_open_gaps.len(), 1);

    // MCP bg_diagnose + bg_check_pr
    let diag_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "bg_diagnose",
                "arguments": {"filter": "beta"}
            }
        }),
    )
    .unwrap();
    let diag_txt = diag_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(diag_txt.contains("\"total_open\": 1"));

    let pr_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "bg_check_pr",
                "arguments": {"base": "main"}
            }
        }),
    )
    .unwrap();
    let pr_txt = pr_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(pr_txt.contains("beta-schedule.md"));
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

#[test]
fn test_v06_behavioral_psychology_primitives() {
    let td = TempDir::new().unwrap();
    let root = td.path();
    fs::create_dir_all(root.join("docs/alpha")).unwrap();
    fs::create_dir_all(root.join("docs/zombie")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    fs::write(root.join("src/pay.rs"), "pub fn process_billing() {}\n").unwrap();

    // 1. Zeigarnik Effect: open loops boost decay score on live active doc
    let loops = count_open_loops(
        "# Alpha Spec\n\n- [ ] Finalize SLA\n- [ ] Confirm pricing TBD\nPending sign-off on webhook retries.\n",
        "open-decision",
    );
    assert!(loops >= 4);
    let d_old = NaiveDate::from_ymd_opt(2026, 8, 1).unwrap();
    let today = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    let base = compute_decay_score("specs", "active", d_old, 0, true, true, today, 0);
    let boosted = compute_decay_score_with_loops(
        "specs",
        "open-decision",
        "live",
        loops,
        d_old,
        0,
        true,
        true,
        today,
        0,
    );
    assert!(boosted > base);

    // 2. Universe ghost/leftover excluded from Sheaf drift + contradictions
    fs::write(
        root.join("docs/alpha/live-billing.md"),
        "---\ndate: 2026-12-01\ncategory: specs\nstatus: active\nuniverse: live\ntags: [alpha]\n---\n# Live Billing Spec\n\nTarget billing floor is $50 monthly.\nCalls `process_billing()` in `src/pay.rs`.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/alpha/ghost-billing.md"),
        "---\ndate: 2026-12-01\ncategory: specs\nstatus: active\nuniverse: ghost\ntags: [alpha]\n---\n# Ghost Billing Wishlist\n\nTarget billing floor is $99 monthly.\nCalls `unbuilt_future_billing()` in `src/pay.rs`.\n",
    )
    .unwrap();

    // 3. Anti-Confirmation-Bias Steelman: retired prior bet in same domain + decision traces
    fs::write(
        root.join("docs/alpha/killed-billing-bet.md"),
        "---\ndate: 2026-06-01\ncategory: specs\nstatus: retired\ntags: [alpha]\n---\n# Killed Usage Billing Experiment\n\nBilling overage experiment was retired after enterprise churn.\n",
    )
    .unwrap();

    // 4. Prospective Memory: expired date trigger in decision-traces.md + external-consumers.md
    fs::write(
        root.join("docs/decision-traces.md"),
        "---\ndate: 2026-06-01\ncategory: meta\nstatus: active\n---\n# Decision Traces\n\n| Domain | Ideal / Initial Claim | Contradicting Fact / Constraint | Compromise Shipped | Re-eval Trigger | Sources |\n|---|---|---|---|---|---|\n| billing | Event-sourced ledger | Deadline constraint | Direct SQLite write in `src/pay.rs` | 2026-10-01 (`src/pay.rs`) | [[live-billing]] |\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/external-consumers.md"),
        "| Consumer | Kind | Target Path / Prefix | Config / Location | Breakage Impact |\n|---|---|---|---|---|\n| Checkout Service | Microservice | `src/pay.rs` | `checkout/Cargo.toml` | Breaks billing contract |\n",
    )
    .unwrap();

    // 5. Availability Bias Parroting: 1 incident linked from >= 3 planning docs
    fs::write(
        root.join("docs/alpha/bug-outage-404.md"),
        "---\ndate: 2026-11-01\ncategory: notes\nstatus: active\ntags: [incident]\n---\n# Checkout 404 Incident\n\nBrief transient 404 spike.\n",
    )
    .unwrap();
    for i in 1..=3 {
        fs::write(
            root.join(format!("docs/alpha/roadmap-q{}.md", i)),
            format!(
                "---\ndate: 2026-11-10\ncategory: specs\nstatus: active\n---\n# Roadmap Q{} Plan\n\nMentions [[bug-outage-404]] as headline risk.\n",
                i
            ),
        )
        .unwrap();
    }

    // 6. Sunk-Cost Zombie: 4 old active docs in domain `zombie` with 0 code refs / 0 tickets
    for i in 1..=4 {
        fs::write(
            root.join(format!("docs/zombie/spec-{}.md", i)),
            format!(
                "---\ndate: 2026-09-01\ncategory: specs\nstatus: active\n---\n# Zombie Spec {}\n\nUnshipped scope draft {}.\n",
                i, i
            ),
        )
        .unwrap();
    }

    let _ = std::process::Command::new("git")
        .args(["-C", &root.to_string_lossy(), "init"])
        .output();
    let _ = std::process::Command::new("git")
        .args(["-C", &root.to_string_lossy(), "config", "user.name", "Test"])
        .output();
    let _ = std::process::Command::new("git")
        .args([
            "-C",
            &root.to_string_lossy(),
            "config",
            "user.email",
            "t@example.com",
        ])
        .output();
    let _ = std::process::Command::new("git")
        .args([
            "-C",
            &root.to_string_lossy(),
            "add",
            "docs/alpha/live-billing.md",
        ])
        .output();
    let _ = std::process::Command::new("git")
        .args(["-C", &root.to_string_lossy(), "commit", "-m", "init"])
        .output();

    let cfg = Config::load(root).unwrap();
    let ref_res = run_refresh(&cfg, false, true, today).unwrap();
    // Ghost conflict suppressed; only fired prospective trigger (`2026-10-01`) should be open!
    assert_eq!(ref_res.open_gaps, 1);

    let diag = cmd_diagnose(&cfg, None, false, false).unwrap();
    assert_eq!(diag.gaps[0].kind, "prospective_trigger_fired");

    // Steelman Recall returns killed-billing-bet or trace tradeoff
    let rec = cmd_recall(&cfg, "live billing spec floor", 5, false, false, false).unwrap();
    assert!(!rec.counter_evidence.is_empty());

    // Audit surfaces Availability Bias Parroting AND Sunk-Cost Zombie
    let aud = cmd_audit(&cfg, today, false, None);
    assert_eq!(aud.availability_parroting.len(), 1);
    assert_eq!(aud.availability_parroting[0].cited_in.len(), 3);
    assert!(aud.sunk_cost_zombies.iter().any(|z| z.domain == "zombie"));

    // Untracked change to src/pay.rs hits both external consumer AND prospective file trigger
    let pr = cmd_check_pr(&cfg, "main").unwrap();
    assert_eq!(pr.affected_external_consumers.len(), 1);
    assert_eq!(
        pr.affected_external_consumers[0].consumer,
        "Checkout Service"
    );
    assert!(pr
        .affected_open_gaps
        .iter()
        .any(|g| g.kind == "prospective_trigger_fired"));
}

#[test]
fn test_v06_profession_profiles_init_and_parroting() {
    let td = TempDir::new().unwrap();
    let root = td.path();

    fs::create_dir_all(root.join("policies")).unwrap();
    fs::create_dir_all(root.join("memos")).unwrap();

    let init = cmd_init_with_profile(root, false, "legal").unwrap();
    assert_eq!(init.profile, "legal");
    assert!(init.created_config);
    assert!(init.created_traces);
    assert!(init.created_consumers);

    fs::write(
        root.join("memos/dispute-vendor-x.md"),
        "---\ndate: 2026-11-01\ncategory: memos\nstatus: active\n---\n# Vendor X Breach Dispute\n\nSingle vendor indemnity dispute.\n",
    )
    .unwrap();
    for i in 1..=3 {
        fs::write(
            root.join(format!("policies/policy-standard-{}.md", i)),
            format!(
                "---\ndate: 2026-11-15\ncategory: policies\nstatus: active\n---\n# Standard Policy {}\n\nOver-indexes on [[dispute-vendor-x]].\n",
                i
            ),
        )
        .unwrap();
    }

    let cfg = Config::load(root).unwrap();
    assert_eq!(cfg.profile, "legal");
    assert!(cfg.code_dirs.is_empty());

    let today = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    run_refresh(&cfg, true, true, today).unwrap();
    let aud = cmd_audit(&cfg, today, false, None);
    assert_eq!(aud.profile, "legal");
    assert_eq!(aud.availability_parroting.len(), 1);
}

#[test]
fn test_v07_bets_spaced_days_lenses_and_privacy() {
    let td = TempDir::new().unwrap();
    let root = td.path();
    fs::create_dir_all(root.join("docs/specs")).unwrap();
    fs::create_dir_all(root.join("docs/strategy")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("raw")).unwrap();

    // 1. Immutable Hindsight Calibration Ledger + Brier score + overdue gap
    let today = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
    fs::write(
        root.join("docs/specs/checkout-flow.md"),
        "---\ndate: 2026-12-01\ncategory: specs\nstatus: active\ntags: [checkout]\n---\n# Checkout Flow Spec\n\nCheckout retry queue uses `retry_payment()` in `src/checkout.rs`.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/strategy/checkout-roadmap.md"),
        "---\ndate: 2026-12-02\ncategory: strategy\nstatus: active\ntags: [checkout, strategy]\n---\n# Checkout 2027 Strategy Roadmap\n\nTarget strategy for `retry_payment()` conversion lift.\n",
    )
    .unwrap();
    fs::write(
        root.join("src/checkout.rs"),
        "pub fn retry_payment(attempt: u8) -> bool { attempt < 3 }\n",
    )
    .unwrap();

    let cfg = Config::load(root).unwrap();
    let b1 = cmd_bet_add(
        &cfg,
        "checkout",
        "One-click checkout lifts mobile conversion by 12%",
        80.0,
        "Kill if conversion < +3% after 14d",
        "2026-12-01",
        today,
    )
    .unwrap();
    assert_eq!(b1.id, "BET-001");
    let b2 = cmd_bet_add(
        &cfg,
        "checkout",
        "Apple Pay express reduces support tickets 20%",
        90.0,
        "Kill if tickets flat after 21d",
        "2027-01-15",
        today,
    )
    .unwrap();
    assert_eq!(b2.id, "BET-002");

    let ref_res = run_refresh(&cfg, true, true, today).unwrap();
    assert!(ref_res.open_gaps >= 1);
    let diag = cmd_diagnose(&cfg, None, false, false).unwrap();
    assert!(diag.gaps.iter().any(|g| g.kind == "bet_review_due"));

    let r1 = cmd_bet_resolve(&cfg, "BET-001", "hit", "Lifted +14%", today).unwrap();
    assert_eq!(
        r1.prediction,
        "One-click checkout lifts mobile conversion by 12%"
    );
    assert_eq!(r1.confidence, 80.0);
    assert!(cmd_bet_resolve(&cfg, "BET-001", "miss", "Illegal edit", today).is_err());
    let _r2 = cmd_bet_resolve(&cfg, "BET-002", "miss", "Tickets unchanged", today).unwrap();

    let sc = cmd_bet_scorecard(&cfg, today);
    assert_eq!(sc.total_bets, 2);
    assert_eq!(sc.resolved_bets, 2);
    assert_eq!(sc.hits, 1);
    assert_eq!(sc.misses, 1);
    // Brier = ((0.8 - 1.0)^2 + (0.9 - 0.0)^2) / 2 = (0.04 + 0.81) / 2 = 0.425
    assert_eq!(sc.brier_score, Some(0.425));

    // 2. Peak-End Burst Damping via access_stats.json `days`
    fs::create_dir_all(cfg.output_dir.clone()).unwrap();
    fs::write(
        root.join("docs/specs/burst-doc.md"),
        "---\ndate: 2026-10-01\ncategory: specs\nstatus: active\n---\n# Burst Doc\n\nSame age.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/specs/spaced-doc.md"),
        "---\ndate: 2026-10-01\ncategory: specs\nstatus: active\n---\n# Spaced Doc\n\nSame age.\n",
    )
    .unwrap();
    fs::write(
        cfg.access_stats_path(),
        serde_json::to_string_pretty(&json!({
            "files": {
                "docs/specs/burst-doc.md": { "count": 10, "days": ["2026-12-01"] },
                "docs/specs/spaced-doc.md": { "count": 4, "days": ["2026-11-01", "2026-11-10", "2026-11-20", "2026-12-01"] }
            },
            "co_retrieved": []
        }))
        .unwrap(),
    )
    .unwrap();
    let scanned = braingraph::scanner::scan_docs(&cfg, today, false);
    let burst_node = scanned
        .0
        .iter()
        .find(|n| n.rel_path == "docs/specs/burst-doc.md")
        .unwrap();
    let spaced_node = scanned
        .0
        .iter()
        .find(|n| n.rel_path == "docs/specs/spaced-doc.md")
        .unwrap();
    assert_eq!(burst_node.access_count, 1);
    assert_eq!(spaced_node.access_count, 4);
    assert!(spaced_node.decay_score > burst_node.decay_score);

    // Refresh again after adding new docs + stats
    run_refresh(&cfg, true, true, today).unwrap();

    // 3. Encoding Specificity Context Lenses: `strategy` vs `code`
    let rec_strat = cmd_recall_with_lens(
        &cfg,
        "retry_payment checkout strategy",
        5,
        false,
        false,
        false,
        "strategy",
    )
    .unwrap();
    let rec_code = cmd_recall_with_lens(
        &cfg,
        "retry_payment checkout strategy",
        5,
        false,
        false,
        false,
        "code",
    )
    .unwrap();
    let pos_code_in_strat = rec_strat
        .hits
        .iter()
        .position(|h| h.path == "src/checkout.rs")
        .unwrap_or(99);
    let pos_code_in_code = rec_code
        .hits
        .iter()
        .position(|h| h.path == "src/checkout.rs")
        .unwrap_or(99);
    let pos_strat_in_strat = rec_strat
        .hits
        .iter()
        .position(|h| h.path == "docs/strategy/checkout-roadmap.md")
        .unwrap_or(99);
    assert!(pos_strat_in_strat < pos_code_in_strat);
    assert!(pos_code_in_code < pos_code_in_strat);

    // 4. Native Privacy + `--quotes` dropped-negation guard
    fs::write(
        cfg.output_dir.join("keep-out.txt"),
        "SecretProjectCodename\n",
    )
    .unwrap();
    fs::write(
        root.join("raw/interview-01.md"),
        "The billing system works reliably today, does not finish without errors under high retry load.\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/specs/leaky-note.md"),
        "---\ndate: 2026-12-10\ncategory: specs\nstatus: active\n---\n# Customer Summary\n\nInternal mention of SecretProjectCodename in prose.\n\n\"The billing system works ... without errors under high retry load.\" (interview-01 [L1])\n",
    )
    .unwrap();
    let priv_res = cmd_check_privacy(&cfg, None, true, None);
    assert!(!priv_res.passed);
    assert!(priv_res
        .findings
        .iter()
        .any(|f| f.kind == "privacy_leak" && f.detail.contains("SecretProjectCodename")));
    assert!(priv_res
        .findings
        .iter()
        .any(|f| f.kind == "dropped_negation"));

    // 5. MCP bg_bet + bg_check_privacy
    let bet_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": { "name": "bg_bet", "arguments": { "action": "scorecard" } }
        }),
    )
    .unwrap();
    let bet_txt = bet_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(bet_txt.contains("\"brier_score\": 0.425"));

    let priv_rpc = handle_jsonrpc_value(
        &cfg,
        &json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": { "name": "bg_check_privacy", "arguments": { "quotes": true } }
        }),
    )
    .unwrap();
    let priv_txt = priv_rpc["result"]["content"][0]["text"].as_str().unwrap();
    assert!(priv_txt.contains("\"passed\": false"));
}
