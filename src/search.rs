//! Embedded SQLite FTS5 BM25 search + HippoRAG PPR graph-augmented recall + Hebbian telemetry.

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::ppr::{
    apply_lateral_inhibition, lens_multiplier, personalized_pagerank, GraphFileEdge, GraphFileNode,
};
use crate::topology::load_full_graph;
use chrono::Local;
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

static FTS_TERM_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Za-z0-9_]{2,}").unwrap());
static SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9-]+").unwrap());

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub score: f64,
    pub snippet: String,
}

#[derive(Debug, Serialize)]
pub struct RecallHit {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub score: f64,
    pub inbound: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub symbols: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capsule: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CounterEvidence {
    pub kind: String,
    pub title: String,
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct RecallResult {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    pub seed_count: usize,
    pub hits: Vec<RecallHit>,
    pub decision_traces: Vec<String>,
    pub active_gaps: Vec<crate::diagnose::DiagnosticGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counter_evidence: Vec<CounterEvidence>,
}

pub fn sanitize_fts_query(query: &str) -> String {
    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    for m in FTS_TERM_RE.find_iter(query) {
        let low = m.as_str().to_lowercase();
        if matches!(low.as_str(), "and" | "or" | "not" | "near") {
            continue;
        }
        if seen.insert(low.clone()) {
            terms.push(format!("\"{}\"*", low));
        }
    }
    terms.join(" OR ")
}

/// Pure SQLite FTS5 BM25 search over indexed docs and code files.
pub fn fts_bm25_search(
    cache_db: &Path,
    query: &str,
    limit: usize,
    kind_filter: Option<&str>,
) -> Result<Vec<SearchHit>, String> {
    if !cache_db.is_file() {
        return Err(format!(
            "search index not found at {}; run `braingraph refresh` first",
            cache_db.display()
        ));
    }
    let fts_q = sanitize_fts_query(query);
    if fts_q.is_empty() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(
        cache_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("failed to open {}: {}", cache_db.display(), e))?;

    let sql = match kind_filter {
        Some(k) if k == "doc" || k == "code" => {
            "SELECT path, kind, title, -bm25(docs_fts, 4.0, 2.5, 1.0) AS rel,
                    snippet(docs_fts, 4, '[', ']', '...', 18)
             FROM docs_fts
             WHERE docs_fts MATCH ?1 AND kind = ?2
             ORDER BY rel DESC
             LIMIT ?3"
        }
        _ => {
            "SELECT path, kind, title, -bm25(docs_fts, 4.0, 2.5, 1.0) AS rel,
                    snippet(docs_fts, 4, '[', ']', '...', 18)
             FROM docs_fts
             WHERE docs_fts MATCH ?1
             ORDER BY rel DESC
             LIMIT ?2"
        }
    };

    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| format!("FTS5 query error: {}", e))?;
    let mut hits = Vec::new();
    match kind_filter {
        Some(k) if k == "doc" || k == "code" => {
            let rows = stmt
                .query_map(params![fts_q, k, limit as i64], |r| {
                    Ok(SearchHit {
                        path: r.get(0)?,
                        kind: r.get(1)?,
                        title: r.get(2)?,
                        score: ((r.get::<_, f64>(3)?.max(0.0)) * 1000.0).round() / 1000.0,
                        snippet: r.get(4)?,
                    })
                })
                .map_err(|e| format!("FTS5 execute error: {}", e))?;
            for row in rows.flatten() {
                hits.push(row);
            }
        }
        _ => {
            let rows = stmt
                .query_map(params![fts_q, limit as i64], |r| {
                    Ok(SearchHit {
                        path: r.get(0)?,
                        kind: r.get(1)?,
                        title: r.get(2)?,
                        score: ((r.get::<_, f64>(3)?.max(0.0)) * 1000.0).round() / 1000.0,
                        snippet: r.get(4)?,
                    })
                })
                .map_err(|e| format!("FTS5 execute error: {}", e))?;
            for row in rows.flatten() {
                hits.push(row);
            }
        }
    }
    Ok(hits)
}

fn find_capsule_snippet(capsules_dir: &Path, rel_path: &str) -> Option<String> {
    if !capsules_dir.is_dir() {
        return None;
    }
    let stem = Path::new(rel_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let slug = SLUG_RE
        .replace_all(&stem, "-")
        .trim_matches('-')
        .chars()
        .take(70)
        .collect::<String>();
    let cand = capsules_dir.join(format!("doc-{}.md", slug));
    if cand.is_file() {
        return fs::read_to_string(cand).ok();
    }
    None
}

fn record_co_retrieval(stats_path: &Path, top_paths: &[String]) {
    let today_iso = Local::now().date_naive().format("%Y-%m-%d").to_string();
    record_co_retrieval_on_date(stats_path, top_paths, &today_iso);
}

pub fn record_co_retrieval_on_date(stats_path: &Path, top_paths: &[String], date_iso: &str) {
    if top_paths.len() < 2 {
        return;
    }
    let mut root: Value = fs::read_to_string(stats_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({ "files": {}, "co_retrieved": [] }));

    if let Some(files_obj) = root.get_mut("files").and_then(|v| v.as_object_mut()) {
        for p in top_paths.iter().take(5) {
            let entry = files_obj
                .entry(p.clone())
                .or_insert_with(|| json!({ "count": 0, "days": [] }));
            let prev = entry.get("count").and_then(|c| c.as_u64()).unwrap_or(0);
            if let Some(obj) = entry.as_object_mut() {
                obj.insert("count".to_string(), json!(prev + 1));
                let days_val = obj.entry("days").or_insert_with(|| json!([]));
                if let Some(arr) = days_val.as_array_mut() {
                    if !arr.iter().any(|d| d.as_str() == Some(date_iso)) {
                        arr.push(json!(date_iso));
                    }
                }
            }
        }
    }

    let top5: Vec<&String> = top_paths.iter().take(5).collect();
    if let Some(arr) = root.get_mut("co_retrieved").and_then(|v| v.as_array_mut()) {
        for i in 0..top5.len() {
            for j in (i + 1)..top5.len() {
                let (a, b) = if top5[i] < top5[j] {
                    (top5[i].as_str(), top5[j].as_str())
                } else {
                    (top5[j].as_str(), top5[i].as_str())
                };
                if let Some(existing) = arr.iter_mut().find(|item| {
                    item.get("a").and_then(|v| v.as_str()) == Some(a)
                        && item.get("b").and_then(|v| v.as_str()) == Some(b)
                }) {
                    let prev = existing.get("count").and_then(|c| c.as_u64()).unwrap_or(0);
                    if let Some(obj) = existing.as_object_mut() {
                        obj.insert("count".to_string(), json!(prev + 1));
                    }
                } else {
                    arr.push(json!({ "a": a, "b": b, "count": 1 }));
                }
            }
        }
    }
    if let Ok(serialized) = serde_json::to_string_pretty(&root) {
        let _ = atomic_write(stats_path, &serialized);
    }
}

/// Anti-Confirmation-Bias Steelman Slot: reserve up to 3 disconfirming items
/// (contradictions, fired triggers, killed/superseded prior bets, or trade-offs).
pub fn collect_counter_evidence(
    cfg: &Config,
    query: &str,
    returned_paths: &[String],
    active_gaps: &[crate::diagnose::DiagnosticGap],
    decision_traces: &[String],
    node_map: &HashMap<String, GraphFileNode>,
    edges: &[GraphFileEdge],
) -> Vec<CounterEvidence> {
    let mut counter_evidence: Vec<CounterEvidence> = Vec::new();
    let mut seen_ce: HashSet<String> = HashSet::new();
    for g in active_gaps {
        if matches!(
            g.kind.as_str(),
            "contradiction" | "prospective_trigger_fired" | "ticket_vs_doc" | "bet_review_due"
        ) && seen_ce.insert(g.id.clone())
        {
            counter_evidence.push(CounterEvidence {
                kind: g.kind.clone(),
                title: g.scope.clone(),
                path: g.files.first().cloned().unwrap_or_default(),
                reason: format!("{} -> {}", g.expected, g.actual),
            });
            if counter_evidence.len() >= 3 {
                return counter_evidence;
            }
        }
    }

    let hit_set: HashSet<&str> = returned_paths.iter().map(String::as_str).collect();
    let hit_cats: HashSet<&str> = returned_paths
        .iter()
        .filter_map(|p| node_map.get(p).map(|n| n.category.as_str()))
        .collect();
    let q_terms: Vec<String> = FTS_TERM_RE
        .find_iter(query)
        .map(|m| m.as_str().to_lowercase())
        .collect();
    for e in edges {
        if e.relation == "supersedes" && hit_set.contains(e.source.as_str()) {
            if let Some(old_n) = node_map.get(&e.target) {
                if seen_ce.insert(old_n.path.clone()) {
                    counter_evidence.push(CounterEvidence {
                        kind: "superseded_alternative".to_string(),
                        title: old_n.title.clone(),
                        path: old_n.path.clone(),
                        reason: format!(
                            "Prior approach `{}` was superseded by `{}`",
                            old_n.path, e.source
                        ),
                    });
                    if counter_evidence.len() >= 3 {
                        return counter_evidence;
                    }
                }
            }
        }
    }
    let mut killed: Vec<&GraphFileNode> = node_map
        .values()
        .filter(|n| {
            matches!(
                n.status.to_lowercase().as_str(),
                "retired" | "killed" | "rejected" | "deprecated"
            ) && (hit_cats.contains(n.category.as_str())
                || q_terms.iter().any(|t| {
                    n.title.to_lowercase().contains(t.as_str())
                        || n.path.to_lowercase().contains(t.as_str())
                }))
        })
        .collect();
    killed.sort_by(|a, b| b.inbound.cmp(&a.inbound).then_with(|| a.path.cmp(&b.path)));
    for kn in killed {
        if seen_ce.insert(kn.path.clone()) {
            counter_evidence.push(CounterEvidence {
                kind: format!("prior_{}", kn.status.to_lowercase()),
                title: kn.title.clone(),
                path: kn.path.clone(),
                reason: format!(
                    "Disconfirming record marked `{}` in related scope",
                    kn.status
                ),
            });
            if counter_evidence.len() >= 3 {
                return counter_evidence;
            }
        }
    }

    for dt in decision_traces {
        if seen_ce.insert(dt.clone()) {
            counter_evidence.push(CounterEvidence {
                kind: "decision_trace_tradeoff".to_string(),
                title: "Shipped Compromise".to_string(),
                path: cfg.traces_rel.clone(),
                reason: dt.clone(),
            });
            if counter_evidence.len() >= 3 {
                break;
            }
        }
    }
    counter_evidence
}

/// FTS5 seed retrieval + HippoRAG PPR with supersession redirection, capsules & traces.
pub fn cmd_recall(
    cfg: &Config,
    query: &str,
    top_k: usize,
    include_capsules: bool,
    log_access: bool,
    diverse: bool,
) -> Result<RecallResult, String> {
    cmd_recall_with_lens(
        cfg,
        query,
        top_k,
        include_capsules,
        log_access,
        diverse,
        "all",
    )
}

/// Encoding-specificity lensed PPR recall (`all | strategy | prd | code | qa`).
pub fn cmd_recall_with_lens(
    cfg: &Config,
    query: &str,
    top_k: usize,
    include_capsules: bool,
    log_access: bool,
    diverse: bool,
    lens: &str,
) -> Result<RecallResult, String> {
    let gf = load_full_graph(&cfg.graph_json_path())?;
    let mut node_map: HashMap<String, GraphFileNode> = HashMap::with_capacity(gf.nodes.len());
    for n in gf.nodes {
        node_map.insert(n.path.clone(), n);
    }

    let bm25_hits = fts_bm25_search(&cfg.cache_db_path(), query, 12, None).unwrap_or_default();
    let max_bm = bm25_hits
        .iter()
        .map(|h| h.score)
        .fold(0.0f64, f64::max)
        .max(1e-6);

    let mut seeds: HashMap<String, f64> = HashMap::new();
    for (idx, h) in bm25_hits.iter().enumerate() {
        if node_map.contains_key(&h.path) {
            let norm = (h.score / max_bm).max(0.15) * (1.0 / (1.0 + idx as f64 * 0.15));
            seeds.insert(h.path.clone(), norm);
        }
    }

    // Fallback lexical title/symbol seed matching when query words match metadata directly
    if seeds.is_empty() {
        let q_terms: Vec<String> = FTS_TERM_RE
            .find_iter(query)
            .map(|m| m.as_str().to_lowercase())
            .collect();
        for (path, node) in &node_map {
            let hay = format!("{} {} {}", path, node.title, node.symbols.join(" ")).to_lowercase();
            let hits = q_terms.iter().filter(|t| hay.contains(t.as_str())).count();
            if hits > 0 {
                seeds.insert(path.clone(), hits as f64 / q_terms.len().max(1) as f64);
            }
        }
    }

    let seed_count = seeds.len();
    let ppr_scores = if seeds.is_empty() {
        HashMap::new()
    } else {
        personalized_pagerank(&node_map, &gf.edges, &seeds, 0.55, 20)
    };

    let mut ranked: Vec<(String, f64)> = ppr_scores
        .into_iter()
        .filter(|(_, sc)| *sc > 0.0)
        .map(|(p, sc)| {
            let m = node_map
                .get(&p)
                .map(|n| lens_multiplier(lens, &n.kind, &p, &n.title))
                .unwrap_or(1.0);
            let adj = (sc * m * 10000.0).round() / 10000.0;
            (p, adj)
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    let ranked = if diverse {
        apply_lateral_inhibition(ranked, &gf.edges, top_k, 0.25)
    } else {
        ranked.truncate(top_k);
        ranked
    };

    let top_paths: Vec<String> = ranked.iter().map(|(p, _)| p.clone()).collect();
    if log_access && top_paths.len() >= 2 {
        record_co_retrieval(&cfg.access_stats_path(), &top_paths);
    }

    let caps_dir = cfg.capsules_dir();
    let hits: Vec<RecallHit> = ranked
        .into_iter()
        .map(|(path, score)| {
            let n = &node_map[&path];
            let capsule = if include_capsules {
                find_capsule_snippet(&caps_dir, &path)
            } else {
                None
            };
            RecallHit {
                path,
                kind: n.kind.clone(),
                title: n.title.clone(),
                status: n.status.clone(),
                score,
                inbound: n.inbound,
                symbols: n.symbols.iter().take(10).cloned().collect(),
                capsule,
            }
        })
        .collect();

    let mut decision_traces = Vec::new();
    if cfg.traces_file.is_file() {
        if let Ok(txt) = fs::read_to_string(&cfg.traces_file) {
            let q_terms: Vec<String> = FTS_TERM_RE
                .find_iter(query)
                .map(|m| m.as_str().to_lowercase())
                .collect();
            for line in txt.lines() {
                if line.starts_with('|')
                    && !line.contains("| Domain |")
                    && !line.starts_with("|---")
                {
                    let low = line.to_lowercase();
                    if q_terms.iter().any(|t| low.contains(t.as_str())) {
                        decision_traces.push(line.to_string());
                        if decision_traces.len() >= 4 {
                            break;
                        }
                    }
                }
            }
        }
    }

    let returned_paths: Vec<String> = hits.iter().map(|h| h.path.clone()).collect();
    let active_gaps = crate::diagnose::load_active_gaps_for_paths(cfg, &returned_paths, 8);
    let counter_evidence = collect_counter_evidence(
        cfg,
        query,
        &returned_paths,
        &active_gaps,
        &decision_traces,
        &node_map,
        &gf.edges,
    );

    let norm_lens = lens.trim().to_lowercase();
    let lens_field = if norm_lens.is_empty() || norm_lens == "all" {
        None
    } else {
        Some(norm_lens)
    };

    Ok(RecallResult {
        query: query.to_string(),
        lens: lens_field,
        seed_count,
        hits,
        decision_traces,
        active_gaps,
        counter_evidence,
    })
}
