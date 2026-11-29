//! Freshness: the index against a working tree that moved after indexing.
//!
//! An answer that mentions a file changed since it was indexed says so, and
//! reconciling brings the index back to what is on disk.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::mcp::tools::AriadneService;
use ariadne::mcp::{AriadneServer, ToolProfile};
use ariadne::pipeline::run_full_pipeline;
use rmcp::model::{CallToolRequestParams, ContentBlock};
use serde_json::{json, Value};

const LIB: &str = "def target():\n    return 1\n";
const APP: &str = "from lib import target\n\n\ndef caller():\n    return target()\n";
const GONE: &str = "from lib import target\n\n\ndef old_caller():\n    return target()\n";

/// A server over an index of a three-file repository.
fn indexed() -> (AriadneServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in [("lib.py", LIB), ("app.py", APP), ("gone.py", GONE)] {
        fs::write(dir.path().join(path), content).unwrap();
    }
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let service = AriadneService::with_root(db, dir.path());
    (AriadneServer::new(service, ToolProfile::Default), dir)
}

/// Write a file and give it a modification time the index has not seen. An
/// edit made within the clock's resolution of the index run would otherwise
/// look unchanged, and the test would depend on how fast it ran.
fn edit(root: &Path, path: &str, content: &str) {
    let full = root.join(path);
    fs::write(&full, content).unwrap();
    let later = SystemTime::now() + Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&full)
        .unwrap()
        .set_modified(later)
        .unwrap();
}

fn call(server: &AriadneServer, tool: &str, arguments: Value) -> Value {
    let mut request = CallToolRequestParams::new(tool.to_string());
    request.arguments = arguments.as_object().cloned();
    let result = server.call(&request);
    assert!(result.is_error != Some(true), "`{tool}` failed");
    match result.content.first() {
        Some(ContentBlock::Text(text)) => serde_json::from_str(&text.text).expect("JSON answer"),
        other => panic!("expected text content, got {other:?}"),
    }
}

fn caller_names(reply: &Value) -> Vec<String> {
    let mut names: Vec<String> = reply["callers"]
        .as_array()
        .expect("callers")
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

fn stale_files(reply: &Value) -> Vec<String> {
    reply["stale"]["files"]
        .as_array()
        .map(|files| {
            files
                .iter()
                .map(|f| f.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn an_answer_on_an_unchanged_tree_carries_no_staleness_note() {
    let (server, _dir) = indexed();
    let reply = call(&server, "impact", json!({"symbol": "target"}));
    assert_eq!(caller_names(&reply), ["caller", "old_caller"]);
    assert!(reply.get("stale").is_none(), "{reply}");
}

#[test]
fn an_answer_names_the_files_it_mentions_that_changed_after_indexing() {
    let (server, dir) = indexed();
    edit(
        dir.path(),
        "app.py",
        "from lib import target\n\n\ndef caller():\n    return target()\n\n\ndef second():\n    return target()\n",
    );

    // The index still holds the old `app.py`: the answer says which file to
    // distrust instead of passing the old callers off as current.
    let reply = call(&server, "impact", json!({"symbol": "target"}));
    assert_eq!(caller_names(&reply), ["caller", "old_caller"]);
    assert_eq!(stale_files(&reply), ["app.py"], "{reply}");
    assert!(reply["stale"]["note"].as_str().is_some(), "{reply}");

    // An answer that does not touch the changed file is not flagged.
    let reply = call(&server, "explore", json!({"query": "lib.py"}));
    assert!(reply.get("stale").is_none(), "{reply}");
}

#[test]
fn an_answer_flags_a_file_that_was_deleted_after_indexing() {
    let (server, dir) = indexed();
    fs::remove_file(dir.path().join("gone.py")).unwrap();

    let reply = call(&server, "impact", json!({"symbol": "target"}));
    assert_eq!(stale_files(&reply), ["gone.py"], "{reply}");
}

#[test]
fn reconciling_brings_the_index_up_to_the_working_tree() {
    let (server, dir) = indexed();
    edit(
        dir.path(),
        "app.py",
        "from lib import target\n\n\ndef caller():\n    return target()\n\n\ndef second():\n    return target()\n",
    );
    edit(
        dir.path(),
        "new.py",
        "from lib import target\n\n\ndef third():\n    return target()\n",
    );
    // The callee's own file moves too: callers in files that did not change
    // must find it again.
    edit(
        dir.path(),
        "lib.py",
        "# moved down\n\n\ndef target():\n    return 1\n",
    );
    fs::remove_file(dir.path().join("gone.py")).unwrap();

    let done = server.reconcile().expect("reconcile");
    assert_eq!(
        (done.changed, done.added, done.deleted),
        (2, 1, 1),
        "two files edited, one new, one gone"
    );

    let reply = call(&server, "impact", json!({"symbol": "target"}));
    assert_eq!(reply["target"]["line"], 4, "{reply}");
    assert_eq!(caller_names(&reply), ["caller", "second", "third"]);
    assert!(reply.get("stale").is_none(), "{reply}");

    // Nothing left to do the second time.
    let again = server.reconcile().expect("reconcile");
    assert_eq!((again.changed, again.added, again.deleted), (0, 0, 0));
}

#[test]
fn reconciling_an_unchanged_tree_changes_nothing() {
    let (server, _dir) = indexed();
    let before = call(&server, "impact", json!({"symbol": "target"}));
    let done = server.reconcile().expect("reconcile");
    assert_eq!((done.changed, done.added, done.deleted), (0, 0, 0));
    assert_eq!(call(&server, "impact", json!({"symbol": "target"})), before);
}
