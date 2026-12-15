//! HippoRAG Personalized PageRank with supersession mass redirection, decay weighting,
//! and balanced doc/code scoring.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct GraphFileNode {
    pub path: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default = "default_universe")]
    pub universe: String,
    #[serde(default)]
    pub open_loops: usize,
    #[serde(default)]
    pub date: String,
    #[serde(default = "default_decay")]
    pub decay_score: f64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub inbound: usize,
    #[serde(default)]
    pub outbound: usize,
    #[serde(default)]
    pub symbols: Vec<String>,
}

fn default_kind() -> String {
    "doc".to_string()
}
fn default_status() -> String {
    "active".to_string()
}
fn default_universe() -> String {
    "live".to_string()
}
fn default_decay() -> f64 {
    50.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct GraphFileEdge {
    pub source: String,
    pub target: String,
    #[serde(default = "default_rel")]
    pub relation: String,
    #[serde(default = "default_conf")]
    pub confidence: String,
    pub weight: Option<f64>,
    #[serde(default)]
    pub curvature: Option<i64>,
}

fn default_rel() -> String {
    "links_to".to_string()
}
fn default_conf() -> String {
    "EXTRACTED".to_string()
}

#[derive(Debug, Deserialize)]
struct GraphFile {
    nodes: Vec<GraphFileNode>,
    edges: Vec<GraphFileEdge>,
}

#[derive(Debug, Serialize)]
pub struct PprHit {
    pub path: String,
    pub kind: String,
    pub score: f64,
    pub title: String,
    pub status: String,
    pub decay_score: f64,
    pub inbound: usize,
}

pub fn personalized_pagerank(
    nodes: &HashMap<String, GraphFileNode>,
    edges: &[GraphFileEdge],
    seeds: &HashMap<String, f64>,
    alpha: f64,
    steps: usize,
) -> HashMap<String, f64> {
    if nodes.is_empty() || seeds.is_empty() {
        return HashMap::new();
    }
    let mut valid_seeds: HashMap<String, f64> = seeds
        .iter()
        .filter(|(k, _)| nodes.contains_key(*k))
        .map(|(k, v)| (k.clone(), (*v).max(0.01)))
        .collect();
    if valid_seeds.is_empty() {
        return HashMap::new();
    }

    // Redirect superseded seed mass directly onto canonical targets before diffusion
    for e in edges {
        if e.relation == "supersedes" && nodes.contains_key(&e.source) {
            if let Some(&t_sc) = valid_seeds.get(&e.target) {
                *valid_seeds.entry(e.source.clone()).or_insert(0.0) += 0.85 * t_sc;
            }
        }
    }

    let s_total: f64 = valid_seeds.values().sum();
    let seed_vec: HashMap<String, f64> = valid_seeds
        .iter()
        .map(|(k, v)| (k.clone(), v / s_total))
        .collect();

    let mut adj: HashMap<&str, Vec<(&str, f64)>> = HashMap::new();
    let mut supersede_targets: HashSet<&str> = HashSet::new();
    for e in edges {
        if !nodes.contains_key(&e.source) || !nodes.contains_key(&e.target) {
            continue;
        }
        match e.relation.as_str() {
            "supersedes" => {
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), 2.5));
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), 0.1));
                supersede_targets.insert(e.source.as_str());
            }
            "hebbian_co" => {
                let w = 0.75 * e.weight.unwrap_or(0.6);
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), w));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), w));
            }
            "semantic_knn" => {
                let w = 0.55 * e.weight.unwrap_or(0.75);
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), w));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), w));
            }
            "imports" => {
                let cm = match e.curvature {
                    Some(c) if c <= -4 => 1.12,
                    Some(c) if c >= 6 => 0.88,
                    _ => 1.0,
                };
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), 0.55 * cm));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), 0.25 * cm));
            }
            "references_code" => {
                let cm = match e.curvature {
                    Some(c) if c <= -4 => 1.12,
                    Some(c) if c >= 6 => 0.88,
                    _ => 1.0,
                };
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), 0.30 * cm));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), 0.20 * cm));
            }
            "implements_ticket" => {
                let cm = match e.curvature {
                    Some(c) if c <= -4 => 1.12,
                    Some(c) if c >= 6 => 0.88,
                    _ => 1.0,
                };
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), 0.85 * cm));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), 0.85 * cm));
            }
            "co_change" => {
                let cm = match e.curvature {
                    Some(c) if c <= -4 => 1.12,
                    Some(c) if c >= 6 => 0.88,
                    _ => 1.0,
                };
                let w = 0.45 * e.weight.unwrap_or(0.5) * cm;
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), w));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), w));
            }
            _ => {
                let cm = match e.curvature {
                    Some(c) if c <= -4 => 1.12,
                    Some(c) if c >= 6 => 0.88,
                    _ => 1.0,
                };
                adj.entry(e.source.as_str())
                    .or_default()
                    .push((e.target.as_str(), 1.0 * cm));
                adj.entry(e.target.as_str())
                    .or_default()
                    .push((e.source.as_str(), 0.45 * cm));
            }
        }
    }

    let mut scores: HashMap<&str, f64> = seed_vec.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    for _ in 0..steps {
        let mut next_scores: HashMap<&str, f64> = nodes
            .keys()
            .map(|k| (k.as_str(), alpha * seed_vec.get(k).copied().unwrap_or(0.0)))
            .collect();
        for (&u, &sc) in &scores {
            if sc <= 1e-9 {
                continue;
            }
            let Some(nbrs) = adj.get(u) else {
                continue;
            };
            let w_sum: f64 = nbrs.iter().map(|(_, w)| *w).sum();
            if w_sum <= 0.0 {
                continue;
            }
            for &(v, w) in nbrs {
                if let Some(slot) = next_scores.get_mut(v) {
                    *slot += (1.0 - alpha) * sc * (w / w_sum);
                }
            }
        }
        scores = next_scores;
    }

    let mut out = HashMap::with_capacity(scores.len());
    for (path, ppr) in scores {
        let node = &nodes[path];
        let decay_factor = 0.7 + 0.3 * (node.decay_score / 100.0);
        let st_low = node.status.to_lowercase();
        let mut status_mult = if matches!(st_low.as_str(), "superseded" | "retired" | "deprecated")
        {
            0.15
        } else {
            1.0
        };
        if path.to_lowercase().contains("/archive/") || path.contains("/archives/") {
            status_mult *= 0.45;
        }
        if supersede_targets.contains(path) {
            status_mult *= 1.35;
        }
        if node.kind == "code" && !valid_seeds.contains_key(path) {
            status_mult *= 0.55;
        }
        let seed_bonus = 1.25 * valid_seeds.get(path).copied().unwrap_or(0.0);
        let val = (ppr * 5.0 + seed_bonus) * decay_factor * status_mult;
        out.insert(path.to_string(), (val * 10000.0).round() / 10000.0);
    }
    out
}

/// Cortical lateral inhibition: greedily pick top nodes while damping 1-hop neighbors.
pub fn apply_lateral_inhibition(
    ranked: Vec<(String, f64)>,
    edges: &[GraphFileEdge],
    top_k: usize,
    lambda: f64,
) -> Vec<(String, f64)> {
    if ranked.len() <= 1 || top_k == 0 || lambda <= 0.0 {
        return ranked.into_iter().take(top_k).collect();
    }
    let mut nbrs: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in edges {
        nbrs.entry(e.source.as_str())
            .or_default()
            .push(e.target.as_str());
        nbrs.entry(e.target.as_str())
            .or_default()
            .push(e.source.as_str());
    }
    let mut scores: HashMap<String, f64> = ranked.iter().cloned().collect();
    let mut remaining: Vec<String> = ranked.into_iter().map(|(p, _)| p).collect();
    let damp = (1.0 - lambda).clamp(0.25, 1.0);
    let mut selected = Vec::with_capacity(top_k.min(remaining.len()));

    while selected.len() < top_k && !remaining.is_empty() {
        let best_idx = remaining
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                let sa = scores.get(*a).copied().unwrap_or(0.0);
                let sb = scores.get(*b).copied().unwrap_or(0.0);
                sa.partial_cmp(&sb)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.cmp(a))
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        let chosen = remaining.swap_remove(best_idx);
        let chosen_sc = scores.get(&chosen).copied().unwrap_or(0.0);
        if let Some(adj_list) = nbrs.get(chosen.as_str()) {
            for &nb in adj_list {
                if let Some(sc) = scores.get_mut(nb) {
                    *sc = (*sc * damp * 10000.0).round() / 10000.0;
                }
            }
        }
        selected.push((chosen, chosen_sc));
    }
    selected
}

/// Encoding Specificity Context Lenses: score multiplier tailored to caller workflow mode.
pub fn lens_multiplier(lens: &str, kind: &str, path: &str, title: &str) -> f64 {
    let l = lens.trim().to_lowercase();
    if l.is_empty() || l == "all" {
        return 1.0;
    }
    let hay = format!("{} {}", path, title).to_lowercase();
    let has_any = |kws: &[&str]| kws.iter().any(|k| hay.contains(k));
    match l.as_str() {
        "strategy" => {
            if kind == "code" {
                0.65
            } else if has_any(&[
                "strategy",
                "roadmap",
                "vision",
                "okr",
                "pricing",
                "architecture",
                "adr",
                "decision",
                "positioning",
                "canvas",
                "bet",
            ]) {
                1.35
            } else {
                1.05
            }
        }
        "prd" => {
            if kind == "code" {
                0.85
            } else if has_any(&[
                "prd",
                "spec",
                "story",
                "stories",
                "epic",
                "ux",
                "wireframe",
                "flow",
                "requirement",
                "ticket",
                "jira",
                "linear",
            ]) {
                1.35
            } else {
                1.05
            }
        }
        "code" => {
            if kind == "code" {
                1.40
            } else if has_any(&["api", "schema", "architecture", "spec", "adr", "runbook"]) {
                1.05
            } else {
                0.75
            }
        }
        "qa" => {
            if has_any(&[
                "test",
                "qa",
                "spec",
                "bug",
                "incident",
                "postmortem",
                "eval",
                "verify",
                "check",
                "ticket",
                "issue",
            ]) {
                1.40
            } else if kind == "code" {
                1.10
            } else {
                0.80
            }
        }
        _ => 1.0,
    }
}

pub fn cmd_ppr(
    graph_path: &Path,
    seeds: &HashMap<String, f64>,
    top_k: usize,
) -> Result<Vec<PprHit>, String> {
    let raw = fs::read_to_string(graph_path)
        .map_err(|e| format!("failed to read {}: {}", graph_path.display(), e))?;
    let gf: GraphFile =
        serde_json::from_str(&raw).map_err(|e| format!("invalid graph.json: {}", e))?;
    let nodes: HashMap<String, GraphFileNode> =
        gf.nodes.into_iter().map(|n| (n.path.clone(), n)).collect();
    let scores = personalized_pagerank(&nodes, &gf.edges, seeds, 0.55, 20);
    let mut ranked: Vec<(String, f64)> = scores.into_iter().filter(|(_, s)| *s > 0.0).collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(top_k);
    Ok(ranked
        .into_iter()
        .map(|(path, score)| {
            let n = &nodes[&path];
            PprHit {
                path,
                kind: n.kind.clone(),
                score,
                title: n.title.clone(),
                status: n.status.clone(),
                decay_score: n.decay_score,
                inbound: n.inbound,
            }
        })
        .collect())
}
