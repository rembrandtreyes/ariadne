# Agent benchmark: run `run-1`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 38 | 0.903 | 0.808 – 0.977 | 1.00 | 38,368 | 5.5 | 6.5 | 13 | 0 |
| ariadne-32 | 38 | 0.906 | 0.818 – 0.975 | 1.00 | 40,178 | 5 | 6 | 15 | 0 |
| codegraph | 38 | 0.893 | 0.798 – 0.975 | 1.00 | 49,519 | 4 | 5 | 15 | 0 |
| codebase-memory-mcp | 38 | 0.878 | 0.783 – 0.964 | 1.00 | 39,851 | 4.5 | 5.5 | 14 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 18 | 0.859 | 0.722 – 0.985 | 1.00 | 36,560 | 6 | 7 | 15 | 0 |
| ariadne-32 | 18 | 0.901 | 0.774 – 0.993 | 1.00 | 42,641 | 6 | 7 | 16 | 0 |
| codegraph | 18 | 0.884 | 0.752 – 0.990 | 1.00 | 55,686 | 5.5 | 6.5 | 15 | 0 |
| codebase-memory-mcp | 18 | 0.856 | 0.718 – 0.978 | 1.00 | 48,616 | 5.5 | 6.5 | 17 | 0 |

## Medium repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 10 | 0.892 | 0.676 – 1.000 | 1.00 | 45,571 | 7 | 8 | 13 | 0 |
| ariadne-32 | 10 | 0.821 | 0.553 – 1.000 | 1.00 | 45,878 | 6 | 7 | 15 | 0 |
| codegraph | 10 | 0.803 | 0.535 – 1.000 | 1.00 | 46,822 | 3.5 | 4.5 | 11 | 0 |
| codebase-memory-mcp | 10 | 0.808 | 0.541 – 1.000 | 1.00 | 47,958 | 5.5 | 6.5 | 14 | 0 |

## Large repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 10 | 1.000 | 1.000 – 1.000 | 1.00 | 31,744 | 4 | 5 | 11 | 0 |
| ariadne-32 | 10 | 1.000 | 1.000 – 1.000 | 1.00 | 35,615 | 4 | 5 | 14 | 0 |
| codegraph | 10 | 1.000 | 1.000 – 1.000 | 1.00 | 47,179 | 3 | 4 | 18 | 0 |
| codebase-memory-mcp | 10 | 0.990 | 0.969 – 1.000 | 1.00 | 33,738 | 4 | 5 | 13 | 0 |

## Tasks on uniquely named functions (keys from text)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 30 | 0.932 | 0.835 – 1.000 | 1.00 | 34,523 | 4.5 | 5.5 | 11 | 0 |
| ariadne-32 | 30 | 0.908 | 0.812 – 0.995 | 1.00 | 36,077 | 4 | 5 | 14 | 0 |
| codegraph | 30 | 0.934 | 0.839 – 1.000 | 1.00 | 43,451 | 3 | 4 | 12 | 0 |
| codebase-memory-mcp | 30 | 0.898 | 0.792 – 0.986 | 1.00 | 33,036 | 4 | 5 | 13 | 0 |

## Tasks on colliding names (keys from the compiler)

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 8 | 0.816 | 0.549 – 0.997 | n/a | 73,991 | 9.5 | 10.5 | 28 | 0 |
| ariadne-32 | 8 | 0.899 | 0.721 – 0.998 | n/a | 100,033 | 11 | 12 | 29 | 0 |
| codegraph | 8 | 0.767 | 0.544 – 0.958 | n/a | 93,508 | 13.5 | 14.5 | 31 | 0 |
| codebase-memory-mcp | 8 | 0.817 | 0.547 – 0.998 | n/a | 97,031 | 12 | 13 | 31 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne-32 | 32 | +0.003 | 4 / 1 | 0.8122 | 57,959 / 51,287 | 40,718 / 34,523 |
| codegraph | 32 | -0.010 | 5 / 4 | 0.7653 | 51,136 / 51,287 | 56,846 / 34,523 |
| codebase-memory-mcp | 32 | -0.025 | 3 / 4 | 0.3755 | 60,479 / 51,287 | 39,601 / 34,523 |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| axum-callers | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 43,262 | 7 | 8 | success |
| axum-callers | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 58,009 | 5 | 6 | success |
| axum-callers | haiku | codegraph | 1.00 | 7/7 found, 7 given | 34,356 | 6 | 7 | success |
| axum-callers | haiku | grep | 1.00 | 7/7 found, 7 given | 40,503 | 7 | 8 | success |
| axum-callers | sonnet | ariadne-32 | 1.00 | 7/7 found, 7 given | 24,687 | 3 | 4 | success |
| axum-callers | sonnet | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 26,878 | 3 | 4 | success |
| axum-callers | sonnet | codegraph | 1.00 | 7/7 found, 7 given | 29,629 | 3 | 4 | success |
| axum-callers | sonnet | grep | 1.00 | 7/7 found, 7 given | 22,419 | 3 | 4 | success |
| axum-callers-typed-1 | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 57,801 | 9 | 10 | success |
| axum-callers-typed-1 | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 86,880 | 13 | 14 | success |
| axum-callers-typed-1 | haiku | codegraph | 0.67 | 4/7 found, 5 given | 98,486 | 13 | 14 | success |
| axum-callers-typed-1 | haiku | grep | 1.00 | 7/7 found, 7 given | 69,697 | 9 | 10 | success |
| axum-callers-typed-1 | sonnet | ariadne-32 | 1.00 | 7/7 found, 7 given | 54,812 | 6 | 7 | success |
| axum-callers-typed-1 | sonnet | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 44,046 | 7 | 8 | success |
| axum-callers-typed-1 | sonnet | codegraph | 1.00 | 7/7 found, 7 given | 60,996 | 9 | 10 | success |
| axum-callers-typed-1 | sonnet | grep | 1.00 | 7/7 found, 7 given | 26,702 | 6 | 7 | success |
| axum-callers-typed-2 | haiku | ariadne-32 | 1.00 | 13/13 found, 13 given | 34,414 | 5 | 6 | success |
| axum-callers-typed-2 | haiku | codebase-memory-mcp | 1.00 | 13/13 found, 13 given | 34,799 | 3 | 4 | success |
| axum-callers-typed-2 | haiku | codegraph | 0.92 | 12/13 found, 13 given | 64,748 | 6 | 7 | success |
| axum-callers-typed-2 | haiku | grep | 1.00 | 13/13 found, 13 given | 30,139 | 3 | 4 | success |
| axum-callers-typed-2 | sonnet | ariadne-32 | 1.00 | 13/13 found, 13 given | 36,683 | 6 | 7 | success |
| axum-callers-typed-2 | sonnet | codebase-memory-mcp | 1.00 | 13/13 found, 13 given | 37,812 | 6 | 7 | success |
| axum-callers-typed-2 | sonnet | codegraph | 1.00 | 13/13 found, 13 given | 29,522 | 5 | 6 | success |
| axum-callers-typed-2 | sonnet | grep | 1.00 | 13/13 found, 13 given | 32,617 | 6 | 7 | success |
| axum-impact | haiku | ariadne-32 | 1.00 | 5/5 found, 5 given | 61,292 | 7 | 8 | success |
| axum-impact | haiku | codebase-memory-mcp | 1.00 | 5/5 found, 5 given | 65,490 | 7 | 8 | success |
| axum-impact | haiku | codegraph | 1.00 | 5/5 found, 5 given | 95,543 | 5 | 6 | success |
| axum-impact | haiku | grep | 1.00 | 5/5 found, 5 given | 59,014 | 7 | 8 | success |
| axum-impact | sonnet | ariadne-32 | 1.00 | 5/5 found, 5 given | 51,126 | 6 | 7 | success |
| axum-impact | sonnet | codebase-memory-mcp | 0.83 | 5/5 found, 7 given | 76,443 | 8 | 9 | success |
| axum-impact | sonnet | codegraph | 1.00 | 5/5 found, 5 given | 58,514 | 6 | 7 | success |
| axum-impact | sonnet | grep | 1.00 | 5/5 found, 5 given | 82,660 | 9 | 10 | success |
| axum-impact-typed | haiku | ariadne-32 | 0.99 | 37/38 found, 37 given | 237,355 | 19 | 20 | success |
| axum-impact-typed | haiku | codebase-memory-mcp | 0.99 | 37/38 found, 37 given | 231,084 | 20 | 21 | success |
| axum-impact-typed | haiku | codegraph | 1.00 | 38/38 found, 38 given | 176,070 | 19 | 20 | success |
| axum-impact-typed | haiku | grep | 0.99 | 37/38 found, 37 given | 116,203 | 13 | 14 | success |
| axum-impact-typed | sonnet | ariadne-32 | 1.00 | 38/38 found, 38 given | 150,695 | 13 | 14 | success |
| axum-impact-typed | sonnet | codebase-memory-mcp | 1.00 | 38/38 found, 38 given | 107,183 | 11 | 12 | success |
| axum-impact-typed | sonnet | codegraph | 1.00 | 38/38 found, 38 given | 88,530 | 14 | 15 | success |
| axum-impact-typed | sonnet | grep | 0.99 | 37/38 found, 37 given | 78,285 | 10 | 11 | success |
| axum-path | haiku | ariadne-32 | 1.00 | chain is real | 24,880 | 4 | 5 | success |
| axum-path | haiku | codebase-memory-mcp | 1.00 | chain is real | 26,978 | 4 | 5 | success |
| axum-path | haiku | codegraph | 1.00 | chain is real | 52,859 | 3 | 4 | success |
| axum-path | haiku | grep | 1.00 | chain is real | 23,526 | 4 | 5 | success |
| axum-path | sonnet | ariadne-32 | 1.00 | chain is real | 21,275 | 3 | 4 | success |
| axum-path | sonnet | codebase-memory-mcp | 1.00 | chain is real | 22,982 | 3 | 4 | success |
| axum-path | sonnet | codegraph | 1.00 | chain is real | 23,870 | 1 | 2 | success |
| axum-path | sonnet | grep | 1.00 | chain is real | 19,352 | 3 | 4 | success |
| axum-string | haiku | ariadne-32 | 1.00 | 1/1 files | 14,593 | 1 | 2 | success |
| axum-string | haiku | codebase-memory-mcp | 1.00 | 1/1 files | 15,735 | 1 | 2 | success |
| axum-string | haiku | codegraph | 1.00 | 1/1 files | 17,619 | 1 | 2 | success |
| axum-string | haiku | grep | 1.00 | 1/1 files | 13,247 | 1 | 2 | success |
| axum-string | sonnet | ariadne-32 | 1.00 | 1/1 files | 12,779 | 1 | 2 | success |
| axum-string | sonnet | codebase-memory-mcp | 1.00 | 1/1 files | 13,911 | 1 | 2 | success |
| axum-string | sonnet | codegraph | 1.00 | 1/1 files | 15,729 | 1 | 2 | success |
| axum-string | sonnet | grep | 1.00 | 1/1 files | 11,487 | 1 | 2 | success |
| axum-tests | haiku | ariadne-32 | 0.33 | 1/5 found, 1 given | 29,149 | 4 | 5 | success |
| axum-tests | haiku | codebase-memory-mcp | 0.33 | 1/5 found, 1 given | 53,187 | 5 | 6 | success |
| axum-tests | haiku | codegraph | 1.00 | 5/5 found, 5 given | 44,266 | 5 | 6 | success |
| axum-tests | haiku | grep | 0.33 | 1/5 found, 1 given | 44,974 | 5 | 6 | success |
| axum-tests | sonnet | ariadne-32 | 0.89 | 4/5 found, 4 given | 42,020 | 5 | 6 | success |
| axum-tests | sonnet | codebase-memory-mcp | 1.00 | 5/5 found, 5 given | 26,607 | 3 | 4 | success |
| axum-tests | sonnet | codegraph | 1.00 | 5/5 found, 5 given | 42,166 | 4 | 5 | success |
| axum-tests | sonnet | grep | 0.89 | 4/5 found, 4 given | 32,134 | 4 | 5 | success |
| axum-tests-typed | haiku | ariadne-32 | 0.92 | 6/7 found, 6 given | 142,265 | 15 | 16 | success |
| axum-tests-typed | haiku | codebase-memory-mcp | 0.28 | 7/7 found, 43 given | 287,274 | 23 | 24 | success |
| axum-tests-typed | haiku | codegraph | 0.28 | 7/7 found, 43 given | 417,683 | 21 | 22 | success |
| axum-tests-typed | haiku | grep | 0.28 | 7/7 found, 43 given | 428,482 | 27 | 28 | success |
| axum-tests-typed | sonnet | ariadne-32 | 0.29 | 7/7 found, 42 given | 296,987 | 27 | 28 | success |
| axum-tests-typed | sonnet | codebase-memory-mcp | 0.27 | 7/7 found, 45 given | 206,540 | 22 | 23 | success |
| axum-tests-typed | sonnet | codegraph | 0.27 | 7/7 found, 45 given | 183,493 | 20 | 21 | success |
| axum-tests-typed | sonnet | grep | 0.27 | 7/7 found, 44 given | 172,320 | 18 | 19 | success |
| django-callers | haiku | ariadne-32 | 1.00 | 6/6 found, 6 given | 67,698 | 10 | 11 | success |
| django-callers | haiku | codebase-memory-mcp | 0.29 | 1/6 found, 1 given | 25,387 | 2 | 3 | success |
| django-callers | haiku | codegraph | 1.00 | 6/6 found, 6 given | 46,327 | 7 | 8 | success |
| django-callers | haiku | grep | 1.00 | 6/6 found, 6 given | 40,995 | 9 | 10 | success |
| django-callers | sonnet | ariadne-32 | 0.29 | 1/6 found, 1 given | 20,482 | 2 | 3 | success |
| django-callers | sonnet | codebase-memory-mcp | 1.00 | 6/6 found, 6 given | 103,719 | 10 | 11 | success |
| django-callers | sonnet | codegraph | 0.29 | 1/6 found, 1 given | 24,789 | 2 | 3 | success |
| django-callers | sonnet | grep | 1.00 | 6/6 found, 6 given | 50,147 | 11 | 12 | success |
| django-impact | haiku | ariadne-32 | 1.00 | 10/10 found, 10 given | 53,420 | 9 | 10 | success |
| django-impact | haiku | codebase-memory-mcp | 1.00 | 10/10 found, 10 given | 60,008 | 5 | 6 | success |
| django-impact | haiku | codegraph | 1.00 | 10/10 found, 10 given | 47,317 | 3 | 4 | success |
| django-impact | haiku | grep | 1.00 | 10/10 found, 10 given | 52,428 | 9 | 10 | success |
| django-impact | sonnet | ariadne-32 | 1.00 | 10/10 found, 10 given | 34,102 | 7 | 8 | success |
| django-impact | sonnet | codebase-memory-mcp | 1.00 | 10/10 found, 10 given | 35,908 | 7 | 8 | success |
| django-impact | sonnet | codegraph | 1.00 | 10/10 found, 10 given | 39,308 | 7 | 8 | success |
| django-impact | sonnet | grep | 1.00 | 10/10 found, 10 given | 31,324 | 7 | 8 | success |
| django-path | haiku | ariadne-32 | 1.00 | chain is real | 62,499 | 5 | 6 | success |
| django-path | haiku | codebase-memory-mcp | 1.00 | chain is real | 60,950 | 6 | 7 | success |
| django-path | haiku | codegraph | 1.00 | chain is real | 54,956 | 2 | 3 | success |
| django-path | haiku | grep | 1.00 | chain is real | 53,554 | 6 | 7 | success |
| django-path | sonnet | ariadne-32 | 1.00 | chain is real | 38,336 | 4 | 5 | success |
| django-path | sonnet | codebase-memory-mcp | 1.00 | chain is real | 27,763 | 4 | 5 | success |
| django-path | sonnet | codegraph | 1.00 | chain is real | 62,570 | 4 | 5 | success |
| django-path | sonnet | grep | 1.00 | chain is real | 40,834 | 5 | 6 | success |
| django-string | haiku | ariadne-32 | 1.00 | 1/1 files | 14,675 | 1 | 2 | success |
| django-string | haiku | codebase-memory-mcp | 1.00 | 1/1 files | 15,647 | 1 | 2 | success |
| django-string | haiku | codegraph | 1.00 | 1/1 files | 17,693 | 1 | 2 | success |
| django-string | haiku | grep | 1.00 | 1/1 files | 13,229 | 1 | 2 | success |
| django-string | sonnet | ariadne-32 | 1.00 | 1/1 files | 12,765 | 1 | 2 | success |
| django-string | sonnet | codebase-memory-mcp | 1.00 | 1/1 files | 13,893 | 1 | 2 | success |
| django-string | sonnet | codegraph | 1.00 | 1/1 files | 15,713 | 1 | 2 | success |
| django-string | sonnet | grep | 1.00 | 1/1 files | 11,469 | 1 | 2 | success |
| django-tests | haiku | ariadne-32 | 1.00 | 6/6 found, 6 given | 109,414 | 12 | 13 | success |
| django-tests | haiku | codebase-memory-mcp | 1.00 | 6/6 found, 6 given | 78,992 | 7 | 8 | success |
| django-tests | haiku | codegraph | 1.00 | 6/6 found, 6 given | 84,012 | 7 | 8 | success |
| django-tests | haiku | grep | 1.00 | 6/6 found, 6 given | 54,591 | 7 | 8 | success |
| django-tests | sonnet | ariadne-32 | 0.28 | 6/6 found, 37 given | 199,464 | 24 | 25 | success |
| django-tests | sonnet | codebase-memory-mcp | 0.18 | 6/6 found, 60 given | 169,795 | 17 | 18 | success |
| django-tests | sonnet | codegraph | 0.14 | 6/6 found, 79 given | 197,475 | 15 | 16 | success |
| django-tests | sonnet | grep | 0.14 | 6/6 found, 82 given | 377,324 | 23 | 24 | success |
| rust-callers | haiku | ariadne-32 | 1.00 | 12/12 found, 12 given | 62,310 | 6 | 7 | success |
| rust-callers | haiku | codebase-memory-mcp | 0.92 | 11/12 found, 12 given | 37,312 | 2 | 3 | success |
| rust-callers | haiku | codegraph | 1.00 | 12/12 found, 12 given | 61,970 | 6 | 7 | success |
| rust-callers | haiku | grep | 1.00 | 12/12 found, 12 given | 59,210 | 8 | 9 | success |
| rust-callers | sonnet | ariadne-32 | 1.00 | 12/12 found, 12 given | 28,164 | 4 | 5 | success |
| rust-callers | sonnet | codebase-memory-mcp | 1.00 | 12/12 found, 12 given | 30,165 | 4 | 5 | success |
| rust-callers | sonnet | codegraph | 1.00 | 12/12 found, 12 given | 30,685 | 4 | 5 | success |
| rust-callers | sonnet | grep | 1.00 | 12/12 found, 12 given | 26,443 | 4 | 5 | success |
| rust-impact | haiku | ariadne-32 | 1.00 | 7/7 found, 7 given | 43,384 | 4 | 5 | success |
| rust-impact | haiku | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 43,392 | 4 | 5 | success |
| rust-impact | haiku | codegraph | 1.00 | 7/7 found, 7 given | 51,722 | 3 | 4 | success |
| rust-impact | haiku | grep | 1.00 | 7/7 found, 7 given | 39,864 | 4 | 5 | success |
| rust-impact | sonnet | ariadne-32 | 1.00 | 7/7 found, 7 given | 24,051 | 3 | 4 | success |
| rust-impact | sonnet | codebase-memory-mcp | 1.00 | 7/7 found, 7 given | 25,765 | 3 | 4 | success |
| rust-impact | sonnet | codegraph | 1.00 | 7/7 found, 7 given | 27,038 | 3 | 4 | success |
| rust-impact | sonnet | grep | 1.00 | 7/7 found, 7 given | 32,174 | 4 | 5 | success |
| rust-path | haiku | ariadne-32 | 1.00 | chain is real | 62,186 | 5 | 6 | success |
| rust-path | haiku | codebase-memory-mcp | 1.00 | chain is real | 41,891 | 5 | 6 | success |
| rust-path | haiku | codegraph | 1.00 | chain is real | 63,658 | 3 | 4 | success |
| rust-path | haiku | grep | 1.00 | chain is real | 36,873 | 4 | 5 | success |
| rust-path | sonnet | ariadne-32 | 1.00 | chain is real | 33,179 | 6 | 7 | success |
| rust-path | sonnet | codebase-memory-mcp | 1.00 | chain is real | 28,011 | 4 | 5 | success |
| rust-path | sonnet | codegraph | 1.00 | chain is real | 42,636 | 3 | 4 | success |
| rust-path | sonnet | grep | 1.00 | chain is real | 30,162 | 5 | 6 | success |
| rust-string | haiku | ariadne-32 | 1.00 | 1/1 files | 14,629 | 1 | 2 | success |
| rust-string | haiku | codebase-memory-mcp | 1.00 | 1/1 files | 15,699 | 1 | 2 | success |
| rust-string | haiku | codegraph | 1.00 | 1/1 files | 17,421 | 1 | 2 | success |
| rust-string | haiku | grep | 1.00 | 1/1 files | 13,261 | 1 | 2 | success |
| rust-string | sonnet | ariadne-32 | 1.00 | 1/1 files | 12,805 | 1 | 2 | success |
| rust-string | sonnet | codebase-memory-mcp | 1.00 | 1/1 files | 13,941 | 1 | 2 | success |
| rust-string | sonnet | codegraph | 1.00 | 1/1 files | 15,753 | 1 | 2 | success |
| rust-string | sonnet | grep | 1.00 | 1/1 files | 11,509 | 1 | 2 | success |
| rust-tests | haiku | ariadne-32 | 1.00 | 18/18 found, 18 given | 61,587 | 6 | 7 | success |
| rust-tests | haiku | codebase-memory-mcp | 1.00 | 18/18 found, 18 given | 83,521 | 7 | 8 | success |
| rust-tests | haiku | codegraph | 1.00 | 18/18 found, 18 given | 66,404 | 5 | 6 | success |
| rust-tests | haiku | grep | 1.00 | 18/18 found, 18 given | 31,314 | 2 | 3 | success |
| rust-tests | sonnet | ariadne-32 | 1.00 | 18/18 found, 18 given | 38,052 | 3 | 4 | success |
| rust-tests | sonnet | codebase-memory-mcp | 1.00 | 18/18 found, 18 given | 73,011 | 4 | 5 | success |
| rust-tests | sonnet | codegraph | 1.00 | 18/18 found, 18 given | 77,523 | 4 | 5 | success |
| rust-tests | sonnet | grep | 1.00 | 18/18 found, 18 given | 48,662 | 6 | 7 | success |
