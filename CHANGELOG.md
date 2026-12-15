# Changelog

All notable changes to BrainGraph are documented here.

## [0.7.0] - 2026-12-15

### Added
- **Hindsight Calibration Ledger (`src/bets.rs`, `braingraph bet add|resolve|scorecard`, MCP `bg_bet`)**:
  - Logs immutable ex-ante product/architecture predictions into `prediction-ledger.md` (`BET-001`, etc.) with `Confidence %`, `Kill Criterion`, and `Review Date`.
  - Appends outcomes (`hit | miss | partial`) without allowing hindsight rewrites of original confidence/prediction, computes calibrated Brier Score + confidence buckets, and emits `bet_review_due` gaps in `diagnose` / `refresh` when open bets pass their review date.
- **Peak-End Burst Damping (`src/scanner.rs`, `src/search.rs`)**:
  - Records deduplicated ISO dates (`days: [...]`) alongside `count` in `access_stats.json`, so `10` co-retrieval hits on a single hype day count as `1` spaced FSRS reinforcement rather than inflating memory stability.
- **Encoding Specificity Context Lenses (`src/ppr.rs`, `src/search.rs`, `src/topology.rs`)**:
  - Added `--lens all | strategy | prd | code | qa` to `recall`, `context`, MCP `bg_recall`, and MCP `bg_context`, dynamically weighting retrieval scores to match the caller's workflow mode, while attaching `counter_evidence` to `ContextBundle` too.
- **Native Rust Privacy & Verbatim-Quote Guard (`src/privacy.rs`, `braingraph check-privacy`, MCP `bg_check_privacy`)**:
  - Scans active Markdown docs against `keep-out.txt` whole-word blocklists and, with `--quotes`, verifies `"verbatim quote" (source_key ...)` spans against `raw/` sources including dropped-negation detection inside `...` ellipses.
- **Sharpened Product/Engineering Positioning (`README.md`, `assets/`)**:
  - Leads with a tight Claude Code / Cursor / Git Product-Engineering wedge, prebuilt GitHub Release binaries above source builds, real CLI output demo above the fold, and plain-English outcomes before mathematical details.
- **Expanded stdio MCP Server**: now exposes **16** built-in tools (added `bg_bet` and `bg_check_privacy`, plus `lens` on `bg_recall` and `bg_context`).

## [0.6.0] - 2026-12-15

### Added
- **Behavioral Psychology Safeguards for Product & Knowledge Teams**:
  - **Anti-Confirmation-Bias Steelman Slot (`src/search.rs`)**: `bg_recall` (`RecallResult.counter_evidence`) reserves up to 3 disconfirming items (active contradictions, fired triggers, killed/superseded prior bets, and shipped compromises) on every retrieval.
  - **Prospective Memory `trigger_watcher` (`src/diagnose.rs`, `src/lib.rs`)**: parses `YYYY-MM-DD`, `YYYY-MM`, and `Q1..Q4 YYYY` deadlines—plus file/module references—in `decision-traces.md`, automatically promoting expired workarounds to open `prospective_trigger_fired` gaps during `refresh` and `check-pr`.
  - **Zeigarnik Open-Loop Tension (`src/scanner.rs`)**: counts unresolved commitments (`- [ ]`, `TBD`, `pending sign-off`, `NEEDS_DECISION`, `status: open-decision`) and applies a bounded anti-decay boost on `universe: live` active documents.
  - **Availability-Bias Parroting Detector (`src/audit.rs`)**: flags point-in-time incident/bug notes cited across `>= 3` forward-planning documents.
  - **Sunk-Cost Zombie Detector (`src/audit.rs`)**: surfaces `universe: live` domains accumulating `>= 4` active planning documents over 30–60+ days with zero linked code, tickets, or evidence.
- **Universe Lifecycle & Reverse Inbound Consumers (`src/scanner.rs`, `src/graph.rs`, `src/contradictions.rs`, `src/topology.rs`, `src/diagnose.rs`)**:
  - Added `universe: live | leftover | ghost` frontmatter support (`files_v2` SQLite cache) so parked legacy notes (`leftover`) and aspirational specs (`ghost`) do not pollute contradictions, Sheaf symbol drift, or $H_1$ holes.
  - Added `external-consumers.md` parsing (`check-pr`) and `-uall` untracked matching so broken downstream repos, hooks, and schedulers surface before merge.
- **Cross-Profession Domain Profiles (`src/config.rs`, `braingraph init --profile`)**:
  - Built-in profiles for `product`, `legal`, `finance`, `clinical`, `consulting`, `research`, and `sales` tuning folder roots, starter traces, and behavioral audit keywords.
- **ICM Import Pointer Support (`src/lint.rs`)**: exempts single-line `@AGENTS.md` pointer files from broken-link noise.

## [0.5.0] - 2026-12-09

### Added
- **Closed-Loop `Expected -> Actual -> Gap -> Fix` Diagnostics (`src/diagnose.rs`, `braingraph diagnose`, MCP `bg_diagnose`)**: unifies contradictions, Sheaf doc-code symbol drift, Homological $H_1$ cycles, 3-way ticket drift (`stale_doc_for_ticket` / `undocumented_ticket`), and supersession cycles into structured remediation cards written to `.braingraph/diagnostics.json` and `.braingraph/DIAGNOSIS.md`.
- **Decision-Trace Suppression (`src/contradictions.rs`)**: cross-checks contradictions against `decision-traces.md`, moving explained compromises from `open` into `Accepted Compromises (Explained by Decision Traces)`.
- **Auto-Attached `active_gaps` (`src/search.rs`, `src/topology.rs`)**: `cmd_recall` (`bg_recall`) and `cmd_context` (`bg_context`) automatically attach open `DiagnosticGap` items touching retrieved nodes.
- **Git-Diff PR Gate (`braingraph check-pr --base main`, MCP `bg_check_pr`)**: scopes diagnostics to changed files + 1-hop `references_code` / `implements_ticket` neighbors with optional `--fail-on-high` exit code `2` for CI.
- **Expanded stdio MCP Server**: now exposes **14** built-in tools (added `bg_diagnose` and `bg_check_pr`).

## [0.4.0] - 2026-12-09

### Added
- **Generic 3-Way `Tickets <-> Docs <-> Code` Sync (`src/tickets.rs`, `braingraph sync`, MCP `bg_sync_tickets`)**: zero-dependency sync adapters for Jira REST/ADF JSON, Linear GraphQL JSON, GitHub CLI/REST JSON, and Generic JSON writing atomic Markdown snapshots under `.braingraph/sources/<provider>/` and indexing directly into SQLite FTS5.
- **Git Commit-to-Ticket Linker (`src/hypergraph.rs`)**: scans commit messages for `[A-Z]+-\d+` and `#\d+` issue references and emits `EXTRACTED` `implements_ticket` edges connecting modified code files directly to canonical ticket snapshots.
- **Ticket-vs-Doc Cross-Domain Contradictions (`src/contradictions.rs`)**: runs unit-aware numeric/scope claim comparisons across active tickets vs. active PRDs/specs (`ticket-vs-doc` domain).
- **3-Way Drift Radar (`src/topology.rs`, `HUBS.md`)**: detects `stale_doc_for_ticket` (ticket updated after code-linked PRD without doc-to-ticket linkage) and `undocumented_ticket` (ticket touching code with zero active docs).
- **Expanded stdio MCP Server**: now exposes **12** built-in tools (added `bg_sync_tickets`).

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
