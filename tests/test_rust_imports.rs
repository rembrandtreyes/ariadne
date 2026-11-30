//! Rust `use` items: which definition each imported name reaches.
//!
//! The imports table says what a file brings in by name. `ariadne check`
//! reads it to tell a `use` left naming a removed function, so a `use` that
//! reaches its definition has to say so, in a workspace as in one crate.

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

/// (importing file, imported name, line, file of what it reaches).
fn imports(files: &[(&str, &str)]) -> Vec<(String, String, u32, Option<String>)> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().expect("parent")).expect("dir");
        std::fs::write(full, content).expect("write");
    }
    let db = Database::open(&dir.path().join(".ariadne.db")).expect("db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("index");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT f.path, i.imported_name, i.line, rf.path
             FROM imports i JOIN files f ON f.id = i.file_id
             LEFT JOIN symbols s ON s.id = i.resolved_symbol_id
             LEFT JOIN files rf ON rf.id = s.file_id
             ORDER BY f.path, i.line, i.imported_name",
        )
        .expect("query");
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("rows");
    rows.map(Result::unwrap).collect()
}

fn reached<'a>(
    rows: &'a [(String, String, u32, Option<String>)],
    file: &str,
    name: &str,
) -> &'a (String, String, u32, Option<String>) {
    rows.iter()
        .find(|(f, n, _, _)| f == file && n == name)
        .unwrap_or_else(|| panic!("no import of `{name}` in {file}: {rows:?}"))
}

/// In a workspace `crate::` is the root of the crate the file is in, not
/// the repository's `src/`: two crates each have a `util::read_json`.
#[test]
fn crate_paths_reach_the_importing_files_own_crate() {
    let rows = imports(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        (
            "crates/context/Cargo.toml",
            "[package]\nname = \"context\"\nversion = \"0.1.0\"\n",
        ),
        ("crates/context/src/lib.rs", "mod util;\nmod context;\n"),
        (
            "crates/context/src/util.rs",
            "pub fn read_json() -> u32 {\n    1\n}\n",
        ),
        (
            "crates/context/src/context.rs",
            "use crate::util::read_json;\n\npub fn load() -> u32 {\n    read_json()\n}\n",
        ),
        (
            "crates/detect/Cargo.toml",
            "[package]\nname = \"detect\"\nversion = \"0.1.0\"\n",
        ),
        ("crates/detect/src/lib.rs", "mod util;\nmod scan;\n"),
        (
            "crates/detect/src/util.rs",
            "pub fn read_json() -> u32 {\n    2\n}\n",
        ),
        (
            "crates/detect/src/scan.rs",
            "use crate::util::read_json;\n\npub fn scan() -> u32 {\n    read_json()\n}\n",
        ),
    ]);
    let context = reached(&rows, "crates/context/src/context.rs", "read_json");
    assert_eq!(context.3.as_deref(), Some("crates/context/src/util.rs"));
    let detect = reached(&rows, "crates/detect/src/scan.rs", "read_json");
    assert_eq!(detect.3.as_deref(), Some("crates/detect/src/util.rs"));
}

/// Each name of a `use` list is recorded on the line it is written on.
#[test]
fn each_name_of_a_use_list_is_on_its_own_line() {
    let rows = imports(&[
        ("src/lib.rs", "mod util;\nmod context;\n"),
        (
            "src/util.rs",
            "pub fn exists() -> bool {\n    true\n}\n\npub fn read_json() -> u32 {\n    1\n}\n",
        ),
        (
            "src/context.rs",
            "use crate::util::{\n    exists,\n    read_json,\n};\n\npub fn load() -> u32 {\n    if exists() {\n        read_json()\n    } else {\n        0\n    }\n}\n",
        ),
    ]);
    assert_eq!(reached(&rows, "src/context.rs", "exists").2, 2);
    let read_json = reached(&rows, "src/context.rs", "read_json");
    assert_eq!(read_json.2, 3);
    assert_eq!(read_json.3.as_deref(), Some("src/util.rs"));
}
