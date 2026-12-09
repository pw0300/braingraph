//! Configuration loader (`braingraph.toml`) with zero-config repo auto-detection.

use crate::atomic::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_EXCLUDES: &[&str] = &[
    "node_modules",
    ".venv",
    "venv",
    ".git",
    "target",
    "dist",
    "build",
    "coverage",
    "out",
    ".next",
    "vendor",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".cache",
    "playwright-report",
    "test-results",
    ".braingraph",
];

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TomlConfig {
    #[serde(default)]
    pub docs_dirs: Vec<String>,
    #[serde(default)]
    pub code_dirs: Vec<String>,
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
    #[serde(default)]
    pub traces_file: Option<String>,
    #[serde(default)]
    pub memory_dir: Option<String>,
    #[serde(default)]
    pub qmd_db: Option<String>,
    #[serde(default)]
    pub exclude_dirs: Vec<String>,
    #[serde(default)]
    pub stopwords: Vec<String>,
}

fn default_output_dir() -> String {
    ".braingraph".to_string()
}

#[derive(Debug, Clone)]
pub struct Config {
    pub root_dir: PathBuf,
    pub docs_dirs: Vec<PathBuf>,
    pub code_dirs: Vec<PathBuf>,
    pub code_dir_names: Vec<String>,
    pub output_dir: PathBuf,
    pub output_rel: String,
    pub traces_file: PathBuf,
    pub traces_rel: String,
    pub memory_dir: Option<PathBuf>,
    pub qmd_db: Option<PathBuf>,
    pub exclude_dirs: HashSet<String>,
    pub custom_stopwords: HashSet<String>,
}

impl Config {
    pub fn load(root_dir: &Path) -> Result<Self, String> {
        let toml_path = root_dir.join("braingraph.toml");
        if toml_path.is_file() {
            let raw = fs::read_to_string(&toml_path)
                .map_err(|e| format!("failed to read {}: {}", toml_path.display(), e))?;
            let tc: TomlConfig = toml::from_str(&raw)
                .map_err(|e| format!("invalid {}: {}", toml_path.display(), e))?;
            return Ok(Self::from_toml(root_dir, tc));
        }
        Ok(Self::auto_detect(root_dir))
    }

    pub fn auto_detect(root_dir: &Path) -> Self {
        let mut docs_dirs = Vec::new();
        for cand in ["docs", "wiki", "notes"] {
            let p = root_dir.join(cand);
            if p.is_dir() {
                docs_dirs.push(cand.to_string());
            }
        }
        if docs_dirs.is_empty() {
            docs_dirs.push(".".to_string());
        }

        let mut code_dirs = Vec::new();
        for cand in [
            "src",
            "tools",
            "apps",
            "packages",
            "lib",
            "mcp-servers",
            "scripts",
        ] {
            let p = root_dir.join(cand);
            if p.is_dir() {
                code_dirs.push(cand.to_string());
            }
        }

        let traces_file = if root_dir.join("docs").is_dir() {
            Some("docs/decision-traces.md".to_string())
        } else if root_dir.join("wiki/schema").is_dir() {
            Some("wiki/schema/decision-traces.md".to_string())
        } else {
            Some(".braingraph/decision-traces.md".to_string())
        };

        Self::from_toml(
            root_dir,
            TomlConfig {
                docs_dirs,
                code_dirs,
                output_dir: default_output_dir(),
                traces_file,
                memory_dir: None,
                qmd_db: None,
                exclude_dirs: Vec::new(),
                stopwords: Vec::new(),
            },
        )
    }

    fn from_toml(root_dir: &Path, tc: TomlConfig) -> Self {
        let output_rel = tc.output_dir.trim_matches('/').replace('\\', "/");
        let output_dir = root_dir.join(&output_rel);

        let mut docs_dirs = Vec::new();
        for d in &tc.docs_dirs {
            let p = root_dir.join(d);
            if p.is_dir() || d == "." {
                docs_dirs.push(p);
            }
        }
        if docs_dirs.is_empty() {
            docs_dirs.push(root_dir.to_path_buf());
        }

        let mut code_dirs = Vec::new();
        let mut code_dir_names = Vec::new();
        for d in &tc.code_dirs {
            let clean = d.trim_matches('/').replace('\\', "/");
            let p = root_dir.join(&clean);
            if p.is_dir() {
                code_dirs.push(p);
                code_dir_names.push(clean);
            }
        }

        let traces_rel = tc
            .traces_file
            .unwrap_or_else(|| {
                if root_dir.join("docs").is_dir() {
                    "docs/decision-traces.md".to_string()
                } else {
                    format!("{}/decision-traces.md", output_rel)
                }
            })
            .replace('\\', "/");
        let traces_file = root_dir.join(&traces_rel);

        let memory_dir = tc.memory_dir.map(|m| {
            let p = PathBuf::from(&m);
            if p.is_absolute() {
                p
            } else {
                root_dir.join(p)
            }
        });

        let qmd_db = tc.qmd_db.map(|q| {
            let p = PathBuf::from(&q);
            if p.is_absolute() {
                p
            } else {
                root_dir.join(p)
            }
        });

        let mut exclude_dirs: HashSet<String> =
            DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect();
        for e in tc.exclude_dirs {
            exclude_dirs.insert(e);
        }
        if let Some(top) = output_rel.split('/').next() {
            if !top.is_empty() {
                exclude_dirs.insert(top.to_string());
            }
        }

        let custom_stopwords = tc.stopwords.into_iter().map(|s| s.to_lowercase()).collect();

        Config {
            root_dir: root_dir.to_path_buf(),
            docs_dirs,
            code_dirs,
            code_dir_names,
            output_dir,
            output_rel,
            traces_file,
            traces_rel,
            memory_dir,
            qmd_db,
            exclude_dirs,
            custom_stopwords,
        }
    }

    pub fn graph_json_path(&self) -> PathBuf {
        self.output_dir.join("graph.json")
    }
    pub fn hubs_md_path(&self) -> PathBuf {
        self.output_dir.join("HUBS.md")
    }
    pub fn contradictions_md_path(&self) -> PathBuf {
        self.output_dir.join("contradictions.md")
    }
    pub fn capsules_dir(&self) -> PathBuf {
        self.output_dir.join("capsules")
    }
    pub fn cache_db_path(&self) -> PathBuf {
        self.output_dir.join("cache.sqlite")
    }
    pub fn access_stats_path(&self) -> PathBuf {
        self.output_dir.join("access_stats.json")
    }
    pub fn graph_html_path(&self) -> PathBuf {
        self.output_dir.join("graph.html")
    }
    pub fn sources_dir(&self) -> PathBuf {
        self.output_dir.join("sources")
    }
    pub fn diagnostics_json_path(&self) -> PathBuf {
        self.output_dir.join("diagnostics.json")
    }
    pub fn diagnosis_md_path(&self) -> PathBuf {
        self.output_dir.join("DIAGNOSIS.md")
    }
}

#[derive(Debug, Serialize)]
pub struct InitResult {
    pub created_config: bool,
    pub created_traces: bool,
    pub config_path: String,
    pub traces_path: String,
}

const STARTER_TRACES_MD: &str = r#"---
date: 2026-01-01
type: schema
category: meta
status: active
tags: [decision-traces, architecture]
title: Decision Traces — Ideal vs. Real-Life Compromises
---

# Decision Traces — Contradictions vs. Facts & Ideal vs. Real-Life Compromises

> Architectural intelligence lives in the tension between competing truths and pragmatic constraints.
> Append rows via `braingraph trace add` or the `bg_record_trace` MCP tool.

| Domain | Ideal / Initial Claim | Contradicting Fact / Constraint | Compromise Shipped | Re-eval Trigger | Sources |
|---|---|---|---|---|---|
"#;

pub fn cmd_init(root_dir: &Path, force: bool) -> Result<InitResult, String> {
    let auto = Config::auto_detect(root_dir);
    let toml_path = root_dir.join("braingraph.toml");
    let mut created_config = false;

    if force || !toml_path.exists() {
        let docs_list: Vec<String> = auto
            .docs_dirs
            .iter()
            .map(|p| {
                p.strip_prefix(root_dir)
                    .map(|r| {
                        let s = r.to_string_lossy().replace('\\', "/");
                        if s.is_empty() {
                            ".".to_string()
                        } else {
                            s
                        }
                    })
                    .unwrap_or_else(|_| ".".to_string())
            })
            .collect();
        let code_list = if auto.code_dir_names.is_empty() {
            vec!["src".to_string()]
        } else {
            auto.code_dir_names.clone()
        };
        let toml_body = format!(
            "# BrainGraph Configuration (auto-detected)\n\
             docs_dirs = {docs:?}\n\
             code_dirs = {code:?}\n\
             output_dir = \"{out}\"\n\
             traces_file = \"{traces}\"\n\
             # memory_dir = \".claude/memory\"   # optional: enforce L1 <= 40L / 3KB budget\n\
             # qmd_db = \"~/.cache/qmd/index.sqlite\"  # optional: sqlite-vec semantic kNN enrichment\n\
             exclude_dirs = []\n\
             stopwords = []\n",
            docs = docs_list,
            code = code_list,
            out = auto.output_rel,
            traces = auto.traces_rel,
        );
        atomic_write(&toml_path, &toml_body).map_err(|e| e.to_string())?;
        created_config = true;
    }

    let mut created_traces = false;
    if force || !auto.traces_file.exists() {
        atomic_write(&auto.traces_file, STARTER_TRACES_MD).map_err(|e| e.to_string())?;
        created_traces = true;
    }

    Ok(InitResult {
        created_config,
        created_traces,
        config_path: toml_path.display().to_string(),
        traces_path: auto.traces_file.display().to_string(),
    })
}
