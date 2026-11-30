# Ariadne Dashboard v3: Review and Design Spec

**Status:** Proposal · 2026-11-30
**Prototype:** [`mockups/v3/`](../../../mockups/v3/), running on a real index of this repository (147 files, 1,195 symbols, 13,461 calls, 47 commits). To view it: `cd mockups/v3 && python3 -m http.server 8000`, then open `http://localhost:8000`.

## Summary

The v2 dashboard (Signal + Void) looks good in mockups. On a real index it says very little, and it has two security holes. Every module reads 100% healthy. Every "Top Risk" is labelled LOW. All 12 entry points render as `<module>`. The architecture view has no edges. Meanwhile Ariadne's main differentiator, change frequency fused with structural reach, appears nowhere.

**Recommendation:** rebuild the dashboard as a calm, dense, keyboard-first instrument with five surfaces:

- **Overview**
- **Map**
- **Symbol**
- **Impact**
- **Health**

On top of those, it adds a ⌘K palette, a production/tests scope switch, and a **thread**: a visible trail of the investigation that can be copied as context for an AI agent.

We keep the zero-toolchain promise (`cargo build` only) and add about eight REST endpoints that mirror MCP tools that already exist. The plan ships in four phases. **Phase 0 (security and correctness fixes) should land now, whatever happens with the redesign.**

| Today (v2) | Proposed (v3) |
| --- | --- |
| ![current](../../assets/v3/current-signal.png) | ![overview](../../assets/v3/p-overview-dark.png) |
| ![current void](../../assets/v3/current-void.png) | ![map](../../assets/v3/p-map.png) |

---

## 1. Review: what is wrong today

**Method:** a release build indexed a clone of this repo, then the live dashboard was driven in headless Chromium. Every finding below was observed, not inferred.

### 1.1 Security (fix now)

| # | Finding | Evidence | Fix |
| --- | --- | --- | --- |
| S1 | **Any `Host` header is accepted.** A malicious page can use DNS rebinding to read indexed source through `/api/source`. Binding to 127.0.0.1 plus a CORS allowlist does not stop this. | `curl -H "Host: attacker.example:1337" 127.0.0.1:1337/api/source?id=100` returns 200 with the code. | Add middleware in `src/dashboard/mod.rs` that rejects any `Host` other than `127.0.0.1:<port>` or `localhost:<port>`. |
| S2 | **Script injection through repository paths.** `esc()` HTML-escapes, but a JS string inside an `onclick` attribute is decoded first, so `&#39;` becomes `'` again. | A repo containing `src/a');window.__pwned=1;('/mod.py`: clicking its module card sets `window.__pwned = 1`. This matters because the target user is someone opening a codebase they didn't write. | Remove every inline `onclick` built from data (`signal.js:154,190,224,259,287`). Use `data-*` attributes with delegated listeners, plus a CSP that forbids inline script. |
| S3 | Fonts load from Google's CDN, so a local tool calls a third party on every open, and the dashboard degrades offline. | `index.html:7-9` | Embed WOFF2 files in the binary. |

### 1.2 Correctness bugs

| # | Bug | Where | Evidence |
| --- | --- | --- | --- |
| B1 | The syntax highlighter corrupts code. It escapes first, then wraps with regexes: the number regex matches the `39` inside `&#39;`, and the keyword regex matches `class` inside the spans it already inserted. | `detail-panel.js:193-223` | Rust `fn f<'a>` renders as `fn f<&#39;a>`. JS `const s = "hello"` renders as `class="syn-string">"hello"`. Python strings are mangled the same way. Every JS/TS/Python line with a string or comment is affected. |
| B2 | The flow-particle animation leaks memory: each frame pushes a new `requestAnimationFrame` handle onto an array that is never trimmed. | `void-renderer.js:393-405` | `Void._particleRafs.length` grew from 2,464 to 4,984 in 3 s. |
| B3 | Clicking a module opens a symbol from a *different* module. The handler searches by module name and ranks by in/out degree, but `/api/search` returns 0 for both. | `void-renderer.js:160-176` | Clicking `db` opened `open_db` in `src/lsp/mod.rs`. |
| B4 | The re-index toast can never fire, because nothing ever writes the `last_indexed` metadata key. | `mod.rs` health handler; only `version` and `pipeline_generation` are ever set | `/api/health` returns `"last_indexed": ""`. |
| B5 | Void nodes overlap: sub-columns are 110px apart but cards are about 160px wide. No module edges are drawn, because the map uses file co-change pairs, not calls. | `void-renderer.js:247`, `:318-365` | Screenshot above: names truncated, no connections. |
| B6 | The module is derived by stripping a literal `src/` prefix, in four separate copies. This is wrong for repos without `src/` and disagrees with the server's grouping. | `signal.js:151,256,284`, `search.js:136` | n/a |
| B7 | Cycles from `/api/graph/insights` are raw ID strings (`["130","131"]`) and never rendered. | `api.rs` insights | n/a |
| B8 | Source previews overflow sideways with no visible scroll affordance. | `style.css` `.detail-panel__code` | Screenshot above. |

### 1.3 Signal quality (the bigger problem)

- **Health says nothing.** All 15 module bars are 100% green. The headline score of 68 is computed in the browser (`signal.js:50-65`) with coupling hard-coded to 0.8. That formula differs from the v2 spec and from MCP `get_codebase_health`, which returns a letter grade, so **the agent and the human get different verdicts.**
- **"Top Risks" are not risks.** They are `most_connected`, and all five are labelled LOW. `extract_symbols` appears twice, and generic names like `new` and `conn` are shown without qualification.
- **Entry points:** all 12 render as `<module>`. Detection also reports dashboard JS methods (`_healthColor`, `_classifyLayer`) and test fixtures.
- **Coupling** is dominated by co-change with tests (`mod.rs ↔ test_mcp_tools.rs`) and shows bare basenames. Which `mod.rs`?
- **Tests inflate everything, and there is no way to separate them.**
  - 39% of all calls into `src/` come from tests.
  - `Database::conn` has 225 callers, of which 139 are production code.
  - `resolve_calls` has a blast radius of 80, of which 71 are tests.
- **The differentiator is invisible.** Ariadne fuses git churn with fan-in, but no view shows it. Plotted, it gives a clear answer for this repo: `db/query.rs` (16 commits, 122 production callers) and `mcp/tools/mod.rs` (14 commits, 184 callers) carry most of the change risk.

### 1.4 Coverage

- The dashboard exposes **8 of 32** MCP tools.
- Four REST endpoints exist with no UI: `complexity_hotspots`, `god_objects`, `dependency_path`, `propose_edit_plan`.
- These MCP capabilities have no REST mirror at all: `blast_radius`, `get_call_chain`, `diff_impact`, `affected_tests`, `get_symbol_history`, `get_execution_flows`, `get_communities`, `get_codebase_health`, `get_heritage`, `get_api_endpoints`, `get_boundaries`.
- The README promises "interactive force-directed layouts, search, filtering". The force graph (`graph-renderer.js`, 961 lines) is served but never loaded by `index.html`. `/api/graph` (413 KB on this repo) is used only by that dead file.

### 1.5 Interaction, accessibility, craft

- **No URLs.** Refresh loses state, nothing can be linked, and the browser's back button does nothing.
- **Keyboard:** only `/` and `Esc` work. Cards are `div onclick` with no `tabindex` or role, and 0 focusable cards were measured.
- **CSS:** no `@media` queries at all, one `:focus` rule, no reduced-motion support, dark theme only. At 390px the search box shrinks to a 40px stub.
- **Look:** black, gold, glass and ambient orbs, with three typefaces. It reads as a generic AI dashboard and works against density.
- **Failure states:** when Signal fails to initialise, it logs to the console and leaves the page blank.

### 1.6 Code structure

- Eight static-file routes, each a copy-pasted handler in `mod.rs`.
- Global classes with static state, HTML built by string concatenation, and inline handlers. This is the pattern that produced S2 and B1.
- No frontend tests: `tests/test_dashboard.rs` covers the API only.

---

## 2. Goals and principles

**Who it is for:** an engineer, or someone directing an agent, working in a codebase they did not write. They come to it to:

1. **Orient:** what are the parts, and how do they depend on each other?
2. **Assess:** where does risk concentrate?
3. **Understand a symbol:** what it does, who calls it, what breaks if it changes.
4. **Plan a change:** what order to edit in, and which tests to run.
5. **Hand off:** give an agent exactly that context.

**Principles**

1. **Headline the finding.** Every screen opens with a sentence computed from the data ("Two files carry most of the change risk"), not with a logo or a score.
2. **Quiet when healthy, loud when not.** Colour marks risk only. Healthy is neutral grey, never green.
3. **Production first.** Tests are a scope, not noise. One switch (`t`) changes every count, chart and list.
4. **One picture per question.** No hairball. Each question gets the chart that answers it: a hotspot scatter, a layered map, a blast-radius ripple, edit-order steps, flow routes.
5. **Everything is a URL. Everything is reachable from the keyboard.**
6. **Same numbers as MCP.** The dashboard never computes a metric the agent cannot also see.
7. **Hand-off is a first-class action.** "Copy for agent" exists on every symbol, plan and thread.

### 2.1 Designing for every level, junior to principal

The same screen has to work for someone on their first day and for someone reviewing architecture. The rule is **plain words first, precision one click away, nothing hidden**:

| Need | Junior developer | Principal engineer | How v3 serves both |
| --- | --- | --- | --- |
| Vocabulary | "What is a blast radius?" | Exact definition and formula | Every metric label is a `<Term>`. Click it for: what it is, **how** it's computed, **so what**, and the **MCP tool** an agent would use. A full glossary is one keystroke away. |
| Orientation | "Where do I even start?" | Skip the hand-holding | A dismissible **Start here** with three intents (understand, change safely, find risk). Guidance callouts can be turned off globally in Settings. |
| Next action | Told what to do next | Wants to choose | Every screen ends in a concrete next step ("Plan a change", "Show tests", "Open in editor"). Nothing is forced. |
| Trust in numbers | Takes them as given | Wants provenance | Every card has **About this data**: the endpoint (copy as curl), the MCP tool, the formula, and freshness. |
| Precision | Pictures | Exact rows | Every chart has a **Table** view, sortable and filterable. The table is also the accessible alternative. |
| Speed | Mouse | Keyboard | ⌘K for everything; `g o / m / i / h`; `t` toggles scope; `?` lists shortcuts. Every action is reachable by keyboard. |
| Hand-off | Asks a teammate | Delegates to an agent | "Copy for agent" on a symbol, a change plan, and the whole thread. |
| Context | "Which file is this?" | Jump to code | **Open in editor** (VS Code, Cursor, JetBrains, Zed) at the exact line. |

**Copy rules:**

- Sentence case.
- Plain verbs.
- Numbers come with their unit and their scope ("139 production callers, +86 from tests").
- Never use an acronym without a Term.
- Headlines state the finding, never the chart type.

---

## 3. Information architecture

**Shell**

- Left rail: Overview, Map, Impact, Health. On phones it becomes a bottom tab bar.
- Top bar: breadcrumbs, ⌘K search, the Production / With tests scope switch, and index status.
- Main view.
- Right inspector. It overlays below 1180px and becomes a bottom sheet on phones.
- Bottom **thread bar**.

| Route | Surface | Answers |
| --- | --- | --- |
| `#overview` | Finding, key figures, hotspot scatter, ranked files, module table, cycles, unreachable code | "Where should I look?" |
| `#map`, `#module-<name>` | Layered module schematic plus inspector (uses / used by, files by risk, top symbols) | "How is this built?" |
| `#file-<n>` | Inspector over Overview: commits, callers, risk, symbols | "What is in this file?" |
| `#symbol-<id>` | Header, figures, narrative, source, blast-radius ripple, callers and callees by module | "What is this, and what does it touch?" |
| `#impact-<id>` | Edit order by depth, tests to run by file, execution-flow routes, copy plan | "How do I change it safely?" |
| `#health` | Sortable, filterable tables: hotspots, god objects, cycles, unreachable code, co-change | "Show me everything." |

**Keyboard**

| Keys | Action |
| --- | --- |
| `⌘K` / `Ctrl+K` / `/` | Open the palette |
| `g o`, `g m`, `g i`, `g h` | Switch view |
| `t` | Toggle tests scope |
| `Esc` | Close the inspector or palette |
| `↑` `↓` `↵` | Move through and open palette results |

---

## 4. Surfaces (as prototyped)

### Overview

- **Headline:** computed from file risk scores.
- **Figures:**
  - calls resolved: 74.8%, 10,063 of 13,461
  - change hotspots
  - module cycles
  - unreachable code in `src` (vs. fixtures)
  - share of callers that are tests
- **Main chart:** each file plotted by commits that touched it (x) against production callers (y, square-root scale), dot size = lines of code.
  - A shaded **iso-risk boundary** marks score ≥ 0.4, where score = `commits/max × √(callers/max)`.
  - The top files are labelled directly.
- **Beside it:** "Where to look first", the ranked files, with the score formula stated.
- **Module table:** each module's layer, symbols, files, lines, commits, and call counts in and out.

### Map

- Modules are placed in rows by **dependency layer**, computed with Tarjan SCC plus longest path over resolved calls, so calls flow downward. On this repo:

  ```
  crate → commands/watch → pipeline/mcp → services → db/graph/plugins
  ```

- Block width scales with √lines of code. A strip of file cells inside each block is coloured by the current mode: structure, commits, or callers.
- Edges that span more than one layer are **routed through gaps** between the blocks in the layers they cross. No edge passes under a module.
- Edge styles:
  - true cycles (same strongly connected component): red dashed
  - edges that run against the layering: amber dotted
  - single calls: hidden until a module is selected
- With tests in scope, a **tests lane** ranks what the test suite leans on (`db` 418 calls, `graph` 224).

### Symbol

- **Header:** kind, qualified name, `file:line`, signature.
- **Figures:** callers split into production and tests, calls out, blast radius split into production and tests, file commits, lines.
- **Narrative:** today's template text. Richer text comes via MCP.
- **Source:** rendered with a **tokenizing highlighter**. All 831 sample lines round-trip exactly.
- **Blast-radius ripple:** one ring per hop. Production dependents are filled; tests are hollow. Each ring is labelled "*k* hops · production of total". A clear wedge at the top keeps labels readable.
- **Callers and callees:** grouped by module. Tests are hidden until the scope includes them.

### Impact

- **Headline:** "Changing `run_full_pipeline` reaches 3 production symbols and 67 tests."
- **Edit order:** callers after callees, grouped by depth, with test steps filtered out.
- **Tests to run:** grouped by file, with a ready `cargo test --test …` line.
- **Execution flows:** shown as routes from the entry point to the change.
- **Copy plan for agent:** exports the plan as Markdown.

### Health

Every finding as a sortable, filterable table. Tests and fixtures are excluded unless the scope includes them. Rows link to symbols or files.

### ⌘K palette

- Fuzzy search over commands, modules, files and symbols. Matches are highlighted. Symbols are boosted by production fan-in.
- With no query, it shows **Recent** (from the thread), **Hotspots** and **Commands**.

### Thread

- Every place you visit becomes a knot on a line at the bottom of the screen. Click a knot to go back to it.
- **Copy for agent** produces a numbered Markdown summary with the key figures for each knot.

The thread is the product idea: Ariadne's thread, and the bridge from the human view to the agent.

---

## 5. Design system

**Voice:** a precise engineering instrument. Calm and dense until something needs attention.

| Token | Light | Dark | Use |
| --- | --- | --- | --- |
| `--bg` | `#F6F6F3` | `#0C0D0F` | page ground |
| `--panel` | `#FFFFFF` | `#131418` | cards, rail, bars |
| `--sunk` | `#EFEFEA` | `#17181C` | code, inputs, tracks |
| `--line` / `--line2` | `#E2E2DC` / `#CBCBC3` | `#24262B` / `#383A41` | hairlines / borders and edges |
| `--ink` / `--ink2` / `--ink3` | `#131416` / `#44464C` / `#62656C` | `#EDEDEF` / `#AEB0B7` / `#868991` | text tiers (`ink3` ≥ 4.5:1 on `bg`) |
| `--thread` | `#2F3DD4` | `#8F98FF` | selection, focus, paths, links, production dots |
| `--amber` | `#9A6100` | `#E8B04A` | caution, against-layer edges |
| `--red` | `#C42B33` | `#FF6B70` | risk ≥ threshold, cycles, unreachable code |

- **Colour rule:** colour appears only for *thread* (where you are, what is selected, what flows into it) or *risk*. Everything else is neutral.
- **Type:** IBM Plex Sans for interface text and IBM Plex Mono for symbols, paths and figures, both embedded as WOFF2 under the OFL. Sizes: 13px minimum, 14 body, 15 card titles, 16 lede, 26 figures, 26–36 headlines. Figures use tabular numerals.
- **Shape:** 4px spacing grid. Radii of 5 for chips, 7–8 for controls and blocks, 10 for cards, 12 for dialogs. Hairline borders, no glow, no glass. One soft shadow, on overlays only.
- **Motion:** 120–150ms state changes only. None under `prefers-reduced-motion`.
- **Components:**
  - rail item, segmented control, ⌘K palette, breadcrumb
  - figure strip, card, ranked list with twin bars, sortable table, inspector section
  - kind chip, tag
  - thread knot
  - code block with line gutter
  - charts: hotspot scatter, layered map, ripple, flow route
- **Accessibility:**
  - WCAG 2.2 AA contrast in both themes
  - visible focus ring in the thread colour
  - every map block focusable and operable with Enter or Space
  - charts carry `role="img"` and labels
  - colour is never the only signal: tags and dash patterns carry meaning too

---

## 6. Technical architecture

### Decision: keep the zero-toolchain promise (decided 2026-11-30: option A)

Robustness comes from construction and tests, not from a bundler:

- **Escaping by default.** htm templates compile to vnodes, so no data ever becomes markup.
- **A strict CSP**, with no inline script or style.
- **Server-computed metrics**, shared with MCP.
- **A dev-only type check**: `tsc --checkJs` for undefined names and missing exports.
- **CI browser tests** (`tests/dashboard/`): every route at 400, 720 and 1440px in both themes; keyboard paths; injection regressions; axe accessibility.

Node is needed only to run those tests. It is never needed to build or install Ariadne.

| Option | Pros | Cons |
| --- | --- | --- |
| **A. Native ES modules plus a few vendored micro-libraries (recommended)** | `cargo build` stays the only step. Modules give real files and imports. Vendored [Preact](https://preactjs.com) + [htm](https://github.com/developit/htm) (~10 KB) give components without JSX, and escape by default (kills S2-class bugs). | Contributors write some JS. No TypeScript checking (mitigate with JSDoc plus `// @ts-check` in editors). |
| B. Vite + Svelte/React with `dist/` committed | Best developer experience and ecosystem. | Breaks the "Rust developers only" promise. Committed build output drifts from source. |
| C. Keep v2's global classes and string HTML | No migration. | It is the pattern that produced S2, B1 and B2. |

### Building blocks

- **Serving:** `rust-embed` (or `include_dir`) behind one wildcard route, with correct MIME types, `ETag` and immutable caching for hashed assets. This replaces the eight hand-written handlers. `ARIADNE_DASH_DEV=1` serves from disk for live edits.
- **Security headers:**
  - `Host` allowlist (S1)
  - `Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:`
  - `X-Content-Type-Options: nosniff`

  No inline handlers anywhere. Data reaches the DOM through components or `textContent`.
- **Routing and state:** a hash router. Scope, map mode and table sort live in the URL so views can be linked.
- **Rendering:**
  - SVG for module-level views (up to about 80 nodes).
  - Canvas 2D with quadtree hit-testing for symbol-level graphs (thousands of nodes), behind semantic zoom from module to file to symbol.
  - **Layering, SCC detection and edge routing are computed in Rust** (petgraph is already a dependency), so MCP can expose the same architecture to agents.
- **Live updates:** `GET /api/events` (Server-Sent Events) emits `index.complete` with a generation number in `dash --watch`. This is the dashboard's own localhost channel: GET only and Host-checked. **MCP stays stdio-only**, per project policy.
- **Testing:**
  - Rust tests for each new endpoint.
  - A Playwright smoke suite against `tests/fixtures`, run in CI with `--trace off`. Every route must render with no console errors and no horizontal overflow at 400, 720 and 1440px.
  - A highlighter round-trip test (rendered text equals source text).
  - An axe accessibility pass.

---

## 7. API changes

### New endpoints, mirroring existing MCP tools and analyses

| Endpoint | Returns | Backs |
| --- | --- | --- |
| `GET /api/overview?scope=` | headline inputs, figures, health grade (shared with `get_codebase_health`) | Overview |
| `GET /api/architecture?include_tests=` | modules with layer, SCC/cycle flag, lines, commits, symbols; module edges with call counts; routed waypoints | Map |
| `GET /api/files?scope=` | per-file commits, lines, symbols, dead count, production and test fan-in, risk score | Overview, inspector |
| `GET /api/blast_radius?symbol=&depth=` | dependents with `depth` and `is_test`, plus per-depth totals | Symbol ripple |
| `GET /api/call_chain?symbol=&direction=` | caller or callee chains | Symbol, trace |
| `GET /api/execution_flows?symbol=` | entry-point routes | Impact |
| `GET /api/affected_tests?ref=` and `GET /api/diff_impact?ref=` | impact of a git ref, so a branch can be reviewed | Impact ("review this branch") |
| `GET /api/symbol_history?id=` | commits, authors, last touched | Symbol |
| `GET /api/events` | SSE index lifecycle | Live status |

### Changes to existing endpoints

- `/api/search` returns `qualified_name`, real degrees, `is_test`, and a production fan-in.
- `/api/graph/insights` returns cycle members with names and files.
- The pipeline writes `last_indexed` (or the dashboard switches to `pipeline_generation`).
- Module grouping has a single server-side definition.
- Fixtures under `tests/fixtures/**` are tagged and excluded from every dashboard view by default.

### Retire

- `graph-renderer.js`
- `/api/graph` as a full dump. Replace it with paginated or focused graph queries.

---

## 8. Roadmap

| Phase | Scope | Exit criteria |
| --- | --- | --- |
| **0. Fix now** (1–2 days) | S1, S2, S3; B1–B4; delete `graph-renderer.js`; correct the README claim | Host check and CSP covered by tests; the injection repro no longer fires; highlighter round-trips; RAF handle count stays flat |
| **1. Foundation** | Embedded serving with one route; embedded fonts; tokens and both themes; shell (rail, top bar, inspector, thread); router; ⌘K over `/api/search`; Playwright harness in CI | Every route renders at 400, 720 and 1440px with zero console errors; keyboard-only navigation works |
| **2. Core surfaces** | `/api/overview`, `/api/architecture`, `/api/files`, `/api/blast_radius`; Overview, Map, Symbol, Health | Dashboard figures equal MCP `get_codebase_health`; map has no edge-through-block crossings; first route under 300ms on a 10k-symbol index |
| **3. Change workflows** | Impact (`propose_edit_plan`, `affected_tests`, `diff_impact` for a git ref); path finder (`dependency_path`, call chains); execution-flow routes | "Review this branch" lists the right tests for a known fixture diff |
| **4. Agent bridge and live** | SSE live index; thread export; semantic zoom to symbol-level canvas; optional, opt-in **agent activity feed** (MCP tool calls logged to the DB so you can see what your agent looked at) | Thread and plan exports paste cleanly into an agent; canvas holds 60fps panning at 5k nodes |

---

## 9. Quality bar

- **Performance:**
  - first meaningful paint under 300ms
  - route switch under 100ms
  - under 200 KB of JSON per route
  - no unbounded animation loops
- **Accessibility:** WCAG 2.2 AA in both themes; full keyboard path; reduced motion respected.
- **Responsive:** no horizontal page scroll at 400, 720 or 1440px. Wide charts scroll inside their own container.
- **Truthfulness:** every number links to its source query. Thresholds such as "risk ≥ 0.4" are stated on the chart, never implied.

---

## 10. Open decisions

1. **Frontend approach:** A (recommended) or B.
2. **Fixtures:** index them but tag and hide by default (recommended), or skip them during indexing.
3. **One health model:** replace the client-side 0–100 score with the server's grade plus the file risk score (recommended).
4. **Layer names:** default to depth (`L0 Foundation … Ln Entry`), or let `ariadne.toml` name the layers (recommended as an option).
5. **Agent activity feed:** opt-in only, stored locally. Worth doing?

---

## Appendix: about the prototype

- `mockups/v3/index.html` is a single file (inline CSS and JS, no build).
- `mockups/v3/data.json` is a snapshot of this repo's index taken on 2026-11-30. It was built from the dashboard REST API, `ariadne blast-radius --json`, git history, and `.ariadne.db`:
  - full detail (source, callers, blast radius, edit plan) for 13 symbols
  - index-level data for all 1,195 symbols
- It was verified in headless Chromium:
  - zero console errors
  - no horizontal overflow at 400, 720 or 1440px
  - all 831 highlighted source lines identical to the raw source
