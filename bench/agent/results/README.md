# Agent benchmark results

Raw results of the runs described in [`../README.md`](../README.md). They
are a record, not a comparison to quote: the method's limits are listed
there.

| Path | What |
|---|---|
| `ledger.json` | Every headless agent run made, in order |
| `index-log.json` | How each arm's index build went, per repository |
| `pilot/`, `pilot-2/` | Five plumbing runs on one task; in no result |
| `run-1/` | 152 runs: 19 tasks, 4 arms, 2 model tiers |
| `run-2/` | 128 runs: the 16 structural tasks again |
| `pilot-3/`, `pilot-4/` | Eight probe runs of the four-tool surface on one or two tasks; in no result |
| `run-3/` | 32 runs: the four-tool surface, first iteration, structural tasks |
| `run-4/` | 32 runs: the four-tool surface, second iteration, structural tasks |
| `run-5/` | 112 runs: the 14 hard tasks, 4 arms, 2 model tiers |
| `hard-track.json` | How the hard track's repositories and targets were chosen, step by step |

Each run directory holds `report.md` (tables), `report.json` (the same
figures), `runs.json` (one row per agent run, with its parsed answer) and
`raw/` (each agent's messages, tool calls and result, gzip-compressed).

## What the two runs show

Machine: 4 cores, 15 GB. Agent CLI 2.1.332, model tiers `haiku` and
`sonnet`. 2026-11-29.

Structural accuracy, mean over 32 runs per arm, with run 1's 95% interval:

| Arm | Run 1 | 95% interval | Run 2 | Run 2 inside it |
|---|---|---|---|---|
| `grep` | 0.903 | 0.808 – 0.977 | 0.923 | yes |
| `ariadne-32` | 0.906 | 0.818 – 0.975 | 0.860 | yes |
| `codegraph` | 0.893 | 0.798 – 0.975 | 0.897 | yes |
| `codebase-memory-mcp` | 0.878 | 0.783 – 0.964 | 0.898 | yes |

`bench/agent/run.sh --compare run-1 run-2` prints this table and exits 0.

- **No arm differs from grep-only.** The paired permutation test gives
  p between 0.16 and 0.81 for every graph arm in both runs.
- **Agents rarely call a graph tool.** Runs in which the agent called its
  graph server at least once, of 70 per arm over both runs: `ariadne-32` 0,
  `codegraph` 28, `codebase-memory-mcp` 2. The CLI defers Ariadne's 32
  tools behind `ToolSearch`, and no agent went looking for them.
- **Uniquely named targets are easy for grep-only**: 0.93 and 0.96 on that
  track, and 1.00 on every task of the large repository.
- **The colliding-name track has one hard task.** On `axum-tests-typed`
  almost every agent lists about 43 tests where 7 are within two calls of
  `MethodRouter::fallback`. Most of the extra ones call `Router::fallback`,
  a different method of the same name, which reaches the target only
  through a third call. Grep-only scores 0.99 or 1.00 on the other three
  typed tasks.

## What runs 3 and 4 show: the four-tool surface

`python3 bench/agent/harness.py gate --arm ariadne --run run-3 --baseline
run-1 run-2` (and the same for `run-4`) prints, and exits 1:

| Check | Run 3 | Run 4 |
|---|---|---|
| structural accuracy above grep-only, p < 0.05 | FAIL: 0.946 against 0.913, +0.033, 6 better, 2 worse, p = 0.2185 | FAIL: 0.930 against 0.913, +0.017, 5 better, 2 worse, p = 0.5314 |
| median billed tokens no higher, medium | PASS: 25,566 against 51,287 | PASS: 26,521 against 51,287 |
| median billed tokens no higher, large | PASS: 25,991 against 36,067 | PASS: 26,065 against 36,067 |
| at most 5 tools in at most 4 KB | PASS: 4 tools, 3,840 bytes | PASS: 4 tools, 3,990 bytes |

- **The accuracy check is not met in either run.** The arm scores above
  grep-only both times, by less than the two runs differ from each other.
- **The agent called an Ariadne tool in every run** (32 of 32, twice) and
  took a median of 3 turns; grep-only takes 7.
- **Tokens are about half of grep-only's** on the medium repository, about
  70% on the large one.
- **Where points were lost.** Three of the four imperfect answers in each
  run are on "which tests" questions: the agent asks for callers at any
  distance and lists every test it gets back, where the question is about
  two calls. On `axum-tests-typed` that gives the same 43 tests grep-only
  lists, and the same 0.28.

[`../README.md`](../README.md#outcome-the-accuracy-check-is-not-met) has
what each iteration changed.

## What run 5 shows: the hard track

Fourteen tasks on three repositories no arm had seen, chosen by rules
committed before anything was run
([`../README.md`](../README.md#amendment-after-run-4-the-hard-track)).

`python3 bench/agent/harness.py gate --arm ariadne --run run-4 run-5
--baseline run-1 run-2 run-5` prints, and exits 1:

| Check | Result |
|---|---|
| structural accuracy above grep-only, p < 0.05 | FAIL: 0.924 against 0.918 over 60 pairs, +0.006, 11 better, 7 worse, p = 0.7643 |
| median billed tokens no higher, medium | PASS: 26,521 against 51,287 |
| median billed tokens no higher, large | PASS: 26,065 against 36,067 |
| at most 5 tools in at most 4 KB | PASS: 4 tools, 3,990 bytes |

On the hard tasks alone, 28 runs per arm:

| Arm | Accuracy | Median tokens | Median turns |
|---|---|---|---|
| `grep` | 0.924 | 116,112 | 15 |
| `ariadne` | 0.918 | 31,009 | 3 |
| `codegraph` | 0.883 | 151,419 | 14 |
| `codebase-memory-mcp` | 0.887 | 112,666 | 13.5 |

- **Accuracy does not separate Ariadne from grep-only**, on easy tasks or
  hard ones.
- **Cost does.** Ariadne's runs use a median of 44% of grep-only's tokens
  over all 60 pairs, and 20% to 31% on the hard track's repositories.

## Indexing the large repository

On this machine, with a one-hour limit per index build:

| Arm | rust-lang/rust 1.100.1 (63,255 files) |
|---|---|
| `ariadne-32` | Indexed in 73 s, 2.1 GB peak |
| `codegraph` 1.6.5 | Not finished after 3,600 s; its server reports a truncated index |
| `codebase-memory-mcp` 0.12.1 | Index worker stopped at about 12 GB of memory, twice |

Both of those arms ran the large-repository tasks anyway, as the method
says, with whatever their servers could answer. A machine with more memory
or a longer limit may index them; these are not statements about the tools
in general.
