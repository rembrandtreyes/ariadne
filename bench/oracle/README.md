# Oracle harness

Measures how many of Ariadne's call edges a compiler agrees with.

```bash
bench/oracle/run.sh            # report
bench/oracle/run.sh --gate     # exit 1 unless every target is met
bench/oracle/run.sh --lang rust --json report.json
bench/oracle/run.sh --set holdout   # or: --set blind
bench/oracle/index_time.sh --gate   # index time against the pre-resolver commit
```

Needs `cargo`, `git`, `python3`, `node`/`npm` and `rust-analyzer`
(`rustup component add rust-analyzer`). The first run clones the pinned
repositories and builds their compiler indexes; everything is cached under
`bench/oracle/.cache/`.

## What is compared

For each repository in `repos.json`, pinned to a commit:

1. A compiler-backed indexer builds a [SCIP](https://github.com/sourcegraph/scip)
   index: `rust-analyzer scip`, `scip-typescript` or `scip-python`. This is
   the oracle.
2. The `ariadne` binary under test indexes the same checkout.
3. `oracle.py` compares the two, restricted to files the compiler indexed.

| Term | Meaning |
|---|---|
| Oracle call site | A reference written in call position (`name(`) whose symbol is a function or method defined in the repository |
| Oracle edge | (enclosing function, referenced function) of an oracle call site |
| Ariadne edge | (caller symbol, callee symbol) of a linked row in `calls` |
| Correct site | Ariadne's callee is the definition the compiler names at that position, and its caller is the enclosing function |
| Precision | Ariadne edges with at least one correct site ÷ Ariadne edges with at least one site the oracle can judge |
| Recall | Oracle edges with at least one site Ariadne links correctly ÷ all oracle edges |
| Tie-break link | A linked call the resolver chose from more than one candidate |
| Unlabelled miss | An oracle call site Ariadne did not link and did not label `ambiguous` or `unknown` — for example one it called `external`, or has no row for |

Targets: precision ≥ 98%, recall ≥ 80%, zero tie-break links, zero
unlabelled misses, per repository.

Site-level precision and recall are printed as well; the targets apply to
edges, because edges are what blast radius and the other analyses consume.

## Repository sets

`repos.json` pins nine repositories in three sets. Each was chosen before it
was measured and none was swapped afterwards.

| Set | Repositories | Role |
|---|---|---|
| `gate` | ripgrep, hono, flask | The targets are defined on these. The resolver was developed against them |
| `holdout` | fd, ky, requests | First measured after the gate was met |
| `blind` | just, immer, httpx | First measured after the holdout fixes |

Figures from 2026-11-29 (`bench/oracle/run.sh --set <name>`), precision /
recall of edges:

| Repository | Language | First run | Now | Unlabelled misses now |
|---|---|---|---|---|
| ripgrep 16.0.0 | Rust | | 99.9% / 97.9% | 0 |
| hono 4.13.23 | TypeScript | | 99.7% / 85.7% | 0 |
| flask 3.1.3 | Python | | 99.7% / 98.1% | 0 |
| fd 10.5.2 | Rust | 100.0% / 97.9% | 100.0% / 97.9% | 0 |
| ky 2.2.0 | TypeScript | 100.0% / 61.7% | 100.0% / 100.0% | 0 |
| requests 2.34.2 | Python | 98.5% / 97.6% | 99.6% / 98.9% | 0 |
| just 1.59.0 | Rust | 99.9% / 97.3% | 100.0% / 97.6% | 6 |
| immer 11.2.13 | TypeScript | 97.5% / 95.0% | 99.3% / 97.2% | 0 |
| httpx 0.29.0 | Python | 72.2% / 94.3% | 99.7% / 98.7% | 0 |

The first run on a new repository is the honest estimate of how the resolver
does on code it has not seen; five of the six fell short somewhere. What
each first run found, all fixed with a failing test first unless noted:

- **ky.** Imports written `./x.js` for `x.ts` did not resolve, so 114 calls
  were labelled `external`.
- **requests.** Calls inside assignment targets were not recorded, and a
  `TypeAlias` union was read as an external value (7 unlabelled misses). Nine
  "wrong caller" verdicts were the harness's: see *Definitions the indexer
  does not flag*.
- **just.** Items of `btree_map::Values<K, V>` were taken to be `K`
  (12 calls labelled `external`); `key: value` macro arguments were not
  walked, nor credited to the function the macro generates. Still open: six
  calls inside attribute arguments have no row (`docs/RESOLUTION.md`, Known
  gaps), so this repository misses the unlabelled-miss target.
- **immer.** A bare call was bound to an object-literal method of the same
  name; a value reference was linked to another function's local; calls in
  default parameter values had the wrong caller. The first-run figure is
  from after the compiler index was widened from the four entry files to
  `src/`.
- **httpx.** `with` targets were assumed to be the manager itself, and `Any`
  was read as an external type. 595 of the 600 disputed links were not
  errors: see *Compiler symbols that contradict the source*.

After these fixes the holdout and blind sets are regression checks, not
blind estimates.

## Choices that affect the numbers

- **Repositories.** See above.
- **Call position.** SCIP does not mark calls, so a reference counts when the
  source text after it opens an argument list (allowing `::<T>` in Rust and
  `<T>` in TypeScript). Function values passed as arguments are not call
  sites.
- **Function-like symbols.** SCIP descriptors ending in `().`. For
  TypeScript, also module-level names initialised with an arrow function or
  function expression, which SCIP records as plain terms.
- **Constructors.** `Foo(…)` may be recorded against the class or against
  its constructor; either counts as the same target.
- **Unverifiable sites.** A linked Ariadne call with no compiler occurrence
  at its position (code the compiler did not analyse, such as an inactive
  `cfg` branch) is excluded from precision and reported separately.
- **Definitions the indexer does not flag.** scip-python flags only the
  first of several definitions of a symbol (overload stubs, property
  setters). A name written directly after `def`, `class`, `fn` or `function`
  is treated as a definition. Such a definition also has no extent in the
  index, so calls in the body of an overloaded function had no enclosing
  function. The extent comes from Python's own parser (`ast`) for Python,
  and from bracket matching for a TypeScript `function` declaration.
- **Compiler symbols that contradict the source.** scip-python resolves a
  name re-exported through `from .x import *` to some other name of the
  starred module: `httpx.post(…)` is reported as `httpx._api.get`, where the
  interpreter says `post`. An occurrence is set aside, counted neither for
  nor against, when the compiler's symbol carries a different name than the
  identifier written, the repository defines the written name, and the file
  has no alias (`as post`, `post = …`) that would explain it. The report
  prints how many sites were set aside. Python only.
- **Indexer errors left counted against Ariadne.** scip-python records a
  class or method that shadows a built-in (`class ConnectionError`,
  `def set`) under the built-in's symbol, and treats `if sys.platform ==
  "win32":` branches as unreachable. rust-analyzer reports a function and a
  module of the same name as the module. scip-typescript gives the
  constructor of a class declared inside a function a symbol with no
  definition. Ariadne's links at those sites (14 across requests, httpx,
  just and immer) are scored as wrong.
- **Columns.** Indexers count columns in bytes, UTF-16 units or code points.
  The harness converts all of them to character indexes.
- **Import roots.** flask keeps its package under `src/`; the harness writes
  a `pyrightconfig.json` naming it, without which the Python indexer cannot
  resolve the repository's own imports from tests and examples.

## Reading the report

`linked sites by resolution` shows, per evidence kind, how many linked sites
the compiler agrees with. `missed oracle call sites by Ariadne label` shows
what Ariadne said about the call sites it did not link. `--json` adds up to
40 example sites per category; `--examples N` changes that number.

`index_time.sh` builds the commit before the resolver change in a worktree
and times `ariadne index` on every cached checkout with both binaries. The
target is a ratio of at most 1.5.
