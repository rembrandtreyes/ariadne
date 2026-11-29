# Agent benchmark: run `pilot`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 1 | 1.000 | 1.000 – 1.000 | n/a | 41,956 | 7 | 8 | 16 | 0 |
| ariadne-32 | 1 | 1.000 | 1.000 – 1.000 | n/a | 30,092 | 6 | 7 | 14 | 0 |
| codegraph | 1 | 1.000 | 1.000 – 1.000 | n/a | 49,927 | 7 | 8 | 16 | 0 |
| codebase-memory-mcp | 1 | 1.000 | 1.000 – 1.000 | n/a | 54,556 | 6 | 7 | 15 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 1 | 1.000 | 1.000 – 1.000 | n/a | 41,956 | 7 | 8 | 16 | 0 |
| ariadne-32 | 1 | 1.000 | 1.000 – 1.000 | n/a | 30,092 | 6 | 7 | 14 | 0 |
| codegraph | 1 | 1.000 | 1.000 – 1.000 | n/a | 49,927 | 7 | 8 | 16 | 0 |
| codebase-memory-mcp | 1 | 1.000 | 1.000 – 1.000 | n/a | 54,556 | 6 | 7 | 15 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne-32 | 1 | +0.000 | 0 / 0 | 1.0000 | n/a | n/a |
| codegraph | 1 | +0.000 | 0 / 0 | 1.0000 | n/a | n/a |
| codebase-memory-mcp | 1 | +0.000 | 0 / 0 | 1.0000 | n/a | n/a |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| axum-callers | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 30,092 | 6 | 7 | success |
| axum-callers | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 54,556 | 6 | 7 | success |
| axum-callers | haiku | codegraph | 1.00 | 7/7 found, 7 given | 49,927 | 7 | 8 | success |
| axum-callers | haiku | grep | 1.00 | 7/7 found, 7 given | 41,956 | 7 | 8 | success |
