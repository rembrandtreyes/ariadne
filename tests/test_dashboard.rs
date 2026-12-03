use std::sync::Arc;

use ariadne::dashboard::api::{
    complexity_hotspots, coupling, dependency_path, describe, entry_points, god_objects,
    graph_data, modules, propose_edit_plan, search_symbols, source, stats, ApiQuery,
    ComplexityHotspotsQuery, CouplingQuery, DbState, DependencyPathQuery, DescribeQuery,
    EntryPointsQuery, GodObjectsQuery, ProposeEditPlanQuery, SearchQuery, SourceQuery,
};
use axum::extract::{Query, State};
use axum::response::IntoResponse;

/// Helper: create a temp DB, index the Python fixture, return (TempDir, DbState).
/// TempDir must be kept alive for the duration of the test.
fn setup_indexed_db() -> (tempfile::TempDir, DbState) {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = ariadne::db::Database::open(&db_path).unwrap();
    let config = ariadne::config::RepoConfig::default();
    let fixture = std::path::Path::new("tests/fixtures/python_repo");
    ariadne::pipeline::run_full_pipeline(&db, fixture, &config).unwrap();
    drop(db); // Close so handlers can reopen
    let state: DbState = Arc::new(db_path);
    (dir, state)
}

#[tokio::test]
async fn test_dashboard_stats_handler() {
    let (_dir, state) = setup_indexed_db();

    let result = stats(State(state)).await.expect("stats should succeed");
    let s = result.0;

    assert!(s.files > 0, "expected files > 0, got {}", s.files);
    assert!(s.symbols > 0, "expected symbols > 0, got {}", s.symbols);
    assert!(
        !s.languages.is_empty(),
        "expected at least one language detected"
    );
}

#[tokio::test]
async fn test_dashboard_search_handler() {
    let (_dir, state) = setup_indexed_db();

    // Search for "greet" which is defined in main.py
    let query = SearchQuery {
        q: Some("greet".to_string()),
        limit: None,
    };
    let result = search_symbols(State(state), ApiQuery(query))
        .await
        .expect("search should succeed");
    let results = result.0;

    assert!(
        !results.is_empty(),
        "expected search results for 'greet', got empty"
    );
    assert!(
        results.iter().any(|r| r.name.contains("greet")),
        "expected a result containing 'greet' in name"
    );
}

#[tokio::test]
async fn test_dashboard_search_empty_query() {
    let (_dir, state) = setup_indexed_db();

    let query = SearchQuery {
        q: None,
        limit: None,
    };
    let result = search_symbols(State(state.clone()), ApiQuery(query))
        .await
        .expect("search none should succeed");
    assert!(result.0.is_empty(), "expected empty results for None query");

    let query_empty = SearchQuery {
        q: Some(String::new()),
        limit: None,
    };
    let result2 = search_symbols(State(state), ApiQuery(query_empty))
        .await
        .expect("search empty should succeed");
    assert!(
        result2.0.is_empty(),
        "expected empty results for empty string query"
    );
}

#[tokio::test]
async fn test_dashboard_graph_data() {
    let (_dir, state) = setup_indexed_db();

    let result = graph_data(State(state))
        .await
        .expect("graph_data should succeed");
    let data = result.0;

    assert!(!data.nodes.is_empty(), "expected graph nodes, got empty");
    // The python fixture has calls (greet -> helper), so we should have edges
    // But edges depend on resolution -- at minimum we should have nodes
    assert!(
        data.nodes.len() >= 2,
        "expected at least 2 nodes, got {}",
        data.nodes.len()
    );
}

#[tokio::test]
async fn test_dashboard_error_on_invalid_db() {
    // Point to a directory (not a file) — Database::open will fail
    let state: DbState = Arc::new(std::path::PathBuf::from("/dev/null/impossible.db"));

    // All handlers should return Err (not silently return empty data)
    let graph_result = graph_data(State(state.clone())).await;
    assert!(
        graph_result.is_err(),
        "graph_data should error on invalid DB path"
    );

    let stats_result = stats(State(state.clone())).await;
    assert!(
        stats_result.is_err(),
        "stats should error on invalid DB path"
    );

    // Verify the error has the right code
    let err = match graph_result {
        Err(e) => e,
        Ok(_) => panic!("expected error"),
    };
    let response = err.into_response();
    assert_eq!(
        response.status(),
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "invalid DB should return 503"
    );
}

#[tokio::test]
async fn test_dashboard_modules_handler() {
    let (_dir, state) = setup_indexed_db();

    let result = modules(State(state)).await.expect("modules should succeed");
    let data = result.0;

    assert!(
        !data.modules.is_empty(),
        "expected at least one module, got empty"
    );

    let first = &data.modules[0];
    assert!(!first.name.is_empty(), "module name should not be empty");
    assert!(first.symbol_count > 0, "module should have symbols");
    assert!(first.file_count > 0, "module should have files");
    assert!(
        first.health >= 0.0 && first.health <= 1.0,
        "health should be 0-1, got {}",
        first.health
    );
    assert!(
        first.risk >= 0.0 && first.risk <= 1.0,
        "risk should be 0-1, got {}",
        first.risk
    );
    assert!(
        !first.files.is_empty(),
        "module should have file-level breakdown"
    );
}

#[tokio::test]
async fn test_dashboard_coupling_handler() {
    let (_dir, state) = setup_indexed_db();

    let query = CouplingQuery { limit: Some(10) };
    let result = coupling(State(state), Query(query))
        .await
        .expect("coupling should succeed");
    let data = result.0;

    // The python fixture may not have coupling data (requires git history),
    // but the endpoint should return successfully with an empty list
    assert!(data.pairs.len() <= 10, "should respect the limit parameter");
}

/// XSS regression for the v3 frontend. Data reaches the DOM only through htm/Preact vnodes (text nodes
/// and properties), never through HTML strings, and the page carries no inline script or style, so the
/// CSP can forbid them. This guards those invariants in the source tree.
#[test]
fn test_xss_regression_html_escaping() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read static dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "js") {
                out.push(path);
            }
        }
    }

    let index =
        std::fs::read_to_string("src/dashboard/static/index.html").expect("read index.html");
    for (i, line) in index.lines().enumerate() {
        let l = line.to_ascii_lowercase();
        if l.contains("<script") {
            assert!(
                l.contains(" src=\""),
                "index.html:{}: inline <script> is not allowed: {}",
                i + 1,
                line.trim()
            );
        }
        assert!(
            !l.contains(" style=\""),
            "index.html:{}: inline style is not allowed",
            i + 1
        );
        assert!(
            !["onclick=", "onload=", "onerror=", "oninput=", "onchange="]
                .iter()
                .any(|h| l.contains(h)),
            "index.html:{}: inline event handlers are not allowed",
            i + 1
        );
    }
    for external in [
        &index,
        &std::fs::read_to_string("src/dashboard/static/css/app.css").expect("read app.css"),
    ] {
        assert!(
            !external.contains("https://") && !external.contains("http://"),
            "the dashboard must not load third-party resources"
        );
    }

    let mut files = Vec::new();
    walk(std::path::Path::new("src/dashboard/static/app"), &mut files);
    assert!(!files.is_empty(), "no frontend modules found");
    let sinks = [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "dangerouslySetInnerHTML",
        "document.write",
        "eval(",
        "new Function",
    ];
    for file in &files {
        let src = std::fs::read_to_string(file).expect("read module");
        for (i, line) in src.lines().enumerate() {
            for sink in sinks {
                assert!(
                    !line.contains(sink),
                    "{}:{}: `{}` turns data into markup; render through html`...` instead",
                    file.display(),
                    i + 1,
                    sink
                );
            }
        }
    }
}

#[tokio::test]
async fn test_dashboard_describe_handler() {
    let (_dir, state) = setup_indexed_db();

    // First find a symbol ID via search
    let query = SearchQuery {
        q: Some("greet".to_string()),
        limit: None,
    };
    let search_result = search_symbols(State(state.clone()), ApiQuery(query))
        .await
        .expect("search should succeed");
    let results = &search_result.0;
    assert!(!results.is_empty(), "need at least one symbol to describe");

    let symbol_id: i64 = results[0].id.parse().expect("id should be numeric");

    let desc_query = DescribeQuery { id: symbol_id };
    let result = describe(State(state), Query(desc_query))
        .await
        .expect("describe should succeed");
    let data = result.0;

    assert!(
        !data.description.is_empty(),
        "description should not be empty"
    );
    assert!(
        data.risk_score >= 0.0 && data.risk_score <= 1.0,
        "risk_score should be 0-1, got {}",
        data.risk_score
    );
}

#[tokio::test]
async fn test_dashboard_source_full_body() {
    let (_dir, state) = setup_indexed_db();

    // Find a symbol to get source for
    let query = SearchQuery {
        q: Some("greet".to_string()),
        limit: None,
    };
    let search_result = search_symbols(State(state.clone()), ApiQuery(query))
        .await
        .expect("search should succeed");
    let results = &search_result.0;
    assert!(!results.is_empty());

    let symbol_id: i64 = results[0].id.parse().unwrap();
    let source_query = SourceQuery {
        id: symbol_id,
        context: Some(0),
    };
    let result = source(State(state), Query(source_query))
        .await
        .expect("source should succeed");
    let data = result.0;

    assert!(!data.code.is_empty(), "source code should not be empty");
    assert!(data.line_count > 0, "line_count should be > 0");
    assert!(
        data.line_start <= data.line_end,
        "line_start should be <= line_end"
    );
}

#[tokio::test]
async fn test_dashboard_v2_endpoints_basic() {
    let (_dir, state) = setup_indexed_db();

    // Stats
    let stats_result = stats(State(state.clone())).await;
    assert!(stats_result.is_ok(), "stats endpoint failed");

    // Modules
    let modules_result = modules(State(state.clone())).await;
    assert!(modules_result.is_ok(), "modules endpoint failed");

    // Insights
    let insights_result = ariadne::dashboard::api::insights(State(state.clone())).await;
    assert!(insights_result.is_ok(), "insights endpoint failed");

    // Coupling
    let coupling_query = CouplingQuery { limit: Some(5) };
    let coupling_result = coupling(State(state.clone()), Query(coupling_query)).await;
    assert!(coupling_result.is_ok(), "coupling endpoint failed");

    // Search -> Describe chain
    let search_query = SearchQuery {
        q: Some("greet".to_string()),
        limit: None,
    };
    let search_result = search_symbols(State(state.clone()), ApiQuery(search_query))
        .await
        .unwrap();
    if !search_result.0.is_empty() {
        let id: i64 = search_result.0[0].id.parse().unwrap();

        let desc_query = DescribeQuery { id };
        let desc_result = describe(State(state.clone()), Query(desc_query)).await;
        assert!(desc_result.is_ok(), "describe endpoint failed");

        let source_query = SourceQuery {
            id,
            context: Some(0),
        };
        let source_result = source(State(state.clone()), Query(source_query)).await;
        assert!(source_result.is_ok(), "source endpoint failed");
    }
}

#[tokio::test]
async fn test_dashboard_v2_all_endpoints() {
    let (_dir, state) = setup_indexed_db();

    // Stats
    let stats_result = stats(State(state.clone())).await;
    assert!(stats_result.is_ok(), "stats endpoint failed");

    // Modules
    let modules_result = modules(State(state.clone())).await;
    assert!(modules_result.is_ok(), "modules endpoint failed");

    // Insights
    let insights_result = ariadne::dashboard::api::insights(State(state.clone())).await;
    assert!(insights_result.is_ok(), "insights endpoint failed");

    // Coupling
    let coupling_query = CouplingQuery { limit: Some(5) };
    let coupling_result = coupling(State(state.clone()), Query(coupling_query)).await;
    assert!(coupling_result.is_ok(), "coupling endpoint failed");

    // Search -> Describe -> Source chain
    let search_query = SearchQuery {
        q: Some("greet".to_string()),
        limit: None,
    };
    let search_result = search_symbols(State(state.clone()), ApiQuery(search_query))
        .await
        .expect("search should succeed");
    assert!(
        !search_result.0.is_empty(),
        "need at least one symbol for v2 integration test"
    );

    let symbol_id: i64 = search_result.0[0].id.parse().expect("id should be numeric");

    let desc_query = DescribeQuery { id: symbol_id };
    let desc_result = describe(State(state.clone()), Query(desc_query))
        .await
        .expect("describe endpoint failed");
    assert!(
        !desc_result.0.description.is_empty(),
        "description should not be empty"
    );
    assert!(
        desc_result.0.risk_score >= 0.0 && desc_result.0.risk_score <= 1.0,
        "risk_score should be 0-1, got {}",
        desc_result.0.risk_score
    );

    let source_query = SourceQuery {
        id: symbol_id,
        context: Some(0),
    };
    let source_result = source(State(state.clone()), Query(source_query))
        .await
        .expect("source endpoint failed");
    assert!(
        !source_result.0.code.is_empty(),
        "source code should not be empty"
    );
    assert!(source_result.0.line_count > 0, "line_count should be > 0");
}

// ---- Dashboard stub-zero wiring tests (Run #13) ----
//
// Signal-view module cards and the describe panel shipped with three hardcoded
// zeros (cycle_count, god_objects, blast_radius). These tests pin the real
// values so the stubs can't silently regress.

fn insert_call_sql(db: &ariadne::db::Database, caller: i64, callee: i64, file_id: i64) {
    db.conn()
        .execute(
            "INSERT INTO calls (caller_symbol_id, callee_symbol_id, callee_name, file_id, line, confidence, resolution)
             VALUES (?1, ?2, '', ?3, 1, 1.0, 'exact')",
            rusqlite::params![caller, callee, file_id],
        )
        .expect("insert call");
}

#[test]
fn test_module_summaries_cycle_count_wired_up() {
    use ariadne::db::{query, write, Database};

    let db = Database::open_in_memory().expect("in-memory db");
    let svc = write::insert_service(&db, "test", "/tmp/t", "monolith", "rust").unwrap();
    let f_a = write::insert_file(
        &db,
        svc,
        "src/pipeline/a.rs",
        "/tmp/t/src/pipeline/a.rs",
        "rust",
        0.0,
    )
    .unwrap();
    let f_b = write::insert_file(
        &db,
        svc,
        "src/pipeline/b.rs",
        "/tmp/t/src/pipeline/b.rs",
        "rust",
        0.0,
    )
    .unwrap();

    let sym_a = write::insert_symbol(
        &db,
        f_a,
        "fn_a",
        "pipeline::a::fn_a",
        "function",
        1,
        10,
        true,
        false,
        "",
        "",
        None,
    )
    .unwrap();
    let sym_b = write::insert_symbol(
        &db,
        f_b,
        "fn_b",
        "pipeline::b::fn_b",
        "function",
        1,
        10,
        true,
        false,
        "",
        "",
        None,
    )
    .unwrap();

    // Mutual recursion A <-> B forms a strongly-connected component of size 2.
    insert_call_sql(&db, sym_a, sym_b, f_a);
    insert_call_sql(&db, sym_b, sym_a, f_b);

    let modules = query::get_module_summaries(&db).expect("module summaries");
    let pipeline = modules
        .iter()
        .find(|m| m.name == "pipeline")
        .expect("pipeline module exists");

    assert!(
        pipeline.cycle_count >= 1,
        "cycle_count should be ≥1 for A<->B cycle in pipeline module, got {}",
        pipeline.cycle_count
    );
}

#[test]
fn test_module_summaries_god_objects_wired_up() {
    use ariadne::db::{query, write, Database};

    let db = Database::open_in_memory().expect("in-memory db");
    let svc = write::insert_service(&db, "test", "/tmp/t", "monolith", "rust").unwrap();
    let popular_file = write::insert_file(
        &db,
        svc,
        "src/graph/popular.rs",
        "/tmp/t/src/graph/popular.rs",
        "rust",
        0.0,
    )
    .unwrap();

    let popular = write::insert_symbol(
        &db,
        popular_file,
        "popular_fn",
        "graph::popular_fn",
        "function",
        1,
        5,
        true,
        false,
        "",
        "",
        None,
    )
    .unwrap();

    // 20 caller symbols each invoking popular_fn → fan_in = 20 = default god-object threshold.
    for i in 0..20 {
        let caller = write::insert_symbol(
            &db,
            popular_file,
            &format!("caller_{i}"),
            &format!("graph::caller_{i}"),
            "function",
            (100 + i * 10) as u32,
            (100 + i * 10 + 5) as u32,
            true,
            false,
            "",
            "",
            None,
        )
        .unwrap();
        insert_call_sql(&db, caller, popular, popular_file);
    }

    let modules = query::get_module_summaries(&db).expect("module summaries");
    let graph = modules
        .iter()
        .find(|m| m.name == "graph")
        .expect("graph module exists");

    assert!(
        graph.god_objects >= 1,
        "god_objects should be ≥1 for a fan-in-20 symbol in graph module, got {}",
        graph.god_objects
    );
}

#[test]
fn test_describe_blast_radius_wired_up() {
    use ariadne::dashboard::describe::describe_symbol;
    use ariadne::db::{write, Database};

    let db = Database::open_in_memory().expect("in-memory db");
    let svc = write::insert_service(&db, "test", "/tmp/t", "monolith", "rust").unwrap();
    let file = write::insert_file(
        &db,
        svc,
        "src/mcp/core.rs",
        "/tmp/t/src/mcp/core.rs",
        "rust",
        0.0,
    )
    .unwrap();

    let callee = write::insert_symbol(
        &db,
        file,
        "target_fn",
        "mcp::target_fn",
        "function",
        1,
        5,
        true,
        false,
        "",
        "",
        None,
    )
    .unwrap();

    // 3 callers → blast_radius.total_affected should be 3.
    for i in 0..3 {
        let caller = write::insert_symbol(
            &db,
            file,
            &format!("c{i}"),
            &format!("mcp::c{i}"),
            "function",
            (10 + i * 10) as u32,
            (10 + i * 10 + 5) as u32,
            true,
            false,
            "",
            "",
            None,
        )
        .unwrap();
        insert_call_sql(&db, caller, callee, file);
    }

    let result = describe_symbol(&db, callee).expect("describe");
    assert!(
        result.metrics.blast_radius >= 3,
        "blast_radius should reflect 3 callers, got {}",
        result.metrics.blast_radius
    );
}

// =====================================================================
// Run #15 — REST parity slice (Option B): 4 new routes mirror MCP tools
// =====================================================================

#[tokio::test]
async fn test_dashboard_entry_points_handler() {
    let (_dir, state) = setup_indexed_db();

    // Default: no category filter, default limit.
    let query = EntryPointsQuery {
        category: None,
        limit: None,
    };
    let result = entry_points(State(state.clone()), Query(query))
        .await
        .expect("entry_points should succeed");
    let response = result.0;

    // The Python fixture has no `main` symbol; the handler must still return
    // a successful empty response, never a 5xx.
    let has_main_filter = EntryPointsQuery {
        category: Some("main".to_string()),
        limit: Some(10),
    };
    let main_result = entry_points(State(state.clone()), Query(has_main_filter))
        .await
        .expect("main-filtered entry_points should succeed");
    assert!(
        main_result
            .0
            .entry_points
            .iter()
            .all(|e| e.category == "main"),
        "category filter should constrain results"
    );

    // Unknown category returns empty, not error.
    let unknown_filter = EntryPointsQuery {
        category: Some("nonexistent".to_string()),
        limit: None,
    };
    let unknown_result = entry_points(State(state), Query(unknown_filter))
        .await
        .expect("unknown category should succeed with empty result");
    assert!(unknown_result.0.entry_points.is_empty());

    // Even when no entry points exist, the response shape must be consistent.
    let _ = response.entry_points;
}

#[tokio::test]
async fn test_dashboard_complexity_hotspots_handler() {
    let (_dir, state) = setup_indexed_db();

    let query = ComplexityHotspotsQuery { limit: Some(5) };
    let result = complexity_hotspots(State(state.clone()), Query(query))
        .await
        .expect("complexity_hotspots should succeed");
    let response = result.0;

    assert!(
        response.hotspots.len() <= 5,
        "limit should cap result count, got {}",
        response.hotspots.len()
    );
    // Default limit when None — should clamp to a sane upper bound.
    let default_query = ComplexityHotspotsQuery { limit: None };
    let default_result = complexity_hotspots(State(state), Query(default_query))
        .await
        .expect("default limit should succeed");
    assert!(
        default_result.0.hotspots.len() <= 100,
        "default limit must cap below 100, got {}",
        default_result.0.hotspots.len()
    );
}

#[tokio::test]
async fn test_dashboard_god_objects_handler() {
    let (_dir, state) = setup_indexed_db();

    // Threshold of 0 should match every non-dead, non-test symbol.
    let permissive = GodObjectsQuery {
        threshold: Some(0),
        limit: Some(50),
    };
    let result = god_objects(State(state.clone()), Query(permissive))
        .await
        .expect("permissive god_objects should succeed");
    let permissive_count = result.0.god_objects.len();

    // High threshold should yield fewer (or zero) results.
    let strict = GodObjectsQuery {
        threshold: Some(10_000),
        limit: Some(50),
    };
    let strict_result = god_objects(State(state), Query(strict))
        .await
        .expect("strict god_objects should succeed");
    assert!(
        strict_result.0.god_objects.len() <= permissive_count,
        "higher threshold must not yield more results: strict={} vs permissive={}",
        strict_result.0.god_objects.len(),
        permissive_count
    );
}

#[tokio::test]
async fn test_dashboard_dependency_path_handler() {
    let (_dir, state) = setup_indexed_db();

    // The python_repo fixture wires greet -> helper at minimum; if call
    // resolution finds it, the path should be reachable.
    let query = DependencyPathQuery {
        from: "greet".to_string(),
        to: "helper".to_string(),
    };
    let result = dependency_path(State(state.clone()), Query(query))
        .await
        .expect("dependency_path should succeed");
    let response = result.0;

    // Either reachable (path returned) or unreachable (empty path) — never crash.
    if response.reachable {
        assert!(
            !response.path.is_empty(),
            "reachable path must be non-empty"
        );
        assert_eq!(
            response.path_length,
            response.path.len().saturating_sub(1),
            "path_length should equal hops (path nodes - 1)"
        );
    } else {
        assert!(response.path.is_empty(), "unreachable path must be empty");
        assert_eq!(response.path_length, 0);
    }

    // Missing symbol => 200 with reachable=false, summary describes the miss.
    let missing = DependencyPathQuery {
        from: "doesnotexist_xyzzy".to_string(),
        to: "helper".to_string(),
    };
    let missing_result = dependency_path(State(state), Query(missing))
        .await
        .expect("missing symbol should succeed with structured miss");
    assert!(!missing_result.0.reachable);
    assert!(
        missing_result.0.summary.contains("doesnotexist")
            || missing_result
                .0
                .summary
                .to_lowercase()
                .contains("not found"),
        "summary should mention the missing symbol or 'not found', got: {}",
        missing_result.0.summary
    );
}

#[tokio::test]
async fn test_dashboard_propose_edit_plan_handler() {
    let (_dir, state) = setup_indexed_db();

    // The python_repo fixture wires greet -> helper, so `helper` has at least
    // one dependent (`greet`). Editing helper requires touching greet first.
    let query = ProposeEditPlanQuery {
        symbol: Some("helper".to_string()),
        id: None,
    };
    let result = propose_edit_plan(State(state.clone()), ApiQuery(query))
        .await
        .expect("propose_edit_plan should succeed");
    let response = result.0;

    let symbol = response
        .symbol
        .as_ref()
        .expect("resolved symbol must populate response.symbol");
    assert_eq!(symbol.name, "helper");

    // Default ordering on a small DAG must be the deterministic topological one.
    assert!(
        response.ordering_strategy == "topological"
            || response.ordering_strategy == "bfs_depth_fallback",
        "ordering_strategy must be one of the two known values, got: {}",
        response.ordering_strategy
    );

    // total_dependents must equal the edit_order length (the same dependent
    // cone, surfaced as both a count and a list).
    assert_eq!(
        response.total_dependents,
        response.edit_order.len(),
        "total_dependents must match edit_order length"
    );

    // affected_test_count must equal the count of is_test entries — REST
    // mirror of the MCP invariant.
    assert_eq!(
        response.affected_test_count,
        response.affected_tests.len(),
        "affected_test_count must match affected_tests length"
    );
    let test_steps = response.edit_order.iter().filter(|e| e.is_test).count();
    assert_eq!(
        response.affected_tests.len(),
        test_steps,
        "affected_tests must equal the is_test rows in edit_order"
    );

    // Steps must be 1-indexed and consecutive.
    for (i, entry) in response.edit_order.iter().enumerate() {
        assert_eq!(entry.step, i + 1, "edit_order steps must be 1-indexed");
    }

    // Idempotent ordering — same query twice produces byte-identical edit_order.
    let repeat_query = ProposeEditPlanQuery {
        symbol: Some("helper".to_string()),
        id: None,
    };
    let repeat = propose_edit_plan(State(state.clone()), ApiQuery(repeat_query))
        .await
        .expect("repeat propose_edit_plan should succeed");
    let names_a: Vec<&str> = response
        .edit_order
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    let names_b: Vec<&str> = repeat
        .0
        .edit_order
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(
        names_a, names_b,
        "edit_order must be deterministic across repeated calls"
    );

    // Missing symbol => 200 OK with structured summary, never an error.
    let missing = ProposeEditPlanQuery {
        symbol: Some("doesnotexist_xyzzy".to_string()),
        id: None,
    };
    let missing_result = propose_edit_plan(State(state), ApiQuery(missing))
        .await
        .expect("missing symbol should succeed with structured miss");
    assert!(missing_result.0.symbol.is_none());
    assert_eq!(missing_result.0.total_dependents, 0);
    assert!(missing_result.0.edit_order.is_empty());
    assert!(
        missing_result
            .0
            .summary
            .to_lowercase()
            .contains("not found"),
        "summary should mention 'not found', got: {}",
        missing_result.0.summary
    );
}

#[test]
fn test_describe_symbol_propagates_db_errors() {
    use ariadne::dashboard::describe::describe_symbol;
    use ariadne::db::{write, Database};

    let db = Database::open_in_memory().expect("in-memory db");
    let svc = write::insert_service(&db, "test", "/tmp/t", "monolith", "rust").unwrap();
    let file = write::insert_file(&db, svc, "src/a.rs", "/tmp/t/src/a.rs", "rust", 0.0).unwrap();
    let sym = write::insert_symbol(
        &db, file, "f", "a::f", "function", 1, 5, true, false, "", "", None,
    )
    .unwrap();

    // Break the substrate describe reads couplings from: a query error must
    // surface as Err, not render as "no couplings" on a live dashboard.
    db.conn()
        .execute_batch("DROP TABLE coupling")
        .expect("drop table");

    let result = describe_symbol(&db, sym);
    assert!(
        result.is_err(),
        "describe_symbol must propagate DB errors instead of rendering empty metrics"
    );
}

// ---------------------------------------------------------------------------
// Dashboard v3 (docs/superpowers/specs/2026-11-30-dashboard-v3-api.md)
// ---------------------------------------------------------------------------

mod v3 {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Arc;

    use ariadne::analysis::layers::{compute_layers, layer_name, EdgeKind};
    use ariadne::analysis::scope::{file_risk, module_of, scope_of, Scope, ScopeFilter};
    use ariadne::dashboard::api::{
        health, insights, propose_edit_plan, search_symbols, ApiQuery, DbState,
        ProposeEditPlanQuery, SearchQuery,
    };
    use ariadne::dashboard::v3::{
        self, BlastQuery, FileQuery, ModuleQuery, ScopeQuery, SymbolQuery,
    };
    use ariadne::db::{write, Database};
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    /// A hand-built index with known numbers.
    ///
    /// Files (path, lines, commits):
    ///   src/db/query.rs 100/10, src/db/mod.rs 50/4, src/graph/mod.rs 80/5,
    ///   src/commands/run.rs 30/2, src/main.rs 10/1 (prod)
    ///   tests/test_db.rs 40/3 (test), tests/fixtures/repo/app.py 5/1 (fixture)
    ///
    /// Resolved calls:
    ///   query_a→conn ×1, query_a→build ×2, build→conn ×2, build→walk, walk→build,
    ///   run→query_a ×2, run→build ×1, main→run ×2,
    ///   test_query→query_a ×3, test_query→conn ×1,
    ///   fixture conn→Database::conn, fixture conn↔fixture_helper
    /// plus one unresolved call.
    struct Synthetic {
        _dir: tempfile::TempDir,
        state: DbState,
        ids: HashMap<&'static str, i64>,
    }

    fn call(db: &Database, caller: i64, callee: Option<i64>, file_id: i64, times: usize) {
        for _ in 0..times {
            db.conn()
                .execute(
                    "INSERT INTO calls (caller_symbol_id, callee_symbol_id, callee_name, file_id, line, confidence, resolution)
                     VALUES (?1, ?2, 'x', ?3, 1, 1.0, ?4)",
                    rusqlite::params![
                        caller,
                        callee,
                        file_id,
                        if callee.is_some() { "exact" } else { "unresolved" }
                    ],
                )
                .expect("insert call");
        }
    }

    fn build_synthetic() -> Synthetic {
        let dir = tempfile::TempDir::new().unwrap();
        let db_path = dir.path().join("synthetic.db");
        let db = Database::open(&db_path).unwrap();
        let svc =
            write::insert_service(&db, "synthetic", "/abs/synthetic", "monolith", "rust").unwrap();

        let file = |path: &str, lang: &str, lines: i64, commits: i64| {
            let id =
                write::insert_file(&db, svc, path, &format!("/abs/synthetic/{path}"), lang, 0.0)
                    .unwrap();
            write::set_file_line_count(&db, id, lines).unwrap();
            write::set_file_commit_count(&db, id, commits).unwrap();
            id
        };
        let f_query = file("src/db/query.rs", "rust", 100, 10);
        let f_dbmod = file("src/db/mod.rs", "rust", 50, 4);
        let f_graph = file("src/graph/mod.rs", "rust", 80, 5);
        let f_run = file("src/commands/run.rs", "rust", 30, 2);
        let f_main = file("src/main.rs", "rust", 10, 1);
        let f_test = file("tests/test_db.rs", "rust", 40, 3);
        let f_fix = file("tests/fixtures/repo/app.py", "python", 5, 1);

        let mut ids = HashMap::new();
        let mut sym = |key: &'static str,
                       file_id: i64,
                       name: &str,
                       qn: &str,
                       kind: &str,
                       lines: (u32, u32),
                       is_test: bool| {
            let id = write::insert_symbol(
                &db, file_id, name, qn, kind, lines.0, lines.1, true, is_test, "sig", "", None,
            )
            .unwrap();
            ids.insert(key, id);
            id
        };
        let query_a = sym(
            "query_a",
            f_query,
            "query_a",
            "query_a",
            "function",
            (10, 20),
            false,
        );
        let query_b = sym(
            "query_b",
            f_query,
            "query_b",
            "query_b",
            "function",
            (30, 40),
            false,
        );
        let conn = sym(
            "conn",
            f_dbmod,
            "conn",
            "Database::conn",
            "method",
            (5, 8),
            false,
        );
        sym(
            "connect",
            f_dbmod,
            "connect",
            "Database::connect",
            "method",
            (10, 15),
            false,
        );
        sym(
            "reconnect",
            f_dbmod,
            "reconnect",
            "Database::reconnect",
            "method",
            (20, 25),
            false,
        );
        let build = sym(
            "build",
            f_graph,
            "build",
            "build",
            "function",
            (1, 20),
            false,
        );
        let walk = sym("walk", f_graph, "walk", "walk", "function", (30, 50), false);
        let run = sym("run", f_run, "run", "run", "function", (1, 10), false);
        let main = sym("main", f_main, "main", "main", "function", (1, 5), false);
        let test_query = sym(
            "test_query",
            f_test,
            "test_query",
            "test_query",
            "function",
            (1, 10),
            true,
        );
        let unused = sym(
            "unused_helper",
            f_test,
            "unused_helper",
            "unused_helper",
            "function",
            (20, 25),
            true,
        );
        let fx_conn = sym(
            "fixture_conn",
            f_fix,
            "conn",
            "fixtures::conn",
            "function",
            (1, 2),
            false,
        );
        let fx_helper = sym(
            "fixture_helper",
            f_fix,
            "fixture_helper",
            "fixture_helper",
            "function",
            (3, 4),
            false,
        );
        let fx_dead = sym(
            "fixture_dead",
            f_fix,
            "fixture_dead",
            "fixture_dead",
            "function",
            (5, 5),
            false,
        );

        for dead in [query_b, unused, fx_dead] {
            db.conn()
                .execute("UPDATE symbols SET is_dead = 1 WHERE id = ?1", [dead])
                .unwrap();
        }

        call(&db, query_a, Some(conn), f_query, 1);
        call(&db, query_a, Some(build), f_query, 2);
        call(&db, build, Some(conn), f_graph, 2);
        call(&db, build, Some(walk), f_graph, 1);
        call(&db, walk, Some(build), f_graph, 1);
        call(&db, run, Some(query_a), f_run, 2);
        call(&db, run, Some(build), f_run, 1);
        call(&db, main, Some(run), f_main, 2);
        call(&db, test_query, Some(query_a), f_test, 3);
        call(&db, test_query, Some(conn), f_test, 1);
        call(&db, fx_conn, Some(conn), f_fix, 1);
        call(&db, fx_conn, Some(fx_helper), f_fix, 1);
        call(&db, fx_helper, Some(fx_conn), f_fix, 1);
        call(&db, query_a, None, f_query, 1);

        // 2026-11-30T16:10:00Z
        write::insert_symbol_history(
            &db,
            conn,
            Some(1_700_000_000),
            Some(1_796_055_000),
            3,
            2,
            false,
        )
        .unwrap();
        db.set_metadata("last_indexed", "2026-11-30T16:10:00Z")
            .unwrap();
        db.set_metadata("index_duration_ms", "385").unwrap();
        db.set_metadata("git_commit_count", "12").unwrap();
        db.set_metadata("git_first_commit_date", "2026-01-01")
            .unwrap();
        db.set_metadata("git_last_commit_date", "2026-11-30")
            .unwrap();
        db.set_metadata("pipeline_generation", "3").unwrap();

        drop(db);
        Synthetic {
            _dir: dir,
            state: Arc::new(db_path),
            ids,
        }
    }

    fn scope_q(scope: &str) -> ApiQuery<ScopeQuery> {
        ApiQuery(ScopeQuery {
            scope: Some(scope.to_string()),
        })
    }

    fn status_of(err: ariadne::dashboard::api::ApiError) -> StatusCode {
        err.into_response().status()
    }

    // ---- shared definitions ----

    #[test]
    fn module_of_table() {
        let cases = [
            ("src/db/query.rs", "db"),
            ("src/main.rs", "root"),
            ("tests/test_x.rs", "tests"),
            ("examples/a/b.rs", "examples"),
            ("main.py", "root"),
            ("lib/foo/bar.rb", "foo"),
            ("app/models/user.rb", "models"),
            ("pkg/server/http/h.go", "server"),
            ("internal/auth/a.go", "auth"),
            ("source/x/y.cs", "x"),
            ("lib/single.rb", "root"),
            ("docs/guide/a.md", "docs"),
            ("web/src/components/a.tsx", "web"),
        ];
        for (path, want) in cases {
            assert_eq!(module_of(path), want, "module_of({path})");
        }
    }

    #[test]
    fn scope_of_table() {
        let cases = [
            ("src/db/query.rs", false, Scope::Prod),
            ("tests/test_x.rs", false, Scope::Test),
            ("tests/fixtures/python_repo/main.py", false, Scope::Fixture),
            ("src/__fixtures__/a.ts", false, Scope::Fixture),
            ("pkg/x/testdata/in.go", false, Scope::Fixture),
            ("lib/test_data/a.py", false, Scope::Fixture),
            ("src/test/java/AppTest.java", false, Scope::Test),
            ("src/__tests__/a.ts", false, Scope::Test),
            ("spec/models/user_spec.rb", false, Scope::Test),
            ("specs/a.ts", false, Scope::Test),
            ("pkg/server/server_test.go", false, Scope::Test),
            ("app/test_utils.py", false, Scope::Test),
            ("web/button.test.tsx", false, Scope::Test),
            ("web/button.spec.ts", false, Scope::Test),
            ("lib/user_spec.rb", false, Scope::Test),
            ("src/latest.rs", false, Scope::Prod),
            ("src/contest_x.rs", false, Scope::Prod),
            ("src/testing.rs", false, Scope::Prod),
            ("src/helpers.rs", true, Scope::Test),
        ];
        for (path, majority, want) in cases {
            assert_eq!(
                scope_of(path, majority),
                want,
                "scope_of({path}, {majority})"
            );
        }
        assert!(ScopeFilter::Prod.includes(Scope::Prod));
        assert!(!ScopeFilter::Prod.includes(Scope::Test));
        assert!(ScopeFilter::All.includes(Scope::Test));
        assert!(!ScopeFilter::All.includes(Scope::Fixture));
    }

    #[test]
    fn risk_formula() {
        // (commits / max_commits) * sqrt(callers_prod / max_callers_prod), 3 decimals.
        assert_eq!(file_risk(10, 2, 10, 3), 0.816);
        assert_eq!(file_risk(4, 3, 10, 3), 0.4);
        assert_eq!(file_risk(16, 122, 16, 214), 0.755);
        assert_eq!(file_risk(10, 10, 10, 10), 1.0);
        // Either maximum zero → 0.
        assert_eq!(file_risk(5, 0, 10, 0), 0.0);
        assert_eq!(file_risk(0, 5, 0, 10), 0.0);
        // Clamped to [0, 1] (a test file can out-churn every prod file).
        assert_eq!(file_risk(30, 10, 10, 10), 1.0);
    }

    #[test]
    fn layering_with_two_module_cycle() {
        let modules: Vec<String> = ["cli", "db", "graph", "pipeline", "util"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let edges: BTreeMap<(String, String), u64> = [
            ("cli", "pipeline", 5),
            ("pipeline", "db", 9),
            ("pipeline", "graph", 3),
            ("db", "graph", 4),
            ("graph", "db", 2),
            ("util", "cli", 1), // single call: drawn, but ignored for layering
        ]
        .iter()
        .map(|(a, b, n)| ((a.to_string(), b.to_string()), *n))
        .collect();

        let l = compute_layers(&modules, &edges);
        assert_eq!(l.layer_of("db"), Some(0));
        assert_eq!(l.layer_of("graph"), Some(0));
        assert_eq!(l.layer_of("util"), Some(0));
        assert_eq!(l.layer_of("pipeline"), Some(1));
        assert_eq!(l.layer_of("cli"), Some(2));
        assert_eq!(l.cycles, vec![vec!["db".to_string(), "graph".to_string()]]);
        assert_eq!(l.cycle_of("db"), l.cycle_of("graph"));
        assert!(l.cycle_of("db").is_some());
        assert_eq!(l.cycle_of("cli"), None);
        assert_eq!(l.edge_kind("db", "graph"), EdgeKind::Cycle);
        assert_eq!(l.edge_kind("cli", "pipeline"), EdgeKind::Down);
        assert_eq!(l.edge_kind("util", "cli"), EdgeKind::Up);
        assert_eq!(l.layers_in_use(), vec![2, 1, 0]);
        assert_eq!(layer_name(2, 2), "Entry points");
        assert_eq!(layer_name(1, 2), "Layer 1");
        assert_eq!(layer_name(0, 2), "Foundation");
        assert_eq!(layer_name(0, 0), "Foundation");
    }

    // ---- endpoints ----

    #[tokio::test]
    async fn files_endpoint() {
        let s = build_synthetic();
        let out = v3::files_handler(State(s.state.clone()), scope_q("prod"))
            .await
            .unwrap()
            .0;
        let paths: Vec<&str> = out.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "src/commands/run.rs",
                "src/db/mod.rs",
                "src/db/query.rs",
                "src/graph/mod.rs",
                "src/main.rs"
            ]
        );
        assert_eq!((out.max.commits, out.max.callers_prod), (10, 3));
        assert_eq!(out.threshold, 0.4);

        let q = out
            .files
            .iter()
            .find(|f| f.path == "src/db/query.rs")
            .unwrap();
        assert_eq!(q.module, "db");
        assert_eq!(q.scope, Scope::Prod);
        assert_eq!(q.language, "rust");
        assert_eq!(q.absolute_path, "/abs/synthetic/src/db/query.rs");
        assert_eq!((q.lines, q.symbols, q.dead, q.commits), (100, 2, 1, 10));
        assert_eq!((q.callers_prod, q.callers_test), (2, 3));
        assert_eq!(q.risk, 0.816);
        let m = out
            .files
            .iter()
            .find(|f| f.path == "src/db/mod.rs")
            .unwrap();
        // Fixture callers never count; same-file callers never count.
        assert_eq!((m.callers_prod, m.callers_test, m.risk), (3, 1, 0.4));
        let g = out
            .files
            .iter()
            .find(|f| f.path == "src/graph/mod.rs")
            .unwrap();
        assert_eq!((g.callers_prod, g.risk), (3, 0.5));

        let all = v3::files_handler(State(s.state.clone()), scope_q("all"))
            .await
            .unwrap()
            .0;
        assert_eq!(all.files.len(), 6, "all adds test files, never fixtures");
        assert!(all.files.iter().any(|f| f.scope == Scope::Test));
        assert!(all.files.iter().all(|f| f.scope != Scope::Fixture));

        let default = v3::files_handler(State(s.state.clone()), ApiQuery(ScopeQuery::default()))
            .await
            .unwrap()
            .0;
        assert_eq!(default.files.len(), 5, "scope defaults to prod");

        let bad = v3::files_handler(State(s.state), scope_q("everything"))
            .await
            .unwrap_err();
        assert_eq!(status_of(bad), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn overview_endpoint() {
        let s = build_synthetic();
        let o = v3::overview_handler(State(s.state.clone()), scope_q("prod"))
            .await
            .unwrap()
            .0;

        assert_eq!(o.repo.name.as_deref(), Some("synthetic"));
        assert_eq!(o.repo.root.as_deref(), Some("/abs/synthetic"));
        assert_eq!(o.repo.last_indexed.as_deref(), Some("2026-11-30T16:10:00Z"));
        assert_eq!(o.repo.index_duration_ms, Some(385));
        assert!(o.repo.has_git);
        assert_eq!(o.repo.commits, Some(12));
        assert_eq!(o.repo.first_commit.as_deref(), Some("2026-01-01"));
        assert_eq!(o.repo.last_commit.as_deref(), Some("2026-11-30"));

        assert_eq!((o.stats.files, o.stats.symbols, o.stats.calls), (7, 14, 20));
        assert_eq!(o.stats.resolved_calls, 19);
        assert_eq!(o.stats.resolution_rate, 0.95);
        assert_eq!(
            o.stats.languages,
            vec!["rust".to_string()],
            "fixture python excluded"
        );
        assert_eq!(
            (
                o.stats.prod_files,
                o.stats.test_files,
                o.stats.fixture_files
            ),
            (5, 1, 1)
        );
        assert_eq!(o.stats.test_caller_share, 0.2857); // 4 / (10 + 4)

        let hot: Vec<(&str, f64)> = o
            .hotspots
            .iter()
            .map(|h| (h.path.as_str(), h.risk))
            .collect();
        assert_eq!(
            hot,
            [
                ("src/db/query.rs", 0.816),
                ("src/graph/mod.rs", 0.5),
                ("src/db/mod.rs", 0.4),
                ("src/commands/run.rs", 0.163)
            ]
        );
        assert_eq!(o.hotspot_count, 3);
        assert_eq!(o.threshold, 0.4);

        assert_eq!(
            o.module_cycles,
            vec![vec!["db".to_string(), "graph".to_string()]]
        );
        assert_eq!(o.symbol_cycles.len(), 1, "fixture cycle excluded");
        let names: Vec<&str> = o.symbol_cycles[0]
            .symbols
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(names, ["build", "walk"]);
        assert_eq!(o.symbol_cycles[0].symbols[0].file, "src/graph/mod.rs");
        assert_eq!(o.symbol_cycles[0].symbols[0].line, 1);

        assert_eq!((o.dead.prod, o.dead.test, o.dead.fixture), (1, 1, 1));
        let dead: Vec<&str> = o.dead.items.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(dead, ["query_b"]);
        assert_eq!(o.dead.items[0].scope, Scope::Prod);

        let mdo: Vec<(&str, i64, i64)> = o
            .most_depended_on
            .iter()
            .map(|m| (m.qualified_name.as_str(), m.callers_prod, m.callers_test))
            .collect();
        assert_eq!(
            mdo,
            [
                ("Database::conn", 3, 1),
                ("build", 3, 0),
                ("query_a", 2, 3),
                ("run", 2, 0)
            ]
        );

        // Same verdict as the shared health model on the same index.
        let db = Database::open(&s.state).unwrap();
        let graph = ariadne::db::query::build_call_graph(&db, None).unwrap();
        let shared = ariadne::analysis::health::codebase_health(&db, &graph);
        assert_eq!(o.health.grade, shared.grade);
        assert_eq!(o.health.summary, shared.summary);

        let all = v3::overview_handler(State(s.state.clone()), scope_q("all"))
            .await
            .unwrap()
            .0;
        let dead_all: Vec<&str> = all.dead.items.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(dead_all, ["query_b", "unused_helper"]);
        let mdo_all: Vec<&str> = all
            .most_depended_on
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(
            mdo_all,
            ["query_a", "conn", "build", "run"],
            "sorted by prod + test"
        );
    }

    #[tokio::test]
    async fn overview_fields_present_on_empty_index() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("empty.db");
        drop(Database::open(&path).unwrap());
        let state: DbState = Arc::new(path);
        let o = v3::overview_handler(State(state), ApiQuery(ScopeQuery::default()))
            .await
            .unwrap()
            .0;
        let json = serde_json::to_value(&o).unwrap();
        for key in [
            "repo",
            "stats",
            "hotspots",
            "hotspot_count",
            "threshold",
            "module_cycles",
            "symbol_cycles",
            "dead",
            "most_depended_on",
            "health",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        for key in [
            "name",
            "root",
            "last_indexed",
            "index_duration_ms",
            "has_git",
            "commits",
            "first_commit",
            "last_commit",
        ] {
            assert!(json["repo"].get(key).is_some(), "missing repo.{key}");
        }
        assert!(json["repo"]["last_indexed"].is_null());
        assert!(json["repo"]["commits"].is_null());
        assert_eq!(json["repo"]["has_git"], false);
        assert!(json["health"]["grade"].is_string());
    }

    #[tokio::test]
    async fn architecture_endpoint() {
        let s = build_synthetic();
        let a = v3::architecture_handler(State(s.state.clone()), scope_q("prod"))
            .await
            .unwrap()
            .0;

        let layers: Vec<(u32, &str)> = a
            .layers
            .iter()
            .map(|l| (l.index, l.name.as_str()))
            .collect();
        assert_eq!(
            layers,
            [(2, "Entry points"), (1, "Layer 1"), (0, "Foundation")]
        );

        let mods: Vec<(&str, Option<u32>, bool)> = a
            .modules
            .iter()
            .map(|m| (m.name.as_str(), m.layer, m.in_cycle))
            .collect();
        assert_eq!(
            mods,
            [
                ("root", Some(2), false),
                ("commands", Some(1), false),
                ("db", Some(0), true),
                ("graph", Some(0), true)
            ]
        );
        let db = a.modules.iter().find(|m| m.name == "db").unwrap();
        let graph = a.modules.iter().find(|m| m.name == "graph").unwrap();
        assert_eq!(db.cycle_id, graph.cycle_id);
        assert!(db.cycle_id.is_some());
        assert_eq!(
            (db.files, db.symbols, db.lines, db.commits, db.dead),
            (2, 5, 150, 14, 1)
        );
        assert_eq!((db.calls_in, db.calls_out, db.calls_in_test), (4, 2, 4));
        let commands = a.modules.iter().find(|m| m.name == "commands").unwrap();
        assert_eq!(commands.cycle_id, None);
        assert_eq!((commands.calls_in, commands.calls_out), (2, 3));

        let edges: Vec<(&str, &str, u64, EdgeKind)> = a
            .edges
            .iter()
            .map(|e| (e.from.as_str(), e.to.as_str(), e.calls, e.kind))
            .collect();
        assert_eq!(
            edges,
            [
                ("commands", "db", 2, EdgeKind::Down),
                ("db", "graph", 2, EdgeKind::Cycle),
                ("graph", "db", 2, EdgeKind::Cycle),
                ("root", "commands", 2, EdgeKind::Down),
                ("commands", "graph", 1, EdgeKind::Down),
            ]
        );
        assert!(a.test_edges.is_empty(), "scope=prod has no test edges");

        let all = v3::architecture_handler(State(s.state), scope_q("all"))
            .await
            .unwrap()
            .0;
        let te: Vec<(&str, u64)> = all
            .test_edges
            .iter()
            .map(|t| (t.to.as_str(), t.calls))
            .collect();
        assert_eq!(te, [("db", 4)]);
        let json = serde_json::to_value(&all).unwrap();
        assert_eq!(json["edges"][1]["kind"], "cycle");
        assert!(json["modules"][0]["cycle_id"].is_null());
    }

    #[tokio::test]
    async fn symbol_endpoint() {
        let s = build_synthetic();
        let id = s.ids["conn"];
        let p = v3::symbol_handler(
            State(s.state.clone()),
            ApiQuery(SymbolQuery { id: Some(id) }),
        )
        .await
        .unwrap()
        .0;

        assert_eq!(p.symbol.id, id);
        assert_eq!(p.symbol.qualified_name, "Database::conn");
        assert_eq!(p.symbol.file, "src/db/mod.rs");
        assert_eq!(p.symbol.absolute_path, "/abs/synthetic/src/db/mod.rs");
        assert_eq!((p.symbol.line_start, p.symbol.line_end), (5, 8));
        assert_eq!(p.symbol.signature, "sig");
        assert_eq!(p.symbol.module, "db");
        assert_eq!(p.symbol.scope, Scope::Prod);
        assert_eq!(p.symbol.language, "rust");
        assert!(!p.symbol.is_dead);
        assert!(p.symbol.is_exported);
        assert!(!p.description.is_empty());

        // Distinct caller symbols (same-file included), fixtures excluded.
        assert_eq!(
            (
                p.metrics.callers_prod,
                p.metrics.callers_test,
                p.metrics.callees
            ),
            (2, 1, 0)
        );
        assert_eq!((p.metrics.commits, p.metrics.authors), (3, 2));
        assert_eq!(p.metrics.last_modified.as_deref(), Some("2026-11-30"));
        assert!(!p.metrics.is_volatile);

        let callers: Vec<(&str, Scope)> = p
            .callers
            .iter()
            .map(|c| (c.name.as_str(), c.scope))
            .collect();
        assert_eq!(
            callers,
            [
                ("query_a", Scope::Prod),
                ("build", Scope::Prod),
                ("test_query", Scope::Test)
            ]
        );
        assert_eq!(p.callers[0].module, "db");
        assert_eq!(p.callers[0].line, 10);
        assert!(p.callees.is_empty());

        assert_eq!((p.blast.total, p.blast.prod, p.blast.max_depth), (6, 5, 3));
        let by_depth: Vec<(u32, usize, usize)> = p
            .blast
            .by_depth
            .iter()
            .map(|d| (d.depth, d.total, d.prod))
            .collect();
        assert_eq!(by_depth, [(1, 3, 2), (2, 2, 2), (3, 1, 1)]);

        // Callees of query_a: conn and build, de-duplicated.
        let qa = v3::build_symbol_page(&Database::open(&s.state).unwrap(), s.ids["query_a"])
            .unwrap()
            .unwrap();
        let callees: Vec<&str> = qa.callees.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(callees, ["conn", "build"]);
        assert_eq!(qa.metrics.last_modified, None, "no history → null");

        let missing = v3::symbol_handler(
            State(s.state.clone()),
            ApiQuery(SymbolQuery { id: Some(999_999) }),
        )
        .await
        .unwrap_err();
        assert_eq!(missing.code, "not_found");
        assert_eq!(status_of(missing), StatusCode::NOT_FOUND);

        let no_id = v3::symbol_handler(State(s.state), ApiQuery(SymbolQuery { id: None }))
            .await
            .unwrap_err();
        assert_eq!(status_of(no_id), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn blast_radius_endpoint() {
        let s = build_synthetic();
        let conn = s.ids["conn"];
        let q = |depth: Option<i64>| {
            ApiQuery(BlastQuery {
                id: Some(conn),
                depth,
            })
        };

        let b = v3::blast_radius_handler(State(s.state.clone()), q(None))
            .await
            .unwrap()
            .0;
        assert_eq!(
            (b.total, b.prod, b.max_depth, b.truncated),
            (6, 5, 3, false)
        );
        let items: Vec<(&str, u32, Scope)> = b
            .items
            .iter()
            .map(|i| (i.name.as_str(), i.depth, i.scope))
            .collect();
        // By depth, then scope (prod first), then file.
        assert_eq!(
            items,
            [
                ("query_a", 1, Scope::Prod),
                ("build", 1, Scope::Prod),
                ("test_query", 1, Scope::Test),
                ("run", 2, Scope::Prod),
                ("walk", 2, Scope::Prod),
                ("main", 3, Scope::Prod),
            ]
        );
        assert!(b.items.iter().all(|i| i.scope != Scope::Fixture));

        let shallow = v3::blast_radius_handler(State(s.state.clone()), q(Some(1)))
            .await
            .unwrap()
            .0;
        assert_eq!((shallow.total, shallow.max_depth), (3, 1));
        assert!(shallow.items.iter().all(|i| i.depth == 1));

        // Clamped to 1..=6.
        let clamped_low = v3::blast_radius_handler(State(s.state.clone()), q(Some(-3)))
            .await
            .unwrap()
            .0;
        assert_eq!(clamped_low.max_depth, 1);
        let clamped_high = v3::blast_radius_handler(State(s.state.clone()), q(Some(99)))
            .await
            .unwrap()
            .0;
        assert_eq!(clamped_high.total, 6);

        let missing = v3::blast_radius_handler(
            State(s.state),
            ApiQuery(BlastQuery {
                id: Some(424_242),
                depth: None,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(status_of(missing), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn blast_radius_caps_items_at_600() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("wide.db");
        let target;
        {
            let db = Database::open(&path).unwrap();
            let svc = write::insert_service(&db, "wide", "/w", "monolith", "rust").unwrap();
            let f = write::insert_file(&db, svc, "src/core/a.rs", "/w/src/core/a.rs", "rust", 0.0)
                .unwrap();
            target = write::insert_symbol(
                &db, f, "t", "t", "function", 1, 2, true, false, "", "", None,
            )
            .unwrap();
            for i in 0..650 {
                let c = write::insert_symbol(
                    &db,
                    f,
                    &format!("c{i}"),
                    &format!("c{i}"),
                    "function",
                    3,
                    4,
                    true,
                    false,
                    "",
                    "",
                    None,
                )
                .unwrap();
                call(&db, c, Some(target), f, 1);
            }
        }
        let b = v3::blast_radius_handler(
            State(Arc::new(path)),
            ApiQuery(BlastQuery {
                id: Some(target),
                depth: Some(2),
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(b.total, 650);
        assert_eq!(b.items.len(), 600);
        assert!(b.truncated);
    }

    #[tokio::test]
    async fn file_endpoint() {
        let s = build_synthetic();
        let q = |p: &str| {
            ApiQuery(FileQuery {
                path: Some(p.to_string()),
            })
        };

        let page = v3::file_handler(State(s.state.clone()), q("src/db/mod.rs"))
            .await
            .unwrap()
            .0;
        assert_eq!(page.file.path, "src/db/mod.rs");
        assert_eq!(
            (
                page.file.callers_prod,
                page.file.callers_test,
                page.file.risk
            ),
            (3, 1, 0.4)
        );
        let syms: Vec<(&str, u32, i64, i64)> = page
            .symbols
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    s.line_start,
                    s.callers_prod,
                    s.callers_test,
                )
            })
            .collect();
        assert_eq!(
            syms,
            [
                ("conn", 5, 2, 1),
                ("connect", 10, 0, 0),
                ("reconnect", 20, 0, 0)
            ]
        );

        let query_rs = v3::file_handler(State(s.state.clone()), q("src/db/query.rs"))
            .await
            .unwrap()
            .0;
        let b = query_rs
            .symbols
            .iter()
            .find(|s| s.name == "query_b")
            .unwrap();
        assert!(b.is_dead);

        // Fixture paths are allowed here.
        let fixture = v3::file_handler(State(s.state.clone()), q("tests/fixtures/repo/app.py"))
            .await
            .unwrap()
            .0;
        assert_eq!(fixture.file.scope, Scope::Fixture);
        assert_eq!(fixture.symbols.len(), 3);

        let missing = v3::file_handler(State(s.state.clone()), q("src/nope.rs"))
            .await
            .unwrap_err();
        assert_eq!(status_of(missing), StatusCode::NOT_FOUND);
        let no_path = v3::file_handler(State(s.state), ApiQuery(FileQuery { path: None }))
            .await
            .unwrap_err();
        assert_eq!(status_of(no_path), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn module_endpoint() {
        let s = build_synthetic();
        let q = |name: &str, scope: Option<&str>| {
            ApiQuery(ModuleQuery {
                name: Some(name.to_string()),
                scope: scope.map(str::to_string),
            })
        };

        let db = v3::module_handler(State(s.state.clone()), q("db", None))
            .await
            .unwrap()
            .0;
        assert_eq!(db.module.name, "db");
        assert_eq!(db.module.layer, Some(0));
        assert!(db.module.in_cycle);
        let files: Vec<&str> = db.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            files,
            ["src/db/query.rs", "src/db/mod.rs"],
            "risk descending"
        );
        let top: Vec<(&str, i64, i64)> = db
            .top_symbols
            .iter()
            .map(|t| (t.name.as_str(), t.callers_prod, t.callers_test))
            .collect();
        assert_eq!(
            top,
            [
                ("conn", 2, 1),
                ("query_a", 1, 1),
                ("connect", 0, 0),
                ("reconnect", 0, 0),
                ("query_b", 0, 0)
            ]
        );
        assert_eq!(db.top_symbols[0].file, "src/db/mod.rs");
        let uses: Vec<(&str, u64)> = db
            .uses
            .iter()
            .map(|u| (u.module.as_str(), u.calls))
            .collect();
        assert_eq!(uses, [("graph", 2)]);
        let used_by: Vec<(&str, u64)> = db
            .used_by
            .iter()
            .map(|u| (u.module.as_str(), u.calls))
            .collect();
        assert_eq!(used_by, [("commands", 2), ("graph", 2)]);

        let db_all = v3::module_handler(State(s.state.clone()), q("db", Some("all")))
            .await
            .unwrap()
            .0;
        let used_by_all: Vec<(&str, u64)> = db_all
            .used_by
            .iter()
            .map(|u| (u.module.as_str(), u.calls))
            .collect();
        assert_eq!(used_by_all, [("tests", 4), ("commands", 2), ("graph", 2)]);

        // The tests module exists only under scope=all, as a minimal module.
        let err = v3::module_handler(State(s.state.clone()), q("tests", Some("prod")))
            .await
            .unwrap_err();
        assert_eq!(status_of(err), StatusCode::NOT_FOUND);
        let tests = v3::module_handler(State(s.state.clone()), q("tests", Some("all")))
            .await
            .unwrap()
            .0;
        assert_eq!(tests.module.layer, None);
        assert_eq!(tests.module.cycle_id, None);
        assert_eq!(
            (tests.module.files, tests.module.symbols, tests.module.dead),
            (1, 2, 1)
        );
        assert_eq!(tests.module.calls_out, 4);
        assert_eq!(tests.files.len(), 1, "fixtures stay out");
        let tests_uses: Vec<(&str, u64)> = tests
            .uses
            .iter()
            .map(|u| (u.module.as_str(), u.calls))
            .collect();
        assert_eq!(tests_uses, [("db", 4)]);
        let json = serde_json::to_value(&tests).unwrap();
        assert!(json["module"]["layer"].is_null());

        let unknown = v3::module_handler(State(s.state.clone()), q("nope", None))
            .await
            .unwrap_err();
        assert_eq!(status_of(unknown), StatusCode::NOT_FOUND);
        let bad_scope = v3::module_handler(State(s.state), q("db", Some("x")))
            .await
            .unwrap_err();
        assert_eq!(status_of(bad_scope), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn graph_nodes_carry_a_per_symbol_scope() {
        let s = build_synthetic();
        {
            // A Rust `mod tests` function inside a production file.
            let db = Database::open(s.state.as_path()).unwrap();
            let f: i64 = db
                .conn()
                .query_row(
                    "SELECT id FROM files WHERE path = 'src/db/query.rs'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            write::insert_symbol(
                &db,
                f,
                "inline_test",
                "tests::inline_test",
                "function",
                90,
                99,
                false,
                true,
                "sig",
                "",
                None,
            )
            .unwrap();
        }
        let g = ariadne::dashboard::api::graph_data(State(s.state.clone()))
            .await
            .unwrap()
            .0;
        let scope = |qn: &str| {
            g.nodes
                .iter()
                .find(|n| n.qualified_name == qn)
                .map(|n| n.scope)
        };
        assert_eq!(scope("Database::conn"), Some(Scope::Prod));
        assert_eq!(
            scope("test_query"),
            Some(Scope::Test),
            "marked by the parser"
        );
        assert_eq!(
            scope("unused_helper"),
            Some(Scope::Test),
            "not marked, but in a test path"
        );
        assert_eq!(
            scope("tests::inline_test"),
            Some(Scope::Test),
            "a test inside a production file"
        );
        assert_eq!(scope("fixtures::conn"), Some(Scope::Fixture));
    }

    #[tokio::test]
    async fn search_endpoint_ranks_and_reports_real_degrees() {
        let s = build_synthetic();
        let search = |q: &str, limit: Option<usize>| {
            search_symbols(
                State(s.state.clone()),
                ApiQuery(SearchQuery {
                    q: Some(q.to_string()),
                    limit,
                }),
            )
        };

        let results = search("conn", None).await.unwrap().0;
        let names: Vec<&str> = results.iter().map(|r| r.qualified_name.as_str()).collect();
        // exact, then prefix, then substring; the fixture `conn` is excluded.
        assert_eq!(
            names,
            ["Database::conn", "Database::connect", "Database::reconnect"]
        );
        let conn = &results[0];
        assert_eq!(conn.id, s.ids["conn"].to_string());
        assert_eq!(conn.in_degree, 5, "every resolved edge into conn");
        assert_eq!(conn.out_degree, 0);
        assert_eq!(conn.callers_prod, 2);
        assert_eq!(conn.module, "db");
        assert_eq!(conn.scope, Scope::Prod);
        assert_eq!(conn.file, "src/db/mod.rs");

        let qa = search("query_a", None).await.unwrap().0;
        assert_eq!((qa[0].in_degree, qa[0].out_degree), (5, 3));

        let one = search("conn", Some(1)).await.unwrap().0;
        assert_eq!(one.len(), 1);

        let json = serde_json::to_value(&results).unwrap();
        for key in [
            "id",
            "name",
            "kind",
            "file",
            "group",
            "in_degree",
            "out_degree",
            "is_dead",
            "line_start",
            "line_end",
            "signature",
            "qualified_name",
            "module",
            "scope",
            "callers_prod",
        ] {
            assert!(json[0].get(key).is_some(), "missing {key}");
        }
    }

    #[tokio::test]
    async fn search_limit_defaults_to_20_and_caps_at_50() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("many.db");
        {
            let db = Database::open(&path).unwrap();
            let svc = write::insert_service(&db, "m", "/m", "monolith", "rust").unwrap();
            let f =
                write::insert_file(&db, svc, "src/a/b.rs", "/m/src/a/b.rs", "rust", 0.0).unwrap();
            for i in 0..80 {
                write::insert_symbol(
                    &db,
                    f,
                    &format!("item_{i:02}"),
                    &format!("item_{i:02}"),
                    "function",
                    i,
                    i,
                    true,
                    false,
                    "",
                    "",
                    None,
                )
                .unwrap();
            }
        }
        let state: DbState = Arc::new(path);
        let run = |limit: Option<usize>| {
            search_symbols(
                State(state.clone()),
                ApiQuery(SearchQuery {
                    q: Some("item".to_string()),
                    limit,
                }),
            )
        };
        assert_eq!(run(None).await.unwrap().0.len(), 20);
        assert_eq!(run(Some(500)).await.unwrap().0.len(), 50);
    }

    #[tokio::test]
    async fn propose_edit_plan_accepts_id() {
        let s = build_synthetic();
        let plan = propose_edit_plan(
            State(s.state.clone()),
            ApiQuery(ProposeEditPlanQuery {
                symbol: None,
                id: Some(s.ids["conn"]),
            }),
        )
        .await
        .unwrap()
        .0;
        let target = plan.symbol.expect("resolved by id");
        assert_eq!(target.qualified_name, "Database::conn");
        assert!(plan.total_dependents > 0);

        // `conn` by name is ambiguous (the fixture has one too): 409.
        let ambiguous = propose_edit_plan(
            State(s.state.clone()),
            ApiQuery(ProposeEditPlanQuery {
                symbol: Some("conn".to_string()),
                id: None,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(ambiguous.code, "ambiguous_symbol");

        let missing = propose_edit_plan(
            State(s.state.clone()),
            ApiQuery(ProposeEditPlanQuery {
                symbol: None,
                id: Some(999_999),
            }),
        )
        .await
        .unwrap()
        .0;
        assert!(missing.symbol.is_none());

        let neither = propose_edit_plan(State(s.state), ApiQuery(ProposeEditPlanQuery::default()))
            .await
            .unwrap_err();
        assert_eq!(status_of(neither), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn insights_include_named_cycles() {
        let s = build_synthetic();
        let out = insights(State(s.state)).await.unwrap().0;
        let json = serde_json::to_value(&out).unwrap();
        assert!(json.get("circular_deps").is_some(), "existing field kept");
        let cycles = json["cycles"].as_array().unwrap();
        assert_eq!(cycles.len(), 1, "fixture cycle excluded");
        let members = cycles[0]["symbols"].as_array().unwrap();
        assert_eq!(members[0]["name"], "build");
        assert_eq!(members[0]["qualified_name"], "build");
        assert_eq!(members[0]["file"], "src/graph/mod.rs");
        assert_eq!(members[0]["line"], 1);
        assert!(members[0]["id"].is_i64());
        assert_eq!(members[1]["name"], "walk");
    }

    #[tokio::test]
    async fn health_reports_last_indexed_and_generation() {
        let s = build_synthetic();
        let (status, body) = health(State(s.state)).await;
        assert_eq!(status, StatusCode::OK);
        let json = serde_json::to_value(&body.0).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["db"], "connected");
        assert_eq!(json["last_indexed"], "2026-11-30T16:10:00Z");
        assert_eq!(json["generation"], 3);
        assert!(json["version"].is_string());

        let dir = tempfile::TempDir::new().unwrap();
        let fresh: DbState = Arc::new(dir.path().join("fresh.db"));
        let (_, body) = health(State(fresh)).await;
        let json = serde_json::to_value(&body.0).unwrap();
        assert!(json["last_indexed"].is_null());
        assert_eq!(json["generation"], 0);

        let broken: DbState = Arc::new(std::path::PathBuf::from("/dev/null/impossible.db"));
        let (status, body) = health(State(broken)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body.0.db, "unavailable");
    }

    #[tokio::test]
    async fn overview_health_matches_mcp_get_codebase_health() {
        use ariadne::mcp::tools::AriadneService;
        use rmcp::model::{CallToolRequestParam, ClientInfo, RawContent, RequestId};
        use rmcp::service::{AtomicU32RequestIdProvider, Peer, RequestContext, RoleServer};
        use rmcp::ServerHandler;

        let s = build_synthetic();
        let o = v3::overview_handler(State(s.state.clone()), ApiQuery(ScopeQuery::default()))
            .await
            .unwrap()
            .0;

        let service = AriadneService::new(Database::open(&s.state).unwrap());
        let (peer, _rx) = Peer::<RoleServer>::new(
            Arc::new(AtomicU32RequestIdProvider::default()),
            ClientInfo::default(),
        );
        let ctx = RequestContext {
            ct: tokio_util::sync::CancellationToken::new(),
            id: RequestId::Number(1),
            peer,
        };
        let result = service
            .call_tool(
                CallToolRequestParam {
                    name: std::borrow::Cow::Borrowed("get_codebase_health"),
                    arguments: None,
                },
                ctx,
            )
            .await
            .unwrap();
        let text = match &result.content[0].raw {
            RawContent::Text(t) => t.text.clone(),
            _ => panic!("expected text"),
        };
        let mcp: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(mcp["grade"], o.health.grade.as_str());
        assert_eq!(mcp["summary"], o.health.summary.as_str());
    }

    // ---- pipeline: line counts, commit counts, metadata ----

    fn commit_all(repo: &git2::Repository, paths: &[&str], secs: i64, msg: &str) {
        let mut index = repo.index().unwrap();
        for p in paths {
            index.add_path(std::path::Path::new(p)).unwrap();
        }
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::new("t", "t@example.com", &git2::Time::new(secs, 0)).unwrap();
        let parents: Vec<git2::Commit> = repo
            .head()
            .ok()
            .and_then(|h| h.peel_to_commit().ok())
            .into_iter()
            .collect();
        let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(Some("HEAD"), &sig, &sig, msg, &tree, &parent_refs)
            .unwrap();
    }

    #[test]
    fn pipeline_records_line_and_commit_counts_and_metadata() {
        let dir = tempfile::Builder::new()
            .prefix("ariadne-git")
            .tempdir()
            .unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        let repo = git2::Repository::init(&root).unwrap();

        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn a() {}\npub fn b() { a(); }\n",
        )
        .unwrap();
        std::fs::write(root.join("src/util.rs"), "pub fn c() {}").unwrap(); // no trailing \n
        commit_all(
            &repo,
            &["src/lib.rs", "src/util.rs"],
            1_767_225_600,
            "first",
        ); // 2026-01-01
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn a() {}\npub fn b() { a(); }\npub fn d() { b(); }\n",
        )
        .unwrap();
        commit_all(&repo, &["src/lib.rs"], 1_796_055_000, "second"); // 2026-11-30

        let db_path = dir.path().join("index.db");
        let db = Database::open(&db_path).unwrap();
        ariadne::pipeline::run_full_pipeline(&db, &root, &ariadne::config::RepoConfig::default())
            .unwrap();

        let row = |path: &str| -> (i64, i64) {
            db.conn()
                .query_row(
                    "SELECT line_count, commit_count FROM files WHERE path = ?1",
                    [path],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        assert_eq!(row("src/lib.rs"), (3, 2));
        assert_eq!(row("src/util.rs"), (1, 1));

        let meta = |k: &str| db.get_metadata(k).unwrap();
        assert_eq!(meta("git_commit_count").as_deref(), Some("2"));
        assert_eq!(meta("git_first_commit_date").as_deref(), Some("2026-01-01"));
        assert_eq!(meta("git_last_commit_date").as_deref(), Some("2026-11-30"));
        let last = meta("last_indexed").expect("last_indexed written");
        assert_eq!(last.len(), 20, "RFC 3339 UTC, seconds: {last}");
        assert!(last.ends_with('Z') && last.as_bytes()[10] == b'T');
        assert!(meta("index_duration_ms").unwrap().parse::<u64>().is_ok());

        // Watch-mode re-index keeps commit_count and refreshes line_count.
        #[cfg(feature = "watch")]
        {
            std::fs::write(root.join("src/util.rs"), "pub fn c() {}\n\npub fn e() {}\n").unwrap();
            let changed = root.join("src/util.rs");
            ariadne::watch::incremental::reindex_files(&db, &root, &[changed.as_path()]).unwrap();
            assert_eq!(row("src/util.rs"), (3, 1));
        }
    }

    #[test]
    fn pipeline_without_git_writes_no_git_metadata() {
        let dir = tempfile::Builder::new()
            .prefix("ariadne-nogit")
            .tempdir()
            .unwrap();
        let root = dir.path().join("plain");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("main.py"), "def f():\n    return 1\n").unwrap();
        let db = Database::open(&dir.path().join("i.db")).unwrap();
        ariadne::pipeline::run_full_pipeline(&db, &root, &ariadne::config::RepoConfig::default())
            .unwrap();
        // Only meaningful when the temp dir is not itself inside a git work tree.
        if git2::Repository::discover(&root).is_err() {
            assert_eq!(db.get_metadata("git_commit_count").unwrap(), None);
        }
        assert!(db.get_metadata("last_indexed").unwrap().is_some());
        let lines: i64 = db
            .conn()
            .query_row(
                "SELECT line_count FROM files WHERE path = 'main.py'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(lines, 2);
    }

    #[test]
    fn line_and_commit_columns_migrate_old_database() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("old.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE services (
                     id INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL,
                     type TEXT NOT NULL DEFAULT 'microservice', repo_path TEXT NOT NULL,
                     base_url TEXT DEFAULT '', primary_language TEXT DEFAULT '', last_indexed REAL);
                 CREATE TABLE files (
                     id INTEGER PRIMARY KEY,
                     service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                     path TEXT NOT NULL, absolute_path TEXT UNIQUE NOT NULL, language TEXT NOT NULL,
                     last_modified REAL NOT NULL, last_indexed REAL NOT NULL, community_id INTEGER,
                     parse_error_count INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO services (id, name, repo_path) VALUES (1, 'old', '/old');
                 INSERT INTO files (service_id, path, absolute_path, language, last_modified, last_indexed)
                     VALUES (1, 'src/a/b.rs', '/old/src/a/b.rs', 'rust', 0, 0);",
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        let (lines, commits): (i64, i64) = db
            .conn()
            .query_row("SELECT line_count, commit_count FROM files", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((lines, commits), (0, 0));
        let snap = ariadne::dashboard::v3::build_files(&db, ScopeFilter::Prod).unwrap();
        assert_eq!(snap.files.len(), 1);
        drop(db);
        // Re-opening a migrated database is a no-op.
        Database::open(&path).unwrap();
    }

    // ---- serving: host allowlist, headers, assets ----

    async fn spawn_dashboard(state: DbState) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = ariadne::dashboard::router(state, port).unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        port
    }

    struct RawResponse {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl RawResponse {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        }
    }

    async fn raw_get(port: u16, path: &str, host: &str, extra: &[(&str, &str)]) -> RawResponse {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        for (k, v) in extra {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let split = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header end");
        let head = String::from_utf8_lossy(&buf[..split]).to_string();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|l| l.split(' ').nth(1))
            .and_then(|s| s.parse().ok())
            .expect("status line");
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        RawResponse {
            status,
            headers,
            body: buf[split + 4..].to_vec(),
        }
    }

    fn assert_security_headers(r: &RawResponse) {
        assert_eq!(
            r.header("content-security-policy"),
            Some(ariadne::dashboard::assets::CONTENT_SECURITY_POLICY)
        );
        assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(r.header("referrer-policy"), Some("no-referrer"));
    }

    #[tokio::test]
    async fn host_allowlist_rejects_foreign_hosts() {
        let s = build_synthetic();
        let port = spawn_dashboard(s.state.clone()).await;

        for host in [
            format!("evil.example:{port}"),
            "127.0.0.1".to_string(),
            format!("127.0.0.1:{}", port.wrapping_add(1)),
            format!("localhost.evil.example:{port}"),
        ] {
            let r = raw_get(port, "/api/health", &host, &[]).await;
            assert_eq!(r.status, 421, "host {host} must be rejected");
            assert_security_headers(&r);
            let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(body["code"], "misdirected_request");
        }
        // Assets are guarded too, not just the API.
        let r = raw_get(port, "/", &format!("evil.example:{port}"), &[]).await;
        assert_eq!(r.status, 421);

        for host in [format!("127.0.0.1:{port}"), format!("localhost:{port}")] {
            let r = raw_get(port, "/api/health", &host, &[]).await;
            assert_eq!(r.status, 200, "host {host} must be accepted");
            assert!(r
                .header("content-type")
                .unwrap()
                .starts_with("application/json"));
        }
    }

    #[tokio::test]
    async fn security_headers_on_every_response() {
        let s = build_synthetic();
        let port = spawn_dashboard(s.state).await;
        let host = format!("127.0.0.1:{port}");
        for path in [
            "/",
            "/api/overview",
            "/api/symbol?id=999999",
            "/api/nope",
            "/some/route",
        ] {
            let r = raw_get(port, path, &host, &[]).await;
            assert_security_headers(&r);
        }
        let r = raw_get(port, "/api/symbol?id=999999", &host, &[]).await;
        assert_eq!(r.status, 404);
        let r = raw_get(port, "/api/symbol?id=abc", &host, &[]).await;
        assert_eq!(r.status, 400);
        let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(
            body["code"], "bad_request",
            "query errors use the ApiError shape"
        );
    }

    #[tokio::test]
    async fn spa_fallback_and_asset_mime_types() {
        let s = build_synthetic();
        let port = spawn_dashboard(s.state).await;
        let host = format!("localhost:{port}");

        let index = raw_get(port, "/", &host, &[]).await;
        assert_eq!(index.status, 200);
        assert!(index
            .header("content-type")
            .unwrap()
            .starts_with("text/html"));
        assert_eq!(index.header("cache-control"), Some("no-cache"));
        assert!(
            index.header("etag").is_none(),
            "index.html is revalidated, never ETagged"
        );
        let index_body = index.body.clone();

        for path in [
            "/symbol/123",
            "/map",
            "/deep/nested/route?x=1",
            "/index.html",
        ] {
            let r = raw_get(port, path, &host, &[]).await;
            assert_eq!(r.status, 200, "{path}");
            assert!(
                r.header("content-type").unwrap().starts_with("text/html"),
                "{path}"
            );
            assert_eq!(r.body, index_body, "{path} falls back to index.html");
        }

        // Unknown API paths are JSON 404s, never the SPA.
        let api = raw_get(port, "/api/does_not_exist", &host, &[]).await;
        assert_eq!(api.status, 404);
        assert!(api
            .header("content-type")
            .unwrap()
            .starts_with("application/json"));

        // Traversal never escapes the embedded folder.
        let trav = raw_get(port, "/../Cargo.toml", &host, &[]).await;
        assert!(!String::from_utf8_lossy(&trav.body).contains("[package]"));

        // Every other embedded file is served with its MIME type and an ETag.
        for asset in ariadne::dashboard::assets::embedded_paths() {
            if asset == "index.html" {
                continue;
            }
            let r = raw_get(port, &format!("/{asset}"), &host, &[]).await;
            assert_eq!(r.status, 200, "{asset}");
            assert_eq!(
                r.header("content-type"),
                Some(ariadne::dashboard::assets::mime_for(&asset)),
                "{asset}"
            );
            assert_eq!(r.header("cache-control"), Some("no-cache"));
            assert!(r.header("etag").is_some(), "{asset} carries an ETag");
        }

        use ariadne::dashboard::assets::mime_for;
        assert!(mime_for("index.html").starts_with("text/html"));
        assert!(mime_for("app.js").starts_with("text/javascript"));
        assert!(mime_for("mod.mjs").starts_with("text/javascript"));
        assert!(mime_for("style.css").starts_with("text/css"));
        assert_eq!(mime_for("data.json"), "application/json");
        assert_eq!(mime_for("icon.svg"), "image/svg+xml");
        assert_eq!(mime_for("logo.png"), "image/png");
        assert_eq!(mime_for("font.woff2"), "font/woff2");
        assert!(mime_for("robots.txt").starts_with("text/plain"));
    }

    #[tokio::test]
    async fn etag_returns_304() {
        use ariadne::dashboard::assets::{asset_response, etag_for};
        use axum::http::HeaderValue;

        // Direct: the response builder honours If-None-Match.
        let etag = etag_for(&[7u8; 32]);
        let fresh = asset_response("app.js", std::borrow::Cow::Borrowed(b"x"), &etag, None);
        assert_eq!(fresh.status(), StatusCode::OK);
        assert_eq!(fresh.headers()["etag"], etag.as_str());
        assert_eq!(fresh.headers()["cache-control"], "no-cache");
        let inm = HeaderValue::from_str(&etag).unwrap();
        let cached = asset_response(
            "app.js",
            std::borrow::Cow::Borrowed(b"x"),
            &etag,
            Some(&inm),
        );
        assert_eq!(cached.status(), StatusCode::NOT_MODIFIED);
        let other = HeaderValue::from_static("\"other\"");
        let stale = asset_response(
            "app.js",
            std::borrow::Cow::Borrowed(b"x"),
            &etag,
            Some(&other),
        );
        assert_eq!(stale.status(), StatusCode::OK);

        // End to end, against whichever non-index asset is embedded.
        let s = build_synthetic();
        let port = spawn_dashboard(s.state).await;
        let host = format!("127.0.0.1:{port}");
        if let Some(asset) = ariadne::dashboard::assets::embedded_paths()
            .into_iter()
            .find(|p| p != "index.html")
        {
            let first = raw_get(port, &format!("/{asset}"), &host, &[]).await;
            let tag = first.header("etag").unwrap().to_string();
            let second = raw_get(
                port,
                &format!("/{asset}"),
                &host,
                &[("If-None-Match", &tag)],
            )
            .await;
            assert_eq!(second.status, 304);
            assert!(second.body.is_empty());
            assert_eq!(second.header("etag"), Some(tag.as_str()));
            assert_security_headers(&second);
        }
    }
}
