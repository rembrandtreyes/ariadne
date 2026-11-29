# Agent benchmark results

Raw results of the runs described in [`../README.md`](../README.md). They
are a record, not yet a comparison to quote: the method's limits are listed
there, and Ariadne's tool surface is about to change.

| Path | What |
|---|---|
| `ledger.json` | Every headless agent run made, in order |
| `index-log.json` | How each arm's index build went, per repository |
| `pilot/`, `pilot-2/` | Five plumbing runs on one task; in no result |
| `run-1/` | 152 runs: 19 tasks, 4 arms, 2 model tiers |
| `run-2/` | 128 runs: the 16 structural tasks again |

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
