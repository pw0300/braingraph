<p align="center">
  <img src="assets/hero-banner.png" alt="BrainGraph — Cognitive & Topological Memory Engine" width="100%" />
</p>

<h1 align="center">BrainGraph</h1>

<p align="center">
  <strong>AI memory tools store facts. Product and leadership teams fail from cognitive biases and unrecorded compromises.</strong>
</p>

<p align="center">
  <a href="CHANGELOG.md"><img src="https://img.shields.io/badge/version-v0.6.0-f59e0b?style=flat-square" alt="Version v0.6.0" /></a>
  <img src="https://img.shields.io/badge/rust-single%20binary-0f172a?style=flat-square&logo=rust" alt="Pure Rust Single Binary" />
  <img src="https://img.shields.io/badge/MCP-14%20built--in%20tools-10b981?style=flat-square" alt="14 MCP Tools" />
  <img src="https://img.shields.io/badge/profiles-7%20professions-38bdf8?style=flat-square" alt="7 Profession Profiles" />
  <img src="https://img.shields.io/badge/API%20cost-%240%20local--first-6366f1?style=flat-square" alt="Zero API Cost" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-cbd5e1?style=flat-square" alt="MIT License" /></a>
</p>

---

## The Thesis: Storage Is Solved. Reality Drift & Cognitive Bias Are Not.

Every AI memory framework today (Mem0, Zep/Graphiti, Cognee, vector RAG) optimizes **fact recall** — retrieving chunks that look textually similar to your prompt.

In real product, engineering, legal, and investment teams, failures rarely come from a missing chat log. They happen in the **Reality Gap**:

1. **Intents vs. Shipped Reality drift silently:** Your PRD says `$49/mo` and `14-day onboarding`; billing code enforces `$79` and `30 days`; Jira closes tickets no spec mentions.
2. **Compromises evaporate while deadlines stay:** Someone ships a pragmatic shortcut ("good enough until 10 enterprise logos"), writes it in Slack, and two quarters later nobody remembers *why* — or *when* the trigger to revisit fired.
3. **Similarity search amplifies human cognitive biases:** Vector similarity is a mathematical **confirmation bias machine** — it retrieves notes that agree with your framing while hiding killed experiments, contradictions, open commitments, and vivid incident parroting.

**BrainGraph** closes that loop in a single local Rust binary over **embedded SQLite FTS5 + stdio MCP** — with **zero cloud dependencies** and **zero LLM API calls**.

<p align="center">
  <img src="assets/reality-gap-visual.png" alt="The Reality Gap: Specs & Ideals vs. Shipped Reality bridged by Decision Traces" width="100%" />
</p>

---

## Six Behavioral Psychology Safeguards (Not Just Graph RAG)

Most memory systems treat notes as flat text. BrainGraph encodes **human cognitive psychology** directly into Rust ranking, diagnostics, and hygiene audits:

<p align="center">
  <img src="assets/psychology-pm-map.svg" alt="Six Behavioral Psychology Safeguards in BrainGraph" width="100%" />
</p>

| Cognitive Mechanism | How AI RAG / Teams Fail | What BrainGraph Does in Code |
|---|---|---|
| **Confirmation Bias** | Similarity search feeds you docs agreeing with your query, hiding killed bets. | **Steelman Counter-Evidence (`RecallResult.counter_evidence`):** reserves 1–3 slots on `bg_recall` for contradictions, fired triggers, retired priors, and tradeoffs. |
| **Prospective Memory** | Workarounds ("revisit Q3 / when file X changes") rot because nothing watches the trigger. | **Trigger Watcher (`evaluate_prospective_triggers`):** parses dates (`YYYY-MM-DD`, `YYYY-MM`, `Q1..Q4 YYYY`) & file paths in `decision-traces.md`, promoting due rows to open gaps. |
| **Availability Heuristic** | One dramatic bug gets parroted into every strategy deck, PRD, and roadmap. | **Availability Parroting Audit (`availability_parroting`):** flags incident/outage notes cited across `>= 3` forward-planning documents. |
| **Zeigarnik Effect** | Unresolved decisions (`TBD`, `- [ ]`, `open-decision`) fade at the same rate as closed notes. | **Open-Loop Anti-Decay (`count_open_loops`):** protects live unfinished commitments from memory decay until resolved. |
| **Sunk-Cost Escalation** | Teams write v8 specs for unshipped "zombie" bets because killing them feels like loss. | **Zombie & Universe Guards (`sunk_cost_zombies` + `universe:`):** flags domains with high doc churn & zero shipped execution; isolates `ghost` specs & `leftover` legacies. |
| **Memory Interference** | Keyword-heavy `v1` specs poison `v2` retrieval; sibling drafts crowd top-k context. | **0.85x Supersession Redirect + Lateral Inhibition:** funnels `v1` seed mass onto canonical `v2` targets (`4/4` traps passed) and diversifies sibling hits (`--diverse`). |

---

## Beyond Software: One Engine Across 7 Professions

Software repos happen to have `.rs`/`.py`/`.ts` files and Jira tickets. **The underlying invariant is universal across every high-stakes knowledge profession**:

- **Plane 1 (Intent / Policy):** What we promised or hypothesized (`PRDs`, `Playbooks`, `IC Memos`, `Clinical SOPs`)
- **Plane 2 (Reality Evidence):** What actually executed (`Source Code + Tickets`, `Redlined Contracts`, `Ledger Actuals`, `Trial Deviations`)
- **Plane 3 (Prospective Decision Trace):** What compromise we knowingly accepted — and the trigger that forces us to re-evaluate it

<p align="center">
  <img src="assets/professions-matrix.svg" alt="Universal 3-Plane Cognitive Memory Across 7 Professions" width="100%" />
</p>

Initialize any workspace with a domain-tuned preset (configuring folders, starter traces, and behavioral bias keywords):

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

## Architecture & Topological Drift Radar

BrainGraph treats your documentation and codebase as one topological complex — finding drift *before* agents hallucinate or PRs ship broken contracts:

<p align="center">
  <img src="assets/architecture.svg" alt="BrainGraph v0.6.0 Architecture" width="100%" />
</p>

- **3-Way Reality Alignment (`Tickets <-> PRDs <-> Code`):** Syncs Jira (incl. ADF), Linear, GitHub Issues, or Generic JSON (`bg_sync_tickets`), extracts git commit issue links (`implements_ticket`), and flags `stale_doc_for_ticket` or numeric `ticket_vs_doc` contradictions.
- **Sheaf Symbol Drift & $H_1$ Holes:** Flags specs referencing removed code functions (`` `removed_fn()` ``), detects coupled code modules lacking shared spec links (unclosed 4-cycles), and pinpoints structural bottlenecks via Forman-Ricci curvature ($4 - \deg(u) - \deg(v) + 3\triangle(e)$).
- **Reverse Inbound Consumers (`external-consumers.md`):** Links only walk outward; `braingraph check-pr` also flags external repos, hooks, or cron jobs whose target paths you just modified.
- **Universe Lifecycle (`universe: live | leftover | ghost`):** Tag aspirational proposals `ghost` and parked history `leftover` so real-world drift checks never cry wolf on future ideas.

---

## Reproducible Benchmarks (`examples/demo-repo`)

Run locally in ~2 seconds with **zero network calls** via `braingraph --root examples/demo-repo eval --suite examples/demo-repo/benchmark.json` (12 queries including 4 deliberate `v1` vs. `v2` supersession traps):

<p align="center">
  <img src="assets/benchmark-chart.svg" alt="BM25 Only vs BrainGraph PPR Benchmark" width="100%" />
</p>

| Strategy | Hit@1 | Hit@3 | Hit@5 | MRR@5 | Supersession Traps Passed |
|---|---:|---:|---:|---:|---:|
| **`bm25_only` (SQLite FTS5)** | 0.667 | 0.917 | 1.000 | 0.794 | **0 / 4** (`0.0%`) |
| **`braingraph_ppr` (FTS5 + HippoRAG PPR)** | **1.000** | **1.000** | **1.000** | **1.000** | **4 / 4** (`100.0%`) |

---

## How BrainGraph Compares

| Tool | Storage | Docs + Code Unified? | Handles `superseded_by` Traps? | Contradictions & $H_1$ Topology | Behavioral Safeguards & Traces | External Runtime / API Cost |
|---|---|---|---|---|---|---|
| **Mem0** | Cloud / DB | Docs/chat only | Partial | No | No | Cloud or Python + LLM calls |
| **Graphiti (Zep)** | Neo4j / DB | Events/entities | Temporal intervals | Manual | No | Neo4j + LLM extraction calls |
| **Cognee** | Vector + Graph | Unstructured docs | No | No | No | Python + LLM extraction calls |
| **Graphify** | Code AST + HTML | Code + docs | No | No | No | Python + LLM synthesis |
| **BrainGraph v0.6** | **Git Markdown + SQLite FTS5** | **Yes (+ Jira/Linear/GH)** | **Yes (`0.85x` PPR redirect)** | **Yes (Sheaf + FRC + $H_1$)** | **Yes (Steelman + Triggers + Bias Audit)** | **None (1 Rust binary)** |

---

## Quickstart (30 Seconds)

```bash
# Install from source
git clone https://github.com/pw0300/braingraph.git
cd braingraph
cargo install --path .
```

Wire BrainGraph into any repository and AI coding agent:

```bash
cd /path/to/your-project
braingraph init --profile product    # or legal | finance | clinical | consulting | research | sales
braingraph setup claude --write      # auto-configures .mcp.json (`cursor` / `vscode` / `print`)
braingraph refresh                   # builds FTS5, graph.json, DIAGNOSIS.md, HUBS.md, capsules, graph.html
braingraph recall "billing pricing"  # returns ranked hits + active_gaps + Steelman counter-evidence
braingraph audit                     # flags orphans, availability parroting & sunk-cost zombies
braingraph check-pr --base main      # PR gate: scoped gaps, fired triggers & inbound external consumers
```

Open `.braingraph/graph.html` in any browser to explore clusters, symbols, and `EXTRACTED` / `INFERRED` / `AMBIGUOUS` edges completely offline.

---

## Built-In Stdio MCP Server (14 Tools)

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
| `bg_recall` | Supersession-aware HippoRAG PPR + L1.5 capsules + `active_gaps` + **Steelman `counter_evidence`** |
| `bg_context` | Unified docs + code symbols + capsules + traces + `active_gaps` bundle for a topic |
| `bg_explain` | Inspect a node's community, symbols, and edges grouped by confidence |
| `bg_path` | Shortest confidence-weighted path connecting any two doc or code nodes |
| `bg_diagnose` | Closed-loop `Expected -> Actual -> Gap -> Fix` + fired prospective triggers |
| `bg_check_pr` | Git-diff PR gate: scoped gaps, fired triggers, and **inbound external consumers** |
| `bg_write_gate` | Pre-write deduplication gate (`ADD` / `UPDATE` / `NOOP`) |
| `bg_record_trace` | Atomically append an Ideal-vs-Compromise row + trigger to `decision-traces.md` |
| `bg_remember` | Capture a crisp Markdown memory note and upsert SQLite FTS5 immediately |
| `bg_forget` | Non-destructively retire/supersede a doc and patch `graph.json` |
| `bg_sync_tickets` | Sync Jira/Linear/GitHub/Generic tickets into 3-way `Tickets <-> Docs <-> Code` checks |
| `bg_health` | Orphans, L1 budget, availability-bias parroting, and sunk-cost zombie audit |
| `bg_refresh` | Single-pass scan + FTS5, graph, topology, diagnostics, capsules, HTML compilation |

<details>
<summary><strong>Full CLI & Configuration Reference</strong></summary>

```bash
braingraph init [--force] [--profile product|legal|finance|clinical|consulting|research|sales]
braingraph refresh [--skip-capsules] [--no-code] [--json]
braingraph search "<query>" [--kind all|doc|code] [--limit 10] [--json]
braingraph recall "<query>" [--top-k 8] [--no-capsules] [--diverse] [--json]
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

</details>

---

## License

MIT — see [LICENSE](LICENSE). Built with zero cloud dependencies so engineering, product, and knowledge teams own their institutional judgment permanently.
