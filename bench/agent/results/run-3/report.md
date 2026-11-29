# Agent benchmark: run `run-3`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 32 | 0.946 | 0.879 – 0.996 | n/a | 25,603 | 2 | 3 | 9 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 16 | 0.910 | 0.775 – 1.000 | n/a | 25,308 | 2 | 3 | 8 | 0 |

## Medium repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 8 | 0.964 | 0.911 – 1.000 | n/a | 25,566 | 2 | 3 | 9 | 0 |

## Large repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 8 | 1.000 | 1.000 – 1.000 | n/a | 25,991 | 2 | 3 | 10 | 0 |

## Tasks on uniquely named functions (keys from text)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 24 | 0.988 | 0.970 – 1.000 | n/a | 25,308 | 2 | 3 | 9 | 0 |

## Tasks on colliding names (keys from the compiler)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| ariadne | 8 | 0.820 | 0.550 – 1.000 | n/a | 28,383 | 2 | 3 | 12 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne | 0 | n/a | 0 / 0 | n/a | n/a | n/a |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| axum-callers | haiku | ariadne | 1.00 | 7/7 found, 7 given | 25,351 | 2 | 3 | success |
| axum-callers | sonnet | ariadne | 1.00 | 7/7 found, 7 given | 22,547 | 2 | 3 | success |
| axum-callers-typed-1 | haiku | ariadne | 1.00 | 7/7 found, 7 given | 36,098 | 3 | 4 | success |
| axum-callers-typed-1 | sonnet | ariadne | 1.00 | 7/7 found, 7 given | 22,897 | 2 | 3 | success |
| axum-callers-typed-2 | haiku | ariadne | 1.00 | 13/13 found, 13 given | 26,514 | 2 | 3 | success |
| axum-callers-typed-2 | sonnet | ariadne | 1.00 | 13/13 found, 13 given | 23,685 | 2 | 3 | success |
| axum-impact | haiku | ariadne | 1.00 | 5/5 found, 5 given | 25,266 | 2 | 3 | success |
| axum-impact | sonnet | ariadne | 1.00 | 5/5 found, 5 given | 22,449 | 2 | 3 | success |
| axum-impact-typed | haiku | ariadne | 1.00 | 38/38 found, 38 given | 30,539 | 2 | 3 | success |
| axum-impact-typed | sonnet | ariadne | 1.00 | 38/38 found, 38 given | 27,044 | 2 | 3 | success |
| axum-path | haiku | ariadne | 1.00 | chain is real | 24,940 | 2 | 3 | success |
| axum-path | sonnet | ariadne | 1.00 | chain is real | 22,290 | 2 | 3 | success |
| axum-tests | haiku | ariadne | 1.00 | 5/5 found, 5 given | 25,550 | 2 | 3 | success |
| axum-tests | sonnet | ariadne | 1.00 | 5/5 found, 5 given | 22,749 | 2 | 3 | success |
| axum-tests-typed | haiku | ariadne | 0.28 | 7/7 found, 43 given | 66,505 | 4 | 5 | success |
| axum-tests-typed | sonnet | ariadne | 0.28 | 7/7 found, 43 given | 29,722 | 2 | 3 | success |
| django-callers | haiku | ariadne | 1.00 | 6/6 found, 6 given | 35,832 | 3 | 4 | success |
| django-callers | sonnet | ariadne | 1.00 | 6/6 found, 6 given | 22,638 | 2 | 3 | success |
| django-impact | haiku | ariadne | 1.00 | 10/10 found, 10 given | 26,250 | 2 | 3 | success |
| django-impact | sonnet | ariadne | 1.00 | 10/10 found, 10 given | 42,068 | 4 | 5 | success |
| django-path | haiku | ariadne | 1.00 | chain is real | 25,219 | 2 | 3 | success |
| django-path | sonnet | ariadne | 1.00 | chain is real | 22,405 | 2 | 3 | success |
| django-tests | haiku | ariadne | 0.86 | 6/6 found, 8 given | 25,914 | 2 | 3 | success |
| django-tests | sonnet | ariadne | 0.86 | 6/6 found, 8 given | 23,190 | 2 | 3 | success |
| rust-callers | haiku | ariadne | 1.00 | 12/12 found, 12 given | 25,657 | 2 | 3 | success |
| rust-callers | sonnet | ariadne | 1.00 | 12/12 found, 12 given | 22,909 | 2 | 3 | success |
| rust-impact | haiku | ariadne | 1.00 | 7/7 found, 7 given | 26,012 | 2 | 3 | success |
| rust-impact | sonnet | ariadne | 1.00 | 7/7 found, 7 given | 23,019 | 2 | 3 | success |
| rust-path | haiku | ariadne | 1.00 | chain is real | 35,763 | 4 | 5 | success |
| rust-path | sonnet | ariadne | 1.00 | chain is real | 31,618 | 4 | 5 | success |
| rust-tests | haiku | ariadne | 1.00 | 18/18 found, 18 given | 28,767 | 2 | 3 | success |
| rust-tests | sonnet | ariadne | 1.00 | 18/18 found, 18 given | 25,971 | 2 | 3 | success |
