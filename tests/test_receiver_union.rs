//! A call on a union-typed receiver is stored as one row per definition it
//! may run: the call site's own row, and a row for each further definition
//! that names it in `site_id`.

use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::{query, Database};
use ariadne::graph::blast_radius::{analyze_blast_radius, annotate_with_evidence};
use ariadne::pipeline::{call_resolution, run_full_pipeline};

const SHAPES: &str = "export class Circle { area(): number { return 1 } }\n\
                      export class Square { area(): number { return 2 } }\n\
                      export function run(s: Circle | Square): number {\n\
                      \x20 return s.area()\n\
                      }\n\
                      run(new Circle())\n";

fn indexed() -> (Database, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/shapes.ts"), SHAPES).unwrap();
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    (db, dir)
}

/// `(id, callee, resolution, candidates, site_id)` of each row of the call
/// on line 4.
fn union_rows(db: &Database) -> Vec<(i64, String, String, String, Option<i64>)> {
    db.conn()
        .prepare(
            "SELECT c.id, s.qualified_name, c.resolution, c.candidates, c.site_id
             FROM calls c JOIN symbols s ON s.id = c.callee_symbol_id
             WHERE c.line = 4 AND c.callee_name = 's.area'
             ORDER BY c.id",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn symbol_id(db: &Database, qualified_name: &str) -> i64 {
    db.conn()
        .query_row(
            "SELECT id FROM symbols WHERE qualified_name = ?1",
            [qualified_name],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn a_union_call_is_a_row_per_definition_tied_to_its_site() {
    let (db, _dir) = indexed();
    let rows = union_rows(&db);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let (site, ref first, ref label, ref candidates, site_of_first) = rows[0];
    assert_eq!(first, "Circle.area");
    assert_eq!(label, "receiver_union");
    assert_eq!(site_of_first, None, "the call site's own row");
    let (_, ref second, ref label, ref also, site_of_second) = rows[1];
    assert_eq!(second, "Square.area");
    assert_eq!(label, "receiver_union");
    assert_eq!(site_of_second, Some(site), "a further row names its site");
    // Each row lists every definition the call may run.
    let listed: Vec<i64> = serde_json::from_str(candidates).unwrap();
    assert_eq!(
        listed,
        [symbol_id(&db, "Circle.area"), symbol_id(&db, "Square.area")]
    );
    assert_eq!(also, candidates);
}

#[test]
fn resolving_again_keeps_one_row_per_definition() {
    let (db, _dir) = indexed();
    let before = union_rows(&db);
    call_resolution::resolve_calls(&db).unwrap();
    call_resolution::resolve_calls(&db).unwrap();
    let after = union_rows(&db);
    assert_eq!(after.len(), 2, "{after:?}");
    assert_eq!(after[0], before[0], "the call site's row is the same row");
}

#[test]
fn a_union_call_counts_once_as_a_call() {
    let (db, _dir) = indexed();
    let rows: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM calls", [], |row| row.get(0))
        .unwrap();
    let sites = query::count_calls(&db).unwrap() as i64;
    assert_eq!(rows, sites + 1, "one further row, not a further call");
    let rate = query::resolution_rate(&db).unwrap();
    assert!(rate > 0.0 && rate <= 1.0, "{rate}");
}

#[test]
fn each_member_has_the_union_call_as_a_possible_dependent() {
    let (db, _dir) = indexed();
    let graph = query::build_call_graph(&db, None).unwrap();
    for method in ["Circle.area", "Square.area"] {
        let target = symbol_id(&db, method);
        let mut result = analyze_blast_radius(&graph, target as u64, Some(3), false);
        annotate_with_evidence(&db, target, &mut result).unwrap();
        let run = result
            .direct_dependents
            .iter()
            .find(|d| d.name == "run")
            .unwrap_or_else(|| panic!("`run` calls {method}: {result:#?}"));
        assert_eq!(run.resolution.as_deref(), Some("receiver_union"));
        assert_eq!(run.certainty, "may", "the value may be the other type");
        // Not dead: a call may run it.
        let dead: bool = db
            .conn()
            .query_row(
                "SELECT is_dead FROM symbols WHERE id = ?1",
                [target],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!dead, "{method} is called through the union");
    }
}
