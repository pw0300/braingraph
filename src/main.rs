use braingraph::audit::cmd_audit;
use braingraph::config::{cmd_init, Config};
use braingraph::eval::cmd_eval;
use braingraph::lint::run_lint;
use braingraph::mcp::serve_stdio;
use braingraph::run_refresh;
use braingraph::search::{cmd_recall, fts_bm25_search};
use braingraph::topology::{cmd_context, cmd_explain, cmd_path, cmd_render_html};
use braingraph::traces::{cmd_trace_add, cmd_write_gate};
use chrono::Local;
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process;

#[derive(Parser)]
#[command(
    name = "braingraph",
    version,
    about = "Local-first unified Docs+Code knowledge graph, supersession-aware PPR memory engine, and MCP server"
)]
struct Cli {
    /// Repository root directory (defaults to current working directory)
    #[arg(long, global = true)]
    root: Option<PathBuf>,

    /// Optional QMD sqlite-vec database override for semantic kNN enrichment
    #[arg(long, global = true)]
    qmd_db: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Initialize braingraph.toml and starter decision-traces.md in the target repo
    Init {
        #[arg(long)]
        force: bool,
    },
    /// Scan docs + code, update FTS5 search index, compile graph.json, contradictions, capsules, and graph.html
    Refresh {
        #[arg(long)]
        skip_capsules: bool,
        #[arg(long)]
        no_code: bool,
        #[arg(long)]
        json: bool,
    },
    /// Full-text BM25 search via embedded SQLite FTS5
    Search {
        query: String,
        #[arg(long, default_value = "all")]
        kind: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Supersession-aware HippoRAG PPR recall over graph.json
    Recall {
        query: String,
        #[arg(long, default_value_t = 8)]
        top_k: usize,
        #[arg(long)]
        no_capsules: bool,
        #[arg(long)]
        diverse: bool,
        #[arg(long)]
        json: bool,
    },
    /// Assemble unified docs + code + capsules + decision-trace context pack
    Context {
        query: String,
        #[arg(long, default_value_t = 8)]
        top_k: usize,
        #[arg(long)]
        json: bool,
    },
    /// Explain a doc or code node (metadata, community, symbols, edges grouped by confidence)
    Explain {
        target: String,
        #[arg(long)]
        json: bool,
    },
    /// Find shortest confidence-weighted path connecting two nodes
    Path {
        from: String,
        to: String,
        #[arg(long)]
        json: bool,
    },
    /// Manage Ideal-vs-Compromise Decision Traces
    Trace {
        #[command(subcommand)]
        sub: TraceCmd,
    },
    /// Pre-write duplicate / consolidation check (ADD | UPDATE | NOOP)
    WriteGate {
        topic: String,
        #[arg(long, default_value = "")]
        summary: String,
        #[arg(long)]
        json: bool,
    },
    /// Structural hygiene check (broken [[links]] / relative .md links + optional L1 budget)
    Lint {
        #[arg(long)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
    /// Repository health, orphans, bloat, and duplicate stem audit
    Audit {
        #[arg(long)]
        binaries: bool,
        #[arg(long)]
        json: bool,
    },
    /// Render standalone interactive network graph -> .braingraph/graph.html
    RenderHtml {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run reproducible BM25 vs. BrainGraph PPR benchmark suite
    Eval {
        #[arg(long)]
        suite: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Start built-in stdio MCP (Model Context Protocol) JSON-RPC server
    Mcp,
}

#[derive(Subcommand)]
enum TraceCmd {
    /// Record an Ideal vs. Contradicting Fact vs. Actual Compromise row
    Add {
        #[arg(long)]
        domain: String,
        #[arg(long)]
        ideal: String,
        #[arg(long)]
        fact: String,
        #[arg(long)]
        compromise: String,
        #[arg(long)]
        trigger: String,
        #[arg(long, default_value = "")]
        sources: String,
    },
}

fn die<T: std::fmt::Display>(msg: T) -> ! {
    eprintln!("braingraph error: {}", msg);
    process::exit(1);
}

fn main() {
    let cli = Cli::parse();
    let root = cli
        .root
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let today = Local::now().date_naive();

    if let Command::Init { force } = &cli.cmd {
        let res = cmd_init(&root, *force).unwrap_or_else(|e| die(e));
        println!("{}", serde_json::to_string_pretty(&res).unwrap());
        return;
    }

    let mut cfg = Config::load(&root).unwrap_or_else(|e| die(e));
    if let Some(qdb) = cli.qmd_db {
        cfg.qmd_db = Some(qdb);
    }

    match cli.cmd {
        Command::Init { .. } => unreachable!(),
        Command::Refresh {
            skip_capsules,
            no_code,
            json,
        } => {
            let res = run_refresh(&cfg, skip_capsules, !no_code, today).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "refresh ({:.2}s): nodes={} (docs={}, code={}), communities={}, edges={} (EXTRACTED={}, INFERRED={}, AMBIGUOUS={}), contradictions={}, html_nodes={}",
                    res.elapsed_s,
                    res.build_graph.nodes,
                    res.build_graph.doc_nodes,
                    res.build_graph.code_nodes,
                    res.build_graph.communities,
                    res.build_graph.edges,
                    res.build_graph.confidence_counts.extracted,
                    res.build_graph.confidence_counts.inferred,
                    res.build_graph.confidence_counts.ambiguous,
                    res.contradictions_candidates,
                    res.html_nodes
                );
            }
        }
        Command::Search {
            query,
            kind,
            limit,
            json,
        } => {
            let kfilter = match kind.as_str() {
                "doc" => Some("doc"),
                "code" => Some("code"),
                _ => None,
            };
            let hits = fts_bm25_search(&cfg.cache_db_path(), &query, limit, kfilter)
                .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&hits).unwrap());
            } else {
                for h in &hits {
                    println!("[{:.3}] ({}) {} — {}", h.score, h.kind, h.path, h.title);
                }
            }
        }
        Command::Recall {
            query,
            top_k,
            no_capsules,
            diverse,
            json,
        } => {
            let res = cmd_recall(&cfg, &query, top_k, !no_capsules, true, diverse)
                .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!("=== Recall: '{}' (seeds={}) ===", res.query, res.seed_count);
                for h in &res.hits {
                    println!(
                        "[{:.3}] ({} / {}) {} — {}",
                        h.score, h.kind, h.status, h.path, h.title
                    );
                }
                if !res.decision_traces.is_empty() {
                    println!("Decision traces:");
                    for t in &res.decision_traces {
                        println!("  {}", t);
                    }
                }
            }
        }
        Command::Context { query, top_k, json } => {
            let rep = cmd_context(&cfg, &query, top_k).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!(
                    "=== Context: '{}' (seeds={}) ===",
                    rep.query,
                    rep.seed_nodes.len()
                );
                println!("Docs ({}):", rep.docs.len());
                for d in &rep.docs {
                    println!("  - [{:.3}] {} ({})", d.ppr_score, d.path, d.title);
                }
                println!("Code ({}):", rep.code.len());
                for c in &rep.code {
                    println!(
                        "  - [{:.3}] {} [{}]",
                        c.ppr_score,
                        c.path,
                        c.symbols.join(", ")
                    );
                }
                println!(
                    "Capsules: {} | Decision traces: {}",
                    rep.capsules.len(),
                    rep.decision_traces.len()
                );
            }
        }
        Command::Explain { target, json } => {
            let rep = cmd_explain(&cfg.graph_json_path(), &target).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!("=== {} ({}) ===", rep.title, rep.path);
                println!(
                    "kind={} | category={} | status={} | decay={:.1} | in={} out={} | comm={:?}",
                    rep.kind,
                    rep.category,
                    rep.status,
                    rep.decay_score,
                    rep.inbound,
                    rep.outbound,
                    rep.community_id
                );
                if !rep.symbols.is_empty() {
                    println!("symbols: {}", rep.symbols.join(", "));
                }
                println!("confidence: {:?}", rep.confidence_breakdown);
                for e in rep.edges.iter().take(20) {
                    println!(
                        "  [{}] {:8} {} -> {}",
                        e.confidence, e.direction, e.relation, e.peer
                    );
                }
            }
        }
        Command::Path { from, to, json } => {
            let rep = cmd_path(&cfg.graph_json_path(), &from, &to).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else if !rep.found {
                println!("No path found between {} and {}", rep.from, rep.to);
            } else {
                println!(
                    "Path ({} hops, weakest={}): {} -> {}",
                    rep.total_hops, rep.weakest_confidence, rep.from, rep.to
                );
                for (i, h) in rep.hops.iter().enumerate() {
                    println!(
                        "  {}. {} --[{} / {} ({})]--> {}",
                        i + 1,
                        h.from,
                        h.relation,
                        h.confidence,
                        h.direction,
                        h.to
                    );
                }
            }
        }
        Command::Trace { sub } => match sub {
            TraceCmd::Add {
                domain,
                ideal,
                fact,
                compromise,
                trigger,
                sources,
            } => {
                let res = cmd_trace_add(
                    &cfg,
                    &domain,
                    &ideal,
                    &fact,
                    &compromise,
                    &trigger,
                    &sources,
                )
                .unwrap_or_else(|e| die(e));
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            }
        },
        Command::WriteGate {
            topic,
            summary,
            json,
        } => {
            let res = cmd_write_gate(&cfg, &topic, &summary).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!("{}: {}", res.action, res.reason);
            }
        }
        Command::Lint { verbose, json } => {
            let res = run_lint(&cfg);
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "braingraph lint — {} Markdown pages scanned",
                    res.pages_scanned
                );
                println!("[links] {} broken link(s)", res.broken_links.len());
                if verbose {
                    for (src, tgt) in res.broken_links.iter().take(50) {
                        println!("  {} -> {}", src, tgt);
                    }
                }
                println!(
                    "[memory] {} L1 budget violation(s)",
                    res.l1_violations.len()
                );
                println!(
                    "[supersession] {} cycle(s) in superseded_by chains",
                    res.supersession_cycles.len()
                );
                if verbose {
                    for cyc in &res.supersession_cycles {
                        println!("  cycle: {}", cyc.join(" -> "));
                    }
                }
                println!("TOTAL findings: {}", res.total_findings());
            }
            if res.total_findings() > 0 {
                process::exit(1);
            }
        }
        Command::Audit { binaries, json } => {
            let res = cmd_audit(&cfg, today, binaries, None);
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!("=== BrainGraph Audit ({}) ===", res.date);
                println!(
                    "Docs: {} | Code: {} | Communities: {} | Edges: {}",
                    res.doc_nodes, res.code_nodes, res.communities, res.total_edges
                );
                println!(
                    "Orphans: {} | Stale (<25): {} | Duplicate stems: {} | L1 violations: {}",
                    res.orphan_count,
                    res.stale_candidates_count,
                    res.duplicate_groups_count,
                    res.l1_memory_violations.len()
                );
            }
        }
        Command::RenderHtml { out } => {
            let target = out.unwrap_or_else(|| cfg.graph_html_path());
            let n = cmd_render_html(&cfg.graph_json_path(), &target).unwrap_or_else(|e| die(e));
            println!("rendered {} nodes -> {}", n, target.display());
        }
        Command::Eval { suite, json } => {
            let rep = cmd_eval(&cfg, &suite).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!(
                    "=== Benchmark: {} ({} queries) ===",
                    rep.suite_path, rep.bm25_only.queries
                );
                println!(
                    "bm25_only      | Hit@1={:.3} Hit@3={:.3} Hit@5={:.3} MRR@5={:.3} Traps={}/{} ({:.1}%)",
                    rep.bm25_only.hit1,
                    rep.bm25_only.hit3,
                    rep.bm25_only.hit5,
                    rep.bm25_only.mrr5,
                    rep.bm25_only.trap_passed,
                    rep.bm25_only.trap_total,
                    rep.bm25_only.trap_rate * 100.0
                );
                println!(
                    "braingraph_ppr | Hit@1={:.3} Hit@3={:.3} Hit@5={:.3} MRR@5={:.3} Traps={}/{} ({:.1}%)",
                    rep.braingraph_ppr.hit1,
                    rep.braingraph_ppr.hit3,
                    rep.braingraph_ppr.hit5,
                    rep.braingraph_ppr.mrr5,
                    rep.braingraph_ppr.trap_passed,
                    rep.braingraph_ppr.trap_total,
                    rep.braingraph_ppr.trap_rate * 100.0
                );
            }
        }
        Command::Mcp => {
            if let Err(e) = serve_stdio(&cfg) {
                die(e);
            }
        }
    }
}
