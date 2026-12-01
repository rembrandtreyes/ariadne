# Ariadne UI (React)

The next Ariadne dashboard: Vite + React + TypeScript, with sigma.js (WebGL) and React Flow. It is in progress. `ariadne dash` still serves the v3 app in `src/dashboard/static/` until this one reaches parity. See `docs/superpowers/specs/2026-12-01-dashboard-ui-stack.md`.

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
| `src/views/Galaxy.tsx` | WebGL call graph, ForceAtlas2 layout, blast-radius animation |
| `src/views/Architecture.tsx` | Module map (React Flow) on `src/lib/layered.ts` |
| `src/views/Hotspots.tsx` | Change-risk treemap |
| `src/lib/palette.ts` | Module and risk colors |
| `src/styles.css` | Tokens (dark and light) and layout |
