<div align="center">

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/hero-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/hero-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/hero-dark.svg">
  <img alt="Ariadne: the thread through the labyrinth. Know what a change touches before it lands." src="docs/assets/readme/hero-light.svg">
</picture>

<br>

[![CI](https://github.com/rembrandtreyes/ariadne/actions/workflows/ci.yml/badge.svg)](https://github.com/rembrandtreyes/ariadne/actions)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-D4A853?style=flat-square)](#license)
[![Rust](https://img.shields.io/badge/built_with-Rust-D4A853?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![MCP](https://img.shields.io/badge/MCP-stdio-D4A853?style=flat-square)](#mcp-integration)
[![Languages](https://img.shields.io/badge/languages-13-D4A853?style=flat-square)](#supported-languages)

**[Install](#install)** · **[Quick Start](#quick-start)** · **[Four tools](#available-mcp-tools)** · **[Change safety](#change-safety)** · **[Features](#features)** · **[How it works](#how-it-works)** · **[Benchmarks](#what-has-been-measured)** · **[Configuration](#configuration)**

</div>

<br>

AI coding agents change code without seeing how it connects to the rest of the codebase. A renamed function breaks three callers; a refactor turns into whack-a-mole.

**Ariadne says what a change touches, to the agent before it edits and to you before it merges.** It keeps a local index of functions, calls, imports and class hierarchies across thirteen languages, with every call edge decided on evidence.

### 🧭 Before the edit

Four MCP tools the agent calls instead of searching: **who calls this**, **what does changing it reach**, **which tests cover it**, **how does this function get to that one**.

<picture>
  <source media="(max-width: 600px)" srcset="docs/assets/readme/agent-demo-mobile.svg">
  <img alt="Asked to rename tax_for, an agent calls impact, which names tax_line at billing/report.py:4 as the one direct caller and test_summary_includes_tax as the test three calls back. The agent edits billing/tax.py and both references in billing/report.py; ariadne check says PASS and the test passes." src="docs/assets/readme/agent-demo.svg">
</picture>

<p align="center"><sub>An agent renaming a function in a three-file Python repository. What <code>impact</code>, <code>ariadne check</code> and the test printed is real; the agent's sentences are illustrative.</sub></p>

### 🛡️ Before the merge

`ariadne check` compares the working tree with a base revision and gives one verdict, **PASS**, **WARN** or **BLOCK**, naming the callers a change left behind.

<picture>
  <source media="(max-width: 600px)" srcset="docs/assets/readme/check-demo-mobile.svg">
  <img alt="A terminal runs ariadne check --diff origin/main after tax_for was renamed only where it is defined. The verdict is BLOCK, naming tax_line at billing/report.py:4, exit 1. After the caller is fixed, the same command gives PASS, exit 0, and names the test to run." src="docs/assets/readme/check-demo.svg">
</picture>

<p align="center"><sub>Real output of <code>ariadne check</code> on the same repository: a rename that stopped at the definition, then the same rename finished.</sub></p>

## What has been measured

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/stats-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/stats-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/stats-dark.svg">
  <img alt="98.6% to 100% of Ariadne's call edges confirmed by a compiler over 33 repositories in all 13 languages. 3 turns instead of 9 for an agent, with 44% of the tokens and the same accuracy. 0 of 1,200 references missed in renames with the MCP tools, over 64 runs. 48 of 48 callers left behind by a rename blocked by ariadne check." src="docs/assets/readme/stats-light.svg">
</picture>

Every figure comes from a committed script over pinned public repositories, and the command beside it prints it again. Where a result is not what was hoped for, it is in the table as it came out.

<details>
<summary><b>Each question, what came out, and the command that reruns it</b></summary>

<br>

| Question | What came out | Rerun |
|---|---|---|
| Do the call edges agree with a compiler? | Precision 98.6% to 100% and recall 82.2% to 100% over 33 repositories in all 13 languages, each against its language's compiler or type checker: 13 the resolvers were built against, 20 measured afterwards | `bench/oracle/run.sh` ([Accuracy](#accuracy)) |
| Does an agent answer "who calls this" questions better with Ariadne? | As accurately as with text search, 0.924 against 0.918, in 3 turns against 9 and 44% of the tokens. Not more accurately | `bench/agent/harness.py gate` ([With a coding agent](#with-a-coding-agent)) |
| Does an agent leave callers behind when it renames a function? | With Ariadne's tools, none: 0 of 1,200 references over 64 runs. Without them, 3 runs in 32 renamed the definition and nothing else | `bench/agent/edits.py gate` ([Change safety](#change-safety)) |
| Does `ariadne check` catch a caller that was left behind? | 48 of 48, each left behind alone in an otherwise complete rename (44 on the first run, before the fixes it led to). On the same renames done in full, it named no broken caller in any of 8 | `bench/agent/leftbehind.py run` ([Change safety](#change-safety)) |
| Does `ariadne check` list the tests a TypeScript pull request changed? | 362 of 389 test files (93.1%) over 90 squash-merged pull requests of five vitest and jest repositories, with only each pull request's non-test changes applied: 211 (54.2%) through calls, the rest through imports. A typical pull request selects 26.4% of a repository's test files, 0.5% through calls alone; 0.3% in the largest, and 36.3% in one whose tests reach most of its code through calls. So 90% recall is met pooled, but not with a small selection: taking the tests found through imports only up to 3 imports gives 90.0% at 19.8%. A check takes 33 s to 89 s (median per repository), 331 s on a monorepo of 41,000 TypeScript files; none reported a parse error | `bench/affected/run.sh` ([bench/affected](bench/affected/README.md)) |

</details>

<details>
<summary><b>How Ariadne compares with other code-graph servers</b></summary>

<br>

Three open-source code-graph servers lead this field. The table records what each project's README states as of 2026-11-29. "Not stated" means the README does not mention it, not that the feature is absent.

| | Ariadne | [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) | [CodeGraph](https://github.com/colbymchenry/codegraph) | [GitNexus](https://github.com/abhigyanpatwari/GitNexus) |
|---|---|---|---|---|
| Licence | MIT or Apache-2.0 | MIT | MIT | PolyForm Noncommercial |
| Languages | 13 | 164 languages and file formats | 20+ | 18 |
| Call resolution uses types | Yes, in all 13 languages; in Ruby and PHP, whose source states few types, only where it does | Yes | Not stated | Yes |
| Installer writes agent config | Yes | Yes | Yes | Yes |
| File watcher | Yes | Yes | Yes | Yes |
| Community detection | Yes | Yes | Not stated | Not stated |
| Routes or cross-service calls linked | Yes | Yes | Routes to handlers | Not stated |
| Change impact | Yes, with WILL/MAY certainty tiers | Yes, with risk classification | Yes | Yes |
| Tests affected by a change | Yes, ordered | Experimental | Not stated | Not stated |
| Architecture rules enforced in CI | Yes | Not stated | Not stated | Not stated |
| One verdict for a diff, with an exit code | Yes | Not stated | Not stated | Not stated |
| Git history joined to the call graph | Yes | Not stated | Not stated | Not stated |
| SCIP export | Yes | Not stated | Not stated | Not stated |
| LSP server | Yes | Not stated | Not stated | Not stated |
| Embedding search | No | Yes, bundled model | Not stated | Yes |
| Semantic rename | No | Not stated | Not stated | Yes |
| Telemetry | None | None | Anonymous, opt-out | Not stated |

[Serena](https://github.com/oraios/serena) works another way: it asks language servers as it goes, stores no graph, and can edit by symbol.

</details>

> [!NOTE]
> **Known limits.** Call edges are linked only on evidence: scope, import, qualifier or receiver type. Every language resolves receivers from the types the source states or implies; Ruby and PHP, which state few, link what constants, `self`, `new` and declared types decide. A call the evidence does not settle is left unlinked with a label saying why, so graphs miss method calls on values whose type cannot be read from the source. [Accuracy](#accuracy) has the measured figures.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/divider-dark.svg">
  <img alt="" src="docs/assets/readme/divider-light.svg">
</picture>

## Install

**1. Get the `ariadne` binary** (macOS and Linux):

```bash
curl -fsSL https://raw.githubusercontent.com/rembrandtreyes/ariadne/main/install.sh | bash
```

**2. In your project**, one command sets up your coding agent and builds the index:

```bash
ariadne install
```

Then start your agent and ask it who calls a function.

<details>
<summary><b>Windows, npm and Cargo</b></summary>

<br>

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

</details>

<details>
<summary><b>What <code>ariadne install</code> writes, and how to undo it</b></summary>

<br>

It writes the MCP server entry each agent reads, a marked section in the project's instruction file (`CLAUDE.md` or `AGENTS.md`) saying when to use the tools. For Claude Code, `--hook` also adds a [pre-edit hook](#at-the-edit-the-pre-edit-hook); it is off unless asked, because it costs tokens and was not shown to help. Claude Code, Cursor and Codex CLI are set up when found on the machine; `--agent` names others, `--dry-run` prints every file as it would be and writes nothing, and `ariadne uninstall` removes exactly what was added.

</details>

> [!IMPORTANT]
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

<details>
<summary><b>What <code>ariadne install</code> adds to <code>CLAUDE.md</code></b></summary>

<br>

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

</details>

<details>
<summary><b>Setup checklist</b></summary>

<br>

```bash
# 1. In the project: set up the agent, build the index
ariadne install

# 2. The index is local, not for committing
echo ".ariadne.db*" >> .gitignore

# 3. In a Claude Code session: "List the available Ariadne MCP tools"
#    Should return: impact, trace, explore, audit
```

Cursor's and Codex CLI's file formats were written from their public documentation and are not exercised by this repository's tests the way Claude Code's is; `--dry-run` shows what would be written.

</details>

### Available MCP Tools

Ariadne lists four tools. Each answers a whole question in one call, names the file and line of every function it mentions, and says what it left out. [`docs/AGENT-GUIDE.md`](docs/AGENT-GUIDE.md) has the arguments and answer shapes.

| Tool | Ask it | It returns |
|---|---|---|
| `impact` | 💥 "Who calls this? What breaks if I change it? Which tests should I run?" | Callers by distance from the target, the test functions among them, and, listed apart, the calls the index could not link |
| `trace` | 🧵 "How does this function reach that one? What does it call?" | The shortest chain of calls between two functions, or a function's callees level by level |
| `explore` | 🔎 "Where is this defined? What is in this file?" | A definition with its source, callers and calls; a file's symbols; or name matches |
| `audit` | 🩺 "What is unhealthy here?" | One check per call: `health`, `dead_code`, `cycles`, `hotspots` or `rules` |

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/blast-radius-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/blast-radius-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/blast-radius-dark.svg">
  <img alt="ariadne blast-radius plural --depth 2 on this repository: changing plural will break its 2 direct callers, to_markdown and check, and may break 3 functions two calls away: cmd_check, check_repository, and the test a_report_renders_as_json_markdown_and_sarif." src="docs/assets/readme/blast-radius-light.svg">
</picture>

<p align="center"><sub>What changing one small function in this repository reaches within two calls, from <code>ariadne blast-radius plural --depth 2</code>.</sub></p>

<details>
<summary><b>Before and after: the same question, with and without Ariadne</b></summary>

<br>

**Without Ariadne**, the agent wants to know what breaks if `generatePost` is renamed:
```
1. rg "generatePost" src/           # text matches, including comments and strings
2. Read each matching file
3. Trace callers by hand
4. Ask again: "what calls those?"
5. Indirect callers remain uncertain
```

**With Ariadne**, same question, one tool call (illustrative output):
```
impact(symbol: "generatePost", depth: 2)
→ callers:  PostEditor (distance 1), usePostDraft (1), ScheduleModal (1),
            PublishQueue (2, via usePostDraft)
→ tests:    PostEditor.test "saves a draft" (distance 2)
→ possible_callers: plugins/run — a call by this name on a value of unknown type
```

</details>

<details>
<summary><b>Name clashes, stale answers and parse errors</b></summary>

<br>

Calls are resolved by type, so a method is not confused with a method of the same name on another type. When a name fits several definitions, the answer lists them as `candidates` and takes a `file` (and `line`) to pick one.

The server compares the index with the working tree when it starts, and re-indexes the files that changed, appeared or disappeared since the last `ariadne index`. Until that is done, and whenever an answer mentions a file edited since it was indexed, the answer carries a `stale` block naming those files.

`explore` on a file path also returns `parse_error_count`. Above zero, the parser hit syntax errors in that file and some of its symbols and calls may be missing from every answer.

All four are read-only. The 32 single-purpose tools of earlier releases are still there for one more release: start the server with `ariadne serve --tools legacy`. They are listed in the agent guide.

</details>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/divider-dark.svg">
  <img alt="" src="docs/assets/readme/divider-light.svg">
</picture>

## Change safety

### One verdict for a change

```bash
ariadne check --diff origin/main        # the working tree against a base revision
ariadne check                           # uncommitted changes against HEAD
```

Both ends are indexed, the base from a copy of its files, so the repository is not touched. The verdict is the worst finding:

| Rule | Level | What it found |
|---|---|---|
| `broken-callers` | 🟥 BLOCK | A function this change removes or renames is still called, imported or passed along by name; each place is named |
| `rule-violation` | 🟥 BLOCK or 🟨 WARN | The change breaks an architecture rule of `ariadne.toml` that held before; the level is the rule's severity |
| `new-cycle` | 🟨 WARN | The change closes a cycle of calls across files that was not there before |
| `signature-changed` | 🟨 WARN | A function's signature changed and callers of it were left as they were |
| `file-risk` | 🟨 WARN | A changed file is called from many places outside tests and no test reaches what changed |
| `parse-errors` | 🟨 WARN | A changed file has syntax errors, so the index may miss part of it |

Around the findings the report lists the functions the change touches, how many callers each has outside the change (`callers_outside_change`; of those, the ones that are not test code, `callers_outside_change_non_test`, which is what risk is ranked by; and the test code calling it, `test_callers`), and the tests to run, nearest first. `--format json` and `--format sarif` are for programs; the exit code is 1 on BLOCK, or on WARN as well with `--fail-on warn`.

A test is what the language's runner runs: a `#[test]` function in Rust, a `test…` function of a test module in Python, a `Test…` function of a `_test.go` file, and in JavaScript and TypeScript a function passed to `it`, `test` or `describe` (and their `.each`, `.only`, `.skip`, `.todo` and `.concurrent` forms) in a `*.test.*`, `*.spec.*` or `__tests__/` file, named by its string and nested under its suite (`cart > totals`). A test file the change touches is listed as changed itself, at distance 0. Each test says how it was found in `via`: `call` when a chain of calls from it reaches what the change touched (its `distance` is the number of calls), `import` when none does but its file loads a changed file, directly or through other files. For `import`, `distance` is 1 when the test's file imports the changed file, and one more for each file whose own code is in between; a barrel that only passes names on adds nothing. Imports are followed as the module resolution of the index does, through tsconfig and jsconfig `paths`, `baseUrl` and `extends`, re-exports and `index` files, `require` and `import()` of a literal path, and a test's `vi.mock`, `jest.mock`, `vi.importActual` or `jest.requireActual` of the module counts as an import of it, as does an import of a file the index does not parse, such as a locale's JSON. A name taken from a barrel file is followed to the file that defines it, so a change to one file a barrel passes on does not list the tests of its other files; `import * as`, a side-effect import and the loads above take the whole module, and `import type` takes nothing. Every depth is listed; a program that wants a smaller selection can keep the `import` tests up to a `distance` of its choosing, which [bench/affected](bench/affected/README.md) measures. Tests found by `call` come first, then those found by `import`, each nearest first. Runners pick tests by file, so every test file the change reaches is in the list: past the first 200 tests, by the first test of each further file.

<details>
<summary><b>How much a BLOCK can be relied on: 48 of 48</b></summary>

<br>

How much a BLOCK can be relied on was measured without an agent, on the eight renames of the edit track below. Each rename was made in full; then, one reference at a time, a reference was put back as it was and the verdict asked for:

```bash
python3 bench/agent/leftbehind.py run        # one reference left behind at a time
python3 bench/agent/leftbehind.py complete   # the renames an agent finished
```

| | |
|---|---|
| References left behind, six per rename | 48 |
| Blocked, with the place of the reference named | 48 |
| of the 46 that are calls written inside a function | 46 |
| of the 2 that are `use` lines | 2 |
| Finished renames on which a broken caller was named | 0 of 8 |

A reference counts when the finding names the function it is written in, or, for a `use` line, which is in no function, its file and line. The first run caught 44: two calls inside a `json!({ … })` body, which the index did not read then, and the two `use` lines, which the rule did not cover then, were missed; [`bench/agent/README.md`](bench/agent/README.md#a-caller-left-behind) has what was fixed. A BLOCK is still not a build: this is renames only, on four Rust repositories, and a reference written some way the index does not read is not seen.

</details>

### In CI

```yaml
- uses: actions/checkout@v4
  with:
    fetch-depth: 0          # the base revision has to be in the checkout
- uses: rembrandtreyes/ariadne@main
```

The action runs the check against the pull request's base, posts the verdict as a comment that later pushes update, and fails the job on BLOCK. `fail-on: warn`, `comment: false`, `base:` and `binary:` (an `ariadne` you built yourself) are its inputs. Until a release is tagged it builds Ariadne from source on each run. This repository runs it on every push: [`.github/workflows/smoke.yml`](.github/workflows/smoke.yml).

<details>
<summary><b>Other CI systems</b></summary>

<br>

Ariadne is a single static binary and a check is one command with an exit code:

```yaml
- name: What does this change touch?
  run: ariadne check --diff origin/main

- name: Which tests does it reach?
  run: ariadne affected-tests --diff origin/main..HEAD
```

`ariadne check-rules` checks the architecture rules of `ariadne.toml` over the whole repository rather than a change.

</details>

### At the edit: the pre-edit hook

For Claude Code, `ariadne install --hook` also writes a hook into `.claude/settings.json`. Before each edit it is handed the edit, and when the lines being replaced belong to functions that have callers it adds them to the agent's context: name, file and line of each call, tests marked, within 1,500 characters. It never blocks an edit. **It is off unless asked**, because with the MCP tools it changed nothing but the cost.

<details>
<summary><b>The measurement behind that choice</b></summary>

<br>

Whether it helps was measured on eight renames of functions whose names other functions share, in four pinned Rust repositories, with two model tiers ([`bench/agent/README.md`](bench/agent/README.md), "The edit track"):

```bash
python3 bench/agent/edits.py gate --run-id edit-1    # and edit-2, edit-3
```

| Run | The agent has | References missed, hook off | Hook on | Tokens, hook on |
|---|---|---|---|---|
| `edit-1` | Ariadne's MCP tools; told to update every reference | 0 of 300 | 0 of 300 | 13% more |
| `edit-2` | Ariadne's MCP tools; asked only to rename the function | 0 of 300 | 0 of 300 | 15% more |
| `edit-3` | No Ariadne tools; asked only to rename the function | 23 of 300 | 11 of 300 | 31% more |

- **With the MCP tools, the hook changed nothing but the cost.** No reference was left behind in 64 runs, with it or without it.
- **Without them, it may help.** In `edit-3` every miss is a whole run in which the smaller model renamed the definition and stopped: two runs without the hook, one with it. That is too few to tell from chance (p = 0.75).
- **So it is off unless asked.** A plain `ariadne install` leaves it out, and so does the plugin. `ariadne install --hook` adds it; `ariadne uninstall`, or deleting the entry that runs `ariadne hook pre-edit` from `.claude/settings.json`, removes it.

</details>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/divider-dark.svg">
  <img alt="" src="docs/assets/readme/divider-light.svg">
</picture>

## Features

<table>
<tr>
<td width="500" valign="top">

**🕸️ Dependency graph**<br>
Functions, calls, imports, class hierarchies and API endpoints across thirteen languages, parsed with tree-sitter.

</td>
<td width="500" valign="top">

**💥 Blast radius**<br>
"What breaks if I change this?" Every direct and transitive dependent, across files, modules and services.

</td>
</tr>
<tr>
<td valign="top">

**🪦 Dead code**<br>
Functions, classes and methods that nothing reaches from an entry point, with confidence scores.

</td>
<td valign="top">

**🧪 Affected tests**<br>
The tests a change reaches, nearest first. Run what matters, not the whole suite.

</td>
</tr>
<tr>
<td valign="top">

**🌐 Cross-service tracing**<br>
API calls followed across service boundaries, from the services in `ariadne-workspace.toml`.

</td>
<td valign="top">

**📐 Architecture rules**<br>
Boundaries in `ariadne.toml`, enforced in CI before the spaghetti sets in.

</td>
</tr>
<tr>
<td valign="top">

**✏️ LSP server**<br>
Graph-aware go-to-definition, references across languages, hover cards with caller counts, diagnostics and code lenses.

</td>
<td valign="top">

**🧩 Plugins**<br>
Teach Ariadne a new language with a sandboxed WebAssembly parser.

</td>
</tr>
</table>

<details>
<summary><b>Architectural rules</b></summary>

<br>

Define boundaries in `ariadne.toml` and enforce them in CI. Prevent the kind of dependency spaghetti that makes codebases unmaintainable.

```toml
[[rules]]
name = "no-direct-db-from-handlers"
from = "src/handlers/**"
to = "src/db/**"
severity = "error"
```

</details>

<a id="mcp-integration"></a>
<details>
<summary><b>MCP integration</b></summary>

<br>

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

</details>

<details>
<summary><b>LSP server</b></summary>

<br>

Get dependency-aware editor features: go-to-definition that understands your whole graph, find-all-references across languages, hover cards with caller/callee counts, dead-code and parse-health diagnostics, and reference-count code lenses.

```bash
ariadne lsp
```

</details>

<details>
<summary><b>Plugin system</b></summary>

<br>

A parser plugin teaches Ariadne a language it has no parser for. It is a WebAssembly module with two functions:

```wit
get-info: func() -> language-info;
parse-file: func(source: string, file-path: string) -> parse-result;
```

With a build that has the plugin runtime (`--features plugins`, not in the default build), `ariadne index` loads the plugins in a repository's `.ariadne/plugins` and in `~/.ariadne/plugins`, gives each the files whose extension it claims and no built-in parser reads, and stores what it returns like the output of its own parsers. A plugin gets a file's text and nothing else: no filesystem, no network, a budget of instructions and of memory. [`examples/ariadne-lua`](examples/ariadne-lua) is a complete one, `ariadne plugin init` scaffolds another, and [`docs/PLUGINS.md`](docs/PLUGINS.md) has the rest.

</details>

<details>
<summary><b>File watcher: keeping the index fresh</b></summary>

<br>

Nothing to do: `ariadne serve` keeps the index current by itself. It builds the index when there is none, catches up with files changed since the last run, and then follows file changes: one transaction per save batch, honoring the same exclude rules as full indexing. Each batch re-resolves imports, calls, heritage, entry points, dead code, and execution flows; the heavier analytical layers (coupling, git history, communities) refresh on the next full `ariadne index`. `--no-watch` turns the following off; `ariadne watch` follows changes without serving. An answer that mentions a file edited since it was indexed says so in a `stale` block. [Performance](#performance) has measured figures for indexing and re-indexing.

</details>

### Web Dashboard

<img alt="The Ariadne dashboard's overview of this repository: a health score, the file, symbol and call counts, the verdict on the uncommitted change, and the top risks." src="docs/assets/readme/dashboard.png">

Visual exploration of your dependency graph with interactive force-directed layouts, search, filtering, and drill-down.

```bash
ariadne dash --port 1337
```

<details>
<summary><b>The REST API behind it</b></summary>

<br>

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

The overview page opens with the verdict on your uncommitted change: what
`ariadne check` says of the working tree against the last commit, with the
callers a change left behind and the tests to run. The same report is at
`GET /api/check` (`?base=` names another revision), in the JSON form of
[`ariadne check --format json`](#change-safety).

</details>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/divider-dark.svg">
  <img alt="" src="docs/assets/readme/divider-light.svg">
</picture>

## How It Works

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/pipeline-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/pipeline-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/pipeline-dark.svg">
  <img alt="Six stages: parse with tree-sitter, store in SQLite, resolve imports and calls, build an in-memory petgraph, answer queries such as impact and trace, and serve them over MCP, LSP, the CLI and a dashboard." src="docs/assets/readme/pipeline-light.svg">
</picture>

1. **Parse**: tree-sitter grammars extract symbols, calls, and imports from source files
2. **Store**: everything goes into a local SQLite database (`.ariadne.db`)
3. **Resolve**: import paths are resolved to actual symbols; call targets are linked
4. **Graph**: an in-memory petgraph is built for fast traversal queries
5. **Query**: blast radius, dead code, affected tests and the other analyses are answered from the stored graph
6. **Serve**: results are exposed via MCP, LSP, HTTP dashboard, or CLI

## Supported Languages

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/languages-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/languages-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/languages-dark.svg">
  <img alt="Rust, TypeScript, JavaScript, Python, Go, Java, C#, Ruby, PHP, C, C++, Kotlin and Swift, each checked against a compiler, plus parser plugins compiled to WebAssembly." src="docs/assets/readme/languages-light.svg">
</picture>

<details>
<summary><b>How each language resolves calls</b></summary>

<br>

| Language | Parser | Symbols | Call resolution | Checked against a compiler |
|---|---|---|---|---|
| Rust | tree-sitter | Yes | Scope, imports, receiver types | Yes |
| TypeScript | tree-sitter | Yes | Scope, imports, receiver types | Yes |
| JavaScript | tree-sitter | Yes | Scope, imports, `require` and `module.exports`, receiver types | Yes |
| Python | tree-sitter | Yes | Scope, imports, receiver types | Yes |
| Go | tree-sitter | Yes | Package scope, imports through `go.mod`, receiver types, method sets, embedding | Yes |
| Java | tree-sitter | Yes | Enclosing classes and their supertypes, imports, receiver types, overloads | Yes |
| C# | tree-sitter | Yes | Namespaces, usings, receiver types, overloads, partial types | Yes |
| Ruby | tree-sitter | Yes | Constants, ancestors and mixins, `self`, receivers made by `Foo.new` | Yes, where the analyser knows the receiver |
| PHP | tree-sitter | Yes | Namespaces, `use` imports, `$this`, `self::`, `static::`, `parent::`, declared types | Yes, where the analyser knows the receiver |
| C | tree-sitter | Yes | Linkage, includes, a declaration in sight | Yes |
| C++ | tree-sitter | Yes | Namespaces, includes, class members, receiver types, overloads | Yes |
| Kotlin | tree-sitter | Yes | Scope, imports, receiver types, extensions, overloads | Yes |
| Swift | tree-sitter | Yes | Scope, modules, receiver types, protocol requirements, argument labels | Yes |

How calls are resolved differs by language; see Known limits above.

</details>

## Configuration

<details>
<summary><b>Repository config: <code>ariadne.toml</code></b></summary>

<br>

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

</details>

<details>
<summary><b>Workspace config: <code>ariadne-workspace.toml</code></b></summary>

<br>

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

</details>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/divider-dark.svg">
  <img alt="" src="docs/assets/readme/divider-light.svg">
</picture>

## Benchmarks

Three benchmarks, each a committed script you can rerun. The headline of each is above; the full tables are here.

### Performance

**0.89 s** to index this repository's `src/` cold, **1.4 ms** median for a symbol search over MCP, **17 ms** median for `impact`. At 63,255 files (rust-lang/rust), a cold index takes 65 s and a query 1.1 ms at the median.

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/scale-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/scale-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/scale-dark.svg">
  <img alt="Cold index time and median MCP query time at three repository sizes. axum, 490 files: cold index 0.7 s, query 0.7 ms. django, 7,085 files: 11.2 s and 0.8 ms. rust-lang/rust, 63,255 files: 65.4 s and 1.1 ms." src="docs/assets/readme/scale-light.svg">
</picture>

<details>
<summary><b>The figures, and how they were taken</b></summary>

<br>

Measured on this repository's own `src/` directory by a committed script. The figures below are from one run of a release build on a 4-core Linux VM on 2026-11-30, with the four tools the server offers by default; rerun the command for your machine. `src/` grew with six languages' parsers and resolvers since the figures of 2026-11-29 (cold index 0.51 s, search p50 0.4 ms, impact p50 8.1 ms), so there is more to index and more to traverse.

```bash
bench/baseline.sh --release
```

| Operation | Result | JSON field |
|---|---|---|
| Cold index, median of 3 runs | 0.89 s | `timing.cold_index_seconds_median` |
| Symbol search over MCP (`explore`), resident server | p50 1.4 ms, p95 1.7 ms | `timing.mcp.search` |
| What a change reaches over MCP (`impact`), resident server | p50 17.0 ms, p95 22.9 ms | `timing.mcp.impact` |
| Symbol search from the CLI, including process start | median 6 ms | `timing.cli_search_ms_median` |

The same script reports how call sites were resolved and the size of the MCP tool surface.

#### At three repository sizes

A second script measures three pinned open-source repositories. One run of a release build on the same 4-core, 15 GB Linux VM, 2026-11-30:

```bash
bench/scale/run.sh
```

| Repository | Tracked files | Cold index | Peak memory | Database | One-file re-index | MCP query p50 | MCP query p95 |
|---|---|---|---|---|---|---|---|
| axum 0.8.9 | 490 | 0.7 s | 49 MB | 5.6 MB | 0.2 s | 0.7 ms | 3.6 ms |
| django 6.1.3 | 7,085 | 11.2 s | 306 MB | 86.0 MB | 4.7 s | 0.8 ms | 40.0 ms |
| rust-lang/rust 1.100.1 | 63,255 | 65.4 s | 2,166 MB | 433.7 MB | 26.4 s | 1.1 ms | 184.8 ms |

Cold index is the median of three runs. The re-index column is the time `ariadne watch` takes to absorb an edit to one file; it re-resolves every call in the repository, so it grows with the repository and not with the edit. Query latency is over 180 `tools/call` requests to one `ariadne serve` process, with the tools it offers by default: `explore` and `impact` on each of 60 sampled functions, and `trace` from each to the next; the run stops if any call fails. (The figures of 2026-11-29 were taken with the 32 tools the server offered then.) [`bench/scale/README.md`](bench/scale/README.md) has the details.

Queries are fast after indexing because:
- Symbols, calls, and imports are pre-resolved into SQLite rows
- An in-memory petgraph handles graph traversal at O(V+E)
- FTS5 full-text index on symbol names enables fuzzy search without scanning files

</details>

### Accuracy

Every call edge is checked against an index built by the language's own compiler or type checker. On the thirteen repositories below, precision is **99.7% to 100%** and recall **85.4% to 100%**.

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/accuracy-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/accuracy-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/accuracy-dark.svg">
  <img alt="Precision and recall of Ariadne's call edges against each language's compiler on 13 pinned repositories. Precision is 99.7% or more in every language; recall runs from 85.4% (TypeScript, hono) to 100% (Go, cobra; PHP, monolog). The table below has every figure." src="docs/assets/readme/accuracy-light.svg">
</picture>

<details>
<summary><b>Per-language precision and recall</b></summary>

<br>

Call edges are checked against indexes built by each language's own compiler or type checker, on pinned open-source repositories, for all thirteen languages. Each command prints the figures below and exits non-zero if any target is missed; the first two sets were measured on 2026-11-29, the third on 2026-11-30.

```bash
bench/oracle/run.sh --gate                   # Rust, TypeScript, Python
bench/oracle/run.sh --gate --set breadth     # C, C++, Kotlin, Swift
bench/oracle/run.sh --gate --set breadth-2   # JavaScript, Go, Java, C#, Ruby, PHP
```

| Repository | Language | Compiler or analyser | Precision | Recall | Links chosen by tie-break |
|---|---|---|---|---|---|
| ripgrep 16.0.0 | Rust | rust-analyzer | 99.9% | 97.9% | 0 |
| hono 4.13.23 | TypeScript | scip-typescript | 99.7% | 85.4% | 0 |
| flask 3.1.3 | Python | scip-python | 99.7% | 98.1% | 0 |
| lua 5.4.7 | C | clang | 100.0% | 99.7% | 0 |
| leveldb 1.23 | C++ | clang | 100.0% | 99.8% | 0 |
| moshi 2.0.0-alpha.1 | Kotlin | kotlinc | 99.9% | 96.1% | 0 |
| swift-argument-parser 1.7.2 | Swift | swiftc | 100.0% | 95.7% | 0 |
| ws 8.23.1 | JavaScript | scip-typescript | 100.0% | 92.8% | 0 |
| cobra 1.10.2 | Go | scip-go | 100.0% | 100.0% | 0 |
| jsoup 1.21.2 | Java | javac (scip-java) | 100.0% | 97.9% | 0 |
| YamlDotNet 16.3.0 | C# | Roslyn (scip-dotnet) | 100.0% | 94.3% | 0 |
| rack 3.2.9 | Ruby | Sorbet (scip-ruby) | 100.0% | 97.1% | 0 |
| monolog 3.13.0 | PHP | scip-php | 100.0% | 100.0% | 0 |

Precision is the share of Ariadne's call edges the compiler agrees with. Recall is the share of the compiler's call edges between repository functions that Ariadne links. The targets are 98% and 80%, with every miss labelled. [`bench/oracle/README.md`](bench/oracle/README.md) defines the terms and lists the choices behind them. Two of those choices move figures here, and it says so beside them: for JavaScript a property of an object literal that names a function stands for it (without that rule ws reads 89.3% precision), and for Ruby and PHP the analysers record a target only where they know the receiver's class, so those figures cover the calls a type checker can decide without annotations and say nothing of the others.

Each resolver was developed against the repository in its row. Twenty more repositories were measured afterwards (`bench/oracle/run.sh --set holdout`, `blind`, `bench`, `bench-hard`, `breadth-holdout` and `breadth-2-holdout`), and the first run on most of them found gaps. Of the six holdouts of the newest languages, liquid (Ruby), Markdig (C#) and chi (Go) failed their first run and pass now; gson, Slim and semver passed as they stood. Every repository now meets the precision and recall targets. Five still have misses without a label: just (6), axum (9), and the agent benchmark's three hard-track repositories, impeccable (13), tauri (16) and uv (289). That README lists every first-run figure beside the figure now, and what was fixed in between.

Every row of the `calls` table says how it was decided: [`docs/RESOLUTION.md`](docs/RESOLUTION.md).

</details>

### With a coding agent

With Ariadne an agent answers structural questions **as accurately** as with text search (0.924 against 0.918), in **3 turns instead of 9** and **44% of the tokens**. Not more accurately.

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/readme/agent-bench-mobile-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/readme/agent-bench-mobile-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/agent-bench-dark.svg">
  <img alt="Median turns: 3 with Ariadne, 9 with text search only. Median billed tokens on the 14 hardest tasks: 31,009 against 116,112. Accuracy of the answers: 0.924 against 0.918." src="docs/assets/readme/agent-bench-light.svg">
</picture>

<details>
<summary><b>The method and the full table</b></summary>

<br>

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

</details>

## License

Licensed under either of:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.

<sub>The README's animated images are built by <code>node scripts/readme/build-assets.mjs</code>; change the numbers there, not in the SVGs.</sub>
