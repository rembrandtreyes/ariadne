<h1 align="center">
  :thread: Ariadne
</h1>

<p align="center">
  <strong>The thread through the labyrinth -- universal dependency graph for AI coding agents</strong>
</p>


<p align="center">
  <a href="#install">Install</a> |
  <a href="#quick-start">Quick Start</a> |
  <a href="#features">Features</a> |
  <a href="#how-it-works">How It Works</a> |
  <a href="#mcp-integration">MCP Integration</a> |
  <a href="#claude-code-integration">Claude Code</a> |
  <a href="#performance">Performance</a> |
  <a href="#configuration">Configuration</a>
</p>

<p align="center">
  <a href="https://github.com/rembrandtreyes/ariadne/actions"><img src="https://github.com/rembrandtreyes/ariadne/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/rembrandtreyes/ariadne/blob/main/LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg" alt="License"></a>
</p>

---

## Why?

AI coding agents change code without seeing how it connects to the rest of the codebase. A renamed function breaks three callers; a refactor turns into whack-a-mole.

**Ariadne gives your agent a map of the codebase** -- functions, calls, imports and class hierarchies across nine languages, in a local index it can query before it edits.

### How Ariadne compares

Three open-source code-graph servers lead this field. The table records what each project's README states as of 2026-11-29. "Not stated" means the README does not mention it, not that the feature is absent.

| | Ariadne | [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) | [CodeGraph](https://github.com/colbymchenry/codegraph) | [GitNexus](https://github.com/abhigyanpatwari/GitNexus) |
|---|---|---|---|---|
| Licence | MIT or Apache-2.0 | MIT | MIT | PolyForm Noncommercial |
| Languages | 9 | 164 languages and file formats | 20+ | 18 |
| Call resolution uses types | Rust, TypeScript, JavaScript, Python; other languages by scope and import | Yes | Not stated | Yes |
| Installer writes agent config | No | Yes | Yes | Yes |
| File watcher | Yes | Yes | Yes | Yes |
| Community detection | Yes | Yes | Not stated | Not stated |
| Routes or cross-service calls linked | Yes | Yes | Routes to handlers | Not stated |
| Change impact | Yes, with WILL/MAY certainty tiers | Yes, with risk classification | Yes | Yes |
| Tests affected by a change | Yes, ordered | Experimental | Not stated | Not stated |
| Architecture rules enforced in CI | Yes | Not stated | Not stated | Not stated |
| Git history fused with the graph | Yes | Not stated | Not stated | Not stated |
| SCIP export | Yes | Not stated | Not stated | Not stated |
| LSP server | Yes | Not stated | Not stated | Not stated |
| Embedding search | No | Yes, bundled model | Not stated | Yes |
| Semantic rename | No | Not stated | Not stated | Yes |
| Telemetry | None | None | Anonymous, opt-out | Not stated |

[Serena](https://github.com/oraios/serena) takes a different route: it drives language servers instead of storing a graph, and adds symbol-level editing.

**Known limits.** Call edges are linked only on evidence: scope, import, qualifier or receiver type. Rust, TypeScript, JavaScript and Python resolve receivers from types; Go, Java, C#, Ruby and PHP link what scope and imports decide. A call the evidence does not settle is left unlinked with a label saying why, so graphs miss method calls on values whose type cannot be read from the source. [Accuracy](#accuracy) has the measured figures. Setup takes manual steps: build the binary, run `ariadne index`, and add the server to your agent's MCP config.

## Install

**Cargo (from git):**
```bash
cargo install --git https://github.com/rembrandtreyes/ariadne
```

> Not on crates.io yet — the `ariadne` crate name belongs to the
> (excellent, unrelated) diagnostics library. A publish under a distinct
> package name is planned; the binary will stay `ariadne`.

**From source:**
```bash
git clone https://github.com/rembrandtreyes/ariadne
cd ariadne
cargo build --release
```

There are no prebuilt binaries or package-manager installs yet.

## Quick Start

```bash
# Index your codebase
ariadne index .

# Search for any symbol
ariadne search "UserService"

# See what breaks if you change a function
ariadne blast-radius "auth::validate_token" --depth 5

# Find dead code
ariadne dead-code --json

# Which tests need to run for your changes?
ariadne affected-tests --diff origin/main..HEAD

# Start the MCP server for your AI agent
ariadne serve

# Launch the visual dashboard
ariadne dash
```

## Features

### Dependency Graph Analysis
Ariadne builds a complete dependency graph of your codebase by parsing source files with tree-sitter grammars. It understands function calls, imports, class hierarchies, and API endpoints across nine languages.

### Blast Radius
Ask "what breaks if I change this?" and get an instant answer. Ariadne traces all direct and transitive dependents of any symbol, across files, modules, and services.

### Dead Code Detection
Find functions, classes, and methods that are never called. Ariadne uses graph reachability from entry points to identify unreachable code with confidence scores.

### Affected Tests
Map code changes to the tests that exercise them. Stop running your entire test suite -- run only what matters.

### Cross-Service Tracing
In a microservices architecture, Ariadne traces API calls across service boundaries. Define your services in `ariadne-workspace.toml` and see the full picture.

### Architectural Rules
Define boundaries in `ariadne.toml` and enforce them in CI. Prevent the kind of dependency spaghetti that makes codebases unmaintainable.

```toml
[[rules]]
name = "no-direct-db-from-handlers"
from = "src/handlers/**"
to = "src/db/**"
severity = "error"
```

### MCP Integration
Ariadne speaks the Model Context Protocol natively. Point your AI agent at Ariadne and it gains full codebase awareness:

```json
{
  "mcpServers": {
    "ariadne": {
      "command": "ariadne",
      "args": ["serve"]
    }
  }
}
```

### LSP Server
Get dependency-aware editor features: go-to-definition that understands your whole graph, find-all-references across languages, hover cards with caller/callee counts, dead-code and parse-health diagnostics, and reference-count code lenses.

```bash
ariadne lsp
```

### Web Dashboard
Visual exploration of your dependency graph with interactive force-directed layouts, search, filtering, and drill-down.

```bash
ariadne dash --port 1337
```

The dashboard also serves a small REST API: these MCP tools ship `GET /api/…`
mirrors returning the same data over HTTP for browsers, curl, and CI scripts.
MCP stays canonical; missing symbols return a structured 200 with a summary,
never a 5xx.

| MCP tool | REST mirror |
|---|---|
| `get_entry_points` | `GET /api/entry_points` |
| `get_complexity_hotspots` | `GET /api/complexity_hotspots` |
| `get_god_objects` | `GET /api/god_objects` |
| `get_dependency_path` | `GET /api/dependency_path` |
| `propose_edit_plan` | `GET /api/propose_edit_plan` |

The rest of the MCP surface is MCP-only by design — see "When to use REST vs
MCP" in [`docs/AGENT-GUIDE.md`](docs/AGENT-GUIDE.md).

### Plugin System (experimental)
A WASM plugin runtime (WIT interface below, behind the non-default `plugins` feature) ships with install/scaffold tooling via `ariadne plugin`. Parser plugins are **not yet invoked by the indexing pipeline** — the wiring from plugin runtime to language dispatch is still in progress, so today plugins can be built and validated but not used during `ariadne index`.

```wit
get-info: func() -> language-info;
parse-file: func(source: string, file-path: string) -> parse-result;
```

### File Watcher
Keep your index fresh automatically. Ariadne watches for file changes and incrementally re-indexes only what changed — one transaction per save batch, honoring the same exclude rules as full indexing. Each batch re-resolves imports, calls, heritage, entry points, dead code, and execution flows; the heavier analytical layers (coupling, git history, communities) refresh on the next full `ariadne index`.

```bash
ariadne watch --serve
```

## Claude Code Integration

Ariadne is purpose-built for AI coding agents. Add it to Claude Code's MCP config and your agent gains full codebase awareness — no more blind grep loops.

**`~/.claude/claude_desktop_config.json` (or Claude Code MCP settings):**

```json
{
  "mcpServers": {
    "ariadne": {
      "command": "ariadne",
      "args": ["serve"]
    }
  }
}
```

Run `ariadne index .` once in your project root first. The MCP server reads from the local `.ariadne.db` index.

### Available MCP Tools

Ariadne ships 32 MCP tools grouped by intent. See [`docs/AGENT-GUIDE.md`](docs/AGENT-GUIDE.md) for decision-tree guidance on which tool to pick for which task.

**Onboarding & triage** — "what am I looking at?"

| Tool | What it answers |
|---|---|
| `get_entry_points` | "Where does execution start — `main`, HTTP handlers, framework callbacks?" |
| `get_god_objects` | "Which symbols are most depended on? Handle these carefully." |
| `get_codebase_health` | "Letter grade A–F with dead code ratio, cycles, coupling, modularity." |
| `compute_file_risk` | "Per-file 0–1 risk score combining churn, coupling, fan-in, dead-proximity." |
| `get_complexity_hotspots` | "Top 50 symbols by combined fan-in × fan-out × churn × volatility." |

**Change impact** — "what breaks if I do X?"

| Tool | What it answers |
|---|---|
| `blast_radius` | "What breaks if I change this — categorized by certainty (WILL / MAY)." |
| `diff_impact` | "Given changed files: affected symbols + blast radius + affected tests in one call." |
| `affected_tests` | "Minimum test set that transitively covers changed files." |
| `propose_edit_plan` | "Ordered edit sequence for callers when refactoring a symbol — leaves-first, with cycle detection." |
| `get_dependency_path` | "Shortest directed call path from symbol A to symbol B." |

**Deep-dive on a specific symbol** — "explain this code"

| Tool | What it answers |
|---|---|
| `why_symbol` | "One narrative: role, callers, callees, blast radius, coupled files." |
| `get_symbol_history` | "Creation date, last modification, author count, volatility — git temporal." |
| `get_symbol_health` | "0–1 score fusing stability, connectivity, dead-code status." |
| `get_heritage` | "Inheritance hierarchy: parent classes/interfaces + child subclasses." |
| `get_execution_flows` | "Ordered call paths from entry points that pass through this symbol." |

**Navigation** — "find the thing"

| Tool | What it answers |
|---|---|
| `search_symbol` | "Find anything named X across the whole codebase (FTS + fuzzy)." |
| `get_context` | "Callers, callees, file, signature, dead status, coupled files." |
| `get_imports` | "All imports for a file with resolution status." |
| `get_file_summary` | "Every symbol and import in a file, plus its `parse_error_count` parse-trust signal." |
| `get_dependents` | "Upstream callers of a symbol." |
| `get_dependencies` | "Downstream callees of a symbol." |
| `get_file_dependencies` | "Files this file depends on (with connecting symbol pairs + transitive depth)." |
| `get_file_dependents` | "Files that depend on this file (with connecting symbol pairs + transitive depth)." |

**Structural exploration** — "what's the shape?"

| Tool | What it answers |
|---|---|
| `get_call_chain` | "Full call tree from a symbol, rendered as Mermaid flowchart." |
| `detect_cycles` | "Circular dependencies via Kosaraju SCC — returns cycles with symbols + length." |
| `get_boundaries` | "Module boundaries: internal vs cross-boundary call details + modularity scores." |
| `get_coupling` | "Top coupled file pairs by git co-change strength (implicit dependencies)." |
| `get_communities` | "Detected module communities with symbol counts + modularity scores." |
| `get_api_endpoints` | "All detected HTTP/RPC endpoints with method, path, handler, file." |
| `get_code_smells` | "Volatility spikes, bottlenecks, shotgun-surgery risks, dead code." |
| `find_dead_code` | "Unreachable functions and methods (never called from any entry point)." |
| `get_complexity` | "Codebase-wide counts: files, symbols, calls, dead, resolution rate, languages." |

### Before and After

**Without Ariadne** — the agent wants to know what breaks if `generatePost` is renamed:
```
1. rg "generatePost" src/           # text matches, including comments and strings
2. Read each matching file
3. Trace callers by hand
4. Ask again: "what calls those?"
5. Indirect callers remain uncertain
```

**With Ariadne** — same question, one tool call (illustrative output):
```
blast_radius("generatePost")
→ WILL BREAK (direct): [PostEditor, usePostDraft, ScheduleModal]
→ MAY BREAK (indirect): [PublishQueue, analytics/track]
```

### Keep your index fresh

Run Ariadne as a background service that watches for file changes and keeps the MCP server alive:

```bash
ariadne watch --serve
```

This does two things at once: re-indexes only changed files when they save, and keeps the MCP server resident so queries skip process start-up. [Performance](#performance) has measured figures for both.

For CI or one-shot use, `ariadne serve` starts the server against a static index.

### Steer your AI agent

Claude Code and other MCP-compatible agents will pick up Ariadne's tools automatically. Adding a `CLAUDE.md` (or equivalent project instruction file) makes their tool preference consistent:

```markdown
# Code Search — Use Ariadne MCP Tools

Ariadne is indexed for this codebase. Prefer Ariadne MCP tools over
built-in Grep/Glob/Read for code navigation: they return resolved
structure (callers, callees, imports) in one call.

## Tool Substitution Table

| Instead of this              | Use this Ariadne tool   |
|------------------------------|-------------------------|
| Grep for a function/class    | `search_symbol`         |
| Read a file for its shape    | `get_file_summary`      |
| Multiple Reads to trace callers | `get_context`        |
| Grep to find who uses symbol | `get_dependents`        |
| Grep to assess change impact | `blast_radius`          |
| Glob/stats on the codebase   | `get_complexity`        |

## When to use built-in tools

- Reading a file to understand *implementation* (not structure)
- Writing or editing files — Ariadne is read-only
- Searching for string literals, comments, or patterns (not symbols)
- Before `ariadne index .` has been run
```

### Setup checklist

```bash
# 1. Index your project (run once per project, re-run after major changes)
ariadne index .

# 2. Add to .gitignore — the DB is local, not for committing
echo ".ariadne.db" >> .gitignore

# 3. Start the watch server (persistent MCP + live re-index)
ariadne watch --serve

# 4. Verify Claude Code sees the tools — in a Claude Code session:
#    "List the available Ariadne MCP tools"
#    Should return: search_symbol, get_context, blast_radius, ...
```

Add `ariadne watch --serve` to your project's dev startup script (Makefile, `package.json` scripts, Procfile) so it runs alongside your dev server.

## How It Works

1. **Parse** -- Tree-sitter grammars extract symbols, calls, and imports from source files
2. **Store** -- Everything goes into a local SQLite database (`.ariadne.db`)
3. **Resolve** -- Import paths are resolved to actual symbols; call targets are linked
4. **Graph** -- An in-memory petgraph is built for fast traversal queries
5. **Query** -- Blast radius, dead code, affected tests and the other analyses are answered from the stored graph
6. **Serve** -- Results are exposed via MCP, LSP, HTTP dashboard, or CLI

## Configuration

### Repository Config (`ariadne.toml`)

```toml
languages = ["python", "typescript", "go"]
exclude = ["vendor/**", "generated/**"]
entry_points = ["src/main.py", "src/index.ts"]

[[rules]]
name = "no-circular-imports"
from = "src/**"
to = "src/**"
type = "no-circular"
severity = "error"
```

### Workspace Config (`ariadne-workspace.toml`)

```toml
[[services]]
name = "api-gateway"
path = "gateway"
base_url = "http://localhost:8000"
language = "python"

[[services]]
name = "auth-service"
path = "auth"
base_url = "http://localhost:8001"
language = "typescript"
```

## CI Integration

Ariadne is a single static binary, so CI integration is three commands — no
dedicated action required:

```yaml
- name: Enforce architecture rules
  run: |
    ariadne index .
    ariadne check-rules
    ariadne affected-tests --diff origin/main..HEAD
```

## Performance

Measured on this repository's own `src/` directory by a committed script. The figures below are from one run of a release build on a 4-core Linux VM on 2026-11-29; rerun the command for your machine.

```bash
bench/baseline.sh --release
```

| Operation | Result | JSON field |
|---|---|---|
| Cold index, median of 3 runs | 0.51 s | `timing.cold_index_seconds_median` |
| Symbol search over MCP, resident server | p50 0.4 ms, p95 0.6 ms | `timing.mcp.search` |
| Blast radius over MCP, resident server | p50 8.1 ms, p95 11.9 ms | `timing.mcp.impact` |
| Symbol search from the CLI, including process start | median 5 ms | `timing.cli_search_ms_median` |

The same script reports how call sites were resolved and the size of the MCP tool surface.

### At three repository sizes

A second script measures three pinned open-source repositories. One run of a release build on the same 4-core, 15 GB Linux VM, 2026-11-29:

```bash
bench/scale/run.sh
```

| Repository | Tracked files | Cold index | Peak memory | Database | One-file re-index | MCP query p50 | MCP query p95 |
|---|---|---|---|---|---|---|---|
| axum 0.8.9 | 490 | 0.8 s | 46 MB | 5.5 MB | 0.2 s | 0.6 ms | 3.2 ms |
| django 6.1.3 | 7,085 | 14.8 s | 296 MB | 85.2 MB | 8.4 s | 2.5 ms | 64.6 ms |
| rust-lang/rust 1.100.1 | 63,255 | 83.2 s | 2,212 MB | 424.9 MB | 36.6 s | 8.8 ms | 361.6 ms |

Cold index is the median of three runs. The re-index column is the time `ariadne watch` takes to absorb an edit to one file; it re-resolves every call in the repository, so it grows with the repository and not with the edit. Query latency is over 300 `tools/call` requests to one `ariadne serve` process, five tools on each of 60 sampled functions. [`bench/scale/README.md`](bench/scale/README.md) has the details.

Queries are fast after indexing because:
- Symbols, calls, and imports are pre-resolved into SQLite rows
- An in-memory petgraph handles graph traversal at O(V+E)
- FTS5 full-text index on symbol names enables fuzzy search without scanning files

## Accuracy

Call edges are checked against compiler-built indexes of three pinned open-source repositories: rust-analyzer for ripgrep, scip-typescript for hono, scip-python for flask. The figures below are from 2026-11-29; the command prints them and exits non-zero if any target is missed.

```bash
bench/oracle/run.sh --gate
```

| Repository | Language | Precision | Recall | Links chosen by tie-break |
|---|---|---|---|---|
| ripgrep 16.0.0 | Rust | 99.9% | 97.9% | 0 |
| hono 4.13.23 | TypeScript | 99.7% | 85.7% | 0 |
| flask 3.1.3 | Python | 99.7% | 98.1% | 0 |

Precision is the share of Ariadne's call edges the compiler agrees with. Recall is the share of the compiler's call edges between repository functions that Ariadne links. The targets are 98% and 80%. [`bench/oracle/README.md`](bench/oracle/README.md) defines the terms and lists the choices behind them. Go, Java, C#, Ruby and PHP are not measured this way yet.

The resolver was developed against those three repositories. Six more were measured afterwards (`bench/oracle/run.sh --set holdout` and `--set blind`); the first run on five of them found gaps, which that README lists with the figures before and after.

Every row of the `calls` table says how it was decided: [`docs/RESOLUTION.md`](docs/RESOLUTION.md).

## Supported Languages

| Language | Parser | Symbols | Call resolution | Checked against a compiler |
|---|---|---|---|---|
| Rust | tree-sitter | Yes | Scope, imports, receiver types | Yes |
| TypeScript | tree-sitter | Yes | Scope, imports, receiver types | Yes |
| JavaScript | tree-sitter | Yes | Scope, imports, receiver types | No |
| Python | tree-sitter | Yes | Scope, imports, receiver types | Yes |
| Go | tree-sitter | Yes | Scope, package, imports | No |
| Java | tree-sitter | Yes | Scope, imports | No |
| C# | tree-sitter | Yes | Scope, imports | No |
| Ruby | tree-sitter | Yes | Scope, imports | No |
| PHP | tree-sitter | Yes | Scope, imports | No |

How calls are resolved differs by language; see Known limits above.

## License

Licensed under either of:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
