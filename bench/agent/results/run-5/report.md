# Agent benchmark: run `run-5`

Structural accuracy is the mean score over the callers, impact, call-path and tests tasks; the interval is a 95% bootstrap interval. Tokens are billed tokens per run.

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 28 | 0.924 | 0.844 – 0.974 | n/a | 116,112 | 14 | 15 | 32 | 0 |
| ariadne | 28 | 0.918 | 0.838 – 0.970 | n/a | 31,009 | 2 | 3 | 12 | 0 |
| codegraph | 28 | 0.883 | 0.783 – 0.958 | n/a | 151,419 | 13 | 14 | 28 | 0 |
| codebase-memory-mcp | 28 | 0.887 | 0.783 – 0.964 | n/a | 112,666 | 12.5 | 13.5 | 30 | 0 |

## Small repository

| Arm | Runs | Structural accuracy | 95% interval | Control | Median tokens | Median tool calls | Median turns | Median seconds | Unfinished |
|---|---|---|---|---|---|---|---|---|---|
| grep | 28 | 0.924 | 0.844 – 0.974 | n/a | 116,112 | 14 | 15 | 32 | 0 |
| ariadne | 28 | 0.918 | 0.838 – 0.970 | n/a | 31,009 | 2 | 3 | 12 | 0 |
| codegraph | 28 | 0.883 | 0.783 – 0.958 | n/a | 151,419 | 13 | 14 | 28 | 0 |
| codebase-memory-mcp | 28 | 0.887 | 0.783 – 0.964 | n/a | 112,666 | 12.5 | 13.5 | 30 | 0 |

## Against grep-only, structural tasks

Paired by task and model tier; two-sided sign-flip permutation test.

| Arm | Pairs | Mean score difference | Better / worse | p | Median tokens, medium (arm / grep) | Median tokens, large (arm / grep) |
|---|---|---|---|---|---|---|
| ariadne | 28 | -0.006 | 6 / 5 | 0.4178 | n/a | n/a |
| codegraph | 28 | -0.041 | 4 / 5 | 0.1879 | n/a | n/a |
| codebase-memory-mcp | 28 | -0.037 | 4 / 6 | 0.1868 | n/a | n/a |

## Every run

| Task | Tier | Arm | Score | Judged | Tokens | Tool calls | Turns | Stop |
|---|---|---|---|---|---|---|---|---|
| impeccable-callers-hard-1 | haiku | ariadne | 1.00 | 21/21 found, 21 given | 26,689 | 2 | 3 | success |
| impeccable-callers-hard-1 | haiku | codebase-memory-mcp | 1.00 | 21/21 found, 21 given | 67,795 | 9 | 10 | success |
| impeccable-callers-hard-1 | haiku | codegraph | 1.00 | 21/21 found, 21 given | 116,830 | 10 | 11 | success |
| impeccable-callers-hard-1 | haiku | grep | 1.00 | 21/21 found, 21 given | 68,433 | 11 | 12 | success |
| impeccable-callers-hard-1 | sonnet | ariadne | 1.00 | 21/21 found, 21 given | 23,908 | 2 | 3 | success |
| impeccable-callers-hard-1 | sonnet | codebase-memory-mcp | 1.00 | 21/21 found, 21 given | 94,766 | 11 | 12 | success |
| impeccable-callers-hard-1 | sonnet | codegraph | 1.00 | 21/21 found, 21 given | 101,331 | 6 | 7 | success |
| impeccable-callers-hard-1 | sonnet | grep | 1.00 | 21/21 found, 21 given | 80,812 | 4 | 5 | success |
| impeccable-callers-hard-2 | haiku | ariadne | 0.86 | 9/12 found, 9 given | 25,514 | 2 | 3 | success |
| impeccable-callers-hard-2 | haiku | codebase-memory-mcp | 0.89 | 12/12 found, 15 given | 95,208 | 10 | 11 | success |
| impeccable-callers-hard-2 | haiku | codegraph | 1.00 | 12/12 found, 12 given | 87,863 | 13 | 14 | success |
| impeccable-callers-hard-2 | haiku | grep | 0.89 | 12/12 found, 15 given | 101,669 | 9 | 10 | success |
| impeccable-callers-hard-2 | sonnet | ariadne | 0.86 | 9/12 found, 9 given | 22,817 | 2 | 3 | success |
| impeccable-callers-hard-2 | sonnet | codebase-memory-mcp | 1.00 | 12/12 found, 12 given | 58,877 | 6 | 7 | success |
| impeccable-callers-hard-2 | sonnet | codegraph | 0.89 | 12/12 found, 15 given | 64,360 | 7 | 8 | success |
| impeccable-callers-hard-2 | sonnet | grep | 1.00 | 12/12 found, 12 given | 67,471 | 7 | 8 | success |
| impeccable-callers-hard-3 | haiku | ariadne | 1.00 | 16/16 found, 16 given | 27,318 | 2 | 3 | success |
| impeccable-callers-hard-3 | haiku | codebase-memory-mcp | 0.97 | 15/16 found, 15 given | 268,021 | 25 | 26 | success |
| impeccable-callers-hard-3 | haiku | codegraph | 0.97 | 15/16 found, 15 given | 295,884 | 32 | 33 | success |
| impeccable-callers-hard-3 | haiku | grep | 0.97 | 15/16 found, 15 given | 295,656 | 26 | 27 | success |
| impeccable-callers-hard-3 | sonnet | ariadne | 1.00 | 16/16 found, 16 given | 34,436 | 3 | 4 | success |
| impeccable-callers-hard-3 | sonnet | codebase-memory-mcp | 0.97 | 15/16 found, 15 given | 68,728 | 8 | 9 | success |
| impeccable-callers-hard-3 | sonnet | codegraph | 1.00 | 16/16 found, 16 given | 75,806 | 7 | 8 | success |
| impeccable-callers-hard-3 | sonnet | grep | 1.00 | 16/16 found, 16 given | 97,672 | 13 | 14 | success |
| impeccable-impact-hard-1 | haiku | ariadne | 1.00 | 23/23 found, 23 given | 81,498 | 6 | 7 | success |
| impeccable-impact-hard-1 | haiku | codebase-memory-mcp | 1.00 | 23/23 found, 23 given | 162,627 | 14 | 15 | success |
| impeccable-impact-hard-1 | haiku | codegraph | 1.00 | 23/23 found, 23 given | 139,316 | 6 | 7 | success |
| impeccable-impact-hard-1 | haiku | grep | 1.00 | 23/23 found, 23 given | 167,702 | 7 | 8 | success |
| impeccable-impact-hard-1 | sonnet | ariadne | 1.00 | 23/23 found, 23 given | 40,828 | 4 | 5 | success |
| impeccable-impact-hard-1 | sonnet | codebase-memory-mcp | 1.00 | 23/23 found, 23 given | 74,309 | 6 | 7 | success |
| impeccable-impact-hard-1 | sonnet | codegraph | 1.00 | 23/23 found, 23 given | 93,225 | 6 | 7 | success |
| impeccable-impact-hard-1 | sonnet | grep | 1.00 | 23/23 found, 23 given | 70,223 | 6 | 7 | success |
| impeccable-tests-hard-1 | haiku | ariadne | 1.00 | 13/13 found, 13 given | 27,369 | 2 | 3 | success |
| impeccable-tests-hard-1 | haiku | codebase-memory-mcp | 1.00 | 13/13 found, 13 given | 55,400 | 5 | 6 | success |
| impeccable-tests-hard-1 | haiku | codegraph | 1.00 | 13/13 found, 13 given | 138,316 | 5 | 6 | success |
| impeccable-tests-hard-1 | haiku | grep | 1.00 | 13/13 found, 13 given | 92,774 | 10 | 11 | success |
| impeccable-tests-hard-1 | sonnet | ariadne | 1.00 | 13/13 found, 13 given | 24,595 | 2 | 3 | success |
| impeccable-tests-hard-1 | sonnet | codebase-memory-mcp | 1.00 | 13/13 found, 13 given | 53,151 | 5 | 6 | success |
| impeccable-tests-hard-1 | sonnet | codegraph | 1.00 | 13/13 found, 13 given | 68,755 | 6 | 7 | success |
| impeccable-tests-hard-1 | sonnet | grep | 1.00 | 13/13 found, 13 given | 55,733 | 7 | 8 | success |
| tauri-callers-hard-1 | haiku | ariadne | 0.74 | 10/10 found, 17 given | 38,304 | 4 | 5 | success |
| tauri-callers-hard-1 | haiku | codebase-memory-mcp | 0.77 | 10/10 found, 16 given | 420,075 | 29 | 30 | success |
| tauri-callers-hard-1 | haiku | codegraph | 0.80 | 10/10 found, 15 given | 356,148 | 20 | 21 | success |
| tauri-callers-hard-1 | haiku | grep | 0.80 | 10/10 found, 15 given | 140,251 | 20 | 21 | success |
| tauri-callers-hard-1 | sonnet | ariadne | 0.77 | 10/10 found, 16 given | 33,896 | 3 | 4 | success |
| tauri-callers-hard-1 | sonnet | codebase-memory-mcp | 0.77 | 10/10 found, 16 given | 116,881 | 12 | 13 | success |
| tauri-callers-hard-1 | sonnet | codegraph | 0.69 | 9/10 found, 16 given | 79,180 | 12 | 13 | success |
| tauri-callers-hard-1 | sonnet | grep | 0.77 | 10/10 found, 16 given | 83,392 | 12 | 13 | success |
| tauri-callers-hard-2 | haiku | ariadne | 0.84 | 13/13 found, 18 given | 27,066 | 2 | 3 | success |
| tauri-callers-hard-2 | haiku | codebase-memory-mcp | 0.81 | 13/13 found, 19 given | 497,554 | 37 | 38 | success |
| tauri-callers-hard-2 | haiku | codegraph | 0.84 | 13/13 found, 18 given | 434,212 | 13 | 14 | success |
| tauri-callers-hard-2 | haiku | grep | 0.84 | 13/13 found, 18 given | 158,534 | 24 | 25 | success |
| tauri-callers-hard-2 | sonnet | ariadne | 0.84 | 13/13 found, 18 given | 23,980 | 2 | 3 | success |
| tauri-callers-hard-2 | sonnet | codebase-memory-mcp | 0.84 | 13/13 found, 18 given | 73,243 | 13 | 14 | success |
| tauri-callers-hard-2 | sonnet | codegraph | 0.84 | 13/13 found, 18 given | 90,455 | 12 | 13 | success |
| tauri-callers-hard-2 | sonnet | grep | 0.81 | 13/13 found, 19 given | 144,596 | 18 | 19 | success |
| tauri-tests-hard-1 | haiku | ariadne | 0.89 | 12/12 found, 15 given | 31,271 | 2 | 3 | success |
| tauri-tests-hard-1 | haiku | codebase-memory-mcp | 0.89 | 12/12 found, 15 given | 108,452 | 10 | 11 | success |
| tauri-tests-hard-1 | haiku | codegraph | 0.96 | 12/12 found, 13 given | 292,932 | 14 | 15 | success |
| tauri-tests-hard-1 | haiku | grep | 0.96 | 12/12 found, 13 given | 163,904 | 11 | 12 | success |
| tauri-tests-hard-1 | sonnet | ariadne | 0.89 | 12/12 found, 15 given | 28,090 | 2 | 3 | success |
| tauri-tests-hard-1 | sonnet | codebase-memory-mcp | 0.96 | 12/12 found, 13 given | 46,905 | 5 | 6 | success |
| tauri-tests-hard-1 | sonnet | codegraph | 0.89 | 12/12 found, 15 given | 163,523 | 8 | 9 | success |
| tauri-tests-hard-1 | sonnet | grep | 0.96 | 12/12 found, 13 given | 51,701 | 7 | 8 | success |
| uv-callers-hard-1 | haiku | ariadne | 1.00 | 12/12 found, 12 given | 65,900 | 8 | 9 | success |
| uv-callers-hard-1 | haiku | codebase-memory-mcp | 1.00 | 12/12 found, 12 given | 502,298 | 20 | 21 | success |
| uv-callers-hard-1 | haiku | codegraph | 0.96 | 11/12 found, 11 given | 482,710 | 17 | 18 | success |
| uv-callers-hard-1 | haiku | grep | 0.96 | 11/12 found, 11 given | 228,914 | 20 | 21 | success |
| uv-callers-hard-1 | sonnet | ariadne | 1.00 | 12/12 found, 12 given | 49,956 | 6 | 7 | success |
| uv-callers-hard-1 | sonnet | codebase-memory-mcp | 1.00 | 12/12 found, 12 given | 123,289 | 16 | 17 | success |
| uv-callers-hard-1 | sonnet | codegraph | 0.86 | 9/12 found, 9 given | 95,541 | 13 | 14 | success |
| uv-callers-hard-1 | sonnet | grep | 1.00 | 12/12 found, 12 given | 124,538 | 16 | 17 | success |
| uv-callers-hard-2 | haiku | ariadne | 1.00 | 16/16 found, 16 given | 26,760 | 2 | 3 | success |
| uv-callers-hard-2 | haiku | codebase-memory-mcp | 1.00 | 16/16 found, 16 given | 105,263 | 5 | 6 | success |
| uv-callers-hard-2 | haiku | codegraph | 1.00 | 16/16 found, 16 given | 179,846 | 12 | 13 | success |
| uv-callers-hard-2 | haiku | grep | 1.00 | 16/16 found, 16 given | 73,684 | 5 | 6 | success |
| uv-callers-hard-2 | sonnet | ariadne | 1.00 | 16/16 found, 16 given | 23,960 | 2 | 3 | success |
| uv-callers-hard-2 | sonnet | codebase-memory-mcp | 1.00 | 16/16 found, 16 given | 55,725 | 9 | 10 | success |
| uv-callers-hard-2 | sonnet | codegraph | 1.00 | 16/16 found, 16 given | 75,151 | 4 | 5 | success |
| uv-callers-hard-2 | sonnet | grep | 1.00 | 16/16 found, 16 given | 50,324 | 9 | 10 | success |
| uv-callers-hard-3 | haiku | ariadne | 1.00 | 16/16 found, 16 given | 30,747 | 2 | 3 | success |
| uv-callers-hard-3 | haiku | codebase-memory-mcp | 1.00 | 16/16 found, 16 given | 219,046 | 11 | 12 | success |
| uv-callers-hard-3 | haiku | codegraph | 1.00 | 16/16 found, 16 given | 168,423 | 13 | 14 | success |
| uv-callers-hard-3 | haiku | grep | 1.00 | 16/16 found, 16 given | 107,686 | 15 | 16 | success |
| uv-callers-hard-3 | sonnet | ariadne | 1.00 | 16/16 found, 16 given | 27,314 | 2 | 3 | success |
| uv-callers-hard-3 | sonnet | codebase-memory-mcp | 1.00 | 16/16 found, 16 given | 69,694 | 13 | 14 | success |
| uv-callers-hard-3 | sonnet | codegraph | 1.00 | 16/16 found, 16 given | 95,278 | 13 | 14 | success |
| uv-callers-hard-3 | sonnet | grep | 1.00 | 16/16 found, 16 given | 72,886 | 16 | 17 | success |
| uv-impact-hard-1 | haiku | ariadne | 1.00 | 52/52 found, 52 given | 52,962 | 3 | 4 | success |
| uv-impact-hard-1 | haiku | codebase-memory-mcp | 0.95 | 52/52 found, 58 given | 955,586 | 32 | 33 | success |
| uv-impact-hard-1 | haiku | codegraph | 0.95 | 52/52 found, 58 given | 1,108,926 | 31 | 32 | success |
| uv-impact-hard-1 | haiku | grep | 0.93 | 52/52 found, 60 given | 592,821 | 35 | 36 | success |
| uv-impact-hard-1 | sonnet | ariadne | 0.95 | 52/52 found, 58 given | 98,846 | 6 | 7 | success |
| uv-impact-hard-1 | sonnet | codebase-memory-mcp | 0.95 | 52/52 found, 58 given | 365,173 | 25 | 26 | success |
| uv-impact-hard-1 | sonnet | codegraph | 0.95 | 52/52 found, 58 given | 372,779 | 23 | 24 | success |
| uv-impact-hard-1 | sonnet | grep | 0.95 | 52/52 found, 58 given | 303,322 | 24 | 25 | success |
| uv-impact-hard-2 | haiku | ariadne | 1.00 | 20/20 found, 20 given | 37,357 | 2 | 3 | success |
| uv-impact-hard-2 | haiku | codebase-memory-mcp | 1.00 | 20/20 found, 20 given | 269,533 | 18 | 19 | success |
| uv-impact-hard-2 | haiku | codegraph | 1.00 | 20/20 found, 20 given | 440,095 | 17 | 18 | success |
| uv-impact-hard-2 | haiku | grep | 1.00 | 20/20 found, 20 given | 279,037 | 19 | 20 | success |
| uv-impact-hard-2 | sonnet | ariadne | 1.00 | 20/20 found, 20 given | 33,850 | 2 | 3 | success |
| uv-impact-hard-2 | sonnet | codebase-memory-mcp | 1.00 | 20/20 found, 20 given | 218,873 | 16 | 17 | success |
| uv-impact-hard-2 | sonnet | codegraph | 1.00 | 20/20 found, 20 given | 250,254 | 13 | 14 | success |
| uv-impact-hard-2 | sonnet | grep | 0.97 | 19/20 found, 19 given | 210,111 | 16 | 17 | success |
| uv-tests-hard-1 | haiku | ariadne | 1.00 | 14/14 found, 14 given | 82,549 | 6 | 7 | success |
| uv-tests-hard-1 | haiku | codebase-memory-mcp | 0.07 | 14/14 found, 379 given | 3,092,034 | 48 | 49 | success |
| uv-tests-hard-1 | haiku | codegraph | 0.07 | 14/14 found, 379 given | 1,652,979 | 47 | 48 | success |
| uv-tests-hard-1 | haiku | grep | 1.00 | 14/14 found, 14 given | 236,945 | 17 | 18 | success |
| uv-tests-hard-1 | sonnet | ariadne | 0.07 | 14/14 found, 378 given | 121,836 | 8 | 9 | success |
| uv-tests-hard-1 | sonnet | codebase-memory-mcp | 0.01 | 1/14 found, 366 given | 1,490,151 | 28 | 29 | success |
| uv-tests-hard-1 | sonnet | codegraph | 0.07 | 14/14 found, 379 given | 1,403,558 | 26 | 27 | success |
| uv-tests-hard-1 | sonnet | grep | 0.07 | 14/14 found, 379 given | 2,835,999 | 45 | 46 | success |
