//! A parser plugin is found, loaded and asked to read the files no
//! built-in parser reads. Needs the plugin runtime:
//!
//!     rustup target add wasm32-unknown-unknown
//!     cargo test --features plugins --test test_plugins
#![cfg(feature = "plugins")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use ariadne::db::Database;

/// The example plugin of `examples/ariadne-lua`, built once from source.
fn lua_plugin() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ariadne-lua");
        let output = Command::new(env!("CARGO"))
            .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
            .current_dir(&example)
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "the example plugin builds (is the wasm32-unknown-unknown target installed?):\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        example.join("target/wasm32-unknown-unknown/release/ariadne_lua.wasm")
    })
}

const APP: &str = "local util = require(\"lib.util\")

local function helper(x)
  return x + 1
end

function main()
  if helper(1) > 1 then
    print(\"big\")
  end
  return helper(2)
end
";

const UTIL: &str = "local M = {}

function M.double(x)
  return x * 2
end

return M
";

/// A repository with the plugin installed in it and two Lua files.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    let plugins = dir.path().join(".ariadne/plugins");
    fs::create_dir_all(&plugins).expect("plugin dir");
    fs::copy(lua_plugin(), plugins.join("ariadne_lua.wasm")).expect("install plugin");
    fs::create_dir_all(dir.path().join("lib")).expect("lib dir");
    fs::write(dir.path().join("app.lua"), APP).expect("write");
    fs::write(dir.path().join("lib/util.lua"), UTIL).expect("write");
    fs::write(dir.path().join("tool.py"), "def run():\n    return 1\n").expect("write");
    dir
}

fn rows<T: rusqlite::types::FromSql>(db: &Database, sql: &str) -> Vec<T> {
    let conn = db.conn();
    let mut stmt = conn.prepare(sql).expect("prepare");
    let found = stmt
        .query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<Vec<T>, _>>()
        .expect("rows");
    found
}

#[test]
fn a_plugin_reads_the_files_no_built_in_parser_does() {
    let dir = repository();
    let db = Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, dir.path()).expect("index");

    let files: Vec<String> = rows(
        &db,
        "SELECT path || ':' || language FROM files ORDER BY path",
    );
    assert_eq!(files, ["app.lua:lua", "lib/util.lua:lua", "tool.py:python"]);

    let functions: Vec<String> = rows(
        &db,
        "SELECT f.path || ':' || s.qualified_name || ':' || s.line_start || '-' || s.line_end
         FROM symbols s JOIN files f ON f.id = s.file_id
         WHERE f.language = 'lua' ORDER BY f.path, s.line_start",
    );
    assert_eq!(
        functions,
        [
            "app.lua:helper:3-5",
            "app.lua:main:7-12",
            "lib/util.lua:M.double:3-5"
        ]
    );

    // The calls the plugin reported are resolved like any others: `main`
    // calls `helper` twice, and `print` is nobody's.
    let calls: Vec<String> = rows(
        &db,
        "SELECT caller.name || ' -> ' || c.callee_name || ' @' || c.line || ' ' ||
                COALESCE(callee.name, '-')
         FROM calls c
         JOIN symbols caller ON caller.id = c.caller_symbol_id
         LEFT JOIN symbols callee ON callee.id = c.callee_symbol_id
         ORDER BY c.line, c.id",
    );
    assert_eq!(
        calls,
        [
            "main -> helper @8 helper",
            "main -> print @9 -",
            "main -> helper @11 helper",
        ]
    );
}

#[test]
fn a_plugin_file_that_changes_is_read_again() {
    let dir = repository();
    let db = Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, dir.path()).expect("index");

    let path = dir.path().join("lib/util.lua");
    fs::write(
        &path,
        UTIL.replace(
            "return M",
            "function M.triple(x)\n  return x * 3\nend\n\nreturn M",
        ),
    )
    .expect("write");
    ariadne::pipeline::incremental::reindex_files(&db, dir.path(), &[path.as_path()])
        .expect("re-index");

    let functions: Vec<String> = rows(
        &db,
        "SELECT s.qualified_name FROM symbols s JOIN files f ON f.id = s.file_id
         WHERE f.path = 'lib/util.lua' ORDER BY s.line_start",
    );
    assert_eq!(functions, ["M.double", "M.triple"]);
}

#[test]
fn a_file_that_is_no_plugin_is_left_out_and_the_index_is_built() {
    let dir = repository();
    fs::write(dir.path().join(".ariadne/plugins/broken.wasm"), b"not wasm").expect("write");
    let db = Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, dir.path()).expect("index");
    let lua: Vec<i64> = rows(&db, "SELECT COUNT(*) FROM files WHERE language = 'lua'");
    assert_eq!(lua, [2]);
}

#[test]
fn the_scaffold_of_plugin_init_builds_and_loads_as_it_is() {
    // Built after the example, into the same target directory, so the
    // bindings are compiled once.
    let target = lua_plugin()
        .ancestors()
        .nth(3)
        .expect("the example's target directory")
        .to_path_buf();
    let work = tempfile::tempdir().expect("temp dir");
    let scaffold = work.path().join("ariadne-mylang");
    ariadne::plugins::init_plugin("mylang", &scaffold).expect("scaffold");
    let output = Command::new(env!("CARGO"))
        .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
        .env("CARGO_TARGET_DIR", &target)
        .current_dir(&scaffold)
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "the scaffold builds:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let repo = tempfile::tempdir().expect("temp dir");
    let plugins = repo.path().join(".ariadne/plugins");
    fs::create_dir_all(&plugins).expect("plugin dir");
    fs::copy(
        target.join("wasm32-unknown-unknown/release/ariadne_mylang.wasm"),
        plugins.join("ariadne_mylang.wasm"),
    )
    .expect("install");
    fs::write(repo.path().join("main.mylang"), "anything\n").expect("write");

    let db = Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, repo.path()).expect("index");
    let files: Vec<String> = rows(&db, "SELECT path || ':' || language FROM files");
    assert_eq!(files, ["main.mylang:mylang"]);
}

#[test]
fn the_example_plugin_implements_the_interface_the_host_reads() {
    let host = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/plugins/wit/ariadne-plugin.wit"),
    )
    .expect("host wit");
    let example = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/ariadne-lua/wit/ariadne-plugin.wit"),
    )
    .expect("example wit");
    assert_eq!(
        host, example,
        "the example's copy of the interface is out of date"
    );
}
