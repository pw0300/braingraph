//! Zero-dependency stdio JSON-RPC 2.0 Model Context Protocol (MCP) server.

use crate::audit::cmd_audit;
use crate::bets::{cmd_bet_add, cmd_bet_resolve, cmd_bet_scorecard};
use crate::config::Config;
use crate::diagnose::{cmd_check_pr, cmd_diagnose};
use crate::memory_ops::{cmd_forget, cmd_remember};
use crate::privacy::cmd_check_privacy;
use crate::run_refresh;
use crate::search::{cmd_recall_with_lens, fts_bm25_search};
use crate::tickets::{cmd_sync_tickets, SyncRequest};
use crate::topology::{cmd_context_with_lens, cmd_explain, cmd_path};
use crate::traces::{cmd_trace_add, cmd_write_gate};
use chrono::Local;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "bg_search",
            "description": "Fast SQLite FTS5 BM25 keyword search over indexed Markdown docs and source code.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search terms or symbol names" },
                    "kind": { "type": "string", "enum": ["all", "doc", "code"], "default": "all" },
                    "limit": { "type": "integer", "default": 10 }
                },
                "required": ["query"]
            }
        },
        {
            "name": "bg_recall",
            "description": "Supersession-aware HippoRAG PPR recall over unified docs+code graph, demoting stale specs and surfacing L1.5 capsules + decision traces.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Topic, architectural question, or symbol" },
                    "top_k": { "type": "integer", "default": 8 },
                    "lens": { "type": "string", "enum": ["all", "strategy", "prd", "code", "qa"], "default": "all", "description": "Encoding-specificity workflow lens" },
                    "include_capsules": { "type": "boolean", "default": true },
                    "diverse": { "type": "boolean", "default": false }
                },
                "required": ["query"]
            }
        },
        {
            "name": "bg_context",
            "description": "Assemble an all-in-one docs + code + L1.5 capsule + decision-trace context bundle for a topic.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "top_k": { "type": "integer", "default": 8 },
                    "lens": { "type": "string", "enum": ["all", "strategy", "prd", "code", "qa"], "default": "all", "description": "Encoding-specificity workflow lens" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "bg_explain",
            "description": "Inspect a doc or code node (metadata, community, symbols, and incident edges grouped by EXTRACTED/INFERRED/AMBIGUOUS confidence).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "File path, stem, or symbol query" }
                },
                "required": ["target"]
            }
        },
        {
            "name": "bg_path",
            "description": "Find the shortest confidence-weighted path connecting any two doc or code nodes, reporting weakest-link confidence.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "target": { "type": "string" }
                },
                "required": ["source", "target"]
            }
        },
        {
            "name": "bg_write_gate",
            "description": "Pre-write consolidation classifier returning ADD, UPDATE, or NOOP before creating a new Markdown doc.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "topic": { "type": "string" },
                    "proposed_summary": { "type": "string", "default": "" }
                },
                "required": ["topic"]
            }
        },
        {
            "name": "bg_record_trace",
            "description": "Append an Ideal-vs-Contradicting-Fact-vs-Compromise row atomically and idempotently into decision-traces.md.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "domain": { "type": "string" },
                    "ideal_claim": { "type": "string" },
                    "contradicting_fact": { "type": "string" },
                    "compromise_shipped": { "type": "string" },
                    "reeval_trigger": { "type": "string" },
                    "sources": { "type": "string", "default": "" }
                },
                "required": ["domain", "ideal_claim", "contradicting_fact", "compromise_shipped", "reeval_trigger"]
            }
        },
        {
            "name": "bg_health",
            "description": "Return repository memory health (doc/code/community/edge counts, orphans, duplicate stems, L1 violations).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "bg_refresh",
            "description": "Re-index Markdown docs, source code, FTS5, graph.json, contradictions.md, capsules, and graph.html.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "include_code": { "type": "boolean", "default": true }
                }
            }
        },
        {
            "name": "bg_remember",
            "description": "Write or append an atomic Markdown memory note and upsert SQLite FTS5 immediately (zero LLM cost, idempotent dedup).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "fact": { "type": "string", "description": "Concrete decision, constraint, or fact to remember" },
                    "topic": { "type": "string", "description": "Optional short topic/filename heading" },
                    "tags": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional frontmatter tags"
                    }
                },
                "required": ["fact"]
            }
        },
        {
            "name": "bg_forget",
            "description": "Non-destructively retire or supersede an outdated memory/doc and patch graph.json status immediately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Relative path, filename stem, or substring identifying the doc" },
                    "reason": { "type": "string", "description": "Why this memory is retired or superseded" },
                    "superseded_by": { "type": "string", "description": "Optional replacement [[wikilink]] or relative path" }
                },
                "required": ["target"]
            }
        },
        {
            "name": "bg_sync_tickets",
            "description": "Sync external tickets (Jira REST/ADF, Linear GraphQL JSON, GitHub JSON, Generic JSON) into read-only Markdown sources and optionally refresh the 3-way graph.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "provider": { "type": "string", "enum": ["jira", "linear", "github", "generic"], "description": "Ticket tracker format" },
                    "file": { "type": "string", "description": "Optional path to exported tracker JSON file" },
                    "payload_json": { "type": "string", "description": "Optional inline JSON payload string (no network needed)" },
                    "jql": { "type": "string", "description": "Optional JQL query for live Jira sync" },
                    "repo": { "type": "string", "description": "Optional owner/repo slug for live GitHub issue sync" },
                    "prefix": { "type": "string", "default": "GH", "description": "ID prefix for GitHub issues" },
                    "refresh": { "type": "boolean", "default": true, "description": "Re-run full graph + drift refresh after writing ticket snapshots" }
                },
                "required": ["provider"]
            }
        },
        {
            "name": "bg_diagnose",
            "description": "Return closed-loop Expected -> Actual -> Gap -> Fix diagnostics across contradictions, Sheaf symbol drift, H1 holes, 3-way ticket drift, and supersession cycles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filter": { "type": "string", "description": "Optional scope, file, or text substring filter" },
                    "high_only": { "type": "boolean", "default": false, "description": "Return only HIGH severity gaps" },
                    "include_accepted": { "type": "boolean", "default": false, "description": "Include contradictions suppressed by Decision Traces" }
                }
            }
        },
        {
            "name": "bg_check_pr",
            "description": "Git-diff scoped gap gate returning only open Expected->Actual->Gap->Fix items touching changed files or their 1-hop doc/ticket links.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "base": { "type": "string", "default": "main", "description": "Git base branch/ref for diff comparison" }
                }
            }
        },
        {
            "name": "bg_bet",
            "description": "Hindsight Calibration Ledger (`prediction-ledger.md`): log immutable ex-ante bets, append outcomes (`hit|miss|partial`), or compute Brier score calibration.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "resolve", "scorecard"], "description": "Ledger action" },
                    "domain": { "type": "string" },
                    "prediction": { "type": "string" },
                    "confidence": { "type": "number", "description": "Confidence percent (0..100)" },
                    "kill_criterion": { "type": "string", "default": "" },
                    "review_date": { "type": "string", "description": "ISO YYYY-MM-DD review trigger" },
                    "id": { "type": "string", "description": "Bet ID for resolve (e.g. BET-001)" },
                    "outcome": { "type": "string", "enum": ["hit", "miss", "partial"] },
                    "notes": { "type": "string", "default": "" }
                },
                "required": ["action"]
            }
        },
        {
            "name": "bg_check_privacy",
            "description": "Scan Markdown docs against keep-out.txt privacy blocklist and optionally verify verbatim quotes + dropped-negation ellipses against raw/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "quotes": { "type": "boolean", "default": false, "description": "Also check quoted spans against raw/ sources for dropped negations" }
                }
            }
        }
    ])
}

fn ok_text(id: Value, text: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{ "type": "text", "text": text }]
        }
    })
}

fn err_tool(id: Value, msg: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "isError": true,
            "content": [{ "type": "text", "text": msg }]
        }
    })
}

fn s_arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// Handle a single JSON-RPC 2.0 request `Value`; returns `None` for notifications with no id.
pub fn handle_jsonrpc_value(cfg: &Config, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

    if method.starts_with("notifications/") && id.is_none() {
        return None;
    }

    let id_val = id.unwrap_or(Value::Null);
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let resp = match method {
        "initialize" => {
            let proto = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2024-11-05");
            json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "result": {
                    "protocolVersion": proto,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": "braingraph",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id_val, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "result": { "tools": tool_definitions() }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            dispatch_tool_call(cfg, id_val, name, &args)
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "error": { "code": -32601, "message": format!("Method not found: {}", method) }
        }),
    };
    Some(resp)
}

fn dispatch_tool_call(cfg: &Config, id: Value, name: &str, args: &Value) -> Value {
    let today = Local::now().date_naive();
    match name {
        "bg_search" => {
            let query = s_arg(args, "query");
            let kind = match s_arg(args, "kind") {
                "doc" => Some("doc"),
                "code" => Some("code"),
                _ => None,
            };
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(10)
                .clamp(1, 50) as usize;
            match fts_bm25_search(&cfg.cache_db_path(), query, limit, kind) {
                Ok(hits) => ok_text(id, serde_json::to_string_pretty(&hits).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_recall" => {
            let query = s_arg(args, "query");
            let top_k = args
                .get("top_k")
                .and_then(|v| v.as_u64())
                .unwrap_or(8)
                .clamp(1, 25) as usize;
            let caps = args
                .get("include_capsules")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let diverse = args
                .get("diverse")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let lens = args.get("lens").and_then(|v| v.as_str()).unwrap_or("all");
            match cmd_recall_with_lens(cfg, query, top_k, caps, true, diverse, lens) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_context" => {
            let query = s_arg(args, "query");
            let top_k = args
                .get("top_k")
                .and_then(|v| v.as_u64())
                .unwrap_or(8)
                .clamp(1, 25) as usize;
            let lens = args.get("lens").and_then(|v| v.as_str()).unwrap_or("all");
            match cmd_context_with_lens(cfg, query, top_k, lens) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_explain" => {
            let target = s_arg(args, "target");
            match cmd_explain(&cfg.graph_json_path(), target) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_path" => {
            let source = s_arg(args, "source");
            let target = s_arg(args, "target");
            match cmd_path(&cfg.graph_json_path(), source, target) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_write_gate" => {
            let topic = s_arg(args, "topic");
            let summary = s_arg(args, "proposed_summary");
            match cmd_write_gate(cfg, topic, summary) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_record_trace" => {
            match cmd_trace_add(
                cfg,
                s_arg(args, "domain"),
                s_arg(args, "ideal_claim"),
                s_arg(args, "contradicting_fact"),
                s_arg(args, "compromise_shipped"),
                s_arg(args, "reeval_trigger"),
                s_arg(args, "sources"),
            ) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_health" => {
            let audit = cmd_audit(cfg, today, false, None);
            ok_text(id, serde_json::to_string_pretty(&audit).unwrap_or_default())
        }
        "bg_refresh" => {
            let inc_code = args
                .get("include_code")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match run_refresh(cfg, false, inc_code, today) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e.to_string()),
            }
        }
        "bg_remember" => {
            let fact = s_arg(args, "fact");
            let topic = args.get("topic").and_then(|v| v.as_str());
            let tags: Vec<String> = args
                .get("tags")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            match cmd_remember(cfg, fact, topic, &tags, today) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_forget" => {
            let target = s_arg(args, "target");
            let reason = s_arg(args, "reason");
            let superseded_by = args.get("superseded_by").and_then(|v| v.as_str());
            match cmd_forget(cfg, target, reason, superseded_by, today) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_sync_tickets" => {
            let provider = s_arg(args, "provider");
            let file_path = args
                .get("file")
                .and_then(|v| v.as_str())
                .map(std::path::Path::new);
            let payload_json = args.get("payload_json").and_then(|v| v.as_str());
            let jql = args.get("jql").and_then(|v| v.as_str());
            let repo = args.get("repo").and_then(|v| v.as_str());
            let prefix = args.get("prefix").and_then(|v| v.as_str()).unwrap_or("GH");
            let do_refresh = args
                .get("refresh")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match cmd_sync_tickets(
                cfg,
                &SyncRequest {
                    provider,
                    file_path,
                    payload_json,
                    jql,
                    repo,
                    prefix,
                    auto_refresh: do_refresh,
                },
                today,
            ) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_diagnose" => {
            let flt = args.get("filter").and_then(|v| v.as_str());
            let high_only = args
                .get("high_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let inc_acc = args
                .get("include_accepted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            match cmd_diagnose(cfg, flt, high_only, inc_acc) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_check_pr" => {
            let base = args
                .get("base")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("main");
            match cmd_check_pr(cfg, base) {
                Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                Err(e) => err_tool(id, e),
            }
        }
        "bg_bet" => {
            let action = s_arg(args, "action").to_lowercase();
            match action.as_str() {
                "add" => {
                    let conf = args
                        .get("confidence")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(-1.0);
                    match cmd_bet_add(
                        cfg,
                        s_arg(args, "domain"),
                        s_arg(args, "prediction"),
                        conf,
                        s_arg(args, "kill_criterion"),
                        s_arg(args, "review_date"),
                        today,
                    ) {
                        Ok(res) => {
                            ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default())
                        }
                        Err(e) => err_tool(id, e),
                    }
                }
                "resolve" => match cmd_bet_resolve(
                    cfg,
                    s_arg(args, "id"),
                    s_arg(args, "outcome"),
                    s_arg(args, "notes"),
                    today,
                ) {
                    Ok(res) => ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default()),
                    Err(e) => err_tool(id, e),
                },
                "scorecard" => {
                    let sc = cmd_bet_scorecard(cfg, today);
                    ok_text(id, serde_json::to_string_pretty(&sc).unwrap_or_default())
                }
                _ => err_tool(
                    id,
                    format!(
                        "Unknown bg_bet action `{}` (expected add|resolve|scorecard)",
                        action
                    ),
                ),
            }
        }
        "bg_check_privacy" => {
            let quotes = args
                .get("quotes")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let res = cmd_check_privacy(cfg, None, quotes, None);
            ok_text(id, serde_json::to_string_pretty(&res).unwrap_or_default())
        }
        _ => err_tool(id, format!("Unknown tool: {}", name)),
    }
}

/// Run blocking newline-delimited JSON-RPC stdio MCP server loop.
pub fn serve_stdio(cfg: &Config) -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line_res in stdin.lock().lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => {
                if let Some(resp) = handle_jsonrpc_value(cfg, &req) {
                    serde_json::to_writer(&mut out, &resp)?;
                    out.write_all(b"\n")?;
                    out.flush()?;
                }
            }
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                });
                serde_json::to_writer(&mut out, &err)?;
                out.write_all(b"\n")?;
                out.flush()?;
            }
        }
    }
    Ok(())
}
