# Dashboard UI: two questions, two pictures (Vite + React + TypeScript)

**Status:** Proposed, with a working build in `ui/` · revised 2026-12-03
**Supersedes:** the "no build step" decision in `2026-11-30-dashboard-v3-design.md` §6

## Why change

The v3 UI is correct, accessible and tested, but it reads like a grey document: three of four views open with paragraphs, and the only graph is 16 static boxes, in a product whose point is a call graph with thousands of edges.

A first React spike fixed the looks but not the purpose. Its centrepiece, a WebGL "galaxy" of every symbol, was striking and answered no question anyone brings to the tool. It is gone.

## What the UI is for

Developers open Ariadne with one of two questions. Each gets one picture.

| Question | View | The picture |
| --- | --- | --- |
| "I'm about to change this function. What breaks, and what do I test?" | **Impact** | Reads left to right like the change itself: what the function uses, the function, then everything that calls it, one column per call away. Hover any function to light its path back to the change; click to make it the centre. |
| "How is this codebase built, and where is the risk?" | **Map** | Modules in dependency layers (entry points on top, foundations at the bottom). Each module is a box of its files, sized by lines and heated by change risk. |

### Readable on first sight

Someone opening either view for the first time should know what they are looking at and what to do without reading the side panel. So:

- **A caption above each picture**, where people look first. Its heading names the question ("How *repo* is built", "If you change *function*"); one sentence gives the answer with the numbers; a key explains every mark in the picture and says what to do next (hover, click, or start with a finding).
- **Hover cards** on every module, file and function say what it is, why it matters (lines, commits, callers, risk in words, how it connects to your change) and what clicking does.
- **The Map's rail is called "Start here"**, and every finding says "Show on the map", so there is an obvious first click.
- **Quiet at rest.** The Map draws only the main dependency trunks and loops until you hover or pick something, and labels only its top and bottom rows (with an arrow for the direction calls flow).
- **Plain words.** "Impact", "calls away", "loop", "Show test files"; no "trace", "hops" or "scope".

Everything else supports those two views:

- **Findings** (Map rail): plain sentences computed from the graph and git history, each with evidence that lights up on the map. Covered: change hotspots, module cycles, a dependency every module leans on, the widest-reaching function, functions that probably live in the wrong module, and self-contained modules.
- **Change details** (Impact rail): impact by distance, the tests to run, a suggested edit order, the source, **Open in editor**, and **Copy brief for agent**, which puts a Markdown change brief on the clipboard for a coding agent.
- **⌘K / `/`**: one box to jump to any function (opens Impact), file or module (opens Map).

Colour has one meaning each, everywhere: violet is the thread you're following, amber to red is change risk, green is tests, and module hues are identity only (small dots, never fills that compete with risk).

## Decision

| Layer | Choice | Why |
| --- | --- | --- |
| Build | Vite + React 19 + TypeScript (strict) | Large ecosystem, fast feedback, type safety end to end |
| Layout and drawing | Ariadne's own layered layout and flow layout, rendered as HTML + SVG; d3-hierarchy for treemaps | Both pictures are structured, not force-directed. Positions are deterministic, so the same input always draws the same picture |
| Motion | `motion` | Re-centring the Impact view animates each function to its new place, so you don't lose your bearings. Honours reduced motion |
| Data | TanStack Query | Caching, cancellation, retries |
| Type | Geist Sans and Geist Mono, self-hosted | Neutral, compact, excellent tabular numbers |
| WebGL / three.js | **Not used** | Neither question needs it. 3D graphs hide nodes behind each other and need camera steering |

### What we keep

- `cargo build` and `cargo install` must still work **without Node**. The built UI will be committed into `src/dashboard/static/`, with a CI job that rebuilds it and fails if the output differs.
- The strict CSP. The build runs under the production policy with zero violations: Vite emits no inline script, and React sets styles through CSSOM.
- Every v3 contract endpoint and the browser and accessibility suite in `tests/dashboard/`.

## Checks so far

- Strict TypeScript and the production build pass.
- axe reports no violations on any route (Map, file, module, Impact landing, Impact, not-found, the old `#/trace` links, palette) in either theme.
- Zero console errors at 1440px in both themes and at 400px, where both views become stacked lists.
- A browser smoke test covers the palette (keyboard and mouse), opening Impact, re-centring and back, copying the brief, file and module panels, pinning a finding, the tests toggle and the theme.

## API change

`/api/graph` nodes gain:

- `qualified_name`, so labels can tell `Database::open` from `Cache::open`.
- `scope`, per symbol (`analysis::scope::symbol_scope`). File scope was wrong in both directions for this: it counted Rust `mod tests` functions in production files as production callers, and production functions in mostly-test files as tests.

## One count of tests

Every test number on the Impact view (the caption, the stat, the chip under each column, the bars, "Tests to run", the copied brief and the suggestion cards on the landing page) comes from one list: every test that reaches the function at any distance, walking through test helpers too (`testsReaching` in `lib/graph.ts`). Each column's chip holds the tests that many calls away, and the last column also holds any further away, so the chips add up to the total.

Indexing marks every symbol in a test path as a test, in every language (`pipeline::parsing::mark_test_file_symbols`, using the same path rules), so this count agrees with the server's edit plan and the MCP `affected_tests` tool. Top-level code in a test file (`<module>`, where JS/TS `describe`/`it` blocks put their calls) counts as a test and is shown by its file name. The walk runs in the browser so the numbers appear with the picture, without waiting for the plan.

## Robustness plan for the full migration

1. **Shared types:** derive TypeScript from the Rust response structs with `ts-rs`, so API drift fails the build.
2. **Tests:** Vitest for the analysis layer (`lib/graph.ts`, `lib/findings.ts`); port the Playwright and axe suite to the React build; add visual snapshots per view and theme.
3. **Scale:** `/api/graph` is capped at 5,000 symbols. Larger repositories need a per-symbol neighbourhood endpoint for Trace, so the picture never depends on a truncated graph.

## Migration order

1. Switch `ariadne dash` to the React build (committed into `src/dashboard/static/`, with the CI drift check).
2. Port `tests/dashboard/` to the new routes.
3. Delete the v3 vanilla app.

## Open questions

- Findings use fixed thresholds (for example, a function "may be misplaced" when at least 70% of its links are with one other module). Should they be configurable in `ariadne.toml`?
- Should Ariadne exclude `src/dashboard/static/**` from its own index? Otherwise the committed build appears in its own analysis.
