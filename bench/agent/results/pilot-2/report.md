# Agent benchmark: run `pilot-2`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne-32 | 1 | 1.000 | 1.000 – 1.000 | n/a | 28,821 | 6 | 7 | 16 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne-32 | 1 | 1.000 | 1.000 – 1.000 | n/a | 28,821 | 6 | 7 | 16 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne-32 | 0 | n/a | 0 / 0 | n/a | n/a | n/a |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| axum-callers | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 28,821 | 6 | 7 | success |
