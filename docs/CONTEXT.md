# Context Routing Index

| Working On | Read First |
|------------|------------|
| Adding a new language parser | `src/parse/mod.rs`, `src/parse/types.rs`, any existing parser (e.g., `src/parse/python.rs`) |
| Pipeline phases | `src/pipeline/mod.rs` — 15-phase ordering and orchestration |
| Database schema or queries | `src/db/schema.rs`, `src/db/query.rs`, `src/db/write.rs` |
| MCP server / tools | `src/mcp/mod.rs`, `src/mcp/tools/mod.rs` (one file per tool group) |
| Graph analysis | `src/graph/mod.rs` — CallGraph struct, then submodules |
| Dashboard / REST API | `src/dashboard/mod.rs`, `src/dashboard/api.rs`, `docs/superpowers/specs/2026-11-30-dashboard-v3-api.md` |
| Dashboard UI | `src/dashboard/static/app/components/shell.js` (routes, layout), `app/glossary.js` (vocabulary), `docs/superpowers/specs/2026-11-30-dashboard-v3-design.md` |
| CLI commands | `src/main.rs` — clap command definitions |
| Plugin system | `docs/PLUGINS.md`, `src/plugins/mod.rs` |
| Testing patterns | `tests/test_integration.rs` — canonical integration test example |
| Code style | `.claude/rules/code-style.md` |
