# Changelog

All notable changes to BrainGraph are documented here.

## [0.3.0] - 2026-12-09

### Added
- **Augmented Forman-Ricci Curvature & Negative-Curvature Bridges** (`src/topology.rs`, `src/graph.rs`, `src/ppr.rs`): computes `FRC(e) = 4 - deg(u) - deg(v) + 3 * triangles(e)` for every graph edge, surfaces top structural bottlenecks (`FRC < 0`) in `HUBS.md`, and applies bounded curvature modulation inside HippoRAG PPR propagation while keeping `supersedes` weights untouched.
- **Homological Doc <-> Code $H_1$ Holes** (`src/topology.rs`, `src/graph.rs`): detects unfilled 4-cycles (`DocA -> CodeB <-> CodeC <- DocD`) where coupled modules have unlinked active specs, surfacing documentation gaps in `HUBS.md` and `graph.json`.
- **Archival Hysteresis Guard** (`src/audit.rs`): requires `(today - date) > 60 days` and `access_count == 0` alongside `decay_score < 25` before flagging a doc as stale.
- **Day-1 Table-Stakes Ergonomics** (`src/memory_ops.rs`, `src/setup.rs`, `src/main.rs`, `src/mcp.rs`):
  - `braingraph remember "<fact>" [--topic X] [--tag T]` + MCP `bg_remember` (atomic Markdown capture + immediate SQLite FTS5 upsert, idempotent dedup).
  - `braingraph forget <target> [--reason R] [--superseded-by X]` + MCP `bg_forget` (non-destructive `retired`/`superseded` lifecycle transition + immediate `graph.json` status patch).
  - `braingraph setup <claude|cursor|vscode|print> [--write] [--global-bin]` (one-command non-destructive JSON config generator/merger).
  - `braingraph watch [--interval 3] [--once]` (lightweight docs+code file-change auto-refresh daemon).
  - Expanded stdio MCP server from `9` to `11` built-in tools.

## [0.2.0] - 2026-12-09

### Added
- **Git Commit Co-Change Hypergraph** (`src/hypergraph.rs`): extracts $1/(|e|-1)$ weighted `co_change` (`INFERRED`) edges from focused commits (`2..=15` files) with homeostatic per-node weight downscaling (`<= 3.0`).
- **FSRS Dual-Strength Stability + Synaptic Tagging & Capture** (`src/scanner.rs`): replaces static `half_life` exponential decay with power-law retrievability reinforced by spaced links/access and `0.75x` uncaptured decay after `14` days.
- **Cortical Lateral Inhibition + Information-Bottleneck Capsules** (`src/ppr.rs`, `src/search.rs`, `src/topology.rs`, `src/capsules.rs`): diverse `--diverse` / `diverse` recall and salient `Signal:` lines inside `25`-line L1.5 capsules.
- **Sheaf Doc <-> Code Symbol Drift & Supersession-DAG Lint** (`src/contradictions.rs`, `src/lint.rs`): detects missing backtick `symbol()` citations against parsed code AST symbols and verifies `superseded_by` chains remain cycle-free DAGs.

## [0.1.0] - 2026-12-09

### Added
- Single-binary Rust engine (`braingraph`) with auto-detection and optional `braingraph.toml` configuration.
- Embedded SQLite mtime cache + Porter-stemmed FTS5 full-text search across Markdown docs and source code.
- Multi-language code scanner (`.py`, `.rs`, `.ts`, `.tsx`, `.js`, `.jsx`, `.go`, `.ps1`, `.sh`) emitting `EXTRACTED` `imports` and `INFERRED` `references_code` edges.
- Supersession-aware HippoRAG Personalized PageRank (`braingraph recall` / `bg_recall`) that redirects mass from deprecated `superseded_by` specs onto canonical docs.
- Unit-aware contradiction radar (`currency_usd`, `currency_inr`, `currency_eur`, `duration_days`, `percent`, `scope_count`) writing `.braingraph/contradictions.md`.
- Ideal-vs-Compromise Decision Trace ledger (`braingraph trace add` / `bg_record_trace`) and Mem0-style pre-write gate (`braingraph write-gate` / `bg_write_gate`).
- Weighted label-propagation community detection, `explain`, `path`, `context`, and zero-dependency interactive HTML network viewer (`.braingraph/graph.html`).
- Built-in stdio JSON-RPC 2.0 MCP server (`braingraph mcp`) exposing 9 tools.
- Public `examples/demo-repo` + reproducible `braingraph eval` benchmark harness.
