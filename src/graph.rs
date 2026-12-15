//! Build unified docs + code graph (`graph.json`) and topology hub radar (`HUBS.md`).

use crate::atomic::atomic_write;
use crate::code_graph::{scan_code_graph, CodeNode};
use crate::config::Config;
use crate::hypergraph::{extract_git_co_change_edges, extract_git_ticket_edges};
use crate::ppr::{GraphFileEdge, GraphFileNode};
use crate::scanner::{
    load_access_stats, scan_docs, split_stem_ext, DocNode, GraphEdge, ScanOutput,
};
use crate::tickets::sanitize_ticket_id;
use crate::topology::analyze_topology;
use crate::vectors::{compute_semantic_knn_edges, load_qmd_doc_vectors};
use chrono::NaiveDate;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Serialize)]
pub struct ConfidenceCounts {
    pub extracted: usize,
    pub inferred: usize,
    pub ambiguous: usize,
}

#[derive(Debug, Serialize)]
pub struct BuildGraphResult {
    pub nodes: usize,
    pub doc_nodes: usize,
    pub ticket_nodes: usize,
    pub code_nodes: usize,
    pub communities: usize,
    pub edges: usize,
    pub explicit_edges: usize,
    pub hebbian_edges: usize,
    pub semantic_knn_edges: usize,
    pub imports_edges: usize,
    pub references_code_edges: usize,
    pub implements_ticket_edges: usize,
    pub co_change_edges: usize,
    pub confidence_counts: ConfidenceCounts,
    pub orphans: usize,
    pub disconnected_orphans: usize,
    pub bottleneck_bridges: usize,
    pub h1_holes: usize,
    pub ticket_drift_holes: usize,
    #[serde(skip)]
    pub code_nodes_out: Vec<CodeNode>,
    #[serde(skip)]
    pub h1_holes_out: Vec<crate::topology::TopologicalHole>,
    #[serde(skip)]
    pub ticket_drift_out: Vec<crate::topology::TicketDriftHole>,
}

#[derive(Serialize)]
struct GraphStatsJson {
    total_nodes: usize,
    doc_nodes: usize,
    ticket_nodes: usize,
    code_nodes: usize,
    communities: usize,
    total_edges: usize,
    explicit_edges: usize,
    hebbian_edges: usize,
    semantic_knn_edges: usize,
    imports_edges: usize,
    references_code_edges: usize,
    implements_ticket_edges: usize,
    co_change_edges: usize,
    confidence_counts: ConfidenceCounts,
    orphans: usize,
    disconnected_orphans: usize,
    superseded_edges: usize,
    bottleneck_bridges: usize,
    h1_holes: usize,
    ticket_drift_holes: usize,
}

#[derive(Serialize)]
struct GraphNodeJson {
    path: String,
    kind: String,
    category: String,
    domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lang: Option<String>,
    title: String,
    date: String,
    last_verified: Option<String>,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    universe: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    open_loops: Option<usize>,
    inbound: usize,
    outbound: usize,
    access_count: usize,
    decay_score: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    community: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    symbols: Vec<String>,
}

#[derive(Serialize)]
struct GraphPayloadJson {
    generated_at: String,
    stats: GraphStatsJson,
    nodes: Vec<GraphNodeJson>,
    edges: Vec<GraphEdge>,
}

pub fn is_actionable_orphan_candidate(n: &DocNode) -> bool {
    let fname = Path::new(&n.rel_path)
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    !matches!(
        fname.as_str(),
        "index.md"
            | "log.md"
            | "readme.md"
            | "00-index.md"
            | "hubs.md"
            | "external-consumers.md"
            | "decision-traces.md"
    ) && n.category != "archives"
        && n.category != "tickets"
}

pub fn cmd_build_graph(
    cfg: &Config,
    today: NaiveDate,
    include_code: bool,
    pre_scanned: Option<&ScanOutput>,
    pre_vectors: Option<&HashMap<String, Vec<f32>>>,
) -> std::io::Result<BuildGraphResult> {
    let owned_scan;
    let (nodes, explicit_edges) = if let Some(ps) = pre_scanned {
        (&ps.0, &ps.1)
    } else {
        owned_scan = scan_docs(cfg, today, true);
        (&owned_scan.0, &owned_scan.1)
    };

    let node_set: HashSet<String> = nodes.iter().map(|n| n.rel_path.clone()).collect();
    let mut linked_pairs: HashSet<(String, String)> = HashSet::new();
    for e in explicit_edges {
        linked_pairs.insert((e.source.clone(), e.target.clone()));
        linked_pairs.insert((e.target.clone(), e.source.clone()));
    }

    let access_stats = load_access_stats(&cfg.access_stats_path());
    let mut hebbian_edges: Vec<GraphEdge> = Vec::new();
    for c in &access_stats.co_retrieved {
        if c.count < 2
            || c.a == c.b
            || !node_set.contains(&c.a)
            || !node_set.contains(&c.b)
            || linked_pairs.contains(&(c.a.clone(), c.b.clone()))
            || linked_pairs.contains(&(c.b.clone(), c.a.clone()))
        {
            continue;
        }
        linked_pairs.insert((c.a.clone(), c.b.clone()));
        linked_pairs.insert((c.b.clone(), c.a.clone()));
        let w = (0.4 + 0.15 * (c.count as f64)).min(1.0);
        hebbian_edges.push(GraphEdge {
            source: c.a.clone(),
            target: c.b.clone(),
            relation: "hebbian_co".to_string(),
            weight: Some((w * 1000.0).round() / 1000.0),
            confidence: "INFERRED".to_string(),
            curvature: None,
        });
    }

    let mut semantic_edges: Vec<GraphEdge> = Vec::new();
    let loaded_vecs;
    let vec_ref = if let Some(pv) = pre_vectors {
        Some(pv)
    } else if let Some(db) = cfg.qmd_db.as_deref() {
        if db.is_file() {
            loaded_vecs = load_qmd_doc_vectors(db, &node_set);
            Some(&loaded_vecs)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(vmap) = vec_ref {
        if !vmap.is_empty() {
            semantic_edges = compute_semantic_knn_edges(vmap, &linked_pairs, 3, 0.72);
        }
    }

    let code_scan = if include_code {
        scan_code_graph(cfg, nodes, today, true)
    } else {
        crate::code_graph::CodeScanResult {
            code_nodes: Vec::new(),
            code_edges: Vec::new(),
        }
    };
    let imports_edges = code_scan
        .code_edges
        .iter()
        .filter(|e| e.relation == "imports")
        .count();
    let references_code_edges = code_scan
        .code_edges
        .iter()
        .filter(|e| e.relation == "references_code")
        .count();

    let mut known_all: HashSet<String> = node_set.clone();
    let mut known_code: HashSet<String> = HashSet::new();
    for cn in &code_scan.code_nodes {
        known_all.insert(cn.rel_path.clone());
        known_code.insert(cn.rel_path.clone());
    }
    let mut ticket_id_to_path: HashMap<String, String> = HashMap::new();
    let mut ticket_nodes = 0usize;
    for n in nodes {
        if n.category == "tickets" {
            ticket_nodes += 1;
            if let Some(stem) = Path::new(&n.rel_path).file_stem().and_then(|s| s.to_str()) {
                ticket_id_to_path.insert(sanitize_ticket_id(stem), n.rel_path.clone());
            }
        }
    }
    let mut existing_all_pairs = linked_pairs.clone();
    for e in semantic_edges.iter().chain(code_scan.code_edges.iter()) {
        existing_all_pairs.insert((e.source.clone(), e.target.clone()));
        existing_all_pairs.insert((e.target.clone(), e.source.clone()));
    }
    let ticket_edge_vec =
        extract_git_ticket_edges(&cfg.root_dir, &ticket_id_to_path, &known_code, 150);
    let implements_ticket_edges = ticket_edge_vec.len();
    for e in &ticket_edge_vec {
        existing_all_pairs.insert((e.source.clone(), e.target.clone()));
        existing_all_pairs.insert((e.target.clone(), e.source.clone()));
    }
    let co_change_edge_vec =
        extract_git_co_change_edges(&cfg.root_dir, &known_all, &existing_all_pairs, 150);
    let co_change_edges = co_change_edge_vec.len();

    let mut all_edges: Vec<GraphEdge> = Vec::with_capacity(
        explicit_edges.len()
            + hebbian_edges.len()
            + semantic_edges.len()
            + code_scan.code_edges.len()
            + implements_ticket_edges
            + co_change_edges,
    );
    all_edges.extend(explicit_edges.iter().cloned());
    all_edges.extend(hebbian_edges.iter().cloned());
    all_edges.extend(semantic_edges.iter().cloned());
    all_edges.extend(code_scan.code_edges.iter().cloned());
    all_edges.extend(ticket_edge_vec);
    all_edges.extend(co_change_edge_vec);

    let mut conf_extracted = 0usize;
    let mut conf_inferred = 0usize;
    let mut conf_ambiguous = 0usize;
    for e in &all_edges {
        match e.confidence.as_str() {
            "EXTRACTED" => conf_extracted += 1,
            "AMBIGUOUS" => conf_ambiguous += 1,
            _ => conf_inferred += 1,
        }
    }

    let mut connected_any: HashSet<&str> = HashSet::new();
    for e in &all_edges {
        connected_any.insert(e.source.as_str());
        connected_any.insert(e.target.as_str());
    }

    let editorial_orphans = nodes
        .iter()
        .filter(|n| n.inbound_count == 0 && is_actionable_orphan_candidate(n))
        .count();
    let disconnected_orphans = nodes
        .iter()
        .filter(|n| {
            !connected_any.contains(n.rel_path.as_str()) && is_actionable_orphan_candidate(n)
        })
        .count();
    let superseded_edges = explicit_edges
        .iter()
        .filter(|e| e.relation == "supersedes")
        .count();

    let mut sorted_nodes = nodes.clone();
    sorted_nodes.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let mut sorted_code: Vec<CodeNode> = code_scan.code_nodes;
    sorted_code.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    let mut topo_nodes: Vec<GraphFileNode> =
        Vec::with_capacity(sorted_nodes.len() + sorted_code.len());
    for n in &sorted_nodes {
        topo_nodes.push(GraphFileNode {
            path: n.rel_path.clone(),
            kind: "doc".to_string(),
            category: n.category.clone(),
            lang: None,
            status: n.status.clone(),
            universe: n.universe.clone(),
            open_loops: n.open_loops,
            date: n.date.format("%Y-%m-%d").to_string(),
            decay_score: n.decay_score,
            title: n.title.clone(),
            inbound: n.inbound_count,
            outbound: n.outbound_resolved.len(),
            symbols: Vec::new(),
        });
    }
    for cn in &sorted_code {
        topo_nodes.push(GraphFileNode {
            path: cn.rel_path.clone(),
            kind: "code".to_string(),
            category: "code".to_string(),
            lang: Some(cn.lang.clone()),
            status: "active".to_string(),
            universe: "live".to_string(),
            open_loops: 0,
            date: cn.date.format("%Y-%m-%d").to_string(),
            decay_score: cn.decay_score,
            title: cn.title.clone(),
            inbound: cn.inbound_count,
            outbound: cn.outbound_count,
            symbols: cn.symbols.clone(),
        });
    }
    let topo_edges: Vec<GraphFileEdge> = all_edges
        .iter()
        .map(|e| GraphFileEdge {
            source: e.source.clone(),
            target: e.target.clone(),
            relation: e.relation.clone(),
            confidence: e.confidence.clone(),
            weight: e.weight,
            curvature: None,
        })
        .collect();
    let topo = analyze_topology(&topo_nodes, &topo_edges);
    for e in &mut all_edges {
        e.curvature = topo
            .edge_curvatures
            .get(&(e.source.clone(), e.target.clone()))
            .copied();
    }

    let doc_count = sorted_nodes.len();
    let code_count = sorted_code.len();
    let total_nodes = doc_count + code_count;
    let comm_count = topo.communities.len();

    let mut json_nodes: Vec<GraphNodeJson> = Vec::with_capacity(total_nodes);
    for n in &sorted_nodes {
        json_nodes.push(GraphNodeJson {
            path: n.rel_path.clone(),
            kind: "doc".to_string(),
            category: n.category.clone(),
            domain: n.domain.clone(),
            lang: None,
            title: n.title.clone(),
            date: n.date.format("%Y-%m-%d").to_string(),
            last_verified: n.last_verified.map(|d| d.format("%Y-%m-%d").to_string()),
            status: n.status.clone(),
            universe: if n.universe != "live" {
                Some(n.universe.clone())
            } else {
                None
            },
            open_loops: if n.open_loops > 0 {
                Some(n.open_loops)
            } else {
                None
            },
            inbound: n.inbound_count,
            outbound: n.outbound_resolved.len(),
            access_count: n.access_count,
            decay_score: n.decay_score,
            community: topo.node_to_comm.get(&n.rel_path).copied(),
            symbols: Vec::new(),
        });
    }
    for cn in &sorted_code {
        json_nodes.push(GraphNodeJson {
            path: cn.rel_path.clone(),
            kind: "code".to_string(),
            category: "code".to_string(),
            domain: "code".to_string(),
            lang: Some(cn.lang.clone()),
            title: cn.title.clone(),
            date: cn.date.format("%Y-%m-%d").to_string(),
            last_verified: None,
            status: "active".to_string(),
            universe: None,
            open_loops: None,
            inbound: cn.inbound_count,
            outbound: cn.outbound_count,
            access_count: 0,
            decay_score: cn.decay_score,
            community: topo.node_to_comm.get(&cn.rel_path).copied(),
            symbols: cn.symbols.clone(),
        });
    }

    let payload = GraphPayloadJson {
        generated_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        stats: GraphStatsJson {
            total_nodes,
            doc_nodes: doc_count,
            ticket_nodes,
            code_nodes: code_count,
            communities: comm_count,
            total_edges: all_edges.len(),
            explicit_edges: explicit_edges.len(),
            hebbian_edges: hebbian_edges.len(),
            semantic_knn_edges: semantic_edges.len(),
            imports_edges,
            references_code_edges,
            implements_ticket_edges,
            co_change_edges,
            confidence_counts: ConfidenceCounts {
                extracted: conf_extracted,
                inferred: conf_inferred,
                ambiguous: conf_ambiguous,
            },
            orphans: editorial_orphans,
            disconnected_orphans,
            superseded_edges,
            bottleneck_bridges: topo.curvature_bridges.len(),
            h1_holes: topo.h1_holes.len(),
            ticket_drift_holes: topo.ticket_drift_holes.len(),
        },
        nodes: json_nodes,
        edges: all_edges.clone(),
    };

    std::fs::create_dir_all(&cfg.output_dir)?;
    let graph_json = serde_json::to_string_pretty(&payload).map_err(std::io::Error::other)?;
    atomic_write(&cfg.graph_json_path(), &graph_json)?;

    // Build HUBS.md
    let mut hubs: Vec<&DocNode> = nodes.iter().collect();
    hubs.sort_by(|a, b| {
        b.inbound_count.cmp(&a.inbound_count).then_with(|| {
            b.decay_score
                .partial_cmp(&a.decay_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    hubs.truncate(25);

    let supersedes_list: Vec<&GraphEdge> = explicit_edges
        .iter()
        .filter(|e| e.relation == "supersedes")
        .collect();
    let mut lines = vec![
        "# BrainGraph Hubs, Communities & Decay Radar".to_string(),
        String::new(),
        format!("> Auto-compiled by `braingraph` on {}.", today.format("%Y-%m-%d")),
        format!(
            "> Nodes: **{}** (docs `{}`, tickets `{}`, code `{}`) · Communities: **{}** · Edges: **{}** (explicit `{}`, imports `{}`, refs_code `{}`, impl_ticket `{}`, co_change `{}`, kNN `{}`, Hebbian `{}`) · Confidence (`EXTRACTED` `{}`, `INFERRED` `{}`, `AMBIGUOUS` `{}`) · Forman-Ricci bottlenecks `{}` · H1 holes `{}` · 3-way ticket drift `{}`",
            total_nodes,
            doc_count,
            ticket_nodes,
            code_count,
            comm_count,
            all_edges.len(),
            explicit_edges.len(),
            imports_edges,
            references_code_edges,
            implements_ticket_edges,
            co_change_edges,
            semantic_edges.len(),
            hebbian_edges.len(),
            conf_extracted,
            conf_inferred,
            conf_ambiguous,
            topo.curvature_bridges.len(),
            topo.h1_holes.len(),
            topo.ticket_drift_holes.len()
        ),
        String::new(),
        "## Top Knowledge Hubs".to_string(),
        String::new(),
        "| Inbound | Decay | Category | Document |".to_string(),
        "|---:|---:|---|---|".to_string(),
    ];

    for h in hubs {
        let (stem, _) = split_stem_ext(&h.rel_path);
        let safe_title = h.title.replace('|', "/");
        lines.push(format!(
            "| {} | {:.1} | {} | `{}` ({}) |",
            h.inbound_count, h.decay_score, h.category, stem, safe_title
        ));
    }

    lines.extend([
        String::new(),
        "## Explicit Supersession Chains".to_string(),
        String::new(),
    ]);
    if supersedes_list.is_empty() {
        lines.push("_No explicit `superseded_by` chains recorded yet._".to_string());
    } else {
        for e in supersedes_list {
            lines.push(format!("- `{}` `supersedes` `{}`", e.source, e.target));
        }
    }

    lines.extend([
        String::new(),
        "## Communities (Weighted Label Propagation)".to_string(),
        String::new(),
        "| ID | Size (Docs/Code) | Cohesion | Anchor Label | Top Members |".to_string(),
        "|---:|---|---:|---|---|".to_string(),
    ]);
    for c in topo.communities.iter().take(15) {
        let safe_lbl = c.label.replace('|', "/");
        let members = c
            .top_members
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "| #{} | {} ({}/{}) | {:.2} | {} | `{}` |",
            c.id, c.size, c.doc_count, c.code_count, c.cohesion, safe_lbl, members
        ));
    }

    lines.extend([
        String::new(),
        "## Cross-Domain & Doc-to-Code Bridges".to_string(),
        String::new(),
        "| Kind | Confidence | Relation | Source | Target |".to_string(),
        "|---|---|---|---|---|".to_string(),
    ]);
    for b in topo.bridges.iter().take(20) {
        lines.push(format!(
            "| {} | `{}` | `{}` | `{}` | `{}` |",
            b.bridge_kind, b.confidence, b.relation, b.source, b.target
        ));
    }

    lines.extend([
        String::new(),
        "## Load-Bearing Bridges (Forman-Ricci Curvature < 0)".to_string(),
        String::new(),
    ]);
    if topo.curvature_bridges.is_empty() {
        lines.push("_No negative-curvature bottleneck bridges found._".to_string());
    } else {
        lines.push("| FRC | Triangles | Confidence | Relation | Source | Target |".to_string());
        lines.push("|---:|---:|---|---|---|---|".to_string());
        for cb in &topo.curvature_bridges {
            lines.push(format!(
                "| {} | {} | `{}` | `{}` | `{}` | `{}` |",
                cb.frc, cb.triangles, cb.confidence, cb.relation, cb.source, cb.target
            ));
        }
    }

    lines.extend([
        String::new(),
        "## Topological H1 Holes (Undocumented Cross-Module Couplings)".to_string(),
        String::new(),
    ]);
    if topo.h1_holes.is_empty() {
        lines.push("_No open Doc <-> Code H1 cycles detected._".to_string());
    } else {
        lines.push("| Doc A | Code B | Code C | Doc D | Code Edge |".to_string());
        lines.push("|---|---|---|---|---|".to_string());
        for h in &topo.h1_holes {
            lines.push(format!(
                "| `{}` | `{}` | `{}` | `{}` | `{}` |",
                h.doc_a, h.code_b, h.code_c, h.doc_d, h.code_relation
            ));
        }
    }

    lines.extend([
        String::new(),
        "## 3-Way Drift Radar (Tickets <-> Code <-> Docs)".to_string(),
        String::new(),
    ]);
    if topo.ticket_drift_holes.is_empty() {
        lines.push("_No 3-way Ticket <-> Code <-> Doc drift holes detected._".to_string());
    } else {
        lines.push(
            "| Drift Kind | Ticket | Code File | Linked Doc | Dates (Ticket vs Doc) |".to_string(),
        );
        lines.push("|---|---|---|---|---|".to_string());
        for td in &topo.ticket_drift_holes {
            let doc_col = td
                .doc
                .as_deref()
                .map(|d| format!("`{}`", d))
                .unwrap_or_else(|| "_none_".to_string());
            let dt_col = match td.doc_date.as_deref() {
                Some(dd) => format!("`{}` > `{}`", td.ticket_date, dd),
                None => format!("`{}`", td.ticket_date),
            };
            lines.push(format!(
                "| `{}` | `{}` | `{}` | {} | {} |",
                td.drift_kind, td.ticket, td.code, doc_col, dt_col
            ));
        }
    }

    if !sorted_code.is_empty() {
        let mut code_hubs: Vec<&CodeNode> = sorted_code.iter().collect();
        code_hubs.sort_by(|a, b| {
            (b.inbound_count + b.outbound_count).cmp(&(a.inbound_count + a.outbound_count))
        });
        code_hubs.truncate(15);
        lines.extend([
            String::new(),
            "## Code Architecture Hubs".to_string(),
            String::new(),
            "| Degree | Lang | File | Sample Symbols |".to_string(),
            "|---:|---|---|---|".to_string(),
        ]);
        for ch in code_hubs {
            let syms = ch
                .symbols
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!(
                "| {} | {} | `{}` | `{}` |",
                ch.inbound_count + ch.outbound_count,
                ch.lang,
                ch.rel_path,
                syms
            ));
        }
    }
    lines.push(String::new());

    atomic_write(&cfg.hubs_md_path(), &lines.join("\n"))?;

    Ok(BuildGraphResult {
        nodes: total_nodes,
        doc_nodes: doc_count,
        ticket_nodes,
        code_nodes: code_count,
        communities: comm_count,
        edges: all_edges.len(),
        explicit_edges: explicit_edges.len(),
        hebbian_edges: hebbian_edges.len(),
        semantic_knn_edges: semantic_edges.len(),
        imports_edges,
        references_code_edges,
        implements_ticket_edges,
        co_change_edges,
        confidence_counts: ConfidenceCounts {
            extracted: conf_extracted,
            inferred: conf_inferred,
            ambiguous: conf_ambiguous,
        },
        orphans: editorial_orphans,
        disconnected_orphans,
        bottleneck_bridges: topo.curvature_bridges.len(),
        h1_holes: topo.h1_holes.len(),
        ticket_drift_holes: topo.ticket_drift_holes.len(),
        code_nodes_out: sorted_code,
        h1_holes_out: topo.h1_holes,
        ticket_drift_out: topo.ticket_drift_holes,
    })
}
