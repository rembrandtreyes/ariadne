# Dashboard UI: move to Vite + React + TypeScript

**Status:** Proposed, with a working spike in `ui/` · 2026-12-01
**Supersedes:** the "no build step" decision in `2026-11-30-dashboard-v3-design.md` §6

## Why change

The v3 UI is correct, accessible and tested, but it looks like a grey document. Three of four views open with paragraphs, and the only "graph" is 16 static boxes, in a product whose whole point is a 16,000-edge call graph.

The cause is structural. The no-build rule shuts out the libraries that polished graph UIs are built on: WebGL graph renderers, interactive canvases, real layout algorithms, animation, and accessible component primitives. Rebuilding those by hand is slow and fragile.

## Decision

| Layer | Choice | Why |
| --- | --- | --- |
| Build | Vite + React 19 + TypeScript (strict) | Large ecosystem, fast feedback, type safety end to end |
| Big graphs | **sigma.js + graphology** (2D WebGL), ForceAtlas2 layout | Tens of thousands of nodes at interactive frame rates, and readable |
| Structured graphs | **React Flow** with Ariadne's own layered layout | Pan, zoom, keyboard focus and custom nodes. Layers come from the server, so agent and UI agree |
| Charts | d3 modules (hierarchy, scale) rendered as React SVG | Exact control, no chart-library look |
| Data | TanStack Query | Caching, cancellation, retries, stale-while-revalidate |
| 3D (three.js) | **Not the foundation.** Possibly one optional showcase view later | 3D graphs hide nodes behind each other, make depth ambiguous and need camera steering. They demo well and read badly |

### What we keep

- `cargo build` and `cargo install` must still work **without Node**. The built UI is committed into `src/dashboard/static/`, and a CI job rebuilds it and fails if the output differs from what's committed.
- The strict CSP. The spike was verified under the production policy with zero violations, because Vite emits no inline script and React styles go through CSSOM.
- Every v3 contract endpoint, the glossary content, and the browser and accessibility suite in `tests/dashboard/`.

## What the spike proves (`ui/`, demo artifact)

- **Galaxy:**
  - every production symbol and resolved call on a WebGL canvas, colored by module
  - modules start in their own regions, then a live ForceAtlas2 layout settles them into clusters
  - hovering isolates a neighbourhood, and search flies the camera to a symbol
  - "Show blast radius" plays a breadth-first ripple through the real call graph, hop by hop, with a per-hop tally
- **Architecture:**
  - modules in server-computed layers, with edges routed through the gaps
  - pan, zoom and keyboard focus
  - cycles drawn as animated red dashes
  - selecting a module traces its uses and used-by, with call counts, and re-fits the view
- **Hotspots:** a treemap where area is lines of code and color is risk, switchable to commits or callers.
- **Checks:**
  - strict TypeScript and the production build pass
  - zero console errors at 1440px in both themes and at 400px
  - runs under the production CSP

## Robustness plan for the full migration

1. **Shared types:** derive TypeScript from the Rust response structs with `ts-rs`, so API drift fails `cargo test` or the TypeScript build.
2. **Tests:**
   - Vitest for logic: layout, risk scale, blast BFS.
   - Port the existing Playwright and axe suite.
   - Add visual regression snapshots per view and theme.
3. **Accessibility:**
   - Each canvas view keeps its table alternative.
   - React Flow nodes get keyboard focus.
   - The Galaxy's search and inspector are fully keyboard-driven.
4. **Scale:**
   - Above about 5,000 symbols, the Galaxy starts at file level and expands on demand.
   - The ForceAtlas2 layout moves to a Web Worker, which needs `worker-src 'self'` added to the CSP.

## Migration order

1. Shell parity: ⌘K palette, Production / With tests, thread, Settings, glossary `<Term>`.
2. Symbol page (source, callers, a blast-radius subgraph drawn in sigma instead of rings) and Impact.
3. Health tables (TanStack Table with virtual scrolling).
4. Switch `ariadne dash` to the React build. Delete the v3 vanilla app once the e2e suite passes against React.

## Open questions

- Should the Galaxy also offer a "files" level (one node per file) as the default for large repositories?
- Should Ariadne exclude `src/dashboard/static/**` from its own self-index (`ariadne.toml`)? Otherwise the committed UI build appears in its own analysis.
