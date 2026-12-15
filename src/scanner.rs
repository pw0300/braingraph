//! Parallel Markdown scanner, wikilink + relative-link resolver, unit-aware claim extractor,
//! SQLite mtime cache, and embedded SQLite FTS5 full-text index (`docs_fts`).

use crate::config::Config;
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use rayon::prelude::*;
use regex::Regex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

pub const L1_MAX_LINES: usize = 40;
pub const L1_MAX_BYTES: usize = 3072;

static DEFAULT_STOPWORDS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "the",
        "and",
        "for",
        "with",
        "from",
        "that",
        "this",
        "into",
        "prd",
        "spec",
        "v1",
        "v2",
        "v3",
        "draft",
        "plan",
        "notes",
        "doc",
        "docs",
        "architecture",
        "design",
    ]
    .into_iter()
    .collect()
});

static CLAIM_STOPWORDS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "the", "and", "for", "with", "from", "that", "this", "into", "over", "per", "are", "was",
        "were", "has", "have", "had", "all", "not", "use", "using", "can", "will", "should",
        "must", "only", "than", "then", "also", "each", "any", "its", "their", "our", "you",
        "your", "out", "new", "old", "one", "two", "three", "days", "day", "weeks", "week",
        "items", "item", "stories", "story", "features", "feature", "screens", "screen", "states",
        "state", "table", "note", "section", "page", "doc",
    ]
    .into_iter()
    .collect()
});

static FENCED_CODE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)```.*?```").unwrap());
static INLINE_CODE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"`[^`\n]+`").unwrap());
static WIKI_LINK_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[\[([^\]|#]+?)(?:#[^\]|]*)?(?:\\?\|[^\]]*)?\]\]").unwrap());
static MD_LINK_TARGET_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[[^\]]+\]\(([^)\s#]+)(?:#[^)]*)?\)").unwrap());
static FM_FIELD_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([A-Za-z0-9_-]+)\s*:\s*(.*)$").unwrap());
static DATE_PREFIX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{4}-\d{2}-\d{2})").unwrap());
static WORD_LOWER_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[a-z]{3,}").unwrap());
static ALNUM_LOWER_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[a-z0-9]{3,}").unwrap());

static CODE_PATH_REF_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b[A-Za-z0-9_-]+(?:/[A-Za-z0-9_.-]+)+\.(?:py|rs|ts|tsx|js|jsx|go|ps1|sh)\b")
        .unwrap()
});
static CODE_FILE_REF_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"`([A-Za-z0-9_./-]+\.(?:py|rs|ts|tsx|js|jsx|go|ps1|sh))`").unwrap());

static CURRENCY_INR_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:(?:₹|INR\s*)\s*(\d+(?:,\d+)*(?:\.\d+)?)(?:\s*(Cr|Crores?|Lakhs?|L|LPA))?|\b(\d+(?:\.\d+)?)\s*(Cr|Crores?|Lakhs?|LPA)\b)").unwrap()
});
static CURRENCY_USD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:\$|USD\s*)\s*(\d+(?:,\d+)*(?:\.\d+)?)(?:\s*([KMB]))?").unwrap()
});
static CURRENCY_EUR_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:€|EUR\s*)\s*(\d+(?:,\d+)*(?:\.\d+)?)(?:\s*([KMB]))?").unwrap()
});
static DURATION_DAYS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(\d+(?:\.\d+)?)\s+(days?|weeks?|wks?)\b").unwrap());
static PERCENT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(\d+(?:\.\d+)?)\s*%").unwrap());
static SCOPE_COUNT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(\d+)\s+(?:committed\s+)?(items?|stories|features?|screens?|states?|endpoints?|phases?|services?)\b").unwrap()
});
static SECTION_LINE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\s*(?:#+|\d+(?:\.\d+)+\s+[A-Z])").unwrap());
static DIGIT_DOT_END_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d+\.\s*$").unwrap());
static PIPE_COLLAPSE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\|+").unwrap());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypedClaim {
    pub val: String,
    pub ctx: HashSet<String>,
    pub snip: String,
}

pub type ClaimsByDim = BTreeMap<String, Vec<TypedClaim>>;
pub type ScanOutput = (Vec<DocNode>, Vec<GraphEdge>, HashMap<String, ClaimsByDim>);

#[derive(Debug, Clone)]
pub struct DocNode {
    pub rel_path: String,
    pub domain: String,
    pub category: String,
    pub title: String,
    pub date: NaiveDate,
    pub last_verified: Option<NaiveDate>,
    pub status: String,
    pub universe: String,
    pub open_loops: usize,
    pub superseded_by: String,
    pub tags: String,
    pub size_bytes: u64,
    pub has_frontmatter: bool,
    pub outbound_raw: Vec<String>,
    pub outbound_resolved: Vec<String>,
    pub inbound_count: usize,
    pub access_count: usize,
    pub decay_score: f64,
    pub code_refs: Vec<String>,
    pub fts_body: String,
}

fn default_confidence() -> String {
    "EXTRACTED".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub relation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    #[serde(default = "default_confidence")]
    pub confidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curvature: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CoRetrievedPair {
    pub a: String,
    pub b: String,
    pub count: usize,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FileHit {
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub days: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AccessStats {
    #[serde(default)]
    pub files: HashMap<String, FileHit>,
    #[serde(default)]
    pub co_retrieved: Vec<CoRetrievedPair>,
}

pub fn strip_code_spans(text: &str) -> String {
    let no_fence = FENCED_CODE_RE.replace_all(text, "");
    INLINE_CODE_RE.replace_all(&no_fence, "").into_owned()
}

pub fn parse_frontmatter(text: &str) -> HashMap<String, String> {
    let mut fm = HashMap::new();
    if !text.starts_with("---") {
        return fm;
    }
    let rest = &text[3..];
    let end = match rest.find("\n---") {
        Some(pos) => 3 + pos,
        None => return fm,
    };
    for raw_line in text[3..end].lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(cap) = FM_FIELD_RE.captures(line) {
            let k = cap[1].trim().to_lowercase();
            let mut v = cap[2].trim().to_string();
            if v.len() >= 2
                && ((v.starts_with('"') && v.ends_with('"'))
                    || (v.starts_with('\'') && v.ends_with('\'')))
            {
                v = v[1..v.len() - 1].to_string();
            }
            fm.insert(k, v);
        }
    }
    fm
}

pub fn parse_iso_date(raw: &str) -> Option<NaiveDate> {
    let cap = DATE_PREFIX_RE.captures(raw.trim())?;
    NaiveDate::parse_from_str(&cap[1], "%Y-%m-%d").ok()
}

pub fn extract_title(text: &str, fm: &HashMap<String, String>, fallback_stem: &str) -> String {
    if let Some(t) = fm.get("title") {
        let clean = t.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        if !clean.is_empty() {
            return clean;
        }
    }
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(pos) = rest.find("\n---") {
            body = &rest[pos + 4..];
        }
    }
    for line in body.lines().take(30) {
        let s = line.trim();
        if let Some(rest) = s.strip_prefix("# ") {
            return rest.trim().to_string();
        }
    }
    fallback_stem.to_string()
}

pub fn infer_category_and_domain(rel_path: &str, fm: &HashMap<String, String>) -> (String, String) {
    let parts: Vec<&str> = rel_path.split('/').collect();
    let category = fm
        .get("category")
        .or_else(|| fm.get("para"))
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            parts.iter().find_map(|seg| {
                if matches!(
                    *seg,
                    "architecture"
                        | "specs"
                        | "projects"
                        | "areas"
                        | "resources"
                        | "archives"
                        | "meta"
                ) {
                    Some((*seg).to_string())
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| "docs".to_string());

    let domain = if parts.len() >= 3 {
        parts[parts.len() - 2].to_string()
    } else if parts.len() == 2 {
        parts[0].to_string()
    } else {
        "root".to_string()
    };

    (category, domain)
}

pub fn half_life_for(category: &str) -> f64 {
    match category {
        "projects" | "specs" | "tickets" => 90.0,
        "meta" | "architecture" => 365.0,
        "archives" => 60.0,
        _ => 180.0,
    }
}

pub fn tier_weight_for(category: &str) -> f64 {
    match category {
        "meta" | "architecture" => 20.0,
        "projects" | "specs" => 18.0,
        "tickets" => 16.0,
        "areas" => 15.0,
        "archives" => 5.0,
        _ => 12.0,
    }
}

pub fn rel_posix(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| p.to_string_lossy().replace('\\', "/"))
}

pub fn split_stem_ext(rel_posix: &str) -> (&str, Option<&str>) {
    if let Some(slash) = rel_posix.rfind('/') {
        let fname = &rel_posix[slash + 1..];
        if let Some(dot) = fname.rfind('.') {
            return (&rel_posix[..slash + 1 + dot], Some(&fname[dot + 1..]));
        }
        return (rel_posix, None);
    }
    if let Some(dot) = rel_posix.rfind('.') {
        return (&rel_posix[..dot], Some(&rel_posix[dot + 1..]));
    }
    (rel_posix, None)
}

pub fn iter_markdown_files(cfg: &Config) -> Vec<PathBuf> {
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let out_prefix = format!("{}/", cfg.output_rel);
    let sources_prefix = format!("{}/sources/", cfg.output_rel);
    for base in &cfg.docs_dirs {
        if !base.is_dir() {
            continue;
        }
        let walker = WalkDir::new(base).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                return !cfg.exclude_dirs.contains(name.as_ref());
            }
            true
        });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let rel = rel_posix(&cfg.root_dir, p);
            if rel.starts_with(&out_prefix) && !rel.starts_with(&sources_prefix) {
                continue;
            }
            if seen.insert(rel) {
                results.push(p.to_path_buf());
            }
        }
    }
    let src_dir = cfg.sources_dir();
    if src_dir.is_dir() {
        let walker = WalkDir::new(&src_dir).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                return !name.starts_with('.');
            }
            true
        });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let rel = rel_posix(&cfg.root_dir, p);
            if seen.insert(rel) {
                results.push(p.to_path_buf());
            }
        }
    }
    results.sort();
    results
}

pub fn extract_code_refs(text: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut seen = HashSet::new();
    for m in CODE_PATH_REF_RE.find_iter(text) {
        let s = m
            .as_str()
            .replace('\\', "/")
            .trim_matches(|c| c == '.' || c == '/')
            .to_string();
        if !s.is_empty() && seen.insert(s.clone()) {
            refs.push(s);
        }
    }
    for cap in CODE_FILE_REF_RE.captures_iter(text) {
        let s = cap[1]
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_string();
        if !s.is_empty() && !s.contains("...") && seen.insert(s.clone()) {
            refs.push(s);
        }
    }
    refs
}

fn normalize_relative_link(src_rel: &str, raw_target: &str) -> String {
    let clean = raw_target.trim().replace('\\', "/");
    if clean.starts_with("./") || clean.starts_with("../") {
        let base_dir = src_rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let mut parts: Vec<&str> = if base_dir.is_empty() {
            Vec::new()
        } else {
            base_dir.split('/').filter(|s| !s.is_empty()).collect()
        };
        for seg in clean.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                s => parts.push(s),
            }
        }
        return parts.join("/");
    }
    clean
}

pub fn extract_markdown_links(src_rel: &str, clean_text: &str) -> Vec<String> {
    let mut raw_links = Vec::new();
    for cap in WIKI_LINK_RE.captures_iter(clean_text) {
        let tgt = cap[1].trim().trim_end_matches('\\').replace('\\', "/");
        if !tgt.is_empty()
            && !tgt
                .chars()
                .any(|ch| matches!(ch, '<' | '>' | '{' | '}' | '…'))
        {
            raw_links.push(tgt);
        }
    }
    for cap in MD_LINK_TARGET_RE.captures_iter(clean_text) {
        let tgt = cap[1].trim();
        let low = tgt.to_lowercase();
        if tgt.is_empty()
            || low.starts_with("http://")
            || low.starts_with("https://")
            || low.starts_with("mailto:")
            || low.starts_with("file://")
            || low.starts_with('#')
        {
            continue;
        }
        if low.ends_with(".md") || !low.contains('.') {
            raw_links.push(normalize_relative_link(src_rel, tgt));
        }
    }
    raw_links
}

pub fn build_stem_lookup(nodes_paths: &[String]) -> HashMap<String, String> {
    let mut lookup = HashMap::new();
    for rel in nodes_paths {
        let (no_ext, _) = split_stem_ext(rel);
        let no_ext_low = no_ext.to_lowercase();
        let stem = no_ext_low
            .rsplit('/')
            .next()
            .unwrap_or(&no_ext_low)
            .to_string();
        lookup
            .entry(rel.to_lowercase())
            .or_insert_with(|| rel.clone());
        lookup
            .entry(no_ext_low.clone())
            .or_insert_with(|| rel.clone());
        lookup.entry(stem).or_insert_with(|| rel.clone());
        for prefix in ["docs/", "wiki/", "notes/"] {
            if let Some(sub) = rel.strip_prefix(prefix) {
                let (sno_ext, _) = split_stem_ext(sub);
                lookup
                    .entry(sub.to_lowercase())
                    .or_insert_with(|| rel.clone());
                lookup
                    .entry(sno_ext.to_lowercase())
                    .or_insert_with(|| rel.clone());
            }
        }
    }
    lookup
}

pub fn resolve_target(raw_tgt: &str, lookup: &HashMap<String, String>) -> Option<String> {
    let mut t = raw_tgt.trim().to_string();
    if let Some(cap) = WIKI_LINK_RE.captures(&t) {
        t = cap[1].trim().to_string();
    }
    let (no_ext, _) = split_stem_ext(&t);
    let key = no_ext.to_lowercase();
    let base = key.rsplit('/').next().unwrap_or(&key).to_string();
    let base_dash = base.replace('_', "-");
    let base_under = base.replace('-', "_");
    for cand in [t.to_lowercase(), key, base, base_dash, base_under] {
        if let Some(found) = lookup.get(&cand) {
            return Some(found.clone());
        }
    }
    None
}

fn format_compact_float(v: f64) -> String {
    if (v.fract()).abs() < 1e-9 {
        format!("{}", v as i64)
    } else {
        let s = format!("{:.4}", v);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn extract_typed_claims(text: &str) -> ClaimsByDim {
    let mut claims: ClaimsByDim = BTreeMap::new();
    let mut body = text;
    if let Some(rest) = text.strip_prefix("---") {
        if let Some(pos) = rest.find("\n---") {
            body = &rest[pos + 4..];
        }
    }
    let clean = strip_code_spans(body);
    let limited: String = clean.chars().take(12000).collect();

    for raw_line in limited.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("---")
            || line.starts_with("```")
            || line.starts_with('>')
            || SECTION_LINE_RE.is_match(line)
        {
            continue;
        }
        let excerpt: String = PIPE_COLLAPSE_RE
            .replace_all(line, " ")
            .trim()
            .chars()
            .take(110)
            .collect();
        let line_low = line.to_lowercase();
        let ctx: HashSet<String> = WORD_LOWER_RE
            .find_iter(&line_low)
            .map(|m| m.as_str())
            .filter(|w| !CLAIM_STOPWORDS.contains(w))
            .map(|w| w.to_string())
            .collect();

        for cap in CURRENCY_INR_RE.captures_iter(line) {
            let num = cap
                .get(1)
                .or_else(|| cap.get(3))
                .map(|m| m.as_str().replace(',', ""))
                .unwrap_or_default();
            let unit = cap
                .get(2)
                .or_else(|| cap.get(4))
                .map(|m| m.as_str().to_lowercase())
                .unwrap_or_default();
            claims
                .entry("currency_inr".to_string())
                .or_default()
                .push(TypedClaim {
                    val: format!("₹{}{}", num, unit),
                    ctx: ctx.clone(),
                    snip: excerpt.clone(),
                });
        }

        for cap in CURRENCY_USD_RE.captures_iter(line) {
            let num = cap
                .get(1)
                .map(|m| m.as_str().replace(',', ""))
                .unwrap_or_default();
            let suf = cap
                .get(2)
                .map(|m| m.as_str().to_lowercase())
                .unwrap_or_default();
            claims
                .entry("currency_usd".to_string())
                .or_default()
                .push(TypedClaim {
                    val: format!("${}{}", num, suf),
                    ctx: ctx.clone(),
                    snip: excerpt.clone(),
                });
        }

        for cap in CURRENCY_EUR_RE.captures_iter(line) {
            let num = cap
                .get(1)
                .map(|m| m.as_str().replace(',', ""))
                .unwrap_or_default();
            let suf = cap
                .get(2)
                .map(|m| m.as_str().to_lowercase())
                .unwrap_or_default();
            claims
                .entry("currency_eur".to_string())
                .or_default()
                .push(TypedClaim {
                    val: format!("€{}{}", num, suf),
                    ctx: ctx.clone(),
                    snip: excerpt.clone(),
                });
        }

        for cap in DURATION_DAYS_RE.captures_iter(line) {
            if let Ok(val) = cap[1].parse::<f64>() {
                if val <= 0.0 {
                    continue;
                }
                let unit = cap[2].to_lowercase();
                let days = if unit.starts_with('w') {
                    val * 7.0
                } else {
                    val
                };
                claims
                    .entry("duration_days".to_string())
                    .or_default()
                    .push(TypedClaim {
                        val: format!("{}d", format_compact_float(days)),
                        ctx: ctx.clone(),
                        snip: excerpt.clone(),
                    });
            }
        }

        for cap in PERCENT_RE.captures_iter(line) {
            if let Ok(v) = cap[1].parse::<f64>() {
                if v <= 1000.0 {
                    claims
                        .entry("percent".to_string())
                        .or_default()
                        .push(TypedClaim {
                            val: format!("{}%", format_compact_float(v)),
                            ctx: ctx.clone(),
                            snip: excerpt.clone(),
                        });
                }
            }
        }

        for cap in SCOPE_COUNT_RE.captures_iter(line) {
            let pre_bytes = cap.get(0).map(|m| m.start()).unwrap_or(0);
            if DIGIT_DOT_END_RE.is_match(&line[..pre_bytes]) {
                continue;
            }
            let Some(u_m) = cap.get(2) else {
                continue;
            };
            let n_str = &cap[1];
            let mut u = u_m.as_str().to_lowercase();
            if u == "stories" {
                u = "story".to_string();
            } else if u.ends_with('s') {
                u.pop();
            }
            claims
                .entry("scope_count".to_string())
                .or_default()
                .push(TypedClaim {
                    val: format!("{} {}", n_str, u),
                    ctx: ctx.clone(),
                    snip: excerpt.clone(),
                });
        }
    }

    for items in claims.values_mut() {
        let mut dedup = Vec::new();
        let mut seen = HashSet::new();
        for item in items.drain(..) {
            let snip60: String = item.snip.chars().take(60).collect();
            let sig = (item.val.clone(), snip60);
            if seen.insert(sig) {
                dedup.push(item);
                if dedup.len() >= 25 {
                    break;
                }
            }
        }
        *items = dedup;
    }

    claims
}

pub fn title_tokens(title: &str, extra_stopwords: &HashSet<String>) -> HashSet<String> {
    ALNUM_LOWER_RE
        .find_iter(&title.to_lowercase())
        .map(|m| m.as_str())
        .filter(|w| !DEFAULT_STOPWORDS.contains(w) && !extra_stopwords.contains(*w))
        .map(|w| w.to_string())
        .collect()
}

pub fn count_open_loops(text: &str, status: &str) -> usize {
    let clean = strip_code_spans(text);
    let mut cnt = 0usize;
    for line in clean.lines() {
        let t = line.trim();
        let low = t.to_lowercase();
        if t.starts_with("- [ ]") || t.starts_with("* [ ]") {
            cnt += 1;
        }
        if low.contains("pending sign-off")
            || low.contains("needs_decision")
            || low
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w == "tbd")
        {
            cnt += 1;
        }
    }
    if status.eq_ignore_ascii_case("open-decision") {
        cnt += 1;
    }
    cnt
}

#[allow(clippy::too_many_arguments)]
pub fn compute_decay_score(
    category: &str,
    status: &str,
    effective_date: NaiveDate,
    inbound_count: usize,
    has_frontmatter: bool,
    has_links_or_tags: bool,
    today: NaiveDate,
    access_count: usize,
) -> f64 {
    compute_decay_score_with_loops(
        category,
        status,
        "live",
        0,
        effective_date,
        inbound_count,
        has_frontmatter,
        has_links_or_tags,
        today,
        access_count,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compute_decay_score_with_loops(
    category: &str,
    status: &str,
    universe: &str,
    open_loops: usize,
    effective_date: NaiveDate,
    inbound_count: usize,
    has_frontmatter: bool,
    has_links_or_tags: bool,
    today: NaiveDate,
    access_count: usize,
) -> f64 {
    let age_days = (today - effective_date).num_days().max(0) as f64;
    let base_stability = half_life_for(category);
    let s_eff = base_stability * (1.0 + 0.35 * ((1 + inbound_count + access_count) as f64).ln());
    let mut recency = 40.0 * (1.0 + age_days / (9.0 * s_eff)).powf(-1.0);
    if inbound_count == 0 && access_count == 0 && age_days > 14.0 {
        recency *= 0.75;
    }
    let centrality = (inbound_count as f64 * 6.0).min(30.0);
    let usage = (((1 + access_count) as f64).ln() * 5.0).min(15.0);
    let closed_state = matches!(status, "superseded" | "retired" | "deprecated" | "archived");
    let tier = if matches!(status, "superseded" | "retired" | "deprecated") {
        0.0
    } else {
        tier_weight_for(category)
    };
    let hygiene =
        if has_frontmatter { 5.0 } else { 0.0 } + if has_links_or_tags { 5.0 } else { 0.0 };
    // Zeigarnik Effect: unresolved open-loop commitments in active live docs resist forgetting decay
    let zeigarnik_boost = if universe == "live" && !closed_state && open_loops > 0 {
        ((open_loops as f64) * 3.0).min(12.0)
    } else {
        0.0
    };
    let total = (recency + centrality + usage + tier + hygiene + zeigarnik_boost).min(100.0);
    (total * 10.0).round() / 10.0
}

pub fn load_access_stats(stats_path: &Path) -> AccessStats {
    if !stats_path.is_file() {
        return AccessStats::default();
    }
    fs::read_to_string(stats_path)
        .ok()
        .and_then(|s| serde_json::from_str::<AccessStats>(&s).ok())
        .unwrap_or_default()
}

pub fn open_db_with_fts(cache_path: &Path) -> Option<Connection> {
    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let conn = Connection::open(cache_path).ok()?;
    let _ = conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         DROP TABLE IF EXISTS files_v1;
         CREATE TABLE IF NOT EXISTS files_v2 (
            rel_path TEXT PRIMARY KEY,
            mtime_ns INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            title TEXT NOT NULL,
            date_iso TEXT NOT NULL,
            last_verified_iso TEXT,
            category TEXT NOT NULL,
            domain TEXT NOT NULL,
            status TEXT NOT NULL,
            universe TEXT NOT NULL,
            open_loops INTEGER NOT NULL,
            superseded_by TEXT NOT NULL,
            tags TEXT NOT NULL,
            has_frontmatter INTEGER NOT NULL,
            outbound_raw_json TEXT NOT NULL,
            typed_claims_json TEXT NOT NULL,
            code_refs_json TEXT NOT NULL,
            fts_body TEXT NOT NULL DEFAULT ''
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS docs_fts USING fts5(
            path UNINDEXED,
            kind UNINDEXED,
            title,
            symbols,
            body,
            tokenize='porter unicode61'
         );",
    );
    Some(conn)
}

struct CachedFileRow {
    rel_path: String,
    mtime_ns: i64,
    size_bytes: i64,
    title: String,
    date_iso: String,
    last_verified_iso: Option<String>,
    category: String,
    domain: String,
    status: String,
    universe: String,
    open_loops: usize,
    superseded_by: String,
    tags: String,
    has_frontmatter: bool,
    outbound_raw: Vec<String>,
    claims: ClaimsByDim,
    code_refs: Vec<String>,
    fts_body: String,
}

fn load_cached_rows(conn: &Connection) -> HashMap<String, CachedFileRow> {
    let mut map = HashMap::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT rel_path, mtime_ns, size_bytes, title, date_iso, last_verified_iso,
                category, domain, status, universe, open_loops, superseded_by, tags, has_frontmatter,
                outbound_raw_json, typed_claims_json, code_refs_json, fts_body
         FROM files_v2",
    ) else {
        return map;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        let out_json: String = r.get(14)?;
        let claims_json: String = r.get(15)?;
        let code_json: String = r.get(16)?;
        Ok(CachedFileRow {
            rel_path: r.get(0)?,
            mtime_ns: r.get(1)?,
            size_bytes: r.get(2)?,
            title: r.get(3)?,
            date_iso: r.get(4)?,
            last_verified_iso: r.get(5)?,
            category: r.get(6)?,
            domain: r.get(7)?,
            status: r.get(8)?,
            universe: r.get(9)?,
            open_loops: r.get::<_, i64>(10)?.max(0) as usize,
            superseded_by: r.get(11)?,
            tags: r.get(12)?,
            has_frontmatter: r.get::<_, i64>(13)? != 0,
            outbound_raw: serde_json::from_str(&out_json).unwrap_or_default(),
            claims: serde_json::from_str(&claims_json).unwrap_or_default(),
            code_refs: serde_json::from_str(&code_json).unwrap_or_default(),
            fts_body: r.get(17)?,
        })
    }) else {
        return map;
    };
    for row in rows.flatten() {
        map.insert(row.rel_path.clone(), row);
    }
    map
}

pub fn scan_docs(cfg: &Config, today: NaiveDate, populate_fts: bool) -> ScanOutput {
    let md_files = iter_markdown_files(cfg);
    let repo_rels: Vec<String> = md_files
        .iter()
        .map(|p| rel_posix(&cfg.root_dir, p))
        .collect();
    let lookup = build_stem_lookup(&repo_rels);

    let cache_path = cfg.cache_db_path();
    let mut cache_conn = open_db_with_fts(&cache_path);
    let cached_map = cache_conn
        .as_ref()
        .map(load_cached_rows)
        .unwrap_or_default();

    struct ParsedEntry {
        node: DocNode,
        claims: ClaimsByDim,
        cache_miss_row: Option<CachedFileRow>,
    }

    let entries: Vec<Option<ParsedEntry>> = md_files
        .par_iter()
        .zip(repo_rels.par_iter())
        .map(|(p, rel)| {
            let meta = fs::metadata(p).ok()?;
            let size_bytes = meta.len();
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i64)
                .unwrap_or(0);

            if let Some(c) = cached_map.get(rel) {
                if c.mtime_ns == mtime_ns && c.size_bytes == size_bytes as i64 {
                    let date = parse_iso_date(&c.date_iso).unwrap_or(today);
                    let last_verified = c.last_verified_iso.as_deref().and_then(parse_iso_date);
                    return Some(ParsedEntry {
                        node: DocNode {
                            rel_path: rel.clone(),
                            domain: c.domain.clone(),
                            category: c.category.clone(),
                            title: c.title.clone(),
                            date,
                            last_verified,
                            status: c.status.clone(),
                            universe: c.universe.clone(),
                            open_loops: c.open_loops,
                            superseded_by: c.superseded_by.clone(),
                            tags: c.tags.clone(),
                            size_bytes,
                            has_frontmatter: c.has_frontmatter,
                            outbound_raw: c.outbound_raw.clone(),
                            outbound_resolved: Vec::new(),
                            inbound_count: 0,
                            access_count: 0,
                            decay_score: 0.0,
                            code_refs: c.code_refs.clone(),
                            fts_body: c.fts_body.clone(),
                        },
                        claims: c.claims.clone(),
                        cache_miss_row: None,
                    });
                }
            }

            let raw_bytes = fs::read(p).ok()?;
            let text = String::from_utf8_lossy(&raw_bytes);
            let fm = parse_frontmatter(&text);
            let (category, domain) = infer_category_and_domain(rel, &fm);
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let title = extract_title(&text, &fm, &stem);
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let fallback_date = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| chrono::DateTime::from_timestamp(d.as_secs() as i64, 0))
                .map(|dt_utc| dt_utc.date_naive())
                .unwrap_or(today);
            let parsed_date = fm
                .get("date")
                .and_then(|d| parse_iso_date(d))
                .or_else(|| parse_iso_date(&fname))
                .unwrap_or(fallback_date);
            let last_verified = fm.get("last_verified").and_then(|d| parse_iso_date(d));
            let status = fm
                .get("status")
                .map(|s| s.to_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if category == "archives" {
                        "archived".to_string()
                    } else {
                        "active".to_string()
                    }
                });
            let universe = fm
                .get("universe")
                .map(|s| s.trim().to_lowercase())
                .filter(|s| matches!(s.as_str(), "live" | "leftover" | "ghost"))
                .unwrap_or_else(|| "live".to_string());
            let open_loops = count_open_loops(&text, &status);
            let superseded_by = fm.get("superseded_by").cloned().unwrap_or_default();
            let tags = fm.get("tags").cloned().unwrap_or_default();
            let has_frontmatter = !fm.is_empty();

            let clean_text = strip_code_spans(&text);
            let raw_links = extract_markdown_links(rel, &clean_text);
            let claims = extract_typed_claims(&text);
            let code_refs = extract_code_refs(&text);
            let fts_body: String = text.chars().take(24000).collect();

            let node = DocNode {
                rel_path: rel.clone(),
                domain: domain.clone(),
                category: category.clone(),
                title: title.clone(),
                date: parsed_date,
                last_verified,
                status: status.clone(),
                universe: universe.clone(),
                open_loops,
                superseded_by: superseded_by.clone(),
                tags: tags.clone(),
                size_bytes,
                has_frontmatter,
                outbound_raw: raw_links.clone(),
                outbound_resolved: Vec::new(),
                inbound_count: 0,
                access_count: 0,
                decay_score: 0.0,
                code_refs: code_refs.clone(),
                fts_body: fts_body.clone(),
            };

            let cache_miss_row = Some(CachedFileRow {
                rel_path: rel.clone(),
                mtime_ns,
                size_bytes: size_bytes as i64,
                title,
                date_iso: parsed_date.format("%Y-%m-%d").to_string(),
                last_verified_iso: last_verified.map(|d| d.format("%Y-%m-%d").to_string()),
                category,
                domain,
                status,
                universe,
                open_loops,
                superseded_by,
                tags,
                has_frontmatter,
                outbound_raw: raw_links,
                claims: claims.clone(),
                code_refs,
                fts_body,
            });

            Some(ParsedEntry {
                node,
                claims,
                cache_miss_row,
            })
        })
        .collect();

    let mut nodes_by_rel: BTreeMap<String, DocNode> = BTreeMap::new();
    let mut claims_by_path: HashMap<String, ClaimsByDim> = HashMap::new();
    let mut upserts: Vec<CachedFileRow> = Vec::new();
    let mut valid_rels: HashSet<String> = HashSet::new();

    for entry in entries.into_iter().flatten() {
        valid_rels.insert(entry.node.rel_path.clone());
        claims_by_path.insert(entry.node.rel_path.clone(), entry.claims);
        if let Some(row) = entry.cache_miss_row {
            upserts.push(row);
        }
        nodes_by_rel.insert(entry.node.rel_path.clone(), entry.node);
    }

    if let Some(ref mut conn) = cache_conn {
        let deleted: Vec<String> = cached_map
            .keys()
            .filter(|k| !valid_rels.contains(*k))
            .cloned()
            .collect();
        if !upserts.is_empty() || !deleted.is_empty() {
            if let Ok(tx) = conn.transaction() {
                if let Ok(mut stmt) = tx.prepare(
                    "INSERT INTO files_v2 (
                        rel_path, mtime_ns, size_bytes, title, date_iso, last_verified_iso,
                        category, domain, status, universe, open_loops, superseded_by, tags, has_frontmatter,
                        outbound_raw_json, typed_claims_json, code_refs_json, fts_body
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                     ON CONFLICT(rel_path) DO UPDATE SET
                        mtime_ns=excluded.mtime_ns,
                        size_bytes=excluded.size_bytes,
                        title=excluded.title,
                        date_iso=excluded.date_iso,
                        last_verified_iso=excluded.last_verified_iso,
                        category=excluded.category,
                        domain=excluded.domain,
                        status=excluded.status,
                        universe=excluded.universe,
                        open_loops=excluded.open_loops,
                        superseded_by=excluded.superseded_by,
                        tags=excluded.tags,
                        has_frontmatter=excluded.has_frontmatter,
                        outbound_raw_json=excluded.outbound_raw_json,
                        typed_claims_json=excluded.typed_claims_json,
                        code_refs_json=excluded.code_refs_json,
                        fts_body=excluded.fts_body",
                ) {
                    for u in &upserts {
                        let out_j = serde_json::to_string(&u.outbound_raw).unwrap_or_else(|_| "[]".into());
                        let cl_j = serde_json::to_string(&u.claims).unwrap_or_else(|_| "{}".into());
                        let cr_j = serde_json::to_string(&u.code_refs).unwrap_or_else(|_| "[]".into());
                        let _ = stmt.execute(params![
                            u.rel_path,
                            u.mtime_ns,
                            u.size_bytes,
                            u.title,
                            u.date_iso,
                            u.last_verified_iso,
                            u.category,
                            u.domain,
                            u.status,
                            u.universe,
                            u.open_loops as i64,
                            u.superseded_by,
                            u.tags,
                            if u.has_frontmatter { 1i64 } else { 0i64 },
                            out_j,
                            cl_j,
                            cr_j,
                            u.fts_body,
                        ]);
                    }
                }
                if !deleted.is_empty() {
                    if let Ok(mut del_stmt) = tx.prepare("DELETE FROM files_v2 WHERE rel_path=?1") {
                        for d in &deleted {
                            let _ = del_stmt.execute(params![d]);
                        }
                    }
                }
                let _ = tx.commit();
            }
        }

        if populate_fts {
            if let Ok(tx) = conn.transaction() {
                let _ = tx.execute("DELETE FROM docs_fts WHERE kind='doc'", []);
                if let Ok(mut ins) =
                    tx.prepare("INSERT INTO docs_fts (path, kind, title, symbols, body) VALUES (?1, 'doc', ?2, ?3, ?4)")
                {
                    for n in nodes_by_rel.values() {
                        let _ = ins.execute(params![n.rel_path, n.title, n.tags, n.fts_body]);
                    }
                }
                let _ = tx.commit();
            }
        }
    }

    let keys: Vec<String> = nodes_by_rel.keys().cloned().collect();
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();
    let mut inbound_inc: HashMap<String, usize> = HashMap::new();

    for rel in &keys {
        let node = &nodes_by_rel[rel];
        let mut resolved_targets = Vec::new();
        for raw_tgt in &node.outbound_raw {
            if let Some(target_rel) = resolve_target(raw_tgt, &lookup) {
                if &target_rel != rel {
                    resolved_targets.push(target_rel.clone());
                    let ek = (rel.clone(), target_rel.clone(), "links_to".to_string());
                    if seen_edges.insert(ek) {
                        edges.push(GraphEdge {
                            source: rel.clone(),
                            target: target_rel.clone(),
                            relation: "links_to".to_string(),
                            weight: None,
                            confidence: "EXTRACTED".to_string(),
                            curvature: None,
                        });
                        *inbound_inc.entry(target_rel).or_default() += 1;
                    }
                }
            }
        }
        resolved_targets.sort();
        resolved_targets.dedup();
        if let Some(n_mut) = nodes_by_rel.get_mut(rel) {
            n_mut.outbound_resolved = resolved_targets;
        }
        let sup_raw = nodes_by_rel[rel].superseded_by.clone();
        if !sup_raw.is_empty() {
            if let Some(sup_target) = resolve_target(&sup_raw, &lookup) {
                if &sup_target != rel {
                    let ek = (sup_target.clone(), rel.clone(), "supersedes".to_string());
                    if seen_edges.insert(ek) {
                        edges.push(GraphEdge {
                            source: sup_target,
                            target: rel.clone(),
                            relation: "supersedes".to_string(),
                            weight: None,
                            confidence: "EXTRACTED".to_string(),
                            curvature: None,
                        });
                    }
                }
            }
        }
    }

    for (tgt, cnt) in inbound_inc {
        if let Some(n) = nodes_by_rel.get_mut(&tgt) {
            n.inbound_count += cnt;
        }
    }

    let access_stats = load_access_stats(&cfg.access_stats_path());
    for node in nodes_by_rel.values_mut() {
        let eff_date = match node.last_verified {
            Some(lv) if lv > node.date => lv,
            _ => node.date,
        };
        node.access_count = access_stats
            .files
            .get(&node.rel_path)
            .map(|h| {
                // Peak-End Burst Damping: unique spaced reinforcement days cap burst hits
                if !h.days.is_empty() {
                    h.days.len()
                } else {
                    h.count
                }
            })
            .unwrap_or(0);
        node.decay_score = compute_decay_score_with_loops(
            &node.category,
            &node.status,
            &node.universe,
            node.open_loops,
            eff_date,
            node.inbound_count,
            node.has_frontmatter,
            !node.outbound_resolved.is_empty() || !node.tags.is_empty(),
            today,
            node.access_count,
        );
    }

    (nodes_by_rel.into_values().collect(), edges, claims_by_path)
}
