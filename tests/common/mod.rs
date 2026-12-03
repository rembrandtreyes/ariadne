//! Shared helpers for call-resolution tests: index a small repository
//! written to a temp dir and look at what each call site was linked to.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

/// One call site after resolution.
#[derive(Debug, Clone)]
pub struct Call {
    pub file: String,
    pub line: u32,
    pub name: String,
    pub caller: String,
    /// `path:qualified_name` of the linked definition.
    pub target: Option<String>,
    /// First line of the linked definition, which tells overloads apart.
    pub target_line: Option<u32>,
    pub resolution: String,
    /// Every definition the call is linked to, `target` first: more than
    /// one for a call on a union (`receiver_union`).
    pub targets: Vec<String>,
}

pub fn index(files: &[(&str, &str)]) -> Vec<Call> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    calls_of(dir.path())
}

pub fn calls_of(root: &Path) -> Vec<Call> {
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, root, &RepoConfig::default()).expect("pipeline");
    // A call linked to several definitions is one row per definition; the
    // further rows name the call site's row in `site_id`.
    let mut further: std::collections::HashMap<i64, Vec<String>> = Default::default();
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT c.site_id, tf.path || ':' || target.qualified_name
             FROM calls c
             JOIN symbols target ON target.id = c.callee_symbol_id
             JOIN files tf ON tf.id = target.file_id
             WHERE c.site_id IS NOT NULL
             ORDER BY c.id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap();
    for row in rows {
        let (site, target) = row.unwrap();
        further.entry(site).or_default().push(target);
    }
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT f.path, c.line, c.callee_name, caller.qualified_name,
                    tf.path, target.qualified_name, c.resolution, target.line_start, c.id
             FROM calls c
             JOIN files f ON f.id = c.file_id
             JOIN symbols caller ON caller.id = c.caller_symbol_id
             LEFT JOIN symbols target ON target.id = c.callee_symbol_id
             LEFT JOIN files tf ON tf.id = target.file_id
             WHERE c.site_id IS NULL
             ORDER BY f.path, c.line, c.id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            let target_path: Option<String> = row.get(4)?;
            let target_name: Option<String> = row.get(5)?;
            let target = target_path
                .zip(target_name)
                .map(|(p, n)| format!("{p}:{n}"));
            let site: i64 = row.get(8)?;
            let targets = target
                .iter()
                .cloned()
                .chain(further.get(&site).into_iter().flatten().cloned())
                .collect();
            Ok(Call {
                file: row.get(0)?,
                line: row.get(1)?,
                name: row.get(2)?,
                caller: row.get(3)?,
                target,
                resolution: row.get(6)?,
                target_line: row.get(7)?,
                targets,
            })
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// The single call to `name` on `line` of `file`.
pub fn call<'a>(calls: &'a [Call], file: &str, line: u32, name: &str) -> &'a Call {
    let found: Vec<&Call> = calls
        .iter()
        .filter(|c| c.file == file && c.line == line && c.name == name)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one call to `{name}` at {file}:{line}, found {found:?}\nall calls: {calls:#?}"
    );
    found[0]
}

pub fn assert_target(calls: &[Call], file: &str, line: u32, name: &str, target: &str) {
    let c = call(calls, file, line, name);
    assert_eq!(
        c.target.as_deref(),
        Some(target),
        "{file}:{line} `{name}` should link to {target}; got {c:?}"
    );
}

pub fn assert_unlinked(calls: &[Call], file: &str, line: u32, name: &str, resolution: &str) {
    let c = call(calls, file, line, name);
    assert_eq!(
        c.target, None,
        "{file}:{line} `{name}` must not be linked; got {c:?}"
    );
    assert_eq!(
        c.resolution, resolution,
        "{file}:{line} `{name}` should be labelled `{resolution}`; got {c:?}"
    );
}
