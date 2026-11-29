# Agent benchmark: run `run-4`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 32 | 0.930 | 0.848 – 0.996 | n/a | 26,065 | 2 | 3 | 9 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 16 | 0.868 | 0.733 – 1.000 | n/a | 25,448 | 2 | 3 | 9 | 0 |

## Medium repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 8 | 0.982 | 0.946 – 1.000 | n/a | 26,521 | 2 | 3 | 8 | 0 |

## Large repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 8 | 1.000 | 1.000 – 1.000 | n/a | 26,065 | 2 | 3 | 10 | 0 |

## Tasks on uniquely named functions (keys from text)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 24 | 0.966 | 0.905 – 1.000 | n/a | 25,843 | 2 | 3 | 9 | 0 |

## Tasks on colliding names (keys from the compiler)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 8 | 0.820 | 0.550 – 1.000 | n/a | 28,479 | 2 | 3 | 13 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne | 0 | n/a | 0 / 0 | n/a | n/a | n/a |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| axum-callers | haiku | ariadne | 1.00 | 7/7 found, 7 given | 25,486 | 2 | 3 | success |
| axum-callers | sonnet | ariadne | 1.00 | 7/7 found, 7 given | 22,676 | 2 | 3 | success |
| axum-callers-typed-1 | haiku | ariadne | 1.00 | 7/7 found, 7 given | 47,310 | 4 | 5 | success |
| axum-callers-typed-1 | sonnet | ariadne | 1.00 | 7/7 found, 7 given | 23,001 | 2 | 3 | success |
| axum-callers-typed-2 | haiku | ariadne | 1.00 | 13/13 found, 13 given | 26,638 | 2 | 3 | success |
| axum-callers-typed-2 | sonnet | ariadne | 1.00 | 13/13 found, 13 given | 23,761 | 2 | 3 | success |
| axum-impact | haiku | ariadne | 1.00 | 5/5 found, 5 given | 25,411 | 2 | 3 | success |
| axum-impact | sonnet | ariadne | 1.00 | 5/5 found, 5 given | 22,508 | 2 | 3 | success |
| axum-impact-typed | haiku | ariadne | 1.00 | 38/38 found, 38 given | 30,596 | 2 | 3 | success |
| axum-impact-typed | sonnet | ariadne | 1.00 | 38/38 found, 38 given | 27,036 | 2 | 3 | success |
| axum-path | haiku | ariadne | 1.00 | chain is real | 24,943 | 2 | 3 | success |
| axum-path | sonnet | ariadne | 1.00 | chain is real | 22,296 | 2 | 3 | success |
| axum-tests | haiku | ariadne | 0.33 | 1/5 found, 1 given | 35,586 | 3 | 4 | success |
| axum-tests | sonnet | ariadne | 1.00 | 5/5 found, 5 given | 22,922 | 2 | 3 | success |
| axum-tests-typed | haiku | ariadne | 0.28 | 7/7 found, 43 given | 54,268 | 3 | 4 | success |
| axum-tests-typed | sonnet | ariadne | 0.28 | 7/7 found, 43 given | 29,923 | 2 | 3 | success |
| django-callers | haiku | ariadne | 1.00 | 6/6 found, 6 given | 25,875 | 2 | 3 | success |
| django-callers | sonnet | ariadne | 1.00 | 6/6 found, 6 given | 22,994 | 2 | 3 | success |
| django-impact | haiku | ariadne | 1.00 | 10/10 found, 10 given | 26,387 | 2 | 3 | success |
| django-impact | sonnet | ariadne | 1.00 | 10/10 found, 10 given | 35,035 | 5 | 6 | success |
| django-path | haiku | ariadne | 1.00 | chain is real | 35,688 | 4 | 5 | success |
| django-path | sonnet | ariadne | 1.00 | chain is real | 30,969 | 3 | 4 | success |
| django-tests | haiku | ariadne | 1.00 | 6/6 found, 6 given | 26,655 | 2 | 3 | success |
| django-tests | sonnet | ariadne | 0.86 | 6/6 found, 8 given | 23,444 | 2 | 3 | success |
| rust-callers | haiku | ariadne | 1.00 | 12/12 found, 12 given | 25,812 | 2 | 3 | success |
| rust-callers | sonnet | ariadne | 1.00 | 12/12 found, 12 given | 23,022 | 2 | 3 | success |
| rust-impact | haiku | ariadne | 1.00 | 7/7 found, 7 given | 26,040 | 2 | 3 | success |
| rust-impact | sonnet | ariadne | 1.00 | 7/7 found, 7 given | 23,212 | 2 | 3 | success |
| rust-path | haiku | ariadne | 1.00 | chain is real | 36,519 | 4 | 5 | success |
| rust-path | sonnet | ariadne | 1.00 | chain is real | 31,530 | 3 | 4 | success |
| rust-tests | haiku | ariadne | 1.00 | 18/18 found, 18 given | 28,784 | 2 | 3 | success |
| rust-tests | sonnet | ariadne | 1.00 | 18/18 found, 18 given | 26,090 | 2 | 3 | success |
