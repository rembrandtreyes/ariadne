# Agent benchmark: run `run-2`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 32 | 0.923 | 0.834 – 0.994 | n/a | 39,898 | 6 | 7 | 13 | 0 |
| ariadne-32 | 32 | 0.860 | 0.755 – 0.952 | n/a | 46,514 | 5 | 6 | 17 | 0 |
| codegraph | 32 | 0.897 | 0.804 – 0.973 | n/a | 53,575 | 5 | 6 | 16 | 0 |
| codebase-memory-mcp | 32 | 0.898 | 0.806 – 0.972 | n/a | 50,577 | 6 | 7 | 16 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 16 | 0.899 | 0.766 – 0.998 | n/a | 44,323 | 6 | 7 | 15 | 0 |
| ariadne-32 | 16 | 0.818 | 0.658 – 0.951 | n/a | 48,799 | 5.5 | 6.5 | 17 | 0 |
| codegraph | 16 | 0.847 | 0.704 – 0.967 | n/a | 60,588 | 5.5 | 6.5 | 17 | 0 |
| codebase-memory-mcp | 16 | 0.901 | 0.774 – 0.993 | n/a | 53,157 | 6 | 7 | 17 | 0 |

## Medium repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 8 | 0.893 | 0.679 – 1.000 | n/a | 49,192 | 7.5 | 8.5 | 15 | 0 |
| ariadne-32 | 8 | 0.804 | 0.536 – 1.000 | n/a | 52,046 | 7.5 | 8.5 | 17 | 0 |
| codegraph | 8 | 0.894 | 0.683 – 1.000 | n/a | 53,502 | 6 | 7 | 14 | 0 |
| codebase-memory-mcp | 8 | 0.788 | 0.536 – 1.000 | n/a | 56,883 | 8.5 | 9.5 | 15 | 0 |

## Large repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 8 | 1.000 | 1.000 – 1.000 | n/a | 36,773 | 4 | 5 | 11 | 0 |
| ariadne-32 | 8 | 1.000 | 1.000 – 1.000 | n/a | 41,853 | 4 | 5 | 16 | 0 |
| codegraph | 8 | 1.000 | 1.000 – 1.000 | n/a | 51,587 | 4.5 | 5.5 | 18 | 0 |
| codebase-memory-mcp | 8 | 1.000 | 1.000 – 1.000 | n/a | 38,123 | 4 | 5 | 14 | 0 |

## Tasks on uniquely named functions (keys from text)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 24 | 0.957 | 0.879 – 1.000 | n/a | 38,909 | 6 | 7 | 13 | 0 |
| ariadne-32 | 24 | 0.874 | 0.757 – 0.970 | n/a | 41,853 | 5 | 6 | 15 | 0 |
| codegraph | 24 | 0.924 | 0.830 – 0.995 | n/a | 51,587 | 4 | 5 | 14 | 0 |
| codebase-memory-mcp | 24 | 0.897 | 0.791 – 0.988 | n/a | 38,123 | 5 | 6 | 14 | 0 |

## Tasks on colliding names (keys from the compiler)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 8 | 0.819 | 0.552 – 0.998 | n/a | 81,654 | 11 | 12 | 30 | 0 |
| ariadne-32 | 8 | 0.818 | 0.551 – 0.998 | n/a | 75,952 | 11.5 | 12.5 | 32 | 0 |
| codegraph | 8 | 0.817 | 0.547 – 0.998 | n/a | 86,359 | 10.5 | 11.5 | 29 | 0 |
| codebase-memory-mcp | 8 | 0.900 | 0.720 – 0.998 | n/a | 71,410 | 11 | 12 | 30 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne-32 | 32 | -0.063 | 1 / 5 | 0.1548 | 52,046 / 49,192 | 41,853 / 36,773 |
| codegraph | 32 | -0.025 | 2 / 4 | 0.3116 | 53,502 / 49,192 | 51,587 / 36,773 |
| codebase-memory-mcp | 32 | -0.025 | 4 / 7 | 0.5219 | 56,883 / 49,192 | 38,123 / 36,773 |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| axum-callers | haiku | ariadne-32 | 0.88 | 7/7 found, 9 given | 44,529 | 7 | 8 | success |
| axum-callers | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 30,792 | 6 | 7 | success |
| axum-callers | haiku | codegraph | 0.80 | 6/7 found, 8 given | 28,548 | 2 | 3 | success |
| axum-callers | haiku | grep | 1.00 | 7/7 found, 7 given | 28,631 | 6 | 7 | success |
| axum-callers | sonnet | ariadne-32 | 1.00 | 7/7 found, 7 given | 24,113 | 3 | 4 | success |
| axum-callers | sonnet | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 35,968 | 4 | 5 | success |
| axum-callers | sonnet | codegraph | 1.00 | 7/7 found, 7 given | 38,776 | 4 | 5 | success |
| axum-callers | sonnet | grep | 1.00 | 7/7 found, 7 given | 22,769 | 3 | 4 | success |
| axum-callers-typed-1 | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 73,189 | 10 | 11 | success |
| axum-callers-typed-1 | haiku | codebase-memory-mcp | 0.93 | 7/7 found, 8 given | 61,388 | 10 | 11 | success |
| axum-callers-typed-1 | haiku | codegraph | 1.00 | 7/7 found, 7 given | 84,333 | 10 | 11 | success |
| axum-callers-typed-1 | haiku | grep | 1.00 | 7/7 found, 7 given | 78,513 | 14 | 15 | success |
| axum-callers-typed-1 | sonnet | ariadne-32 | 1.00 | 7/7 found, 7 given | 53,731 | 6 | 7 | success |
| axum-callers-typed-1 | sonnet | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 60,912 | 9 | 10 | success |
| axum-callers-typed-1 | sonnet | codegraph | 1.00 | 7/7 found, 7 given | 82,278 | 11 | 12 | success |
| axum-callers-typed-1 | sonnet | grep | 1.00 | 7/7 found, 7 given | 38,544 | 5 | 6 | success |
| axum-callers-typed-2 | haiku | ariadne-32 | 1.00 | 13/13 found, 13 given | 31,926 | 2 | 3 | success |
| axum-callers-typed-2 | haiku | codebase-memory-mcp | 1.00 | 13/13 found, 13 given | 50,157 | 3 | 4 | success |
| axum-callers-typed-2 | haiku | codegraph | 1.00 | 13/13 found, 13 given | 63,981 | 6 | 7 | success |
| axum-callers-typed-2 | haiku | grep | 1.00 | 13/13 found, 13 given | 32,935 | 6 | 7 | success |
| axum-callers-typed-2 | sonnet | ariadne-32 | 1.00 | 13/13 found, 13 given | 30,229 | 2 | 3 | success |
| axum-callers-typed-2 | sonnet | codebase-memory-mcp | 1.00 | 13/13 found, 13 given | 38,193 | 6 | 7 | success |
| axum-callers-typed-2 | sonnet | codegraph | 1.00 | 13/13 found, 13 given | 29,866 | 5 | 6 | success |
| axum-callers-typed-2 | sonnet | grep | 1.00 | 13/13 found, 13 given | 31,877 | 6 | 7 | success |
| axum-impact | haiku | ariadne-32 | 1.00 | 5/5 found, 5 given | 53,231 | 7 | 8 | success |
| axum-impact | haiku | codebase-memory-mcp | 1.00 | 5/5 found, 5 given | 50,997 | 6 | 7 | success |
| axum-impact | haiku | codegraph | 1.00 | 5/5 found, 5 given | 141,628 | 7 | 8 | success |
| axum-impact | haiku | grep | 1.00 | 5/5 found, 5 given | 45,194 | 6 | 7 | success |
| axum-impact | sonnet | ariadne-32 | 1.00 | 5/5 found, 5 given | 39,940 | 5 | 6 | success |
| axum-impact | sonnet | codebase-memory-mcp | 1.00 | 5/5 found, 5 given | 55,317 | 7 | 8 | success |
| axum-impact | sonnet | codegraph | 1.00 | 5/5 found, 5 given | 47,040 | 4 | 5 | success |
| axum-impact | sonnet | grep | 0.83 | 5/5 found, 7 given | 68,327 | 8 | 9 | success |
| axum-impact-typed | haiku | ariadne-32 | 0.99 | 37/38 found, 37 given | 78,716 | 13 | 14 | success |
| axum-impact-typed | haiku | codebase-memory-mcp | 1.00 | 38/38 found, 38 given | 159,684 | 12 | 13 | success |
| axum-impact-typed | haiku | codegraph | 0.99 | 37/38 found, 37 given | 240,257 | 10 | 11 | success |
| axum-impact-typed | haiku | grep | 0.99 | 37/38 found, 37 given | 107,263 | 13 | 14 | success |
| axum-impact-typed | sonnet | ariadne-32 | 1.00 | 38/38 found, 38 given | 131,659 | 15 | 16 | success |
| axum-impact-typed | sonnet | codebase-memory-mcp | 0.99 | 37/38 found, 37 given | 81,433 | 13 | 14 | success |
| axum-impact-typed | sonnet | codegraph | 1.00 | 38/38 found, 38 given | 88,385 | 13 | 14 | success |
| axum-impact-typed | sonnet | grep | 1.00 | 38/38 found, 38 given | 84,796 | 9 | 10 | success |
| axum-path | haiku | ariadne-32 | 1.00 | chain is real | 25,121 | 4 | 5 | success |
| axum-path | haiku | codebase-memory-mcp | 1.00 | chain is real | 26,657 | 4 | 5 | success |
| axum-path | haiku | codegraph | 1.00 | chain is real | 52,465 | 2 | 3 | success |
| axum-path | haiku | grep | 1.00 | chain is real | 43,452 | 6 | 7 | success |
| axum-path | sonnet | ariadne-32 | 1.00 | chain is real | 21,236 | 3 | 4 | success |
| axum-path | sonnet | codebase-memory-mcp | 1.00 | chain is real | 23,009 | 3 | 4 | success |
| axum-path | sonnet | codegraph | 1.00 | chain is real | 43,397 | 2 | 3 | success |
| axum-path | sonnet | grep | 1.00 | chain is real | 19,406 | 3 | 4 | success |
| axum-tests | haiku | ariadne-32 | 0.33 | 1/5 found, 1 given | 53,069 | 5 | 6 | success |
| axum-tests | haiku | codebase-memory-mcp | 0.33 | 1/5 found, 1 given | 30,973 | 4 | 5 | success |
| axum-tests | haiku | codegraph | 0.33 | 1/5 found, 1 given | 57,195 | 5 | 6 | success |
| axum-tests | haiku | grep | 1.00 | 5/5 found, 5 given | 46,393 | 5 | 6 | success |
| axum-tests | sonnet | ariadne-32 | 0.33 | 1/5 found, 1 given | 24,647 | 3 | 4 | success |
| axum-tests | sonnet | codebase-memory-mcp | 0.89 | 4/5 found, 4 given | 61,170 | 5 | 6 | success |
| axum-tests | sonnet | codegraph | 0.89 | 4/5 found, 4 given | 41,167 | 4 | 5 | success |
| axum-tests | sonnet | grep | 1.00 | 5/5 found, 5 given | 27,791 | 3 | 4 | success |
| axum-tests-typed | haiku | ariadne-32 | 0.27 | 7/7 found, 44 given | 325,179 | 20 | 21 | success |
| axum-tests-typed | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 142,958 | 13 | 14 | success |
| axum-tests-typed | haiku | codegraph | 0.28 | 7/7 found, 43 given | 265,749 | 13 | 14 | success |
| axum-tests-typed | haiku | grep | 0.28 | 7/7 found, 43 given | 352,144 | 32 | 33 | success |
| axum-tests-typed | sonnet | ariadne-32 | 0.29 | 7/7 found, 42 given | 321,785 | 27 | 28 | success |
| axum-tests-typed | sonnet | codebase-memory-mcp | 0.28 | 7/7 found, 43 given | 282,471 | 21 | 22 | success |
| axum-tests-typed | sonnet | codegraph | 0.27 | 7/7 found, 45 given | 208,985 | 19 | 20 | success |
| axum-tests-typed | sonnet | grep | 0.29 | 7/7 found, 42 given | 359,050 | 27 | 28 | success |
| django-callers | haiku | ariadne-32 | 1.00 | 6/6 found, 6 given | 52,123 | 9 | 10 | success |
| django-callers | haiku | codebase-memory-mcp | 1.00 | 6/6 found, 6 given | 60,337 | 10 | 11 | success |
| django-callers | haiku | codegraph | 1.00 | 6/6 found, 6 given | 45,937 | 8 | 9 | success |
| django-callers | haiku | grep | 1.00 | 6/6 found, 6 given | 37,747 | 8 | 9 | success |
| django-callers | sonnet | ariadne-32 | 0.29 | 1/6 found, 1 given | 20,952 | 3 | 4 | success |
| django-callers | sonnet | codebase-memory-mcp | 0.29 | 1/6 found, 1 given | 22,200 | 2 | 3 | success |
| django-callers | sonnet | codegraph | 1.00 | 6/6 found, 6 given | 31,548 | 2 | 3 | success |
| django-callers | sonnet | grep | 1.00 | 6/6 found, 6 given | 45,085 | 10 | 11 | success |
| django-impact | haiku | ariadne-32 | 1.00 | 10/10 found, 10 given | 72,299 | 9 | 10 | success |
| django-impact | haiku | codebase-memory-mcp | 1.00 | 10/10 found, 10 given | 58,788 | 10 | 11 | success |
| django-impact | haiku | codegraph | 1.00 | 10/10 found, 10 given | 52,319 | 5 | 6 | success |
| django-impact | haiku | grep | 1.00 | 10/10 found, 10 given | 53,299 | 4 | 5 | success |
| django-impact | sonnet | ariadne-32 | 1.00 | 10/10 found, 10 given | 33,798 | 7 | 8 | success |
| django-impact | sonnet | codebase-memory-mcp | 1.00 | 10/10 found, 10 given | 36,529 | 7 | 8 | success |
| django-impact | sonnet | codegraph | 1.00 | 10/10 found, 10 given | 40,225 | 7 | 8 | success |
| django-impact | sonnet | grep | 1.00 | 10/10 found, 10 given | 31,105 | 7 | 8 | success |
| django-path | haiku | ariadne-32 | 1.00 | chain is real | 51,970 | 7 | 8 | success |
| django-path | haiku | codebase-memory-mcp | 1.00 | chain is real | 54,979 | 7 | 8 | success |
| django-path | haiku | codegraph | 1.00 | chain is real | 54,686 | 2 | 3 | success |
| django-path | haiku | grep | 1.00 | chain is real | 63,883 | 8 | 9 | success |
| django-path | sonnet | ariadne-32 | 1.00 | chain is real | 34,815 | 5 | 6 | success |
| django-path | sonnet | codebase-memory-mcp | 1.00 | chain is real | 27,697 | 4 | 5 | success |
| django-path | sonnet | codegraph | 1.00 | chain is real | 61,649 | 4 | 5 | success |
| django-path | sonnet | grep | 1.00 | chain is real | 40,489 | 6 | 7 | success |
| django-tests | haiku | ariadne-32 | 1.00 | 6/6 found, 6 given | 75,609 | 8 | 9 | success |
| django-tests | haiku | codebase-memory-mcp | 0.86 | 6/6 found, 8 given | 161,911 | 11 | 12 | success |
| django-tests | haiku | codegraph | 1.00 | 6/6 found, 6 given | 104,349 | 8 | 9 | success |
| django-tests | haiku | grep | 1.00 | 6/6 found, 6 given | 55,619 | 7 | 8 | success |
| django-tests | sonnet | ariadne-32 | 0.14 | 6/6 found, 78 given | 264,963 | 22 | 23 | success |
| django-tests | sonnet | codebase-memory-mcp | 0.16 | 6/6 found, 70 given | 492,473 | 30 | 31 | success |
| django-tests | sonnet | codegraph | 0.16 | 6/6 found, 71 given | 314,889 | 22 | 23 | success |
| django-tests | sonnet | grep | 0.14 | 5/6 found, 64 given | 198,319 | 19 | 20 | success |
| rust-callers | haiku | ariadne-32 | 1.00 | 12/12 found, 12 given | 57,384 | 3 | 4 | success |
| rust-callers | haiku | codebase-memory-mcp | 1.00 | 12/12 found, 12 given | 36,763 | 2 | 3 | success |
| rust-callers | haiku | codegraph | 1.00 | 12/12 found, 12 given | 60,561 | 5 | 6 | success |
| rust-callers | haiku | grep | 1.00 | 12/12 found, 12 given | 60,492 | 7 | 8 | success |
| rust-callers | sonnet | ariadne-32 | 1.00 | 12/12 found, 12 given | 43,324 | 5 | 6 | success |
| rust-callers | sonnet | codebase-memory-mcp | 1.00 | 12/12 found, 12 given | 29,920 | 4 | 5 | success |
| rust-callers | sonnet | codegraph | 1.00 | 12/12 found, 12 given | 32,399 | 4 | 5 | success |
| rust-callers | sonnet | grep | 1.00 | 12/12 found, 12 given | 24,224 | 4 | 5 | success |
| rust-impact | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 48,499 | 4 | 5 | success |
| rust-impact | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 88,976 | 7 | 8 | success |
| rust-impact | haiku | codegraph | 1.00 | 7/7 found, 7 given | 51,336 | 4 | 5 | success |
| rust-impact | haiku | grep | 1.00 | 7/7 found, 7 given | 39,308 | 4 | 5 | success |
| rust-impact | sonnet | ariadne-32 | 1.00 | 7/7 found, 7 given | 34,369 | 4 | 5 | success |
| rust-impact | sonnet | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 35,726 | 3 | 4 | success |
| rust-impact | sonnet | codegraph | 1.00 | 7/7 found, 7 given | 27,342 | 3 | 4 | success |
| rust-impact | sonnet | grep | 1.00 | 7/7 found, 7 given | 22,336 | 3 | 4 | success |
| rust-path | haiku | ariadne-32 | 1.00 | chain is real | 40,382 | 4 | 5 | success |
| rust-path | haiku | codebase-memory-mcp | 1.00 | chain is real | 40,262 | 4 | 5 | success |
| rust-path | haiku | codegraph | 1.00 | chain is real | 84,627 | 5 | 6 | success |
| rust-path | haiku | grep | 1.00 | chain is real | 38,511 | 6 | 7 | success |
| rust-path | sonnet | ariadne-32 | 1.00 | chain is real | 33,085 | 5 | 6 | success |
| rust-path | sonnet | codebase-memory-mcp | 1.00 | chain is real | 27,011 | 4 | 5 | success |
| rust-path | sonnet | codegraph | 1.00 | chain is real | 42,622 | 3 | 4 | success |
| rust-path | sonnet | grep | 1.00 | chain is real | 30,535 | 5 | 6 | success |
| rust-tests | haiku | ariadne-32 | 1.00 | 18/18 found, 18 given | 66,456 | 4 | 5 | success |
| rust-tests | haiku | codebase-memory-mcp | 1.00 | 18/18 found, 18 given | 126,147 | 8 | 9 | success |
| rust-tests | haiku | codegraph | 1.00 | 18/18 found, 18 given | 86,445 | 7 | 8 | success |
| rust-tests | haiku | grep | 1.00 | 18/18 found, 18 given | 38,286 | 2 | 3 | success |
| rust-tests | sonnet | ariadne-32 | 1.00 | 18/18 found, 18 given | 39,643 | 5 | 6 | success |
| rust-tests | sonnet | codebase-memory-mcp | 1.00 | 18/18 found, 18 given | 39,483 | 5 | 6 | success |
| rust-tests | sonnet | codegraph | 1.00 | 18/18 found, 18 given | 51,839 | 5 | 6 | success |
| rust-tests | sonnet | grep | 1.00 | 18/18 found, 18 given | 35,261 | 3 | 4 | success |
