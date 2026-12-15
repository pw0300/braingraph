//! Graph topology analysis (weighted label-propagation communities, cross-domain bridges),
//! interactive query commands (`explain`, `path`, `context`), and standalone `graph.html` viewer.

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::ppr::{
    apply_lateral_inhibition, lens_multiplier, personalized_pagerank, GraphFileEdge, GraphFileNode,
};
use crate::search::{collect_counter_evidence, CounterEvidence};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize)]
pub struct FullGraphFile {
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub nodes: Vec<GraphFileNode>,
    #[serde(default)]
    pub edges: Vec<GraphFileEdge>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommunitySummary {
    pub id: usize,
    pub label: String,
    pub size: usize,
    pub doc_count: usize,
    pub code_count: usize,
    pub internal_edges: usize,
    pub cohesion: f64,
    pub top_members: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BridgeEdge {
    pub source: String,
    pub target: String,
    pub relation: String,
    pub confidence: String,
    pub source_comm: usize,
    pub target_comm: usize,
    pub bridge_kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurvatureBridge {
    pub source: String,
    pub target: String,
    pub relation: String,
    pub confidence: String,
    pub frc: i64,
    pub triangles: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopologicalHole {
    pub doc_a: String,
    pub code_b: String,
    pub code_c: String,
    pub doc_d: String,
    pub code_relation: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TicketDriftHole {
    pub ticket: String,
    pub code: String,
    pub doc: Option<String>,
    pub drift_kind: String,
    pub ticket_date: String,
    pub doc_date: Option<String>,
}

pub type FormanRicciResult = (HashMap<(String, String), i64>, Vec<CurvatureBridge>);

pub struct TopologyReport {
    pub communities: Vec<CommunitySummary>,
    pub node_to_comm: HashMap<String, usize>,
    pub bridges: Vec<BridgeEdge>,
    pub edge_curvatures: HashMap<(String, String), i64>,
    pub curvature_bridges: Vec<CurvatureBridge>,
    pub h1_holes: Vec<TopologicalHole>,
    pub ticket_drift_holes: Vec<TicketDriftHole>,
}

/// Compute Augmented Forman-Ricci Curvature: FRC(e) = 4 - deg(u) - deg(v) + 3 * triangles(e).
pub fn compute_forman_ricci(edges: &[GraphFileEdge]) -> FormanRicciResult {
    let mut adj: HashMap<&str, HashSet<&str>> = HashMap::new();
    for e in edges {
        if e.source == e.target {
            continue;
        }
        adj.entry(e.source.as_str())
            .or_default()
            .insert(e.target.as_str());
        adj.entry(e.target.as_str())
            .or_default()
            .insert(e.source.as_str());
    }

    let mut curvs: HashMap<(String, String), i64> = HashMap::new();
    let mut bottlenecks: Vec<CurvatureBridge> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    for e in edges {
        if e.source == e.target {
            continue;
        }
        let pair = if e.source < e.target {
            (e.source.clone(), e.target.clone())
        } else {
            (e.target.clone(), e.source.clone())
        };
        let Some(na) = adj.get(e.source.as_str()) else {
            continue;
        };
        let Some(nb) = adj.get(e.target.as_str()) else {
            continue;
        };
        let tri = na.intersection(nb).count();
        let frc = 4i64 - (na.len() as i64) - (nb.len() as i64) + 3 * (tri as i64);
        curvs.insert(pair.clone(), frc);
        curvs.insert((pair.1.clone(), pair.0.clone()), frc);

        if frc < 0 && seen.insert(pair) {
            bottlenecks.push(CurvatureBridge {
                source: e.source.clone(),
                target: e.target.clone(),
                relation: e.relation.clone(),
                confidence: e.confidence.clone(),
                frc,
                triangles: tri,
            });
        }
    }

    bottlenecks.sort_by(|a, b| {
        let rank_conf = |c: &str| match c {
            "EXTRACTED" => 0,
            "INFERRED" => 1,
            _ => 2,
        };
        a.frc
            .cmp(&b.frc)
            .then_with(|| rank_conf(&a.confidence).cmp(&rank_conf(&b.confidence)))
            .then_with(|| a.source.cmp(&b.source))
    });
    bottlenecks.truncate(15);
    (curvs, bottlenecks)
}

/// Detect unfilled 4-cycle H1 holes: active DocA -> CodeB <-> CodeC <- active DocD without DocA<->DocD.
pub fn detect_h1_doc_code_holes(
    nodes: &[GraphFileNode],
    edges: &[GraphFileEdge],
) -> Vec<TopologicalHole> {
    let active_docs: HashSet<&str> = nodes
        .iter()
        .filter(|n| {
            n.kind == "doc"
                && !matches!(
                    n.status.to_lowercase().as_str(),
                    "superseded" | "retired" | "deprecated"
                )
                && !matches!(n.universe.to_lowercase().as_str(), "ghost" | "leftover")
                && n.category != "archives"
        })
        .map(|n| n.path.as_str())
        .collect();

    let mut code_to_docs: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut doc_to_codes: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut doc_adj: HashSet<(&str, &str)> = HashSet::new();

    for e in edges {
        if e.relation == "references_code" && active_docs.contains(e.source.as_str()) {
            code_to_docs
                .entry(e.target.as_str())
                .or_default()
                .push(e.source.as_str());
            doc_to_codes
                .entry(e.source.as_str())
                .or_default()
                .insert(e.target.as_str());
        } else if matches!(
            e.relation.as_str(),
            "links_to" | "supersedes" | "hebbian_co"
        ) && active_docs.contains(e.source.as_str())
            && active_docs.contains(e.target.as_str())
        {
            doc_adj.insert((e.source.as_str(), e.target.as_str()));
            doc_adj.insert((e.target.as_str(), e.source.as_str()));
        }
    }

    let mut holes = Vec::new();
    let mut seen_doc_pairs: HashSet<(String, String)> = HashSet::new();

    for e in edges {
        if !matches!(e.relation.as_str(), "imports" | "co_change") {
            continue;
        }
        let (Some(docs_b), Some(docs_c)) = (
            code_to_docs.get(e.source.as_str()),
            code_to_docs.get(e.target.as_str()),
        ) else {
            continue;
        };
        for &da in docs_b {
            for &dd in docs_c {
                if da == dd || doc_adj.contains(&(da, dd)) {
                    continue;
                }
                let da_codes = doc_to_codes.get(da);
                let dd_codes = doc_to_codes.get(dd);
                if da_codes
                    .map(|s| s.contains(e.target.as_str()))
                    .unwrap_or(false)
                    || dd_codes
                        .map(|s| s.contains(e.source.as_str()))
                        .unwrap_or(false)
                {
                    continue;
                }
                let pair = if da < dd {
                    (da.to_string(), dd.to_string())
                } else {
                    (dd.to_string(), da.to_string())
                };
                if seen_doc_pairs.insert(pair) {
                    holes.push(TopologicalHole {
                        doc_a: da.to_string(),
                        code_b: e.source.clone(),
                        code_c: e.target.clone(),
                        doc_d: dd.to_string(),
                        code_relation: e.relation.clone(),
                    });
                    if holes.len() >= 25 {
                        return holes;
                    }
                }
            }
        }
    }
    holes
}

/// Detect 3-way Tickets <-> Code <-> Docs drift:
/// `stale_doc_for_ticket` (ticket updated after linked doc without doc<->ticket link)
/// and `undocumented_ticket` (ticket touches code referenced by zero active non-ticket docs).
pub fn detect_ticket_drift_holes(
    nodes: &[GraphFileNode],
    edges: &[GraphFileEdge],
) -> Vec<TicketDriftHole> {
    let mut active_tickets: HashMap<&str, &GraphFileNode> = HashMap::new();
    let mut active_docs: HashMap<&str, &GraphFileNode> = HashMap::new();

    for n in nodes {
        if n.kind != "doc"
            || matches!(
                n.status.to_lowercase().as_str(),
                "superseded" | "retired" | "deprecated"
            )
            || n.category == "archives"
        {
            continue;
        }
        if n.category == "tickets" {
            active_tickets.insert(n.path.as_str(), n);
        } else {
            active_docs.insert(n.path.as_str(), n);
        }
    }
    if active_tickets.is_empty() {
        return Vec::new();
    }

    let mut ticket_to_codes: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut code_to_docs: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut doc_ticket_links: HashSet<(&str, &str)> = HashSet::new();

    for e in edges {
        match e.relation.as_str() {
            "implements_ticket" => {
                if active_tickets.contains_key(e.target.as_str()) {
                    ticket_to_codes
                        .entry(e.target.as_str())
                        .or_default()
                        .push(e.source.as_str());
                }
            }
            "references_code" => {
                if active_tickets.contains_key(e.source.as_str()) {
                    ticket_to_codes
                        .entry(e.source.as_str())
                        .or_default()
                        .push(e.target.as_str());
                } else if active_docs.contains_key(e.source.as_str()) {
                    code_to_docs
                        .entry(e.target.as_str())
                        .or_default()
                        .push(e.source.as_str());
                }
            }
            "links_to" | "supersedes" | "hebbian_co" => {
                doc_ticket_links.insert((e.source.as_str(), e.target.as_str()));
                doc_ticket_links.insert((e.target.as_str(), e.source.as_str()));
            }
            _ => {}
        }
    }

    let mut holes = Vec::new();
    let mut seen: HashSet<(String, String, String)> = HashSet::new();

    let mut tk_keys: Vec<&str> = ticket_to_codes.keys().copied().collect();
    tk_keys.sort_unstable();

    for tk_path in tk_keys {
        let tk_node = active_tickets[tk_path];
        let mut codes = ticket_to_codes[tk_path].clone();
        codes.sort_unstable();
        codes.dedup();

        for code_path in codes {
            match code_to_docs.get(code_path) {
                None => {
                    let sig = (tk_path.to_string(), code_path.to_string(), String::new());
                    if seen.insert(sig) {
                        holes.push(TicketDriftHole {
                            ticket: tk_path.to_string(),
                            code: code_path.to_string(),
                            doc: None,
                            drift_kind: "undocumented_ticket".to_string(),
                            ticket_date: tk_node.date.clone(),
                            doc_date: None,
                        });
                    }
                }
                Some(docs_for_code) => {
                    for &doc_path in docs_for_code {
                        if doc_ticket_links.contains(&(doc_path, tk_path)) {
                            continue;
                        }
                        let doc_node = active_docs[doc_path];
                        if !tk_node.date.is_empty()
                            && !doc_node.date.is_empty()
                            && tk_node.date > doc_node.date
                        {
                            let sig = (
                                tk_path.to_string(),
                                code_path.to_string(),
                                doc_path.to_string(),
                            );
                            if seen.insert(sig) {
                                holes.push(TicketDriftHole {
                                    ticket: tk_path.to_string(),
                                    code: code_path.to_string(),
                                    doc: Some(doc_path.to_string()),
                                    drift_kind: "stale_doc_for_ticket".to_string(),
                                    ticket_date: tk_node.date.clone(),
                                    doc_date: Some(doc_node.date.clone()),
                                });
                            }
                        }
                    }
                }
            }
            if holes.len() >= 25 {
                return holes;
            }
        }
    }
    holes
}

fn edge_affinity(e: &GraphFileEdge) -> f64 {
    match e.relation.as_str() {
        "supersedes" => 2.5,
        "imports" => 1.8,
        "implements_ticket" => 1.6,
        "links_to" => 1.3,
        "references_code" => 1.1,
        "hebbian_co" => 0.9 * e.weight.unwrap_or(0.6),
        "semantic_knn" => 0.7 * e.weight.unwrap_or(0.75),
        _ => 0.5,
    }
}

/// Deterministic weighted Label Propagation over the unified docs + code graph.
pub fn analyze_topology(nodes: &[GraphFileNode], edges: &[GraphFileEdge]) -> TopologyReport {
    if nodes.is_empty() {
        return TopologyReport {
            communities: Vec::new(),
            node_to_comm: HashMap::new(),
            bridges: Vec::new(),
            edge_curvatures: HashMap::new(),
            curvature_bridges: Vec::new(),
            h1_holes: Vec::new(),
            ticket_drift_holes: Vec::new(),
        };
    }

    let mut node_map: HashMap<&str, &GraphFileNode> = HashMap::with_capacity(nodes.len());
    let mut sorted_ids: Vec<&str> = Vec::with_capacity(nodes.len());
    for n in nodes {
        node_map.insert(n.path.as_str(), n);
        sorted_ids.push(n.path.as_str());
    }
    sorted_ids.sort_unstable();

    let mut id_to_idx: HashMap<&str, usize> = HashMap::with_capacity(sorted_ids.len());
    for (idx, id) in sorted_ids.iter().enumerate() {
        id_to_idx.insert(*id, idx);
    }

    let mut adj: Vec<Vec<(usize, f64)>> = (0..sorted_ids.len()).map(|_| Vec::new()).collect();
    for e in edges {
        let (Some(&u), Some(&v)) = (
            id_to_idx.get(e.source.as_str()),
            id_to_idx.get(e.target.as_str()),
        ) else {
            continue;
        };
        if u == v {
            continue;
        }
        let w = edge_affinity(e);
        adj[u].push((v, w));
        adj[v].push((u, w));
    }

    let mut labels: Vec<usize> = (0..sorted_ids.len()).collect();
    for _iter in 0..20 {
        let mut changed = false;
        for u in 0..sorted_ids.len() {
            if adj[u].is_empty() {
                continue;
            }
            let mut weights: BTreeMap<usize, f64> = BTreeMap::new();
            for &(v, w) in &adj[u] {
                *weights.entry(labels[v]).or_insert(0.0) += w;
            }
            let mut best_label = labels[u];
            let mut best_w = -1.0f64;
            for (lbl, w) in weights {
                if w > best_w + 1e-9 || ((w - best_w).abs() <= 1e-9 && lbl < best_label) {
                    best_w = w;
                    best_label = lbl;
                }
            }
            if best_label != labels[u] {
                labels[u] = best_label;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut members_by_raw: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (u, &lbl) in labels.iter().enumerate() {
        members_by_raw.entry(lbl).or_default().push(u);
    }

    let mut raw_groups: Vec<Vec<usize>> = members_by_raw
        .into_values()
        .filter(|g| g.len() >= 2)
        .collect();
    raw_groups.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a[0].cmp(&b[0])));

    let mut node_to_comm: HashMap<String, usize> = HashMap::new();
    let mut communities: Vec<CommunitySummary> = Vec::with_capacity(raw_groups.len());

    for (cid, grp) in raw_groups.into_iter().enumerate() {
        let member_set: HashSet<usize> = grp.iter().copied().collect();
        let mut internal_edges = 0usize;
        let mut boundary_edges = 0usize;
        let mut doc_count = 0usize;
        let mut code_count = 0usize;

        for &u in &grp {
            node_to_comm.insert(sorted_ids[u].to_string(), cid);
            let node = node_map[sorted_ids[u]];
            if node.kind == "code" {
                code_count += 1;
            } else {
                doc_count += 1;
            }
            for &(v, _) in &adj[u] {
                if member_set.contains(&v) {
                    if u < v {
                        internal_edges += 1;
                    }
                } else {
                    boundary_edges += 1;
                }
            }
        }

        let total_touch = internal_edges * 2 + boundary_edges;
        let cohesion = if total_touch > 0 {
            ((internal_edges * 2) as f64 / total_touch as f64 * 100.0).round() / 100.0
        } else {
            0.0
        };

        let mut ranked_members: Vec<&GraphFileNode> =
            grp.iter().map(|&u| node_map[sorted_ids[u]]).collect();
        ranked_members.sort_by(|a, b| {
            b.inbound
                .cmp(&a.inbound)
                .then_with(|| {
                    b.decay_score
                        .partial_cmp(&a.decay_score)
                        .unwrap_or(Ordering::Equal)
                })
                .then_with(|| a.path.cmp(&b.path))
        });

        let label = ranked_members
            .first()
            .map(|n| {
                let t = n.title.trim();
                if t.is_empty() {
                    n.path.clone()
                } else {
                    t.to_string()
                }
            })
            .unwrap_or_else(|| format!("Cluster {}", cid));
        let top_members = ranked_members
            .iter()
            .take(5)
            .map(|n| n.path.clone())
            .collect();

        communities.push(CommunitySummary {
            id: cid,
            label,
            size: grp.len(),
            doc_count,
            code_count,
            internal_edges,
            cohesion,
            top_members,
        });
    }

    let mut bridges: Vec<BridgeEdge> = Vec::new();
    let mut seen_pair: HashSet<(String, String)> = HashSet::new();
    for e in edges {
        let (Some(&sc), Some(&tc)) = (node_to_comm.get(&e.source), node_to_comm.get(&e.target))
        else {
            continue;
        };
        if sc == tc {
            continue;
        }
        let pair = if e.source < e.target {
            (e.source.clone(), e.target.clone())
        } else {
            (e.target.clone(), e.source.clone())
        };
        if !seen_pair.insert(pair) {
            continue;
        }
        let (Some(sn), Some(tn)) = (
            node_map.get(e.source.as_str()),
            node_map.get(e.target.as_str()),
        ) else {
            continue;
        };
        let bridge_kind = if sn.kind != tn.kind {
            "doc-code"
        } else if sn.category != tn.category {
            "cross-domain"
        } else {
            "cross-cluster"
        };
        bridges.push(BridgeEdge {
            source: e.source.clone(),
            target: e.target.clone(),
            relation: e.relation.clone(),
            confidence: e.confidence.clone(),
            source_comm: sc,
            target_comm: tc,
            bridge_kind: bridge_kind.to_string(),
        });
    }

    bridges.sort_by(|a, b| {
        let rank_kind = |k: &str| match k {
            "doc-code" => 0,
            "cross-domain" => 1,
            _ => 2,
        };
        let rank_conf = |c: &str| match c {
            "EXTRACTED" => 0,
            "INFERRED" => 1,
            _ => 2,
        };
        rank_kind(&a.bridge_kind)
            .cmp(&rank_kind(&b.bridge_kind))
            .then_with(|| rank_conf(&a.confidence).cmp(&rank_conf(&b.confidence)))
            .then_with(|| a.source.cmp(&b.source))
    });
    bridges.truncate(25);

    let (edge_curvatures, curvature_bridges) = compute_forman_ricci(edges);
    let h1_holes = detect_h1_doc_code_holes(nodes, edges);
    let ticket_drift_holes = detect_ticket_drift_holes(nodes, edges);

    TopologyReport {
        communities,
        node_to_comm,
        bridges,
        edge_curvatures,
        curvature_bridges,
        h1_holes,
        ticket_drift_holes,
    }
}

pub fn load_full_graph(graph_path: &Path) -> Result<FullGraphFile, String> {
    let raw = fs::read_to_string(graph_path)
        .map_err(|e| format!("failed to read {}: {}", graph_path.display(), e))?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid graph.json: {}", e))
}

fn resolve_node<'a>(nodes: &'a [GraphFileNode], query: &str) -> Option<&'a GraphFileNode> {
    let q = query.trim().replace('\\', "/").to_lowercase();
    if q.is_empty() {
        return None;
    }
    if let Some(n) = nodes.iter().find(|n| n.path.to_lowercase() == q) {
        return Some(n);
    }
    if let Some(n) = nodes.iter().find(|n| {
        let p = n.path.to_lowercase();
        let stem = p
            .rsplit('/')
            .next()
            .unwrap_or(&p)
            .trim_end_matches(".md")
            .trim_end_matches(".py")
            .trim_end_matches(".rs")
            .trim_end_matches(".ts");
        stem == q || p.ends_with(&format!("/{}", q)) || p.ends_with(&format!("/{}.md", q))
    }) {
        return Some(n);
    }
    nodes
        .iter()
        .filter(|n| n.path.to_lowercase().contains(&q) || n.title.to_lowercase().contains(&q))
        .max_by(|a, b| {
            a.inbound.cmp(&b.inbound).then_with(|| {
                a.decay_score
                    .partial_cmp(&b.decay_score)
                    .unwrap_or(Ordering::Equal)
            })
        })
}

#[derive(Debug, Serialize)]
pub struct ExplainEdge {
    pub direction: String,
    pub peer: String,
    pub relation: String,
    pub confidence: String,
    pub weight: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct ExplainReport {
    pub path: String,
    pub kind: String,
    pub category: String,
    pub lang: Option<String>,
    pub title: String,
    pub status: String,
    pub decay_score: f64,
    pub inbound: usize,
    pub outbound: usize,
    pub symbols: Vec<String>,
    pub community_id: Option<usize>,
    pub community_label: Option<String>,
    pub confidence_breakdown: BTreeMap<String, usize>,
    pub edges: Vec<ExplainEdge>,
}

pub fn cmd_explain(graph_path: &Path, target: &str) -> Result<ExplainReport, String> {
    let gf = load_full_graph(graph_path)?;
    let node = resolve_node(&gf.nodes, target)
        .ok_or_else(|| format!("node matching '{}' not found in graph.json", target))?
        .clone();

    let topo = analyze_topology(&gf.nodes, &gf.edges);
    let comm_id = topo.node_to_comm.get(&node.path).copied();
    let comm_label = comm_id.and_then(|cid| topo.communities.get(cid).map(|c| c.label.clone()));

    let mut edges = Vec::new();
    let mut conf_counts: BTreeMap<String, usize> = BTreeMap::new();
    for e in &gf.edges {
        if e.source == node.path {
            *conf_counts.entry(e.confidence.clone()).or_insert(0) += 1;
            edges.push(ExplainEdge {
                direction: "outbound".to_string(),
                peer: e.target.clone(),
                relation: e.relation.clone(),
                confidence: e.confidence.clone(),
                weight: e.weight,
            });
        } else if e.target == node.path {
            *conf_counts.entry(e.confidence.clone()).or_insert(0) += 1;
            edges.push(ExplainEdge {
                direction: "inbound".to_string(),
                peer: e.source.clone(),
                relation: e.relation.clone(),
                confidence: e.confidence.clone(),
                weight: e.weight,
            });
        }
    }
    edges.sort_by(|a, b| {
        let rank_conf = |c: &str| match c {
            "EXTRACTED" => 0,
            "INFERRED" => 1,
            _ => 2,
        };
        rank_conf(&a.confidence)
            .cmp(&rank_conf(&b.confidence))
            .then_with(|| a.direction.cmp(&b.direction))
            .then_with(|| a.peer.cmp(&b.peer))
    });

    Ok(ExplainReport {
        path: node.path,
        kind: node.kind,
        category: node.category,
        lang: node.lang,
        title: node.title,
        status: node.status,
        decay_score: node.decay_score,
        inbound: node.inbound,
        outbound: node.outbound,
        symbols: node.symbols,
        community_id: comm_id,
        community_label: comm_label,
        confidence_breakdown: conf_counts,
        edges,
    })
}

#[derive(Debug, Serialize)]
pub struct PathHop {
    pub from: String,
    pub to: String,
    pub relation: String,
    pub confidence: String,
    pub direction: String,
}

#[derive(Debug, Serialize)]
pub struct PathReport {
    pub from: String,
    pub to: String,
    pub found: bool,
    pub total_hops: usize,
    pub weakest_confidence: String,
    pub hops: Vec<PathHop>,
}

#[derive(Copy, Clone, PartialEq)]
struct HeapState {
    cost_bits: u64,
    idx: usize,
}
impl Eq for HeapState {}
impl Ord for HeapState {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost_bits
            .cmp(&self.cost_bits)
            .then_with(|| other.idx.cmp(&self.idx))
    }
}
impl PartialOrd for HeapState {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn cmd_path(graph_path: &Path, from_q: &str, to_q: &str) -> Result<PathReport, String> {
    let gf = load_full_graph(graph_path)?;
    let src = resolve_node(&gf.nodes, from_q)
        .ok_or_else(|| format!("source node '{}' not found", from_q))?
        .path
        .clone();
    let dst = resolve_node(&gf.nodes, to_q)
        .ok_or_else(|| format!("target node '{}' not found", to_q))?
        .path
        .clone();

    if src == dst {
        return Ok(PathReport {
            from: src,
            to: dst,
            found: true,
            total_hops: 0,
            weakest_confidence: "EXTRACTED".to_string(),
            hops: Vec::new(),
        });
    }

    let mut id_to_idx: HashMap<&str, usize> = HashMap::new();
    for (i, n) in gf.nodes.iter().enumerate() {
        id_to_idx.insert(n.path.as_str(), i);
    }
    let s_idx = id_to_idx[src.as_str()];
    let t_idx = id_to_idx[dst.as_str()];

    struct StepEdge<'a> {
        to: usize,
        relation: &'a str,
        confidence: &'a str,
        direction: &'a str,
        cost: f64,
    }
    let mut adj: Vec<Vec<StepEdge>> = (0..gf.nodes.len()).map(|_| Vec::new()).collect();
    for e in &gf.edges {
        let (Some(&u), Some(&v)) = (
            id_to_idx.get(e.source.as_str()),
            id_to_idx.get(e.target.as_str()),
        ) else {
            continue;
        };
        let conf_cost = match e.confidence.as_str() {
            "EXTRACTED" => 1.0,
            "INFERRED" => 1.45,
            _ => 2.25,
        };
        adj[u].push(StepEdge {
            to: v,
            relation: e.relation.as_str(),
            confidence: e.confidence.as_str(),
            direction: "forward",
            cost: conf_cost,
        });
        adj[v].push(StepEdge {
            to: u,
            relation: e.relation.as_str(),
            confidence: e.confidence.as_str(),
            direction: "reverse",
            cost: conf_cost + 0.15,
        });
    }

    let mut dist = vec![f64::INFINITY; gf.nodes.len()];
    let mut prev: Vec<Option<(usize, String, String, String)>> = vec![None; gf.nodes.len()];
    let mut heap = BinaryHeap::new();
    dist[s_idx] = 0.0;
    heap.push(HeapState {
        cost_bits: 0.0f64.to_bits(),
        idx: s_idx,
    });

    while let Some(HeapState { cost_bits, idx }) = heap.pop() {
        let d = f64::from_bits(cost_bits);
        if d > dist[idx] + 1e-12 {
            continue;
        }
        if idx == t_idx {
            break;
        }
        for edge in &adj[idx] {
            let nd = d + edge.cost;
            if nd + 1e-12 < dist[edge.to] {
                dist[edge.to] = nd;
                prev[edge.to] = Some((
                    idx,
                    edge.relation.to_string(),
                    edge.confidence.to_string(),
                    edge.direction.to_string(),
                ));
                heap.push(HeapState {
                    cost_bits: nd.to_bits(),
                    idx: edge.to,
                });
            }
        }
    }

    if !dist[t_idx].is_finite() {
        return Ok(PathReport {
            from: src,
            to: dst,
            found: false,
            total_hops: 0,
            weakest_confidence: "NONE".to_string(),
            hops: Vec::new(),
        });
    }

    let mut hops = Vec::new();
    let mut cur = t_idx;
    while cur != s_idx {
        let Some((p, rel, conf, dir)) = prev[cur].clone() else {
            break;
        };
        hops.push(PathHop {
            from: gf.nodes[p].path.clone(),
            to: gf.nodes[cur].path.clone(),
            relation: rel,
            confidence: conf,
            direction: dir,
        });
        cur = p;
    }
    hops.reverse();

    let weakest = if hops.iter().any(|h| h.confidence == "AMBIGUOUS") {
        "AMBIGUOUS"
    } else if hops.iter().any(|h| h.confidence == "INFERRED") {
        "INFERRED"
    } else {
        "EXTRACTED"
    }
    .to_string();

    Ok(PathReport {
        from: src,
        to: dst,
        found: true,
        total_hops: hops.len(),
        weakest_confidence: weakest,
        hops,
    })
}

#[derive(Debug, Serialize)]
pub struct ContextNodeHit {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub ppr_score: f64,
    pub symbols: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ContextCapsule {
    pub file: String,
    pub content: String,
}

#[derive(Debug, Serialize)]
pub struct ContextBundle {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    pub seed_nodes: Vec<String>,
    pub docs: Vec<ContextNodeHit>,
    pub code: Vec<ContextNodeHit>,
    pub capsules: Vec<ContextCapsule>,
    pub decision_traces: Vec<String>,
    pub active_gaps: Vec<crate::diagnose::DiagnosticGap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counter_evidence: Vec<CounterEvidence>,
}

pub fn cmd_context(cfg: &Config, query: &str, top_k: usize) -> Result<ContextBundle, String> {
    cmd_context_with_lens(cfg, query, top_k, "all")
}

pub fn cmd_context_with_lens(
    cfg: &Config,
    query: &str,
    top_k: usize,
    lens: &str,
) -> Result<ContextBundle, String> {
    let gf = load_full_graph(&cfg.graph_json_path())?;
    let terms: Vec<String> = query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|t| t.len() >= 2)
        .map(|s| s.to_string())
        .collect();

    if terms.is_empty() {
        return Err("query must contain at least one 2+ char term".to_string());
    }

    let mut seeds: HashMap<String, f64> = HashMap::new();
    let mut node_map: HashMap<String, GraphFileNode> = HashMap::new();
    for n in gf.nodes {
        let p_low = n.path.to_lowercase();
        let t_low = n.title.to_lowercase();
        let sym_low = n.symbols.join(" ").to_lowercase();
        let mut hit = 0.0f64;
        for term in &terms {
            if p_low.contains(term) {
                hit += 1.2;
            }
            if t_low.contains(term) {
                hit += 1.0;
            }
            if sym_low.contains(term) {
                hit += 0.9;
            }
        }
        if hit > 0.0 {
            seeds.insert(n.path.clone(), hit);
        }
        node_map.insert(n.path.clone(), n);
    }

    let mut ranked_seeds: Vec<(String, f64)> = seeds.into_iter().collect();
    ranked_seeds.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    ranked_seeds.truncate(8);

    let seed_nodes: Vec<String> = ranked_seeds.iter().map(|s| s.0.clone()).collect();
    let seed_map: HashMap<String, f64> = ranked_seeds.into_iter().collect();

    let scores = if seed_map.is_empty() {
        HashMap::new()
    } else {
        personalized_pagerank(&node_map, &gf.edges, &seed_map, 0.55, 20)
    };

    let mut ranked_all: Vec<(String, f64)> = scores
        .into_iter()
        .filter(|(_, sc)| *sc > 0.0)
        .map(|(p, sc)| {
            let m = node_map
                .get(&p)
                .map(|n| lens_multiplier(lens, &n.kind, &p, &n.title))
                .unwrap_or(1.0);
            (p, (sc * m * 10000.0).round() / 10000.0)
        })
        .collect();
    ranked_all.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut raw_docs: Vec<(String, f64)> = Vec::new();
    let mut raw_code: Vec<(String, f64)> = Vec::new();
    for (path, score) in ranked_all {
        if node_map[&path].kind == "code" {
            raw_code.push((path, score));
        } else {
            raw_docs.push((path, score));
        }
    }
    let docs: Vec<ContextNodeHit> = apply_lateral_inhibition(raw_docs, &gf.edges, top_k, 0.25)
        .into_iter()
        .map(|(path, score)| {
            let n = &node_map[&path];
            ContextNodeHit {
                path,
                kind: n.kind.clone(),
                title: n.title.clone(),
                status: n.status.clone(),
                ppr_score: score,
                symbols: n.symbols.iter().take(12).cloned().collect(),
            }
        })
        .collect();
    let code: Vec<ContextNodeHit> = raw_code
        .into_iter()
        .take(top_k)
        .map(|(path, score)| {
            let n = &node_map[&path];
            ContextNodeHit {
                path,
                kind: n.kind.clone(),
                title: n.title.clone(),
                status: n.status.clone(),
                ppr_score: score,
                symbols: n.symbols.iter().take(12).cloned().collect(),
            }
        })
        .collect();

    let mut capsules = Vec::new();
    let cap_dir = cfg.capsules_dir();
    if cap_dir.is_dir() {
        if let Ok(rd) = fs::read_dir(&cap_dir) {
            let mut entries: Vec<_> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("md"))
                .collect();
            entries.sort();
            for p in entries {
                if let Ok(txt) = fs::read_to_string(&p) {
                    let low = txt.to_lowercase();
                    if terms.iter().any(|t| low.contains(t)) {
                        let fname = p
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_default();
                        capsules.push(ContextCapsule {
                            file: format!("{}/capsules/{}", cfg.output_rel, fname),
                            content: txt.lines().take(25).collect::<Vec<_>>().join("\n"),
                        });
                        if capsules.len() >= 3 {
                            break;
                        }
                    }
                }
            }
        }
    }

    let mut decision_traces = Vec::new();
    if cfg.traces_file.is_file() {
        if let Ok(txt) = fs::read_to_string(&cfg.traces_file) {
            for line in txt.lines() {
                if line.starts_with('|')
                    && !line.contains("| Domain |")
                    && !line.starts_with("|---")
                {
                    let low = line.to_lowercase();
                    if terms.iter().any(|t| low.contains(t)) {
                        decision_traces.push(line.to_string());
                        if decision_traces.len() >= 4 {
                            break;
                        }
                    }
                }
            }
            if decision_traces.len() < 4 {
                for sec in txt.split("\n## ") {
                    let low = sec.to_lowercase();
                    if terms.iter().any(|t| low.contains(t)) {
                        let preview: String = sec.lines().take(10).collect::<Vec<_>>().join("\n");
                        if !preview.trim().is_empty() && !decision_traces.contains(&preview) {
                            decision_traces.push(preview);
                            if decision_traces.len() >= 4 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let returned_paths: Vec<String> = docs
        .iter()
        .chain(code.iter())
        .map(|x| x.path.clone())
        .collect();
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

    Ok(ContextBundle {
        query: query.to_string(),
        lens: lens_field,
        seed_nodes,
        docs,
        code,
        capsules,
        decision_traces,
        active_gaps,
        counter_evidence,
    })
}

#[derive(Serialize)]
struct HtmlNode {
    id: String,
    label: String,
    kind: String,
    category: String,
    comm: usize,
    deg: usize,
    decay: f64,
    syms: Vec<String>,
}

#[derive(Serialize)]
struct HtmlEdge {
    s: String,
    t: String,
    r: String,
    c: String,
}

pub fn cmd_render_html(graph_path: &Path, out_path: &Path) -> Result<usize, String> {
    let gf = load_full_graph(graph_path)?;
    let topo = analyze_topology(&gf.nodes, &gf.edges);

    let mut ranked = gf.nodes;
    ranked.sort_by(|a, b| {
        let da = a.inbound + a.outbound;
        let db = b.inbound + b.outbound;
        db.cmp(&da).then_with(|| {
            b.decay_score
                .partial_cmp(&a.decay_score)
                .unwrap_or(Ordering::Equal)
        })
    });
    ranked.truncate(180);

    let keep: HashSet<String> = ranked.iter().map(|n| n.path.clone()).collect();
    let html_nodes: Vec<HtmlNode> = ranked
        .into_iter()
        .map(|n| HtmlNode {
            comm: topo.node_to_comm.get(&n.path).copied().unwrap_or(99),
            deg: n.inbound + n.outbound,
            decay: n.decay_score,
            label: if n.title.is_empty() {
                n.path.clone()
            } else {
                n.title
            },
            kind: n.kind,
            category: n.category,
            syms: n.symbols.into_iter().take(10).collect(),
            id: n.path,
        })
        .collect();

    let html_edges: Vec<HtmlEdge> = gf
        .edges
        .into_iter()
        .filter(|e| keep.contains(&e.source) && keep.contains(&e.target))
        .take(900)
        .map(|e| HtmlEdge {
            s: e.source,
            t: e.target,
            r: e.relation,
            c: e.confidence,
        })
        .collect();

    let node_count = html_nodes.len();
    let payload = serde_json::json!({
        "generated_at": gf.generated_at,
        "nodes": html_nodes,
        "edges": html_edges,
    });
    let safe_json = serde_json::to_string(&payload)
        .map_err(|e| e.to_string())?
        .replace("</", "<\\/");

    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>BrainGraph — Unified Docs &amp; Code Explorer</title>
<style>
  :root {{ --bg:#0d1117; --panel:#161b22; --border:#30363d; --text:#e6edf3; --muted:#8b949e; --accent:#58a6ff; }}
  * {{ box-sizing:border-box; }}
  body {{ margin:0; background:var(--bg); color:var(--text); font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif; display:flex; height:100vh; overflow:hidden; }}
  aside {{ width:320px; background:var(--panel); border-right:1px solid var(--border); padding:16px; display:flex; flex-direction:column; gap:12px; overflow:auto; }}
  h1 {{ font-size:15px; margin:0; letter-spacing:0.02em; }}
  .meta {{ font-size:12px; color:var(--muted); }}
  input, select {{ width:100%; padding:8px 10px; border-radius:6px; border:1px solid var(--border); background:var(--bg); color:var(--text); font-size:13px; }}
  .legend {{ display:flex; flex-wrap:wrap; gap:8px; font-size:11px; color:var(--muted); }}
  .dot {{ display:inline-block; width:9px; height:9px; border-radius:50%; margin-right:4px; vertical-align:middle; }}
  .card {{ background:var(--bg); border:1px solid var(--border); border-radius:8px; padding:10px; font-size:12px; line-height:1.45; }}
  main {{ flex:1; position:relative; }}
  canvas {{ width:100%; height:100%; display:block; cursor:grab; }}
  #badge {{ position:absolute; top:12px; right:12px; background:rgba(22,27,34,0.88); border:1px solid var(--border); border-radius:6px; padding:6px 10px; font-size:12px; color:var(--muted); }}
</style>
</head>
<body>
<aside>
  <h1>BrainGraph Explorer</h1>
  <div class="meta" id="stats"></div>
  <input id="search" type="search" placeholder="Filter node path, title, symbol..." />
  <select id="conf">
    <option value="ALL">All confidences</option>
    <option value="EXTRACTED">EXTRACTED only</option>
    <option value="INFERRED">INFERRED only</option>
    <option value="AMBIGUOUS">AMBIGUOUS only</option>
  </select>
  <div class="legend">
    <span><i class="dot" style="background:#58a6ff"></i>specs/projects</span>
    <span><i class="dot" style="background:#3fb950"></i>architecture/meta</span>
    <span><i class="dot" style="background:#f0883e"></i>code</span>
    <span><i class="dot" style="background:#79c0ff"></i>docs</span>
  </div>
  <div class="card" id="inspector">Click or hover a node to inspect degree, community, symbols, and incident edges.</div>
</aside>
<main>
  <canvas id="c"></canvas>
  <div id="badge">Drag canvas or scroll to zoom · Top 180 hubs</div>
</main>
<script>
const DATA = {json};
const COLORS = {{ specs:'#58a6ff', projects:'#58a6ff', architecture:'#3fb950', meta:'#3fb950', code:'#f0883e', docs:'#79c0ff', archives:'#6e7681' }};
const canvas = document.getElementById('c');
const ctx = canvas.getContext('2d');
let W = 0, H = 0, camX = 0, camY = 0, zoom = 1;
const nodes = DATA.nodes.map((n, i) => {{
  const a = (i / Math.max(1, DATA.nodes.length)) * Math.PI * 2;
  const r = 160 + (i % 7) * 32;
  return {{ ...n, x: Math.cos(a) * r, y: Math.sin(a) * r, vx: 0, vy: 0 }};
}});
const byId = new Map(nodes.map(n => [n.id, n]));
const edges = DATA.edges.filter(e => byId.has(e.s) && byId.has(e.t));
document.getElementById('stats').textContent = `${{nodes.length}} nodes · ${{edges.length}} edges · ${{DATA.generated_at}}`;

function resize() {{
  W = canvas.width = canvas.parentElement.clientWidth;
  H = canvas.height = canvas.parentElement.clientHeight;
}}
window.addEventListener('resize', resize);
resize();

for (let step = 0; step < 140; step++) {{
  for (let i = 0; i < nodes.length; i++) {{
    for (let j = i + 1; j < nodes.length; j++) {{
      let dx = nodes[j].x - nodes[i].x, dy = nodes[j].y - nodes[i].y;
      let d2 = dx*dx + dy*dy + 40;
      if (d2 < 36000) {{
        let f = 220 / d2;
        nodes[i].vx -= dx * f; nodes[i].vy -= dy * f;
        nodes[j].vx += dx * f; nodes[j].vy += dy * f;
      }}
    }}
  }}
  for (const e of edges) {{
    const u = byId.get(e.s), v = byId.get(e.t);
    const dx = v.x - u.x, dy = v.y - u.y;
    u.vx += dx * 0.012; u.vy += dy * 0.012;
    v.vx -= dx * 0.012; v.vy -= dy * 0.012;
  }}
  for (const n of nodes) {{
    n.vx = (n.vx - n.x * 0.004) * 0.78;
    n.vy = (n.vy - n.y * 0.004) * 0.78;
    n.x += n.vx; n.y += n.vy;
  }}
}}

let selected = null;
function draw() {{
  ctx.clearRect(0, 0, W, H);
  const q = document.getElementById('search').value.trim().toLowerCase();
  const cf = document.getElementById('conf').value;
  ctx.save();
  ctx.translate(W/2 + camX, H/2 + camY);
  ctx.scale(zoom, zoom);

  for (const e of edges) {{
    if (cf !== 'ALL' && e.c !== cf) continue;
    const u = byId.get(e.s), v = byId.get(e.t);
    const hi = selected && (selected.id === u.id || selected.id === v.id);
    ctx.strokeStyle = hi ? '#58a6ff' : (e.c === 'EXTRACTED' ? 'rgba(139,148,158,0.28)' : 'rgba(88,166,255,0.16)');
    ctx.lineWidth = hi ? 1.6 : 0.8;
    ctx.beginPath(); ctx.moveTo(u.x, u.y); ctx.lineTo(v.x, v.y); ctx.stroke();
  }}

  for (const n of nodes) {{
    const match = !q || n.id.toLowerCase().includes(q) || n.label.toLowerCase().includes(q) || n.syms.some(s => s.toLowerCase().includes(q));
    const r = 3.5 + Math.min(10, Math.sqrt(n.deg + 1));
    ctx.globalAlpha = match ? 0.95 : 0.14;
    ctx.fillStyle = COLORS[n.kind === 'code' ? 'code' : n.category] || COLORS.docs;
    ctx.beginPath(); ctx.arc(n.x, n.y, r, 0, Math.PI * 2); ctx.fill();
    if (selected && selected.id === n.id) {{
      ctx.strokeStyle = '#fff'; ctx.lineWidth = 2; ctx.stroke();
    }}
    if (zoom > 1.05 || n.deg >= 8 || (q && match)) {{
      ctx.fillStyle = '#c9d1d9'; ctx.font = '10px system-ui';
      ctx.fillText(n.label.slice(0, 34), n.x + r + 3, n.y + 3);
    }}
  }}
  ctx.restore();
}}

function pick(mx, my) {{
  const wx = (mx - W/2 - camX) / zoom, wy = (my - H/2 - camY) / zoom;
  return nodes.find(n => Math.hypot(n.x - wx, n.y - wy) <= 10);
}}

let dragging = false, lx = 0, ly = 0;
canvas.addEventListener('mousedown', e => {{ dragging = true; lx = e.offsetX; ly = e.offsetY; }});
window.addEventListener('mouseup', () => dragging = false);
canvas.addEventListener('mousemove', e => {{
  if (dragging) {{ camX += e.offsetX - lx; camY += e.offsetY - ly; lx = e.offsetX; ly = e.offsetY; draw(); return; }}
  const hit = pick(e.offsetX, e.offsetY);
  if (hit && hit !== selected) {{ selected = hit; show(hit); draw(); }}
}});
canvas.addEventListener('wheel', e => {{
  e.preventDefault();
  zoom = Math.max(0.25, Math.min(4.0, zoom * (e.deltaY < 0 ? 1.12 : 0.89)));
  draw();
}}, {{ passive: false }});
document.getElementById('search').addEventListener('input', draw);
document.getElementById('conf').addEventListener('change', draw);

function show(n) {{
  const inc = edges.filter(e => e.s === n.id || e.t === n.id).slice(0, 10)
    .map(e => `<li>[${{e.c}}] ${{e.r}}: ${{e.s === n.id ? '-> ' + e.t : '<- ' + e.s}}</li>`).join('');
  document.getElementById('inspector').innerHTML = `<b>${{n.label}}</b><br><span class="meta">${{n.id}}</span><br>kind=${{n.kind}} · category=${{n.category}} · comm=#${{n.comm}} · deg=${{n.deg}} · decay=${{n.decay}}${{n.syms.length ? '<br><b>Symbols:</b> ' + n.syms.join(', ') : ''}}<ul>${{inc}}</ul>`;
}}
draw();
</script>
</body>
</html>
"#,
        json = safe_json
    );

    atomic_write(out_path, &html).map_err(|e| e.to_string())?;
    Ok(node_count)
}
