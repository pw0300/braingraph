//! Git Commit Co-Change Hypergraph with 1/(|e|-1) hyperedge projection and homeostatic downscaling.

use crate::scanner::GraphEdge;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

const MAX_COMMIT_FILES: usize = 15;
const MIN_WEIGHT: f64 = 0.25;
const MAX_NODE_BUDGET: f64 = 3.0;
const MAX_EDGES: usize = 600;

/// Extract causal co-change edges from recent git commits (`2..=15` known docs/code files).
pub fn extract_git_co_change_edges(
    root_dir: &Path,
    known_nodes: &HashSet<String>,
    existing_pairs: &HashSet<(String, String)>,
    max_commits: usize,
) -> Vec<GraphEdge> {
    if known_nodes.len() < 2 || !root_dir.join(".git").exists() {
        return Vec::new();
    }
    let n_arg = max_commits.max(1).to_string();
    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(root_dir)
        .args([
            "log",
            "-n",
            &n_arg,
            "--name-only",
            "--pretty=format:---COMMIT---",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut commits: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();

    for raw in stdout.lines() {
        let ln = raw.trim();
        if ln == "---COMMIT---" {
            if !cur.is_empty() {
                commits.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if ln.is_empty() {
            continue;
        }
        let norm = ln.replace('\\', "/");
        if known_nodes.contains(&norm) && !cur.contains(&norm) {
            cur.push(norm);
        }
    }
    if !cur.is_empty() {
        commits.push(cur);
    }

    let mut pair_weights: HashMap<(String, String), f64> = HashMap::new();
    for files in commits {
        let k = files.len();
        if !(2..=MAX_COMMIT_FILES).contains(&k) {
            continue;
        }
        let delta = 1.0 / ((k - 1) as f64);
        for i in 0..k {
            for j in (i + 1)..k {
                let (a, b) = if files[i] < files[j] {
                    (&files[i], &files[j])
                } else {
                    (&files[j], &files[i])
                };
                if existing_pairs.contains(&(a.clone(), b.clone()))
                    || existing_pairs.contains(&(b.clone(), a.clone()))
                {
                    continue;
                }
                *pair_weights.entry((a.clone(), b.clone())).or_insert(0.0) += delta;
            }
        }
    }

    let mut cands: Vec<((String, String), f64)> = pair_weights
        .into_iter()
        .filter(|(_, w)| *w >= MIN_WEIGHT)
        .collect();
    cands.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    // Homeostatic synaptic downscaling: cap cumulative co_change budget per node at MAX_NODE_BUDGET
    let mut node_budget: HashMap<String, f64> = HashMap::new();
    let mut edges = Vec::new();
    for ((a, b), w) in cands {
        let ba = node_budget.get(&a).copied().unwrap_or(0.0);
        let bb = node_budget.get(&b).copied().unwrap_or(0.0);
        if ba >= MAX_NODE_BUDGET || bb >= MAX_NODE_BUDGET {
            continue;
        }
        let clipped = w
            .min(1.5)
            .min(MAX_NODE_BUDGET - ba)
            .min(MAX_NODE_BUDGET - bb);
        if clipped < MIN_WEIGHT {
            continue;
        }
        *node_budget.entry(a.clone()).or_insert(0.0) += clipped;
        *node_budget.entry(b.clone()).or_insert(0.0) += clipped;
        edges.push(GraphEdge {
            source: a,
            target: b,
            relation: "co_change".to_string(),
            weight: Some((clipped * 1000.0).round() / 1000.0),
            confidence: "INFERRED".to_string(),
            curvature: None,
        });
        if edges.len() >= MAX_EDGES {
            break;
        }
    }
    edges
}
