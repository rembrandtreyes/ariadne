//! `ariadne hook pre-edit`: what an agent is told before it edits a file.
//!
//! The hook gets the edit as JSON, the way Claude Code hands it to a
//! PreToolUse hook, and answers with the callers of the functions the edit
//! touches, or with nothing.

use std::fs;
use std::path::Path;

use ariadne::commands::hook::{self, PRE_EDIT_BUDGET};
use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;
use serde_json::{json, Value};

const LIB: &str = "def helper():\n    return 1\n\n\ndef lonely():\n    return 2\n";
const APP: &str = "from lib import helper\n\n\ndef run():\n    return helper()\n";
const TESTS: &str = "from lib import helper\n\n\ndef test_helper():\n    assert helper() == 1\n";

/// A repository on disk with an index beside it, as `ariadne install`
/// leaves one.
fn indexed(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    let db = Database::open(&dir.path().join(".ariadne.db")).expect("db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    dir
}

fn edit(root: &Path, file: &str, old: &str, new: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "cwd": root,
        "tool_input": {
            "file_path": root.join(file),
            "old_string": old,
            "new_string": new,
        },
    })
}

fn context(root: &Path, input: &Value) -> Option<String> {
    hook::pre_edit(root, &input.to_string())
}

#[test]
fn an_edit_to_a_called_function_names_its_callers() {
    let dir = indexed(&[
        ("lib.py", LIB),
        ("app.py", APP),
        ("tests/test_lib.py", TESTS),
    ]);
    let input = edit(dir.path(), "lib.py", "def helper():", "def helper(scale):");
    let text = context(dir.path(), &input).expect("something to say");

    assert!(text.contains("`helper`"), "{text}");
    assert!(
        text.contains("run (app.py:5)"),
        "the caller and where it calls: {text}"
    );
    assert!(text.contains("test_helper (tests/test_lib.py:5)"), "{text}");
    assert!(
        text.contains("test"),
        "tests among the callers are marked: {text}"
    );
    assert!(
        !text.contains("lonely"),
        "a function the edit does not touch: {text}"
    );
}

#[test]
fn an_edit_that_touches_nothing_called_says_nothing() {
    let dir = indexed(&[("lib.py", LIB), ("app.py", APP)]);
    // `lonely` has no callers.
    let input = edit(dir.path(), "lib.py", "    return 2", "    return 3");
    assert_eq!(context(dir.path(), &input), None);
    // The top of `app.py` is no function at all.
    let input = edit(
        dir.path(),
        "app.py",
        "from lib import helper",
        "from lib import helper as h",
    );
    assert_eq!(context(dir.path(), &input), None);
}

#[test]
fn the_hook_says_nothing_when_it_knows_nothing() {
    let dir = indexed(&[("lib.py", LIB), ("app.py", APP)]);
    // A file the index does not hold.
    fs::write(dir.path().join("notes.txt"), "helper\n").unwrap();
    let input = edit(dir.path(), "notes.txt", "helper", "helper!");
    assert_eq!(context(dir.path(), &input), None);
    // Input that is not what a hook sends.
    assert_eq!(hook::pre_edit(dir.path(), "not json"), None);
    assert_eq!(hook::pre_edit(dir.path(), "{}"), None);
    // A repository that was never indexed: a hook does not build an index.
    let bare = tempfile::tempdir().unwrap();
    fs::write(bare.path().join("lib.py"), LIB).unwrap();
    let input = edit(bare.path(), "lib.py", "def helper():", "def helper(x):");
    assert_eq!(context(bare.path(), &input), None);
    assert!(!bare.path().join(".ariadne.db").exists());
}

#[test]
fn a_whole_file_rewrite_names_what_the_file_is_called_for() {
    let dir = indexed(&[("lib.py", LIB), ("app.py", APP)]);
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": {"file_path": dir.path().join("lib.py"), "content": "def other():\n    return 0\n"},
    });
    let text = context(dir.path(), &input).expect("something to say");
    assert!(text.contains("`helper`"), "{text}");
    assert!(text.contains("run (app.py:5)"), "{text}");
    assert!(!text.contains("lonely"), "nothing calls it: {text}");
}

#[test]
fn the_context_stays_inside_its_budget_however_many_callers_there_are() {
    let mut files = vec![("lib.py".to_string(), LIB.to_string())];
    for i in 0..80 {
        files.push((
            format!("users/caller_{i:02}.py"),
            format!("from lib import helper\n\n\ndef a_rather_long_function_name_{i:02}():\n    return helper()\n"),
        ));
    }
    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let dir = indexed(&borrowed);
    let input = edit(dir.path(), "lib.py", "def helper():", "def helper(scale):");
    let text = context(dir.path(), &input).expect("something to say");

    assert!(
        text.chars().count() <= PRE_EDIT_BUDGET,
        "{} characters",
        text.chars().count()
    );
    assert!(
        text.contains("80 functions"),
        "the count is whole even when the list is cut: {text}"
    );
    assert!(text.contains("more"), "and the cut is stated: {text}");
}

#[test]
fn what_the_hook_prints_is_what_the_agent_expects() {
    let dir = indexed(&[("lib.py", LIB), ("app.py", APP)]);
    let input = edit(dir.path(), "lib.py", "def helper():", "def helper(scale):");
    let printed = hook::pre_edit_output(dir.path(), &input.to_string()).expect("output");
    let parsed: Value = serde_json::from_str(&printed).expect("JSON");
    assert_eq!(parsed["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    let text = parsed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("context");
    assert!(text.contains("run (app.py:5)"), "{text}");
    // The hook informs; it does not decide whether the edit may happen.
    assert!(parsed["hookSpecificOutput"]
        .get("permissionDecision")
        .is_none());
}
