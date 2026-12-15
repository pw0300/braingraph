use braingraph::audit::cmd_audit;
use braingraph::bets::{cmd_bet_add, cmd_bet_resolve, cmd_bet_scorecard};
use braingraph::config::{cmd_init_with_profile, Config};
use braingraph::diagnose::{cmd_check_pr, cmd_diagnose};
use braingraph::eval::cmd_eval;
use braingraph::lint::run_lint;
use braingraph::mcp::serve_stdio;
use braingraph::memory_ops::{cmd_forget, cmd_remember};
use braingraph::privacy::cmd_check_privacy;
use braingraph::run_refresh;
use braingraph::search::{cmd_recall_with_lens, fts_bm25_search};
use braingraph::setup::cmd_setup;
use braingraph::tickets::{cmd_sync_tickets, SyncRequest};
use braingraph::topology::{cmd_context_with_lens, cmd_explain, cmd_path, cmd_render_html};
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
    /// Initialize braingraph.toml, starter decision-traces.md, and external-consumers.md
    Init {
        #[arg(long)]
        force: bool,
        /// Domain profile: product | legal | finance | clinical | consulting | research | sales
        #[arg(long, default_value = "product")]
        profile: String,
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
        #[arg(long, default_value = "all")]
        lens: String,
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
        #[arg(long, default_value = "all")]
        lens: String,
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
    /// Save an atomic Markdown memory note + immediately upsert SQLite FTS5
    Remember {
        fact: String,
        #[arg(long)]
        topic: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Retire or supersede a memory/doc non-destructively and update graph.json
    Forget {
        target: String,
        #[arg(long, default_value = "")]
        reason: String,
        #[arg(long)]
        superseded_by: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Generate or merge MCP config for Claude Code, Cursor, VS Code, or stdout
    Setup {
        #[arg(default_value = "print")]
        client: String,
        #[arg(long)]
        write: bool,
        #[arg(long)]
        global_bin: bool,
        #[arg(long)]
        json: bool,
    },
    /// Watch docs + code directories and auto-refresh when files change
    Watch {
        #[arg(long, default_value_t = 3)]
        interval: u64,
        #[arg(long)]
        once: bool,
        #[arg(long)]
        skip_capsules: bool,
        #[arg(long)]
        no_code: bool,
    },
    /// Sync external issue tracker tickets (Jira, Linear, GitHub, Generic JSON) into Markdown sources
    Sync {
        /// Tracker provider: jira | linear | github | generic
        provider: String,
        /// Offline JSON file (Jira REST/ADF, Linear GraphQL, `gh issue list --json`, or Generic JSON)
        #[arg(long)]
        file: Option<PathBuf>,
        /// Optional JQL filter when polling live Jira API
        #[arg(long)]
        jql: Option<String>,
        /// Optional `owner/repo` slug for live GitHub Issues fetch
        #[arg(long)]
        repo: Option<String>,
        /// Ticket ID prefix for GitHub issues (default: GH -> GH-42)
        #[arg(long, default_value = "GH")]
        prefix: String,
        /// Skip full graph refresh after writing `.braingraph/sources/<provider>/*.md`
        #[arg(long)]
        no_refresh: bool,
        #[arg(long)]
        json: bool,
    },
    /// Closed-loop Expected -> Actual -> Gap -> Fix diagnostics report
    Diagnose {
        #[arg(long)]
        filter: Option<String>,
        #[arg(long)]
        high_only: bool,
        #[arg(long)]
        include_accepted: bool,
        #[arg(long)]
        json: bool,
    },
    /// Git-diff scoped PR gate: surfaces open gaps touching changed files or their 1-hop links
    CheckPr {
        #[arg(long, default_value = "main")]
        base: String,
        #[arg(long)]
        fail_on_high: bool,
        #[arg(long)]
        json: bool,
    },
    /// Immutable Hindsight Calibration Ledger (`prediction-ledger.md`) + Brier scorecard
    Bet {
        #[command(subcommand)]
        sub: BetCmd,
    },
    /// Privacy blocklist (`keep-out.txt`) and `--quotes` verbatim / dropped-negation guard
    CheckPrivacy {
        #[arg(long)]
        quotes: bool,
        #[arg(long)]
        keep_out: Option<PathBuf>,
        #[arg(long)]
        sources_dir: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum BetCmd {
    /// Log an immutable ex-ante prediction (`BET-NNN`) into prediction-ledger.md
    Add {
        #[arg(long)]
        domain: String,
        #[arg(long)]
        prediction: String,
        #[arg(long)]
        confidence: f64,
        #[arg(long, default_value = "")]
        kill_criterion: String,
        #[arg(long)]
        review_date: String,
        #[arg(long)]
        json: bool,
    },
    /// Append outcome (`hit | miss | partial`) to an open bet without altering the prediction
    Resolve {
        #[arg(long)]
        id: String,
        #[arg(long)]
        outcome: String,
        #[arg(long, default_value = "")]
        notes: String,
        #[arg(long)]
        json: bool,
    },
    /// Print calibration scorecard and Brier score across resolved bets
    Scorecard {
        #[arg(long)]
        json: bool,
    },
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

fn watch_fingerprint(cfg: &Config) -> (usize, u64) {
    let mut count = 0usize;
    let mut max_mtime = 0u64;
    let out_canon = cfg.output_dir.clone();
    let code_exts = ["py", "rs", "ts", "tsx", "js", "jsx", "go", "ps1", "sh"];
    for dir in cfg.docs_dirs.iter().chain(cfg.code_dirs.iter()) {
        if !dir.is_dir() {
            continue;
        }
        for e in walkdir::WalkDir::new(dir)
            .into_iter()
            .filter_entry(|d| {
                d.depth() == 0
                    || !d.file_type().is_dir()
                    || (d.path() != out_canon
                        && !cfg
                            .exclude_dirs
                            .contains(d.file_name().to_string_lossy().as_ref()))
            })
            .flatten()
        {
            if !e.file_type().is_file() {
                continue;
            }
            let ext = e
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_lowercase)
                .unwrap_or_default();
            if ext != "md" && !code_exts.contains(&ext.as_str()) {
                continue;
            }
            count += 1;
            if let Ok(meta) = e.metadata() {
                if let Ok(mt) = meta.modified() {
                    if let Ok(secs) = mt.duration_since(std::time::UNIX_EPOCH) {
                        max_mtime = max_mtime.max(secs.as_secs());
                    }
                }
            }
        }
    }
    let src_dir = cfg.sources_dir();
    if src_dir.is_dir() {
        for e in walkdir::WalkDir::new(&src_dir)
            .into_iter()
            .filter_entry(|d| {
                d.depth() == 0
                    || !d.file_type().is_dir()
                    || !d.file_name().to_string_lossy().starts_with('.')
            })
            .flatten()
        {
            if e.file_type().is_file()
                && e.path().extension().and_then(|s| s.to_str()) == Some("md")
            {
                count += 1;
                if let Ok(meta) = e.metadata() {
                    if let Ok(mt) = meta.modified() {
                        if let Ok(secs) = mt.duration_since(std::time::UNIX_EPOCH) {
                            max_mtime = max_mtime.max(secs.as_secs());
                        }
                    }
                }
            }
        }
    }
    (count, max_mtime)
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

    if let Command::Init { force, profile } = &cli.cmd {
        let res = cmd_init_with_profile(&root, *force, profile).unwrap_or_else(|e| die(e));
        println!("{}", serde_json::to_string_pretty(&res).unwrap());
        return;
    }
    if let Command::Setup {
        client,
        write,
        global_bin,
        json,
    } = &cli.cmd
    {
        let res = cmd_setup(&root, client, *write, *global_bin).unwrap_or_else(|e| die(e));
        if *json || !res.written {
            println!("{}", serde_json::to_string_pretty(&res).unwrap());
        } else {
            println!(
                "configured `{}` MCP entry -> {}",
                res.client,
                res.target_file.as_deref().unwrap_or("")
            );
        }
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
                    "refresh ({:.2}s): nodes={} (docs={}, tickets={}, code={}), communities={}, edges={} (EXTRACTED={}, INFERRED={}, AMBIGUOUS={}), bridges={}, h1_holes={}, ticket_drift={}, contradictions={}, open_gaps={} (HIGH={}), accepted={}, html_nodes={}",
                    res.elapsed_s,
                    res.build_graph.nodes,
                    res.build_graph.doc_nodes,
                    res.build_graph.ticket_nodes,
                    res.build_graph.code_nodes,
                    res.build_graph.communities,
                    res.build_graph.edges,
                    res.build_graph.confidence_counts.extracted,
                    res.build_graph.confidence_counts.inferred,
                    res.build_graph.confidence_counts.ambiguous,
                    res.build_graph.bottleneck_bridges,
                    res.build_graph.h1_holes,
                    res.build_graph.ticket_drift_holes,
                    res.contradictions_candidates,
                    res.open_gaps,
                    res.high_gaps,
                    res.accepted_compromises,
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
            lens,
            no_capsules,
            diverse,
            json,
        } => {
            let res = cmd_recall_with_lens(&cfg, &query, top_k, !no_capsules, true, diverse, &lens)
                .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "=== Recall: '{}' (lens={}, seeds={}) ===",
                    res.query,
                    res.lens.as_deref().unwrap_or("all"),
                    res.seed_count
                );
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
                if !res.counter_evidence.is_empty() {
                    println!("Counter-Evidence (Anti-Confirmation-Bias):");
                    for ce in &res.counter_evidence {
                        println!(
                            "  - [{}] {} ({}) — {}",
                            ce.kind, ce.title, ce.path, ce.reason
                        );
                    }
                }
            }
        }
        Command::Context {
            query,
            top_k,
            lens,
            json,
        } => {
            let rep = cmd_context_with_lens(&cfg, &query, top_k, &lens).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!(
                    "=== Context: '{}' (lens={}, seeds={}) ===",
                    rep.query,
                    rep.lens.as_deref().unwrap_or("all"),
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
                    "Capsules: {} | Decision traces: {} | Counter-evidence: {}",
                    rep.capsules.len(),
                    rep.decision_traces.len(),
                    rep.counter_evidence.len()
                );
                if !rep.counter_evidence.is_empty() {
                    println!("Counter-Evidence (Anti-Confirmation-Bias):");
                    for ce in &rep.counter_evidence {
                        println!(
                            "  - [{}] {} ({}) — {}",
                            ce.kind, ce.title, ce.path, ce.reason
                        );
                    }
                }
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
                println!(
                    "=== BrainGraph Audit ({}, profile={}) ===",
                    res.date, res.profile
                );
                println!(
                    "Docs: {} | Code: {} | Communities: {} | Edges: {}",
                    res.doc_nodes, res.code_nodes, res.communities, res.total_edges
                );
                println!(
                    "Orphans: {} | Stale (<25): {} | Duplicate stems: {} | L1 violations: {} | Parroting: {} | Zombie domains: {}",
                    res.orphan_count,
                    res.stale_candidates_count,
                    res.duplicate_groups_count,
                    res.l1_memory_violations.len(),
                    res.availability_parroting.len(),
                    res.sunk_cost_zombies.len()
                );
                for p in &res.availability_parroting {
                    println!(
                        "  [Availability Bias] `{}` cited in {} planning docs: {}",
                        p.incident_path,
                        p.cited_in.len(),
                        p.cited_in.join(", ")
                    );
                }
                for z in &res.sunk_cost_zombies {
                    println!("  [Sunk-Cost Zombie] {} — {}", z.domain, z.reason);
                }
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
        Command::Remember {
            fact,
            topic,
            tags,
            json,
        } => {
            let res = cmd_remember(&cfg, &fact, topic.as_deref(), &tags, today)
                .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "{}: {} (fts_updated={})",
                    res.status, res.path, res.fts_updated
                );
            }
        }
        Command::Forget {
            target,
            reason,
            superseded_by,
            json,
        } => {
            let res = cmd_forget(&cfg, &target, &reason, superseded_by.as_deref(), today)
                .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "{}: {} -> status={} (graph_updated={})",
                    res.status, res.path, res.new_status, res.graph_updated
                );
            }
        }
        Command::Setup { .. } => unreachable!(),
        Command::Watch {
            interval,
            once,
            skip_capsules,
            no_code,
        } => {
            let mut last_fp = watch_fingerprint(&cfg);
            let res = run_refresh(&cfg, skip_capsules, !no_code, today).unwrap_or_else(|e| die(e));
            println!(
                "watch refreshed in {:.2}s (nodes={}, edges={}, bridges={}, h1_holes={})",
                res.elapsed_s,
                res.build_graph.nodes,
                res.build_graph.edges,
                res.build_graph.bottleneck_bridges,
                res.build_graph.h1_holes
            );
            if once {
                return;
            }
            let sleep_dur = std::time::Duration::from_secs(interval.max(1));
            loop {
                std::thread::sleep(sleep_dur);
                let fp = watch_fingerprint(&cfg);
                if fp != last_fp {
                    last_fp = fp;
                    let cur_day = Local::now().date_naive();
                    match run_refresh(&cfg, skip_capsules, !no_code, cur_day) {
                        Ok(r) => println!(
                            "watch refreshed in {:.2}s (nodes={}, edges={})",
                            r.elapsed_s, r.build_graph.nodes, r.build_graph.edges
                        ),
                        Err(e) => eprintln!("watch refresh error: {}", e),
                    }
                }
            }
        }
        Command::Sync {
            provider,
            file,
            jql,
            repo,
            prefix,
            no_refresh,
            json,
        } => {
            let res = cmd_sync_tickets(
                &cfg,
                &SyncRequest {
                    provider: &provider,
                    file_path: file.as_deref(),
                    payload_json: None,
                    jql: jql.as_deref(),
                    repo: repo.as_deref(),
                    prefix: &prefix,
                    auto_refresh: !no_refresh,
                },
                today,
            )
            .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "synced {} {} ticket(s) (created={}, updated={}, retired_or_superseded={}, refreshed={}) -> {}",
                    res.synced,
                    res.provider,
                    res.created,
                    res.updated,
                    res.retired_or_superseded,
                    res.refreshed,
                    res.output_dir
                );
            }
        }
        Command::Diagnose {
            filter,
            high_only,
            include_accepted,
            json,
        } => {
            let rep = cmd_diagnose(&cfg, filter.as_deref(), high_only, include_accepted)
                .unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!(
                    "=== Diagnosis: open={} (HIGH={}), accepted_compromises={} ===",
                    rep.total_open, rep.high_open, rep.accepted_compromises
                );
                for g in rep.gaps.iter().take(30) {
                    println!(
                        "- [{} | {} | {}] {} -> Actual: {} | Fix: {}",
                        g.severity, g.kind, g.status, g.expected, g.actual, g.fix
                    );
                }
            }
        }
        Command::CheckPr {
            base,
            fail_on_high,
            json,
        } => {
            let rep = cmd_check_pr(&cfg, &base).unwrap_or_else(|e| die(e));
            if json {
                println!("{}", serde_json::to_string_pretty(&rep).unwrap());
            } else {
                println!(
                    "=== check-pr (base={}, changed={}, open_gaps={}, external_consumers={}, high={}, passed={}) ===",
                    rep.base,
                    rep.changed_files.len(),
                    rep.affected_open_gaps.len(),
                    rep.affected_external_consumers.len(),
                    rep.high_count,
                    rep.passed
                );
                for g in &rep.affected_open_gaps {
                    println!("- [{} | {}] {} | Fix: {}", g.severity, g.kind, g.gap, g.fix);
                }
                for ec in &rep.affected_external_consumers {
                    println!(
                        "- [EXTERNAL | {}] {} ({}) <- `{}` | Impact: {}",
                        ec.kind, ec.consumer, ec.location, ec.target_prefix, ec.impact
                    );
                }
            }
            if fail_on_high && !rep.passed {
                process::exit(2);
            }
        }
        Command::Bet { sub } => match sub {
            BetCmd::Add {
                domain,
                prediction,
                confidence,
                kill_criterion,
                review_date,
                json,
            } => {
                let b = cmd_bet_add(
                    &cfg,
                    &domain,
                    &prediction,
                    confidence,
                    &kill_criterion,
                    &review_date,
                    today,
                )
                .unwrap_or_else(|e| die(e));
                if json {
                    println!("{}", serde_json::to_string_pretty(&b).unwrap());
                } else {
                    println!(
                        "logged {} ({}, {:.0}%, review={}) -> {}",
                        b.id, b.domain, b.confidence, b.review_date, b.prediction
                    );
                }
            }
            BetCmd::Resolve {
                id,
                outcome,
                notes,
                json,
            } => {
                let b =
                    cmd_bet_resolve(&cfg, &id, &outcome, &notes, today).unwrap_or_else(|e| die(e));
                if json {
                    println!("{}", serde_json::to_string_pretty(&b).unwrap());
                } else {
                    println!(
                        "resolved {} -> {} ({}) | original prediction ({:.0}%): {}",
                        b.id, b.outcome, b.actual_date, b.confidence, b.prediction
                    );
                }
            }
            BetCmd::Scorecard { json } => {
                let sc = cmd_bet_scorecard(&cfg, today);
                if json {
                    println!("{}", serde_json::to_string_pretty(&sc).unwrap());
                } else {
                    println!("=== Calibration Scorecard ({}) ===", sc.ledger_path);
                    println!(
                        "Total: {} | Open: {} | Resolved: {} (hits={}, partial={}, miss={}) | Hit Rate: {:.1}% | Brier Score: {}",
                        sc.total_bets,
                        sc.open_bets,
                        sc.resolved_bets,
                        sc.hits,
                        sc.partials,
                        sc.misses,
                        sc.hit_rate * 100.0,
                        sc.brier_score
                            .map(|b| format!("{:.4}", b))
                            .unwrap_or_else(|| "n/a".to_string())
                    );
                    for bk in &sc.calibration_buckets {
                        println!(
                            "  Bucket {:8} | n={} | avg_conf={:.1}% | actual_hit={:.1}%",
                            bk.label, bk.count, bk.avg_confidence, bk.actual_hit_rate
                        );
                    }
                    for od in &sc.overdue_bets {
                        println!(
                            "  [OVERDUE] {} (due {}, {:.0}%) — {}",
                            od.id, od.review_date, od.confidence, od.prediction
                        );
                    }
                }
            }
        },
        Command::CheckPrivacy {
            quotes,
            keep_out,
            sources_dir,
            json,
        } => {
            let res = cmd_check_privacy(&cfg, keep_out.as_deref(), quotes, sources_dir.as_deref());
            if json {
                println!("{}", serde_json::to_string_pretty(&res).unwrap());
            } else {
                println!(
                    "=== check-privacy (files={}, blocked_terms={}, quotes={}, passed={}) ===",
                    res.files_scanned, res.blocked_terms_loaded, res.quotes_checked, res.passed
                );
                for f in &res.findings {
                    println!("- [{}:{}] [{}] {}", f.file, f.line, f.kind, f.detail);
                }
            }
            if !res.passed {
                process::exit(1);
            }
        }
    }
}
