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

In your project, one command sets up your coding agent and builds the index:

```bash
ariadne install
```

It writes the MCP server entry each agent reads and a marked section in the project's instruction file (`CLAUDE.md` or `AGENTS.md`) saying when to use the tools. Claude Code, Cursor and Codex CLI are set up when found on the machine; `--agent` names others, `--dry-run` prints every file as it would be and writes nothing, and `ariadne uninstall` removes exactly what was added. Then start your agent and ask it who calls a function.

To get the `ariadne` binary:

**macOS and Linux**
```bash
curl -fsSL https://raw.githubusercontent.com/rembrandtreyes/ariadne/main/install.sh | bash
```

**Windows (PowerShell)**
```powershell
irm https://raw.githubusercontent.com/rembrandtreyes/ariadne/main/install.ps1 | iex
```

**npm**
```bash
npx ariadne-graph install
```

**Cargo**
```bash
cargo install --git https://github.com/rembrandtreyes/ariadne
```

> **No release has been tagged yet.** Until one is, `install.sh` and Cargo build from source, which needs a Rust toolchain; the PowerShell script, the npm package and the Homebrew formula in `homebrew/` need a release and do not work yet. The installers check every download against the release's `checksums.txt`.
>
> The crate will be published as `ariadne-graph`: the `ariadne` name on crates.io belongs to the (excellent, unrelated) diagnostics library. The binary is `ariadne` either way.

## Quick Start

```bash
# Set up your agent and build the index (once per project)
ariadne install

# Or use it from the command line
ariadne index .
ariadne search "UserService"
ariadne blast-radius "auth::validate_token" --depth 5
ariadne dead-code --json
ariadne affected-tests --diff origin/main..HEAD

# The MCP server your agent starts; it builds and follows the index itself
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
Ariadne speaks the Model Context Protocol over stdio. `ariadne install` registers it with your agent; by hand, the entry is:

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
`ariadne serve` keeps the index current by itself. It builds the index when there is none, catches up with files changed since the last run, and then follows file changes: one transaction per save batch, honoring the same exclude rules as full indexing. Each batch re-resolves imports, calls, heritage, entry points, dead code, and execution flows; the heavier analytical layers (coupling, git history, communities) refresh on the next full `ariadne index`. `--no-watch` turns the following off; `ariadne watch` follows changes without serving.

## Claude Code Integration

```bash
ariadne install
```

in the project writes `.mcp.json` and a marked section in `CLAUDE.md`. Claude Code asks once whether to trust the project's MCP server, then starts `ariadne serve` itself; nothing has to be indexed or kept running by hand.

As a plugin instead, with the MCP server, a skill and a session hook:

```
/plugin marketplace add rembrandtreyes/ariadne
/plugin install ariadne@ariadne
```

The plugin starts the `ariadne` binary, which has to be on `PATH`.

### Available MCP Tools

Ariadne lists four tools. Each answers a whole question in one call, names the file and line of every function it mentions, and says what it left out. [`docs/AGENT-GUIDE.md`](docs/AGENT-GUIDE.md) has the arguments and answer shapes.

| Tool | Ask it | It returns |
|---|---|---|
| `impact` | "Who calls this? What breaks if I change it? Which tests should I run?" | Callers by distance from the target, the test functions among them, and, listed apart, the calls the index could not link |
| `trace` | "How does this function reach that one? What does it call?" | The shortest chain of calls between two functions, or a function's callees level by level |
| `explore` | "Where is this defined? What is in this file?" | A definition with its source, callers and calls; a file's symbols; or name matches |
| `audit` | "What is unhealthy here?" | One check per call: `health`, `dead_code`, `cycles`, `hotspots` or `rules` |

Calls are resolved by type, so a method is not confused with a method of the same name on another type. When a name fits several definitions, the answer lists them as `candidates` and takes a `file` (and `line`) to pick one.

The server compares the index with the working tree when it starts, and re-indexes the files that changed, appeared or disappeared since the last `ariadne index`. Until that is done, and whenever an answer mentions a file edited since it was indexed, the answer carries a `stale` block naming those files.

`explore` on a file path also returns `parse_error_count`. Above zero, the parser hit syntax errors in that file and some of its symbols and calls may be missing from every answer.

All four are read-only. The 32 single-purpose tools of earlier releases are still there for one more release: start the server with `ariadne serve --tools legacy`. They are listed in the agent guide.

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
impact(symbol: "generatePost", depth: 2)
→ callers:  PostEditor (distance 1), usePostDraft (1), ScheduleModal (1),
            PublishQueue (2, via usePostDraft)
→ tests:    PostEditor.test "saves a draft" (distance 2)
→ possible_callers: plugins/run — a call by this name on a value of unknown type
```

### Keep your index fresh

Nothing to do: the server your agent starts catches the index up with the working tree and then follows file changes. An answer that mentions a file edited since it was indexed says so in a `stale` block. [Performance](#performance) has measured figures for indexing and re-indexing.

### Steer your AI agent

`ariadne install` adds this between `<!-- ariadne:start -->` and `<!-- ariadne:end -->` in `CLAUDE.md` (and `AGENTS.md` for Cursor and Codex CLI), and replaces it in place when run again:

```markdown
## Ariadne

This repository has an Ariadne call-graph index, served as the `ariadne` MCP tools.
Call them first, before Grep or Read, for questions about how code is connected:

- `impact`: who calls a function, what a change to it breaks, which tests reach it
- `trace`: how one function reaches another, or what a function calls
- `explore`: where a function, method or type is defined, with its source
- `audit`: dead code, call cycles, hotspots, architecture rules
```

### Setup checklist

```bash
# 1. In the project: set up the agent, build the index
ariadne install

# 2. The index is local, not for committing
echo ".ariadne.db*" >> .gitignore

# 3. In a Claude Code session: "List the available Ariadne MCP tools"
#    Should return: impact, trace, explore, audit
```

Cursor's and Codex CLI's file formats were written from their public documentation and are not exercised by this repository's tests the way Claude Code's is; `--dry-run` shows what would be written.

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

The resolver was developed against those three repositories. Seven more were measured afterwards (`bench/oracle/run.sh --set holdout`, `--set blind` and `--set bench`); the first run on six of them found gaps, which that README lists with the figures before and after.

Every row of the `calls` table says how it was decided: [`docs/RESOLUTION.md`](docs/RESOLUTION.md).

## With a coding agent

`bench/agent/` runs a headless coding agent on structural questions (who calls this, what does a change reach, which tests cover it, how does one function reach another) over six pinned repositories, with two model tiers, and scores each answer against a key. One arm has text search only; one has Ariadne as well. The figures are from 2026-11-29, over 30 tasks and 60 task-and-tier pairs:

```bash
python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5 \
    --baseline run-1 run-2 run-5 --criterion not-lower
```

| | With Ariadne | Text search only |
|---|---|---|
| Accuracy of the answers | 0.924 | 0.918 |
| Turns, median | 3 | 9 |
| Billed tokens, median per pair | 44% of text search's | |
| Billed tokens on the 14 hardest tasks, median | 31,009 | 116,112 |

- **The answers are as accurate, not more.** The difference is inside the noise, and the benchmark was extended once to look for one. An agent with text search gets these questions right; it takes more turns to do it.
- **The agent used Ariadne in every run.** With the 32 tools of earlier releases it used them in none.
- **Limits.** One agent, two model tiers, 30 tasks, repositories from a few hundred files to 63,255. [`bench/agent/README.md`](bench/agent/README.md) has the method, the two other graph servers that were run, and where each arm lost points.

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
