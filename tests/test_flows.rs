//! Execution flows: from each entry point, the functions it reaches.
//!
//! A flow lists every function an entry point reaches through linked calls,
//! each once, at the depth of its shortest call chain, in breadth-first
//! order.

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

/// (entry point, [(function, depth)]) for every flow, in step order.
fn flows(files: &[(&str, &str)]) -> Vec<(String, Vec<(String, i64)>)> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().expect("parent")).expect("dir");
        std::fs::write(full, content).expect("write");
    }
    let db = Database::open(&dir.path().join(".ariadne.db")).expect("db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("index");
    let conn = db.conn();
    let mut flows_stmt = conn
        .prepare(
            "SELECT f.id, s.name FROM flows f JOIN symbols s ON s.id = f.entry_symbol_id
             ORDER BY s.name",
        )
        .expect("flows");
    let rows: Vec<(i64, String)> = flows_stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("rows")
        .map(Result::unwrap)
        .collect();
    let mut steps_stmt = conn
        .prepare(
            "SELECT s.name, fs.depth FROM flow_steps fs JOIN symbols s ON s.id = fs.symbol_id
             WHERE fs.flow_id = ?1 ORDER BY fs.step_order",
        )
        .expect("steps");
    rows.into_iter()
        .map(|(id, name)| {
            let steps = steps_stmt
                .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))
                .expect("steps")
                .map(Result::unwrap)
                .collect();
            (name, steps)
        })
        .collect()
}

#[test]
fn a_flow_lists_what_its_entry_point_reaches_once_each_at_its_shortest_depth() {
    let found = flows(&[(
        "src/main.rs",
        "fn main() {\n    load();\n    run();\n}\n\n\
         fn load() {\n    parse();\n}\n\n\
         fn run() {\n    parse();\n    step();\n}\n\n\
         fn parse() {\n    step();\n}\n\n\
         fn step() {\n    run();\n}\n\n\
         fn unused() {\n    parse();\n}\n",
    )]);
    let main = found
        .iter()
        .find(|(name, _)| name == "main")
        .unwrap_or_else(|| panic!("a flow from main: {found:?}"));
    let steps = &main.1;
    // Each reached function once, at the depth of its shortest chain.
    let depth = |name: &str| {
        let at: Vec<i64> = steps
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, d)| *d)
            .collect();
        assert_eq!(at.len(), 1, "`{name}` once in {steps:?}");
        at[0]
    };
    assert_eq!(depth("main"), 0);
    assert_eq!(depth("load"), 1);
    assert_eq!(depth("run"), 1);
    assert_eq!(depth("parse"), 2);
    assert_eq!(depth("step"), 2);
    // Not reached from main, so not in its flow.
    assert!(steps.iter().all(|(n, _)| n != "unused"), "{steps:?}");
    // Breadth first: depths never go down.
    assert!(steps.windows(2).all(|w| w[0].1 <= w[1].1), "{steps:?}");
    assert_eq!(steps.len(), 5, "{steps:?}");
}
