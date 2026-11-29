# Oracle harness

Measures how many of Ariadne's call edges a compiler agrees with.

```bash
bench/oracle/run.sh            # report
bench/oracle/run.sh --gate     # exit 1 unless every target is met
bench/oracle/run.sh --lang rust --json report.json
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

## Choices that affect the numbers

- **Repositories.** One per language, chosen before any measurement as a
  widely used, medium-sized project: ripgrep (Rust), hono (TypeScript),
  flask (Python). They are not swapped after seeing results.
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
  is treated as a definition.
- **Columns.** Indexers count columns in bytes, UTF-16 units or code points.
  The harness converts all of them to character indexes.
- **Import roots.** flask keeps its package under `src/`; the harness writes
  a `pyrightconfig.json` naming it, without which the Python indexer cannot
  resolve the repository's own imports from tests and examples.

## Reading the report

`linked sites by resolution` shows, per evidence kind, how many linked sites
the compiler agrees with. `missed oracle call sites by Ariadne label` shows
what Ariadne said about the call sites it did not link. `--json` adds up to
40 example sites per category.
