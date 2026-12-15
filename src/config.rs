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
    #[serde(default = "default_profile")]
    pub profile: String,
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
    #[serde(default)]
    pub planning_keywords: Vec<String>,
    #[serde(default)]
    pub incident_keywords: Vec<String>,
}

fn default_profile() -> String {
    "product".to_string()
}

fn default_output_dir() -> String {
    ".braingraph".to_string()
}

pub struct ProfilePreset {
    pub name: &'static str,
    pub docs_dirs: &'static [&'static str],
    pub code_dirs: &'static [&'static str],
    pub planning_keywords: &'static [&'static str],
    pub incident_keywords: &'static [&'static str],
    pub example_trace: &'static str,
}

pub fn get_profile_preset(profile: &str) -> ProfilePreset {
    match profile.trim().to_lowercase().as_str() {
        "legal" => ProfilePreset {
            name: "legal",
            docs_dirs: &["policies", "contracts", "memos"],
            code_dirs: &[],
            planning_keywords: &["policy", "template", "agreement", "playbook", "charter"],
            incident_keywords: &["dispute", "litigation", "breach", "escalation"],
            example_trace: "| privacy-indemnity | Uncapped consequential liability clause | Counterparty redlined standard enterprise cap at 12 months fees | Accepted mutual 12-month fee cap excluding IP/confidentiality breaches | Q2 2027 annual MSA renewal | [[policies/msa-playbook]] |\n",
        },
        "finance" => ProfilePreset {
            name: "finance",
            docs_dirs: &["memos", "models", "filings"],
            code_dirs: &[],
            planning_keywords: &["thesis", "memo", "allocation", "strategy", "model", "deck"],
            incident_keywords: &["drawdown", "loss", "default", "writeoff", "postmortem"],
            example_trace: "| working-capital-buffer | Maintain 12-month cash runway reserve | Seasonal Q3 inventory build required short-term draw | Temporarily lowered buffer to 9 months until Q4 collections | 2027-01-15 Q4 close | [[memos/liquidity-policy]] |\n",
        },
        "clinical" => ProfilePreset {
            name: "clinical",
            docs_dirs: &["protocols", "trials", "notes"],
            code_dirs: &[],
            planning_keywords: &["protocol", "guideline", "sop", "pathway"],
            incident_keywords: &["adverse", "incident", "deviation", "event"],
            example_trace: "| triage-protocol | Full specialist panel within 2 hours | Weekend rural staffing constraint | Delegated initial protocol screen to telemedicine desk | Next quarterly morbidity review | [[protocols/triage-sop]] |\n",
        },
        "consulting" => ProfilePreset {
            name: "consulting",
            docs_dirs: &["strategy", "fieldwork", "deliverables"],
            code_dirs: &[],
            planning_keywords: &["strategy", "deck", "sow", "roadmap", "recommendation"],
            incident_keywords: &["escalation", "blocker", "complaint", "postmortem"],
            example_trace: "| operating-model | Full ERP unification in Phase 1 | Client ERP freeze during fiscal close | Shipped interim warehouse reconciliation bridge | Post-fiscal close Q2 2027 | [[strategy/phase1-sow]] |\n",
        },
        "research" => ProfilePreset {
            name: "research",
            docs_dirs: &["hypotheses", "experiments", "papers"],
            code_dirs: &[],
            planning_keywords: &["hypothesis", "proposal", "grant", "paper", "agenda"],
            incident_keywords: &["failed", "null-result", "anomaly", "retraction"],
            example_trace: "| ablation-baseline | Full 70B evaluation sweep per ablation | Compute quota cap before conference deadline | Ran 7B proxy sweep + 3 full 70B validations | Camera-ready follow-up | [[experiments/ablation-plan]] |\n",
        },
        "sales" => ProfilePreset {
            name: "sales",
            docs_dirs: &["playbooks", "deals", "pricing"],
            code_dirs: &[],
            planning_keywords: &["playbook", "pricing", "icp", "forecast", "pitch"],
            incident_keywords: &["churn", "escalation", "lost-deal", "discount-exception"],
            example_trace: "| enterprise-floor | Minimum $50k ACV multi-year floor | Strategic lighthouse logo capped Year-1 budget | Approved $32k Year-1 pilot with auto-step-up clause | Month 9 QBR | [[pricing/enterprise-tiers]] |\n",
        },
        _ => ProfilePreset {
            name: "product",
            docs_dirs: &["docs"],
            code_dirs: &["src"],
            planning_keywords: &["roadmap", "prd", "strategy", "spec", "deck", "resume", "plan"],
            incident_keywords: &["incident", "bug", "outage", "postmortem"],
            example_trace: "",
        },
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub profile: String,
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
    pub planning_keywords: Vec<String>,
    pub incident_keywords: Vec<String>,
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
                profile: default_profile(),
                docs_dirs,
                code_dirs,
                output_dir: default_output_dir(),
                traces_file,
                memory_dir: None,
                qmd_db: None,
                exclude_dirs: Vec::new(),
                stopwords: Vec::new(),
                planning_keywords: Vec::new(),
                incident_keywords: Vec::new(),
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
        let preset = get_profile_preset(&tc.profile);
        let profile = preset.name.to_string();
        let planning_keywords = if tc.planning_keywords.is_empty() {
            preset
                .planning_keywords
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else {
            tc.planning_keywords
                .into_iter()
                .map(|s| s.to_lowercase())
                .collect()
        };
        let incident_keywords = if tc.incident_keywords.is_empty() {
            preset
                .incident_keywords
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else {
            tc.incident_keywords
                .into_iter()
                .map(|s| s.to_lowercase())
                .collect()
        };

        Config {
            profile,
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
            planning_keywords,
            incident_keywords,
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
    pub profile: String,
    pub created_config: bool,
    pub created_traces: bool,
    pub created_consumers: bool,
    pub config_path: String,
    pub traces_path: String,
    pub consumers_path: String,
}

const STARTER_CONSUMERS_MD: &str = r#"# Inbound External Consumers Registry

> Reverse change-impact index: list external repos, hooks, cron jobs, configs, or client contracts that depend on files inside this repository. Checked automatically by `braingraph check-pr`.

| Consumer | Kind | Target Path / Prefix | Config / Location | Breakage Impact |
|---|---|---|---|---|
| Agent Entry | Host Config | `AGENTS.md`, `CLAUDE.md` | Repo root | Cross-agent session bootstrap breaks |
"#;

const STARTER_TRACES_MD: &str = r#"---
date: 2026-01-01
type: schema
category: meta
status: active
tags: [decision-traces, architecture]
title: Decision Traces — Ideal vs. Real-Life Compromises
---

# Decision Traces — Contradictions vs. Facts & Ideal vs. Real-Life Compromises

> Intelligence lives in the tension between competing truths and pragmatic constraints.
> Append rows via `braingraph trace add` or the `bg_record_trace` MCP tool.

| Domain | Ideal / Initial Claim | Contradicting Fact / Constraint | Compromise Shipped | Re-eval Trigger | Sources |
|---|---|---|---|---|---|
"#;

pub fn cmd_init(root_dir: &Path, force: bool) -> Result<InitResult, String> {
    cmd_init_with_profile(root_dir, force, "product")
}

pub fn cmd_init_with_profile(
    root_dir: &Path,
    force: bool,
    profile: &str,
) -> Result<InitResult, String> {
    let preset = get_profile_preset(profile);
    let auto = Config::auto_detect(root_dir);
    let toml_path = root_dir.join("braingraph.toml");
    let mut created_config = false;

    let docs_list: Vec<String> = if preset.name == "product" {
        auto.docs_dirs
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
            .collect()
    } else {
        let existing: Vec<String> = preset
            .docs_dirs
            .iter()
            .filter(|d| root_dir.join(d).is_dir())
            .map(|d| (*d).to_string())
            .collect();
        if existing.is_empty() {
            preset.docs_dirs.iter().map(|d| (*d).to_string()).collect()
        } else {
            existing
        }
    };
    let code_list: Vec<String> = if preset.name == "product" {
        if auto.code_dir_names.is_empty() {
            vec!["src".to_string()]
        } else {
            auto.code_dir_names.clone()
        }
    } else {
        preset.code_dirs.iter().map(|d| (*d).to_string()).collect()
    };

    let default_docs_root = docs_list
        .first()
        .cloned()
        .unwrap_or_else(|| "docs".to_string());
    let traces_rel = if preset.name == "product" {
        auto.traces_rel.clone()
    } else if root_dir.join("docs").is_dir() {
        "docs/decision-traces.md".to_string()
    } else {
        format!("{}/decision-traces.md", default_docs_root)
    };
    let traces_file = root_dir.join(&traces_rel);

    if force || !toml_path.exists() {
        let pkw: Vec<String> = preset
            .planning_keywords
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let ikw: Vec<String> = preset
            .incident_keywords
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let toml_body = format!(
            "# BrainGraph Configuration (profile = \"{prof}\")\n\
             profile = \"{prof}\"\n\
             docs_dirs = {docs:?}\n\
             code_dirs = {code:?}\n\
             output_dir = \"{out}\"\n\
             traces_file = \"{traces}\"\n\
             planning_keywords = {pkw:?}\n\
             incident_keywords = {ikw:?}\n\
             # memory_dir = \".claude/memory\"   # optional: enforce L1 <= 40L / 3KB budget\n\
             # qmd_db = \"~/.cache/qmd/index.sqlite\"  # optional: sqlite-vec semantic kNN enrichment\n\
             exclude_dirs = []\n\
             stopwords = []\n",
            prof = preset.name,
            docs = docs_list,
            code = code_list,
            out = auto.output_rel,
            traces = traces_rel,
            pkw = pkw,
            ikw = ikw,
        );
        atomic_write(&toml_path, &toml_body).map_err(|e| e.to_string())?;
        created_config = true;
    }

    let mut created_traces = false;
    if force || !traces_file.exists() {
        let body = format!("{}{}", STARTER_TRACES_MD, preset.example_trace);
        atomic_write(&traces_file, &body).map_err(|e| e.to_string())?;
        created_traces = true;
    }

    let consumers_file = traces_file
        .parent()
        .unwrap_or(root_dir)
        .join("external-consumers.md");
    let mut created_consumers = false;
    if force || !consumers_file.exists() {
        atomic_write(&consumers_file, STARTER_CONSUMERS_MD).map_err(|e| e.to_string())?;
        created_consumers = true;
    }

    Ok(InitResult {
        profile: preset.name.to_string(),
        created_config,
        created_traces,
        created_consumers,
        config_path: toml_path.display().to_string(),
        traces_path: traces_file.display().to_string(),
        consumers_path: consumers_file.display().to_string(),
    })
}
