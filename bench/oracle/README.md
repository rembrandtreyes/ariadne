# Oracle harness

Measures how many of Ariadne's call edges a compiler agrees with.

```bash
bench/oracle/run.sh            # report
bench/oracle/run.sh --gate     # exit 1 unless every target is met
bench/oracle/run.sh --lang rust --json report.json
bench/oracle/run.sh --set holdout   # or: --set blind
bench/oracle/run.sh --set breadth   # C, C++, Kotlin, Swift; or: --set breadth-holdout
bench/oracle/run.sh --set breadth-2 # Java, C#; or: --set breadth-2-holdout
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

## C, C++, Kotlin and Swift

No SCIP indexer for these could be installed where this harness was
written, so three scripts of this directory ask each language's own
compiler and write its answers in the form the harness already reads
(`scip_write.py`):

| Language | Compiler's answer | Script | Needs |
|---|---|---|---|
| C, C++ | clang's semantic analysis of every translation unit, through libclang 18 | `clang_index.py` | `clang`, `cmake`; libclang from PyPI |
| Kotlin | the Kotlin 2.4 compiler with the `scip-kotlinc` plugin, then `scip-java` | `kotlin_index.py` | `java`, `mvn`; jars from Maven Central |
| Swift | the index store `swiftc` writes, read through `libIndexStore` | `swift_index.py` | a Swift 5.10 toolchain; `setup_swift.sh` unpacks one |

Everything they fetch is pinned by version, and the Swift packages by
checksum. What each leaves out is listed at the top of the script. The
rules that differ by language:

- **A reference is counted where its name is written.** A call a macro
  body makes, an operator, an implicit conversion or a property read is
  not a call someone wrote by that name, and is not an oracle call site.
- **A call through an abstract base** (`iter->Next()` on an `Iterator*`)
  is a call of the method declared there, as it is for a Rust trait or a
  TypeScript interface.
- **A constructor call** may be linked to the class or to the constructor
  the compiler chose; both count as the same definition.
- **Kotlin and Swift** count `name { … }`, a call with a trailing closure,
  as a call; `name<T>(…)` counts in all four. A name written in backticks
  is the same name without them.
- **Two things the Kotlin index gets wrong are set aside**, counted in
  the report as "oracle sites set aside" and as "unverifiable" links.
  After `super.` the plugin drops the overload number: in kotlinpoet,
  `override fun addAnnotation(annotation: ClassName) =
  super.addAnnotation(annotation)` is recorded as a call of the first
  `addAnnotation`, the one that takes an `AnnotationSpec`. Where the
  member has numbered overloads such a reference names the family, not a
  function. And a member an anonymous object inherits is recorded as a
  local symbol nothing defines. Neither is evidence for or against a
  link. This rule was added after kotlinpoet's first run, on reading the
  sites it judged wrong; the figures before and after are below.

The repositories of the two sets were pinned before any of them was
measured: `breadth` is lua, leveldb, moshi and swift-argument-parser;
`breadth-holdout` is zlib, ninja, kotlinpoet and Ink.

## Java and C#

Both have an official SCIP indexer, run by a script of this directory:

| Language | Compiler's answer | Script | Needs |
|---|---|---|---|
| Java | javac 21 with the `scip-javac` plugin of scip-java 0.13.2, joined by `scip-java aggregate` | `java_index.py` | a JDK 21, `mvn`; jars from Maven Central |
| C# | scip-dotnet 0.2.16, which loads the project through MSBuild and asks Roslyn; the extent of each method from Roslyn 4.8's parser | `csharp_index.py` | the .NET 8 SDK (`apt-get install dotnet-sdk-8.0` on Ubuntu 24.04); packages from NuGet |

scip-dotnet gives definitions no extent, and without one the harness
cannot tell which function a call is written in. `csharp_index.py`
parses each indexed file with Roslyn and gives every method,
constructor, operator and accessor the span of its declaration, found
by the position of its name. A project that targets several frameworks
is indexed for the one MSBuild loads first.

The rules that differ by language:

- **A constructor is counted where its class is named**, `new Foo(…)`.
  The Java index also records one at an enum constant with arguments,
  `GET(true)`, where the name written is the constant's; that is not a
  call site. `this(…)`, `super(…)`, `: base(…)` and C#'s `new(…)` name
  no constructor either, and an attribute is no call:
  `[NotNullWhen(true)]` runs the constructor of `NotNullWhenAttribute`
  only when reflection reads it. The rule leaves out 87 of jsoup's sites
  (enum constants, `this(…)`, `super(…)`), 15 of gson's (`this(…)`,
  `super(…)`), 24 of Markdig's (attributes) and none of YamlDotNet's.
- `name<T>(…)` counts as a call, as in C++.
- **One thing the C# index gets wrong is set aside**, counted as "oracle
  sites set aside" and as "unverifiable" links. scip-dotnet names every
  reference to a generic method as the first member of its overload
  family: in YamlDotNet's index 154 references name a numbered overload
  and not one of them a generic overload, though 23 families have a
  generic numbered member. In YamlDotNet, `overrides.Add(propertyAccessor,
  attribute)` is recorded as the first `Add`, which takes three
  arguments, where the compiler calls `Add<TClass>(Expression<…>,
  Attribute)`. Where a numbered member of a family is generic, a
  reference to the first member names the family, not a function. The
  rule sets aside 51 of YamlDotNet's call sites. It was added after the
  gate repository passed without it, on reading the eleven sites judged
  wrong: YamlDotNet read 99.3% / 91.9% before it and 100.0% / 93.8%
  after.

The rule sets aside 31 of Markdig's call sites as well. Both meet
the targets without it: with the rule turned off, YamlDotNet reads
99.3% / 92.3% and Markdig 98.8% / 87.6% at the figures below.

The repositories were pinned before any of them was measured:
`breadth-2` is jsoup and YamlDotNet; `breadth-2-holdout` is gson and
Markdig. With the resolver that came before, which linked a Java or C#
call only where scope or a unique name decided it, jsoup read 99.7% /
19.9% with 2453 unlabelled misses and YamlDotNet 98.6% / 33.6% with 33.

What the first runs on the two holdouts found, each fixed by a rule of
the language with a failing test first, none by anything named after
the repository:

- **gson** passed as it stood.
- **Markdig, 79.9% recall and 170 unlabelled misses.** Part of that was
  the index: scip-dotnet restores what is in its working directory, and
  Markdig keeps its solution in `src/`; without a restore the first
  framework MSBuild loads, .NET Framework 4.6.2, had no reference
  assemblies, and a quarter of the call sites had no symbol.
  `csharp_index.py` now restores the project itself and fails on an
  MSBuild error. Against that index, before any change to Ariadne,
  Markdig read 99.8% / 79.4% with 200 unlabelled misses. What they were:
  three files the grammar could not read (branches of an `#if` that each
  open the head of one loop, and `ref partial struct`), now read again
  with the directive lines blanked and the braces a later branch leaves
  open taken out, or without the `ref`; a `protected` override in a
  subclass hid the base method from a call written in the base class,
  which may not call the override, and a protected method reached
  through a value of another class was taken for a candidate (the access
  rules of C# and Java now apply); a `global using` held in its own file
  only; iterating a dictionary was read as indexing it; and an element
  read through a class lost the bound of its type parameter.

The figures in the "Now" column for gson and Markdig were taken after
those changes, so they are no longer blind.

## Repository sets

`repos.json` pins twenty-two repositories in eight sets. Each was chosen before
it was measured and none was swapped afterwards.

| Set | Repositories | Role |
|---|---|---|
| `gate` | ripgrep, hono, flask | The targets are defined on these. The resolver was developed against them |
| `holdout` | fd, ky, requests | First measured after the gate was met |
| `blind` | just, immer, httpx | First measured after the holdout fixes |
| `bench` | axum | The small repository of the agent benchmark (`bench/agent/`), measured last |
| `breadth` | lua, leveldb, moshi, swift-argument-parser | The targets for C, C++, Kotlin and Swift. Each resolver was developed against its repository |
| `breadth-holdout` | zlib, ninja, kotlinpoet, Ink | First measured after its language met the targets |
| `breadth-2` | jsoup, YamlDotNet | The targets for Java and C#. The resolver was developed against them |
| `breadth-2-holdout` | gson, Markdig | First measured after both languages met the targets |

Figures from 2026-11-29, and for the `breadth-2` sets from 2026-11-30
(`bench/oracle/run.sh --set <name>`), precision / recall of edges:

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
| axum 0.8.9 | Rust | 98.4% / 77.7% | 98.4% / 81.6% | 33 |
| lua 5.4.7 | C | | 100.0% / 99.7% | 0 |
| leveldb 1.23 | C++ | | 100.0% / 99.8% | 0 |
| moshi 2.0.0-alpha.1 | Kotlin | | 99.9% / 96.1% | 0 |
| swift-argument-parser 1.7.2 | Swift | | 100.0% / 95.7% | 0 |
| zlib 1.3.1 | C | 95.4% / 94.6% | 100.0% / 94.6% | 0 |
| ninja 1.12.1 | C++ | 99.1% / 88.8% (7 unlabelled) | 100.0% / 91.8% | 0 |
| kotlinpoet 2.4.0 | Kotlin | 95.9% / 90.5% (1 unlabelled) | 99.8% / 95.2% | 0 |
| Ink 0.6.0 | Swift | 100.0% / 99.0% | 100.0% / 99.0% | 0 |
| jsoup 1.21.2 | Java | | 100.0% / 97.9% | 0 |
| YamlDotNet 16.3.0 | C# | | 100.0% / 94.3% | 0 |
| gson 2.13.2 | Java | 100.0% / 96.9% | 100.0% / 97.4% | 0 |
| Markdig 0.37.0 | C# | 99.6% / 79.9% (170 unlabelled) | 100.0% / 89.0% | 0 |

What the first runs on the four `breadth-holdout` repositories found,
each fixed by a rule of the language with a failing test first, none by
anything named after the repository:

- **zlib, 95.4% precision.** Twelve calls in a test program were linked to
  functions it defines for itself under an `#ifdef` that does not hold
  when the library is there, and three C calls of POSIX `write` and `read`
  to unrelated C++ functions of those names in a contributed header. A
  link now needs the definition, or a declaration of it, in sight of the
  caller, and a definition under a condition that does not hold at the
  call is not preferred to another.
- **ninja, seven unlabelled misses.** Calls written inside a condition's
  declaration (`if (T* x = f())`) had no row; `getopt` was linked to a
  bundled copy although the caller includes the system's header on this
  platform.
- **kotlinpoet, 95.9% precision.** Fifteen links were wrong: overloads
  that differ only in a type argument were told apart by file order,
  which the gate repository has no case of and so never showed; the
  nearer of two overloads won on arguments it only might take; `Name(…)`
  outside a class with a private constructor is its companion's `invoke`;
  a nullable receiver's `toString()` is the library's. Twenty-nine more
  were not wrong: the compiler index names the wrong overload after
  `super.`, which is now set aside (above). With the fifteen fixed and
  before that rule, kotlinpoet read 97.1% / 92.5%.
- **Ink** passed as it stood.

The figures in the "Now" column for zlib and ninja were taken after two
further rounds of changes made on reading those repositories, so they are
no longer blind; the first-run column is the honest measure of how the
resolvers did on code they had not seen.

axum is the hardest Rust code measured here: handlers are generic over
tuples of extractors, methods are generated by macros, and traits of the
repository are implemented for types of the standard library. Its first
run was below the recall target, and 223 of its misses carried the label
`external` although the call stays inside the repository. What it found,
each fixed with a failing test first:

- a method an `impl` gets from a macro (`chained_handler_fn!(get, GET);`)
  made every call chained after it `external`
- a receiver bound by a macro (`this.path_router.route_service(…)`) had no
  type, though `path_router` is a field of one struct only
- a value awaited from a type that implements `IntoFuture` kept the type of
  the builder, so calls on a test response (`.text()`) were `external`
- a trait of the repository implemented for a tuple (`impl IntoResponse
  for (StatusCode, R)`) was not found from a call on a tuple

Still open on axum: 25 misses labelled `external` (trait implementations
for types defined elsewhere, such as `http::Request`), 8 call sites with no
row, and 407 `ambiguous` misses, where several definitions fit and nothing
at the call picks one.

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
