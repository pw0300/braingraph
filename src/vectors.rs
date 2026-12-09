//! Optional read-only QMD sqlite-vec 768-dim vector loader and parallel cosine kNN builder.

use crate::scanner::GraphEdge;
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const VECTOR_DIM: usize = 768;

/// Load L2-normalized embeddings from a QMD `index.sqlite` if present and matching `valid_paths`.
pub fn load_qmd_doc_vectors(
    qmd_db: &Path,
    valid_paths: &HashSet<String>,
) -> HashMap<String, Vec<f32>> {
    if !qmd_db.is_file() || valid_paths.is_empty() {
        return HashMap::new();
    }
    let conn = match Connection::open_with_flags(
        qmd_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(c) => c,
        Err(_) => return HashMap::new(),
    };

    let mut hash_to_rels: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut stmt = match conn.prepare("SELECT path, hash FROM documents WHERE active=1") {
            Ok(s) => s,
            Err(_) => return HashMap::new(),
        };
        let rows_res = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
        if let Ok(rows) = rows_res {
            for (raw_p, hash) in rows.flatten() {
                let norm = raw_p.replace('\\', "/");
                for cand in [
                    norm.clone(),
                    format!("docs/{}", norm),
                    format!("wiki/{}", norm),
                ] {
                    if valid_paths.contains(&cand) {
                        hash_to_rels.entry(hash.clone()).or_default().push(cand);
                        break;
                    }
                }
            }
        }
    }
    if hash_to_rels.is_empty() {
        return HashMap::new();
    }

    let mut rows_by_chunk: HashMap<i64, Vec<(String, usize)>> = HashMap::new();
    {
        let mut stmt =
            match conn.prepare("SELECT id, chunk_id, chunk_offset FROM vectors_vec_rowids") {
                Ok(s) => s,
                Err(_) => return HashMap::new(),
            };
        let rows_res = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        });
        if let Ok(rows) = rows_res {
            for (vec_id, cid_opt, off_opt) in rows.flatten() {
                let (Some(cid), Some(off)) = (cid_opt, off_opt) else {
                    continue;
                };
                if let Some((h, _)) = vec_id.rsplit_once('_') {
                    if hash_to_rels.contains_key(h) && off >= 0 {
                        rows_by_chunk
                            .entry(cid)
                            .or_default()
                            .push((h.to_string(), off as usize));
                    }
                }
            }
        }
    }
    if rows_by_chunk.is_empty() {
        return HashMap::new();
    }

    let mut sum_vecs: HashMap<String, Vec<f32>> = HashMap::new();
    let mut counts: HashMap<String, usize> = HashMap::new();

    if let Ok(mut chunk_stmt) =
        conn.prepare("SELECT vectors FROM vectors_vec_vector_chunks00 WHERE rowid=?1")
    {
        for (chunk_id, items) in rows_by_chunk {
            let Ok(blob): Result<Vec<u8>, _> = chunk_stmt.query_row([chunk_id], |r| r.get(0))
            else {
                continue;
            };
            let blob_len = blob.len();
            let byte_stride = VECTOR_DIM * 4;
            for (h, off_idx) in items {
                let byte_off = off_idx.saturating_mul(byte_stride);
                if byte_off + byte_stride > blob_len {
                    continue;
                }
                let slice = &blob[byte_off..byte_off + byte_stride];
                let entry = sum_vecs
                    .entry(h.clone())
                    .or_insert_with(|| vec![0.0f32; VECTOR_DIM]);
                for (k, bytes) in slice.as_chunks::<4>().0.iter().enumerate() {
                    entry[k] += f32::from_le_bytes(*bytes);
                }
                *counts.entry(h).or_default() += 1;
            }
        }
    }

    let mut vectors = HashMap::new();
    for (h, mut vec) in sum_vecs {
        let cnt = counts.get(&h).copied().unwrap_or(1).max(1) as f32;
        let mut sq_sum = 0.0f64;
        for x in &mut vec {
            *x /= cnt;
            sq_sum += (*x as f64) * (*x as f64);
        }
        let norm = sq_sum.sqrt();
        if norm <= 1e-6 {
            continue;
        }
        let inv = (1.0 / norm) as f32;
        for x in &mut vec {
            *x *= inv;
        }
        if let Some(rels) = hash_to_rels.get(&h) {
            for rel in rels {
                vectors.insert(rel.clone(), vec.clone());
            }
        }
    }
    vectors
}

#[inline]
pub fn cosine_dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        s += x * y;
    }
    s
}

/// Compute top-k cosine similarity edges per eligible content node in parallel.
pub fn compute_semantic_knn_edges(
    vectors: &HashMap<String, Vec<f32>>,
    existing_pairs: &HashSet<(String, String)>,
    k: usize,
    min_sim: f32,
) -> Vec<GraphEdge> {
    if vectors.len() < 2 {
        return Vec::new();
    }
    let mut eligible: Vec<&String> = vectors.keys().collect();
    eligible.sort();

    let mat: Vec<&[f32]> = eligible.iter().map(|p| vectors[*p].as_slice()).collect();
    let per_node_top: Vec<(usize, Vec<(usize, f32)>)> = (0..eligible.len())
        .into_par_iter()
        .map(|i| {
            let vi = mat[i];
            let mut sims: Vec<(usize, f32)> = (0..eligible.len())
                .filter(|&j| j != i)
                .filter_map(|j| {
                    let s = cosine_dot(vi, mat[j]);
                    if s >= min_sim {
                        Some((j, s))
                    } else {
                        None
                    }
                })
                .collect();
            sims.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            sims.truncate(k + 15);
            (i, sims)
        })
        .collect();

    let mut seen = existing_pairs.clone();
    let mut edges = Vec::new();
    for (i, cands) in per_node_top {
        let src = eligible[i];
        let mut added = 0;
        for (j, score) in cands {
            let tgt = eligible[j];
            if src == tgt
                || seen.contains(&(src.clone(), tgt.clone()))
                || seen.contains(&(tgt.clone(), src.clone()))
            {
                continue;
            }
            seen.insert((src.clone(), tgt.clone()));
            seen.insert((tgt.clone(), src.clone()));
            let conf = if score >= 0.80 {
                "INFERRED"
            } else {
                "AMBIGUOUS"
            }
            .to_string();
            edges.push(GraphEdge {
                source: src.clone(),
                target: tgt.clone(),
                relation: "semantic_knn".to_string(),
                weight: Some(((score as f64) * 1000.0).round() / 1000.0),
                confidence: conf,
                curvature: None,
            });
            added += 1;
            if added >= k {
                break;
            }
        }
    }
    edges
}
