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
        (
            "util.h",
            "int add(int a, int b);\nint only_declared(int a);\n",
        ),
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
        // Neither a header nor a prototype says what `add` is here.
        ("loose.c", "int loose(void) { return add(1, 2); }\n"),
    ]);
    assert_linked(&sites, "util.c", 3, "add", "util.c:4", "same_file");
    assert_linked(&sites, "main.c", 2, "add", "util.c:4", "import_guided");
    assert_unlinked(&sites, "loose.c", 1, "add", "unknown");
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
        (
            "app/other.c",
            "int other(void) { return io_open(\"y\"); }\n",
        ),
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
    assert_linked(
        &sites,
        "src/use.c",
        2,
        "low",
        "inc/bits.h:1",
        "import_guided",
    );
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

#[test]
fn c_function_made_static_by_a_macro_is_internal() {
    // `local` expands to `static`: `helper` in a.c is not what b.c calls.
    let sites = index(&[
        ("defs.h", "#define local static\n#define ZEXPORT\n"),
        (
            "a.c",
            "#include \"defs.h\"\n\
             local int helper(int x) { return x; }\n\
             int ZEXPORT api(int x) { return helper(x); }\n",
        ),
        (
            "b.c",
            "#include \"defs.h\"\n\
             int ZEXPORT api(int x);\n\
             int other(int x) { return helper(x) + api(x); }\n",
        ),
    ]);
    assert_linked(&sites, "a.c", 3, "helper", "a.c:2", "same_file");
    assert_unlinked(&sites, "b.c", 3, "helper", "external");
    // `ZEXPORT` expands to nothing: `api` has external linkage.
    assert_linked(&sites, "b.c", 3, "api", "a.c:3", "import_guided");
}

// ---------------------------------------------------------------------------
// C++: names
// ---------------------------------------------------------------------------

#[test]
fn cpp_unqualified_call_is_looked_up_through_enclosing_namespaces() {
    let sites = index(&[
        (
            "util/coding.h",
            "namespace db {\n\
             void Encode(int v);\n\
             namespace detail { void Encode(int v, int w); }\n\
             }\n\
             void Encode(const char* s);\n",
        ),
        (
            "util/coding.cc",
            "#include \"util/coding.h\"\n\
             namespace db {\n\
             void Encode(int v) {}\n\
             namespace detail { void Encode(int v, int w) {} }\n\
             }\n\
             void Encode(const char* s) {}\n",
        ),
        (
            "db/write.cc",
            "#include \"util/coding.h\"\n\
             namespace db {\n\
             void Write() { Encode(1); }\n\
             namespace detail { void Inner() { Encode(1, 2); } }\n\
             }\n\
             void Outside() { Encode(\"x\"); db::Encode(2); db::detail::Encode(3, 4); ::Encode(\"y\"); }\n\
             namespace other { void Far() { Hidden(1); } }\n\
             namespace db { void Hidden(int v) {} }\n",
        ),
    ]);
    // The declaration is in the header; the link goes to the definition.
    assert_linked(
        &sites,
        "db/write.cc",
        3,
        "Encode",
        "util/coding.cc:3",
        "import_guided",
    );
    // The innermost namespace that declares the name hides the outer ones.
    assert_linked(
        &sites,
        "db/write.cc",
        4,
        "Encode",
        "util/coding.cc:4",
        "import_guided",
    );
    let outside: Vec<&Site> = sites
        .iter()
        .filter(|s| s.file == "db/write.cc" && s.line == 6)
        .collect();
    let targets: Vec<(&str, &str)> = outside
        .iter()
        .map(|s| (s.target.as_deref().unwrap_or("-"), s.resolution.as_str()))
        .collect();
    assert_eq!(
        targets,
        [
            ("util/coding.cc:6", "import_guided"),
            ("util/coding.cc:3", "qualified"),
            ("util/coding.cc:4", "qualified"),
            ("util/coding.cc:6", "qualified"),
        ]
    );
    // `db::Hidden` exists, but nothing brings `db` into scope in `other`:
    // only the types of the arguments could, and they are not read.
    assert_unlinked(&sites, "db/write.cc", 7, "Hidden", "unknown");
}

#[test]
fn cpp_using_brings_names_into_scope() {
    let sites = index(&[(
        "tool.cc",
        "namespace lib { void Run() {} void Stop() {} namespace deep { void Dig() {} } }\n\
         namespace app {\n\
         using namespace lib;\n\
         void A() { Run(); }\n\
         }\n\
         using lib::Stop;\n\
         namespace d = lib::deep;\n\
         void B() { Stop(); d::Dig(); Run(); }\n\
         using std::swap;\n\
         void C(int a, int b) { swap(a, b); std::sort(a, b); printf(\"x\"); }\n",
    )]);
    assert_linked(&sites, "tool.cc", 4, "Run", "tool.cc:1", "same_file");
    assert_linked(&sites, "tool.cc", 8, "Stop", "tool.cc:1", "same_file");
    assert_linked(&sites, "tool.cc", 8, "Dig", "tool.cc:1", "qualified");
    // The using-directive is written inside `app`; it does not reach here.
    assert_unlinked(&sites, "tool.cc", 8, "Run", "unknown");
    assert_unlinked(&sites, "tool.cc", 10, "swap", "external");
    assert_unlinked(&sites, "tool.cc", 10, "sort", "external");
    assert_unlinked(&sites, "tool.cc", 10, "printf", "external");
}

#[test]
fn cpp_internal_linkage_is_visible_in_its_own_file_only() {
    let sites = index(&[
        (
            "a.cc",
            "namespace { int Helper() { return 1; } }\n\
             static int Local() { return 2; }\n\
             int A() { return Helper() + Local(); }\n",
        ),
        (
            "b.cc",
            "namespace { int Helper() { return 3; } }\n\
             int B() { return Helper(); }\n",
        ),
        ("c.cc", "int C() { return Helper() + Local(); }\n"),
    ]);
    assert_linked(&sites, "a.cc", 3, "Helper", "a.cc:1", "same_file");
    assert_linked(&sites, "a.cc", 3, "Local", "a.cc:2", "same_file");
    assert_linked(&sites, "b.cc", 2, "Helper", "b.cc:1", "same_file");
    assert_unlinked(&sites, "c.cc", 1, "Helper", "external");
    assert_unlinked(&sites, "c.cc", 1, "Local", "external");
}

#[test]
fn cpp_overloads_are_told_apart_by_argument_count() {
    let sites = index(&[(
        "log.cc",
        "void Log(const char* m) {}\n\
         void Log(const char* m, int level) {}\n\
         void Pad(int n, char c = ' ', bool left = false) {}\n\
         void Fmt(const char* f, ...) {}\n\
         void Same(int a) {}\n\
         void Same(const char* a) {}\n\
         void Use() {\n\
         \x20 Log(\"a\");\n\
         \x20 Log(\"a\", 1);\n\
         \x20 Pad(1);\n\
         \x20 Pad(1, 'x', true);\n\
         \x20 Fmt(\"%d %d\", 1, 2);\n\
         \x20 Same(Unread());\n\
         \x20 Log(\"a\", 1, 2);\n\
         }\n",
    )]);
    assert_linked(&sites, "log.cc", 8, "Log", "log.cc:1", "same_file");
    assert_linked(&sites, "log.cc", 9, "Log", "log.cc:2", "same_file");
    assert_linked(&sites, "log.cc", 10, "Pad", "log.cc:3", "same_file");
    assert_linked(&sites, "log.cc", 11, "Pad", "log.cc:3", "same_file");
    assert_linked(&sites, "log.cc", 12, "Fmt", "log.cc:4", "same_file");
    // Two overloads take one argument, and its type cannot be read.
    let same = site(&sites, "log.cc", 13, "Same");
    assert_eq!(
        (same.resolution.as_str(), same.candidate_count),
        ("ambiguous", 2)
    );
    // No overload takes three arguments: some other `Log` is meant.
    assert_unlinked(&sites, "log.cc", 14, "Log", "unknown");
}

// ---------------------------------------------------------------------------
// C++: members
// ---------------------------------------------------------------------------

const TABLE_H: &str = "namespace db {\n\
class Iterator {\n\
\x20public:\n\
\x20 virtual ~Iterator();\n\
\x20 virtual void Next() = 0;\n\
\x20 virtual bool Valid() const = 0;\n\
\x20 void Skip(int n) { while (n-- > 0) Next(); }\n\
};\n\
class Table {\n\
\x20public:\n\
\x20 static Table* Open(const char* name);\n\
\x20 Iterator* NewIterator() const;\n\
\x20 int Size() const { return size_; }\n\
\x20 void Compact();\n\
\x20 void External();\n\
\x20private:\n\
\x20 struct Rep;\n\
\x20 void Flush();\n\
\x20 Rep* rep_;\n\
\x20 int size_;\n\
};\n\
}\n";

const TABLE_CC: &str = "#include \"db/table.h\"\n\
namespace db {\n\
struct Table::Rep {\n\
\x20 void Sync() {}\n\
\x20 Table* owner;\n\
};\n\
Iterator::~Iterator() {}\n\
Table* Table::Open(const char* name) { return new Table(); }\n\
Iterator* Table::NewIterator() const { return 0; }\n\
void Table::Flush() { rep_->Sync(); }\n\
void Table::Compact() {\n\
\x20 Flush();\n\
\x20 this->Flush();\n\
\x20 Size();\n\
\x20 rep_->owner->Size();\n\
}\n\
}\n";

#[test]
fn cpp_member_calls_go_by_the_declared_type_of_the_receiver() {
    let sites = index(&[
        ("db/table.h", TABLE_H),
        ("db/table.cc", TABLE_CC),
        (
            "db/use.cc",
            "#include \"db/table.h\"\n\
             namespace db {\n\
             int Use(Table* t, const Table& r, Unknown* u) {\n\
             \x20 Table local;\n\
             \x20 local.Compact();\n\
             \x20 t->Compact();\n\
             \x20 r.Size();\n\
             \x20 Table::Open(\"x\")->Compact();\n\
             \x20 Iterator* it = t->NewIterator();\n\
             \x20 it->Next();\n\
             \x20 it->Skip(2);\n\
             \x20 t->NewIterator()->Valid();\n\
             \x20 auto opened = Table::Open(\"y\");\n\
             \x20 opened->Size();\n\
             \x20 t->External();\n\
             \x20 u->Size();\n\
             \x20 delete it;\n\
             \x20 return 0;\n\
             }\n\
             }\n",
        ),
    ]);
    let cc = "db/table.cc";
    let h = "db/table.h";
    // Declared in the class, defined out of line: the definition.
    assert_linked(
        &sites,
        "db/use.cc",
        5,
        "Compact",
        "db/table.cc:11",
        "receiver_type",
    );
    assert_linked(
        &sites,
        "db/use.cc",
        6,
        "Compact",
        "db/table.cc:11",
        "receiver_type",
    );
    assert_linked(
        &sites,
        "db/use.cc",
        7,
        "Size",
        "db/table.h:13",
        "receiver_type",
    );
    assert_linked(&sites, "db/use.cc", 8, "Open", "db/table.cc:8", "qualified");
    assert_linked(
        &sites,
        "db/use.cc",
        8,
        "Compact",
        "db/table.cc:11",
        "receiver_type",
    );
    // A call through an abstract base is a call of the method declared
    // there: the static type decides.
    assert_linked(
        &sites,
        "db/use.cc",
        10,
        "Next",
        "db/table.h:5",
        "receiver_type",
    );
    assert_linked(
        &sites,
        "db/use.cc",
        11,
        "Skip",
        "db/table.h:7",
        "receiver_type",
    );
    // The return type of a call is the receiver of the next.
    assert_linked(
        &sites,
        "db/use.cc",
        12,
        "Valid",
        "db/table.h:6",
        "receiver_type",
    );
    assert_linked(
        &sites,
        "db/use.cc",
        14,
        "Size",
        "db/table.h:13",
        "receiver_type",
    );
    // Declared, defined nowhere in the repository.
    assert_unlinked(&sites, "db/use.cc", 15, "External", "external");
    // `Unknown` is not a type of the repository, but `Size` is a member
    // function of one: the receiver's type cannot be read.
    assert_unlinked(&sites, "db/use.cc", 16, "Size", "unknown");

    // Inside member functions: implicit `this`, `this->`, fields, and a
    // nested struct defined out of line.
    assert_linked(&sites, cc, 12, "Flush", "db/table.cc:10", "receiver_type");
    assert_linked(&sites, cc, 13, "Flush", "db/table.cc:10", "receiver_type");
    assert_linked(&sites, cc, 14, "Size", "db/table.h:13", "receiver_type");
    assert_linked(&sites, cc, 10, "Sync", "db/table.cc:4", "receiver_type");
    assert_linked(&sites, cc, 15, "Size", "db/table.h:13", "receiver_type");
    assert_linked(&sites, h, 7, "Next", "db/table.h:5", "receiver_type");
    // `new Table()`: the class declares no constructor.
    assert_linked(&sites, cc, 8, "Table", "db/table.h:9", "import_guided");
}

#[test]
fn cpp_inherited_and_overridden_members() {
    let sites = index(&[(
        "shape.cc",
        "void Area() {}\n\
         class Shape {\n\
         \x20public:\n\
         \x20 virtual double Area() const { return 0; }\n\
         \x20 void Describe() {}\n\
         \x20protected:\n\
         \x20 void Touch() {}\n\
         };\n\
         class Square : public Shape {\n\
         \x20public:\n\
         \x20 double Area() const override { return 1; }\n\
         \x20 void Grow() { Touch(); Area(); Shape::Area(); Describe(); }\n\
         };\n\
         class Widget : public external::Base {\n\
         \x20 void Draw() { Paint(); Touch(); }\n\
         };\n\
         void Use(Square& s, Shape* base) {\n\
         \x20 s.Area();\n\
         \x20 s.Describe();\n\
         \x20 base->Area();\n\
         \x20 s.Missing();\n\
         }\n",
    )]);
    let f = "shape.cc";
    // A member found in a base class.
    assert_linked(&sites, f, 12, "Touch", "shape.cc:7", "receiver_type");
    assert_linked(&sites, f, 12, "Describe", "shape.cc:5", "receiver_type");
    // The member hides the function of the namespace; the class's own
    // declaration hides the base's.
    let areas: Vec<&str> = sites
        .iter()
        .filter(|s| s.file == f && s.line == 12 && s.name == "Area")
        .map(|s| s.target.as_deref().unwrap_or("-"))
        .collect();
    assert_eq!(areas, ["shape.cc:11", "shape.cc:4"]);
    assert_linked(&sites, f, 18, "Area", "shape.cc:11", "receiver_type");
    assert_linked(&sites, f, 19, "Describe", "shape.cc:5", "receiver_type");
    assert_linked(&sites, f, 20, "Area", "shape.cc:4", "receiver_type");
    assert_unlinked(&sites, f, 21, "Missing", "unknown");
    // A base class outside the repository may provide `Paint`; no class of
    // the repository has one. `Touch` is a member of another class here,
    // so whether the unseen base has one too cannot be told.
    assert_unlinked(&sites, f, 15, "Paint", "external");
    assert_unlinked(&sites, f, 15, "Touch", "unknown");
}

#[test]
fn cpp_constructor_calls_link_to_the_constructor_or_the_class() {
    let sites = index(&[(
        "ctor.cc",
        "struct Plain { int x; };\n\
         class Base {\n\
         \x20public:\n\
         \x20 Base() {}\n\
         \x20 explicit Base(int n) {}\n\
         };\n\
         class Derived : public Base {\n\
         \x20public:\n\
         \x20 Derived(int n) : Base(n), count_(n), plain_() {}\n\
         \x20 Derived(const char* a, const char* b);\n\
         \x20private:\n\
         \x20 int count_;\n\
         \x20 Plain plain_;\n\
         };\n\
         Derived::Derived(const char* a, const char* b) : Base() {}\n\
         void Make(const Base& other) {\n\
         \x20 Base a = Base(1);\n\
         \x20 Base* b = new Base();\n\
         \x20 Derived* d = new Derived(\"a\", \"b\");\n\
         \x20 Plain p = Plain();\n\
         \x20 Base copy = Base(other);\n\
         \x20 Base(1, 2, 3);\n\
         \x20 Derived(2).~Derived();\n\
         \x20 Base(Mystery());\n\
         }\n",
    )]);
    let f = "ctor.cc";
    assert_linked(&sites, f, 17, "Base", "ctor.cc:5", "same_file");
    assert_linked(&sites, f, 18, "Base", "ctor.cc:4", "same_file");
    // Declared in the class, defined out of line.
    assert_linked(&sites, f, 19, "Derived", "ctor.cc:15", "same_file");
    // No constructor is declared: what is constructed is the class.
    assert_linked(&sites, f, 20, "Plain", "ctor.cc:1", "same_file");
    // One argument of the class's own type is a copy: the class declares
    // no copy constructor, so what is constructed is the class. The same
    // when the argument's type cannot be read, and when no declared
    // constructor takes that many arguments.
    assert_linked(&sites, f, 21, "Base", "ctor.cc:2", "same_file");
    assert_linked(&sites, f, 24, "Base", "ctor.cc:2", "same_file");
    assert_linked(&sites, f, 22, "Base", "ctor.cc:2", "same_file");
    // A base initialiser is a constructor call; a member initialiser is not.
    assert_linked(&sites, f, 9, "Base", "ctor.cc:5", "same_file");
    assert_unlinked(&sites, f, 9, "count_", "local");
    assert_unlinked(&sites, f, 9, "plain_", "local");
    assert_linked(&sites, f, 15, "Base", "ctor.cc:4", "same_file");
    // The class declares no destructor.
    assert_unlinked(&sites, f, 23, "~Derived", "builtin");
    assert_linked(&sites, f, 23, "Derived", "ctor.cc:9", "same_file");
}

#[test]
fn cpp_receivers_from_library_containers_and_smart_pointers() {
    let sites = index(&[(
        "graph.cc",
        "#include <map>\n\
         #include <memory>\n\
         #include <string>\n\
         #include <vector>\n\
         using namespace std;\n\
         struct Node { void Visit() {} string name; };\n\
         struct Graph {\n\
         \x20 vector<Node*> nodes_;\n\
         \x20 map<string, Node*> by_name_;\n\
         \x20 std::unique_ptr<Node> root_;\n\
         \x20 typedef map<string, Node*> Index;\n\
         \x20 Index index_;\n\
         \x20 void Walk();\n\
         };\n\
         void Graph::Walk() {\n\
         \x20 nodes_[0]->Visit();\n\
         \x20 nodes_.back()->Visit();\n\
         \x20 for (vector<Node*>::iterator i = nodes_.begin(); i != nodes_.end(); ++i) (*i)->Visit();\n\
         \x20 for (auto* n : nodes_) n->Visit();\n\
         \x20 for (auto& entry : by_name_) entry.second->Visit();\n\
         \x20 map<string, Node*>::iterator found = by_name_.find(\"a\");\n\
         \x20 found->second->Visit();\n\
         \x20 auto it = index_.find(\"b\");\n\
         \x20 it->second->Visit();\n\
         \x20 root_->Visit();\n\
         \x20 root_.get()->Visit();\n\
         \x20 auto made = std::make_unique<Node>();\n\
         \x20 made->Visit();\n\
         \x20 nodes_.push_back(root_.get());\n\
         \x20 root_->name.size();\n\
         \x20 by_name_[\"c\"]->Visit();\n\
         }\n",
    )]);
    let f = "graph.cc";
    for line in [16, 17, 18, 19, 20, 22, 24, 25, 26, 28, 31] {
        assert_linked(&sites, f, line, "Visit", "graph.cc:6", "receiver_type");
    }
    assert_unlinked(&sites, f, 29, "push_back", "external");
    assert_unlinked(&sites, f, 26, "get", "external");
    assert_unlinked(&sites, f, 30, "size", "external");
    assert_unlinked(&sites, f, 21, "find", "external");
}

#[test]
fn cpp_calls_through_values_are_local() {
    let sites = index(&[(
        "pool.cc",
        "#include <functional>\n\
         typedef void (*Hook)(int);\n\
         void Run(int x) {}\n\
         struct Pool {\n\
         \x20 std::function<void()> job_;\n\
         \x20 Hook hook_;\n\
         \x20 void Run(Hook h, std::function<void(int)> f) {\n\
         \x20   job_();\n\
         \x20   hook_(1);\n\
         \x20   h(2);\n\
         \x20   f(3);\n\
         \x20   auto later = [this] { Drain(); };\n\
         \x20   later();\n\
         \x20 }\n\
         \x20 void Drain() {}\n\
         };\n\
         void Use(Pool* p) { p->job_(); p->hook_(4); }\n",
    )]);
    let f = "pool.cc";
    for (line, name) in [
        (8, "job_"),
        (9, "hook_"),
        (10, "h"),
        (11, "f"),
        (13, "later"),
    ] {
        assert_unlinked(&sites, f, line, name, "local");
    }
    // A call inside a lambda belongs to the function it is written in.
    assert_linked(&sites, f, 12, "Drain", "pool.cc:15", "receiver_type");
    assert_eq!(site(&sites, f, 12, "Drain").caller, "Pool::Run");
    assert_unlinked(&sites, f, 17, "job_", "local");
    assert_unlinked(&sites, f, 17, "hook_", "local");
}

#[test]
fn cpp_several_definitions_are_decided_by_includes_or_left_ambiguous() {
    let sites = index(&[
        (
            "env.h",
            "class Env { public: static Env* Default(); void Sleep(); };\n",
        ),
        (
            "sys_posix.cc",
            "#include \"env.h\"\nEnv* Env::Default() { return 0; }\nvoid Env::Sleep() {}\n",
        ),
        (
            "sys_windows.cc",
            "#include \"env.h\"\nEnv* Env::Default() { return 0; }\n",
        ),
        ("port_a.h", "class Mutex { public: void Lock() {} };\n"),
        ("port_b.h", "class Mutex { public: void Lock(); };\n"),
        (
            "use.cc",
            "#include \"env.h\"\n\
             #include \"port_a.h\"\n\
             void Use(Mutex* mu) {\n\
             \x20 Env::Default()->Sleep();\n\
             \x20 mu->Lock();\n\
             }\n",
        ),
    ]);
    // Two platforms define `Env::Default`; nothing here says which is built.
    let default = site(&sites, "use.cc", 4, "Default");
    assert_eq!(
        (default.resolution.as_str(), default.candidate_count),
        ("ambiguous", 2)
    );
    // Its declared return type is known all the same.
    assert_linked(
        &sites,
        "use.cc",
        4,
        "Sleep",
        "sys_posix.cc:3",
        "receiver_type",
    );
    // Two headers define a class `Mutex`; this file includes one.
    assert_linked(&sites, "use.cc", 5, "Lock", "port_a.h:1", "receiver_type");
}

#[test]
fn cpp_nested_types_aliases_and_templates() {
    let sites = index(&[(
        "list.cc",
        "template <typename Key>\n\
         class SkipList {\n\
         \x20public:\n\
         \x20 class Iterator {\n\
         \x20  public:\n\
         \x20   bool Valid() const { return node_ != nullptr; }\n\
         \x20   void Seek(const Key& k);\n\
         \x20  private:\n\
         \x20   int* node_;\n\
         \x20 };\n\
         \x20 void Insert(const Key& k) { Find(k); }\n\
         \x20private:\n\
         \x20 int Find(const Key& k) const;\n\
         };\n\
         template <typename Key>\n\
         int SkipList<Key>::Find(const Key& k) const { return 0; }\n\
         template <typename Key>\n\
         void SkipList<Key>::Iterator::Seek(const Key& k) { Valid(); }\n\
         class MemTable {\n\
         \x20 typedef SkipList<const char*> Table;\n\
         \x20 using Position = Table::Iterator;\n\
         \x20 Table table_;\n\
         \x20 void Add() {\n\
         \x20   table_.Insert(\"k\");\n\
         \x20   Table::Iterator iter;\n\
         \x20   iter.Valid();\n\
         \x20   Position pos;\n\
         \x20   pos.Seek(\"k\");\n\
         \x20   SkipList<int>::Iterator other;\n\
         \x20   other.Valid();\n\
         \x20 }\n\
         };\n",
    )]);
    let f = "list.cc";
    // A template's definition starts at its `template` line.
    assert_linked(&sites, f, 11, "Find", "list.cc:15", "receiver_type");
    assert_linked(&sites, f, 18, "Valid", "list.cc:6", "receiver_type");
    assert_linked(&sites, f, 24, "Insert", "list.cc:11", "receiver_type");
    assert_linked(&sites, f, 26, "Valid", "list.cc:6", "receiver_type");
    assert_linked(&sites, f, 28, "Seek", "list.cc:17", "receiver_type");
    assert_linked(&sites, f, 30, "Valid", "list.cc:6", "receiver_type");
}

#[test]
fn cpp_function_written_through_a_macro_has_an_unknown_class() {
    // `TEST_F(Fixture, Name) { … }` defines a member of a class the macro
    // derives from `Fixture`. The parser sees a function without a class:
    // a name it cannot find may be a member, so the call is not `external`.
    let sites = index(&[(
        "build_test.cc",
        "struct Fixture { void Reset() {} int count_; };\n\
         void Free() {}\n\
         TEST_F(Fixture, Works) {\n\
         \x20 Reset();\n\
         \x20 Free();\n\
         \x20 ASSERT_EQ(1, count_);\n\
         \x20 unknown_library_call();\n\
         }\n",
    )]);
    assert_unlinked(&sites, "build_test.cc", 4, "Reset", "unknown");
    assert_linked(
        &sites,
        "build_test.cc",
        5,
        "Free",
        "build_test.cc:2",
        "same_file",
    );
    assert_unlinked(
        &sites,
        "build_test.cc",
        7,
        "unknown_library_call",
        "external",
    );
}

#[test]
fn cpp_overloads_are_told_apart_by_argument_types_where_they_can_be_read() {
    let sites = index(&[(
        "cmp.cc",
        "struct Slice {};\n\
         struct Key { Slice Encode() const; };\n\
         struct Comparator {\n\
         \x20 int Compare(const Slice& a, const Slice& b) const { return 0; }\n\
         \x20 int Compare(const Key& a, const Key& b) const { return 1; }\n\
         };\n\
         struct Holder { Key smallest; Slice raw; };\n\
         int Use(const Comparator& cmp, const Key& k, Slice s, Holder* h, int n) {\n\
         \x20 cmp.Compare(k, h->smallest);\n\
         \x20 cmp.Compare(s, k.Encode());\n\
         \x20 cmp.Compare(h->raw, s);\n\
         \x20 cmp.Compare(Mystery(n), Mystery(n));\n\
         \x20 return 0;\n\
         }\n",
    )]);
    // Where one overload takes exactly the type passed, the language
    // prefers it to any that would need a conversion.
    assert_linked(&sites, "cmp.cc", 9, "Compare", "cmp.cc:5", "receiver_type");
    assert_linked(&sites, "cmp.cc", 10, "Compare", "cmp.cc:4", "receiver_type");
    assert_linked(&sites, "cmp.cc", 11, "Compare", "cmp.cc:4", "receiver_type");
    // Neither argument can be read.
    let unread = site(&sites, "cmp.cc", 12, "Compare");
    assert_eq!(
        (unread.resolution.as_str(), unread.candidate_count),
        ("ambiguous", 2)
    );
}

#[test]
fn cpp_function_is_found_through_the_namespace_of_an_argument() {
    let sites = index(&[(
        "c_api.cc",
        "namespace db {\n\
         struct Options {};\n\
         int DestroyDB(const char* name, const Options& options) { return 0; }\n\
         int Repair(const char* name) { return 0; }\n\
         }\n\
         struct handle { db::Options rep; };\n\
         int destroy(const handle* h, const char* name) {\n\
         \x20 return DestroyDB(name, h->rep) + Repair(name);\n\
         }\n",
    )]);
    assert_linked(&sites, "c_api.cc", 8, "DestroyDB", "c_api.cc:3", "scope");
    // No argument of `Repair` has a type declared in `db`.
    assert_unlinked(&sites, "c_api.cc", 8, "Repair", "unknown");
}

#[test]
fn cpp_definition_out_of_line_belongs_to_the_declaration_in_its_class() {
    let sites = index(&[(
        "sink.cc",
        "struct Sink {\n\
         \x20 void Append(size_t n);\n\
         \x20 void Write(int fd);\n\
         \x20 void Write(const char* text) {}\n\
         };\n\
         void Sink::Append(unsigned long n) {}\n\
         void Use(Sink* s, int fd) {\n\
         \x20 s->Append(1);\n\
         \x20 s->Write(fd);\n\
         }\n",
    )]);
    // A member defined out of line must be declared in its class: the one
    // declaration of that arity without a body is its declaration, however
    // the parameter is spelled.
    assert_linked(&sites, "sink.cc", 8, "Append", "sink.cc:6", "receiver_type");
    // `Write(int)` is declared and defined nowhere; the overload defined in
    // the class is another function, and the argument is not a `char*`.
    assert_unlinked(&sites, "sink.cc", 9, "Write", "external");
}

#[test]
fn cpp_declaration_and_definition_agree_by_type_not_by_spelling() {
    let sites = index(&[
        (
            "iter.h",
            "struct Iterator {};\n\
             Iterator* NewTwoLevel(Iterator* index, Iterator* (*block)(void* arg, int n), void* arg);\n\
             long Scale(int v);\n",
        ),
        (
            "iter.cc",
            "#include \"iter.h\"\n\
             namespace { typedef Iterator* (*BlockFunction)(void*, int); }\n\
             Iterator* NewTwoLevel(Iterator* index, BlockFunction block, void* arg) { return index; }\n\
             long Scale(long v) { return v; }\n",
        ),
        (
            "use.cc",
            "#include \"iter.h\"\n\
             Iterator* Use(Iterator* i) { Scale(Unread()); return NewTwoLevel(i, 0, 0); }\n",
        ),
    ]);
    // `BlockFunction` is an alias of the function pointer the header spells
    // out: one function, declared and defined. The alias is internal to
    // the file of the definition, which is where the definition reads it.
    assert_linked(
        &sites,
        "use.cc",
        2,
        "NewTwoLevel",
        "iter.cc:3",
        "import_guided",
    );
    // `Scale(int)` and `Scale(long)` are two functions; one of them is
    // defined here, and what is passed cannot be read.
    let scale = site(&sites, "use.cc", 2, "Scale");
    assert_eq!(scale.resolution, "ambiguous");
}

#[test]
fn cpp_overload_that_cannot_take_the_argument_is_ruled_out() {
    let sites = index(&[(
        "key.cc",
        "#include <string>\n\
         struct Slice {\n\
         \x20 Slice(const std::string& s) {}\n\
         \x20 Slice(const char* s) {}\n\
         };\n\
         struct Key {\n\
         \x20 Key() {}\n\
         \x20 Key(const Slice& user, int sequence) {}\n\
         };\n\
         struct Comparator {\n\
         \x20 int Compare(const Slice& a, const Slice& b) const { return 0; }\n\
         \x20 int Compare(const Key& a, const Key& b) const { return 1; }\n\
         \x20 void Shorten(std::string* start, const std::string& limit) const {\n\
         \x20   std::string tmp;\n\
         \x20   this->Compare(*start, tmp);\n\
         \x20   Compare(\"a\", limit);\n\
         \x20 }\n\
         };\n",
    )]);
    // A `std::string` converts to a `Slice` through its constructor; no
    // constructor of `Key` takes one, so `Compare(Key, Key)` cannot be meant.
    assert_linked(
        &sites,
        "key.cc",
        15,
        "Compare",
        "key.cc:11",
        "receiver_type",
    );
    assert_linked(
        &sites,
        "key.cc",
        16,
        "Compare",
        "key.cc:11",
        "receiver_type",
    );
}

#[test]
fn cpp_member_function_of_a_class_that_is_not_in_the_repository() {
    // `Widget` is defined in a header the repository does not hold. Its
    // member functions are known only as far as they are defined here: a
    // name not found may be another member, or come from a library.
    let sites = index(&[(
        "widget.cc",
        "#include \"toolkit/widget.h\"\n\
         struct Other { void Refresh() {} };\n\
         void Widget::Paint() { Layout(); Refresh(); beep(); }\n\
         void Widget::Layout() {}\n",
    )]);
    // Defined beside it: the same class, by the qualifier both carry.
    assert_unlinked(&sites, "widget.cc", 3, "Layout", "unknown");
    // A member function of that name exists in another class.
    assert_unlinked(&sites, "widget.cc", 3, "Refresh", "unknown");
    assert_unlinked(&sites, "widget.cc", 3, "beep", "external");
}

#[test]
fn c_cast_and_macro_declarator_are_not_calls_into_a_library() {
    // `(count_t)(n)` is read as a call of a parenthesised name; in C a
    // type has no constructor, so it is a cast. `PRIV(table)` in a
    // declaration is read as a function named `PRIV`; it is the macro.
    let sites = index(&[(
        "tables.c",
        "#define PRIV(name) internal_##name\n\
         typedef unsigned long count_t;\n\
         const int PRIV(table)[] = { 1, 2 };\n\
         count_t widen(int n) { return (count_t)(n) + PRIV(table)[0]; }\n",
    )]);
    assert_unlinked(&sites, "tables.c", 4, "count_t", "builtin");
    assert_unlinked(&sites, "tables.c", 4, "PRIV", "macro");
}

#[test]
fn c_function_a_macro_may_define_is_not_external() {
    // `DEFINE_METHOD(md, sha256_method) { … }` and `DEFINE_GETTER(md5_method);`
    // may define the functions they are given the names of. What they
    // expand to is not read, so a call of such a name is neither linked
    // nor said to leave the repository.
    let sites = index(&[
        (
            "digest.h",
            "const struct md *sha256_method(void);\n\
             const struct md *md5_method(void);\n\
             int library_call(void);\n",
        ),
        (
            "digest.c",
            "#include \"digest.h\"\n\
             DEFINE_METHOD(md, sha256_method) { fill(); }\n\
             DEFINE_GETTER(md5_method);\n",
        ),
        (
            "use.c",
            "#include \"digest.h\"\n\
             int use(void) { sha256_method(); md5_method(); undeclared_md(); return library_call(); }\n\
             DEFINE_HOOK(undeclared_md, 1);\n",
        ),
    ]);
    assert_unlinked(&sites, "use.c", 2, "sha256_method", "unknown");
    assert_unlinked(&sites, "use.c", 2, "md5_method", "unknown");
    assert_unlinked(&sites, "use.c", 2, "undeclared_md", "unknown");
    assert_unlinked(&sites, "use.c", 2, "library_call", "external");
}

#[test]
fn c_function_a_macro_may_paste_together_is_not_external() {
    let sites = index(&[
        (
            "types.h",
            "typedef struct item_st ITEM;\n ITEM *ITEM_new(void);\n void ITEM_free(ITEM *item);\n int in_assembly(int);\n",
        ),
        (
            "types.c",
            "#include \"types.h\"\nIMPLEMENT_FUNCTIONS(ITEM)\n\nDEFINE_STACK_OF(ITEM)\nDECLARE_GETTER(int, all)\n",
        ),
        (
            "use.c",
            "#include \"types.h\"\n int use(ITEM *item) { ITEM_free(ITEM_new()); sk_ITEM_push(item); printf(\"x\"); return in_assembly(1) + library_call(2); }\n",
        ),
    ]);
    assert_unlinked(&sites, "use.c", 2, "ITEM_new", "unknown");
    assert_unlinked(&sites, "use.c", 2, "ITEM_free", "unknown");
    assert_unlinked(&sites, "use.c", 2, "sk_ITEM_push", "unknown");
    // `all` and `int` are passed to a macro, but stand in these names as
    // no word of their own.
    assert_unlinked(&sites, "use.c", 2, "in_assembly", "external");
    assert_unlinked(&sites, "use.c", 2, "library_call", "external");
    assert_unlinked(&sites, "use.c", 2, "printf", "external");
}

#[test]
fn c_definition_after_a_macro_without_a_semicolon_is_linked() {
    let sites = index(&[(
        "a.c",
        "IMPLEMENT_FUNCTIONS(ITEM)\nint after_macro(int x) { return x; }\nREGISTER(ITEM)\n\nREGISTER(OTHER)\nstatic int also_after(void) { return 1; }\nint use(void) { return after_macro(1) + also_after(); }\n",
    )]);
    assert_linked(&sites, "a.c", 7, "after_macro", "a.c:2", "same_file");
    assert_linked(&sites, "a.c", 7, "also_after", "a.c:6", "same_file");
}

#[test]
fn c_definition_without_a_visible_declaration_is_not_linked() {
    // `write` is declared by a header outside the repository. The one
    // function of that name in the repository is in a file this one does
    // not include: nothing says the call means it.
    let sites = index(&[
        (
            "io.c",
            "#include <unistd.h>\n#include \"io.h\"\n int flush(int fd) { return write(fd) + helper(fd) + declared_here(fd); }\n int declared_here(int);\n",
        ),
        ("io.h", "int helper(int fd);\n"),
        ("helper.c", "#include \"io.h\"\n int helper(int fd) { return fd; }\n"),
        ("contrib/stream.c", "int write(int fd) { return fd; }\n int declared_here(int fd) { return fd; }\n"),
    ]);
    assert_unlinked(&sites, "io.c", 3, "write", "unknown");
    assert_linked(&sites, "io.c", 3, "helper", "helper.c:2", "import_guided");
    // A prototype in the file itself is a declaration.
    assert_linked(
        &sites,
        "io.c",
        3,
        "declared_here",
        "contrib/stream.c:2",
        "import_guided",
    );
}

#[test]
fn c_conditional_definition_beside_a_library_one_is_ambiguous() {
    // Under `SOLO` the file has its own `ar_open`; otherwise the call means
    // the library's, which the header declares. Which holds is not written
    // here.
    let sites = index(&[
        ("lib.h", "int ar_open(int fd);\n int ar_close(int fd);\n"),
        ("lib.c", "#include \"lib.h\"\n int ar_open(int fd) { return fd; }\n int ar_close(int fd) { return fd; }\n"),
        (
            "tool.c",
            "#include \"lib.h\"\n#ifdef SOLO\n static int ar_open(int fd) { return 1; }\n static int only_here(int fd) { return 2; }\n int inside(int fd) { return ar_open(fd); }\n#endif\n int outside(int fd) { return ar_open(fd) + only_here(fd) + ar_close(fd); }\n#ifdef SOLO\n int again(int fd) { return ar_open(fd); }\n#endif\n",
        ),
    ]);
    assert_unlinked(&sites, "tool.c", 7, "ar_open", "ambiguous");
    // The one definition there is, and the one the header declares.
    assert_linked(&sites, "tool.c", 7, "only_here", "tool.c:4", "same_file");
    assert_linked(&sites, "tool.c", 7, "ar_close", "lib.c:3", "import_guided");
    // Under the same condition as the definition, the call means it.
    assert_linked(&sites, "tool.c", 5, "ar_open", "tool.c:3", "same_file");
    assert_linked(&sites, "tool.c", 9, "ar_open", "tool.c:3", "same_file");
}

#[test]
fn c_include_with_a_system_alternative_is_not_evidence() {
    // Where `<getopt.h>` is included instead, `getopt` is the system's.
    let sites = index(&[
        ("getopt.h", "int getopt(int argc);\n int getopt_reset(void);\n"),
        ("getopt.c", "#include \"getopt.h\"\n int getopt(int argc) { return argc; }\n int getopt_reset(void) { return 0; }\n"),
        (
            "main.c",
            "#ifdef _WIN32\n#include \"getopt.h\"\n#elif defined(_AIX)\n#include \"getopt.h\"\n#else\n#include <getopt.h>\n#endif\n int main(int argc) { return getopt(argc); }\n",
        ),
        (
            "cond.c",
            "#if defined(__APPLE__)\n#include <sys/sysctl.h>\n#elif defined(linux)\n#include \"getopt.h\"\n#endif\n#if defined(linux)\n int cond(int argc) { return getopt(argc); }\n#endif\n int loose(int argc) { return getopt(argc); }\n",
        ),
        (
            "other.c",
            "#ifdef HAVE_GETOPT\n#include \"getopt.h\"\n#endif\n int other(int argc) { return getopt(argc); }\n",
        ),
        (
            "both.c",
            "#ifdef _WIN32\n#include \"getopt.h\"\n#else\n#include <getopt.h>\n#endif\n#include \"getopt.h\"\n int both(int argc) { return getopt(argc); }\n",
        ),
    ]);
    assert_unlinked(&sites, "main.c", 8, "getopt", "unknown");
    // Under the test of the include itself the call has it.
    assert_linked(&sites, "cond.c", 7, "getopt", "getopt.c:2", "import_guided");
    assert_unlinked(&sites, "cond.c", 9, "getopt", "unknown");
    // No other header stands in its place: the call needs this one.
    assert_linked(
        &sites,
        "other.c",
        4,
        "getopt",
        "getopt.c:2",
        "import_guided",
    );
    // Included without a condition as well.
    assert_linked(&sites, "both.c", 7, "getopt", "getopt.c:2", "import_guided");
}

#[test]
fn cpp_iterators_named_by_their_container_give_its_elements() {
    let sites = index(&[
        (
            "graph.h",
            "#include <map>\n\
             #include <memory>\n\
             #include <set>\n\
             #include <vector>\n\
             struct Node { int path() { return 1; } };\n\
             struct Runner { virtual int Active() { return 0; } virtual ~Runner() {} };\n\
             namespace std { template <> struct hash<Node> { int operator()(const Node&) const; }; }\n\
             struct Edge { std::vector<Node*> outputs_; };\n\
             struct Builder {\n\
             \x20 std::unique_ptr<Runner> runner_;\n\
             \x20 typedef std::map<int, Node*> Paths;\n\
             \x20 Paths paths_;\n\
             \x20 int Run(Edge* edge, std::set<Node*>& nodes);\n\
             };\n",
        ),
        (
            "builder.cc",
            "#include \"graph.h\"\n\
             using namespace std;\n\
             int Builder::Run(Edge* edge, std::set<Node*>& nodes) {\n\
             \x20 edge->outputs_[0]->path();\n\
             \x20 for (std::vector<Node*>::const_iterator i = edge->outputs_.begin(); i != edge->outputs_.end(); ++i)\n\
             \x20   (*i)->path();\n\
             \x20 for (std::set<Node*>::iterator it = nodes.begin(), end = nodes.end(); it != end; ++it)\n\
             \x20   (*it)->path();\n\
             \x20 for (vector<Node*>::const_reverse_iterator r = edge->outputs_.rbegin(); r != edge->outputs_.rend(); ++r)\n\
             \x20   (*r)->path();\n\
             \x20 for (Paths::iterator p = paths_.begin(); p != paths_.end(); ++p)\n\
             \x20   p->second->path();\n\
             \x20 if (Node* found = paths_[1]) found->path();\n\
             \x20 return runner_->Active();\n\
             }\n",
        ),
    ]);
    for line in [4, 6, 8, 10, 12, 13] {
        assert_linked(
            &sites,
            "builder.cc",
            line,
            "path",
            "graph.h:5",
            "receiver_type",
        );
    }
    assert_linked(
        &sites,
        "builder.cc",
        14,
        "Active",
        "graph.h:6",
        "receiver_type",
    );
}
