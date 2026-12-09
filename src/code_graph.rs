//! Parallel multi-language code scanner extracting symbols, Code->Code `imports` (EXTRACTED),
//! Doc->Code `references_code` (INFERRED), and updating `docs_fts` for code files.

use crate::config::Config;
use crate::scanner::{open_db_with_fts, rel_posix, DocNode, GraphEdge};
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use rayon::prelude::*;
use regex::Regex;
use rusqlite::params;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

const MAX_CODE_FILE_BYTES: u64 = 512 * 1024;
const MAX_SYMBOLS_PER_FILE: usize = 40;

static PY_DEF_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?:async\s+)?def\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap());
static PY_CLASS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^class\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap());
static PY_IMPORT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*import\s+([A-Za-z0-9_.,\s]+)").unwrap());
static PY_FROM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*from\s+([A-Za-z0-9_.]+)\s+import\b").unwrap());

static RS_FN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()
});
static RS_TYPE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|trait|mod)\s+([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap()
});
static RS_MOD_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z0-9_]+)\s*;").unwrap());
static RS_USE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+(?:crate|super)::([A-Za-z0-9_]+)").unwrap()
});

static JS_SYM_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?(?:function|class|interface|type)\s+([A-Za-z_][A-Za-z0-9_]*)")
        .unwrap()
});
static JS_CONST_FN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:export\s+)?const\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(?:async\s+)?\(").unwrap()
});
static JS_IMPORT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?:from\s+|require\(\s*|import\s*\(\s*)['"]([^'"]+)['"]"#).unwrap());

static GO_FN_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*func\s+(?:\([^)]+\)\s*)?([A-Za-z_][A-Za-z0-9_]*)").unwrap());
static GO_TYPE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*type\s+([A-Za-z_][A-Za-z0-9_]*)\s+(?:struct|interface)\b").unwrap()
});
static GO_IMPORT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^\s*(?:[A-Za-z_][A-Za-z0-9_]*\s+)?"([^"]+)""#).unwrap());

static SH_FN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:function\s+)?([A-Za-z_][A-Za-z0-9_-]*)\s*\(\s*\)\s*\{").unwrap()
});
static PS_FN_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^\s*function\s+([A-Za-z0-9_-]+)").unwrap());

#[derive(Debug, Clone)]
pub struct CodeNode {
    pub rel_path: String,
    pub lang: String,
    pub title: String,
    pub date: NaiveDate,
    pub size_bytes: u64,
    pub symbols: Vec<String>,
    pub raw_imports: Vec<String>,
    pub inbound_count: usize,
    pub outbound_count: usize,
    pub decay_score: f64,
    pub fts_body: String,
}

pub struct CodeScanResult {
    pub code_nodes: Vec<CodeNode>,
    pub code_edges: Vec<GraphEdge>,
}

fn lang_for_ext(ext: &str) -> Option<&'static str> {
    match ext.to_lowercase().as_str() {
        "py" => Some("python"),
        "rs" => Some("rust"),
        "ts" | "tsx" => Some("typescript"),
        "js" | "jsx" => Some("javascript"),
        "go" => Some("go"),
        "ps1" => Some("powershell"),
        "sh" => Some("shell"),
        _ => None,
    }
}

fn collect_code_files(cfg: &Config) -> Vec<(PathBuf, String, &'static str)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for base in &cfg.code_dirs {
        if !base.is_dir() {
            continue;
        }
        let walker = WalkDir::new(base).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                if cfg.exclude_dirs.contains(name.as_ref()) || name.starts_with('.') {
                    return false;
                }
            }
            true
        });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
            let Some(lang) = lang_for_ext(ext) else {
                continue;
            };
            if let Ok(meta) = entry.metadata() {
                if meta.len() > MAX_CODE_FILE_BYTES {
                    continue;
                }
            }
            let rel = rel_posix(&cfg.root_dir, p);
            if seen.insert(rel.clone()) {
                out.push((p.to_path_buf(), rel, lang));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn extract_symbols_and_imports(text: &str, lang: &str) -> (Vec<String>, Vec<String>) {
    let mut symbols = Vec::new();
    let mut sym_seen = HashSet::new();
    let mut imports = Vec::new();
    let mut imp_seen = HashSet::new();

    let mut push_sym = |s: &str| {
        if symbols.len() < MAX_SYMBOLS_PER_FILE && sym_seen.insert(s.to_string()) {
            symbols.push(s.to_string());
        }
    };
    let mut push_imp = |s: &str| {
        let clean = s.trim();
        if !clean.is_empty() && imp_seen.insert(clean.to_string()) {
            imports.push(clean.to_string());
        }
    };

    for line in text.lines() {
        match lang {
            "python" => {
                if let Some(cap) = PY_CLASS_RE.captures(line) {
                    push_sym(&cap[1]);
                } else if let Some(cap) = PY_DEF_RE.captures(line) {
                    push_sym(&cap[1]);
                }
                if let Some(cap) = PY_FROM_RE.captures(line) {
                    push_imp(&cap[1]);
                } else if let Some(cap) = PY_IMPORT_RE.captures(line) {
                    for part in cap[1].split(',') {
                        let mod_name = part.split_whitespace().next().unwrap_or("");
                        push_imp(mod_name);
                    }
                }
            }
            "rust" => {
                if let Some(cap) = RS_FN_RE.captures(line) {
                    push_sym(&cap[1]);
                } else if let Some(cap) = RS_TYPE_RE.captures(line) {
                    push_sym(&cap[1]);
                }
                if let Some(cap) = RS_MOD_RE.captures(line) {
                    push_imp(&format!("mod:{}", &cap[1]));
                } else if let Some(cap) = RS_USE_RE.captures(line) {
                    push_imp(&format!("crate:{}", &cap[1]));
                }
            }
            "typescript" | "javascript" => {
                if let Some(cap) = JS_SYM_RE.captures(line) {
                    push_sym(&cap[1]);
                } else if let Some(cap) = JS_CONST_FN_RE.captures(line) {
                    push_sym(&cap[1]);
                }
                for cap in JS_IMPORT_RE.captures_iter(line) {
                    push_imp(&cap[1]);
                }
            }
            "go" => {
                if let Some(cap) = GO_FN_RE.captures(line) {
                    push_sym(&cap[1]);
                } else if let Some(cap) = GO_TYPE_RE.captures(line) {
                    push_sym(&cap[1]);
                }
                if let Some(cap) = GO_IMPORT_RE.captures(line) {
                    push_imp(&cap[1]);
                }
            }
            "powershell" => {
                if let Some(cap) = PS_FN_RE.captures(line) {
                    push_sym(&cap[1]);
                }
            }
            "shell" => {
                if let Some(cap) = SH_FN_RE.captures(line) {
                    push_sym(&cap[1]);
                }
            }
            _ => {}
        }
    }
    (symbols, imports)
}

fn normalize_posix_join(base_dir: &str, rel_spec: &str) -> String {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel_spec.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn resolve_code_import(
    src_rel: &str,
    lang: &str,
    spec: &str,
    code_dirs: &[String],
    code_set: &HashSet<String>,
    by_basename: &HashMap<String, Vec<String>>,
) -> Option<String> {
    let src_dir = src_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    match lang {
        "python" => {
            let trimmed = spec.trim_start_matches('.');
            if trimmed.is_empty() {
                return None;
            }
            let slash = trimmed.replace('.', "/");
            let mut cands = vec![
                format!("{}/{}.py", src_dir, slash),
                format!("{}.py", slash),
                format!("{}/{}/__init__.py", src_dir, slash),
                format!("{}/__init__.py", slash),
            ];
            for cd in code_dirs {
                cands.push(format!("{}/{}.py", cd, slash));
                cands.push(format!("{}/{}/__init__.py", cd, slash));
            }
            for c in cands {
                if code_set.contains(&c) && c != src_rel {
                    return Some(c);
                }
            }
            let leaf = trimmed.rsplit('.').next().unwrap_or(trimmed);
            let py_name = format!("{}.py", leaf);
            if let Some(hits) = by_basename.get(&py_name) {
                if hits.len() == 1 && hits[0] != src_rel {
                    return Some(hits[0].clone());
                }
            }
            None
        }
        "rust" => {
            if let Some(m) = spec.strip_prefix("mod:") {
                for c in [
                    format!("{}/{}.rs", src_dir, m),
                    format!("{}/{}/mod.rs", src_dir, m),
                ] {
                    if code_set.contains(&c) && c != src_rel {
                        return Some(c);
                    }
                }
            } else if let Some(m) = spec.strip_prefix("crate:") {
                let crate_src = if let Some((prefix, _)) = src_rel.split_once("/src/") {
                    format!("{}/src", prefix)
                } else {
                    "src".to_string()
                };
                for c in [
                    format!("{}/{}.rs", crate_src, m),
                    format!("{}/{}/mod.rs", crate_src, m),
                    format!("{}/{}.rs", src_dir, m),
                ] {
                    if code_set.contains(&c) && c != src_rel {
                        return Some(c);
                    }
                }
            }
            None
        }
        "typescript" | "javascript" => {
            if !spec.starts_with('.') {
                return None;
            }
            let joined = normalize_posix_join(src_dir, spec);
            for c in [
                joined.clone(),
                format!("{}.ts", joined),
                format!("{}.tsx", joined),
                format!("{}.js", joined),
                format!("{}.jsx", joined),
                format!("{}/index.ts", joined),
                format!("{}/index.tsx", joined),
                format!("{}/index.js", joined),
            ] {
                if code_set.contains(&c) && c != src_rel {
                    return Some(c);
                }
            }
            None
        }
        _ => None,
    }
}

fn resolve_doc_code_ref(
    raw_ref: &str,
    code_set: &HashSet<String>,
    by_basename: &HashMap<String, Vec<String>>,
) -> Option<String> {
    let clean = raw_ref.trim().replace('\\', "/");
    if code_set.contains(&clean) {
        return Some(clean);
    }
    let suffix = format!("/{}", clean);
    let mut suffix_matches: Vec<&String> =
        code_set.iter().filter(|p| p.ends_with(&suffix)).collect();
    if suffix_matches.len() == 1 {
        return Some(suffix_matches.remove(0).clone());
    }
    let fname = clean.rsplit('/').next().unwrap_or(&clean);
    if let Some(hits) = by_basename.get(fname) {
        if hits.len() == 1 {
            return Some(hits[0].clone());
        }
    }
    None
}

/// Scan repo code files and emit code nodes, `imports` (EXTRACTED), and `references_code` (INFERRED).
pub fn scan_code_graph(
    cfg: &Config,
    doc_nodes: &[DocNode],
    today: NaiveDate,
    populate_fts: bool,
) -> CodeScanResult {
    let files = collect_code_files(cfg);
    let mut parsed: Vec<CodeNode> = files
        .par_iter()
        .filter_map(|(path, rel, lang)| {
            let meta = fs::metadata(path).ok()?;
            let size_bytes = meta.len();
            let date = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| chrono::DateTime::from_timestamp(d.as_secs() as i64, 0))
                .map(|dt| dt.date_naive())
                .unwrap_or(today);
            let raw = fs::read(path).ok()?;
            let text = String::from_utf8_lossy(&raw);
            let (symbols, raw_imports) = extract_symbols_and_imports(&text, lang);
            let fts_body: String = text.chars().take(16000).collect();
            Some(CodeNode {
                rel_path: rel.clone(),
                lang: (*lang).to_string(),
                title: rel.clone(),
                date,
                size_bytes,
                symbols,
                raw_imports,
                inbound_count: 0,
                outbound_count: 0,
                decay_score: 0.0,
                fts_body,
            })
        })
        .collect();

    let mut nodes_by_rel: BTreeMap<String, CodeNode> = BTreeMap::new();
    let mut code_set: HashSet<String> = HashSet::new();
    let mut by_basename: HashMap<String, Vec<String>> = HashMap::new();
    for n in parsed.drain(..) {
        code_set.insert(n.rel_path.clone());
        let fname = n
            .rel_path
            .rsplit('/')
            .next()
            .unwrap_or(&n.rel_path)
            .to_string();
        by_basename
            .entry(fname)
            .or_default()
            .push(n.rel_path.clone());
        nodes_by_rel.insert(n.rel_path.clone(), n);
    }

    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();

    let keys: Vec<String> = nodes_by_rel.keys().cloned().collect();
    for src in &keys {
        let lang = nodes_by_rel[src].lang.clone();
        let raw_imps = nodes_by_rel[src].raw_imports.clone();
        let mut resolved_targets = Vec::new();
        for imp in &raw_imps {
            if let Some(tgt) = resolve_code_import(
                src,
                &lang,
                imp,
                &cfg.code_dir_names,
                &code_set,
                &by_basename,
            ) {
                let ek = (src.clone(), tgt.clone(), "imports".to_string());
                if seen_edges.insert(ek) {
                    resolved_targets.push(tgt.clone());
                    edges.push(GraphEdge {
                        source: src.clone(),
                        target: tgt,
                        relation: "imports".to_string(),
                        weight: Some(1.0),
                        confidence: "EXTRACTED".to_string(),
                        curvature: None,
                    });
                }
            }
        }
        if let Some(n) = nodes_by_rel.get_mut(src) {
            n.outbound_count = resolved_targets.len();
        }
        for tgt in resolved_targets {
            if let Some(n) = nodes_by_rel.get_mut(&tgt) {
                n.inbound_count += 1;
            }
        }
    }

    for dn in doc_nodes {
        for cr in &dn.code_refs {
            if let Some(tgt) = resolve_doc_code_ref(cr, &code_set, &by_basename) {
                let ek = (
                    dn.rel_path.clone(),
                    tgt.clone(),
                    "references_code".to_string(),
                );
                if seen_edges.insert(ek) {
                    edges.push(GraphEdge {
                        source: dn.rel_path.clone(),
                        target: tgt.clone(),
                        relation: "references_code".to_string(),
                        weight: Some(0.65),
                        confidence: "INFERRED".to_string(),
                        curvature: None,
                    });
                    if let Some(cn) = nodes_by_rel.get_mut(&tgt) {
                        cn.inbound_count += 1;
                    }
                }
            }
        }
    }

    for n in nodes_by_rel.values_mut() {
        let age_days = (today - n.date).num_days().max(0) as f64;
        let recency = 40.0 * (-age_days / 180.0).exp();
        let centrality = ((n.inbound_count + n.outbound_count) as f64 * 5.0).min(30.0);
        let sym_bonus = if !n.symbols.is_empty() { 15.0 } else { 5.0 };
        n.decay_score = ((recency + centrality + sym_bonus).min(100.0) * 10.0).round() / 10.0;
    }

    if populate_fts {
        if let Some(mut conn) = open_db_with_fts(&cfg.cache_db_path()) {
            if let Ok(tx) = conn.transaction() {
                let _ = tx.execute("DELETE FROM docs_fts WHERE kind='code'", []);
                if let Ok(mut ins) = tx.prepare(
                    "INSERT INTO docs_fts (path, kind, title, symbols, body) VALUES (?1, 'code', ?2, ?3, ?4)",
                ) {
                    for cn in nodes_by_rel.values() {
                        let syms = cn.symbols.join(" ");
                        let _ = ins.execute(params![cn.rel_path, cn.title, syms, cn.fts_body]);
                    }
                }
                let _ = tx.commit();
            }
        }
    }

    CodeScanResult {
        code_nodes: nodes_by_rel.into_values().collect(),
        code_edges: edges,
    }
}
