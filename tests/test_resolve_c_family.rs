//! C and C++ call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a small repository written to a temp dir and checks
//! which definition each call site was linked to, or that it was left
//! unlinked with the label that says why. A target is given as
//! `path:line`, the line its definition starts on, because a prototype and
//! the definition it declares share a name.

use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

#[derive(Debug, Clone)]
struct Site {
    file: String,
    line: u32,
    name: String,
    caller: String,
    /// `path:line` of the linked definition.
    target: Option<String>,
    resolution: String,
    candidate_count: i64,
}

fn index(files: &[(&str, &str)]) -> Vec<Site> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("create dir");
        fs::write(full, content).expect("write");
    }
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT f.path, c.line, c.callee_name, caller.qualified_name,
                    tf.path, target.line_start, c.resolution, c.candidate_count
             FROM calls c
             JOIN files f ON f.id = c.file_id
             JOIN symbols caller ON caller.id = c.caller_symbol_id
             LEFT JOIN symbols target ON target.id = c.callee_symbol_id
             LEFT JOIN files tf ON tf.id = target.file_id
             ORDER BY f.path, c.line, c.id",
        )
        .expect("query");
    let rows = stmt
        .query_map([], |row| {
            let path: Option<String> = row.get(4)?;
            let line: Option<u32> = row.get(5)?;
            Ok(Site {
                file: row.get(0)?,
                line: row.get(1)?,
                name: row.get(2)?,
                caller: row.get(3)?,
                target: path.zip(line).map(|(p, l)| format!("{p}:{l}")),
                resolution: row.get(6)?,
                candidate_count: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
            })
        })
        .expect("rows");
    rows.map(|r| r.expect("row")).collect()
}

/// The single call of `name` on `line` of `file`.
fn site<'a>(sites: &'a [Site], file: &str, line: u32, name: &str) -> &'a Site {
    let found: Vec<&Site> = sites
        .iter()
        .filter(|s| s.file == file && s.line == line && s.name == name)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one call of `{name}` at {file}:{line}, found {found:?}\nall: {sites:#?}"
    );
    found[0]
}

#[track_caller]
fn assert_linked(sites: &[Site], file: &str, line: u32, name: &str, target: &str, label: &str) {
    let s = site(sites, file, line, name);
    assert_eq!(
        s.target.as_deref(),
        Some(target),
        "{file}:{line} `{name}` should link to {target}; got {s:?}"
    );
    assert_eq!(s.resolution, label, "{file}:{line} `{name}`: {s:?}");
    assert_eq!(s.candidate_count, 1, "a link has one candidate: {s:?}");
}

#[track_caller]
fn assert_unlinked(sites: &[Site], file: &str, line: u32, name: &str, label: &str) {
    let s = site(sites, file, line, name);
    assert_eq!(
        s.target, None,
        "{file}:{line} `{name}` must not be linked; got {s:?}"
    );
    assert_eq!(
        s.resolution, label,
        "{file}:{line} `{name}` should be labelled `{label}`; got {s:?}"
    );
}

// ---------------------------------------------------------------------------
// C
// ---------------------------------------------------------------------------

#[test]
fn c_static_function_is_visible_in_its_own_file_only() {
    let sites = index(&[
        (
            "a.c",
            "static int helper(void) { return 1; }\n\
             int a(void) { return helper(); }\n",
        ),
        (
            "b.c",
            "static int helper(void) { return 2; }\n\
             int b(void) { return helper(); }\n",
        ),
        // No `helper` is visible here: the two others are internal to
        // their files, so this one comes from a library.
        ("c.c", "int c(void) { return helper(); }\n"),
    ]);
    assert_linked(&sites, "a.c", 2, "helper", "a.c:1", "same_file");
    assert_linked(&sites, "b.c", 2, "helper", "b.c:1", "same_file");
    assert_unlinked(&sites, "c.c", 1, "helper", "external");
    assert_eq!(site(&sites, "a.c", 2, "helper").caller, "a");
}

#[test]
fn c_call_links_to_the_definition_not_the_prototype() {
    let sites = index(&[
        ("util.h", "int add(int a, int b);\nint only_declared(int a);\n"),
        (
            "util.c",
            "#include \"util.h\"\n\
             int add(int a, int b);\n\
             int twice(int a) { return add(a, a); }\n\
             int add(int a, int b) { return a + b; }\n",
        ),
        (
            "main.c",
            "#include \"util.h\"\n\
             int main(void) { return add(1, 2) + only_declared(3) + printf(\"x\"); }\n",
        ),
        // The one definition with external linkage, reached without a header.
        ("loose.c", "int loose(void) { return add(1, 2); }\n"),
    ]);
    assert_linked(&sites, "util.c", 3, "add", "util.c:4", "same_file");
    assert_linked(&sites, "main.c", 2, "add", "util.c:4", "import_guided");
    assert_linked(&sites, "loose.c", 1, "add", "util.c:4", "scope");
    // Declared in the repository, defined nowhere in it.
    assert_unlinked(&sites, "main.c", 2, "only_declared", "external");
    assert_unlinked(&sites, "main.c", 2, "printf", "external");
}

#[test]
fn c_includes_choose_between_several_definitions() {
    let sites = index(&[
        ("posix/io.h", "int io_open(const char *path);\n"),
        (
            "posix/io.c",
            "#include \"io.h\"\nint io_open(const char *path) { return 1; }\n",
        ),
        ("win/io.h", "int io_open(const char *path);\n"),
        (
            "win/io.c",
            "#include \"io.h\"\nint io_open(const char *path) { return 2; }\n",
        ),
        (
            "app/main.c",
            "#include \"../posix/io.h\"\nint run(void) { return io_open(\"x\"); }\n",
        ),
        // Nothing here says which of the two is meant.
        ("app/other.c", "int other(void) { return io_open(\"y\"); }\n"),
    ]);
    assert_linked(
        &sites,
        "app/main.c",
        2,
        "io_open",
        "posix/io.c:2",
        "import_guided",
    );
    let other = site(&sites, "app/other.c", 1, "io_open");
    assert_eq!(
        (other.target.as_deref(), other.resolution.as_str()),
        (None, "ambiguous")
    );
    assert_eq!(other.candidate_count, 2);
}

#[test]
fn c_static_function_in_a_header_is_visible_where_it_is_included() {
    let sites = index(&[
        (
            "inc/bits.h",
            "static inline int low(int x) { return x & 1; }\n",
        ),
        ("inc/all.h", "#include \"bits.h\"\n"),
        (
            "src/use.c",
            "#include \"all.h\"\nint use(int x) { return low(x); }\n",
        ),
        ("src/no.c", "int no(int x) { return low(x); }\n"),
    ]);
    assert_linked(&sites, "src/use.c", 2, "low", "inc/bits.h:1", "import_guided");
    assert_unlinked(&sites, "src/no.c", 1, "low", "external");
}

#[test]
fn c_conditional_definitions_are_ambiguous() {
    let sites = index(&[(
        "load.c",
        "#if defined(USE_DLOPEN)\n\
         static void *load(const char *path) { return dlopen(path, 0); }\n\
         #else\n\
         static void *load(const char *path) { return 0; }\n\
         #endif\n\
         void *open_library(const char *path) { return load(path); }\n",
    )]);
    let load = site(&sites, "load.c", 6, "load");
    assert_eq!(
        (load.target.as_deref(), load.resolution.as_str()),
        (None, "ambiguous")
    );
    assert_eq!(load.candidate_count, 2);
}

#[test]
fn c_calls_through_values_and_macros_are_labelled() {
    let sites = index(&[(
        "vm.c",
        "#define lock(L) ((void) 0)\n\
         typedef int (*handler)(int);\n\
         struct state { handler hook; };\n\
         static handler fallback;\n\
         int hook(int x) { return x; }\n\
         int run(struct state *s, handler h, int x) {\n\
         \x20   lock(s);\n\
         \x20   s->hook(x);\n\
         \x20   h(x);\n\
         \x20   return fallback(x);\n\
         }\n",
    )]);
    assert_unlinked(&sites, "vm.c", 7, "lock", "macro");
    // A member call in C goes through a function pointer; the function
    // `hook` of the same name is not what is called.
    assert_unlinked(&sites, "vm.c", 8, "hook", "local");
    assert_unlinked(&sites, "vm.c", 9, "h", "local");
    assert_unlinked(&sites, "vm.c", 10, "fallback", "local");
}
