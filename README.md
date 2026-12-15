<p align="center">
  <img src="assets/hero-banner.png" alt="BrainGraph — Reality-Aligned Cognitive Memory for AI Engineering &amp; Product Teams" width="100%" />
</p>

<h1 align="center">BrainGraph</h1>

<p align="center">
  <strong>AI memory tools store facts. BrainGraph stops your AI coding agent from trusting stale specs, hidden tradeoffs, and silent code-vs-PRD drift.</strong>
</p>

<p align="center">
  <a href="CHANGELOG.md"><img src="https://img.shields.io/badge/version-v0.7.0-f59e0b?style=flat-square" alt="Version v0.7.0" /></a>
  <a href="https://github.com/pw0300/braingraph/releases/tag/v0.7.0"><img src="https://img.shields.io/badge/releases-macOS%20%7C%20Linux%20%7C%20Windows-0f172a?style=flat-square&amp;logo=rust" alt="Prebuilt Binaries" /></a>
  <img src="https://img.shields.io/badge/MCP-16%20built--in%20tools-10b981?style=flat-square" alt="16 MCP Tools" />
  <img src="https://img.shields.io/badge/safeguards-8%20cognitive%20checks-38bdf8?style=flat-square" alt="8 Behavioral Safeguards" />
  <img src="https://img.shields.io/badge/API%20cost-%240%20local--first-6366f1?style=flat-square" alt="Zero API Cost" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-cbd5e1?style=flat-square" alt="MIT License" /></a>
</p>

---

## Why BrainGraph Exists (For Claude Code, Cursor & Product Engineering Teams)

Vector RAG and chat-memory frameworks (Mem0, Zep/Graphiti, Cognee) retrieve chunks that *sound* similar to your prompt.

In real engineering & product repositories, bugs and bad roadmap calls don't come from missing chat logs. They happen in the **Reality Gap**:

1. **Docs & Tickets Lie Quietly:** Your PRD says `$49/mo` and `14-day onboarding`; billing code enforces `$79` and `30 days`; Jira closes tickets no spec ever linked.
2. **Stale `v1` Specs Poison Agent Context:** Keyword-heavy old drafts outrank terse canonical `v2` specs, so Claude or Cursor edits against deprecated assumptions.
3. **Temporary Workarounds Rot:** Someone ships a shortcut ("revisit when 10 enterprise customers sign" or "re-check before `src/pay.rs` changes"), and nobody watches the trigger.
4. **Similarity Search Amplifies Cognitive Bias:** Standard search returns notes that agree with your framing while hiding killed bets, contradictions, unclosed decisions, and quote edits that dropped a `not`.

**BrainGraph** compiles your Markdown docs, source code, Jira/Linear/GitHub tickets, and Decision Traces into one local **SQLite FTS5 + Graph + 16-tool stdio MCP server** — in a single Rust binary with **zero cloud dependencies** and **zero LLM API cost**.

<p align="center">
  <img src="assets/reality-gap-visual.png" alt="The Reality Gap: Specs &amp; Ideals vs. Shipped Reality bridged by Decision Traces" width="100%" />
</p>

---

## What It Looks Like in Practice

```text
$ braingraph recall "pricing enterprise onboarding SLA" --lens strategy

=== Recall: 'pricing enterprise onboarding SLA' (lens=strategy, seeds=4) ===
[2.418] (doc / active)     docs/specs/sla-v2.md — Canonical 30-Day Enterprise SLA
[0.412] (doc / superseded) docs/specs/sla-v1.md — Legacy 14-Day Draft (superseded_by [[sla-v2]])
Decision traces:
  | enterprise-sla | 14-day SSO onboarding | Security review queue caps throughput | 30-day enterprise SLA | Q1 2027 audit | [[sla-v2]] |
Counter-Evidence (Anti-Confirmation-Bias):
  - [prior_retired]        docs/specs/self-serve-trial.md — Killed after activation drop
  - [superseded_alternative] docs/specs/sla-v1.md — Prior approach superseded by docs/specs/sla-v2.md

$ braingraph check-pr --base main

=== check-pr (base=main, changed=1, open_gaps=2, external_consumers=1, high=1, passed=false) ===
- [HIGH | prospective_trigger_fired] Changed `src/pay.rs` matched trace trigger | Fix: Re-evaluate billing compromise
- [MEDIUM | stale_doc_for_ticket] Ticket PROJ-101 updated after billing-spec.md without cross-link
- [EXTERNAL | Microservice] Checkout Service (checkout/Cargo.toml) <- `src/pay.rs` | Impact: Breaks billing contract

$ braingraph bet scorecard

Total: 6 | Open: 2 | Resolved: 4 (hits=3, partial=0, miss=1) | Hit Rate: 75.0% | Brier Score: 0.0825
```

---

## 30-Second Quickstart (Prebuilt Binaries First)

Download the prebuilt `v0.7.0` binary from [GitHub Releases](https://github.com/pw0300/braingraph/releases/tag/v0.7.0):

```bash
# macOS (Apple Silicon)
curl -L https://github.com/pw0300/braingraph/releases/download/v0.7.0/braingraph-macos-arm64.tar.gz | tar xz
sudo mv braingraph /usr/local/bin/

# Linux (x86_64)
curl -L https://github.com/pw0300/braingraph/releases/download/v0.7.0/braingraph-linux-x86_64.tar.gz | tar xz
sudo mv braingraph /usr/local/bin/
```

```powershell
# Windows (PowerShell x86_64)
Invoke-WebRequest https://github.com/pw0300/braingraph/releases/download/v0.7.0/braingraph-windows-x86_64.zip -OutFile braingraph.zip
Expand-Archive braingraph.zip -DestinationPath "$env:USERPROFILE\.local\bin" -Force
```

<details>
<summary>Or install from source with Cargo</summary>

```bash
cargo install --git https://github.com/pw0300/braingraph --tag v0.7.0
```

</details>

Wire BrainGraph into your repo and AI editor:

```bash
cd /path/to/your-repo
braingraph init --profile product    # or legal | finance | clinical | consulting | research | sales
braingraph setup claude --write      # auto-configures .mcp.json (`cursor` | `vscode` | `print`)
braingraph refresh                   # builds FTS5, graph.json, DIAGNOSIS.md, HUBS.md, capsules, graph.html
braingraph recall "billing pricing" --lens code
braingraph check-pr --base main      # PR gate: scoped drift, fired triggers & external consumers
braingraph check-privacy --quotes    # blocklist leak scan + dropped-negation quote checker
```

Open `.braingraph/graph.html` in any browser to inspect topic clusters, symbols, and edge confidence offline.

---

## Eight Behavioral Psychology Safeguards Built Into Rust

BrainGraph encodes **human cognitive psychology** directly into ranking, audits, and diagnostics so your AI assistant protects your judgment instead of flattering it:

<p align="center">
  <img src="assets/psychology-pm-map.svg" alt="Behavioral Psychology Safeguards in BrainGraph v0.7.0" width="100%" />
</p>

| Cognitive Safeguard | Failure Prevented | How It Runs in BrainGraph |
|---|---|---|
| **1. Steelman Counter-Evidence** | Confirmation bias hides failed bets | `bg_recall` & `bg_context` reserve 1–3 `counter_evidence` slots for active contradictions, fired triggers, retired priors, and tradeoffs. |
| **2. Prospective Trigger Watch** | Temporary compromises turn permanent | Parses `YYYY-MM-DD`, `YYYY-MM`, `Q1..Q4 YYYY`, and changed file paths in `decision-traces.md`, surfacing `prospective_trigger_fired` gaps. |
| **3. Hindsight Calibration Ledger** | "We always knew it would ship" | `braingraph bet add \| resolve \| scorecard` logs immutable ex-ante confidence bets in `prediction-ledger.md`, computes **Brier Score**, and flags overdue reviews. |
| **4. Encoding Specificity Lenses** | Strategy decks pollute debugging (or vice versa) | `--lens strategy \| prd \| code \| qa \| all` tailors retrieval weights to your active task mode across CLI & MCP. |
| **5. Peak-End Burst Damping** | One loud launch day exaggerates importance | Tracks deduplicated ISO access dates in `access_stats.json` (`10` hits in `1` day = `1` spaced reinforcement in FSRS stability). |
| **6. Zeigarnik Open-Loop Tension** | Unresolved TBDs decay before sign-off | Counts `- [ ]`, `TODO:`, `TBD:`, and `open-decision` status to shield live commitments from forgetting decay. |
| **7. Availability & Sunk-Cost Audit** | One bug hijacks every plan; dead specs linger | `audit` flags incident notes parroted across `>= 3` plans (`availability_parroting`) and aged domains with zero shipped code/tickets (`sunk_cost_zombies`). |
| **8. Supersession + Lateral Inhibition** | `v1` specs poison `v2`; sibling drafts crowd results | Redirects `0.85x` PPR mass from superseded notes onto canonical targets and diversifies top-k neighbors (`--diverse`). |

Plus a built-in **Privacy & Quote Integrity Guard (`braingraph check-privacy --quotes`)** that blocks private/client terms (`keep-out.txt`) and catches ellipsized quotes (`"works ... cleanly"`) whose omitted middle span dropped a negation (`not`, `never`, `without`, etc.).

---

## Reproducible Retrieval Benchmarks (`examples/demo-repo`)

Run locally in ~2 seconds with **zero network calls** via `braingraph --root examples/demo-repo eval --suite examples/demo-repo/benchmark.json` (12 queries including 4 deliberate `v1` vs. `v2` supersession traps):

<p align="center">
  <img src="assets/benchmark-chart.svg" alt="BM25 Only vs BrainGraph PPR Benchmark" width="100%" />
</p>

| Strategy | Hit@1 | Hit@3 | Hit@5 | MRR@5 | Supersession Traps Passed |
|---|---:|---:|---:|---:|---:|
| **`bm25_only` (SQLite FTS5)** | 0.667 | 0.917 | 1.000 | 0.794 | **0 / 4** (`0.0%`) |
| **`braingraph_ppr` (FTS5 + Supersession PPR)** | **1.000** | **1.000** | **1.000** | **1.000** | **4 / 4** (`100.0%`) |

---

## Architecture & Under the Hood: Topology & Graph Math

<p align="center">
  <img src="assets/architecture.svg" alt="BrainGraph v0.7.0 Architecture" width="100%" />
</p>

- **3-Way Reality Alignment (`Tickets <-> PRDs <-> Code`):** Syncs Jira (incl. ADF), Linear, GitHub Issues, or Generic JSON (`bg_sync_tickets`), extracts commit issue links, and detects `stale_doc_for_ticket` and numeric `ticket_vs_doc` contradictions.
- **Reverse Inbound Consumers (`external-consumers.md`):** Links walk outward, so repos silently break external scripts, MCP tools, or downstream apps. `check-pr` checks modified/untracked files against downstream prefixes (`external-consumers.md`).
- **Universe Lifecycle (`universe: live | leftover | ghost`):** Isolate aspirational proposals (`ghost`) and parked history (`leftover`) from live drift diagnostics.

<details>
<summary><strong>Under the Hood: Math, Sheaves &amp; Algebraic Topology</strong></summary>

1. **Unit-Aware Typed Claims & Sheaf Symbol Drift:** Extracts typed numeric/scope statements (`currency_usd`, `currency_inr`, `currency_eur`, `duration_days`, `percent`, `scope_count`) and checks backticked function/symbol citations (`` `removed_fn()` ``) directly against parsed Rust, Python, JS/TS, Go, and shell ASTs.
2. **Homological $H_1$ Doc–Code Cycles:** Finds unfilled 4-cycles (`DocA -> CodeB <-> CodeC <- DocD`) where coupled code modules have active specs that fail to cross-link or document their shared contract.
3. **Augmented Forman-Ricci Curvature:** Computes `FRC(e) = 4 - deg(u) - deg(v) + 3 * triangles(e)` for every graph edge, surfacing structural bottlenecks (`FRC < 0`) in `HUBS.md` and modulating PPR walks without weakening `supersedes` paths.
4. **FSRS Power-Law Stability + Synaptic Tagging & Capture:** Scores memory retention using spaced-day hits (`days.len()`), inbound links, open-loop Zeigarnik tension, and uncaptured `14`-day decay.

</details>

---

## Beyond Software: 7 Domain Profiles

Every knowledge team runs on the same 3 planes: **Intent / Policy**, **Execution Evidence**, and **Prospective Decision Traces**:

<p align="center">
  <img src="assets/professions-matrix.svg" alt="Universal 3-Plane Cognitive Memory Across 7 Professions" width="100%" />
</p>

```bash
braingraph init --profile product      # Docs + Code + Jira/GitHub 3-way drift (default)
braingraph init --profile legal        # Policies, MSAs, Redlines & Dispute Parroting
braingraph init --profile finance      # IC Memos, Models, KPIs & Drawdown Triggers
braingraph init --profile clinical     # SOPs, Trials & Adverse-Event Parroting
braingraph init --profile consulting   # SOWs, Fieldwork & Political Compromises
braingraph init --profile research     # Hypotheses, Null Results & Experiments
braingraph init --profile sales        # Pricing Floors, Deals & Discount Triggers
```

---

## Built-In Stdio MCP Server (16 Tools)

Add BrainGraph to `.mcp.json` (or run `braingraph setup claude --write`):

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

| Tool | Purpose |
|---|---|
| `bg_search` | Fast SQLite FTS5 BM25 search across docs, code, and tickets |
| `bg_recall` | Supersession PPR + `--lens` workflow weighting + `active_gaps` + Steelman `counter_evidence` |
| `bg_context` | Unified docs + code symbols + L1.5 capsules + traces + `active_gaps` + `counter_evidence` |
| `bg_explain` | Inspect a node's community, symbols, and edges grouped by confidence |
| `bg_path` | Shortest confidence-weighted path connecting any two doc or code nodes |
| `bg_diagnose` | Closed-loop `Expected -> Actual -> Gap -> Fix`, fired triggers & overdue bets |
| `bg_check_pr` | Git-diff PR gate: scoped gaps, fired triggers & inbound external consumers |
| `bg_bet` | Immutable Hindsight Calibration Ledger (`add \| resolve \| scorecard`) with Brier score |
| `bg_check_privacy` | `keep-out.txt` leak scan + `--quotes` verbatim & dropped-negation guard |
| `bg_write_gate` | Pre-write deduplication gate (`ADD` / `UPDATE` / `NOOP`) |
| `bg_record_trace` | Atomically append an Ideal-vs-Compromise row + trigger to `decision-traces.md` |
| `bg_remember` | Capture a crisp Markdown memory note and upsert SQLite FTS5 immediately |
| `bg_forget` | Non-destructively retire/supersede a doc and patch `graph.json` |
| `bg_sync_tickets` | Sync Jira/Linear/GitHub/Generic tickets into 3-way `Tickets <-> Docs <-> Code` checks |
| `bg_health` | Orphans, L1 budget, availability parroting, sunk-cost zombies & bet scorecard |
| `bg_refresh` | Single-pass scan + FTS5, graph, topology, diagnostics, capsules, HTML compilation |

## How BrainGraph Compares

| Tool | Storage | Docs + Code Unified? | Handles `superseded_by` Traps? | Drift & Bias Safeguards | Runtime / API Cost |
|---|---|---|---|---|---|
| **Mem0** | Cloud / DB | Docs/chat only | Partial | No | Cloud or Python + LLM calls |
| **Graphiti (Zep)** | Neo4j / DB | Events/entities | Temporal intervals | Manual | Neo4j + LLM calls |
| **Cognee** | Vector + Graph | Unstructured docs | No | No | Python + LLM calls |
| **Graphify** | Code AST + HTML | Code + docs | No | No | Python + LLM synthesis |
| **BrainGraph v0.7** | **Git Markdown + SQLite FTS5** | **Yes (+ Jira/Linear/GH)** | **Yes (`0.85x` PPR redirect)** | **8 Behavioral Guards + Sheaf + $H_1$ + Privacy** | **None (1 Rust binary)** |

<details>
<summary><strong>Full CLI Reference</strong></summary>

```bash
braingraph init [--force] [--profile product|legal|finance|clinical|consulting|research|sales]
braingraph refresh [--skip-capsules] [--no-code] [--json]
braingraph search "<query>" [--kind all|doc|code] [--limit 10] [--json]
braingraph recall "<query>" [--top-k 8] [--lens all|strategy|prd|code|qa] [--no-capsules] [--diverse] [--json]
braingraph context "<query>" [--top-k 8] [--lens all|strategy|prd|code|qa] [--json]
braingraph explain <node> [--json]
braingraph path <from> <to> [--json]
braingraph trace add --domain X --ideal "..." --fact "..." --compromise "..." --trigger "..."
braingraph bet add --domain X --prediction "..." --confidence 80 --kill-criterion "..." --review-date YYYY-MM-DD
braingraph bet resolve --id BET-001 --outcome hit|miss|partial [--notes "..."]
braingraph bet scorecard [--json]
braingraph check-privacy [--quotes] [--keep-out path] [--sources-dir dir] [--json]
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

</details>

---

## License

MIT — see [LICENSE](LICENSE). Built with zero cloud dependencies so engineering and product teams own their institutional judgment permanently.
