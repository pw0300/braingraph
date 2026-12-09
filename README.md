# BrainGraph

**A single-binary, zero-API-cost Rust memory engine & MCP server that stops AI coding agents from hallucinating stale specs.**

BrainGraph unifies your **Markdown docs** and **source code** into one local knowledge graph, catches **numeric contradictions** before specs drift apart, logs **Ideal-vs-Compromise Decision Traces**, and ranks retrieval with **supersession-aware HippoRAG Personalized PageRank (PPR)** — all over embedded SQLite FTS5 + stdio MCP.

> **Zero cloud. Zero API keys. Zero Python/Node runtime required.**

---

## Why BrainGraph Exists

Most AI memory tools solve the wrong half of the problem for engineering teams:

| Tool | Storage | Docs + Code Unified? | Handles `superseded_by` Traps? | Contradiction Radar | Decision Traces | External Runtime / API Cost |
|---|---|---|---|---|---|---|
| **Mem0** | Cloud / DB | Docs/chat only | Partial | No | No | Cloud or Python + LLM calls |
| **Graphiti (Zep)** | Neo4j / DB | Events/entities | Temporal intervals | Manual | No | Neo4j + LLM extraction calls |
| **Cognee** | Vector + Graph DB | Unstructured docs | No | No | No | Python + LLM extraction calls |
| **Basic Memory** | Markdown + SQLite | Docs only | No | No | No | Python MCP server |
| **Graphify** | Code AST + HTML | Code + docs | No | No | No | Python + LLM synthesis |
| **BrainGraph** | **Git Markdown + SQLite FTS5** | **Yes (docs + code)** | **Yes (0.85x PPR redirect)** | **Yes (unit-aware)** | **Yes (`bg_record_trace`)** | **None (1 Rust binary)** |

### Core Capabilities (v0.3.0)

1. **Supersession Traps (`v1` vs. `v2` Spec Poisoning) & DAG Lint:** Legacy `v1` specs repeat old keywords heavily, causing naive BM25/vector search to feed deprecated architecture to your coding agent. BrainGraph pre-redirects `0.85` of seed mass across `superseded_by` edges onto canonical targets, attenuates `superseded` nodes (`0.15x`), and validates via 3-color DFS in `braingraph lint` that supersession chains contain zero cycles.
2. **Unified Docs <-> Code Context + Git Commit Hypergraphs:** Extracts symbols (`fn`, `struct`, `class`, `def`, `function`, `interface`) and imports across Python, Rust, TypeScript/JavaScript, Go, PowerShell, and Shell, linking Markdown references (`INFERRED`), AST imports (`EXTRACTED`), and `git log` commit co-changes ($1/(|e|-1)$ weighted hyperedges with homeostatic downscaling).
3. **Forman-Ricci Curvature, $H_1$ Doc <-> Code Holes & Archival Hysteresis:** Computes Augmented Forman-Ricci curvature ($4 - \deg(u) - \deg(v) + 3\triangle(e)$) to pinpoint structural bottleneck bridges (`FRC < 0`), detects unfilled 4-cycle Doc <-> Code $H_1$ holes where coupled modules lack linked specs, and prevents premature archival churn with a 60-day zero-access hysteresis guard.
4. **Decision Traces (Ideal vs. Real-Life Compromise):** Facts change; why you shipped a pragmatic workaround disappears. BrainGraph gives agents `bg_record_trace` so they record *Ideal Claim -> Contradicting Fact -> Compromise Shipped -> Re-eval Trigger* alongside architectural links.
5. **Unit-Aware Contradiction + Sheaf Doc <-> Code Drift Radar:** Surfaces numeric drift (`$49` vs. `$79`, `14 days` vs. `30 days`, `%`, scope counts) across active docs with shared sentence context — plus **Doc <-> Code symbol drift** when a spec cites a removed `` `symbol()` `` — while skipping heading numbers (`### 2.2`) and `superseded` specs.
6. **FSRS Dual-Strength Decay, Synaptic Tagging & Cortical Lateral Inhibition:** Models spaced durability ($R(t) = (1 + t/(9 S_{\text{eff}}))^{-1}$), attenuates uncaptured raw notes past `14` days, packs Information-Bottleneck `Signal:` lines into 25-line capsules, and prevents sibling-draft crowding with `--diverse` / `diverse` recall.
7. **Day-1 Agent Ergonomics (`remember`, `forget`, `setup`, `watch`):** Capture atomic facts directly into Markdown + FTS5 (`braingraph remember` / `bg_remember`), non-destructively retire stale specs (`braingraph forget` / `bg_forget`), merge IDE configs in one command (`braingraph setup claude --write`), and auto-refresh on file edits (`braingraph watch`).

---

## Architecture

```mermaid
flowchart LR
    Repo["Repo Docs (*.md) + Source Code (.rs/.py/.ts/.go/.sh)"] --> Scan["Parallel Rayon Scanner + SQLite mtime Cache"]
    Scan --> FTS["Embedded SQLite FTS5 (docs_fts)"]
    Scan --> CodeG["Symbols + imports (EXTRACTED) + references_code (INFERRED)"]
    Scan --> Claims["Unit-Aware Claims -> contradictions.md"]
    FTS --> Recall["HippoRAG PPR Recall + Supersession Redirect"]
    CodeG --> Graph["Unified graph.json + Label-Propagation Communities + graph.html"]
    Graph --> Recall
    Recall --> MCP["Built-in stdio MCP Server (11 tools)"]
    Traces["Decision Traces + Write Gate"] --> MCP
```

---

## Measured Benchmarks (`examples/demo-repo`)

Reproducible locally with zero network calls via `braingraph --root examples/demo-repo eval --suite examples/demo-repo/benchmark.json` (12 queries including 4 deliberate `v1` vs. `v2` supersession traps):

| Strategy | Hit@1 | Hit@3 | Hit@5 | MRR@5 | Supersession Traps Passed |
|---|---:|---:|---:|---:|---:|
| **`bm25_only` (SQLite FTS5)** | 0.667 | 0.917 | 1.000 | 0.794 | **0 / 4** (`0.0%`) |
| **`braingraph_ppr` (FTS5 + HippoRAG PPR)** | **1.000** | **1.000** | **1.000** | **1.000** | **4 / 4** (`100.0%`) |

> Single-pass `braingraph --root examples/demo-repo refresh` builds `16` nodes (`11` docs, `5` code), `5` communities, `27` confidence-tagged edges (`20` `EXTRACTED`, `7` `INFERRED`), `2` unit-aware contradictions, and `graph.html` in `2.07s` cold (zero network calls).

---

## Quickstart (30 Seconds)

### 1. Install

```bash
cargo install --path .
```

Or build directly from source:

```bash
git clone https://github.com/<your-handle>/braingraph.git
cd braingraph
cargo build --release
# binary at target/release/braingraph (or braingraph.exe on Windows)
```

### 2. Initialize, Wire Your IDE & Index Any Repository

```bash
cd /path/to/your-project
braingraph init                  # optional: creates braingraph.toml + docs/decision-traces.md
braingraph setup claude --write  # writes/merges .mcp.json (or `cursor` / `vscode` / `print`)
braingraph refresh               # builds FTS5 index, graph.json, HUBS.md, contradictions.md, capsules, graph.html
braingraph remember "PostgreSQL connection pool max is 32 in prod" --topic "db-pool"
braingraph watch                 # keeps FTS5 + graph fresh on file changes
```

Open `.braingraph/graph.html` directly in any browser to explore communities, code symbols, and `EXTRACTED` / `INFERRED` / `AMBIGUOUS` edges offline.

---

## Connect as an MCP Server (Claude Code, Cursor, VS Code, Windsurf)

Add BrainGraph to your `.mcp.json` or IDE MCP settings:

```json
{
  "mcpServers": {
    "braingraph": {
      "command": "braingraph",
      "args": ["--root", "/absolute/path/to/your-repo", "mcp"]
    }
  }
}
```

### Exposed MCP Tools (14 Built-In)

| Tool | Purpose |
|---|---|
| `bg_search` | Fast SQLite FTS5 BM25 keyword search (`doc`, `code`, or `all`) |
| `bg_recall` | Supersession-aware HippoRAG PPR retrieval + L1.5 capsules + decision traces + `active_gaps` |
| `bg_context` | Unified docs + code symbols + capsules + traces + `active_gaps` bundle for a topic |
| `bg_explain` | Inspect a doc/code node's community, symbols, and edges by confidence |
| `bg_path` | Shortest confidence-weighted path connecting any two doc or code nodes |
| `bg_diagnose` | Closed-loop `Expected -> Actual -> Gap -> Fix` diagnostics report (Trace-suppressed) |
| `bg_check_pr` | Git-diff scoped PR gate surfacing open gaps touching changed files or 1-hop links |
| `bg_write_gate` | Mem0-style pre-write gate (`ADD` / `UPDATE` / `NOOP`) to prevent duplicate docs |
| `bg_record_trace` | Atomically append an Ideal-vs-Compromise row to `decision-traces.md` |
| `bg_remember` | Capture a crisp Markdown memory note and upsert SQLite FTS5 immediately |
| `bg_forget` | Non-destructively mark a memory/doc `retired` or `superseded` + patch `graph.json` |
| `bg_sync_tickets` | Sync Jira/Linear/GitHub/Generic tickets into `.braingraph/sources/` for 3-way drift detection |
| `bg_health` | Doc/code/community counts, orphans, duplicate stems, and L1 budget checks |
| `bg_refresh` | Re-scan docs + code and recompile FTS5, graph, contradictions, diagnosis, capsules, HTML |

---

## CLI Reference

```bash
braingraph init [--force]
braingraph refresh [--skip-capsules] [--no-code] [--json]
braingraph search "<query>" [--kind all|doc|code] [--limit 10] [--json]
braingraph recall "<query>" [--top-k 8] [--no-capsules] [--json]
braingraph context "<query>" [--top-k 8] [--json]
braingraph explain <node> [--json]
braingraph path <from> <to> [--json]
braingraph trace add --domain X --ideal "..." --fact "..." --compromise "..." --trigger "..."
braingraph write-gate "<topic>" [--summary "..."] [--json]
braingraph lint [--verbose] [--json]
braingraph audit [--binaries] [--json]
braingraph render-html [--out path/to/graph.html]
braingraph setup <claude|cursor|vscode|print> [--write] [--global-bin] [--json]
braingraph remember "<fact>" [--topic X] [--tag T]... [--json]
braingraph forget <target> [--reason "..."] [--superseded-by X] [--json]
braingraph sync <jira|linear|github|generic> [--file path.json] [--jql "..."] [--repo owner/repo] [--no-refresh] [--json]
braingraph diagnose [--filter "..."] [--high-only] [--include-accepted] [--json]
braingraph check-pr [--base main] [--fail-on-high] [--json]
braingraph watch [--interval 3] [--once] [--skip-capsules] [--no-code]
braingraph eval --suite benchmark.json [--json]
braingraph mcp
```

### Offline or Live 3-Way `Tickets <-> Docs <-> Code` Sync

```bash
# Sync Jira JSON export (handles Atlassian ADF descriptions + duplicate issuelinks)
braingraph sync jira --file examples/sample-tickets-jira.json

# Or pull directly from GitHub CLI / Linear / Jira API:
braingraph sync github --repo my-org/my-repo
```

BrainGraph stores synced tickets under `.braingraph/sources/<provider>/`, links commits referencing `PROJ-101` or `#42` directly to modified source files (`implements_ticket`), flags numeric drift between tickets and PRDs (`ticket-vs-doc`), and surfaces 3-way `Tickets <-> Code <-> Docs` holes in `.braingraph/HUBS.md`.

---

## Configuration (`braingraph.toml`)

BrainGraph auto-detects `docs/` / `wiki/` / `notes/` and `src/` / `tools/` / `apps/` if no config file exists. Customize via `braingraph.toml`:

```toml
docs_dirs = ["docs"]
code_dirs = ["src"]
output_dir = ".braingraph"
traces_file = "docs/decision-traces.md"
# memory_dir = ".claude/memory"         # optional: enforce <= 40 lines & <= 3 KB per L1 memory file
# qmd_db = "~/.cache/qmd/index.sqlite"    # optional: sqlite-vec 768-dim cosine kNN boost
exclude_dirs = []
stopwords = []
```

---

## Scope & Roadmap

- **Current parser:** Lightweight regex extraction for Python, Rust, TypeScript/JavaScript, Go, PowerShell, and Shell keeps the binary self-contained with fast incremental builds. Full `tree-sitter` AST parsing is planned next.
- **Embeddings:** Embedded FTS5 BM25 + HippoRAG graph diffusion runs 100% standalone; optional sqlite-vec semantic kNN enrichment activates automatically when `qmd_db` is configured.
- **Topology & Memory Mechanics:** Includes Forman-Ricci curvature bottleneck detection, Homological Doc <-> Code $H_1$ holes, 60-day archival hysteresis, and built-in `braingraph watch` / `setup` / `remember` / `forget`. Effective resistance ($R_{\text{eff}}$) multi-path bridge scoring is planned for v0.4.

---

## License

MIT — see [LICENSE](LICENSE).
