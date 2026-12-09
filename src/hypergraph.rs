//! Git Commit Co-Change Hypergraph with 1/(|e|-1) hyperedge projection and homeostatic downscaling.

use crate::scanner::GraphEdge;
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

static TICKET_KEY_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b([A-Z]{2,10}-\d+)\b").unwrap());
static GH_ISSUE_HASH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|[\s(\[])#(\d+)\b").unwrap());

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

/// Extract deterministic `EXTRACTED` `implements_ticket` edges from git commits referencing synced tickets.
pub fn extract_git_ticket_edges(
    root_dir: &Path,
    ticket_id_to_path: &HashMap<String, String>,
    known_code: &HashSet<String>,
    max_commits: usize,
) -> Vec<GraphEdge> {
    if ticket_id_to_path.is_empty() || known_code.is_empty() || !root_dir.join(".git").exists() {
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
            "--pretty=format:---COMMIT---%n%s %b%n---FILES---",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    let mut cur_tickets: Vec<String> = Vec::new();
    let mut cur_files: Vec<String> = Vec::new();
    let mut in_files = false;

    let flush_commit = |tickets: &mut Vec<String>,
                        files: &mut Vec<String>,
                        edges: &mut Vec<GraphEdge>,
                        seen: &mut HashSet<(String, String)>| {
        for tk_path in tickets.iter() {
            for code_rel in files.iter() {
                let k = (code_rel.clone(), tk_path.clone());
                if seen.insert(k) {
                    edges.push(GraphEdge {
                        source: code_rel.clone(),
                        target: tk_path.clone(),
                        relation: "implements_ticket".to_string(),
                        weight: Some(1.0),
                        confidence: "EXTRACTED".to_string(),
                        curvature: None,
                    });
                }
            }
        }
        tickets.clear();
        files.clear();
    };

    for raw in stdout.lines() {
        let ln = raw.trim();
        if ln == "---COMMIT---" {
            flush_commit(&mut cur_tickets, &mut cur_files, &mut edges, &mut seen);
            in_files = false;
            continue;
        }
        if ln == "---FILES---" {
            in_files = true;
            continue;
        }
        if ln.is_empty() {
            continue;
        }
        if in_files {
            let norm = ln.replace('\\', "/");
            if known_code.contains(&norm) && !cur_files.contains(&norm) {
                cur_files.push(norm);
            }
        } else {
            for cap in TICKET_KEY_RE.captures_iter(ln) {
                if let Some(m) = cap.get(1) {
                    if let Some(tp) = ticket_id_to_path.get(m.as_str()) {
                        if !cur_tickets.contains(tp) {
                            cur_tickets.push(tp.clone());
                        }
                    }
                }
            }
            for cap in GH_ISSUE_HASH_RE.captures_iter(ln) {
                if let Some(m) = cap.get(1) {
                    let key = format!("GH-{}", m.as_str());
                    if let Some(tp) = ticket_id_to_path.get(&key) {
                        if !cur_tickets.contains(tp) {
                            cur_tickets.push(tp.clone());
                        }
                    }
                }
            }
        }
    }
    flush_commit(&mut cur_tickets, &mut cur_files, &mut edges, &mut seen);
    edges
}
