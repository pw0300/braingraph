# Changelog

All notable changes to BrainGraph are documented here.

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
