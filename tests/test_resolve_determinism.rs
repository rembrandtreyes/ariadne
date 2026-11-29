//! Resolution is deterministic: indexing the same tree twice gives the same
//! links, labels, evidence and candidate lists, in the same order.

use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

const FILES: &[(&str, &str)] = &[
    (
        "src/lib.rs",
        "pub mod a;\npub mod b;\npub fn run() {\n    a::make().go();\n    b::make().go();\n    helper();\n}\nfn helper() {}\n",
    ),
    (
        "src/a.rs",
        "pub struct A;\nimpl A {\n    pub fn go(&self) {}\n}\npub fn make() -> A {\n    A\n}\n",
    ),
    (
        "src/b.rs",
        "pub struct B;\nimpl B {\n    pub fn go(&self) {}\n}\npub fn make() -> B {\n    B\n}\npub fn any(x: impl Sized) {\n    let _ = x;\n}\n",
    ),
    (
        "app/main.py",
        "from util import load\n\nclass One:\n    def go(self):\n        pass\n\nclass Two:\n    def go(self):\n        pass\n\ndef run(thing):\n    load()\n    thing.go()\n",
    ),
    ("app/util.py", "def load():\n    return 1\n"),
    (
        "web/app.ts",
        "import { open } from './io'\nexport class Box {\n  size(): number {\n    return 1\n  }\n}\nexport function run(x: any) {\n  open()\n  x.size()\n  new Box().size()\n}\n",
    ),
    ("web/io.ts", "export function open() {}\n"),
];

type Row = (
    String,
    u32,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
);

fn rows() -> Vec<Row> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in FILES {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT f.path, c.line, c.callee_name,
                    (SELECT tf.path || ':' || t.qualified_name FROM symbols t
                     JOIN files tf ON tf.id = t.file_id WHERE t.id = c.callee_symbol_id),
                    c.resolution, c.evidence, c.candidate_count,
                    (SELECT group_concat(tf.path || ':' || t.qualified_name, '|')
                     FROM json_each(c.candidates) j
                     JOIN symbols t ON t.id = j.value
                     JOIN files tf ON tf.id = t.file_id)
             FROM calls c JOIN files f ON f.id = c.file_id
             ORDER BY c.id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn indexing_twice_gives_identical_calls() {
    let first = rows();
    assert!(
        first.iter().any(|r| r.3.is_some()),
        "fixture should produce linked calls: {first:#?}"
    );
    assert!(
        first.iter().any(|r| r.4 == "ambiguous" || r.4 == "unknown"),
        "fixture should produce unlinked, labelled calls: {first:#?}"
    );
    for _ in 0..4 {
        assert_eq!(first, rows());
    }
}

#[test]
fn resolution_rate_counts_undecided_calls_as_unresolved() {
    // Every call gets a label, so "has a label" says nothing. The rate is
    // the share of call sites the resolver decided: linked, or known to be
    // outside the repository. `ambiguous` and `unknown` are undecided.
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(
        dir.path().join("app.py"),
        "def helper():\n    return 1\n\ndef run(thing):\n    helper()\n    len([])\n    thing.go()\n    missing()\n",
    )
    .unwrap();
    let db = Database::open_in_memory().expect("in-memory db");
    let stats = run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let labels: Vec<String> = db
        .conn()
        .prepare("SELECT resolution FROM calls ORDER BY line")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(labels, ["same_file", "builtin", "unknown", "unknown"]);
    assert!(
        (stats.resolution_rate - 0.5).abs() < 1e-9,
        "two of four calls are decided; got {}",
        stats.resolution_rate
    );
}
