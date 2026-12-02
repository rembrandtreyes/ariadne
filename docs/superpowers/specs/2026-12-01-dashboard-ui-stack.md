# Dashboard UI: two questions, two pictures (Vite + React + TypeScript)

**Status:** Proposed, with a working build in `ui/` · revised 2026-12-02
**Supersedes:** the "no build step" decision in `2026-11-30-dashboard-v3-design.md` §6

## Why change

The v3 UI is correct, accessible and tested, but it reads like a grey document: three of four views open with paragraphs, and the only graph is 16 static boxes, in a product whose point is a call graph with thousands of edges.

A first React spike fixed the looks but not the purpose. Its centrepiece, a WebGL "galaxy" of every symbol, was striking and answered no question anyone brings to the tool. It is gone.

## What the UI is for

Developers open Ariadne with one of two questions. Each gets one picture.

| Question | View | The picture |
| --- | --- | --- |
| "I'm about to change this function. What breaks, and what do I test?" | **Trace** | Callers fan out to the left by step (what a change reaches), callees to the right (what it relies on). Hover any function to light its thread back to the one you're changing; click to re-centre. |
| "How is this codebase built, and where is the risk?" | **Map** | Modules in dependency layers (entry points on top, foundations at the bottom). Each module is a box of its files, sized by lines and heated by change risk. |

Everything else supports those two views:

- **Findings** (Map rail): plain sentences computed from the graph and git history, each with evidence that lights up on the map. Covered: change hotspots, module cycles, a dependency every module leans on, the widest-reaching function, functions that probably live in the wrong module, and self-contained modules.
- **Change details** (Trace rail): a one-line verdict, impact by step, the tests to run, a suggested edit order, the source, **Open in editor**, and **Copy brief for agent**, which puts a Markdown change brief on the clipboard for a coding agent.
- **⌘K / `/`**: one box to jump to any function (opens Trace), file or module (opens Map).

Colour has one meaning each, everywhere: violet is the thread you're following, amber to red is change risk, green is tests, and module hues are identity only (small dots, never fills that compete with risk).

## Decision

| Layer | Choice | Why |
| --- | --- | --- |
| Build | Vite + React 19 + TypeScript (strict) | Large ecosystem, fast feedback, type safety end to end |
| Layout and drawing | Ariadne's own layered layout and flow layout, rendered as HTML + SVG; d3-hierarchy for treemaps | Both pictures are structured, not force-directed. Positions are deterministic, so the same input always draws the same picture |
| Motion | `motion` | Re-centring a trace animates each function to its new place, so you don't lose your bearings. Honours reduced motion |
| Data | TanStack Query | Caching, cancellation, retries |
| Type | Geist Sans and Geist Mono, self-hosted | Neutral, compact, excellent tabular numbers |
| WebGL / three.js | **Not used** | Neither question needs it. 3D graphs hide nodes behind each other and need camera steering |

### What we keep

- `cargo build` and `cargo install` must still work **without Node**. The built UI will be committed into `src/dashboard/static/`, with a CI job that rebuilds it and fails if the output differs.
- The strict CSP. The build runs under the production policy with zero violations: Vite emits no inline script, and React sets styles through CSSOM.
- Every v3 contract endpoint and the browser and accessibility suite in `tests/dashboard/`.

## Checks so far

- Strict TypeScript and the production build pass.
- axe reports no violations on any route (Map, file, module, Trace landing, Trace, not-found, palette) in either theme.
- Zero console errors at 1440px in both themes and at 400px, where both views become stacked lists.
- A browser smoke test covers the palette (keyboard and mouse), tracing, re-centring and back, copying the brief, file and module panels, pinning a finding, the tests toggle and the theme.

## API change

`/api/graph` nodes gain `qualified_name`, so labels can tell `Database::open` from `Cache::open`.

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
