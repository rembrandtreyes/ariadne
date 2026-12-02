# Tests affected by a change

Measures whether `ariadne check` lists the tests a pull request needed, on
TypeScript repositories tested with vitest or jest.

```bash
bench/affected/run.sh                       # every repository, writes results/affected-tests.json
bench/affected/run.sh --repo vite --prs 5   # one repository, fewer pull requests
bench/affected/run.sh report                # the table again, from the results
```

Needs `cargo`, `git` and `python3`. The first run clones the pinned
repositories; clones and worktrees are cached under `bench/affected/.cache/`.

## What is replayed

For each repository in `repos.json`, pinned to a commit, the most recent
squash-merged pull requests before the pin (a first-parent commit with one
parent whose subject ends in `(#N)`) that modify at least one test file and
at least one other JavaScript or TypeScript file. For each:

1. A worktree is checked out at the pull request's base, the squashed
   commit's parent. It holds no index.
2. Only the pull request's changes to files that are not tests are applied
   to it: the test files stay as they were at the base.
3. `ariadne check --diff <base> --format json` runs on the worktree. With no
   index present it indexes the base and the working tree, as a CI job does,
   and the time taken is the time per check.
4. The **targets** are the test files that existed at the base and that the
   pull request modified: the tests its author had to touch. A target is
   **found** when `affected_tests` lists a test of that file.

Each figure is counted twice: from the tests `affected_tests` lists with
`via: "call"`, whose code calls what the change touched, and from those and
the tests listed with `via: "import"`, whose file loads a changed file
through imports, `require`, `import()` or a mock.

| Term | Meaning |
|---|---|
| Test file | A file the runners find by default (`*.test.*`, `*.spec.*`, or under `__tests__/`, with a `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs` or `.cjs` extension) that declares a test with `it`, `test` or `describe`. A file under `__tests__/` that declares none, such as a fixture, is not one: nothing in it can be listed. |
| Recall | Targets found ÷ targets, file by file, pooled over every pull request |
| Share selected | Distinct test files `affected_tests` lists ÷ test files in the repository at the base. The table gives the median over a repository's pull requests. |
| Imports from a changed file | The `distance` of a test listed `via: "import"`: 1 when its file imports a changed file, one more for each file whose own code is between them. A barrel that only re-exports adds none. |

A pull request's own test changes are left out on purpose: with them, the
changed test files would be listed as changed themselves, at distance 0,
and recall would say nothing about the call or import graph.

## Repositories

| Repository | Runner | Layout |
|---|---|---|
| [formbricks](https://github.com/formbricks/formbricks) | vitest | Next.js app in a pnpm monorepo; tests beside the code; imports through `@/` from `apps/web/tsconfig.json` |
| [outline](https://github.com/outline/outline) | vitest | React and Koa app; tests beside the code; imports through `@server/`, `@shared/` and `~/` |
| [vite](https://github.com/vitejs/vite) | vitest | pnpm monorepo; tests in `__tests__/` directories |
| [react-hook-form](https://github.com/react-hook-form/react-hook-form) | jest | React library; tests in `src/__tests__/`, jest globals |
| [twenty](https://github.com/twentyhq/twenty) | jest | NestJS server and React front end in an Nx monorepo of 41,000 TypeScript files; each package has its own `tsconfig.json` aliases |

Each is pinned to its default branch on 2026-11-28 to 2026-12-01 (`repos.json`).
twenty replays 10 pull requests, the others 20.

## Results

`results/affected-tests.json` holds every pull request: its targets, the
test files listed, the functions touched, the verdict and the time. The
README's table of measured figures quotes the pooled line. Run on 4 cores
and 15 GB, one check at a time:

| Repository | Runner | Pull requests | Targets found | Recall | Missed, naming no changed function | Test files a PR selects (median) | Time per check (median, max) |
|---|---|---|---|---|---|---|---|
| formbricks | vitest | 20 | 143/279 | 51.3% | 67 | 0.5% | 94.5 s, 96.0 s |
| outline | vitest | 20 | 10/32 | 31.2% | 18 | 0.0% | 46.0 s, 47.8 s |
| react-hook-form | jest | 20 | 20/23 | 87.0% | 2 | 36.1% | 33.3 s, 33.6 s |
| twenty | jest | 10 | 21/29 | 72.4% | 4 | 0.1% | 333.4 s, 374.0 s |
| vite | vitest | 20 | 14/26 | 53.8% | 9 | 18.6% | 37.8 s, 39.7 s |
| **Pooled** | | 90 | 208/389 | **53.5%** | 100 | | 45.7 s, 374.0 s |

Of the 289 targets whose test file named a function the change touched, 208 were found (72.0%).

Pull requests with a parse-errors finding: 0 of 90.
Peak memory of a check: 3908 MB. Binary: ariadne 0.2.0.

A missed target, where one was traced, fell into one of these:

- **No call reaches it.** outline's API tests call routes over HTTP
  (`server.post("/api/pins.info")`) and the route handlers are anonymous
  functions passed to `router.post`; formbricks' Playwright specs drive a
  browser. Every outline miss traced was of this kind.
- **The change is not to a function.** A module-level value
  (`const nodeBuiltins = …` in vite) changed; no function's lines did.
- **The test was written for the change.** The target's tests did not call
  the changed code before the pull request: it added the test that does
  (outline's `Model.test.ts`).
- **Dispatch the source does not state.** A method reached through a
  plugin context or a callback held in an object.

The column of misses naming no changed function counts targets whose test
file, at the base, does not contain the name of any function the check
reported as touched: the first and third kinds, mostly. It is a text
search, so a common name (`i18n`) counts as named.

Much of the time of a check is the `git_history` phase of indexing the
working tree: 30 s of the 42 s outline takes to index, and 32 s of the
68 s formbricks takes.
