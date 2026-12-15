//! Native privacy leak & verbatim-quote verification (`check-privacy`):
//! - Scans active docs against a whole-word `keep-out.txt` blocklist
//! - Optional `--quotes` mode checks quoted substrings `"quote" (source_key ...)` against `raw/`
//!   and detects ellipses (`...`) that drop negations or alter meaning.

use crate::config::Config;
use crate::scanner::{iter_markdown_files, rel_posix};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

static QUOTE_WITH_SRC_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#""([^"\n]{12,})"\s*\(([^)\n]+)\)"#).unwrap());
static WS_COLLAPSE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static NEGATION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(?:not|never|no|without|except|unless|cannot|can't|won't|don't|doesn't|isn't|aren't|neither|nor)\b",
    )
    .unwrap()
});

#[derive(Debug, Clone, Serialize)]
pub struct PrivacyFinding {
    pub file: String,
    pub line: usize,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct PrivacyCheckResult {
    pub passed: bool,
    pub files_scanned: usize,
    pub blocked_terms_loaded: usize,
    pub quotes_checked: usize,
    pub findings: Vec<PrivacyFinding>,
}

fn find_keep_out_path(cfg: &Config, override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
        return None;
    }
    let candidates = [
        cfg.output_dir.join("keep-out.txt"),
        cfg.root_dir.join("docs").join("keep-out.txt"),
        cfg.root_dir
            .join("wiki")
            .join("schema")
            .join("keep-out.txt"),
        cfg.root_dir.join("keep-out.txt"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn load_blocked_terms(path: &Path) -> Vec<(String, Regex)> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut compiled = Vec::new();
    for line in raw.lines() {
        let mut s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some((before, _)) = s.split_once('#') {
            s = before.trim();
        }
        if s.is_empty() {
            continue;
        }
        let pattern = format!(
            r"(?:^|[^A-Za-z0-9_])(?i:{})(?:$|[^A-Za-z0-9_])",
            regex::escape(s)
        );
        if let Ok(re) = Regex::new(&pattern) {
            compiled.push((s.to_string(), re));
        }
    }
    compiled
}

fn normalize_text(s: &str) -> String {
    WS_COLLAPSE_RE
        .replace_all(&s.to_lowercase(), " ")
        .trim()
        .to_string()
}

fn load_raw_sources(sources_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if !sources_dir.is_dir() {
        return map;
    }
    for entry in WalkDir::new(sources_dir).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        if !matches!(ext.as_str(), "md" | "txt" | "json") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(p) {
            let rel = rel_posix(sources_dir, p).to_lowercase();
            let norm = normalize_text(&raw);
            map.insert(rel, norm);
        }
    }
    map
}

fn find_matching_source<'a>(
    raw_sources: &'a HashMap<String, String>,
    source_key: &str,
) -> Option<(&'a str, &'a str)> {
    let clean_key = source_key
        .split(['[', '#', ','])
        .next()
        .unwrap_or(source_key)
        .trim()
        .trim_matches(|c| matches!(c, '`' | '\'' | '"'))
        .to_lowercase()
        .replace(['\\', ' '], "-");
    if clean_key.len() < 2 {
        return None;
    }
    for (rel, body) in raw_sources {
        let stem = Path::new(rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(rel);
        if rel == &clean_key || stem == clean_key || rel.contains(&clean_key) {
            return Some((rel.as_str(), body.as_str()));
        }
    }
    None
}

pub fn cmd_check_privacy(
    cfg: &Config,
    keep_out_override: Option<&Path>,
    check_quotes: bool,
    sources_dir_override: Option<&Path>,
) -> PrivacyCheckResult {
    let keep_out = find_keep_out_path(cfg, keep_out_override);
    let terms = keep_out
        .as_deref()
        .map(load_blocked_terms)
        .unwrap_or_default();

    let sources_root = sources_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| cfg.root_dir.join("raw"));
    let raw_sources = if check_quotes {
        load_raw_sources(&sources_root)
    } else {
        HashMap::new()
    };

    let md_files = iter_markdown_files(cfg);
    let mut files_scanned = 0usize;
    let mut quotes_checked = 0usize;
    let mut findings: Vec<PrivacyFinding> = Vec::new();

    for p in md_files {
        let rel = rel_posix(&cfg.root_dir, &p);
        let rel_low = rel.to_lowercase();
        if rel_low.ends_with("keep-out.txt") || rel_low.starts_with("raw/") {
            continue;
        }
        let Ok(raw_text) = fs::read_to_string(&p) else {
            continue;
        };
        files_scanned += 1;

        for (idx, line) in raw_text.lines().enumerate() {
            let line_no = idx + 1;
            for (term, re) in &terms {
                if re.is_match(line) {
                    findings.push(PrivacyFinding {
                        file: rel.clone(),
                        line: line_no,
                        kind: "privacy_leak".to_string(),
                        detail: format!("Matched blocked term `{}`", term),
                    });
                }
            }

            if check_quotes && !raw_sources.is_empty() {
                for cap in QUOTE_WITH_SRC_RE.captures_iter(line) {
                    let quote_raw = cap[1].trim();
                    let src_key = cap[2].trim();
                    let Some((src_rel, src_body)) = find_matching_source(&raw_sources, src_key)
                    else {
                        continue;
                    };
                    quotes_checked += 1;
                    let ellipsis_norm = quote_raw.replace('…', "...");
                    if ellipsis_norm.contains("...") {
                        let parts: Vec<String> = ellipsis_norm
                            .split("...")
                            .map(normalize_text)
                            .filter(|s| s.len() >= 4)
                            .collect();
                        if parts.len() >= 2 {
                            let first = &parts[0];
                            let last = &parts[parts.len() - 1];
                            if let Some(p1) = src_body.find(first.as_str()) {
                                let after = p1 + first.len();
                                if let Some(rel_p2) = src_body[after..].find(last.as_str()) {
                                    let omitted = &src_body[after..after + rel_p2];
                                    if let Some(neg) = NEGATION_RE.find(omitted) {
                                        findings.push(PrivacyFinding {
                                            file: rel.clone(),
                                            line: line_no,
                                            kind: "dropped_negation".to_string(),
                                            detail: format!(
                                                "Ellipsis in quote from `{}` omits negation `{}`",
                                                src_rel,
                                                neg.as_str()
                                            ),
                                        });
                                    }
                                    continue;
                                }
                            }
                            findings.push(PrivacyFinding {
                                file: rel.clone(),
                                line: line_no,
                                kind: "quote_mismatch".to_string(),
                                detail: format!(
                                    "Ellipsized quote `\"{}\"` not found in `{}`",
                                    quote_raw, src_rel
                                ),
                            });
                        }
                    } else {
                        let q_norm = normalize_text(quote_raw);
                        if !src_body.contains(q_norm.as_str()) {
                            findings.push(PrivacyFinding {
                                file: rel.clone(),
                                line: line_no,
                                kind: "quote_mismatch".to_string(),
                                detail: format!(
                                    "Verbatim quote `\"{}\"` not found in `{}`",
                                    quote_raw, src_rel
                                ),
                            });
                        }
                    }
                }
            }
        }
    }

    PrivacyCheckResult {
        passed: findings.is_empty(),
        files_scanned,
        blocked_terms_loaded: terms.len(),
        quotes_checked,
        findings,
    }
}
