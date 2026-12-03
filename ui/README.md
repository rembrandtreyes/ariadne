# Ariadne UI (React)

The next Ariadne dashboard: Vite + React + TypeScript. It answers two questions, each with one picture:

- **Impact:** "I'm about to change this function. What breaks, and what do I test?"
- **Map:** "How is this codebase built, and where is the risk?"

`ariadne dash` still serves the v3 app in `src/dashboard/static/` until this one replaces it. See `docs/superpowers/specs/2026-12-01-dashboard-ui-stack.md`.

Node is only needed to work on the UI. Building or installing Ariadne never needs it.

## Develop

Index a repository and serve its API:

```bash
ariadne index . && ariadne dash --port 1337
```

In another terminal, start the dev server:

```bash
cd ui && npm ci && ARIADNE_API=http://127.0.0.1:1337 npm run dev
```

The dev server proxies `/api` to the running dashboard. `changeOrigin` is required because the dashboard rejects any `Host` other than its own.

## Check

```bash
npm run typecheck
```

```bash
npm run build
```

`typecheck` runs strict TypeScript; `build` writes the production bundle to `dist/`.

## Layout

| Path | What |
| --- | --- |
| `src/api.ts` | Typed client and query hooks for the dashboard API |
| `src/App.tsx` | Top bar, routes (`#/map`, `#/impact/<id>`; `#/trace/<id>` still works), keyboard shortcuts |
| `src/views/MapView.tsx` | Caption and key, layered module map with risk-heated file tiles; "Start here" findings, file and module rails |
| `src/views/Trace.tsx` | Impact view: caption, left-to-right flow for one function, and its change details rail |
| `src/components/HoverCard.tsx` | Says what something is and what clicking it does, on hover |
| `src/components/Palette.tsx` | ⌘K / `/` search across functions, files and modules |
| `src/lib/graph.ts` | Call-graph index and breadth-first impact, shared by both views |
| `src/lib/findings.ts` | The sentences in "What stands out", with the evidence each one highlights |
| `src/lib/layered.ts` | Layer layout and edge routing for the map |
| `src/lib/model.ts` | Loads shared data once and derives the index, colours and findings |
| `src/styles.css` | Tokens (dark and light) and layout |
