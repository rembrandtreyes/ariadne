mod architecture;
mod file;
mod graph;
mod health;
pub(crate) mod impact;
mod symbol;

use std::sync::{Arc, Mutex};

use rmcp::model::*;

use crate::db::query;
use crate::db::Database;

/// Build a JSON Schema object for tool parameters.
fn make_schema(properties: serde_json::Value, required: Vec<&str>) -> Arc<JsonObject> {
    let mut map = serde_json::Map::new();
    map.insert("type".to_string(), serde_json::json!("object"));
    map.insert("properties".to_string(), properties);
    map.insert("required".to_string(), serde_json::json!(required));
    Arc::new(map)
}

/// Build a tool with a single required string parameter.
fn string_param_tool(
    name: &'static str,
    desc: &'static str,
    param: &'static str,
    param_desc: &'static str,
) -> Tool {
    Tool::new(
        name,
        desc,
        make_schema(
            serde_json::json!({
                param: { "type": "string", "description": param_desc }
            }),
            vec![param],
        ),
    )
}

/// Build a tool with no parameters.
fn no_param_tool(name: &'static str, desc: &'static str) -> Tool {
    Tool::new(name, desc, Arc::new(serde_json::Map::new()))
}

/// Build a tool accepting a comma-separated list of file paths.
fn files_param_tool(name: &'static str, desc: &'static str) -> Tool {
    Tool::new(
        name,
        desc,
        make_schema(
            serde_json::json!({
                "changed_files": {
                    "type": "string",
                    "description": "Comma-separated list of changed file paths (relative to project root)"
                }
            }),
            vec!["changed_files"],
        ),
    )
}

/// Server instructions for the legacy profile.
pub(crate) const LEGACY_INSTRUCTIONS: &str =
    "Ariadne — universal dependency graph for AI coding agents. \
     32 tools total, grouped by intent.\n\n\
     ONBOARDING (new codebase): call `get_entry_points` first, then \
     `get_god_objects` and `get_codebase_health`.\n\n\
     PR REVIEW: start with `diff_impact(changed_files)` — one call \
     returns affected symbols, blast radius, affected tests, review \
     focus. Add `compute_file_risk` to triage which file deserves \
     the closest read.\n\n\
     REFACTORING: `blast_radius(symbol)` shows WILL-BREAK direct and \
     MAY-BREAK transitive dependents; pair with `affected_tests` and \
     `get_execution_flows`. For the leaves-first edit sequence, \
     call `propose_edit_plan(symbol)` — one composed call returns \
     ordered callers + tests + flows + cycle status.\n\n\
     EXPLAIN A SYMBOL: prefer `why_symbol` for human-readable \
     narrative; use `get_context` for raw structured JSON. Add \
     `get_symbol_history` for temporal context (churn, authors).\n\n\
     DISAMBIGUATION: `get_context` vs `why_symbol` — same data, \
     `why_symbol` reads better. `find_dead_code` is a subset of \
     `get_code_smells`. `get_symbol_health` is symbol-level, \
     `compute_file_risk` is file-level.\n\n\
     See docs/AGENT-GUIDE.md in the Ariadne repository for the full \
     decision tree and the 32-tool quick-reference matrix.";

/// The 32 tools of the legacy profile (`ariadne serve --tools legacy`).
pub(crate) fn legacy_tools() -> Vec<Tool> {
    vec![
        string_param_tool(
            "search_symbol",
            "Search for symbols by name using full-text and fuzzy matching. Returns name, kind, file, line for each match.",
            "query",
            "Search query string",
        ),
        string_param_tool(
            "get_context",
            "Get full context for a symbol: callers, callees, file, signature, dead status, coupled files",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "get_imports",
            "List all imports for a given file with resolution status",
            "file_path",
            "Relative file path",
        ),
        string_param_tool(
            "get_dependents",
            "Find all symbols that depend on (call) the given symbol (upstream callers)",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "get_dependencies",
            "Find all symbols that the given symbol depends on (downstream callees)",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "get_call_chain",
            "Trace the full call chain from a symbol to its transitive callees, returned as Mermaid flowchart",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "blast_radius",
            "Compute the blast radius of changing a symbol — shows WILL BREAK and MAY BREAK dependents grouped by depth",
            "symbol",
            "Symbol name or qualified name",
        ),
        no_param_tool(
            "find_dead_code",
            "Find unreachable functions and methods that are never called",
        ),
        string_param_tool(
            "get_file_summary",
            "Get a summary of all symbols and imports in a file",
            "file_path",
            "Relative file path",
        ),
        no_param_tool(
            "get_complexity",
            "Get codebase statistics: file count, symbol count, call count, resolution rate, dead functions, languages",
        ),
        no_param_tool(
            "detect_cycles",
            "Detect circular dependencies in the call graph using Kosaraju SCC. Returns cycles with involved symbol names and cycle length.",
        ),
        no_param_tool(
            "get_boundaries",
            "Analyze module boundaries: symbol counts, internal vs external calls, cross-boundary call details, and approximate modularity scores.",
        ),
        files_param_tool(
            "diff_impact",
            "Unified change-impact analysis: given changed files, returns affected symbols, blast radius summary, affected tests, and review focus in one call.",
        ),
        files_param_tool(
            "affected_tests",
            "Find test functions that transitively depend on symbols in the changed files.",
        ),
        files_param_tool(
            "compute_file_risk",
            "Compute per-file risk scores (0.0-1.0) for changed files. Combines churn velocity, coupling degree, fan-in count, and dead code proximity into a single risk assessment with confidence tracking. Use for PR review triage.",
        ),
        string_param_tool(
            "why_symbol",
            "Explain a symbol's role: metadata, callers, callees, blast radius, and coupled files.",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "get_heritage",
            "Get inheritance hierarchy for a symbol: parent classes/interfaces and child subclasses.",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "get_execution_flows",
            "Trace execution flows passing through a symbol — ordered call paths from entry points.",
            "symbol",
            "Symbol name or qualified name",
        ),
        string_param_tool(
            "get_symbol_history",
            "Get temporal history for a symbol: creation date, last modification, change frequency, author count, and volatility. Reveals code stability patterns unavailable from static analysis.",
            "symbol",
            "Symbol name or qualified name",
        ),
        no_param_tool(
            "get_coupling",
            "Get the top coupled file pairs by git co-change strength, revealing implicit dependencies.",
        ),
        no_param_tool(
            "get_communities",
            "List detected module communities with symbol counts and modularity scores.",
        ),
        no_param_tool(
            "get_api_endpoints",
            "List all detected API endpoints with HTTP method, path, handler symbol, and file location.",
        ),
        Tool::new(
            "get_file_dependencies",
            "Get files that a given file depends on (via resolved call edges). Returns each dependency file with the connecting symbol pairs.",
            make_schema(
                serde_json::json!({
                    "file_path": {
                        "type": "string",
                        "description": "Relative file path"
                    },
                    "depth": {
                        "type": "integer",
                        "description": "Transitive depth (1 = direct only, 2+ = follow transitive deps). Default: 1",
                        "default": 1
                    }
                }),
                vec!["file_path"],
            ),
        ),
        Tool::new(
            "get_file_dependents",
            "Get files that depend on a given file (via resolved call edges). Returns each dependent file with the connecting symbol pairs.",
            make_schema(
                serde_json::json!({
                    "file_path": {
                        "type": "string",
                        "description": "Relative file path"
                    },
                    "depth": {
                        "type": "integer",
                        "description": "Transitive depth (1 = direct only, 2+ = follow transitive deps). Default: 1",
                        "default": 1
                    }
                }),
                vec!["file_path"],
            ),
        ),
        // Quality tools
        string_param_tool(
            "get_symbol_health",
            "Score a symbol's health (0.0-1.0) by combining stability (churn, volatility), connectivity (fan-in/fan-out), and dead code status. Use for refactoring prioritization.",
            "symbol",
            "Symbol name or qualified name",
        ),
        no_param_tool(
            "get_complexity_hotspots",
            "Find the top 50 symbols with highest combined complexity: fan-in, fan-out, churn velocity, and volatility. Excludes test and dead code.",
        ),
        no_param_tool(
            "get_code_smells",
            "Detect code smell patterns: high volatility (frequent changes), high fan-in (bottleneck), high fan-out (shotgun surgery risk), and dead code.",
        ),
        // Health tool
        no_param_tool(
            "get_codebase_health",
            "Returns a whole-codebase health snapshot with letter grade (A-F), dead code ratio, cycle count, coupling density, modularity score, and natural-language summary. Single-call replacement for multiple sequential queries.",
        ),
        // Path tool
        Tool::new(
            "get_dependency_path",
            "Find the shortest directed dependency path between two symbols in the call graph. Returns the ordered path as symbol nodes, hop count, and reachability status. Returns reachable=false (not an error) when no path exists.",
            make_schema(
                serde_json::json!({
                    "from_symbol": {
                        "type": "string",
                        "description": "Starting symbol name or qualified name"
                    },
                    "to_symbol": {
                        "type": "string",
                        "description": "Target symbol name or qualified name"
                    }
                }),
                vec!["from_symbol", "to_symbol"],
            ),
        ),
        Tool::new(
            "get_entry_points",
            "List the codebase's entry points — framework callbacks (is_entry_point symbols), HTTP/RPC handlers (from api_endpoints), and `main` functions. Use when onboarding an unfamiliar codebase to discover where execution originates. Excludes dead code. Filter by category: 'framework', 'http', 'main', or 'all' (default).",
            make_schema(
                serde_json::json!({
                    "category": {
                        "type": "string",
                        "description": "Filter by category: 'framework', 'http', 'main', or 'all' (default)",
                        "default": "all"
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of results. Default: 100",
                        "default": 100
                    }
                }),
                vec![],
            ),
        ),
        Tool::new(
            "get_god_objects",
            "List symbols whose fan-in meets or exceeds a threshold — the highly-depended-on 'god objects' agents should handle carefully before editing. Pair with blast_radius for full structural-risk intel. Excludes dead code and tests.",
            make_schema(
                serde_json::json!({
                    "threshold": {
                        "type": "integer",
                        "description": "Minimum fan_in (unique callers) to qualify as a god object. Default: 20",
                        "default": 20
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of results. Default: 10",
                        "default": 10
                    }
                }),
                vec![],
            ),
        ),
        string_param_tool(
            "propose_edit_plan",
            "Compose dependents + affected tests + execution flows into a leaves-first edit order for refactoring. Returns the dependent cone sorted (depth_asc, id_asc) — a valid topological order on DAGs, with BFS-depth fallback (cycle_detected=true) when the cone contains a cycle. Use when you're about to rename or restructure a symbol and need the safe sequence to update callers.",
            "symbol",
            "Symbol name or qualified name to plan edits around",
        ),
    ]
}

/// Extract a string parameter from the tool call arguments.
pub(crate) fn get_string_param(params: &CallToolRequestParams, key: &str) -> String {
    params
        .arguments
        .as_ref()
        .and_then(|args| args.get(key))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Extract an optional integer parameter from the tool call arguments.
pub(crate) fn get_int_param(params: &CallToolRequestParams, key: &str) -> Option<i64> {
    params
        .arguments
        .as_ref()
        .and_then(|args| args.get(key))
        .and_then(|v| v.as_i64())
}

/// JSON array of resolution candidates, in the resolver's deterministic order.
pub(crate) fn symbol_candidates_json(candidates: &[query::SymbolCandidate]) -> serde_json::Value {
    serde_json::Value::Array(
        candidates
            .iter()
            .map(|c| {
                serde_json::json!({
                    "id": c.symbol.id,
                    "name": c.symbol.name,
                    "qualified_name": c.symbol.qualified_name,
                    "file": c.file_path,
                    "line": c.symbol.line_start,
                    "kind": c.symbol.kind,
                })
            })
            .collect(),
    )
}

/// Structured error reply for an ambiguous symbol parameter — lists every
/// candidate so the agent can re-call with a qualified name.
fn ambiguous_symbol_reply(
    symbol_name: &str,
    candidates: &[query::SymbolCandidate],
) -> CallToolResult {
    let body = serde_json::json!({
        "error": "ambiguous_symbol",
        "symbol": symbol_name,
        "message": format!(
            "Ambiguous symbol '{symbol_name}': {} matches. Re-call with the qualified name (or module:name) of the intended candidate.",
            candidates.len()
        ),
        "candidates": symbol_candidates_json(candidates),
    });
    CallToolResult::error(vec![ContentBlock::text(
        serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".into()),
    )])
}

/// Index-wide parse-health block for answer-bearing tools, or `None` when the
/// index is clean. Files that parsed with syntax errors have missing graph
/// edges, so impact answers built on them may undercount — the block tells
/// the agent why an answer may be wrong and what to do about it.
///
/// Queried fresh per request: the scan is bounded by tracked-file count and
/// usually returns empty; a cache would risk a stale "clean" after re-index,
/// which is worse than the scan.
pub(crate) fn parse_health_json(db: &Database) -> anyhow::Result<Option<serde_json::Value>> {
    let files = crate::db::query::get_files_with_parse_errors(db)?;
    if files.is_empty() {
        return Ok(None);
    }
    let total_errors: i64 = files.iter().map(|(_, n)| n).sum();
    let listed: Vec<serde_json::Value> = files
        .iter()
        .take(10)
        .map(|(path, n)| serde_json::json!({ "file": path, "parse_error_count": n }))
        .collect();
    Ok(Some(serde_json::json!({
        "files_with_parse_errors": listed,
        "affected_file_count": files.len(),
        "total_parse_errors": total_errors,
        "note": "These files parsed with syntax errors, so graph edges from them \
                 may be missing and this answer may undercount. Re-index after \
                 fixing the syntax, or verify these files manually.",
    })))
}

pub struct AriadneService {
    db: Arc<Mutex<Database>>,
    /// Root of the indexed repository, when the server knows it.
    root: Option<Arc<std::path::PathBuf>>,
    /// Cached call graph — rebuilt when pipeline_generation changes.
    /// Eliminates the O(symbols+calls) SQLite scan on every MCP tool invocation.
    graph_cache: Arc<Mutex<Option<crate::graph::CallGraph>>>,
    /// The pipeline generation when the cache was last built.
    /// Compared against the DB's `pipeline_generation` metadata to detect staleness.
    cached_generation: Arc<Mutex<u64>>,
    /// Files waiting for re-index, as the reconciler or watcher reports them.
    freshness: Arc<crate::mcp::freshness::Freshness>,
}

impl Clone for AriadneService {
    fn clone(&self) -> Self {
        Self {
            db: Arc::clone(&self.db),
            root: self.root.clone(),
            graph_cache: Arc::clone(&self.graph_cache),
            cached_generation: Arc::clone(&self.cached_generation),
            freshness: Arc::clone(&self.freshness),
        }
    }
}

impl AriadneService {
    /// Attach the index-wide parse-health block to an answer JSON. The
    /// `parse_warnings` key is ABSENT when the index is clean — presence
    /// itself is the signal, so agents never pay for an empty field.
    pub(crate) fn attach_parse_warnings(
        &self,
        value: &mut serde_json::Value,
    ) -> anyhow::Result<()> {
        let health = self.with_db(parse_health_json)??;
        if let (Some(obj), Some(h)) = (value.as_object_mut(), health) {
            obj.insert("parse_warnings".to_string(), h);
        }
        Ok(())
    }

    /// A service that also knows where the repository is, for the checks
    /// that read its configuration.
    pub fn with_root(db: Database, root: impl Into<std::path::PathBuf>) -> Self {
        let mut service = Self::new(db);
        service.root = Some(Arc::new(root.into()));
        service
    }

    pub(crate) fn root(&self) -> Option<&std::path::Path> {
        self.root.as_deref().map(std::path::PathBuf::as_path)
    }

    pub fn new(db: Database) -> Self {
        Self {
            db: Arc::new(Mutex::new(db)),
            root: None,
            graph_cache: Arc::new(Mutex::new(None)),
            cached_generation: Arc::new(Mutex::new(0)),
            freshness: Arc::default(),
        }
    }

    /// This server's record of the files waiting for re-index.
    pub fn freshness(&self) -> Arc<crate::mcp::freshness::Freshness> {
        Arc::clone(&self.freshness)
    }

    /// Bring the index up to the working tree, on this service's own
    /// connection. Needs a service that knows where the repository is.
    pub fn reconcile(&self) -> anyhow::Result<crate::mcp::freshness::Reconciled> {
        let root = self
            .root()
            .ok_or_else(|| anyhow::anyhow!("this server does not know where the repository is"))?
            .to_path_buf();
        let config = crate::config::repo::load(&root)?;
        self.with_db(|db| crate::mcp::freshness::reconcile(db, &root, &config))?
    }

    /// Say in `answer` which of the files it mentions changed after they
    /// were indexed. A service that does not know where the repository is
    /// has no working tree to compare with.
    pub(crate) fn flag_stale(&self, answer: &mut serde_json::Value) {
        if self.root.is_none() {
            return;
        }
        crate::mcp::freshness::settle(&self.freshness);
        let _ = self.with_db(|db| crate::mcp::freshness::annotate(&self.freshness, db, answer));
    }

    /// Resolve a `symbol` tool parameter to a unique symbol row, or produce
    /// the ready-to-send reply for the miss, ambiguous, and error cases.
    pub(crate) fn resolve_symbol_param(
        &self,
        symbol_name: &str,
    ) -> Result<query::SymbolRow, CallToolResult> {
        match self.with_db(|db| query::resolve_symbol_by_name(db, symbol_name, None)) {
            Ok(Ok(query::SymbolResolution::Unique(sym))) => Ok(sym),
            Ok(Ok(query::SymbolResolution::NotFound)) => {
                Err(CallToolResult::error(vec![ContentBlock::text(format!(
                    "Symbol not found: {symbol_name}"
                ))]))
            }
            Ok(Ok(query::SymbolResolution::Ambiguous(candidates))) => {
                Err(ambiguous_symbol_reply(symbol_name, &candidates))
            }
            Ok(Err(e)) | Err(e) => Err(CallToolResult::error(vec![ContentBlock::text(format!(
                "{e}"
            ))])),
        }
    }

    pub(crate) fn with_db<F, T>(&self, f: F) -> anyhow::Result<T>
    where
        F: FnOnce(&Database) -> T,
    {
        let db = self
            .db
            .lock()
            .map_err(|e| anyhow::anyhow!("Database lock error: {e}"))?;
        Ok(f(&db))
    }

    /// Run `f` with a reference to the call graph, rebuilding it when the
    /// pipeline generation changes (e.g. after watch-mode reindex).
    /// Lock order is always cache → db to prevent deadlocks.
    pub(crate) fn with_cached_graph<F, T>(&self, f: F) -> anyhow::Result<T>
    where
        F: FnOnce(&crate::graph::CallGraph) -> anyhow::Result<T>,
    {
        let mut cache = self
            .graph_cache
            .lock()
            .map_err(|e| anyhow::anyhow!("Graph cache lock error: {e}"))?;

        // Check if the pipeline has been re-indexed since we last built the cache
        let db_generation = {
            let db = self
                .db
                .lock()
                .map_err(|e| anyhow::anyhow!("Database lock error: {e}"))?;
            db.get_metadata("pipeline_generation")
                .ok()
                .flatten()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };

        let mut gen = self
            .cached_generation
            .lock()
            .map_err(|e| anyhow::anyhow!("Generation lock error: {e}"))?;

        if cache.is_none() || db_generation != *gen {
            let graph = {
                let db = self
                    .db
                    .lock()
                    .map_err(|e| anyhow::anyhow!("Database lock error: {e}"))?;
                // No edge cap: a limit here silently truncates the graph and
                // blast_radius/detect_cycles/propose_edit_plan omit real
                // dependents on large codebases. Every other surface (CLI,
                // LSP, dashboard) builds the full graph; the generation cache
                // amortizes the build cost across calls.
                query::build_call_graph(&db, None)?
            };
            *cache = Some(graph);
            *gen = db_generation;
        }

        let graph = cache
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Graph cache is unexpectedly empty"))?;
        f(graph)
    }

    /// The legacy profile's tool list.
    pub fn list_legacy(&self) -> ListToolsResult {
        ListToolsResult::with_all_items(legacy_tools())
    }

    /// What a legacy-profile server says about itself.
    pub fn legacy_info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(LEGACY_INSTRUCTIONS);
        config.server_info = Implementation::new("ariadne", env!("CARGO_PKG_VERSION"));
        config
    }

    /// Call one of the 32 legacy tools.
    pub fn call_legacy(&self, request: &CallToolRequestParams) -> CallToolResult {
        self.dispatch_legacy(&request.name, request)
    }

    /// Run one of the 32 legacy tools.
    pub(crate) fn dispatch_legacy(
        &self,
        name: &str,
        params: &CallToolRequestParams,
    ) -> CallToolResult {
        match name {
            // Symbol tools
            "search_symbol" => self.tool_search_symbol(params),
            "get_context" => self.tool_get_context(params),
            "get_dependents" => self.tool_get_dependents(params),
            "get_dependencies" => self.tool_get_dependencies(params),
            "why_symbol" => self.tool_why_symbol(params),
            "get_heritage" => self.tool_get_heritage(params),
            "get_execution_flows" => self.tool_get_execution_flows(params),
            "get_symbol_history" => self.tool_get_symbol_history(params),
            // File tools
            "get_imports" => self.tool_get_imports(params),
            "get_file_summary" => self.tool_get_file_summary(params),
            "get_complexity" => self.tool_get_complexity(),
            "get_file_dependencies" => self.tool_get_file_dependencies(params),
            "get_file_dependents" => self.tool_get_file_dependents(params),
            // Graph tools
            "get_call_chain" => self.tool_get_call_chain(params),
            "blast_radius" => self.tool_blast_radius(params),
            "detect_cycles" => self.tool_detect_cycles(),
            "get_boundaries" => self.tool_get_boundaries(),
            "get_dependency_path" => self.tool_get_dependency_path(params),
            "get_god_objects" => self.tool_get_god_objects(params),
            "get_entry_points" => self.tool_get_entry_points(params),
            // Impact tools
            "diff_impact" => self.tool_diff_impact(params),
            "affected_tests" => self.tool_affected_tests(params),
            "compute_file_risk" => self.tool_compute_file_risk(params),
            "propose_edit_plan" => self.tool_propose_edit_plan(params),
            // Quality tools
            "get_symbol_health" => self.tool_get_symbol_health(params),
            "get_complexity_hotspots" => self.tool_get_complexity_hotspots(),
            "get_code_smells" => self.tool_get_code_smells(),
            // Architecture tools
            "find_dead_code" => self.tool_find_dead_code(),
            "get_coupling" => self.tool_get_coupling(),
            "get_communities" => self.tool_get_communities(),
            "get_api_endpoints" => self.tool_get_api_endpoints(),
            // Health tool
            "get_codebase_health" => self.tool_get_codebase_health(),
            _ => CallToolResult::error(vec![ContentBlock::text(format!("Unknown tool: {}", name))]),
        }
    }
}
