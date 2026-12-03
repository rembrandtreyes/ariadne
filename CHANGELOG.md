# Changelog

All notable changes to Ariadne will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **`ariadne check` lists the tests that load a changed file.** Besides the tests a chain of calls reaches, `affected_tests` lists the test files that import a changed file, directly or through other files, after those found by calls and nearest first. Each test's new `via` field says how it was found: `call` or `import`; for the latter its `distance` is 1 for a test file importing the changed file and one more for each file whose own code is in between, a barrel adding nothing and an import by package name or path alias of a file in another package (the nearest directory with a `package.json`) adding one more, so that a limit of 1 keeps to the changed file's own package; a relative import, as from a test folder with a `package.json` of its own, adds none. An import of a file the index does not parse, such as a locale's JSON, counts (`imports.resolved_path`). Imports are followed through tsconfig and jsconfig `paths`, `baseUrl` and `extends`, re-exports and `index` files, `require` and `import()` of a literal path; a test's `vi.mock`, `jest.mock`, `vi.importActual` or `jest.requireActual` of a module counts as an import of it. A name taken from a barrel file is followed to the file that defines it, so one file a barrel passes on does not bring in the tests of the others; `import * as` and side-effect imports take the whole module, and `import type` takes nothing.
- **`touched[].callers_outside_change_non_test` and `touched[].test_callers`.** Tests are functions, so `callers_outside_change` counts the tests that call a function as well; the first new field leaves them out, and the second counts the test code that calls it.
- **Calls through test setups are linked.** A dependency-injection container's `get`, `resolve` or `inject` given a class (`module.get(UserService)`, `TestBed.inject(Store)`) returns an instance of it; `vi.spyOn(obj, "method")` and `jest.spyOn` count as a call of the method, through `X.prototype` and a namespace import as well; `const { f } = await import("./m")` binds as `import { f }` does; a variable declared without a type (`let service;`) takes the type first assigned to it, as in a `beforeEach`; and the methods of an object literal a function returns are reached through what it returns.
- **Packages of a JavaScript or TypeScript workspace are resolved.** An import of a package that an npm, Yarn, pnpm or Lerna workspace holds was taken for an outside package, so every call through it went unlinked. Workspace globs are read from `package.json`, `lerna.json` and `pnpm-workspace.yaml`; a package's `exports` conditions and entry fields are followed, build output (`dist/`, `lib/`, `cjs/`, `esm/`) is mapped back to the sources under `src/`, tsconfig `paths` still come first, and a name two packages claim stays unresolved.
- **More TypeScript calls are linked.** Calls into a `namespace`, and into one merged with the class, enum or function of its name (`Period.rank(p)` beside `enum Period`); methods called on `await` of a class that implements `PromiseLike<T>` or extends `Promise<T>`, and through `Awaited<T>`; methods called on a mock made by ts-mockito, jest-mock-extended, vitest-mock-extended or @golevelup/ts-jest, as on what it mocks; calls through the properties of an object a function returns (`const { service } = setup(); service.run()`); calls written in decorators, a class's or a member's belonging to the class and a parameter's to its function; and `instanceof` narrowing in a conditional expression and after `&&`.
- **A call on a union is linked to each member's method** (`receiver_union`). `x.area()` on `Circle | Square` runs one of the two depending on the value; it was `ambiguous` and linked to neither, so neither method listed it as a caller and a change to either reached no test through it. It is now one row per definition, the call site's own row and a row for each further definition holding the site's id in the new `calls.site_id` column; `candidates` lists them all. A member outside the repository adds no row, a member whose method is undecided leaves the call `ambiguous`, and more than 16 definitions stay `ambiguous`. `blast-radius` reports such a caller with certainty `may`, and counts of calls count call sites. TypeScript and JavaScript.
- The index records how each JavaScript and TypeScript import loads its module (`imports.kind`: named, default, namespace, side-effect, type-only, re-export, `require`, `import()`, mock), and records `require`, `import()` and test mocks of a literal path as imports, resolved like any other.

### Changed

- `file-risk`'s *many callers* counts callers that are not test code: a function many tests call is well covered, not depended on by many.

### Fixed

- A bare `&` in JSX text (`<h3>Terms & Conditions</h3>`), which TypeScript and Babel read as text, made the rest of the element a syntax error, so its calls were missed and the file was reported as having parse errors. So did `import("./m").T<A>[]` in a type annotation.
- A comment before the value in parentheses, after `await` or after `return` (`( // lint note` then an element) hid the value and every call in it.
- A `let` given another function later (`let resolve = () => {}`, then `resolve = done`) was taken for the function it started with, and a property of the object a function returns lost to a local of the same name defined inside it.
- Two `ariadne check` runs at once in one process, such as two dashboard requests, could be given the same scratch directory for the base revision; whichever finished first deleted it under the other, which then gave no verdict. The name came from the clock, which on macOS ticks in microseconds.

## [0.2.0] — 2026-11-30

### Security

**The bundled SQLite is patched** — rusqlite 0.32 to 0.43, which bundles
`libsqlite3-sys` 0.40 and the SQLite release fixed for
RUSTSEC-2026-0459. Every index is read and written through it.

**The plugin runtime is patched** — wasmtime 42 to 51 (with
`wit-component` and `wasmparser` 0.263), past 15 advisories, among them a
filesystem sandbox escape (RUSTSEC-2026-0269) and a Cranelift
miscompilation (RUSTSEC-2026-0380). The runtime is in builds with the
`plugins` feature only; the released binaries do not include it.

**Other dependencies** — git2 0.21 (two soundness advisories), tokio
1.54, url 2.5.9, crossbeam-epoch 0.9.21, libz-sys 1.1.33 and rustix 1.1.6
take their fixed releases; indicatif 0.18 and notify 8 drop two
unmaintained crates. `cargo audit` reports no vulnerability; two
unmaintained crates remain with no maintained release to move to
(`unsafe-libyaml` under `serde_yaml`, and `pin-utils`).

### Changed

**`ariadne check` sees what a rename leaves behind besides calls** —
`broken-callers` also blocks on an import that named the removed function
and now reaches nothing, and on a function still passed along by name
(`.map(old_name)`). On the eight renames of `bench/agent/leftbehind.py`, 48
of 48 references left behind are blocked, up from 44; no broken caller is
named on a finished rename. Three things in the index made it possible:

- calls inside a `json!({ "key": value })` body are recorded, each value
  read as the expression it is, in objects and arrays to any depth;
- a function passed as an argument by name (`.map(identity)`,
  `spawn(Self::worker)`) is linked where it is named (`calls.form` is
  `value`), so it is no longer reported as dead code; such a name that
  reaches no function gets the label `value` and is no candidate for
  anything;
- in a Rust workspace, `crate::` in a `use` reaches the importing file's own
  crate, not the repository's `src/`, and each name of a `use` list is
  recorded on its own line.

The compiler gates are unchanged (ripgrep 99.9% / 97.9%, fd 100.0% /
97.9%); just's recall rose from 97.6% to 97.7% at 100.0% precision.

**Every language is checked against a compiler** — JavaScript, Go, Java,
C#, Ruby and PHP join the seven languages already measured, each with a
gate repository, a holdout chosen before anything was measured, and a
pinned compiler-grade index: scip-typescript for JavaScript, scip-go,
javac with scip-java, scip-dotnet on Roslyn, scip-ruby on Sorbet and
scip-php (`bench/oracle/run.sh --gate --set breadth-2`, and `--set
breadth-2-holdout`). Each has a resolver of its own now, Java and C# one
between them:

- JavaScript: `require` returns what the module assigns to
  `module.exports`; a class field assigned in several places holds any of
  those values
- Go: package scope, imports through `go.mod`, receiver types, `:=`,
  `range`, type switches, method sets and embedding
- Java and C#: enclosing classes and their supertypes, imports, usings and
  `global using`, receiver types, `this`, `super` and `base`, overloads
  chosen on argument evidence, partial types
- Ruby: constants looked up lexically and through ancestors and mixins,
  `self`, receivers made by `Foo.new`, Minitest's spec DSL
- PHP: namespaces, `use` imports, `$this`, `self::`, `static::`,
  `parent::`, declared and `@var` types; an unqualified function call in a
  namespace that may reach a global one is `ambiguous`

All six gate repositories read 100.0% precision, at 92.8% to 100.0%
recall. Three of the six holdouts failed their first run (liquid, Markdig,
chi) and pass after the fixes they showed. For Ruby and PHP the analysers
vouch only for calls whose receiver they know.

**Fewer calls missed on large Rust repositories** — measured on the agent
benchmark's hard track (`bench/oracle/run.sh --set bench-hard`), whose
first run found the gaps: directories named `build`, `dist` or `vendor`
inside `src/` or `tests/` are indexed (they were skipped as output); a
macro's other arguments are read when one is no expression (an inline
snapshot `@"…"`) or when a `{ … }` body is an argument list
(`formatdoc! {"…", x}`); and a method of a repository trait implemented for
every type its bound admits is linked on a standard-library receiver where
the trait is in scope. Against the compiler, uv now reads 99.6% / 94.4%
(first run 99.4% / 62.9%), tauri 99.1% / 91.6% (89.8%), impeccable 98.6% /
98.3%; all three still have unlabelled misses (289, 16, 13). A glob
re-export passes on only public names; methods implemented for an alias of
an outside type are found on that type; the arms of `select!` are read;
axum's unlabelled misses fell from 33 to 9. The flow phase walks the call
graph in memory: jsoup indexes in 2.2 s instead of 4.3 s.

**A value made by a `macro_rules!` macro has a type** — when every rule of
a macro expands to one expression of the same description, a call of the
macro has that expression's type, evaluated where the macro is defined
(`$crate` is the macro's crate). `let context = uv_test::test_context!(…)`
makes `context` a `TestContext`. The macro must be known without doubt:
through the crate the call names, or as the one definition of its name.
On uv, the largest repository of the agent benchmark's hard track, recall
against the compiler rose from 62.9% to 91.1% at 99.6% precision
(`bench/oracle/run.sh --set bench-hard`); no other set moved.

**The crate is named `ariadne-graph`** — for publishing; `ariadne` on
crates.io is another project. The library is still `ariadne`, the binary
still `ariadne`, and `cargo install --git` works as before.

**Four MCP tools in place of 32** — `ariadne serve` now lists `impact`,
`trace`, `explore` and `audit`. Each answers a whole question in one call:

- `impact`: callers of a function by distance, the test functions among
  them grouped by distance, and, listed apart, the calls the index could
  not link
- `trace`: the shortest chain of calls between two functions, or what a
  function calls
- `explore`: a definition with its source, callers and calls; a file's
  symbols; or name matches
- `audit`: one of `health`, `dead_code`, `cycles`, `hotspots`, `rules`
- Their definitions are 3,990 bytes as sent, against 9,796 for the earlier
  tools. All four are annotated read-only, declare an output schema and
  return structured content. A name that fits several definitions returns
  them as `candidates`; a list that was cut says so
- The earlier surface (32 tools) stays for one more release behind
  `ariadne serve --tools legacy`. A server started without the flag does not
  answer to the old names
- The MCP SDK (`rmcp`) goes from 0.1.5 to 3.12, stdio transport only. The
  server speaks whichever protocol revision the client asks for
- **Freshness.** `ariadne serve` compares the index with the working tree
  as it starts and re-indexes, in the background, the files edited, added
  or deleted since the last `ariadne index`. An answer that mentions a file
  changed after it was indexed, or that was computed while files wait,
  carries a `stale` block naming them. `ariadne watch --serve` does the
  same catch-up before it starts following changes
- `trace` looks for a chain through calls the index could not link when
  no linked chain exists. Each such step is marked `possible`, with the
  call as written and its line; `unverified` counts them
- Each entry of `possible_callers` shows the call as written (`call`)
- `explore` on a file path returns `parse_error_count`, the number of
  syntax errors the parser hit in that file
- `impact` lists callers nearest first, then by file and line, so the order
  no longer depends on the ids of an index run
- Symbols carry a `test_fn` marker when a test runner invokes them: by
  attribute in Rust (`#[test]`, `#[tokio::test]`, `#[rstest]`, …), by naming
  convention in Python and Go. Python and Go tests were not marked as tests
  at all before, so they could be reported as dead code

**Call edges are linked on evidence only** — the resolver no longer matches
calls to definitions by bare name. A call is linked when the scope it is
written in, an import, a qualifier path or the receiver's type singles out
one definition. Otherwise it is left unlinked and labelled:

- `ambiguous` (several definitions remain, listed in `calls.candidates`),
  `unknown`, `external`, `builtin`, `local`, `macro` or `constructor`
- Linked calls carry `same_file`, `import_guided`, `scope`, `qualified`,
  `receiver_type` or `name_unique`, and every row has a one-line `evidence`
  string saying why
- The passes that picked one of several same-named definitions by file
  affinity, service or path order (`import_file_affinity`, `same_service`,
  `global`, `dotted_*`) are gone, as is the blanket `method_call` bucket
- Parsers keep what they saw: `calls` gains `col`, `form`, `qualifier`,
  `receiver`, `receiver_type`, `module` and `arg_count`. The Rust parser
  keeps the whole of `Vec::new()` and `obj.method()`, not the final name alone
- Rust: crate and module tree from `mod` declarations, `use` resolution
  (groups, renames, globs, re-exports, function-local `use`), receiver types
  from parameters, `let` bindings, patterns, fields, return types, trait
  bounds, associated types and smart-pointer deref; calls inside macro
  arguments; functions generated by `macro_rules!` own the calls in their
  invocation
- Python: module lookup that follows the interpreter's search order,
  re-exports through `__init__.py`, methods through base classes and
  `super()`, receiver types from annotations, assignments, `self` fields and
  returned expressions; nested calls and module-level calls are now recorded
- Callers are the enclosing definition by position, not the last definition
  in the file with the same name; module-level calls belong to a `<module>`
  symbol instead of being dropped
- Python imports of repository modules resolve in the `imports` table too;
  they were all marked external before
- `bench/oracle/` scores the result against compiler-built SCIP indexes of
  pinned repositories; see `bench/oracle/README.md`
- TypeScript and JavaScript: method bodies are now walked (they were
  skipped); names resolve through imports, re-exports, default exports and
  namespaces; members through classes, interfaces and what they extend;
  receiver types from annotations, `new`, fields, destructuring, `for…of`,
  `await`, `instanceof` and callback signatures
- Java, Ruby and PHP keep the receiver of a method call instead of dropping
  it; C#, Ruby and PHP now walk method bodies; Go resolves calls on a
  method's own receiver variable
- `ariadne blast-radius` and the `blast_radius` MCP tool report the
  `resolution`, `evidence` and line behind each direct dependent, and list
  unlinked calls that could reach the symbol under `possible_dependents`
- TypeScript: an import that names the emitted file (`./core.js`, `.jsx`,
  `.mjs`, `.cjs`) resolves to its TypeScript source; calls through such
  imports were labelled `external`
- Python: calls written inside an assignment target (`d[f(x)] = v`,
  `make().attr = v`) are recorded; `X: TypeAlias = A | B` makes `X` stand
  for the aliased type instead of an external `TypeAlias` value
- Python: `with f() as x` binds what `__enter__` returns instead of assuming
  the manager returns itself; a `@contextmanager` function yields its
  annotated item; `def m(self: T) -> T` returns the receiver; a value
  annotated `Any` or `object` is `unknown`, not `external`
- TypeScript and JavaScript: a bare call never binds to a method of an
  object literal; a value reference (`const a = b`) is linked only to a
  function or class in scope; a call in a default parameter value belongs to
  the function that declares the parameter
- Rust: the item of an external iterator is no longer assumed to be its
  first type argument (`btree_map::Values<K, V>` yields `V`; an unfamiliar
  type with several parameters yields `unknown`); `key: value` macro
  arguments are walked as a struct literal, and a function a macro
  generates from a keyed name owns the calls in that invocation
- `bench/oracle/` gains two more repository sets (`--set holdout`,
  `--set blind`) for checking that the gate figures generalise
- The resolution rate (`ariadne index` summary, `/api/stats`, the `stats`
  tools) is now the share of call sites the resolver decided: linked, or
  known to lie outside the repository. It counted every labelled call
  before, which made it 100% for any repository
- `docs/RESOLUTION.md` documents the labels and what each language resolves
- Schema: new columns on `calls` and `symbols`, new `file_facts` table.
  Existing databases gain the columns on open; re-run `ariadne index`

**Measured at three sizes** — `bench/scale/run.sh` indexes axum (490
files), django (7,085) and rust-lang/rust (63,255) and reports cold index
time, peak memory, database size, the time watch mode takes to absorb a
one-file edit, and MCP query latency. The README table comes from it.

**An agent benchmark** — `bench/agent/` runs a headless coding agent with
and without a code-graph server on the same three repositories and scores
its answers to structural questions against keys derived without any tool
under test. `bench/agent/README.md` has the method; results are under
`bench/agent/results/`.

**Honest front door** — the README and agent guide now state only what a
committed command reproduces:

- `bench/baseline.sh` indexes a target (default: this repository's `src/`)
  and prints edge-resolution counts, the MCP tool-surface size and wall-clock
  timings as JSON. The README Performance section is generated from it and
  names the command; the figures from a private repository are gone
- README: the extrapolated scale table is removed, and the comparison table
  is rebuilt against the current field (codebase-memory-mcp, CodeGraph,
  GitNexus, Serena) from each project's README, with the date checked. It now
  says where Ariadne is behind — call edges are matched by name and import,
  not by type — as well as where it is ahead
- Figures for tokens saved and for latency that no command reproduces are
  gone from the README and `docs/AGENT-GUIDE.md`
- Every project URL (README, `install.sh`, `Cargo.toml`, the Homebrew
  formula, the security policy) uses one owner. The README no longer
  advertises a Homebrew install that has no release behind it
- Doc-parity tests enforce all of the above: a measured figure in the README
  or agent guide must sit in a section that names a `bench/` command

### Added

**C, C++, Kotlin and Swift** — four more languages are parsed and their
calls resolved on evidence, each held to its own compiler the way Rust,
TypeScript and Python are (`bench/oracle/run.sh --gate --set breadth`):

| Repository | Language | Precision | Recall |
|---|---|---|---|
| lua 5.4.7 | C | 100.0% | 99.7% |
| leveldb 1.23 | C++ | 100.0% | 99.8% |
| moshi 2.0.0-alpha.1 | Kotlin | 99.9% | 96.1% |
| swift-argument-parser 1.7.2 | Swift | 100.0% | 95.7% |

No link is chosen by tie-break and every missed call carries the label
`ambiguous` or `unknown`. C links on linkage, includes and a declaration
in sight; C++ adds namespaces, class members, receiver types and
overloads; Kotlin and Swift resolve through scopes, receiver types,
extensions and overloads, Swift by argument labels. A `.h` is read as C++
where the repository has C++ sources. What each leaves unlinked is in
`docs/RESOLUTION.md`.

Four more repositories were measured once each language met its targets.
Three of them failed that first run (zlib and kotlinpoet on precision,
ninja on unlabelled misses), and what they showed is fixed;
`bench/oracle/README.md` has the figures before and after.

No SCIP indexer for these languages could be installed where the harness
was built, so it asks the compilers themselves: clang through libclang,
the Kotlin compiler with its SCIP plugin, and the index store `swiftc`
writes (`bench/oracle/clang_index.py`, `kotlin_index.py`,
`swift_index.py`).

**`scripts/verify.sh`** reruns every check the README's claims rest on
and prints, for each, the command, its exit code and the lines that
matter.

**The dashboard shows the verdict on your change** — the overview page
opens with what `ariadne check` says of the working tree against the last
commit: PASS, WARN or BLOCK, each finding with the callers it names, and
the tests to run. `GET /api/check` returns the same report as
`ariadne check --format json`, and `?base=` compares with another
revision. Where the directory has no git history the section stays away.

**Parser plugins are used when indexing** — until now a plugin could be
built and installed but nothing ever called it. With the `plugins`
feature, `ariadne index`, the server's catch-up and the watcher load the
plugins of `.ariadne/plugins` (the repository's, then the user's), hand
each the files whose extension it claims and no built-in parser reads,
and ingest the symbols, imports and calls it returns as they do their
own. A plugin runs with no imports at all, an instruction budget and at
most 512 MB of memory; one that fails to load or fails on a file is
logged and skipped.

A plugin is now a plain `cargo build --target wasm32-unknown-unknown`:
Ariadne wraps the module into the component it loads, so `cargo
component` is no longer needed. `examples/ariadne-lua` replaces the
Kotlin example (Kotlin is being read natively, and that example's copy of
the interface no longer matched the host's); `ariadne plugin init` writes
a scaffold that builds and loads as it is. `cargo test --features plugins
--test test_plugins` builds both and indexes with them. A build without
the feature says so when it finds plugins installed, and indexes the rest.

**The README leads with change safety, and every figure in it is
measured** — what `ariadne check` reports and how far a BLOCK can be
relied on (`bench/agent/leftbehind.py`: 48 of 48 references left behind
were blocked, 44 before the fixes below, and no broken caller was named on
8 finished renames); what
the pre-edit hook did over 96 agent runs (`bench/agent/edits.py`: nothing
but cost when the agent has the MCP tools); the GitHub Action. A test
holds the README's table of rules to the rules in the code.

**The pre-edit hook is off unless asked** — `ariadne install` sets up the
MCP server and the instructions; `ariadne install --hook` adds the Claude
Code pre-edit hook as well, and the plugin no longer ships it. Measured on
renames (`bench/agent/README.md`, "The edit track"), the hook changed
nothing but the cost for an agent that has the MCP tools: 13% to 15% more
tokens, and no fewer callers missed.

**`ariadne check`: one verdict for a change** — `ariadne check --diff
origin/main` compares the working tree with a base revision and prints
PASS, WARN or BLOCK. It indexes the base from a copy of its files, never
touching the repository, and reports what the change did:

- BLOCK: a function the change removes or renames is still called,
  imported or passed along by name (`broken-callers`); an architecture rule of `ariadne.toml` that held
  before, a ring of imports under a `no-circular` rule included
  (`rule-violation`)
- WARN: a cycle of calls across files that was not there before
  (`new-cycle`; recursion within one file is not reported); a signature
  changed under callers the change did not touch (`signature-changed`); a
  changed file called from ten or more functions outside the change with
  no test reaching it (`file-risk`); syntax errors in a changed file
  (`parse-errors`)
- Around that: the functions whose lines changed, with their callers
  inside and outside the change and how many functions reach them, and the
  tests to run, nearest first
- `--format markdown` (default), `json` or `sarif`; the exit code is 1 on
  BLOCK, and on WARN with `--fail-on warn`

**A pre-edit hook** — `ariadne install --hook` adds a hook to the project's
`.claude/settings.json` that runs before Claude Code edits a file. When
the edit touches a function other functions call, the agent is told which,
with file and line, in at most 1,500 characters; otherwise the hook says
nothing. It never blocks an edit, never builds an index, and exits 0 on
input it does not understand.

**A GitHub Action for it** — `uses: rembrandtreyes/ariadne@<ref>` runs
`ariadne check` on a pull request, writes the report to the job summary,
posts it as one comment that is rewritten on each push, and fails the job
on BLOCK. This repository's own workflow runs it against `main` on every
push.

**`ariadne install`: one command from a repository to an agent that can
ask** — it writes the MCP server entry each coding agent reads, adds a
marked section to the project's instruction file saying when to use the
tools, and builds the index.

- Claude Code: `.mcp.json` and `CLAUDE.md` in the project. Cursor:
  `.cursor/mcp.json` and `AGENTS.md`. Codex CLI: `~/.codex/config.toml` and
  `AGENTS.md`. Agents found on the machine are set up; `--agent` names
  others. With none found, the Claude Code project files are written
- `--dry-run` prints every file as it would be and writes nothing
- `ariadne uninstall` removes the entries and the marked sections and
  leaves everything else in those files as it was
- A configuration file that is not valid JSON is refused, not overwritten

**`ariadne serve` needs nothing run first** — with no `.ariadne.db` it
builds the index in the background and says `"indexing": true` until it is
there, instead of exiting with "Run `ariadne index` first". It then follows
file changes by itself; `--no-watch` turns that off. `--path` names the
repository; without it the server uses the directory the client names in
`CLAUDE_PROJECT_DIR`, else the current one.

**Ways to get the binary, each checked before it is used** — `install.sh`
(macOS, Linux) and the new `install.ps1` (Windows) download a release
binary and refuse it unless it matches the release's `checksums.txt`. The
`npm/` directory is the `ariadne-graph` package (`npx ariadne-graph
install`), which does the same on install. The Homebrew formula is filled
from `checksums.txt` by `scripts/release/update_formula.py`. The release
workflow writes `checksums.txt` and, on any push that touches these files,
builds the five binaries and runs every installer against them without
publishing. None of the downloads work until a release is tagged;
`install.sh` builds from source until then.

**A Claude Code plugin** — `plugin/` bundles the MCP server entry, a skill
that says how to read the answers, and a session-start hook. The
repository is its own marketplace: `/plugin marketplace add
rembrandtreyes/ariadne`, then `/plugin install ariadne@ariadne`.

**Agent benchmark results** — `bench/agent/` now holds five runs of a
headless coding agent on 30 structural tasks over six pinned repositories.
With Ariadne's four tools the agent's answers are as accurate as with text
search alone (0.924 against 0.918, not a significant difference) and take
a median of 3 turns against 9, on a median of 44% of the tokens.
`python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5
--baseline run-1 run-2 run-5 --criterion not-lower` prints the checks. The
README section "With a coding agent" summarises them; `bench/agent/README.md`
has the method, the limits, and the check that was not met.

### Fixed

**Imports did not resolve on Windows** — TypeScript, JavaScript and Rust
imports are looked up by path, and the candidate paths were built with the
platform's separator while the index stores forward slashes everywhere, so
on Windows no such import reached its file. Candidate paths now take the
index's form before they are looked up.

**A file saved on Windows was indexed twice** — watch mode and the MCP
server's refresh found a changed file's earlier rows by its absolute path,
written as the watcher or caller wrote it; when that differed in its
separators from the path discovery stored, the old symbols stayed beside
the new ones, and search kept a renamed function's old name. A file's
absolute path is now keyed one way wherever it is written or looked up.

**`ariadne check` warned of signature changes that were not there** — a
file can hold several functions of one qualified name (two types called
`N` in different modules, two `impl`s chosen by `cfg`), and the rule
compared a function with whichever of them it met first, so the warning
came and went between runs. A function is now matched by its signature as
well, and has changed only when no function of its name had that
signature before.

**`ariadne check` blocked a complete rename when the caller also called a
namesake** — a function that called both the renamed method and another
method of the same name on a value of unknown type was reported as still
calling the one that is gone. A call by the old name now counts only when
it is not one that reached nothing before the change as well, compared by
what is written before the name. Found by renaming
`Router::into_make_service_with_connect_info` in axum in full and asking
for the verdict.

**A repository with no commit yet, or a worktree of a shallow clone, could
not be indexed** — the co-change phase walked history from `HEAD` and
failed the whole index when there was no `HEAD` to start at (`git init`,
then `ariadne index` or `ariadne install`) or when a commit named a parent
that is not in the clone. History is now read as far as it goes and the
index is built either way. Found by indexing a worktree of a
one-commit-deep clone for the edit benchmark.

**`type = "no-circular"` rules flagged every import** — the rule type was
never read, so the README's own example, `from = "src/**"`, `to =
"src/**"`, `type = "no-circular"`, reported each import inside `src/` as a
violation. Such a rule now reports only the imports that close a ring
among the files it covers.

**Rust: methods a macro generates are no longer written off as external** —
a call to a method that an `impl` gets from a macro invoked among its items
(`chained_handler_fn!(get, GET);`) was labelled `external`, and so was every
call chained after it. The type is now known to have members the index
cannot see: such a call is `unknown`, and the calls after it stay possible
callers of the repository's own methods.

**Rust: a field only one type declares gives its owner away** — in
`this.path_router.route_service(…)`, where `this` is bound by a macro and has
no known type, `path_router` is a field of one struct in the repository and
of nothing else, so the receiver is typed from that field. The edge's
evidence says so. A name declared by two types, or by a type and an enum
variant, decides nothing.

**Rust: awaited values and traits implemented for tuples** — a method
called on what `.await` gives from a type implementing `IntoFuture` is
looked up on its `Output`; a method of a repository trait implemented for a
tuple (`impl IntoResponse for (StatusCode, R)`) is found from a call on a
tuple whose elements fit, and left `unknown` when none the index holds does.

These four were found by measuring axum 0.8.9 against rust-analyzer
(`bench/oracle/run.sh --set bench`): recall went from 77.7% to 81.6% at an
unchanged 98.4% precision, and misses wrongly labelled `external` from 223
to 25. The other three Rust repositories are unchanged or better.

**`ariadne serve` no longer logs to stdout** — the startup log line was
written to the MCP protocol stream, ahead of the first JSON-RPC message.
Strict clients that parse every line as JSON-RPC failed on it. Logs now go to
stderr for every command. A new end-to-end suite (`tests/test_e2e.rs`) drives
the built binary over stdio and fails on any non-JSON-RPC line.

**Indexing survives pathological files** — a file that nests thousands of
levels deep (generated code, parser stress tests) aborted the index with a
stack overflow. A file past 1,000 levels is now skipped with a warning, and
parsing runs on threads with a 64 MB stack.

**The dead-code phase is linear in the number of symbols** — marking the
methods of known classes as entry points was a correlated `LIKE` subquery
and took most of the index time from a few thousand files up.

**Re-indexing one file no longer scans whole tables** — thirteen
foreign-key columns had no index, so removing a file's symbols scanned
`symbols`, `flows` and `flow_steps` once per symbol. Watch mode took minutes
to absorb a one-file edit on a large repository. Existing databases gain the
indexes when opened.

**Reference surfaces now expose import-edge references** — file dependents/
dependencies and symbol dependents union resolved import rows (const-only,
fn-import-without-call, type-only) with call edges; each connection carries a
`kind` ("call"/"import"), renamed imports surface the original exported name,
and output order is fully deterministic. Two resolution-truth bugs found by
the same probe: `export function` no longer marks its body locals as exported
(they were name-fallback resolution magnets), and cross-file name-fallback
passes (same-service/global) can no longer resolve to unexported symbols. On
the eval fixture this takes "who references sanitize.ts" from 16/18 to 18/18
and the module-boundary partition to exact ground truth.

**Five reference-truth substrate gaps** (each with red-first regression tests;
found by a blinded head-to-head eval against agent+ripgrep on a real Next.js
repo):

- Discovery and watch mode now honor in-repo `.gitignore` files (root and
  nested, negation patterns, no `.git` directory required) — a gitignored
  worktree tree no longer pollutes the index with duplicate repo copies.
  The user's global gitignore and `.git/info/exclude` are deliberately NOT
  honored: they vary by machine and would make identical trees index
  differently
- tsconfig path-alias imports (`@/lib/x`) now resolve end-to-end: parsers
  classify them external (they can't know the aliases), so resolution now
  gives external-marked rows one alias-match chance and reclassifies them
  internal on success; alias expansions are root-relative (a `./src/*`
  replacement is no longer joined to the importing file's directory). On a
  790-file Next.js repo this took `@/` import resolution from 0 to 2,579/2,579
  and made route→lib call edges land (no more false "test-only caller"
  verdicts)
- Symbol-name collisions no longer resolve silently to the lowest rowid:
  a collision-aware resolver returns Unique/Ambiguous/NotFound with
  deterministic (path, line, id) candidate order; the CLI prints the candidate
  list and exits nonzero, MCP tools return a structured `ambiguous_symbol`
  payload, and the dashboard returns 409 with candidates
- Missing reference edge types: aliased references (`const x = fn`) now emit
  an edge; renamed imports (`import { helper as h }`) keep the original
  exported name (new `imports.original_name` column + migration) through
  import and call resolution; re-exports (`export { a } from './b'`) create
  import rows instead of wrongly marking same-named locals as exported;
  `satisfies`/`as`/parenthesized arrow values still classify as functions
- Name-fallback resolution passes (import-file-affinity, same-service,
  global) gained total deterministic tie-breaks (is_exported, path, line, id)
  instead of implicit rowid order

**Deterministic output across runs** — identical input now produces identical
output on every surface; the hash-iteration-order bug class was swept from the
whole pipeline (each fix carries a red-first regression test):

- Community IDs were minted in `HashMap` key order and differed on every
  index run; BFS seeds are now sorted (verified: 3 consecutive full indexes
  of the same repo produce byte-identical `communities --json`)
- `services.primary_language` was a random pick from a language set on
  multi-language repos; languages are now ordered (file count desc, name asc)
  so the dominant language wins deterministically
- `blast_radius` `affected_files` and `affected-tests` `test_files` were raw
  hash-set drains; both are now sorted
- Circular-dependency output followed randomized petgraph `NodeIndex`
  assignment; cycles are now canonical (members and cycle list sorted), and
  graph node loading no longer follows hash-set drain order
- Coupling queries ordered by `strength` alone — equal-strength ties plus
  `LIMIT` could return a different row set across runs, feeding
  `coupling_density` and the health grade; all three coupling readers now use
  a total order and coupling inserts are sorted for stable database bytes

### Added

**22 new MCP tools** (total now 32, up from 10 at 0.1.0) — grouped by intent
and documented in [`docs/AGENT-GUIDE.md`](docs/AGENT-GUIDE.md).

Onboarding & triage:
- `get_entry_points` — `main`, HTTP handlers, framework callbacks with category filter
- `get_god_objects` — high fan-in symbols with parameterizable threshold
- `get_codebase_health` — one-call letter grade A–F with natural-language summary
- `compute_file_risk` — per-file 0.0–1.0 risk scoring for PR triage
- `get_complexity_hotspots` — top 50 symbols by combined fan-in × fan-out × churn

Change impact:
- `diff_impact` — unified change-impact report in a single call
- `affected_tests` — minimum test set for a set of changed files
- `get_dependency_path` — shortest directed call path between two symbols (BFS)
- `propose_edit_plan` — leaves-first ordered edit sequence for callers when
  refactoring a symbol; topological sort over the dependent cone with
  cycle detection and BFS-depth fallback on cyclic graphs

Deep-dive on a symbol:
- `why_symbol` — single-narrative explainer with role, callers, callees, blast radius
- `get_symbol_history` — git temporal analysis (creation, churn, authors, volatility)
- `get_symbol_health` — 0.0–1.0 score fusing stability, connectivity, dead status
- `get_heritage` — inheritance hierarchy (parent + child classes/interfaces)
- `get_execution_flows` — ordered call paths through a symbol from entry points

Navigation:
- `get_file_dependencies` / `get_file_dependents` — transitive file-level graph traversal

Structural exploration:
- `detect_cycles` — Kosaraju SCC with member symbols + length
- `get_boundaries` — module-boundary modularity scores
- `get_coupling` — top file pairs by git co-change strength
- `get_communities` — Louvain clustering of logical modules
- `get_api_endpoints` — detected HTTP/RPC endpoints with handler links
- `get_code_smells` — bottleneck / shotgun-surgery / volatility / dead detection

**Dashboard v2 (Signal + Void views)**
- Signal view: hero 0-100 health score, top risks with narrative descriptions,
  module grid with per-file sparklines, coupling list, dead code grid
- Void view: force-directed / architecture / risk / coupling canvas with HUD
  mode switching, click-through drill-down from Signal
- Module summaries now surface real cycle counts (Kosaraju SCC per module)
  and real god-object counts (fan-in-based, per module) — previously stubbed
  to zero
- Describe panel now shows real blast radius per symbol — previously stubbed

**Indexing pipeline**
- 15-phase indexing (up from documented 14): structure, parsing,
  import_resolution, call_resolution, heritage, framework_entry_points,
  dead_code, flow, coupling, git_history, search_index, api_resolution,
  service_topology, community, schema_resolution
- Pipeline wrapped in a single SQLite `BEGIN / COMMIT / ROLLBACK` via
  `execute_batch` — crashed indexes no longer leave partial data
- Synthetic `<module>` symbol anchors module-level call edges in JS/TS
  parsers (previously dropped)
- JSX prop bare-identifier tracking for JavaScript and TypeScript (`.jsx`,
  `.tsx`, `.ts`)
- Edge-driven graph loading with batched N+1 query elimination

**Dashboard REST parity** (Signal-view intelligence over HTTP, 5 of 32 MCP tools mirrored)
- `GET /api/entry_points?category=&limit=` mirrors `get_entry_points`
- `GET /api/complexity_hotspots?limit=` mirrors `get_complexity_hotspots`
- `GET /api/god_objects?threshold=&limit=` mirrors `get_god_objects`
- `GET /api/dependency_path?from=&to=` mirrors `get_dependency_path`
- `GET /api/propose_edit_plan?symbol=` mirrors `propose_edit_plan` —
  typed response with deterministic `BTreeMap` JSON ordering for stable
  repeat-query output (the MCP version's `HashMap` is agent-consumed and
  order-tolerant)
- Signal view "Entry Points" card surfaces 12 framework/HTTP/main entry
  points with click-through drill-down into the detail panel
- All five routes measured at 1-34ms latency on a 1MB self-index;
  no per-request cache needed under the 200ms budget

**Parse truthfulness** (TSX grammar dispatch + per-file syntax-error visibility)
- Fixed: `.tsx` files now parse with the TSX grammar. Previously every `.tsx`
  file went through `LANGUAGE_TYPESCRIPT`, which cannot parse JSX — React
  component symbols and render edges were silently dropped, so the JSX
  tracking advertised above was unreachable for `.tsx` until now
- Every parser records a per-file `parse_error_count` (tree-sitter
  ERROR/MISSING nodes), persisted on the `files` table with an idempotent
  column migration on open — existing `.ariadne.db` files upgrade in place
- `ariadne index` warns which files parsed with syntax errors;
  `get_file_summary` (MCP) exposes `parse_error_count` so agents can judge
  per-file graph trust; parser I/O failures are logged instead of silently
  dropping the file from the graph
- Dashboard `describe` propagates DB errors instead of rendering them as
  empty metrics
- LSP publishes a parse-health warning diagnostic on files whose last index
  parse produced syntax errors; the diagnostics builder is extracted from the
  LSP plumbing and behaviorally tested for the first time
- Answer-bearing MCP tools (`blast_radius`, `diff_impact`, `affected_tests`,
  `propose_edit_plan`, `why_symbol`, `get_context`) carry a top-level
  `parse_warnings` block when the index contains parse-broken files — impact
  answers built on missing edges now say so instead of undercounting
  silently; the key is absent on a clean index

**Quality**
- `cargo clippy --all-targets` exits 0 (first time in project history)
- MCP call-graph cache rebuilds only when pipeline generation changes —
  eliminates per-tool-call O(symbols+calls) SQLite scan
- `tests/test_mcp_tools.rs` guardrail asserts exact `Vec<Tool>` length so
  tool-count drift is caught at CI time
- `tests/test_docs_parity.rs` asserts README + lib.rs + AGENT-GUIDE.md +
  CHANGELOG stay in sync with `all_tools()` — shipped-docs lies now fail CI

### Fixed

**Graph you can trust**
- **MCP graph tools no longer truncate silently at 10,000 call edges.** The
  cached MCP call graph was built with an arbitrary `LIMIT 10000` on the
  edges query, so on any repo past that size `blast_radius`,
  `detect_cycles`, `get_call_chain`, `get_dependency_path`, and
  `propose_edit_plan` computed on an arbitrary subgraph — `blast_radius`
  could answer "nothing breaks" for a symbol with live callers. The MCP
  server now builds the full graph like every other surface (CLI, LSP,
  dashboard); regression-tested with a 10,050-edge fixture
- **Stale resolution labels reset on re-resolution.** Deleting a symbol
  (watch-mode reindex, file deletion) nulls inbound `calls.callee_symbol_id`
  via FK `SET NULL` but left the old `resolution`/`confidence` in place —
  rows claimed `import_guided`/0.98 while pointing at nothing, inflating
  resolution stats, and most re-resolution passes skipped them forever. A
  reset pass now runs first in `resolve_calls`
- **`exclude` glob patterns work as documented.** `exclude =
  ["generated/**"]` was compared by exact component-name equality and
  matched nothing; patterns now compile to real globs (bare names keep the
  historical exact-component behavior)
- **Watch mode honors exclude rules.** The watcher accepted any file with a
  known extension — saves under `target/`, `node_modules/`, `vendor/`, or
  user-excluded paths got indexed (a `cargo build` alone injects generated
  `.rs` files). Watch now shares discovery's `PathFilter`
- **Watch-mode reindexing produces full-pipeline-identical data.** The
  incremental path had drifted from `parse_all`: integration-test files
  lost their `is_test` marking (skewing `affected_tests` and dead-code
  seeds), call-insert failures were silently discarded, and files were
  reassigned to the first service in the DB (breaking cross-service tracing
  under watch — new files now match services by path prefix, existing files
  keep their assignment). Both paths now share one `ingest_parse_result`
- **Watch batches re-run entry-point marking, dead code, and flows.**
  Post-reindex resolution previously skipped framework entry-point rules —
  a route handler edited under watch could be flagged dead, the worst
  possible advice to hand an agent. Coupling/git-history/communities still
  refresh on full `ariadne index` (documented freshness contract)
- Each watch batch commits in one `BEGIN IMMEDIATE` transaction: a branch
  switch is one WAL commit instead of thousands of autocommits, readers
  never observe half-applied batches, and failures roll back cleanly
- `PRAGMA busy_timeout=5000` on file-backed connections — concurrent
  watch writes and MCP/dashboard reads wait instead of failing with
  instant `SQLITE_BUSY`
- Unreadable/non-UTF8 source files are logged when skipped instead of
  vanishing from the index without a tell

**Docs made true**
- README: removed crates.io/docs.rs badges and `cargo install ariadne`
  (that crate name belongs to the unrelated diagnostics library — publish
  under a distinct package name is planned); `dead-code --threshold` and
  `watch --dash` phantom flags corrected; nonexistent GitHub Action replaced
  with a plain-CLI CI recipe; LSP hover claim matched to what hover actually
  shows; plugin system labeled experimental (runtime ships, indexer wiring
  does not); scale projections labeled as extrapolations; watch-vs-index
  incremental semantics stated precisely
- `CLAUDE.md` structure map: 10 → 32 MCP tools, 14 → 15 pipeline phases,
  dropped deleted `output/` module, added `commands/`
- `docs/CONTEXT.md`: 15-phase, corrected dead `src/mcp/tools.rs` path
- Pipeline phase doc-comments renumbered to a canonical scheme (discovery =
  Phase 0 untimed; 1–15 timed in execution order) — previously two pairs of
  phases shared numbers 6 and 10, which is how "14-phase" shipped while 15
  phases ran
- MCP `get_info` instructions: "31-tool quick-reference matrix" → 32
- `serve --http` help text now states the flag is rejected by design
  (no-auth transport), matching runtime behavior

### Changed

- Call-resolution dotted pass prepares its three lookup statements once
  instead of recompiling SQL per unresolved call
- Removed dead `RESOLUTION_RESOLVED` constant
- New doc-parity invariants: pipeline phase count checked against the
  *executed* pipeline (`PipelineStats.phase_durations`), MCP `get_info`
  instruction string checked against the tool count, CLAUDE.md checked for
  tool count, and every `ariadne` invocation in README bash blocks verified
  against the real binary's `--help` output — phantom flags now fail CI
- New watch-mode regression suite: FTS freshness after reindex, test-file
  marking parity, service preservation, stale-edge relabeling, dead-code
  stability across incremental batches; plus discovery `PathFilter` tests
- README competitor comparison updated from 2015-era tools
  (dependency-cruiser, Axon, Sourcegraph, CodeScene) to current 2025/2026
  HIGH threats (GitNexus, Codebase-Memory, Greptile, Potpie,
  Understand-Anything, code-review-graph) with moat-aligned capability axes
- README MCP tools table regenerated from `all_tools()` — now lists all
  32 tools grouped by intent (onboarding, change impact, deep-dive,
  navigation, structural exploration)
- MCP server `instructions` payload points agents to the onboarding triad
  and the decision tree
- `src/lib.rs` module docstring tool count corrected (was 29, reality 32)
- `docs/AGENT-GUIDE.md` Refactoring section now leads with `propose_edit_plan`
  for leaves-first edit ordering when refactoring a symbol's callers

## [0.1.0] — 2026-03-12

Initial open source release.

### Added

**Core graph engine**
- Universal dependency graph built on tree-sitter and SQLite
- Symbol extraction, call resolution, and import resolution pipeline
- Blast radius analysis — trace all transitive dependents of any symbol
- Dead code detection via graph reachability from exported entry points
- Affected test mapping — determine which tests cover a changed symbol
- Community detection (Louvain algorithm) for finding logical modules
- Structural coupling metrics between files and packages

**Language support (9 parsers)**
- Python, JavaScript, TypeScript, Go, Java, Rust, C#, Ruby, PHP

**MCP server** (Model Context Protocol)
- `search_symbol` — full-text and fuzzy symbol search
- `get_context` — callers, callees, imports, dead code status for any symbol
- `get_imports` — file-level import graph with resolution status
- `get_dependents` / `get_dependencies` — directed graph traversal
- `get_call_chain` — Mermaid diagram of full call tree
- `blast_radius` — categorized impact analysis (certain/likely/possible)
- `get_dead_code` — unreachable symbols with confidence scores
- `get_affected_tests` — tests to run for a given change set
- `check_arch_rules` — architectural boundary enforcement
- `get_community` — community/module membership for any symbol
- `get_service_topology` — cross-service API call tracing

**LSP server**
- Go-to-definition with full-graph awareness
- Find-all-references across languages
- Hover information showing blast radius summary

**Web dashboard**
- Interactive force-directed dependency graph
- Symbol search and drill-down
- Bind to 127.0.0.1 only; read-only endpoints

**File watcher**
- Incremental re-indexing on file change (inotify/FSEvents/kqueue)
- `--serve` and `--dash` flags to keep MCP server and dashboard live

**Architectural rules**
- TOML-based boundary definitions (`ariadne.toml`)
- `from` / `to` glob patterns with `error` / `warning` severity
- CI-friendly exit codes

**Cross-service topology**
- `ariadne-workspace.toml` multi-service configuration
- HTTP API call tracing across service boundaries
- OpenAPI and custom schema resolution

**SCIP export**
- Exports the dependency graph as a SCIP index for Sourcegraph and other tools

**Plugin system** (optional feature flag)
- WASM plugin interface for custom language parsers
- WIT-defined `get-info` / `parse-file` interface

**Output formats**
- Plain text, JSON, Mermaid diagram

**Developer experience**
- Single binary, zero runtime dependencies (SQLite bundled)
- `cargo install ariadne`
- Multi-platform CI (Linux, macOS, Windows)
- GitHub Action for CI integration

[Unreleased]: https://github.com/rembrandtreyes/ariadne/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/rembrandtreyes/ariadne/releases/tag/v0.2.0
[0.1.0]: https://github.com/rembrandtreyes/ariadne/releases/tag/v0.1.0
