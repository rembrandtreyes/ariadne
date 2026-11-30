# Scale benchmark

Measures Ariadne on three pinned repositories of increasing size.

```bash
bench/scale/run.sh                         # all three; prints a table
bench/scale/run.sh --repos small --runs 5
bench/scale/run.sh --json report.json
```

Needs `cargo`, `git` and `python3`. Checkouts are cached under
`bench/agent/.cache/repos/`; the largest is about 500 MB.

## Repositories

Shared with the agent benchmark (`bench/agent/repos.json`).

| Size | Repository | Tracked files |
|---|---|---|
| Small | axum 0.8.9 | 490 |
| Medium | django 6.1.3 | 7,085 |
| Large | rust-lang/rust 1.100.1 | 63,255 |

## What is measured

| Column | How |
|---|---|
| Cold index | `ariadne index .` with no database present. Median of `--runs` runs (default 3), wall clock |
| Peak memory | Highest resident set size of the index process over those runs |
| Database | Size of `.ariadne.db` after a WAL checkpoint |
| One-file re-index | `ariadne watch` running; one source file gets a blank line appended. Time from the watcher picking the change up to the index being consistent again. The debounce delay (500 ms by default) is not included |
| Server start | `ariadne serve` spawned until it answers `initialize` |
| Query p50, p95 | 180 `tools/call` requests over stdio to one server, with the tools it offers by default: `explore` and `impact` for each of 60 functions sampled evenly from the index (`--samples`), and `trace` from each to the next. Nearest-rank percentiles over all 180. The first call includes whatever the server loads lazily. A call that fails, or a tool that answers with an error, stops the run |

The JSON report adds per-tool percentiles, the maximum, the edited file, and
the counts of files, symbols and call sites indexed.

## Reading the numbers

- Times are from one machine and move with its load; the table in the
  repository README names the date and the machine.
- The one-file re-index re-resolves every call in the repository, so it
  grows with repository size, not with the size of the edit.
- Files Ariadne skips are not in the totals: a file that nests more than
  1,000 levels deep, or is not valid UTF-8, is left out with a warning.
