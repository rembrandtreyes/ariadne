# Agent benchmark

Measures what a coding agent gains from a code-graph MCP server: how often
its answers about callers, impact and call paths are right, and what they cost.

```bash
bench/agent/run.sh --run-id my-run      # prepare, run every agent, report
bench/agent/run.sh --compare run-1 run-2
python3 bench/agent/keys.py check       # recompute the text-derived keys
python3 bench/agent/resolved.py check   # recompute the compiler-derived keys
```

Needs `cargo`, `git`, `python3`, `node`/`npm` and a logged-in `claude` CLI.
A full run is 152 headless agent runs. Checkouts, tools and indexes are
cached under `bench/agent/.cache/`.

Everything on this page was fixed before the first measured run. Five
pilot runs on one task (`results/pilot`, `results/pilot-2`) checked the
plumbing first. They showed the deferral described below, which is why
`ToolSearch` is offered; nothing else changed after them, and they are in
no result.

## What is run

One headless agent per combination of arm, task and model tier:

```
claude -p <prompt> --model <tier> --tools Read,Grep,Glob,ToolSearch
       --strict-mcp-config --mcp-config <the arm's server, or none>
       --setting-sources "" --disable-slash-commands --max-turns 40
```

The agent starts in a checkout of the repository with the arm's index
already built. It cannot run commands or edit files. A run is cut off after
40 turns or 15 minutes and scores what it answered, or zero.

`ToolSearch` is the client's own tool for loading MCP tools it has not
put in the prompt. The CLI defers a server's tools when there are many of
them: of the three servers here, only Ariadne's 32 are deferred. Offering
`ToolSearch` to every arm keeps them reachable, as they are for anyone
running the CLI with its defaults.

### Arms

| Arm | Tools |
|---|---|
| `grep` | Read, Grep, Glob, ToolSearch |
| `ariadne-32` | The same, plus Ariadne's earlier 32 tools (`ariadne serve --tools legacy`) |
| `ariadne` | The same, plus Ariadne's default four tools (added for the surface gate) |
| `codegraph` | The same, plus CodeGraph 1.6.5 (`codegraph serve --mcp`) |
| `codebase-memory-mcp` | The same, plus codebase-memory-mcp 0.12.1 |

Every arm gets the same prompt. A graph server influences the agent only
through what it sends over MCP: its instructions and tool descriptions. No
arm has a `CLAUDE.md` section, hook or skill, although some of these tools
ship installers that add them.

### Repositories

Pinned in `repos.json`. None was used to develop Ariadne's resolver.

| Size | Repository | Tracked files |
|---|---|---|
| Small | axum 0.8.9 (Rust) | 490 |
| Medium | django 6.1.3 (Python) | 7,085 |
| Large | rust-lang/rust 1.100.1 (Rust) | 63,255 |

### Model tiers

`haiku` and `sonnet`, as the CLI resolves them on the day; each run records
the model that served it.

### Tasks

Nineteen, in `tasks.json`, in two tracks. The `unique` track has five tasks
per repository. The `typed` track has four more on the small repository; it
was added after the first run and is described under *Amendment* below.

| Type | Question | Scored by |
|---|---|---|
| `callers` | Which functions directly call `X`? | F1 against the key |
| `impact` | Which functions call `X`, or call a caller of `X`? | F1 |
| `tests` | Which test functions reach `X` in at most two calls? | F1 |
| `path` | Give a chain of calls from `A` to `B` | 1 if every hop is a real call, else 0 |
| `string` (control) | Which file contains this exact text? | 1 if the file is right, else 0 |

The first four are the structural tasks. The control is a question a graph
should not help with.

## Answer keys

`keys.py` derives every key from the source text. No tool under test takes
part, Ariadne included.

It reads each source file into function definitions and the names each one
calls (Python's `ast` for Python; for Rust, a scan of the text with comments
and literals blanked). A name **defined exactly once in the repository** can
be followed without type resolution: every `name(` is a call of that one
definition. Tasks are built only on such names, and a two-hop task only
where every intermediate caller is uniquely named too.

Targets are not chosen by hand. `keys.py propose` filters uniquely named,
non-test functions by fixed size criteria (for example 6 to 20 direct
callers in at least 3 files) and orders the survivors by a hash of
repository, task type and name. The task takes the first in that order.
Each chosen key was then read against the source by hand, and on the small
repository checked against a rust-analyzer index. `tasks.json` records, per
task, what that review found.

This choice favours grep: a uniquely named function is the easy case for
text search, and questions where names collide are left out because their
keys would need a compiler. The benchmark therefore understates what a
graph adds on ambiguous names, and says nothing about it.

## Amendment after run 1: the typed track

The first run, on the fifteen `unique` tasks, came out as the paragraph
above feared. The grep-only agent scored 0.93 on structural tasks, and 1.00
on every task of the large repository. No arm could be told from another,
and no tool could have been: with grep-only missing only three of 24
task-and-tier pairs, even a perfect arm cannot reach p < 0.05. Agents with
a graph server almost never called it.

So before the second run, four tasks were added where text is not enough:
the target's name is defined more than once in the repository, and which
definition a call reaches depends on types.

- **Keys** come from a compiler index of the pinned checkout
  (`rust-analyzer scip`), read by `resolved.py`. The index is the one that
  confirmed the `unique` keys on this repository.
- **Targets** are taken the same way as before: `resolved.py propose`
  filters inherent methods and free functions whose name collides, by fixed
  size criteria, and orders them by hash. A target called from a
  `macro_rules!` body is left out, because the compiler index does not
  attribute such a call to the functions the macro generates. One target
  serves one task. Each key was then read against the source.
- **Only the small repository** has a compiler index: rust-analyzer does
  not fit rust-lang/rust on the benchmark machine, and scip-python
  mis-resolves star re-exports (`bench/oracle/README.md`).
- **Nothing was run on a candidate before it was fixed**: no arm, Ariadne
  included, was queried about these targets until `tasks.json` held them.
- The `tests` task names the attribute forms that mark a test. The
  `unique` track's wording, "functions marked `#[test]`", was read
  literally by one model on a repository whose tests use `#[tokio::test]`;
  it stays as it was for comparability.
- To stay inside the run budget, the second run repeats structural tasks
  only (`harness.py run --structural-only`). The control tasks scored 1.00
  in every arm in run 1.

Reports give the two tracks separately and together. Structural accuracy,
wherever a single figure is quoted, is over all structural tasks of both
tracks.

## The surface gate

Ariadne's default tool surface changed after the two runs above: four
tools in place of 32. The arm `ariadne` runs the new surface; `ariadne-32`
is the old one, now behind `ariadne serve --tools legacy`. Fixed before the
new arm's first run:

```bash
python3 bench/agent/harness.py run --run-id run-3 --arms ariadne --structural-only
python3 bench/agent/harness.py gate --arm ariadne --run run-3 --baseline run-1 run-2
```

The gate passes when all of these hold, and exits non-zero otherwise:

1. **Accuracy.** Over the structural tasks, paired by task and tier, the
   arm's mean score is above grep-only's and the two-sided sign-flip
   permutation test gives p < 0.05. Grep-only's score for a pair is the
   mean of its scores in the baseline runs.
2. **Cost.** On the medium repository, and on the large one, the arm's
   median billed tokens per structural run are no higher than grep-only's
   over the baseline runs.
3. **Surface.** The arm's server lists at most 5 tools, and their
   definitions are at most 4,000 bytes as sent. (The limit was 4,096 when
   this was written; it was tightened before the second run so that "4 KB"
   holds under either reading.)

At most two iterations of the surface are measured this way; each is a run
of its own and both are reported.

### Outcome: the accuracy check is not met

Both runs are of the 16 structural tasks on both tiers (32 runs each,
`--structural-only`); the control tasks do not enter the gate and were not
run for this arm.

| | Run 3 (iteration 1) | Run 4 (iteration 2) |
|---|---|---|
| Structural accuracy, arm against grep-only | 0.946 against 0.913 | 0.930 against 0.913 |
| Pairs better / worse, of 32 | 6 / 2 | 5 / 2 |
| p (two-sided sign-flip) | 0.22 | 0.53 |
| **Accuracy above grep-only, p < 0.05** | **not met** | **not met** |
| Median billed tokens, medium repository | 25,566 against 51,287 | 26,521 against 51,287 |
| Median billed tokens, large repository | 25,991 against 36,067 | 26,065 against 36,067 |
| Tokens no higher | met | met |
| Tools / bytes of definitions | 4 / 3,840 | 4 / 3,990 |
| At most 5 tools in 4 KB | met | met |

What the runs do show:

- **The agent now uses the tools.** It called an Ariadne tool in 32 of 32
  runs in each run, against 0 of 70 with the 32-tool surface, and finished
  in a median of 3 turns against grep-only's 7.
- **It spends about half the tokens of grep-only** on the medium repository
  and about 70% on the large one, at an accuracy that is not lower.
- **28 of 32 answers were exactly right in each run.** Grep-only was exactly
  right, in both baseline runs, on 24 of the 32 pairs. That leaves 8 pairs
  on which an arm can do better, and a sign-flip test over that few needs
  nearly every one to go the same way.

What each iteration was, and what it changed:

1. **Iteration 1 (run 3).** Four tools, with descriptions and server
   instructions that say which questions to bring to them before Grep. A
   first two-run probe with understated descriptions saw neither model call
   a tool; that wording was replaced before the run.
2. **Iteration 2 (run 4).** In run 3 every "which tests" question was asked
   with no depth limit, and the answer was copied whole: tests three calls
   away were listed for a question about two. `tests` became groups by
   distance, tests with an unlinked call became a marked group, and an
   answer that reaches past direct callers now says how to read distance. A
   four-run probe of the grouping alone showed no change; the note on
   reading was added after it, and run 4 measured the result with no
   further probe. It fixed one pair (`django-tests`, haiku) and another
   went the other way (`axum-tests`, haiku, 1 of 5 tests given).

The two runs differ from each other by 0.016, as much as run 4's whole
margin over grep-only: at this sample size the margin is inside the noise.

`ceiling.py` scores what the tools themselves answer for each task, with no
agent and at no cost in agent runs. One call answers 14 of the 16 tasks
exactly from linked calls alone, and `django-callers` exactly once the
possible callers of a name defined once are counted. The sixteenth,
`axum-tests-typed`, scores 0.73, with its three other tests listed as
possible. The gap between that and the agent runs is
how agents read the question and the answer, not what the index holds.

## Amendment after run 4: the hard track

The accuracy check cannot be met on the sixteen tasks above for a reason
the outcome names: grep-only is exactly right on 24 of the 32 pairs. On
2026-11-29 the repository's owner chose to add harder tasks and measure
again, and raised the limit on headless runs from 400 to at most 650. This
section fixes how, and was committed before any repository was chosen or
any run made.

**Ariadne is frozen.** The indexer and the tools stay as they are at commit
`47cc57a` until the gate below has been evaluated. Nothing found on the new
repositories is fixed before then.

**Repositories.** Three, in Rust: `resolved.py` builds compiler keys with
rust-analyzer only (see the first amendment for why not Python; there is no
text reader for TypeScript). They are taken from the list of the most
starred Rust repositories on GitHub as published at
`github.com/EvanLi/Github-Ranking`, `Top100/Rust.md`, read on 2026-11-29,
going down it in order and skipping a repository when:

1. it is already pinned here or in `bench/oracle/` (rust-lang/rust,
   ripgrep, fd);
2. it tracks fewer than 300 or more than 1,500 `.rs` files, or `.rs` files
   are less than half of its tracked source files (`.rs`, `.ts`, `.tsx`,
   `.js`, `.py`, `.go`, `.c`, `.cc`, `.cpp`, `.zig`, `.swift`, `.kt`,
   `.java`, `.dart`): too little code has few colliding names, too much
   does not fit rust-analyzer on the benchmark machine, and a mixed
   repository is not a Rust code base;
3. `rust-analyzer scip .` does not finish on the benchmark machine within
   30 minutes;
4. the rule below yields fewer than three targets in it.

Each is pinned at the head of its default branch on the day. The log of the
selection, with every skip and its reason, is `results/hard-track.json`.

**Targets.** `resolved.py propose --hard` lists them. A candidate is an
inherent method or a free function, outside test code, whose name is
defined at least three times in the repository and which is not called from
a `macro_rules!` body. What makes it hard for text search is fixed here,
before any tool is asked about it:

| Task | The target has |
|---|---|
| `callers` | 10 to 40 callers by the compiler, in at least 4 files; and at least twice as many functions call something of that name, by text, as call this definition |
| `impact` (every function that can reach it) | 3 to 15 direct callers and 20 to 80 functions in all, more than are within two calls |
| `tests` | 8 to 40 test functions within two calls, more than call it directly |

Candidates are ordered by hash, as before. Each repository gives its first
three `callers`, two `impact` and one `tests` targets; one target serves
one task. The questions are worded as on the typed track. A sample of each
key is read against the source before the run; a key found wrong drops its
target and the next candidate in order takes its place, and the log says so.

**No arm, Ariadne included, is queried about a target before `tasks.json`
holds it.**

*What the rules gave* (`results/hard-track.json` has every step):

- **Repositories:** `pbakaus/impeccable` (rank 6, 552 Rust files),
  `tauri-apps/tauri` (rank 7, 337) and `astral-sh/uv` (rank 12, 772).
  Skipped on the way for the compiler index: `rustdesk/rustdesk` (a
  workspace member depends on a git submodule) and `ruvnet/RuView` (no
  Cargo workspace at its root, so the index is empty). The indexer is the
  stable toolchain's rust-analyzer, called by its path for every
  repository; through rustup's proxy a repository that pins its own
  toolchain is handed that toolchain's, which need not have one. rustup
  updated that toolchain from 1.97.0 to 1.100.1 while the first indexes
  were building: impeccable's was started under 1.97.0, tauri's and uv's
  were built by 1.100.1.
- **Fourteen tasks:** five in impeccable, three in tauri, six in uv. tauri
  has two `callers` candidates and no `impact` candidate; impeccable has
  one `impact` candidate.
- **One more exclusion, found by reading the keys.** In uv the compiler
  index names `uvx.rs::run` as a caller of `Cache::root`, where `lib.rs::run`
  calls it: the package's library and its binaries define `run` under one
  symbol. A target whose key rests on a symbol defined in more than one
  place is now left out, and the next candidate in order took the place of
  five targets. The four typed tasks on axum were checked for the same:
  their keys do not change.
- Every one of the 250 key entries is a function of the named file, and
  every caller in a `callers` key holds a call by that name.

**Runs.** `run-5` runs `grep` and `ariadne` on the new tasks, both tiers.
`codegraph` and `codebase-memory-mcp` run on them afterwards; they do not
enter the gate.

**The gate is evaluated once**, over every structural task, old and new:

```bash
python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5 --baseline run-1 run-2 run-5
```

A pair is a task and a tier. The arm's score for a pair is its mean over
the runs named with `--run` that hold it; grep-only's is its mean over the
runs named with `--baseline` that hold it. The three checks are those of
the surface gate. The token check keeps to the medium and the large
repository; the new repositories are small.

### Outcome: the accuracy check is still not met

The command above, run once, prints and exits 1:

| Check | Result | Measured |
|---|---|---|
| structural accuracy above grep-only, p < 0.05 | FAIL | 0.924 against 0.918 over 60 pairs; mean difference +0.006, 11 better, 7 worse, p = 0.7643 |
| median billed tokens no higher, medium | PASS | 26,521 against 51,287 |
| median billed tokens no higher, large | PASS | 26,065 against 36,067 |
| at most 5 tools in at most 4 KB | PASS | 4 tools, 3,990 bytes |

**The harder tasks did not separate the arms on accuracy. They separated
them on cost.** On the 14 hard tasks (run 5, 28 runs per arm):

| Arm | Accuracy | Exactly right | Median tokens | Median turns | Used its graph tool |
|---|---|---|---|---|---|
| `grep` | 0.924 | 15 | 116,112 | 15 | |
| `ariadne` | 0.918 | 18 | 31,009 | 3 | 28 of 28 runs |
| `codegraph` | 0.883 | 14 | 151,419 | 14 | 16 of 28 |
| `codebase-memory-mcp` | 0.887 | 15 | 112,666 | 13.5 | 4 of 28 |

Over all 60 pairs, Ariadne against grep-only:

- **Accuracy is the same.** The mean difference is +0.006, with a 95%
  bootstrap interval of -0.017 to +0.036. Ariadne is exactly right on 46
  pairs, grep-only on 39.
- **Tokens are lower in 56 of 60 pairs**, at a median of 44% of
  grep-only's: 53% to 72% on the first three repositories, 20% to 31% on
  the three of the hard track. Median turns are 3 against 9.
- **A text-searching agent gets these questions right.** Names defined up
  to 38 times, most textual matches belonging to other definitions,
  closures of 50 functions: grep-only still scores 0.92. It pays for it in
  turns.

Where Ariadne's 14 imperfect pairs come from:

- **6: the index.** On tauri two `callers` answers list five callers the
  compiler does not; on impeccable one misses three of twelve. These
  repositories were never measured against the oracle, and nothing was
  fixed before the run.
- **6: the question's scope.** Every "which tests" question is asked with
  no depth limit; where tests exist more than two calls away they are
  listed too. Once that is 378 tests for a key of 14. Grep-only does the
  same on the same tasks.
- **2: other slips of the model.** One answer kept one test of five; one
  added six functions after a search of its own.

With no agent, the frozen tools answer 11 of the 14 hard tasks exactly in
one call and the other three at 0.80 to 0.86 (`ceiling.py`).

## The gate, as restated

On 2026-11-29, with the outcome above in hand, the repository's owner
restated the gate: **no less accurate than grep-only, at no more than 60%
of its tokens.** The claim that Ariadne makes an agent's answers more
accurate is dropped; nothing here supports it.

```bash
python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5 \
    --baseline run-1 run-2 run-5 --criterion not-lower
```

prints, and exits 0:

| Check | Result | Measured |
|---|---|---|
| structural accuracy not below grep-only | PASS | 0.924 against 0.918 over 60 pairs; mean difference +0.006, 95% interval -0.018 to +0.037 |
| billed tokens at most 60% of grep-only's | PASS | median 44% of grep-only's over 60 pairs; lower in 56 |
| median billed tokens no higher, medium | PASS | 26,521 against 51,287 |
| median billed tokens no higher, large | PASS | 26,065 against 36,067 |
| at most 5 tools in at most 4 KB | PASS | 4 tools, 3,990 bytes |

What the two new checks mean:

- **Not below.** Over the paired score differences, the mean is not below
  zero and the lower end of its 95% bootstrap interval is no more than
  0.02 below zero.
- **At most 60% of the tokens.** Per pair, the arm's billed tokens over
  grep-only's; the median of those ratios is at most 0.60.

Both were written after the data they are checked on, and the 0.02 margin
was set with the interval's lower end, -0.018, in view. A reader who wants
a test fixed in advance has one: the original check, which the same
command without `--criterion` still evaluates, and which is not met.

## The edit track

The tracks above ask questions. This one asks for a change, and measures
what a pre-edit hook is for: **when an agent renames a function, does it
leave callers behind, and does telling it the callers at the moment of the
edit help?**

This section was written and committed before any run of the track.

### Tasks

Eight renames, in the four Rust repositories that have compiler-keyed
`callers` tasks: axum, impeccable, tauri and uv. The targets are the first
two such tasks of each repository in `tasks.json`, a rule fixed before
anything was run. Each target is an inherent method or a free function
whose name other functions share, so finding its callers by name alone
finds the wrong ones too.

| Task | Rename | Lines with a reference | Lines of namesakes |
|---|---|---|---|
| axum-callers-typed-1 | `Router::into_make_service_with_connect_info` | 9 | 13 |
| axum-callers-typed-2 | `Router::nest_service` | 14 | 2 |
| impeccable-callers-hard-1 | `read_json` (crate `context`) | 28 | 44 |
| impeccable-callers-hard-2 | `num` (crate `comp-verbs`) | 32 | 127 |
| tauri-callers-hard-1 | `Window::label` | 9 | 209 |
| tauri-callers-hard-2 | `Webview::label` | 11 | 203 |
| uv-callers-hard-1 | `ProjectWorkspace::workspace` | 22 | 859 |
| uv-callers-hard-2 | `DistExtension::from_path` | 25 | 93 |

`python3 bench/agent/edits.py tasks` prints the table from the compiler
index.

The agent is told: rename the function defined at this file and line to
`<name>_renamed`, update every place that refers to it, leave other
functions of the same name and the code that refers to them alone, change
nothing else, build and run nothing. It has `Read`, `Grep`, `Glob` and
`Edit`, and no shell.

### Arms

Two, the same but for one thing.

| Arm | What the agent has |
|---|---|
| `hook-off` | The built-in tools and Ariadne's four MCP tools. |
| `hook-on` | The same, and the pre-edit hook that `ariadne install --hook` writes: before each edit, `ariadne hook pre-edit` is given the edit and may add the callers of the functions it touches to the agent's context. |

Each run works in its own copy of the pinned checkout, indexed beforehand
by the binary under test. Both model tiers run every task in both arms:
8 x 2 x 2 = 32 runs. A probe of at most four runs comes first, to see that
the hook runs in a headless session and that a diff is scored; it is kept
under its own run id and is not part of the gate.

### Key and scoring

The key is the compiler's: rust-analyzer's index of the pinned checkout,
read by `edits.py`. Of every place the target's name is written:

- a **reference** is one the compiler resolves to the target, other than
  its definition;
- a **namesake site** is one it resolves to anything else.

A line holding both is not judged, and neither is a namesake line that
also holds an occurrence of the name the compiler left unresolved, which
could be either (96 lines, in tauri and uv).

After a run, `git diff -U0` of the agent's copy is read. A line counts as
renamed when the diff replaces it with a line that holds the new name;
within a hunk that keeps its length, lines pair in order, and a hunk that
changes its length is read whole.

- **Missed**: a reference whose line was not renamed. With the definition
  renamed, each is a compile error.
- **Wrong**: a namesake site whose line was renamed.

### Gate

Fixed before the run:

```bash
python3 bench/agent/edits.py gate --run-id edit-1
```

exits 0 when, over the task-and-tier pairs that finished in both arms,
**the hook-on arm misses fewer references in total than the hook-off
arm**. Equal is not fewer.

Printed beside it and not part of the verdict: how many pairs went each
way, a two-sided sign-flip permutation test on the paired differences,
wrongly renamed namesakes per arm, and in how many runs the hook had
anything to say. Every pair counts, whether or not the hook spoke in it.
With 16 pairs and one run per combination, a difference can pass the gate
and still not be distinguishable from chance; the p-value is there so a
reader can tell.

### Outcome of the first run: not met

`edit-1`, 32 runs, 2026-11-29:

```bash
python3 bench/agent/edits.py gate --run-id edit-1
```

| Check | Result | Measured |
|---|---|---|
| fewer missed references with the hook on | FAIL | 0 against 0 of 300 per arm; fewer in 0 pairs, more in 0, p = 1.0000 |

| Arm | Runs | References | Missed | Wrongly renamed | Median tokens | Median turns |
|---|---|---|---|---|---|---|
| `hook-off` | 16 | 300 | 0 | 0 | 158,326 | 31.5 |
| `hook-on` | 16 | 300 | 0 | 0 | 179,012 | 33.0 |

Neither arm left a reference behind in any run, on either model tier, so
there was nothing for the hook to reduce. The hook ran in all 16 of its
runs and had callers to report in all 16; what it changed was the cost,
13% more tokens at the median.

One correction to the scoring was made after this run, to the count that
is not part of the gate. The first scoring called a rename *wrong* on any
line that held a namesake. Four such counts per arm came back, all on the
same two lines of tauri, and on reading them all were right: the line
held a namesake and a call to the target inside a closure, which the
compiler index had left unresolved. A namesake line with an occurrence
the compiler does not resolve is now unjudged (`KEY_VERSION` 2,
`test_edits.py`), the saved diffs were judged again (`edits.py rescore`),
and the table of tasks above carries the corrected counts. References and
misses are as they were.

### Second and third run, fixed before either

The first run told the agent to "update every place that refers to it".
That sentence asks for the very thing the hook is there to bring to mind,
so the run could not show whether the hook does. Two further runs are
fixed here, before either is made, each changing one thing for both arms:

1. **`edit-2`, the request as a person would type it.** The whole task is
   one sentence: *Rename the function `f` that is defined in `file` at
   line `n` to `f_renamed`.* Nothing about callers, namesakes or what to
   leave alone. Tasks, arms, tools, key, scoring and gate are those of
   the first run.

   ```bash
   python3 bench/agent/edits.py run --run-id edit-2 --wording bare
   python3 bench/agent/edits.py gate --run-id edit-2
   ```

2. **`edit-3`, only if `edit-2` does not meet the gate: the same bare
   request, and no Ariadne MCP tools in either arm** (`--no-tools`), so
   the hook is all of Ariadne the agent has.

The gate is met by the first of these runs in which the hook-on arm
misses fewer references than the hook-off arm. If neither does, it is not
met, and this file will say so. Each run's outcome is added below as it
is, whichever way it goes.

### Outcome of the second run: not met

`edit-2`, 32 runs, 2026-11-29, the bare request:

```bash
python3 bench/agent/edits.py gate --run-id edit-2
```

| Check | Result | Measured |
|---|---|---|
| fewer missed references with the hook on | FAIL | 0 against 0 of 300 per arm; fewer in 0 pairs, more in 0, p = 1.0000 |

| Arm | Runs | References | Missed | Wrongly renamed | Median tokens | Median turns |
|---|---|---|---|---|---|---|
| `hook-off` | 16 | 300 | 0 | 0 | 169,977 | 30.5 |
| `hook-on` | 16 | 300 | 0 | 0 | 195,372 | 29.5 |

Asked in one sentence and told nothing about callers, the agent still
found and renamed every reference in every run, with the hook and without
it. The hook again cost more, 15% at the median.

### Outcome of the third run: met, on three runs

`edit-3`, 32 runs, 2026-11-29, the bare request with no Ariadne MCP tools
in either arm:

```bash
python3 bench/agent/edits.py gate --run-id edit-3
```

| Check | Result | Measured |
|---|---|---|
| fewer missed references with the hook on | PASS | 11 against 23 of 300 per arm; fewer in 2 pairs, more in 1, p = 0.7500 |

| Arm | Runs | References | Missed | Wrongly renamed | Runs with a miss | Median tokens | Median turns |
|---|---|---|---|---|---|---|---|
| `hook-off` | 16 | 300 | 23 | 0 | 2 | 125,577 | 25.5 |
| `hook-on` | 16 | 300 | 11 | 0 | 1 | 164,668 | 28.5 |

The gate is met as it was fixed: fewer references missed in total with
the hook on. Read it for what it is:

- **Every miss is a whole run.** In three of the 32 runs the smaller
  model renamed the definition and stopped, leaving every caller. Two of
  those runs were without the hook (axum, 9 and 14 references), one with
  it (tauri, 11). The other 29 runs missed nothing, and the larger model
  missed nothing in any run of any of the three.
- **Three runs are not a measurement of an effect.** The paired test
  gives p = 0.75. With one run per combination, the difference between
  23 and 11 cannot be told from chance.
- **What the hook did in those three.** In the two runs without it, the
  agent never looked for callers. Of the two matching runs with it, in
  one the agent renamed the definition, read the hook's list of callers
  and went on to rename them; in the other it had set out to update the
  callers before the hook said anything. In the one run the hook arm
  lost, the hook had spoken as well: the agent searched, found some forty
  `.label()` calls it could not tell apart by text, and stopped, saying
  the rename was unfinished.
- **The hook costs tokens**: 31% more at the median here, 13% and 15% in
  the two runs before.

Taken together, over 96 runs: with Ariadne's MCP tools at hand, no
reference was missed with the hook or without it (0 of 600 each way), and
the hook only added cost. Without the tools, three runs in 32 left the
callers behind, two of them without the hook and one with it.

### Limits of this track

- Scoring is by line, from the diff. Nothing is compiled, so a rename done
  some other valid way (a re-export under the old name, say) is scored as
  misses.
- References the compiler index does not hold, such as code behind a
  feature that is off, are not counted for or against either arm.
- Rust only, eight tasks, one run per combination.

## A caller left behind

The edit track asks whether an agent misses callers. This asks the other
half: when a caller is missed, does `ariadne check` say so? No agent is
run and nothing is sampled by hand.

```bash
python3 bench/agent/leftbehind.py run
python3 bench/agent/leftbehind.py complete
python3 bench/agent/leftbehind.py report
```

For each of the eight renames above, the rename is made in full from the
compiler's key. Then six of its references, spread evenly over the sorted
list, are each in turn put back as they were, alone, and
`ariadne check --diff HEAD` is run on that tree. A reference counts as
caught when the verdict is BLOCK and a `broken-callers` finding names the
function the reference is written in (the compiler's enclosing function).
A reference outside any function, such as a `use` line, has no function to
name; it counts when the finding names its file and line. That second
clause was added after the first run, when the check came to report
imports; the report prints the count by the first clause alone as well.

| Rename | References | Left behind, one at a time | Caught | The finished rename |
|---|---|---|---|---|
| `into_make_service_with_connect_info` (axum) | 9 | 6 | 6 | PASS, no caller named broken |
| `nest_service` (axum) | 14 | 6 | 6 | PASS, no caller named broken |
| `read_json` (impeccable) | 28 | 6 | 6 | WARN, no caller named broken |
| `num` (impeccable) | 32 | 6 | 6 | WARN, no caller named broken |
| `label` (tauri) | 9 | 6 | 6 | PASS, no caller named broken |
| `label` (tauri) | 11 | 6 | 6 | PASS, no caller named broken |
| `workspace` (uv) | 22 | 6 | 6 | PASS, no caller named broken |
| `from_path` (uv) | 25 | 6 | 6 | WARN, no caller named broken |

Caught 48 of 48. Of the 46 that are calls written inside a function, 46;
the 2 that are not are `use` lines, and both were caught. By the first
clause alone, 46 of 48.

The first run caught 44 of 48, and what it missed is fixed, with tests:

- **Two calls** in `Score::to_json`, inside a
  `json!({ "overall": num(self.overall), … })` body. Such a body is no Rust
  expression, so the index recorded the macro and not the calls in it. It
  now reads a JSON object or array in a macro value by value, each value as
  the expression it is (`calls_inside_a_json_body_…` in
  `tests/test_resolve_rust.rs`).
- **Two `use` lines** naming the function. The rule was about calls; it now
  also reports an import that reached the function before the change and
  reaches nothing after it (`a_use_left_behind_…` in `tests/test_check.rs`).
  In impeccable that took a second fix: the index read `crate::` in a `use`
  as the repository's `src/`, not the `src/` of the crate the file is in,
  so in a workspace such an import never reached its function
  (`tests/test_rust_imports.rs`).
- **The finished rename** is the control for false alarms. A rename made
  from the compiler's key alone is not finished: that index stops short of
  examples outside the workspace, of some macro arguments and of lines it
  leaves unresolved, and the check rightly names callers there. So the
  control uses the complete renames an agent made (`edit-2`, hook off,
  the larger tier), in which the scorer found nothing missed. On none of
  the eight did the check name a broken caller. The three WARN verdicts
  are all `parse-errors`: a changed file holds syntax the Rust grammar
  does not parse, as it did before the change.

This measurement found two defects in `ariadne check`, both fixed, with
tests, before the figures above were taken:

- a caller that also called a *namesake* of the renamed method on a value
  of unknown type was reported as broken
  (`a_caller_that_also_calls_a_namesake_…` in `tests/test_check.rs`);
- the signature rule compared a function with another of the same
  qualified name in the same file, and warned of changes that were not
  there (`functions_that_share_a_name_…`).

Limits: renames only, Rust only, six references per rename, and a
reference left behind alone, which is the easiest case to see.

## Fresh code: repositories no model has read

Every repository above is public, and a model may have read it in
training. The fresh-code track asks the same questions of code that is not
published, so no answer can come from memory. Its results belong to the
repository's owner and are not published here; what is published is how
the tasks are drawn, so a run can be repeated on any repository.

**Running it on an unpublished repository.** Point `ARIADNE_BENCH_HOME` at
a directory of its own holding a `repos.json` (the repository, with a
`url` that may be a local path, its pinned `commit`, and `prepare` steps
that install its packages for the type checker) and a `tasks.json`. The
checkouts, compiler indexes, results and agent transcripts all stay in
that directory. Runs are still counted in this directory's ledger, under
the shared budget, with the repository and task left out of the entry.
`ARIADNE_BENCH_OFFLINE=1` gives every tool under test, its indexer and its
MCP server, a proxy on a closed port, so no tool can send the code it reads
anywhere; the agent keeps its own connection. Use it for any repository
whose code should not leave the machine.

    export ARIADNE_BENCH_HOME=/path/to/private-bench
    python3 bench/agent/resolved.py propose --repo NAME --fresh   # writes tasks.json
    export ARIADNE_BENCH_OFFLINE=1
    python3 bench/agent/harness.py prepare --repos NAME --arms grep ariadne
    python3 bench/agent/harness.py run --run-id fresh-1 --arms grep ariadne

**How the tasks are drawn** (JavaScript and TypeScript; fixed before the
first run of the track). An application has fewer and smaller call trees
than the libraries of the hard track, and its tests call from anonymous
callbacks (`it("…", () => …)`) that have no name to list, so:

- The pool is the functions of a module (not members of a class or an
  interface: a call through an interface resolves to the interface),
  outside test code, defined once in the compiler index, with every call
  to them outside the tests written inside a named function.
- Test code is files named `*.test.*` or `*.spec.*` and anything under a
  `__tests__`, `e2e`, `test` or `tests` directory. The question says so,
  and asks for callers outside it; the key leaves it out.
- Four callers tasks: 6 to 30 callers in 3 or more files. Two impact tasks,
  any chain: 3 to 15 direct callers, 10 to 60 in all, more than within two
  calls. Candidates are taken in the hash order of `keys.rank`.
- A named function declared inside another (`function handleSubmit` or
  `const draftOne = async (…) =>` within a component) is a function of its
  own: a call in its body is its call, not the enclosing function's. The
  compiler index gives such a function a local symbol, which the compiler
  check's model leaves out; the key's model reads it. The first key of a
  run credited those calls to the enclosing function, and both arms, in
  both tiers, named the nested function instead.
- Keys come from scip-typescript, the compiler check's indexer and version.
  A `write` entry in `repos.json` adds files the indexer needs, such as a
  project that also covers the repository's scripts; they are removed
  before any agent reads the checkout. Code outside the type checker's
  project (Deno functions, for one) is not in the key, so check by text
  search that no key function is called from there.

`test_resolved.py` checks the drawing and the keys without a compiler
index.

## What these runs do not call for

Three things other tools in this field have, which Ariadne does not, were
held back until a measurement here showed the lack of them costing
something. None did:

- **Search by meaning (embeddings).** Every arm found every string it was
  asked to find: the three control tasks scored 1.00 in all four arms and
  both tiers of `run-1`, where the Ariadne arm was the earlier 32-tool
  surface; they were not run again. None of the 14 imperfect answers of the Ariadne
  arm is a failure to find the thing asked about: 6 are index gaps in
  call resolution, 6 are the question's scope, 2 are slips of the model
  (above). The tasks name their targets, so this is no test of finding
  code from a vague description; it shows only that nothing measured here
  was lost for want of it.
- **Edges through APIs and infrastructure** (RPC and query schemas, container
  and deployment files). No task here crosses a service boundary, and no
  wrong answer traces to a missing edge of that kind. The six
  repositories are single programs; a gap would have to be shown on a
  repository of several services, which was not run.
- **A tool that renames or moves code.** With the read-only tools an agent
  renamed a function and every reference to it, among namesakes, in 64
  runs of 64, missing none of 1,200 references and renaming no namesake
  (`edit-1`, `edit-2`). A write tool could have made that cheaper, at a
  median of 158,000 to 195,000 tokens a rename; it could not have made it
  more correct. Ariadne's tools stay read-only.

## What is recorded

Per run (`results/<run>/runs.json`): the score and how it was judged, the
parsed answer, turns, tool calls by name, billed tokens, cost in USD, wall
time, the serving model, and why the run stopped. The agent's full event
stream is kept beside it under `raw/`.

**Billed tokens** are input, cache-write, cache-read and output tokens
added up, as the CLI reports them. They are billed at different rates, so
cost in USD is recorded as well.

## Statistics

- **Structural accuracy** of an arm: the mean score over its structural
  runs (16 tasks x 2 tiers = 32), with a 95% percentile bootstrap interval
  (10,000 resamples, fixed seed).
- **Against grep-only**: runs are paired by task and tier. The test is a
  two-sided sign-flip permutation test on the paired score differences
  (200,000 draws, fixed seed; exact for 16 pairs or fewer). Ties stay in.
- **Tokens**: the median billed tokens per run, per repository size.
- **Reproduction**: a second run reproduces the first when each arm's mean
  structural accuracy falls inside the first run's 95% interval.
  `run.sh --compare` prints the table and exits non-zero otherwise.

Agent runs are not deterministic. One run per combination is a small
sample; the interval says how small.

## Limits

- One agent, one CLI version, two model tiers. Other agents may use the
  same tools differently.
- Sixteen structural tasks. An effect has to be large to show.
- Twelve of them are on uniquely named functions, grep's easy case; the
  four on colliding names are all in one small Rust repository.
- The comparison tools run with default settings and no vendor prompt
  additions; their own benchmarks configure them differently.
- A tool that fails to index a repository still runs: its agent has the
  built-in tools, and whatever the server answers.
