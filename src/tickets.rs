//! Generic Read-Only Tickets <-> Docs <-> Code sync adapters
//! (Jira REST/ADF, Linear GraphQL JSON, GitHub CLI/REST JSON, and Generic JSON)
//! writing Markdown snapshots into `.braingraph/sources/<provider>/`.

use crate::atomic::atomic_write;
use crate::config::Config;
use crate::scanner::{open_db_with_fts, rel_posix};
use chrono::NaiveDate;
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::params;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use walkdir::WalkDir;

static SANITIZE_ID_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^A-Za-z0-9_-]+").unwrap());
static GH_DUP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:duplicate\s+of|superseded\s+by)\s+#(\d+)\b").unwrap());
static ISO_DATE_PREFIX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{4}-\d{2}-\d{2})").unwrap());

#[derive(Debug, Clone, Serialize)]
pub struct TicketRecord {
    pub id: String,
    pub provider: String,
    pub title: String,
    pub raw_status: String,
    pub lifecycle_status: String,
    pub updated: String,
    pub url: String,
    pub labels: Vec<String>,
    pub superseded_by: Option<String>,
    pub related_tickets: Vec<String>,
    pub body: String,
}

#[derive(Debug, Serialize)]
pub struct SyncResult {
    pub provider: String,
    pub source: String,
    pub synced: usize,
    pub created: usize,
    pub updated: usize,
    pub retired_or_superseded: usize,
    pub output_dir: String,
    pub refreshed: bool,
    pub files: Vec<String>,
}

pub fn sanitize_ticket_id(raw: &str) -> String {
    let up = raw.trim().to_uppercase();
    let cleaned = SANITIZE_ID_RE.replace_all(&up, "-");
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "TICKET".to_string()
    } else {
        trimmed
    }
}

fn extract_iso_date(raw: &str, fallback: NaiveDate) -> String {
    if let Some(cap) = ISO_DATE_PREFIX_RE.captures(raw.trim()) {
        if let Some(m) = cap.get(1) {
            return m.as_str().to_string();
        }
    }
    fallback.format("%Y-%m-%d").to_string()
}

pub fn normalize_lifecycle_status(
    raw_status: &str,
    extra_reason: Option<&str>,
    state_type: Option<&str>,
    superseded_by: Option<&str>,
) -> String {
    if superseded_by.is_some() {
        return "superseded".to_string();
    }
    let st_low = raw_status.trim().to_lowercase();
    let rs_low = extra_reason.unwrap_or("").trim().to_lowercase();
    let ty_low = state_type.unwrap_or("").trim().to_lowercase();

    for probe in [&st_low, &rs_low, &ty_low] {
        if probe.contains("duplicate") || probe.contains("supersed") {
            return "superseded".to_string();
        }
        if matches!(
            probe.as_str(),
            "won't do"
                | "wont do"
                | "won't fix"
                | "wontfix"
                | "cancelled"
                | "canceled"
                | "rejected"
                | "obsolete"
                | "not_planned"
                | "not planned"
                | "declined"
        ) {
            return "retired".to_string();
        }
    }
    "active".to_string()
}

fn extract_adf_text(val: &Value, out: &mut String) {
    match val {
        Value::String(s) => out.push_str(s),
        Value::Array(arr) => {
            for item in arr {
                extract_adf_text(item, out);
            }
        }
        Value::Object(map) => {
            let ntype = map.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if ntype == "hardBreak" {
                out.push('\n');
                return;
            }
            if let Some(Value::String(txt)) = map.get("text") {
                out.push_str(txt);
            }
            if let Some(content) = map.get("content") {
                extract_adf_text(content, out);
            }
            if matches!(
                ntype,
                "paragraph" | "heading" | "listItem" | "blockquote" | "codeBlock" | "tableRow"
            ) && !out.ends_with('\n')
            {
                out.push('\n');
            }
        }
        _ => {}
    }
}

fn jira_description_to_text(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.trim().to_string(),
        Some(other) => {
            let mut buf = String::new();
            extract_adf_text(other, &mut buf);
            buf.trim().to_string()
        }
    }
}

pub fn parse_jira_json(val: &Value, today: NaiveDate) -> Result<Vec<TicketRecord>, String> {
    let issues = if let Some(arr) = val.get("issues").and_then(|v| v.as_array()) {
        arr
    } else if let Some(arr) = val.get("values").and_then(|v| v.as_array()) {
        arr
    } else if let Some(arr) = val.as_array() {
        arr
    } else {
        return Err("Jira JSON must contain `issues` array or top-level array".to_string());
    };

    let mut out = Vec::new();
    for item in issues {
        let fields = item.get("fields").unwrap_or(item);
        let raw_id = item
            .get("key")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if raw_id.trim().is_empty() {
            continue;
        }
        let id = sanitize_ticket_id(raw_id);
        let title = fields
            .get("summary")
            .or_else(|| fields.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or(&id)
            .trim()
            .to_string();
        let raw_status = fields
            .get("status")
            .and_then(|s| s.get("name").or(Some(s)))
            .and_then(|v| v.as_str())
            .unwrap_or("Open")
            .trim()
            .to_string();
        let resolution = fields
            .get("resolution")
            .and_then(|r| r.get("name").or(Some(r)))
            .and_then(|v| v.as_str());
        let updated = extract_iso_date(
            fields
                .get("updated")
                .or_else(|| fields.get("created"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            today,
        );
        let url = item
            .get("browseUrl")
            .or_else(|| fields.get("url"))
            .or_else(|| item.get("self"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        let labels: Vec<String> = fields
            .get("labels")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_lowercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let mut superseded_by: Option<String> = None;
        let mut related_tickets: Vec<String> = Vec::new();
        if let Some(links) = fields.get("issuelinks").and_then(|v| v.as_array()) {
            for lk in links {
                let ltype = lk.get("type");
                let outward_rel = ltype
                    .and_then(|t| t.get("outward"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                let inward_rel = ltype
                    .and_then(|t| t.get("inward"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();

                if let Some(okey) = lk
                    .get("outwardIssue")
                    .and_then(|o| o.get("key"))
                    .and_then(|v| v.as_str())
                {
                    let skey = sanitize_ticket_id(okey);
                    if outward_rel.contains("duplicate")
                        || outward_rel.contains("superseded by")
                        || outward_rel.contains("replaced by")
                    {
                        superseded_by = Some(skey);
                    } else if !related_tickets.contains(&skey) {
                        related_tickets.push(skey);
                    }
                }
                if let Some(ikey) = lk
                    .get("inwardIssue")
                    .and_then(|o| o.get("key"))
                    .and_then(|v| v.as_str())
                {
                    let skey = sanitize_ticket_id(ikey);
                    if inward_rel.contains("superseded by") || inward_rel.contains("replaced by") {
                        superseded_by = Some(skey);
                    } else if !related_tickets.contains(&skey) {
                        related_tickets.push(skey);
                    }
                }
            }
        }

        let body = jira_description_to_text(fields.get("description"));
        let lifecycle_status =
            normalize_lifecycle_status(&raw_status, resolution, None, superseded_by.as_deref());

        out.push(TicketRecord {
            id,
            provider: "jira".to_string(),
            title,
            raw_status,
            lifecycle_status,
            updated,
            url,
            labels,
            superseded_by,
            related_tickets,
            body,
        });
    }
    Ok(out)
}

pub fn parse_linear_json(val: &Value, today: NaiveDate) -> Result<Vec<TicketRecord>, String> {
    let nodes = if let Some(arr) = val
        .get("data")
        .and_then(|d| d.get("issues"))
        .and_then(|i| i.get("nodes"))
        .and_then(|v| v.as_array())
    {
        arr
    } else if let Some(arr) = val.get("nodes").and_then(|v| v.as_array()) {
        arr
    } else if let Some(arr) = val.as_array() {
        arr
    } else {
        return Err(
            "Linear JSON must contain `data.issues.nodes`, `nodes`, or top-level array".to_string(),
        );
    };

    let mut out = Vec::new();
    for item in nodes {
        let raw_id = item
            .get("identifier")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if raw_id.trim().is_empty() {
            continue;
        }
        let id = sanitize_ticket_id(raw_id);
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(&id)
            .trim()
            .to_string();
        let raw_status = item
            .get("state")
            .and_then(|s| s.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("Open")
            .trim()
            .to_string();
        let state_type = item
            .get("state")
            .and_then(|s| s.get("type"))
            .and_then(|v| v.as_str());
        let updated = extract_iso_date(
            item.get("updatedAt")
                .or_else(|| item.get("createdAt"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            today,
        );
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let labels: Vec<String> = item
            .get("labels")
            .and_then(|l| l.get("nodes").or(Some(l)))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| {
                        v.get("name")
                            .and_then(|n| n.as_str())
                            .or_else(|| v.as_str())
                            .map(|s| s.trim().to_lowercase())
                    })
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let mut superseded_by: Option<String> = None;
        let mut related_tickets: Vec<String> = Vec::new();
        if let Some(rels) = item
            .get("relations")
            .and_then(|r| r.get("nodes").or(Some(r)))
            .and_then(|v| v.as_array())
        {
            for r in rels {
                let rtype = r
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                if let Some(rel_id) = r
                    .get("relatedIssue")
                    .and_then(|o| o.get("identifier"))
                    .and_then(|v| v.as_str())
                {
                    let skey = sanitize_ticket_id(rel_id);
                    if rtype == "duplicate" {
                        superseded_by = Some(skey);
                    } else if !related_tickets.contains(&skey) {
                        related_tickets.push(skey);
                    }
                }
            }
        }

        let body = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let lifecycle_status =
            normalize_lifecycle_status(&raw_status, None, state_type, superseded_by.as_deref());

        out.push(TicketRecord {
            id,
            provider: "linear".to_string(),
            title,
            raw_status,
            lifecycle_status,
            updated,
            url,
            labels,
            superseded_by,
            related_tickets,
            body,
        });
    }
    Ok(out)
}

pub fn parse_github_json(
    val: &Value,
    prefix: &str,
    today: NaiveDate,
) -> Result<Vec<TicketRecord>, String> {
    let arr = if let Some(a) = val.as_array() {
        a
    } else if let Some(a) = val.get("issues").and_then(|v| v.as_array()) {
        a
    } else if let Some(a) = val.get("items").and_then(|v| v.as_array()) {
        a
    } else {
        return Err("GitHub JSON must be an array or object with `issues`/`items`".to_string());
    };

    let clean_prefix = {
        let p = sanitize_ticket_id(prefix);
        if p == "TICKET" || p.is_empty() {
            "GH".to_string()
        } else {
            p
        }
    };

    let mut out = Vec::new();
    for item in arr {
        let Some(num) = item.get("number").and_then(|v| v.as_u64()) else {
            continue;
        };
        let id = format!("{}-{}", clean_prefix, num);
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(&id)
            .trim()
            .to_string();
        let raw_status = item
            .get("state")
            .and_then(|v| v.as_str())
            .unwrap_or("open")
            .trim()
            .to_string();
        let state_reason = item
            .get("stateReason")
            .or_else(|| item.get("state_reason"))
            .and_then(|v| v.as_str());
        let updated = extract_iso_date(
            item.get("updatedAt")
                .or_else(|| item.get("updated_at"))
                .or_else(|| item.get("createdAt"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            today,
        );
        let url = item
            .get("url")
            .or_else(|| item.get("html_url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let labels: Vec<String> = item
            .get("labels")
            .and_then(|v| v.as_array())
            .map(|larr| {
                larr.iter()
                    .filter_map(|v| {
                        v.get("name")
                            .and_then(|n| n.as_str())
                            .or_else(|| v.as_str())
                            .map(|s| s.trim().to_lowercase())
                    })
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let body = item
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        let superseded_by = GH_DUP_RE
            .captures(&body)
            .and_then(|cap| cap.get(1))
            .map(|m| format!("{}-{}", clean_prefix, m.as_str()));

        let lifecycle_status =
            normalize_lifecycle_status(&raw_status, state_reason, None, superseded_by.as_deref());

        out.push(TicketRecord {
            id,
            provider: "github".to_string(),
            title,
            raw_status,
            lifecycle_status,
            updated,
            url,
            labels,
            superseded_by,
            related_tickets: Vec::new(),
            body,
        });
    }
    Ok(out)
}

pub fn parse_generic_json(val: &Value, today: NaiveDate) -> Result<Vec<TicketRecord>, String> {
    let arr = if let Some(a) = val.get("tickets").and_then(|v| v.as_array()) {
        a
    } else if let Some(a) = val.as_array() {
        a
    } else {
        return Err("Generic JSON must contain `tickets` array or top-level array".to_string());
    };

    let mut out = Vec::new();
    for item in arr {
        let raw_id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if raw_id.trim().is_empty() {
            continue;
        }
        let id = sanitize_ticket_id(raw_id);
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or(&id)
            .trim()
            .to_string();
        let raw_status = item
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("open")
            .trim()
            .to_string();
        let updated = extract_iso_date(
            item.get("updated")
                .or_else(|| item.get("date"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            today,
        );
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let labels: Vec<String> = item
            .get("labels")
            .and_then(|v| v.as_array())
            .map(|larr| {
                larr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_lowercase()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let superseded_by = item
            .get("superseded_by")
            .and_then(|v| v.as_str())
            .map(sanitize_ticket_id)
            .filter(|s| !s.is_empty() && s != "TICKET");
        let related_tickets: Vec<String> = item
            .get("related_tickets")
            .and_then(|v| v.as_array())
            .map(|rarr| {
                rarr.iter()
                    .filter_map(|v| v.as_str().map(sanitize_ticket_id))
                    .filter(|s| !s.is_empty() && s != "TICKET")
                    .collect()
            })
            .unwrap_or_default();
        let body = item
            .get("body")
            .or_else(|| item.get("description"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let lifecycle_status =
            normalize_lifecycle_status(&raw_status, None, None, superseded_by.as_deref());

        out.push(TicketRecord {
            id,
            provider: "generic".to_string(),
            title,
            raw_status,
            lifecycle_status,
            updated,
            url,
            labels,
            superseded_by,
            related_tickets,
            body,
        });
    }
    Ok(out)
}

fn fetch_live_payload(
    provider: &str,
    jql: Option<&str>,
    repo: Option<&str>,
) -> Result<Value, String> {
    match provider {
        "jira" => {
            let base = std::env::var("JIRA_BASE_URL").map_err(|_| {
                "JIRA_BASE_URL not set (or pass --file path/to/jira-export.json for offline sync)"
                    .to_string()
            })?;
            let email = std::env::var("JIRA_EMAIL")
                .map_err(|_| "JIRA_EMAIL env var required for live Jira sync".to_string())?;
            let token = std::env::var("JIRA_API_TOKEN")
                .map_err(|_| "JIRA_API_TOKEN env var required for live Jira sync".to_string())?;
            let jql_str = jql.unwrap_or("ORDER BY updated DESC");
            let endpoint = format!("{}/rest/api/3/search/jql", base.trim_end_matches('/'));
            let payload = json!({
                "jql": jql_str,
                "maxResults": 100,
                "fields": ["summary", "description", "status", "resolution", "updated", "labels", "issuelinks"]
            })
            .to_string();
            let auth = format!("{}:{}", email.trim(), token.trim());
            let out = Command::new("curl")
                .args([
                    "-sS",
                    "-f",
                    "-u",
                    &auth,
                    "-H",
                    "Accept: application/json",
                    "-H",
                    "Content-Type: application/json",
                    "-X",
                    "POST",
                    "-d",
                    &payload,
                    &endpoint,
                ])
                .output()
                .map_err(|e| format!("failed to invoke curl: {}", e))?;
            if !out.status.success() {
                return Err(format!(
                    "Jira curl fetch failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("invalid Jira API JSON response: {}", e))
        }
        "linear" => {
            let key = std::env::var("LINEAR_API_KEY").map_err(|_| {
                "LINEAR_API_KEY not set (or pass --file path/to/linear.json for offline sync)"
                    .to_string()
            })?;
            let query = json!({
                "query": "query { issues(first: 100, orderBy: updatedAt) { nodes { identifier title description updatedAt url state { name type } labels { nodes { name } } relations { nodes { type relatedIssue { identifier } } } } } }"
            })
            .to_string();
            let out = Command::new("curl")
                .args([
                    "-sS",
                    "-f",
                    "-H",
                    &format!("Authorization: {}", key.trim()),
                    "-H",
                    "Content-Type: application/json",
                    "-X",
                    "POST",
                    "-d",
                    &query,
                    "https://api.linear.app/graphql",
                ])
                .output()
                .map_err(|e| format!("failed to invoke curl: {}", e))?;
            if !out.status.success() {
                return Err(format!(
                    "Linear curl fetch failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("invalid Linear API JSON response: {}", e))
        }
        "github" => {
            let mut gh_args = vec![
                "issue".to_string(),
                "list".to_string(),
                "--state".to_string(),
                "all".to_string(),
                "--limit".to_string(),
                "100".to_string(),
                "--json".to_string(),
                "number,title,body,state,stateReason,updatedAt,url,labels".to_string(),
            ];
            if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
                gh_args.push("--repo".to_string());
                gh_args.push(r.to_string());
            }
            if let Ok(out) = Command::new("gh").args(&gh_args).output() {
                if out.status.success() {
                    return serde_json::from_slice(&out.stdout)
                        .map_err(|e| format!("invalid gh issue JSON: {}", e));
                }
            }
            let r = repo
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "gh CLI unavailable/failed; pass --repo owner/name with GITHUB_TOKEN or --file issues.json".to_string()
                })?;
            let token = std::env::var("GITHUB_TOKEN").map_err(|_| {
                "GITHUB_TOKEN env var required when `gh` CLI is unavailable".to_string()
            })?;
            let url = format!(
                "https://api.github.com/repos/{}/issues?state=all&per_page=100",
                r
            );
            let out = Command::new("curl")
                .args([
                    "-sS",
                    "-f",
                    "-H",
                    "Accept: application/vnd.github+json",
                    "-H",
                    &format!("Authorization: Bearer {}", token.trim()),
                    "-H",
                    "User-Agent: braingraph",
                    &url,
                ])
                .output()
                .map_err(|e| format!("failed to invoke curl: {}", e))?;
            if !out.status.success() {
                return Err(format!(
                    "GitHub curl fetch failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("invalid GitHub API JSON response: {}", e))
        }
        "generic" => {
            Err("provider `generic` requires `--file <path>` or inline `payload_json`".to_string())
        }
        other => Err(format!(
            "unsupported sync provider '{}'; expected jira, linear, github, or generic",
            other
        )),
    }
}

fn existing_ticket_stems(sources_dir: &Path) -> HashSet<String> {
    let mut set = HashSet::new();
    if !sources_dir.is_dir() {
        return set;
    }
    for e in WalkDir::new(sources_dir).into_iter().flatten() {
        if e.file_type().is_file() && e.path().extension().and_then(|s| s.to_str()) == Some("md") {
            if let Some(stem) = e.path().file_stem().and_then(|s| s.to_str()) {
                set.insert(sanitize_ticket_id(stem));
            }
        }
    }
    set
}

fn upsert_ticket_fts(cfg: &Config, rel_path: &str, title: &str, tags: &str, body: &str) {
    let Some(mut conn) = open_db_with_fts(&cfg.cache_db_path()) else {
        return;
    };
    let Ok(tx) = conn.transaction() else {
        return;
    };
    let _ = tx.execute(
        "DELETE FROM docs_fts WHERE path = ?1 AND kind = 'doc'",
        params![rel_path],
    );
    let _ = tx.execute(
        "INSERT INTO docs_fts (path, kind, title, symbols, body) VALUES (?1, 'doc', ?2, ?3, ?4)",
        params![
            rel_path,
            title,
            tags,
            body.chars().take(24000).collect::<String>()
        ],
    );
    let _ = tx.commit();
}

pub fn write_ticket_snapshots(
    cfg: &Config,
    provider: &str,
    source_desc: &str,
    records: &[TicketRecord],
    auto_refresh: bool,
    today: NaiveDate,
) -> Result<SyncResult, String> {
    let norm_prov = provider.trim().to_lowercase();
    let prov_dir = cfg.sources_dir().join(&norm_prov);
    fs::create_dir_all(&prov_dir).map_err(|e| e.to_string())?;

    let mut known_ids = existing_ticket_stems(&cfg.sources_dir());
    for rec in records {
        known_ids.insert(rec.id.clone());
    }

    let mut created = 0usize;
    let mut updated = 0usize;
    let mut retired_or_superseded = 0usize;
    let mut files = Vec::new();

    for rec in records {
        let out_path = prov_dir.join(format!("{}.md", rec.id));
        let existed = out_path.is_file();
        let rel_path = rel_posix(&cfg.root_dir, &out_path);

        let mut tags: Vec<String> = vec!["ticket".to_string(), norm_prov.clone()];
        for lbl in &rec.labels {
            let l = lbl.trim().to_lowercase();
            if !l.is_empty() && !tags.contains(&l) {
                tags.push(l);
            }
        }
        let tags_csv = tags.join(", ");
        let safe_title = rec.title.replace(['\r', '\n'], " ");

        let sup_line = match &rec.superseded_by {
            Some(sb) if known_ids.contains(sb) => format!("superseded_by: [[{}]]\n", sb),
            Some(sb) => format!("superseded_by: {}\n", sb),
            None => String::new(),
        };

        let mut md = format!(
            "---\n\
             date: {d}\n\
             last_verified: {d}\n\
             type: ticket\n\
             category: tickets\n\
             provider: {prov}\n\
             ticket_id: {id}\n\
             ticket_status: {raw_st}\n\
             status: {life_st}\n\
             {sup}\
             tags: [{tags}]\n\
             title: {id} {title}\n\
             ---\n\n\
             # {id}: {title}\n\n\
             - **Tracker Status:** {raw_st} (`{life_st}`)\n",
            d = rec.updated,
            prov = norm_prov,
            id = rec.id,
            raw_st = rec.raw_status.replace('\n', " "),
            life_st = rec.lifecycle_status,
            sup = sup_line,
            tags = tags_csv,
            title = safe_title,
        );
        if !rec.url.is_empty() {
            md.push_str(&format!("- **URL:** {}\n", rec.url));
        }
        if !rec.related_tickets.is_empty() {
            let linked: Vec<String> = rec
                .related_tickets
                .iter()
                .map(|r| {
                    if known_ids.contains(r) {
                        format!("[[{}]]", r)
                    } else {
                        r.clone()
                    }
                })
                .collect();
            md.push_str(&format!("- **Related Tickets:** {}\n", linked.join(", ")));
        }
        md.push('\n');
        if !rec.body.is_empty() {
            md.push_str(&rec.body);
            md.push('\n');
        }

        atomic_write(&out_path, &md).map_err(|e| e.to_string())?;
        upsert_ticket_fts(
            cfg,
            &rel_path,
            &format!("{}: {}", rec.id, safe_title),
            &tags_csv,
            &md,
        );

        if rec.lifecycle_status != "active" {
            retired_or_superseded += 1;
        }
        if existed {
            updated += 1;
        } else {
            created += 1;
        }
        files.push(rel_path);
    }

    if auto_refresh {
        crate::run_refresh(cfg, false, true, today).map_err(|e| e.to_string())?;
    }

    Ok(SyncResult {
        provider: norm_prov.clone(),
        source: source_desc.to_string(),
        synced: files.len(),
        created,
        updated,
        retired_or_superseded,
        output_dir: rel_posix(&cfg.root_dir, &prov_dir),
        refreshed: auto_refresh,
        files,
    })
}

pub fn parse_provider_payload(
    provider: &str,
    val: &Value,
    prefix: &str,
    today: NaiveDate,
) -> Result<Vec<TicketRecord>, String> {
    match provider.trim().to_lowercase().as_str() {
        "jira" => parse_jira_json(val, today),
        "linear" => parse_linear_json(val, today),
        "github" => parse_github_json(val, prefix, today),
        "generic" => parse_generic_json(val, today),
        other => Err(format!(
            "unsupported sync provider '{}'; expected jira, linear, github, or generic",
            other
        )),
    }
}

pub struct SyncRequest<'a> {
    pub provider: &'a str,
    pub file_path: Option<&'a Path>,
    pub payload_json: Option<&'a str>,
    pub jql: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub prefix: &'a str,
    pub auto_refresh: bool,
}

pub fn cmd_sync_tickets(
    cfg: &Config,
    req: &SyncRequest<'_>,
    today: NaiveDate,
) -> Result<SyncResult, String> {
    let norm_prov = req.provider.trim().to_lowercase();
    let (val, src_desc): (Value, String) =
        if let Some(raw_json) = req.payload_json.map(str::trim).filter(|s| !s.is_empty()) {
            let parsed: Value = serde_json::from_str(raw_json)
                .map_err(|e| format!("invalid inline payload_json: {}", e))?;
            (parsed, "inline-json".to_string())
        } else if let Some(fp) = req.file_path {
            let abs = if fp.is_absolute() {
                fp.to_path_buf()
            } else {
                cfg.root_dir.join(fp)
            };
            let raw = fs::read_to_string(&abs)
                .map_err(|e| format!("failed to read {}: {}", abs.display(), e))?;
            let parsed: Value = serde_json::from_str(&raw)
                .map_err(|e| format!("invalid JSON in {}: {}", abs.display(), e))?;
            (parsed, rel_posix(&cfg.root_dir, &abs))
        } else {
            let fetched = fetch_live_payload(&norm_prov, req.jql, req.repo)?;
            (fetched, format!("{}-api", norm_prov))
        };

    let records = parse_provider_payload(&norm_prov, &val, req.prefix, today)?;
    write_ticket_snapshots(
        cfg,
        &norm_prov,
        &src_desc,
        &records,
        req.auto_refresh,
        today,
    )
}
