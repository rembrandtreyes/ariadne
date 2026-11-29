//! Swift call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a small package written to a temp dir and checks which
//! definition each call site was linked to, or that it was left unlinked
//! with an honest label. Overloads share a qualified name, so targets are
//! named with the line they are declared on: `Reader.read@3`.

use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

#[derive(Debug, Clone)]
struct Row {
    file: String,
    line: u32,
    name: String,
    caller: String,
    /// `qualified_name@line` of the linked definition.
    target: Option<String>,
    target_file: Option<String>,
    resolution: String,
    candidate_count: Option<i64>,
}

fn index(files: &[(&str, &str)]) -> Vec<Row> {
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
                    target.qualified_name, target.line_start, tf.path, c.resolution,
                    c.candidate_count
             FROM calls c
             JOIN files f ON f.id = c.file_id
             JOIN symbols caller ON caller.id = c.caller_symbol_id
             LEFT JOIN symbols target ON target.id = c.callee_symbol_id
             LEFT JOIN files tf ON tf.id = target.file_id
             ORDER BY f.path, c.line, c.id",
        )
        .expect("prepare");
    let rows = stmt
        .query_map([], |row| {
            let target: Option<String> = row.get(4)?;
            let target_line: Option<u32> = row.get(5)?;
            Ok(Row {
                file: row.get(0)?,
                line: row.get(1)?,
                name: row.get(2)?,
                caller: row.get(3)?,
                target: target.zip(target_line).map(|(n, l)| format!("{n}@{l}")),
                target_file: row.get(6)?,
                resolution: row.get(7)?,
                candidate_count: row.get(8)?,
            })
        })
        .expect("query");
    rows.map(|r| r.expect("row")).collect()
}

/// One file, named `a.swift`.
fn one(source: &str) -> Vec<Row> {
    index(&[("a.swift", source)])
}

fn row<'a>(rows: &'a [Row], file: &str, line: u32, name: &str) -> &'a Row {
    let found: Vec<&Row> = rows
        .iter()
        .filter(|r| r.file == file && r.line == line && r.name == name)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one call to `{name}` at {file}:{line}, found {found:#?}\nall: {:#?}",
        rows.iter()
            .map(|r| (&r.file, r.line, &r.name))
            .collect::<Vec<_>>()
    );
    found[0]
}

/// The call on `line` of `a.swift` is linked to `target`.
fn links(rows: &[Row], line: u32, name: &str, target: &str) {
    links_in(rows, "a.swift", line, name, target);
}

fn links_in(rows: &[Row], file: &str, line: u32, name: &str, target: &str) {
    let r = row(rows, file, line, name);
    assert_eq!(
        r.target.as_deref(),
        Some(target),
        "{file}:{line} `{name}` should link to {target}; got {r:#?}"
    );
    assert_eq!(
        r.candidate_count,
        Some(1),
        "a linked call has one candidate: {r:#?}"
    );
}

/// The call on `line` of `a.swift` is not linked and carries `label`.
fn unlinked(rows: &[Row], line: u32, name: &str, label: &str) {
    unlinked_in(rows, "a.swift", line, name, label);
}

fn unlinked_in(rows: &[Row], file: &str, line: u32, name: &str, label: &str) {
    let r = row(rows, file, line, name);
    assert_eq!(
        r.target, None,
        "{file}:{line} `{name}` must not be linked; got {r:#?}"
    );
    assert_eq!(
        r.resolution, label,
        "{file}:{line} `{name}` should be labelled `{label}`; got {r:#?}"
    );
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

#[test]
fn files_of_a_module_see_each_other_without_imports() {
    let rows = index(&[
        (
            "a.swift",
            "func run() {\n\
             \x20 helper()\n\
             \x20 near()\n\
             }\n\
             func near() {}\n",
        ),
        ("b.swift", "func helper() {}\n"),
    ]);
    let helper = row(&rows, "a.swift", 2, "helper");
    assert_eq!(helper.target.as_deref(), Some("helper@1"));
    assert_eq!(helper.target_file.as_deref(), Some("b.swift"));
    assert_eq!(helper.resolution, "scope");
    assert_eq!(helper.caller, "run");
    let near = row(&rows, "a.swift", 3, "near");
    assert_eq!(near.target.as_deref(), Some("near@5"));
    assert_eq!(near.resolution, "same_file");
}

#[test]
fn an_unqualified_call_reaches_the_enclosing_type_through_implicit_self() {
    let rows = index(&[
        (
            "a.swift",
            "struct Parser {\n\
             \x20 func run() {\n\
             \x20   step()\n\
             \x20   extended()\n\
             \x20 }\n\
             \x20 func step() {}\n\
             }\n",
        ),
        (
            "b.swift",
            "extension Parser {\n\
             \x20 func extended() { step() }\n\
             }\n",
        ),
    ]);
    links_in(&rows, "a.swift", 3, "step", "Parser.step@6");
    // A member an extension in another file adds.
    links_in(&rows, "a.swift", 4, "extended", "Parser.extended@2");
    // From the extension, a member of the type's body.
    links_in(&rows, "b.swift", 2, "step", "Parser.step@6");
    assert_eq!(row(&rows, "b.swift", 2, "step").caller, "Parser.extended");
}

#[test]
fn a_member_shadows_a_global_of_the_same_name() {
    let rows = one("func log(_ text: String) {}\n\
         struct Service {\n\
         \x20 func log(_ text: String) {}\n\
         \x20 func run() { log(\"x\") }\n\
         }\n\
         func outside() { log(\"y\") }\n");
    links(&rows, 4, "log", "Service.log@3");
    links(&rows, 6, "log", "log@1");
}

#[test]
fn inherited_members_are_found_through_the_superclass() {
    let rows = one("class Base {\n\
         \x20 func shared() {}\n\
         \x20 func replaced() {}\n\
         }\n\
         class Sub: Base {\n\
         \x20 override func replaced() { super.replaced() }\n\
         \x20 func run() {\n\
         \x20   shared()\n\
         \x20   replaced()\n\
         \x20   self.shared()\n\
         \x20 }\n\
         }\n\
         func use(sub: Sub) { sub.shared(); sub.replaced() }\n");
    links(&rows, 6, "replaced", "Base.replaced@3");
    links(&rows, 8, "shared", "Base.shared@2");
    // An override replaces what it overrides.
    links(&rows, 9, "replaced", "Sub.replaced@6");
    links(&rows, 10, "shared", "Base.shared@2");
    links(&rows, 13, "shared", "Base.shared@2");
    links(&rows, 13, "replaced", "Sub.replaced@6");
}

#[test]
fn local_functions_are_found_before_members_and_globals() {
    let rows = one("func helper() {}\n\
         func run() {\n\
         \x20 func helper() {}\n\
         \x20 helper()\n\
         \x20 func inner() { helper() }\n\
         \x20 inner()\n\
         }\n");
    links(&rows, 4, "helper", "run.helper@3");
    links(&rows, 5, "helper", "run.helper@3");
    assert_eq!(row(&rows, "a.swift", 5, "helper").caller, "run.inner");
    links(&rows, 6, "inner", "run.inner@5");
}

#[test]
fn nested_types_are_found_from_inside_and_by_path() {
    let rows = one("struct Outer {\n\
         \x20 struct Inner {\n\
         \x20   init(x: Int) {}\n\
         \x20   static func make() -> Inner { Inner(x: 1) }\n\
         \x20 }\n\
         \x20 func run() { _ = Inner(x: 2) }\n\
         }\n\
         func use() {\n\
         \x20 _ = Outer.Inner(x: 3)\n\
         \x20 _ = Outer.Inner.make()\n\
         }\n");
    links(&rows, 4, "Inner", "Outer.Inner.init@3");
    links(&rows, 6, "Inner", "Outer.Inner.init@3");
    links(&rows, 9, "Inner", "Outer.Inner.init@3");
    links(&rows, 10, "make", "Outer.Inner.make@4");
}

#[test]
fn an_outer_type_is_in_scope_only_inside_its_braces() {
    let rows = one("func make() {}\n\
         struct Outer {\n\
         \x20 static func make() {}\n\
         \x20 struct Inner {\n\
         \x20   func run() { make() }\n\
         \x20 }\n\
         }\n\
         extension Outer.Inner {\n\
         \x20 func more() { make() }\n\
         }\n");
    // Written inside `Outer { … }`: its static member.
    links(&rows, 5, "make", "Outer.make@3");
    // An extension is written at the top of the file: `Outer` is not
    // around it, and the name is the global's.
    links(&rows, 9, "make", "make@1");
}

#[test]
fn a_package_target_is_a_module_and_others_need_an_import() {
    let rows = index(&[
        ("Package.swift", "let package = 1\n"),
        (
            "Sources/Core/core.swift",
            "public func shared() {}\n\
             func internalHelper() {}\n\
             func run() { shared(); internalHelper() }\n",
        ),
        (
            "Sources/App/app.swift",
            "import Core\n\
             func shared() {}\n\
             func main() {\n\
             \x20 shared()\n\
             \x20 internalHelper()\n\
             }\n",
        ),
        (
            "Sources/Other/other.swift",
            "func main() {\n\
             \x20 internalHelper()\n\
             \x20 absent()\n\
             }\n",
        ),
    ]);
    links_in(&rows, "Sources/Core/core.swift", 3, "shared", "shared@1");
    // The module's own definition comes before an imported one.
    let own = row(&rows, "Sources/App/app.swift", 4, "shared");
    assert_eq!(own.target.as_deref(), Some("shared@2"));
    assert_eq!(own.target_file.as_deref(), Some("Sources/App/app.swift"));
    // Through the import.
    let imported = row(&rows, "Sources/App/app.swift", 5, "internalHelper");
    assert_eq!(imported.target.as_deref(), Some("internalHelper@2"));
    assert_eq!(imported.resolution, "import_guided");
    // Not imported: the name exists in the repository, but not in scope.
    unlinked_in(
        &rows,
        "Sources/Other/other.swift",
        2,
        "internalHelper",
        "unknown",
    );
    // Nothing in the repository has the name.
    unlinked_in(&rows, "Sources/Other/other.swift", 3, "absent", "external");
}

#[test]
fn a_private_definition_is_seen_in_its_own_file_only() {
    let rows = index(&[
        (
            "a.swift",
            "struct Parser {}\n\
             private func helper() {}\n\
             extension Parser {\n\
             \x20 private func step() {}\n\
             \x20 func runA() { step(); helper() }\n\
             }\n",
        ),
        (
            "b.swift",
            "fileprivate func helper() {}\n\
             extension Parser {\n\
             \x20 private func step() {}\n\
             \x20 func runB() { step(); helper() }\n\
             }\n",
        ),
        (
            "c.swift",
            "extension Parser {\n\
             \x20 func runC() { step(); helper() }\n\
             }\n",
        ),
    ]);
    // Each file's own, not an ambiguity between the two.
    let step_a = row(&rows, "a.swift", 5, "step");
    assert_eq!(step_a.target.as_deref(), Some("Parser.step@4"));
    assert_eq!(step_a.target_file.as_deref(), Some("a.swift"));
    let helper_a = row(&rows, "a.swift", 5, "helper");
    assert_eq!(helper_a.target_file.as_deref(), Some("a.swift"));
    let step_b = row(&rows, "b.swift", 4, "step");
    assert_eq!(step_b.target.as_deref(), Some("Parser.step@3"));
    assert_eq!(step_b.target_file.as_deref(), Some("b.swift"));
    let helper_b = row(&rows, "b.swift", 4, "helper");
    assert_eq!(helper_b.target_file.as_deref(), Some("b.swift"));
    // A third file sees neither.
    unlinked_in(&rows, "c.swift", 2, "step", "unknown");
    unlinked_in(&rows, "c.swift", 2, "helper", "unknown");
}

// ---------------------------------------------------------------------------
// Receivers
// ---------------------------------------------------------------------------

#[test]
fn the_receiver_type_comes_from_parameters_properties_and_locals() {
    let rows = one("struct Db {\n\
         \x20 static func open() -> Db { Db() }\n\
         \x20 func query() -> Row { Row() }\n\
         }\n\
         struct Row { func id() -> Int { 1 } }\n\
         struct App {\n\
         \x20 var db: Db\n\
         \x20 var cache = Db()\n\
         \x20 func step() -> Int { self.db.query().id() }\n\
         \x20 func other() -> Int { db.query().id() + cache.query().id() }\n\
         }\n\
         func withParam(db: Db) -> Int { db.query().id() }\n\
         func withLocal() -> Int {\n\
         \x20 let db = Db.open()\n\
         \x20 let row: Row = db.query()\n\
         \x20 return row.id()\n\
         }\n");
    links(&rows, 9, "query", "Db.query@3");
    links(&rows, 9, "id", "Row.id@5");
    let other: Vec<&Row> = rows.iter().filter(|r| r.line == 10).collect();
    assert_eq!(other.len(), 4);
    assert!(other.iter().all(|r| r.target.is_some()), "{other:#?}");
    links(&rows, 12, "query", "Db.query@3");
    links(&rows, 12, "id", "Row.id@5");
    links(&rows, 14, "open", "Db.open@2");
    assert_eq!(row(&rows, "a.swift", 14, "open").resolution, "qualified");
    links(&rows, 15, "query", "Db.query@3");
    links(&rows, 16, "id", "Row.id@5");
    assert_eq!(row(&rows, "a.swift", 16, "id").resolution, "receiver_type");
}

#[test]
fn optionals_are_unwrapped_by_chaining_binding_and_forcing() {
    let rows = one("struct Item { func run() {} }\n\
         struct Bag {\n\
         \x20 var first: Item?\n\
         \x20 var items: [Item]\n\
         \x20 var table: [String: Item]\n\
         }\n\
         func use(bag: Bag, maybe: Item?) {\n\
         \x20 bag.first?.run()\n\
         \x20 maybe!.run()\n\
         \x20 if let item = maybe { item.run() }\n\
         \x20 guard let found = bag.first else { return }\n\
         \x20 found.run()\n\
         \x20 for item in bag.items { item.run() }\n\
         \x20 bag.items[0].run()\n\
         \x20 bag.items.first?.run()\n\
         \x20 bag.table[\"k\"]?.run()\n\
         \x20 for (_, item) in bag.table { item.run() }\n\
         \x20 let fallback = maybe ?? Item()\n\
         \x20 fallback.run()\n\
         }\n");
    for line in [8, 9, 10, 12, 13, 14, 15, 16, 17, 19] {
        links(&rows, line, "run", "Item.run@1");
    }
}

#[test]
fn a_method_on_an_unknown_receiver_is_not_linked_by_name() {
    let rows = one("struct Store { func get() {} }\n\
         func read(any: Any, thing: Elsewhere) {\n\
         \x20 mystery().get()\n\
         \x20 thing.get()\n\
         \x20 thing.vanish()\n\
         }\n");
    // `mystery` is not defined anywhere: its result is not known.
    unlinked(&rows, 3, "get", "unknown");
    // A type the repository does not define: `get` is not `Store.get`.
    unlinked(&rows, 4, "get", "unknown");
    // No definition in the repository goes by the name at all.
    unlinked(&rows, 5, "vanish", "external");
}

#[test]
fn static_members_are_reached_through_the_type() {
    let rows = one("struct Config {\n\
         \x20 static let shared = Config()\n\
         \x20 static func load() -> Config { Config() }\n\
         \x20 func value() -> Int { 1 }\n\
         \x20 func viaSelf() -> Config { Self.load() }\n\
         \x20 func viaType() -> Config { type(of: self).load() }\n\
         \x20 static func twice() -> Config { load() }\n\
         }\n\
         func use() -> Int { Config.shared.value() + Config.load().value() }\n");
    links(&rows, 5, "load", "Config.load@3");
    links(&rows, 6, "load", "Config.load@3");
    links(&rows, 7, "load", "Config.load@3");
    let line9: Vec<&Row> = rows.iter().filter(|r| r.line == 9).collect();
    assert_eq!(line9.len(), 3);
    assert!(line9.iter().all(|r| r.target.is_some()), "{line9:#?}");
}

#[test]
fn generic_arguments_carry_through_properties() {
    let rows = one("struct Item { func run() {} }\n\
         struct Box<Value> {\n\
         \x20 var value: Value\n\
         \x20 func get() -> Value { value }\n\
         }\n\
         extension Box { func again() -> Value { value } }\n\
         func use(box: Box<Item>) {\n\
         \x20 box.value.run()\n\
         \x20 box.get().run()\n\
         \x20 box.again().run()\n\
         }\n");
    links(&rows, 8, "run", "Item.run@1");
    links(&rows, 9, "run", "Item.run@1");
    links(&rows, 10, "run", "Item.run@1");
}

#[test]
fn a_typealias_stands_for_its_target() {
    let rows = one("struct Item { init(x: Int) {}\n  func run() {} }\n\
         typealias Thing = Item\n\
         func use(thing: Thing) {\n\
         \x20 thing.run()\n\
         \x20 _ = Thing(x: 1)\n\
         }\n");
    links(&rows, 5, "run", "Item.run@2");
    links(&rows, 6, "Thing", "Item.init@1");
}

// ---------------------------------------------------------------------------
// Initializers
// ---------------------------------------------------------------------------

#[test]
fn an_initializer_is_chosen_by_its_labels() {
    let rows = one("struct Set {\n\
         \x20 init() {}\n\
         \x20 init(_ one: Int) { self.init(many: [one]) }\n\
         \x20 init(many: [Int]) {}\n\
         }\n\
         func use() {\n\
         \x20 _ = Set()\n\
         \x20 _ = Set(1)\n\
         \x20 _ = Set(many: [])\n\
         \x20 _ = Set.init(many: [])\n\
         \x20 let s: Set = .init(2)\n\
         }\n");
    links(&rows, 3, "init", "Set.init@4");
    links(&rows, 7, "Set", "Set.init@2");
    links(&rows, 8, "Set", "Set.init@3");
    links(&rows, 9, "Set", "Set.init@4");
    links(&rows, 10, "init", "Set.init@4");
    links(&rows, 11, "init", "Set.init@3");
}

#[test]
fn an_initializer_the_compiler_writes_is_the_type() {
    let rows = one("struct Point { var x: Int; var y: Int = 0 }\n\
         class Base { init(v: Int) {} }\n\
         class Sub: Base {}\n\
         enum Kind: String { case a }\n\
         func use() {\n\
         \x20 _ = Point(x: 1)\n\
         \x20 _ = Sub(v: 1)\n\
         \x20 _ = Kind(rawValue: \"a\")\n\
         }\n");
    // Memberwise: no initializer is written; the call constructs the type.
    links(&rows, 6, "Point", "Point@1");
    // Inherited: the compiler gives `Sub` the initializer.
    links(&rows, 7, "Sub", "Sub@3");
    // `init(rawValue:)` is the standard library's.
    unlinked(&rows, 8, "Kind", "external");
}

#[test]
fn several_initializers_with_the_same_labels_link_to_the_type() {
    let rows = one("struct Text {\n\
         \x20 init(_ value: Int) {}\n\
         \x20 init(_ value: String) {}\n\
         }\n\
         func use(x: Unknown) { _ = Text(x) }\n");
    // Which of the two is not readable here; that it constructs `Text` is.
    links(&rows, 5, "Text", "Text@1");
}

#[test]
fn super_and_self_initializers_resolve_in_the_right_class() {
    let rows = one("class Base {\n\
         \x20 init(v: Int) {}\n\
         }\n\
         class Sub: Base {\n\
         \x20 init(w: Int) { super.init(v: w) }\n\
         \x20 convenience init() { self.init(w: 0) }\n\
         }\n");
    links(&rows, 5, "init", "Base.init@2");
    links(&rows, 6, "init", "Sub.init@5");
}

// ---------------------------------------------------------------------------
// Protocols
// ---------------------------------------------------------------------------

#[test]
fn a_protocol_typed_value_calls_the_requirement() {
    let rows = one("protocol Greeter {\n\
         \x20 func greet() -> String\n\
         \x20 init(name: String)\n\
         \x20 static func make() -> Self\n\
         }\n\
         extension Greeter {\n\
         \x20 func greet() -> String { helper() }\n\
         \x20 func helper() -> String { \"x\" }\n\
         }\n\
         struct English: Greeter {\n\
         \x20 init(name: String) {}\n\
         \x20 static func make() -> English { English(name: \"e\") }\n\
         }\n\
         func use<T: Greeter>(g: T, any: any Greeter, opaque: some Greeter, old: Greeter) {\n\
         \x20 _ = g.greet()\n\
         \x20 _ = any.greet()\n\
         \x20 _ = opaque.greet()\n\
         \x20 _ = old.greet()\n\
         \x20 _ = g.helper()\n\
         \x20 _ = T(name: \"t\")\n\
         \x20 _ = T.make()\n\
         }\n");
    // The static type decides: the requirement, never a conforming type.
    for line in [15, 16, 17, 18] {
        links(&rows, line, "greet", "Greeter.greet@2");
    }
    // Not a requirement: the extension's method.
    links(&rows, 19, "helper", "Greeter.helper@8");
    links(&rows, 20, "T", "Greeter.init@3");
    links(&rows, 21, "make", "Greeter.make@4");
}

#[test]
fn a_concrete_type_gets_the_default_from_the_protocol_extension() {
    let rows = one("protocol Greeter { func greet() -> String }\n\
         extension Greeter {\n\
         \x20 func greet() -> String { \"hello\" }\n\
         \x20 func twice() -> String { greet() + greet() }\n\
         }\n\
         struct English: Greeter {}\n\
         struct French: Greeter {\n\
         \x20 func greet() -> String { \"bonjour\" }\n\
         }\n\
         func use(e: English, f: French) {\n\
         \x20 _ = e.greet()\n\
         \x20 _ = f.greet()\n\
         \x20 _ = e.twice()\n\
         }\n");
    // Inside the extension `self` is any conforming type: the requirement.
    let inside: Vec<&Row> = rows.iter().filter(|r| r.line == 4).collect();
    assert_eq!(inside.len(), 2);
    assert!(
        inside
            .iter()
            .all(|r| r.target.as_deref() == Some("Greeter.greet@1")),
        "{inside:#?}"
    );
    // `English` does not implement it: the extension's default runs.
    links(&rows, 11, "greet", "Greeter.greet@3");
    links(&rows, 12, "greet", "French.greet@8");
    links(&rows, 13, "twice", "Greeter.twice@4");
}

#[test]
fn a_requirement_anywhere_in_the_hierarchy_comes_before_an_extension() {
    let rows = one("protocol A { func f() }\n\
         protocol B: A { func g() }\n\
         extension B { func f() {} }\n\
         extension A { func g() {} }\n\
         struct S: B { func g() {} }\n\
         func use(b: B, s: S) {\n\
         \x20 b.f()\n\
         \x20 b.g()\n\
         \x20 s.f()\n\
         \x20 s.g()\n\
         }\n");
    // `b` is known by its protocol: the call goes through the requirement
    // `A` declares, though an extension of `B` implements it.
    links(&rows, 7, "f", "A.f@1");
    links(&rows, 8, "g", "B.g@2");
    // `S` is concrete: the implementation it gets from the extension.
    links(&rows, 9, "f", "B.f@3");
    links(&rows, 10, "g", "S.g@5");
}

#[test]
fn the_extension_of_the_more_refined_protocol_gives_the_default() {
    let rows = one("protocol C {}\n\
         protocol D: C {}\n\
         extension C { func h() {} }\n\
         extension D { func h() {} }\n\
         struct T: D {}\n\
         struct U: C {}\n\
         func use(d: D, t: T, c: C, u: U) {\n\
         \x20 d.h()\n\
         \x20 t.h()\n\
         \x20 c.h()\n\
         \x20 u.h()\n\
         }\n");
    links(&rows, 8, "h", "D.h@4");
    links(&rows, 9, "h", "D.h@4");
    links(&rows, 10, "h", "C.h@3");
    links(&rows, 11, "h", "C.h@3");
}

#[test]
fn protocol_inheritance_reaches_the_refined_protocol() {
    let rows = one("protocol Named { func name() -> String }\n\
         protocol Command: Named { func run() }\n\
         extension Named { func label() -> String { name() } }\n\
         func use(c: Command) {\n\
         \x20 c.run()\n\
         \x20 _ = c.name()\n\
         \x20 _ = c.label()\n\
         }\n");
    links(&rows, 5, "run", "Command.run@2");
    links(&rows, 6, "name", "Named.name@1");
    links(&rows, 7, "label", "Named.label@3");
}

// ---------------------------------------------------------------------------
// Overloads
// ---------------------------------------------------------------------------

#[test]
fn overloads_are_told_apart_by_argument_labels() {
    let rows = one("struct Reader {\n\
         \x20 func read(until end: Int) {}\n\
         \x20 func read(_ count: Int) {}\n\
         \x20 func read(_ count: Int, from start: Int = 0, strict: Bool = false) {}\n\
         \x20 func take(_ items: Int...) {}\n\
         \x20 func each(limit: Int = 0, _ body: (Int) -> Void) {}\n\
         }\n\
         func use(r: Reader) {\n\
         \x20 r.read(until: 1)\n\
         \x20 r.read(2, strict: true)\n\
         \x20 r.take(1, 2, 3)\n\
         \x20 r.take()\n\
         \x20 r.each { _ in }\n\
         \x20 r.each(limit: 2) { _ in }\n\
         }\n");
    links(&rows, 9, "read", "Reader.read@2");
    // A parameter with a default may be left out.
    links(&rows, 10, "read", "Reader.read@4");
    links(&rows, 11, "take", "Reader.take@5");
    links(&rows, 12, "take", "Reader.take@5");
    // A trailing closure is the last argument.
    links(&rows, 13, "each", "Reader.each@6");
    links(&rows, 14, "each", "Reader.each@6");
}

#[test]
fn overloads_that_labels_cannot_separate_are_ambiguous() {
    let rows = one("struct Reader {\n\
         \x20 func read(_ count: Int) {}\n\
         \x20 func read(_ name: String) {}\n\
         }\n\
         func use(r: Reader, x: Unknown) { r.read(x) }\n");
    let read = row(&rows, "a.swift", 5, "read");
    assert_eq!(read.target, None);
    assert_eq!(read.resolution, "ambiguous");
    assert_eq!(read.candidate_count, Some(2));
}

#[test]
fn a_definition_written_twice_is_ambiguous() {
    // Two branches of `#if`: the index sees both, nothing picks one.
    let rows = one("#if os(Linux)\n\
         func platform() {}\n\
         #else\n\
         func platform() {}\n\
         #endif\n\
         func use() { platform() }\n");
    let call = row(&rows, "a.swift", 6, "platform");
    assert_eq!(call.target, None);
    assert_eq!(call.resolution, "ambiguous");
}

#[test]
fn a_function_named_with_its_labels_links_to_it() {
    let rows = one("struct Name {\n\
         \x20 init(parsing text: String) {}\n\
         \x20 init(_ text: String) {}\n\
         }\n\
         func use(texts: [String]) { _ = texts.map(Name.init(parsing:)) }\n");
    links(&rows, 5, "init", "Name.init@2");
}

#[test]
fn overloads_are_told_apart_by_argument_types_where_they_are_readable() {
    let rows = one("struct Index {}\n\
         struct Stack {\n\
         \x20 func remove(at position: Int) {}\n\
         \x20 func remove(at index: Index) {}\n\
         \x20 func remove(at name: String) {}\n\
         }\n\
         func use(s: Stack, i: Int, index: Index, text: String, other: Elsewhere) {\n\
         \x20 s.remove(at: i)\n\
         \x20 s.remove(at: index)\n\
         \x20 s.remove(at: text)\n\
         \x20 s.remove(at: Index())\n\
         \x20 s.remove(at: 3)\n\
         \x20 s.remove(at: other)\n\
         }\n");
    links(&rows, 8, "remove", "Stack.remove@3");
    links(&rows, 9, "remove", "Stack.remove@4");
    links(&rows, 10, "remove", "Stack.remove@5");
    links(&rows, 11, "remove", "Stack.remove@4");
    // A literal can be any type that is written as one; a type the
    // repository does not define says nothing either.
    unlinked(&rows, 12, "remove", "ambiguous");
    unlinked(&rows, 13, "remove", "ambiguous");
}

#[test]
fn a_literal_is_not_a_library_type_it_cannot_be_written_as() {
    let rows = one("class Base {\n\
         \x20 func take(_ x: Int) {}\n\
         }\n\
         class Sub: Base {\n\
         \x20 func take(_ x: String) {}\n\
         \x20 func take(_ x: Tagged) {}\n\
         \x20 func go() {\n\
         \x20   take(1)\n\
         \x20   take(true)\n\
         \x20 }\n\
         }\n\
         struct Tagged {}\n\
         enum Token {\n\
         \x20 case word(String)\n\
         \x20 static func word(_ n: Int) -> Token { .word(String(n)) }\n\
         }\n\
         func use() {\n\
         \x20 let a: Token = .word(\"x\")\n\
         \x20 let b: Token = .word(1)\n\
         }\n");
    // `1` cannot be a `String`; whether `Tagged` can be written as a number
    // the index does not know, so two remain.
    let take = row(&rows, "a.swift", 8, "take");
    assert_eq!(take.resolution, "ambiguous");
    assert_eq!(take.candidate_count, Some(2));
    // `true` is not an `Int` and not a `String`.
    links(&rows, 9, "take", "Sub.take@6");
    // A case and a static function of one name: the argument tells them apart.
    unlinked(&rows, 18, "word", "constructor");
    links(&rows, 19, "word", "Token.word@15");
}

#[test]
fn a_type_passed_as_an_argument_is_not_a_value() {
    let rows = one("protocol Command {}\n\
         struct Parser {\n\
         \x20 func stack(for command: Command.Type) {}\n\
         \x20 func stack(for names: [String]) {}\n\
         }\n\
         func use(p: Parser, kind: Command.Type, names: [String], c: Command) {\n\
         \x20 p.stack(for: kind)\n\
         \x20 p.stack(for: names)\n\
         \x20 p.stack(for: type(of: c))\n\
         }\n");
    links(&rows, 7, "stack", "Parser.stack@3");
    links(&rows, 8, "stack", "Parser.stack@4");
    links(&rows, 9, "stack", "Parser.stack@3");
}

#[test]
fn a_type_is_not_a_value_known_by_a_protocol() {
    let rows = one("protocol Command {}\n\
         struct Exit {\n\
         \x20 static func help(_ kind: Command.Type) -> Exit { Exit() }\n\
         \x20 static func help(_ command: Command) -> Exit { Exit() }\n\
         }\n\
         extension Command {\n\
         \x20 func leave() -> Exit { Exit.help(self) }\n\
         \x20 static func leave() -> Exit { Exit.help(self) }\n\
         }\n\
         func use(c: Command) -> Exit { .help(type(of: c)) }\n");
    links(&rows, 7, "help", "Exit.help@4");
    links(&rows, 8, "help", "Exit.help@3");
    links(&rows, 10, "help", "Exit.help@3");
}

#[test]
fn a_function_wrapping_a_library_function_of_its_name_does_not_call_itself() {
    let rows = one("func ioctl(_ a: Int32, _ b: Int32) -> Int32 {\n\
         \x20 ioctl(CInt(a), UInt(b))\n\
         }\n\
         func twice(_ a: Int32) -> Int32 { twice(a) }\n");
    // `UInt(b)` is not an `Int32`: the call is not of the function above.
    let inner = row(&rows, "a.swift", 2, "ioctl");
    assert_eq!(inner.target, None);
    assert_ne!(
        inner.resolution, "external",
        "the name exists here: {inner:#?}"
    );
    // Recursion with the function's own types is itself.
    links(&rows, 4, "twice", "twice@4");
}

#[test]
fn a_trailing_closure_is_not_passed_to_a_parameter_that_is_no_function() {
    let rows = one("struct Name {}\n\
         struct Definition {}\n\
         struct ArgumentSet {\n\
         \x20 var content: [Definition]\n\
         \x20 func first(matching name: Name) -> Definition? { nil }\n\
         \x20 func visit(_ body: (Definition) -> Void) {}\n\
         \x20 func use() {\n\
         \x20   _ = content.first { _ in true }\n\
         \x20   _ = first { _ in true }\n\
         \x20   visit { _ in }\n\
         \x20 }\n\
         }\n");
    // `Array.first(where:)`, not the method that takes a `Name`.
    unlinked(&rows, 8, "first", "external");
    let own = row(&rows, "a.swift", 9, "first");
    assert_eq!(own.target, None, "{own:#?}");
    links(&rows, 10, "visit", "ArgumentSet.visit@6");
}

#[test]
fn a_memberwise_initializer_competes_with_one_an_extension_declares() {
    let rows = one("struct Usage {\n\
         \x20 var tool: String\n\
         \x20 var sets: Group\n\
         }\n\
         struct Group { init(_ all: [Group]) {} }\n\
         extension Usage {\n\
         \x20 init(tool: String, sets: [Group]) {\n\
         \x20   self.init(tool: tool, sets: Group(sets))\n\
         \x20 }\n\
         \x20 init(only group: Group) { self.init(tool: \"t\", sets: group) }\n\
         }\n\
         func use(groups: [Group], unknown: Elsewhere) {\n\
         \x20 _ = Usage(tool: \"t\", sets: groups)\n\
         \x20 _ = Usage(tool: \"t\", sets: unknown)\n\
         \x20 _ = Usage(only: Group(groups))\n\
         }\n");
    // A `Group` is not a `[Group]`: the memberwise initializer, which has
    // no definition of its own, so the type.
    links(&rows, 8, "init", "Usage@1");
    links(&rows, 10, "init", "Usage@1");
    // An array: the declared one.
    links(&rows, 13, "Usage", "Usage.init@7");
    // Not readable: one of the two, both initializers of `Usage`.
    links(&rows, 14, "Usage", "Usage@1");
    links(&rows, 15, "Usage", "Usage.init@10");
}

#[test]
fn an_attribute_with_arguments_links_to_the_initializer() {
    let rows = one("struct Option {\n\
         \x20 init(name: String = \"\") {}\n\
         \x20 init(wrappedValue: Int) {}\n\
         }\n\
         func available() {}\n\
         struct Command {\n\
         \x20 @Option(name: \"n\") var count: Int\n\
         \x20 @Option() var other: Int\n\
         \x20 @available(*, deprecated)\n\
         \x20 func run() {}\n\
         }\n");
    links(&rows, 7, "Option", "Option.init@2");
    links(&rows, 8, "Option", "Option.init@2");
    // `@available` is the language's, whatever the repository names so.
    assert!(rows.iter().all(|r| r.name != "available"));
}

#[test]
fn an_initializer_through_an_optional_context_is_the_wrapped_types() {
    let rows = one("struct Help {\n\
         \x20 init(_ text: String, note: String) {}\n\
         \x20 init(_ text: String) {}\n\
         }\n\
         func show(help: Help?) {}\n\
         struct Holder {\n\
         \x20 var help: Help?\n\
         \x20 mutating func set() {\n\
         \x20   self.help = .init(\"a\", note: \"b\")\n\
         \x20   show(help: .init(\"a\", note: \"b\"))\n\
         \x20   show(help: .init(\"a\"))\n\
         \x20 }\n\
         }\n");
    links(&rows, 9, "init", "Help.init@2");
    links(&rows, 10, "init", "Help.init@2");
    // One unlabelled argument: `Optional(value)` is possible too.
    unlinked(&rows, 11, "init", "unknown");
}

#[test]
fn one_unlabelled_argument_in_an_optional_context_is_told_by_its_type() {
    let rows = one("struct Help { init(_ text: String) {} }\n\
         struct Holder {\n\
         \x20 var help: Help?\n\
         \x20 mutating func set(text: String, other: Help) {\n\
         \x20   self.help = .init(text)\n\
         \x20   self.help = .init(other)\n\
         \x20 }\n\
         }\n");
    // A `String` is not a `Help`, so not `Optional(help)`.
    links(&rows, 5, "init", "Help.init@1");
    // A `Help`: wrapped by `Optional`'s own initializer.
    unlinked(&rows, 6, "init", "external");
}

#[test]
fn a_closure_returning_an_implicit_member_uses_the_declared_result() {
    let rows = one("struct Key {}\n\
         struct ArgumentSet {\n\
         \x20 static func flag(key: Key) -> ArgumentSet { ArgumentSet() }\n\
         }\n\
         struct Parsed {\n\
         \x20 init(_ make: (Key) -> ArgumentSet) {}\n\
         }\n\
         struct Flag {\n\
         \x20 init(parsed: Parsed) {}\n\
         \x20 init() {\n\
         \x20   self.init(parsed: .init { key in .flag(key: key) })\n\
         \x20 }\n\
         \x20 init(other: Int) {\n\
         \x20   self.init(parsed: .init { key in\n\
         \x20     return .flag(key: key)\n\
         \x20   })\n\
         \x20 }\n\
         }\n");
    // `self.init(parsed:)` and the `.init { … }` passed to it.
    let inits: Vec<Option<&str>> = rows
        .iter()
        .filter(|r| r.line == 11 && r.name == "init")
        .map(|r| r.target.as_deref())
        .collect();
    assert_eq!(inits, [Some("Flag.init@9"), Some("Parsed.init@6")]);
    links(&rows, 11, "flag", "ArgumentSet.flag@3");
    links(&rows, 15, "flag", "ArgumentSet.flag@3");
}

#[test]
fn an_extension_of_a_library_protocol_reaches_a_caught_error() {
    let rows = one("extension Error {\n\
         \x20 func describe() -> String { \"e\" }\n\
         }\n\
         struct Failure: Error {}\n\
         func run(e: Error, f: Failure) {\n\
         \x20 do { try risky() } catch { _ = error.describe() }\n\
         \x20 _ = e.describe()\n\
         \x20 _ = f.describe()\n\
         }\n\
         extension Failure { func again() -> String { describe() } }\n");
    links(&rows, 6, "describe", "Error.describe@2");
    links(&rows, 7, "describe", "Error.describe@2");
    links(&rows, 8, "describe", "Error.describe@2");
    links(&rows, 10, "describe", "Error.describe@2");
}

// ---------------------------------------------------------------------------
// Outside the repository, values, cases
// ---------------------------------------------------------------------------

#[test]
fn library_calls_are_external() {
    let rows = one("struct Item { func map() {} }\n\
         func use(items: [Int], text: String) {\n\
         \x20 print(text)\n\
         \x20 _ = items.map { $0 + 1 }\n\
         \x20 _ = text.uppercased()\n\
         \x20 _ = String(describing: items)\n\
         \x20 _ = [String]()\n\
         }\n");
    unlinked(&rows, 3, "print", "external");
    // `Array.map` is not `Item.map`.
    unlinked(&rows, 4, "map", "external");
    unlinked(&rows, 5, "uppercased", "external");
    unlinked(&rows, 6, "String", "external");
}

#[test]
fn a_call_of_a_value_is_local() {
    let rows = one("struct Hooks {\n\
         \x20 var onDone: () -> Void\n\
         \x20 func fire() { onDone() }\n\
         }\n\
         func handler() {}\n\
         func use(handler: (Int) -> Void, hooks: Hooks) {\n\
         \x20 handler(1)\n\
         \x20 let work = { }\n\
         \x20 work()\n\
         \x20 hooks.onDone()\n\
         }\n");
    unlinked(&rows, 3, "onDone", "local");
    // The parameter, not the global function of the same name.
    unlinked(&rows, 7, "handler", "local");
    unlinked(&rows, 9, "work", "local");
    unlinked(&rows, 10, "onDone", "local");
}

#[test]
fn an_enum_case_is_a_constructor_and_a_static_method_is_a_call() {
    let rows = one("enum Kind {\n\
         \x20 case plain\n\
         \x20 case custom(Int)\n\
         \x20 static func standard(_ x: Int) -> Kind { .custom(x) }\n\
         }\n\
         func consume(kind: Kind) {}\n\
         func use() {\n\
         \x20 let a: Kind = .custom(1)\n\
         \x20 let b: Kind = .standard(2)\n\
         \x20 let c = Kind.custom(3)\n\
         \x20 consume(kind: .standard(4))\n\
         \x20 consume(kind: .custom(5))\n\
         }\n");
    unlinked(&rows, 4, "custom", "constructor");
    unlinked(&rows, 8, "custom", "constructor");
    links(&rows, 9, "standard", "Kind.standard@4");
    unlinked(&rows, 10, "custom", "constructor");
    // The parameter's type says whose member `.standard` is.
    links(&rows, 11, "standard", "Kind.standard@4");
    unlinked(&rows, 12, "custom", "constructor");
}

#[test]
fn an_implicit_member_without_a_stated_type_is_unknown() {
    let rows = one(
        "enum Kind { static func make() -> Kind { fatalError() } }\n\
         func use(x: Int) {\n\
         \x20 elsewhere(.make())\n\
         \x20 elsewhere(.make(x))\n\
         \x20 elsewhere(.absent())\n\
         \x20 elsewhere(.absent(x))\n\
         }\n",
    );
    unlinked(&rows, 3, "make", "unknown");
    unlinked(&rows, 4, "make", "unknown");
    // Nothing in the repository goes by the name, whatever the type is.
    unlinked(&rows, 5, "absent", "external");
    unlinked(&rows, 6, "absent", "external");
}

#[test]
fn self_names_the_enclosing_type_in_a_path() {
    let rows = one("struct Item { func run() {} }\n\
         struct Box {\n\
         \x20 typealias Element = Item\n\
         \x20 struct Slot { func fill() {} }\n\
         \x20 func use(e: Self.Element, s: Self.Slot) {\n\
         \x20   e.run()\n\
         \x20   s.fill()\n\
         \x20 }\n\
         }\n");
    links(&rows, 6, "run", "Item.run@1");
    links(&rows, 7, "fill", "Box.Slot.fill@4");
}

#[test]
fn extensions_of_library_types_are_reached_through_the_type() {
    let rows = one("extension String {\n\
         \x20 func shout() -> String { self }\n\
         }\n\
         extension Sequence {\n\
         \x20 func total() -> Int { 0 }\n\
         }\n\
         extension Collection {\n\
         \x20 func middle() -> Int { total() }\n\
         }\n\
         func use(text: String, items: [Int]) {\n\
         \x20 _ = text.shout()\n\
         \x20 _ = \"literal\".shout().shout()\n\
         \x20 _ = items.total()\n\
         \x20 _ = items.middle()\n\
         \x20 _ = text.total()\n\
         \x20 _ = items.count.shout()\n\
         }\n");
    links(&rows, 11, "shout", "String.shout@2");
    let literal: Vec<&Row> = rows.iter().filter(|r| r.line == 12).collect();
    assert_eq!(literal.len(), 2);
    assert!(literal.iter().all(|r| r.target.is_some()), "{literal:#?}");
    // An array is a sequence and a collection.
    links(&rows, 13, "total", "Sequence.total@5");
    links(&rows, 14, "middle", "Collection.middle@8");
    // Inside the `Collection` extension, `self` is a sequence too.
    links(&rows, 8, "total", "Sequence.total@5");
    links(&rows, 15, "total", "Sequence.total@5");
    // An `Int` is not a `String`.
    unlinked(&rows, 16, "shout", "unknown");
}

#[test]
fn a_library_call_is_external_only_when_no_extension_could_add_it() {
    let rows = one("struct Item { func map() {} }\n\
         extension ArraySlice { func tail() {} }\n\
         func use(items: [Int]) {\n\
         \x20 _ = items.map { $0 }\n\
         \x20 items.dropFirst().tail()\n\
         \x20 items.vanish()\n\
         }\n");
    // Only a type of the repository has a `map`: an array's is the library's.
    unlinked(&rows, 4, "map", "external");
    // The index takes `dropFirst()` for an array, and an extension of some
    // library type does add `tail`: it cannot say the call leaves the
    // repository.
    unlinked(&rows, 5, "tail", "unknown");
    unlinked(&rows, 6, "vanish", "external");
}

// ---------------------------------------------------------------------------
// Closures and patterns
// ---------------------------------------------------------------------------

#[test]
fn closure_parameters_take_the_element_or_the_declared_parameter_type() {
    let rows = one("struct Item { func run() {}\n  var children: [Item] }\n\
         struct Tree {\n\
         \x20 func visit(_ body: (Item) -> Void) {}\n\
         \x20 func pairs(_ body: (Item, Int) -> Void) {}\n\
         }\n\
         func use(items: [Item], tree: Tree, table: [String: Item]) {\n\
         \x20 items.forEach { $0.run() }\n\
         \x20 _ = items.map { item in item.run() }\n\
         \x20 _ = items.filter { $0.children.isEmpty }.first?.run()\n\
         \x20 tree.visit { $0.run() }\n\
         \x20 tree.visit { node in node.run() }\n\
         \x20 tree.pairs { item, _ in item.run() }\n\
         \x20 table.forEach { key, value in value.run() }\n\
         \x20 _ = items.first(where: { $0.children.isEmpty })?.run()\n\
         }\n");
    for line in [8, 9, 10, 11, 12, 13, 14, 15] {
        links(&rows, line, "run", "Item.run@1");
    }
}

#[test]
fn enum_payloads_bound_by_a_pattern_have_the_declared_type() {
    let rows = one("struct Item { func run() {} }\n\
         enum Slot {\n\
         \x20 case empty\n\
         \x20 case full(Item, count: Int)\n\
         }\n\
         func use(slot: Slot) {\n\
         \x20 switch slot {\n\
         \x20 case .full(let item, _): item.run()\n\
         \x20 case .empty: break\n\
         \x20 }\n\
         \x20 if case let .full(item, _) = slot { item.run() }\n\
         \x20 guard case .full(let found, count: _) = slot else { return }\n\
         \x20 found.run()\n\
         }\n");
    links(&rows, 8, "run", "Item.run@1");
    links(&rows, 11, "run", "Item.run@1");
    links(&rows, 13, "run", "Item.run@1");
}

#[test]
fn an_optional_matched_with_some_binds_what_it_wraps() {
    let rows = one("struct Item { func run() {} }\n\
         func use(maybe: Item?) {\n\
         \x20 switch maybe {\n\
         \x20 case .some(let item): item.run()\n\
         \x20 case .none: break\n\
         \x20 }\n\
         }\n");
    links(&rows, 4, "run", "Item.run@1");
}

#[test]
fn elements_of_a_tuple_take_the_types_of_the_tuple_expected() {
    let rows = one("struct Origin { init(index: Int) {} }\n\
         func pair() -> (Origin, String) {\n\
         \x20 return (.init(index: 1), \"x\")\n\
         }\n\
         func maybe() -> (Origin, String)? { (.init(index: 2), \"y\") }\n");
    links(&rows, 3, "init", "Origin.init@1");
    links(&rows, 5, "init", "Origin.init@1");
}

#[test]
fn computed_properties_and_accessors_are_callers_and_have_types() {
    let rows = one("struct Item { func run() {} }\n\
         func helper() {}\n\
         struct Box {\n\
         \x20 var item: Item { helper(); return Item() }\n\
         \x20 var count: Int {\n\
         \x20   get { helper(); return 0 }\n\
         \x20   set { helper() }\n\
         \x20 }\n\
         \x20 var watched = 0 { didSet { helper() } }\n\
         \x20 subscript(i: Int) -> Item { helper(); return Item() }\n\
         \x20 func use() {\n\
         \x20   item.run()\n\
         \x20   self[0].run()\n\
         \x20 }\n\
         }\n");
    assert_eq!(row(&rows, "a.swift", 4, "helper").caller, "Box.item");
    assert_eq!(row(&rows, "a.swift", 6, "helper").caller, "Box.count");
    assert_eq!(row(&rows, "a.swift", 7, "helper").caller, "Box.count.set");
    assert_eq!(
        row(&rows, "a.swift", 9, "helper").caller,
        "Box.watched.didSet"
    );
    assert_eq!(row(&rows, "a.swift", 10, "helper").caller, "Box.subscript");
    links(&rows, 4, "helper", "helper@2");
    // A computed property is read, and its type is the receiver's.
    links(&rows, 12, "run", "Item.run@1");
    links(&rows, 13, "run", "Item.run@1");
}
