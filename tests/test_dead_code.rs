use ariadne::config::RepoConfig;
use ariadne::db::query::{count_dead, get_dead_symbols};
use ariadne::db::Database;
use ariadne::pipeline::dead_code::detect_dead_code;
use ariadne::pipeline::run_full_pipeline;
use std::path::Path;

/// Running detect_dead_code on a fresh in-memory database should succeed
/// and report zero dead symbols since there are no symbols at all.
#[test]
fn test_dead_code_empty_db_succeeds() {
    let db = Database::open_in_memory().unwrap();
    let config = RepoConfig::default();
    let result = detect_dead_code(&db, &config);
    assert!(
        result.is_ok(),
        "detect_dead_code should succeed on empty DB"
    );
    let dead_count = count_dead(&db).unwrap();
    assert_eq!(dead_count, 0, "empty DB should have zero dead symbols");
}

/// After indexing python_repo, dead code detection should identify at least
/// one unreachable function. All symbols returned by get_dead_symbols must
/// have is_dead set to true.
#[test]
fn test_dead_code_detects_unreachable_function() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/python_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let dead_symbols = get_dead_symbols(&db).unwrap();
    assert!(
        !dead_symbols.is_empty(),
        "expected at least one dead symbol in python_repo"
    );
    for sym in &dead_symbols {
        assert!(
            sym.is_dead,
            "symbol '{}' returned by get_dead_symbols should have is_dead=true",
            sym.name
        );
    }
}

/// A function that is only ever passed along, never called by name, is
/// used: `.map(double)` runs it.
#[test]
fn a_function_passed_as_a_value_is_not_dead() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/lib.rs"),
        "fn double(x: u32) -> u32 {\n    x * 2\n}\n\nfn never_used() -> u32 {\n    0\n}\n\npub fn run(items: Vec<u32>) -> Vec<u32> {\n    items.into_iter().map(double).collect()\n}\n",
    )
    .unwrap();
    let db = Database::open(&dir.path().join("test.db")).unwrap();
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).unwrap();
    let dead: Vec<String> = get_dead_symbols(&db)
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(!dead.contains(&"double".to_string()), "{dead:?}");
    assert!(dead.contains(&"never_used".to_string()), "{dead:?}");
}

/// Entry points (main, run, etc.) must never be marked as dead code.
/// Verifies the invariant: no symbol can be both dead and an entry point.
#[test]
fn test_dead_code_entry_points_not_dead() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/python_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM symbols WHERE is_dead = 1 AND is_entry_point = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        count, 0,
        "no entry point should be marked as dead, found {}",
        count
    );
}

/// Test functions must never be marked as dead code, even if they are
/// not called by any other symbol.
#[test]
fn test_dead_code_tests_not_dead() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/rust_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM symbols WHERE is_dead = 1 AND is_test = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        count, 0,
        "no test symbol should be marked as dead, found {}",
        count
    );
}

/// Exported symbols must never be marked as dead code since they may
/// be consumed by external callers we cannot see.
#[test]
fn test_dead_code_exported_not_dead() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/rust_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM symbols WHERE is_dead = 1 AND is_exported = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        count, 0,
        "no exported symbol should be marked as dead, found {}",
        count
    );
}

/// Custom entry points from config must be respected by dead code detection.
/// A symbol named in entry_points should never be marked dead.
#[test]
fn test_dead_code_custom_entry_points_respected() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let fixture = Path::new("tests/fixtures/python_repo");

    // First run with default config to find dead symbols
    let default_config = RepoConfig::default();
    run_full_pipeline(&db, fixture, &default_config).unwrap();

    let dead_before = get_dead_symbols(&db).unwrap();
    if dead_before.is_empty() {
        // If no dead symbols, we can't test the entry_points override
        return;
    }

    // Pick the first dead symbol and mark it as a custom entry point
    let target_name = dead_before[0].name.clone();

    let custom_config = RepoConfig {
        entry_points: Some(vec![target_name.clone()]),
        ..Default::default()
    };

    // Re-run pipeline with custom entry points
    run_full_pipeline(&db, fixture, &custom_config).unwrap();

    let dead_after = get_dead_symbols(&db).unwrap();
    let still_dead: Vec<_> = dead_after
        .iter()
        .filter(|s| s.name == target_name)
        .collect();
    assert!(
        still_dead.is_empty(),
        "symbol '{}' was listed in entry_points but is still marked dead",
        target_name
    );
}

/// Default behavior should be preserved when no entry_points are configured.
/// This ensures the entry_points feature is purely additive.
#[test]
fn test_dead_code_default_behavior_preserved() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let fixture = Path::new("tests/fixtures/python_repo");

    // Run with default config (entry_points = None)
    let config = RepoConfig::default();
    run_full_pipeline(&db, fixture, &config).unwrap();
    let dead_default = count_dead(&db).unwrap();

    // Run again with explicitly empty entry_points
    let config_empty = RepoConfig {
        entry_points: Some(vec![]),
        ..Default::default()
    };
    run_full_pipeline(&db, fixture, &config_empty).unwrap();
    let dead_empty = count_dead(&db).unwrap();

    assert_eq!(
        dead_default, dead_empty,
        "empty entry_points should produce same results as None"
    );
}

/// Synthetic <module> symbols must be entry points and never marked dead after
/// a full pipeline run. If they were dead, all module-level call edges would
/// become unreachable in the dead code BFS.
#[test]
fn test_module_symbol_is_entry_point_not_dead() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = Database::open(&db_path).unwrap();
    let config = RepoConfig::default();
    let fixture = Path::new("tests/fixtures/js_ts_repo");

    run_full_pipeline(&db, fixture, &config).unwrap();

    let module_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM symbols WHERE name = '<module>'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        module_count > 0,
        "full pipeline on js_ts_repo should produce at least one <module> symbol"
    );

    // Every <module> symbol must be an entry point and not dead
    let bad_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM symbols WHERE name = '<module>' AND (is_dead = 1 OR is_entry_point = 0)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        bad_count, 0,
        "<module> symbols must all be entry points (is_entry_point=1) and not dead (is_dead=0)"
    );
}

/// The phase's rules, pinned on a hand-built graph: methods of a class in
/// the index are entry points (matched by qualified-name prefix, ASCII
/// case-insensitively), reachability follows linked calls transitively, and
/// only unreachable functions and methods are marked dead.
#[test]
fn test_dead_code_rules_on_a_hand_built_graph() {
    let db = Database::open_in_memory().unwrap();
    let conn = db.conn();
    conn.execute_batch(
        "INSERT INTO services (id, name, repo_path) VALUES (1, 'svc', '/r');
         INSERT INTO files (id, service_id, path, absolute_path, language, last_modified, last_indexed)
         VALUES (1, 1, 'a.py', '/r/a.py', 'python', 0, 0);",
    )
    .unwrap();
    // (id, name, qualified_name, kind, is_exported, is_test)
    let symbols: &[(i64, &str, &str, &str, bool, bool)] = &[
        (1, "Shape", "Shape", "class", false, false),
        (2, "area", "Shape.area", "method", false, false),
        (3, "Inner", "Shape.Inner", "class", false, false),
        (4, "go", "Shape.Inner.go", "method", false, false),
        (5, "scale", "shape.scale", "method", false, false),
        (6, "orphan", "Ghost.orphan", "method", false, false),
        (7, "main", "main", "function", false, false),
        (8, "used", "used", "function", false, false),
        (9, "deeper", "deeper", "function", false, false),
        (10, "unused", "unused", "function", false, false),
        (11, "public_api", "public_api", "function", true, false),
        (12, "test_it", "test_it", "function", false, true),
        (
            13,
            "only_from_dead",
            "only_from_dead",
            "function",
            false,
            false,
        ),
        (14, "Config", "Config", "struct", false, false),
    ];
    for (id, name, qualified, kind, exported, test) in symbols {
        conn.execute(
            "INSERT INTO symbols (id, file_id, name, qualified_name, kind, line_start, line_end,
                                  is_exported, is_test)
             VALUES (?1, 1, ?2, ?3, ?4, ?1, ?1, ?5, ?6)",
            rusqlite::params![id, name, qualified, kind, exported, test],
        )
        .unwrap();
    }
    // main -> used -> deeper; unused -> only_from_dead; an unlinked call.
    for (caller, callee) in [(7, Some(8)), (8, Some(9)), (10, Some(13)), (7, None)] {
        conn.execute(
            "INSERT INTO calls (caller_symbol_id, callee_symbol_id, callee_name, file_id, line)
             VALUES (?1, ?2, 'x', 1, 1)",
            rusqlite::params![caller, callee],
        )
        .unwrap();
    }

    detect_dead_code(&db, &RepoConfig::default()).unwrap();

    let flag = |column: &str| -> Vec<i64> {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT id FROM symbols WHERE {column} = 1 ORDER BY id"
            ))
            .unwrap();
        let ids = stmt.query_map([], |row| row.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    };
    // Methods under a known class, at any nesting and in any letter case,
    // plus `main`. `Ghost.orphan` has no class in the index.
    assert_eq!(flag("is_entry_point"), vec![2, 4, 5, 7]);
    // `orphan`, `unused`, and what only `unused` reaches. A struct is never
    // marked, whatever calls it.
    assert_eq!(flag("is_dead"), vec![6, 10, 13]);
}
