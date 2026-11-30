# Oracle harness

Measures how many of Ariadne's call edges a compiler agrees with.

```bash
bench/oracle/run.sh            # report
bench/oracle/run.sh --gate     # exit 1 unless every target is met
bench/oracle/run.sh --lang rust --json report.json
bench/oracle/run.sh --set holdout   # or: --set blind
bench/oracle/run.sh --set breadth   # C, C++, Kotlin, Swift; or: --set breadth-holdout
bench/oracle/run.sh --set breadth-2 # Ruby, PHP; or: --set breadth-2-holdout
bench/oracle/index_time.sh --gate   # index time against the pre-resolver commit
```

Needs `cargo`, `git`, `python3`, `node`/`npm` and `rust-analyzer`
(`rustup component add rust-analyzer`); the other languages' sets need
what their sections below list. The first run clones the pinned
repositories and builds their compiler indexes; everything is cached under
`bench/oracle/.cache/`.

## What is compared

For each repository in `repos.json`, pinned to a commit:

1. A compiler-backed indexer builds a [SCIP](https://github.com/sourcegraph/scip)
   index: `rust-analyzer scip`, `scip-typescript` or `scip-python`, or for
   the other languages one of the indexers or scripts described below.
   This is the oracle.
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

## Ruby and PHP

| Language | The analyser's answer | Script | Needs |
|---|---|---|---|
| Ruby | Sorbet's, through `scip-ruby` 0.5.1, the gem from RubyGems | `ruby_index.py` | `ruby`, `gem` |
| PHP | `scip-php` at commit `71a5b117ec4c` (Packagist `davidrjenni/scip-php`), installed from source with its locked dependencies | `php_index.py` | `php` 8.3, `composer` |

`php_index.py` installs the repository's runtime dependencies at the
versions `repos.json` pins and fails if Composer installs anything else.
scip-php writes no extents, so the script adds to every function and
method the extent nikic/php-parser gives it, the parser scip-php runs on.

**What these indexes can vouch for.** Neither language says before it
runs what a method call will run, and neither indexer guesses: each
records a target only where its analysis knows the receiver's class.
Sorbet, on Ruby without type signatures, knows `self` (written or not),
a constant (`Rack::Utils.escape`, `Foo.new`), and a local variable
assigned from `Foo.new`; it does not know what a method returns, nor an
instance variable or a parameter. scip-php knows `$this`, `self::`,
`static::`, `parent::`, a named class, a declared property type and a
declared return type; it does not follow local variables or parameters.
Where an index records nothing, the call is no oracle call site, and a
link Ariadne makes there is counted "unverifiable", outside precision.
So these figures say how Ariadne does on the calls a type checker can
decide without annotations, and nothing about the others. On monolog
1,175 of Ariadne's 3,735 linked sites are unverifiable, nearly all calls
on typed parameters and local variables; on rack, 74 of 3,452; on Slim
561 of 1,419; on liquid, 10 of 2,079.

The rules that differ:

- **Ruby: a method is called wherever its name is written**, with or
  without parentheses (`obj.size`, `helper arg`), so every reference by
  name is a call site. `Foo.new(…)` is a call of the `initialize` Sorbet
  names there, and `x.size = 1` a call of the writer `size=`. An
  operator, `[]`, and a call written by an alias (Sorbet names the
  original: `merge!` is recorded as `update`) are not counted.
- **One Ruby declaration can define several methods at one place**:
  `attr_accessor :size` defines `size` and `size=`, and a method after
  `module_function` is an instance method and a singleton method, which
  Sorbet writes as two symbols at the `def`. A symbol is matched to the
  definition of its own name, and the two symbols of a module function
  are one definition.
- **Minitest's spec DSL defines classes and methods**: Sorbet reads a
  `describe` block as a class and `it`, `before`, `after` and `let`
  blocks as its methods, named `<it 'description'>` and so on. A symbol is
  matched to such a method by the description, because the position
  Sorbet gives one is not always the string's (an `it` whose description
  contains `::` is placed inside it).
- **PHP's `new Foo`** is a reference to the class, judged like any link,
  but no oracle call site, since a class is not a function.
- **Three errors of the harness itself were found on first runs and
  fixed**, none of them in the indexes:
  - a trailing `!` was stripped from every callee name, as for a Rust
    macro, so Ruby calls of `reload!` or `cache!` had no row (22 of
    rack's first-run misses);
  - a name written after `function` counted as a definition, as it
    should after `def` in Python, so `use function json_decode;` made
    PHP's `json_decode` a function of the repository (30 of monolog's
    first-run call sites, of `json_decode`, `stripos` and `headers_list`);
  - where no occurrence was at a call's column, the call was compared
    with any occurrence of the same name on its line. In Ruby that can be
    a variable or a keyword argument: Sorbet records nothing at the
    writer in `ret.tags = tags`, only the parameter `tags` after it, and
    in `load(parse_context: parse_context)` only the keyword. Six of
    liquid's first-run links were judged against such references, or
    against the reader where Ariadne recorded the writer of
    `e.line_number ||= …`, and counted wrong. A Ruby or PHP call is now
    compared only with the occurrence at its own column, and a writer
    only with an occurrence of the writer; those six are unverifiable,
    and so are eight of rack's links that had been counted correct by
    the same fallback.

`breadth-2` is rack and monolog, `breadth-2-holdout` liquid and Slim, all
pinned before any was measured. What the first runs found, each fixed by
a rule of the language with a failing test first:

- **rack, 95.2% / 5.4%, monolog 98.7% / 31.4%**, measured with the
  name-only resolver both languages had before. Ruby calls without
  parentheses, and calls inside blocks and arguments, were not recorded
  at all (3,189 of rack's 3,191 unlabelled misses had no row); a PHP
  call inside another call's arguments had no row either (672 of
  monolog's 762), and a call on an imported class was `external` (66).
  The resolvers now follow constants, ancestors and receivers as
  `docs/RESOLUTION.md` describes. Along the way rack showed that
  Minitest's `it` blocks are methods (rack has 812) and see the local
  variables of their `describe` block, that variables of sibling blocks
  are separate, and that a class written in a `describe` block is named
  where the block is.
- **liquid, 99.6% / 74.9% (1 unlabelled)**. Its tests `include Liquid`
  and then write `Template.parse`: a constant is looked up in the
  ancestors of the class, modules included, which the resolver did for
  superclasses only. The unlabelled miss was an accessor defined in
  `class << self` inside a `Module.new` block, which made no method. The
  six wrong links were the harness's (above). Its "Now" figure was taken
  after these fixes, so it is no longer blind.
- **Slim** passed as it stood: 100.0% / 100.0%.

## Repository sets

`repos.json` pins twenty-two repositories in eight sets. Each was chosen
before it was measured and none was swapped afterwards.

| Set | Repositories | Role |
|---|---|---|
| `gate` | ripgrep, hono, flask | The targets are defined on these. The resolver was developed against them |
| `holdout` | fd, ky, requests | First measured after the gate was met |
| `blind` | just, immer, httpx | First measured after the holdout fixes |
| `bench` | axum | The small repository of the agent benchmark (`bench/agent/`), measured last |
| `bench-hard` | impeccable, tauri, uv | The hard track of the agent benchmark, at the commits it pins; first measured on 2026-11-30, after that benchmark ran |
| `breadth` | lua, leveldb, moshi, swift-argument-parser | The targets for C, C++, Kotlin and Swift. Each resolver was developed against its repository |
| `breadth-holdout` | zlib, ninja, kotlinpoet, Ink | First measured after its language met the targets |
| `breadth-2` | rack, monolog | The targets for Ruby and PHP. Each resolver was developed against its repository |
| `breadth-2-holdout` | liquid, Slim | First measured after both languages met the targets |

Figures from 2026-11-29; for Ruby and PHP, and for just and axum, from
2026-11-30, the latter after calls inside `json!` bodies and functions
passed by name were recorded
(`bench/oracle/run.sh --set <name>`), precision / recall of edges:

| Repository | Language | First run | Now | Unlabelled misses now |
|---|---|---|---|---|
| ripgrep 16.0.0 | Rust | | 99.9% / 97.9% | 0 |
| hono 4.13.23 | TypeScript | | 99.7% / 85.7% | 0 |
| flask 3.1.3 | Python | | 99.7% / 98.1% | 0 |
| fd 10.5.2 | Rust | 100.0% / 97.9% | 100.0% / 97.9% | 0 |
| ky 2.2.0 | TypeScript | 100.0% / 61.7% | 100.0% / 100.0% | 0 |
| requests 2.34.2 | Python | 98.5% / 97.6% | 99.6% / 98.9% | 0 |
| just 1.59.0 | Rust | 99.9% / 97.3% | 100.0% / 97.7% | 6 |
| immer 11.2.13 | TypeScript | 97.5% / 95.0% | 99.3% / 97.2% | 0 |
| httpx 0.29.0 | Python | 72.2% / 94.3% | 99.7% / 98.7% | 0 |
| axum 0.8.9 | Rust | 98.4% / 77.7% | 98.6% / 81.6% | 33 |
| impeccable 89dd7ea | Rust | 98.6% / 98.3% | 98.6% / 98.3% | 13 |
| tauri 9379ff1 | Rust | 99.1% / 89.8% | 99.1% / 89.8% | 84 |
| uv 9bf01be | Rust | 99.4% / 62.9% | 99.6% / 91.1% | 2,412 |
| lua 5.4.7 | C | | 100.0% / 99.7% | 0 |
| leveldb 1.23 | C++ | | 100.0% / 99.8% | 0 |
| moshi 2.0.0-alpha.1 | Kotlin | | 99.9% / 96.1% | 0 |
| swift-argument-parser 1.7.2 | Swift | | 100.0% / 95.7% | 0 |
| zlib 1.3.1 | C | 95.4% / 94.6% | 100.0% / 94.6% | 0 |
| ninja 1.12.1 | C++ | 99.1% / 88.8% (7 unlabelled) | 100.0% / 91.8% | 0 |
| kotlinpoet 2.4.0 | Kotlin | 95.9% / 90.5% (1 unlabelled) | 99.8% / 95.2% | 0 |
| Ink 0.6.0 | Swift | 100.0% / 99.0% | 100.0% / 99.0% | 0 |
| rack 3.2.9 | Ruby | 95.2% / 5.4% (3,191 unlabelled) | 100.0% / 97.1% | 0 |
| monolog 3.13.0 | PHP | 98.7% / 31.4% (762 unlabelled) | 100.0% / 100.0% | 0 |
| liquid 5.14.0 | Ruby | 99.6% / 74.9% (1 unlabelled) | 100.0% / 98.9% | 0 |
| Slim 4.16.0 | PHP | 100.0% / 100.0% | 100.0% / 100.0% | 0 |

What the first runs on the four new holdouts found, each fixed by a rule
of the language with a failing test first, none by anything named after
the repository:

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
