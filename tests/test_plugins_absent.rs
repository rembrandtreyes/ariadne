//! A build without the plugin runtime meets a repository that has plugins
//! installed: it indexes what its own parsers read and leaves the rest.
#![cfg(not(feature = "plugins"))]

use std::fs;

use ariadne::db::Database;

#[test]
fn installed_plugins_are_left_alone_and_the_index_is_built() {
    let dir = tempfile::tempdir().expect("temp dir");
    let plugins = dir.path().join(".ariadne/plugins");
    fs::create_dir_all(&plugins).expect("plugin dir");
    fs::write(plugins.join("ariadne_lua.wasm"), b"\0asm\x01\0\0\0").expect("write");
    fs::write(dir.path().join("app.lua"), "function main()\nend\n").expect("write");
    fs::write(dir.path().join("tool.py"), "def run():\n    return 1\n").expect("write");

    let db = Database::open_in_memory().expect("db");
    ariadne::commands::index::build_index(&db, dir.path()).expect("index");
    let files: Vec<String> = {
        let conn = db.conn();
        let mut stmt = conn.prepare("SELECT path FROM files").expect("prepare");
        let found = stmt
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        found
    };
    assert_eq!(files, ["tool.py"]);
}
