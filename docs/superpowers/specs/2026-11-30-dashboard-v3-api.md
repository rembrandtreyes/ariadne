# Dashboard v3: API and Serving Contract

Companion to `2026-11-30-dashboard-v3-design.md`. The v3 frontend (`src/dashboard/static/`) is built against exactly these shapes.

**Rules that apply to everything in this document:**

- All endpoints are `GET`.
- All responses are JSON with `Content-Type: application/json`.
- Errors use the existing `ApiError` shape.
- Every field listed here is present, using `null` when it does not apply. Fields are never omitted.

## 0. Shared definitions (single source of truth, in Rust)

### `module_of(path) -> String`

Takes a repo-relative path with `/` separators.

- `SOURCE_ROOTS = ["src", "lib", "app", "pkg", "internal", "source"]`
- If the first segment is in `SOURCE_ROOTS` and the path has 3 or more segments, the module is segment 1. For example, `src/db/query.rs` → `db`.
- If the first segment is in `SOURCE_ROOTS` and the path has exactly 2 segments, the module is `root`. For example, `src/main.rs` → `root`.
- Otherwise, if the path has 2 or more segments, the module is segment 0. For example, `tests/test_x.rs` → `tests` and `examples/a/b.rs` → `examples`.
- A single-segment path (a file at the repo root) has module `root`.

### `scope_of(path, is_test_symbol_majority) -> "prod" | "test" | "fixture"`

- **`fixture`:** any path segment is one of `fixtures`, `__fixtures__`, `testdata`, `test_data`.
- **`test`:** any of the following holds:
  - any segment is `tests`, `test`, `__tests__`, `spec` or `specs`
  - the file name matches `*_test.*`, `test_*.*`, `*.test.*`, `*.spec.*`, `*_spec.*`
  - most symbols in the file have `symbols.is_test = 1`
- **`prod`:** everything else.

Fixtures are excluded from every v3 endpoint unless stated otherwise. Each v3 endpoint takes `scope=prod|all`, defaulting to `prod`:

- `prod` returns only prod files and symbols.
- `all` adds test files and symbols. Fixtures are still excluded.

### Calls

Only resolved call edges count: `calls.callee_symbol_id IS NOT NULL`.

- A **cross-file caller** of file F is a call edge whose callee is in F and whose caller is in a different file.
- `callers_prod` counts those edges whose caller file has scope `prod`.
- `callers_test` counts those edges whose caller file has scope `test`.

### File risk

```
risk = (commits / max_commits) * sqrt(callers_prod / max_callers_prod)
```

- The maxima are taken over **prod files only**.
- `risk` is in [0, 1], rounded to 3 decimals.
- If either maximum is 0, `risk = 0`.
- Hotspot threshold: `risk >= 0.4`.

### Module layers

1. Build the module graph from cross-module call edges between prod modules, counting calls per (from, to).
2. Keep only edges with `calls >= 2` for layering.
3. Find SCCs with Tarjan, as in petgraph, and condense the graph.
4. A module's `layer` is the longest path from its component to a sink. Sinks are layer 0.
5. Modules in an SCC of size > 1 have `in_cycle = true` and share a `cycle_id`, a small integer.
6. Edge `kind`:
   - `cycle` if both ends share a `cycle_id`
   - else `down` if `layer(from) > layer(to)`
   - else `up` (same layer or upward: against the layering)
7. Layer names: the top layer is `"Entry points"`, layer 0 is `"Foundation"`, and the rest are `"Layer N"`. If there is only one layer, it is `"Foundation"`.

## 1. Serving and security

- **One embedded asset route.** Embed `src/dashboard/static/` with `rust-embed` (already in `Cargo.toml`) and serve it from a single handler:
  - `GET /` and any non-`/api/` path that does not match a file return `index.html`.
  - MIME is set by extension: `.html`, `.js`/`.mjs` (`text/javascript`), `.css`, `.json`, `.svg`, `.png`, `.woff2` (`font/woff2`), `.txt`.
  - `index.html` sends `Cache-Control: no-cache`.
  - Other assets send `Cache-Control: no-cache` plus an `ETag` (content hash), and answer `304` to `If-None-Match`.
  - Remove the eight hand-written static handlers and the `include_str!` constants.
- **Host allowlist (closes S1).** Reject every request, assets included, with `421 Misdirected Request` unless `Host` is exactly `127.0.0.1:<port>` or `localhost:<port>`.
- **Security headers** on every response:
  - `Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`
  - `X-Content-Type-Options: nosniff`
  - `Referrer-Policy: no-referrer`
- **`last_indexed` (closes B4).** At the end of a full index and of an incremental re-index, write metadata:
  - `last_indexed`: RFC 3339 UTC
  - `index_duration_ms`
  - `git_commit_count`, `git_first_commit_date`, `git_last_commit_date` (`YYYY-MM-DD`): written when git history is available, otherwise absent

## 2. Schema additions

Both are additive migrations, following the existing `pragma_table_info` pattern in `db/schema.rs`.

- **`files.line_count INTEGER NOT NULL DEFAULT 0`:** set at parse time from the file content (count of `\n`, plus 1 if the file is non-empty and does not end in `\n`).
- **`files.commit_count INTEGER NOT NULL DEFAULT 0`:** the number of distinct commits touching the file, taken from the same git log walk the coupling phase already performs, over the same commit window.

## 3. Endpoints

### `GET /api/health` (changed)

```json
{"status":"ok","version":"0.1.0","db":"connected","last_indexed":"2026-11-30T16:10:00Z","generation":3}
```

`generation` is the `pipeline_generation` metadata value, or 0.

### `GET /api/files?scope=prod|all` (new)

```json
{
  "files": [
    {"path":"src/db/query.rs","absolute_path":"/abs/src/db/query.rs","module":"db","scope":"prod","language":"rust",
     "lines":1621,"symbols":72,"dead":1,"commits":16,"callers_prod":122,"callers_test":96,"risk":0.756}
  ],
  "max": {"commits":16,"callers_prod":214},
  "threshold": 0.4
}
```

Sorted by `path`.

### `GET /api/overview?scope=prod|all` (new)

```json
{
  "repo": {"name":"ariadne","root":"/abs","last_indexed":"…|null","index_duration_ms":385,
           "has_git":true,"commits":47,"first_commit":"2026-03-03","last_commit":"2026-07-18"},
  "stats": {"files":147,"symbols":1195,"calls":13461,"resolved_calls":10063,"resolution_rate":0.7476,
            "languages":["rust"],"prod_files":81,"test_files":62,"fixture_files":4,"test_caller_share":0.39},
  "hotspots": [FileMetrics…],
  "hotspot_count": 2,
  "threshold": 0.4,
  "module_cycles": [["db","graph"]],
  "symbol_cycles": [{"symbols":[{"id":130,"name":"collect_gitignores","qualified_name":"collect_gitignores","file":"src/pipeline/discovery.rs","line":10}]}],
  "dead": {"items":[{"id":335,"name":"row_to_candidate","qualified_name":"row_to_candidate","kind":"function","file":"src/db/query.rs","line":65,"scope":"prod"}],
           "prod":2,"test":0,"fixture":5},
  "most_depended_on": [{"id":322,"name":"conn","qualified_name":"Database::conn","kind":"method","file":"src/db/mod.rs","line":51,"callers_prod":139,"callers_test":86}],
  "health": {"grade":"B","summary":"…"}
}
```

- **`hotspots`:** the top 10 files by `risk`, using the same objects as `/api/files`.
- **`test_caller_share`:** `callers_test / (callers_prod + callers_test)`, summed over prod files.
- **`symbol_cycles`:** taken from the existing cycle detection, with names resolved.
- **`most_depended_on`:** the top 10 symbols by cross-file `callers_prod`, prod scope only. With `scope=all`, sort by prod + test.
- **`health`:** the same model as MCP `get_codebase_health`. Refactor that tool so both call one shared function.

### `GET /api/architecture?scope=prod|all` (new)

```json
{
  "layers": [{"index":4,"name":"Entry points"},{"index":0,"name":"Foundation"}],
  "modules": [{"name":"pipeline","layer":2,"in_cycle":false,"cycle_id":null,"files":17,"symbols":97,"lines":3884,
               "commits":68,"dead":0,"calls_in":14,"calls_out":104,"calls_in_test":64}],
  "edges": [{"from":"pipeline","to":"db","calls":50,"kind":"down"}],
  "test_edges": [{"to":"db","calls":418}]
}
```

- **`layers`:** lists every layer index that is in use, top to bottom (descending).
- **`modules`:** prod modules only. Module `commits` is the number of distinct commits touching any of its files. If that is not available cheaply, use the sum of `files.commit_count`, and add a code comment saying it is a sum.
- **`edges`:** every cross-module edge between prod modules, including `calls == 1` edges, each with a `kind`.
- **`test_edges`:** calls from test files into each prod module. With `scope=prod` it is `[]`.

### `GET /api/symbol?id=N` (new: one call per symbol page)

```json
{
  "symbol": {"id":112,"name":"resolve_calls","qualified_name":"resolve_calls","kind":"function","file":"src/pipeline/call_resolution.rs",
             "absolute_path":"/abs/…","line_start":240,"line_end":712,"signature":"pub fn resolve_calls(db: &Database) -> anyhow::Result<()> {",
             "module":"pipeline","scope":"prod","language":"rust","is_dead":false,"is_exported":true},
  "description": "…template narrative from describe_symbol…",
  "metrics": {"callers_prod":2,"callers_test":6,"callees":2,"commits":7,"authors":1,"last_modified":"2026-07-01|null","is_volatile":false},
  "callers": [{"id":138,"name":"run_pipeline_phases","qualified_name":"run_pipeline_phases","kind":"function","file":"src/pipeline/mod.rs","line":70,"module":"pipeline","scope":"prod"}],
  "callees": [ …same shape… ],
  "blast": {"total":80,"prod":9,"max_depth":4,"by_depth":[{"depth":1,"total":7,"prod":2}]}
}
```

- **`callers` and `callees`:** direct, resolved and de-duplicated. Every scope is included, fixtures excepted, so the client can filter.
- **`metrics.callers_prod` and `metrics.callers_test`:** count distinct caller symbols, including same-file callers. This differs from the file-level counts, and the frontend labels it accordingly.
- **`metrics.commits`, `authors`, `last_modified`, `is_volatile`:** come from `symbol_history`.
- **`blast`:** computed with `analyze_blast_radius`, depth 4.
- **Unknown id:** `404` with the `ApiError` shape.

### `GET /api/blast_radius?id=N&depth=1..6` (new)

```json
{"total":80,"prod":9,"max_depth":4,"by_depth":[{"depth":1,"total":7,"prod":2}],
 "items":[{"id":3,"name":"run_post_reindex_resolution","qualified_name":"…","kind":"function","file":"src/watch/incremental.rs","depth":2,"scope":"prod"}],
 "truncated":false}
```

`items` is sorted by depth, then by scope (prod first), then by file. It is capped at 600 items, with `truncated: true` when the cap is hit. `depth` defaults to 4 and is clamped to 1..6.

### `GET /api/file?path=<repo-relative path>` (new)

```json
{
  "file": {"path":"src/db/mod.rs","absolute_path":"/abs/src/db/mod.rs","module":"db","scope":"prod","language":"rust",
           "lines":119,"symbols":7,"dead":0,"commits":5,"callers_prod":150,"callers_test":96,"risk":0.452},
  "symbols": [{"id":322,"name":"conn","qualified_name":"Database::conn","kind":"method","line_start":51,"line_end":53,
               "callers_prod":139,"callers_test":86,"is_dead":false}]
}
```

- **`file`:** the same object as an `/api/files` entry.
- **`symbols`:** every symbol in the file, sorted by `line_start`.
- **`callers_prod` and `callers_test`:** count distinct caller symbols, the same definition as `/api/symbol` metrics.
- A fixture path is still allowed here.
- **Unknown path:** `404` with the `ApiError` shape.

### `GET /api/module?name=<module>&scope=prod|all` (new)

```json
{
  "module": {"name":"db","layer":0,"in_cycle":true,"cycle_id":1,"files":4,"symbols":120,"lines":2300,
             "commits":40,"dead":1,"calls_in":300,"calls_out":12,"calls_in_test":500},
  "files": [FileMetrics…],
  "top_symbols": [{"id":322,"name":"conn","qualified_name":"Database::conn","kind":"method","file":"src/db/mod.rs","line":51,
                   "callers_prod":139,"callers_test":86}],
  "uses": [{"module":"graph","calls":12}],
  "used_by": [{"module":"mcp","calls":120}]
}
```

- **`module`:** the same object as an `/api/architecture` `modules` entry. With `scope=all`, a module that has only test files (such as `tests`) returns a minimal equivalent with the same fields, where `layer` and `cycle_id` are `null` and `in_cycle` is `false`.
- **`files`:** the module's files in scope, as `FileMetrics`, sorted by `risk` descending.
- **`top_symbols`:** up to 15 symbols in the module, sorted by `callers_prod` descending. `callers_prod` and `callers_test` count distinct caller symbols, as in `/api/symbol`.
- **`uses` and `used_by`:** cross-module call counts to and from other modules, sorted by `calls` descending. With `scope=prod` they cover prod modules only. With `scope=all`, `used_by` may also contain test modules, such as `{"module":"tests","calls":N}`.
- **Unknown module** (or no files in scope): `404` with the `ApiError` shape.

### `GET /api/search?q=&limit=` (changed, backward compatible)

The response is still an array of the existing `GraphNode` objects, with these changes:

- `in_degree` and `out_degree` now hold **real** values.
- New fields: `qualified_name`, `module`, `scope`, `callers_prod`.
- Fixture symbols are excluded.
- `limit` defaults to 20 and has a maximum of 50.
- Ranking: exact name match, then prefix match, then the existing FTS order, with `callers_prod` as the tiebreak.

### `GET /api/propose_edit_plan?id=N` (changed)

Accepts `id` as an alternative to `symbol`, so ambiguous names never return 409. The response shape is unchanged.

### `GET /api/graph/insights` (changed, additive)

Adds `cycles: [{"symbols":[{id,name,qualified_name,file,line}]}]` alongside the existing `circular_deps`.

### Unchanged endpoints the v3 frontend uses

`/api/source`, `/api/complexity_hotspots`, `/api/god_objects`, `/api/coupling`, `/api/dependency_path`, `/api/entry_points`.

## 4. Tests

Add tests to `tests/test_dashboard.rs`, following the existing patterns (`Database::open_in_memory`, `tempfile`). There must be at least one test per new or changed endpoint, plus tests for:

- `module_of` and `scope_of`, with a table of cases
- layering on a small synthetic graph that includes a 2-module cycle
- the risk formula
- the Host allowlist: a foreign Host is rejected; `127.0.0.1:<port>` and `localhost:<port>` are accepted
- the security headers
- SPA fallback and asset MIME types
- the ETag returning `304`
- the `files.line_count` and `files.commit_count` migrations on a database created without those columns
