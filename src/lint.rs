//! Parallel structural link & optional L1 memory budget linter.

use crate::config::Config;
use crate::scanner::{
    extract_markdown_links, iter_markdown_files, rel_posix, split_stem_ext, strip_code_spans,
    L1_MAX_BYTES, L1_MAX_LINES,
};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

#[derive(Debug, Serialize)]
pub struct L1Violation {
    pub file: String,
    pub lines: usize,
    pub bytes: u64,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct LintResult {
    pub pages_scanned: usize,
    pub broken_links: Vec<(String, String)>,
    pub l1_violations: Vec<L1Violation>,
}

impl LintResult {
    pub fn total_findings(&self) -> usize {
        self.broken_links.len() + self.l1_violations.len()
    }
}

pub fn check_l1_memory(mem_dir: Option<&Path>) -> Vec<L1Violation> {
    let mut findings = Vec::new();
    let Some(dir) = mem_dir else {
        return findings;
    };
    if !dir.is_dir() {
        return findings;
    }
    let mut paths: Vec<_> = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("md"))
        .collect();
    paths.sort();

    for p in paths {
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.eq_ignore_ascii_case("MEMORY.md") || name == "_archive-index.md" {
            continue;
        }
        let Ok(meta) = fs::metadata(&p) else {
            continue;
        };
        let bytes = meta.len();
        let Ok(text) = fs::read_to_string(&p) else {
            continue;
        };
        let lines = text.lines().count();
        if lines > L1_MAX_LINES || bytes > L1_MAX_BYTES as u64 {
            findings.push(L1Violation {
                file: name,
                lines,
                bytes,
                reason: format!("exceeds L1 cap ({}L / {}B)", L1_MAX_LINES, L1_MAX_BYTES),
            });
        }
    }
    findings
}

fn build_valid_targets(cfg: &Config, md_files: &[std::path::PathBuf]) -> HashSet<String> {
    let mut stems = HashSet::new();
    for p in md_files {
        let rel = rel_posix(&cfg.root_dir, p);
        let (no_ext, _) = split_stem_ext(&rel);
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        stems.insert(rel.to_lowercase());
        stems.insert(no_ext.to_lowercase());
        stems.insert(stem);
        for prefix in ["docs/", "wiki/", "notes/"] {
            if let Some(sub) = rel.strip_prefix(prefix) {
                let (sno_ext, _) = split_stem_ext(sub);
                stems.insert(sub.to_lowercase());
                stems.insert(sno_ext.to_lowercase());
            }
        }
    }
    for sub in cfg.code_dirs.iter().chain(cfg.docs_dirs.iter()) {
        if !sub.is_dir() {
            continue;
        }
        let walker = WalkDir::new(sub).into_iter().filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                return !cfg.exclude_dirs.contains(name.as_ref());
            }
            true
        });
        for ent in walker.flatten() {
            if ent.file_type().is_file() {
                let p = ent.path();
                let rel = rel_posix(&cfg.root_dir, p);
                let (no_ext, _) = split_stem_ext(&rel);
                stems.insert(rel.to_lowercase());
                stems.insert(no_ext.to_lowercase());
            }
        }
    }
    stems
}

pub fn run_lint(cfg: &Config) -> LintResult {
    let files = iter_markdown_files(cfg);
    let stems = build_valid_targets(cfg, &files);

    let per_file: Vec<Vec<(String, String)>> = files
        .par_iter()
        .map(|p| {
            let mut local_broken = Vec::new();
            let Ok(raw) = fs::read(p) else {
                return local_broken;
            };
            let text = String::from_utf8_lossy(&raw);
            let rel = rel_posix(&cfg.root_dir, p);
            let clean = strip_code_spans(&text);
            for target in extract_markdown_links(&rel, &clean) {
                let (no_ext, _) = split_stem_ext(&target);
                let key = no_ext.to_lowercase();
                let base = key.rsplit('/').next().unwrap_or(&key).to_string();
                let base_dash = base.replace('_', "-");
                let base_under = base.replace('-', "_");
                if !stems.contains(&target.to_lowercase())
                    && !stems.contains(&key)
                    && !stems.contains(&base)
                    && !stems.contains(&base_dash)
                    && !stems.contains(&base_under)
                {
                    local_broken.push((rel.clone(), target));
                }
            }
            local_broken
        })
        .collect();

    let mut broken_links: Vec<(String, String)> = per_file.into_iter().flatten().collect();
    broken_links.sort();

    let l1_violations = check_l1_memory(cfg.memory_dir.as_deref());
    LintResult {
        pages_scanned: files.len(),
        broken_links,
        l1_violations,
    }
}
