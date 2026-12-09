//! Day-1 table-stakes ergonomics: `remember` (instant Markdown note + FTS5 upsert)
//! and `forget` (non-destructive status retirement/supersession + immediate graph update).

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::scanner::{open_db_with_fts, parse_frontmatter, rel_posix};
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use walkdir::WalkDir;

static SLUG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9-]+").unwrap());
static WORD_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Za-z0-9_-]{3,}").unwrap());
static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());

#[derive(Debug, Serialize)]
pub struct RememberResult {
    pub status: String,
    pub path: String,
    pub title: String,
    pub fts_updated: bool,
}

#[derive(Debug, Serialize)]
pub struct ForgetResult {
    pub status: String,
    pub path: String,
    pub new_status: String,
    pub graph_updated: bool,
}

fn slugify(raw: &str, max_len: usize) -> String {
    let low = raw.to_lowercase();
    let s = SLUG_RE.replace_all(&low, "-");
    let trimmed = s
        .trim_matches('-')
        .chars()
        .take(max_len)
        .collect::<String>();
    if trimmed.is_empty() {
        "note".to_string()
    } else {
        trimmed
    }
}

fn derive_topic(fact: &str, topic: Option<&str>) -> String {
    if let Some(t) = topic {
        let clean = t.trim();
        if !clean.is_empty() {
            return clean.to_string();
        }
    }
    let words: Vec<&str> = WORD_RE
        .find_iter(fact)
        .map(|m| m.as_str())
        .take(5)
        .collect();
    if words.is_empty() {
        "Quick Note".to_string()
    } else {
        words.join(" ")
    }
}

fn upsert_doc_fts(cfg: &Config, rel_path: &str, title: &str, tags: &str, body: &str) -> bool {
    let Some(mut conn) = open_db_with_fts(&cfg.cache_db_path()) else {
        return false;
    };
    let Ok(tx) = conn.transaction() else {
        return false;
    };
    let _ = tx.execute(
        "DELETE FROM docs_fts WHERE path = ?1 AND kind = 'doc'",
        params![rel_path],
    );
    let ok = tx
        .execute(
            "INSERT INTO docs_fts (path, kind, title, symbols, body) VALUES (?1, 'doc', ?2, ?3, ?4)",
            params![rel_path, title, tags, body.chars().take(24000).collect::<String>()],
        )
        .is_ok();
    let _ = tx.commit();
    ok
}

pub fn memories_dir_for(cfg: &Config) -> PathBuf {
    let first_doc = &cfg.docs_dirs[0];
    if first_doc == &cfg.root_dir {
        cfg.output_dir.join("memories")
    } else {
        first_doc.join("memories")
    }
}

/// Write or append a memory fact cleanly to Markdown + immediately update SQLite FTS5.
pub fn cmd_remember(
    cfg: &Config,
    fact: &str,
    topic: Option<&str>,
    tags: &[String],
    today: NaiveDate,
) -> Result<RememberResult, String> {
    let clean_fact = WS_RE.replace_all(fact, " ").trim().to_string();
    if clean_fact.is_empty() {
        return Err("`fact` must not be empty".to_string());
    }

    let title = derive_topic(&clean_fact, topic);
    let slug = slugify(&title, 60);
    let mem_dir = memories_dir_for(cfg);
    fs::create_dir_all(&mem_dir).map_err(|e| e.to_string())?;
    let target = mem_dir.join(format!("{}.md", slug));
    let rel_path = rel_posix(&cfg.root_dir, &target);

    let mut clean_tags: Vec<String> = vec!["memory".to_string()];
    for t in tags {
        let tc = t.trim().to_lowercase();
        if !tc.is_empty() && !clean_tags.contains(&tc) {
            clean_tags.push(tc);
        }
    }
    let tags_csv = clean_tags.join(", ");

    let (status, full_text) = if target.is_file() {
        let prev = fs::read_to_string(&target).map_err(|e| e.to_string())?;
        if prev.to_lowercase().contains(&clean_fact.to_lowercase()) {
            let fts_ok = upsert_doc_fts(cfg, &rel_path, &title, &tags_csv, &prev);
            return Ok(RememberResult {
                status: "noop".to_string(),
                path: rel_path,
                title,
                fts_updated: fts_ok,
            });
        }
        let updated = format!(
            "{}\n- **{}:** {}\n",
            prev.trim_end(),
            today.format("%Y-%m-%d"),
            clean_fact
        );
        ("appended".to_string(), updated)
    } else {
        let doc = format!(
            "---\n\
             date: {d}\n\
             last_verified: {d}\n\
             type: memory\n\
             category: memory\n\
             status: active\n\
             tags: [{tags}]\n\
             title: {title}\n\
             ---\n\n\
             # {title}\n\n\
             - **{d}:** {fact}\n",
            d = today.format("%Y-%m-%d"),
            tags = tags_csv,
            title = title,
            fact = clean_fact,
        );
        ("created".to_string(), doc)
    };

    atomic_write(&target, &full_text).map_err(|e| e.to_string())?;
    let fts_updated = upsert_doc_fts(cfg, &rel_path, &title, &tags_csv, &full_text);

    Ok(RememberResult {
        status,
        path: rel_path,
        title,
        fts_updated,
    })
}

fn resolve_doc_file(cfg: &Config, query: &str) -> Option<PathBuf> {
    let q = query.trim().replace('\\', "/").to_lowercase();
    if q.is_empty() {
        return None;
    }
    let exact = cfg.root_dir.join(query.trim());
    if exact.is_file() {
        return Some(exact);
    }

    let mut cands = Vec::new();
    for base in cfg.docs_dirs.iter().chain(std::iter::once(&cfg.output_dir)) {
        if !base.is_dir() {
            continue;
        }
        for e in WalkDir::new(base)
            .into_iter()
            .filter_entry(|d| {
                d.depth() == 0
                    || !d.file_type().is_dir()
                    || !cfg
                        .exclude_dirs
                        .contains(d.file_name().to_string_lossy().as_ref())
            })
            .flatten()
        {
            if e.file_type().is_file()
                && e.path().extension().and_then(|s| s.to_str()) == Some("md")
            {
                cands.push(e.path().to_path_buf());
            }
        }
    }
    cands.sort();

    if let Some(p) = cands
        .iter()
        .find(|p| rel_posix(&cfg.root_dir, p).to_lowercase() == q)
    {
        return Some(p.clone());
    }
    if let Some(p) = cands.iter().find(|p| {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        stem == q.trim_end_matches(".md")
    }) {
        return Some(p.clone());
    }
    cands
        .into_iter()
        .find(|p| rel_posix(&cfg.root_dir, p).to_lowercase().contains(&q))
}

fn upsert_frontmatter_status(
    raw: &str,
    new_status: &str,
    superseded_by: Option<&str>,
    audit_line: &str,
) -> String {
    if let Some(rest) = raw.strip_prefix("---") {
        if let Some(pos) = rest.find("\n---") {
            let head = &rest[..pos];
            let body = &rest[pos + 4..];
            let mut new_head_lines: Vec<String> = Vec::new();
            let mut saw_status = false;
            let mut saw_sup = false;
            for ln in head.lines() {
                let trim = ln.trim().to_lowercase();
                if trim.starts_with("status:") {
                    new_head_lines.push(format!("status: {}", new_status));
                    saw_status = true;
                } else if trim.starts_with("superseded_by:") {
                    if let Some(sb) = superseded_by {
                        new_head_lines.push(format!("superseded_by: {}", sb));
                    }
                    saw_sup = true;
                } else {
                    new_head_lines.push(ln.to_string());
                }
            }
            if !saw_status {
                new_head_lines.push(format!("status: {}", new_status));
            }
            if !saw_sup {
                if let Some(sb) = superseded_by {
                    new_head_lines.push(format!("superseded_by: {}", sb));
                }
            }
            return format!(
                "---{}\n---{}\n\n{}\n",
                new_head_lines.join("\n"),
                body.trim_end(),
                audit_line
            );
        }
    }
    format!(
        "---\nstatus: {}\n{}---\n\n{}\n\n{}\n",
        new_status,
        superseded_by
            .map(|s| format!("superseded_by: {}\n", s))
            .unwrap_or_default(),
        raw.trim_end(),
        audit_line
    )
}

/// Non-destructively mark a memory/doc `retired` or `superseded` and update `graph.json` immediately.
pub fn cmd_forget(
    cfg: &Config,
    target: &str,
    reason: &str,
    superseded_by: Option<&str>,
    today: NaiveDate,
) -> Result<ForgetResult, String> {
    let path = resolve_doc_file(cfg, target)
        .ok_or_else(|| format!("document matching '{}' not found", target))?;
    let rel_path = rel_posix(&cfg.root_dir, &path);
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let fm = parse_frontmatter(&raw);

    let clean_sup = superseded_by.map(str::trim).filter(|s| !s.is_empty());
    let new_status = if clean_sup.is_some() {
        "superseded"
    } else {
        "retired"
    };

    if fm.get("status").map(|s| s.to_lowercase()).as_deref() == Some(new_status)
        && clean_sup.is_none()
    {
        return Ok(ForgetResult {
            status: "noop".to_string(),
            path: rel_path,
            new_status: new_status.to_string(),
            graph_updated: false,
        });
    }

    let why = if reason.trim().is_empty() {
        "Marked stale via braingraph forget".to_string()
    } else {
        reason.trim().to_string()
    };
    let audit_line = format!(
        "> **{} ({}):** {}",
        if new_status == "superseded" {
            "Superseded"
        } else {
            "Retired"
        },
        today.format("%Y-%m-%d"),
        why
    );
    let updated = upsert_frontmatter_status(&raw, new_status, clean_sup, &audit_line);
    atomic_write(&path, &updated).map_err(|e| e.to_string())?;

    let mut graph_updated = false;
    let gp = cfg.graph_json_path();
    if gp.is_file() {
        if let Ok(graw) = fs::read_to_string(&gp) {
            if let Ok(mut gval) = serde_json::from_str::<Value>(&graw) {
                if let Some(nodes) = gval.get_mut("nodes").and_then(|v| v.as_array_mut()) {
                    for n in nodes {
                        if n.get("path").and_then(|p| p.as_str()) == Some(rel_path.as_str()) {
                            if let Some(obj) = n.as_object_mut() {
                                obj.insert(
                                    "status".to_string(),
                                    Value::String(new_status.to_string()),
                                );
                                graph_updated = true;
                            }
                        }
                    }
                }
                if graph_updated {
                    if let Ok(ser) = serde_json::to_string_pretty(&gval) {
                        let _ = atomic_write(&gp, &ser);
                    }
                }
            }
        }
    }

    Ok(ForgetResult {
        status: "updated".to_string(),
        path: rel_path,
        new_status: new_status.to_string(),
        graph_updated,
    })
}
