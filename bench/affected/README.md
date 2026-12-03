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
| Imports from a changed file | The `distance` of a test listed `via: "import"`: 1 when its file imports a changed file, one more for each file whose own code is between them, and one more for each import by package name or path alias into another package (the nearest directory with a `package.json`); a relative import adds none. A barrel that only re-exports adds none. |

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

| Repository | Runner | Pull requests | Targets | Recall, calls | Recall, calls + imports | Missed, naming no changed function | Test files a PR selects (median), calls | Test files a PR selects (median), calls + imports | Time per check (median, max) |
|---|---|---|---|---|---|---|---|---|---|
| formbricks | vitest | 20 | 279 | 146/279 = 52.3% | 257/279 = 92.1% | 17 | 0.5% | 11.1% | 89.0 s, 95.7 s |
| outline | vitest | 20 | 32 | 10/32 = 31.2% | 32/32 = 100.0% | 0 | 0.0% | 24.3% | 46.1 s, 47.4 s |
| react-hook-form | jest | 20 | 23 | 20/23 = 87.0% | 23/23 = 100.0% | 0 | 36.1% | 36.3% | 33.2 s, 33.5 s |
| twenty | jest | 10 | 29 | 21/29 = 72.4% | 29/29 = 100.0% | 0 | 0.1% | 0.3% | 330.6 s, 347.9 s |
| vite | vitest | 20 | 26 | 14/26 = 53.8% | 21/26 = 80.8% | 4 | 18.6% | 26.6% | 37.2 s, 38.5 s |
| **Pooled** | | 90 | 389 | 211/389 = **54.2%** | 362/389 = **93.1%** | 21 | 0.5% | 26.4% | 45.0 s, 347.9 s |

Of the 368 targets whose test file named a function the change touched, 362 were found (98.4%).

| Tests found through imports, taken up to | Recall | Test files a PR selects (median) |
|---|---|---|
| 1 import | 331/389 = 85.1% | 2.9% |
| 2 imports | 348/389 = 89.5% | 17.3% |
| 3 imports | 350/389 = 90.0% | 19.8% |
| any depth | 362/389 = 93.1% | 26.4% |

Pull requests with a parse-errors finding: 0 of 90.
Peak memory of a check: 3908 MB. Binary: ariadne 0.2.0.

Pooled over the targets, 93.1% are found and a typical pull request
selects 26.4% of a repository's test files. Recall of 90% or more with a
small selection is met in twenty (100% at 0.3%) and, taking the tests
found through imports only up to 2 imports, in formbricks (91.0% at 3.6%);
it is not met pooled or in the other three:

- **vite and react-hook-form** select 18.6% and 36.1% through calls alone.
  Their tests call `build`, `createServer` or `useForm`, which reach most
  of the code: a change to vite's `cssPostPlugin` is reached from 37 test
  files, through the plugin list every resolved config builds, and a change
  to react-hook-form's `createFormControl` from 62, through `useForm`.
- **outline**'s tests import `server/test/factories.ts`, which imports 39
  models, and `server/test/support.ts`, which loads the web service and
  with it every route. 69% of its targets lie within 3 imports, at 0.7%;
  the rest only past that, at 24.3%. Its API tests call routes by URL
  (`server.post("/api/pins.info")`), so no call reaches them.

A program that wants a smaller selection can keep the `via: "import"` tests
up to a `distance` of its choosing, and give up the recall the table above
prices.

All 27 missed targets were traced:

- **A browser drives the test (17).** 13 of formbricks' 22 misses are
  Playwright specs and 4 of vite's 5 are playground specs, run against a
  served app; neither calls nor imports the code under test.
- **The test was extended for the change (7, formbricks).** Before the pull
  request it did not use the changed code: two authorization tests import
  a function the change touched for the first time, a fixture gains a field
  the change added, and one pull request moved checks out of Playwright
  into unit tests of code it did not change.
- **The test is type-level (1).** formbricks' `contract.typecheck.test.ts`
  takes its subject with `import type`, which the check counts as no
  dependency because it is erased before the code runs.
- **The import goes to built output (1).** vite's `terser.spec.ts` imports
  `build` from `vite`, the package's own name, which resolves to its
  `dist/` entry and not to the source the change edits.
- **The path is computed (1).** formbricks loads a file with
  `require(require.resolve("…/cube.js"))`.

The column of misses naming no changed function counts targets whose test
file, at the base, does not contain the name of any function the check
reported as touched. It is a text search, so a common name (`i18n`)
counts as named.

Much of the time of a check is the `git_history` phase of indexing the
working tree: 30 s of the 42 s outline takes to index, and 32 s of the
68 s formbricks takes.
