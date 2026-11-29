//! Rust call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a small crate written to a temp dir and checks which
//! definition each call site was linked to — or that it was left unlinked
//! with an honest label. The first tests pin regressions that the old
//! name-matching resolver got wrong (a `Vec::new()` call linked to an
//! unrelated `new` in the repository).

use std::fs;
use std::path::Path;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::pipeline::run_full_pipeline;

/// One call site after resolution.
#[derive(Debug, Clone)]
struct Call {
    file: String,
    line: u32,
    name: String,
    caller: String,
    /// `path:qualified_name` of the linked definition.
    target: Option<String>,
    resolution: String,
}

fn index(files: &[(&str, &str)]) -> Vec<Call> {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    calls_of(dir.path())
}

fn calls_of(root: &Path) -> Vec<Call> {
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, root, &RepoConfig::default()).expect("pipeline");
    let mut stmt = db
        .conn()
        .prepare(
            "SELECT f.path, c.line, c.callee_name, caller.qualified_name,
                    tf.path, target.qualified_name, c.resolution
             FROM calls c
             JOIN files f ON f.id = c.file_id
             JOIN symbols caller ON caller.id = c.caller_symbol_id
             LEFT JOIN symbols target ON target.id = c.callee_symbol_id
             LEFT JOIN files tf ON tf.id = target.file_id
             ORDER BY f.path, c.line, c.id",
        )
        .unwrap();
    let rows = stmt
        .query_map([], |row| {
            let target_path: Option<String> = row.get(4)?;
            let target_name: Option<String> = row.get(5)?;
            Ok(Call {
                file: row.get(0)?,
                line: row.get(1)?,
                name: row.get(2)?,
                caller: row.get(3)?,
                target: target_path
                    .zip(target_name)
                    .map(|(p, n)| format!("{p}:{n}")),
                resolution: row.get(6)?,
            })
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// The single call to `name` on `line` of `file`.
fn call<'a>(calls: &'a [Call], file: &str, line: u32, name: &str) -> &'a Call {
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

fn assert_target(calls: &[Call], file: &str, line: u32, name: &str, target: &str) {
    let c = call(calls, file, line, name);
    assert_eq!(
        c.target.as_deref(),
        Some(target),
        "{file}:{line} `{name}` should link to {target}; got {c:?}"
    );
}

fn assert_unlinked(calls: &[Call], file: &str, line: u32, name: &str, resolution: &str) {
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

// ---------------------------------------------------------------------------
// Regressions of the name-matching resolver
// ---------------------------------------------------------------------------

#[test]
fn std_constructor_is_not_linked_to_a_repository_new() {
    // `Vec::new()` used to be reduced to `new` and linked to whichever
    // `new` the repository defined.
    let calls = index(&[(
        "src/lib.rs",
        "pub struct CallGraph { nodes: Vec<u32> }\n\
         impl CallGraph {\n\
         \x20   pub fn new() -> Self {\n\
         \x20       CallGraph { nodes: Vec::new() }\n\
         \x20   }\n\
         }\n\
         pub fn build() -> CallGraph {\n\
         \x20   let names: Vec<String> = Vec::new();\n\
         \x20   let _ = names;\n\
         \x20   CallGraph::new()\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 4, "new", "external");
    assert_unlinked(&calls, "src/lib.rs", 8, "new", "external");
    assert_target(&calls, "src/lib.rs", 10, "new", "src/lib.rs:CallGraph::new");
}

#[test]
fn qualified_call_picks_the_named_type_among_several_new() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct A;\n\
         pub struct B;\n\
         impl A { pub fn new() -> A { A } }\n\
         impl B { pub fn new() -> B { B } }\n\
         pub fn make() {\n\
         \x20   let _a = A::new();\n\
         \x20   let _b = B::new();\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 6, "new", "src/lib.rs:A::new");
    assert_target(&calls, "src/lib.rs", 7, "new", "src/lib.rs:B::new");
}

#[test]
fn caller_is_the_enclosing_function_not_the_last_one_with_that_name() {
    // Two `new` functions in one file: calls inside the first used to be
    // attributed to the second, because callers were looked up by name.
    let calls = index(&[(
        "src/lib.rs",
        "pub struct A;\n\
         pub struct B;\n\
         fn helper_a() {}\n\
         fn helper_b() {}\n\
         impl A { pub fn new() -> A { helper_a(); A } }\n\
         impl B { pub fn new() -> B { helper_b(); B } }\n",
    )]);
    assert_eq!(call(&calls, "src/lib.rs", 5, "helper_a").caller, "A::new");
    assert_eq!(call(&calls, "src/lib.rs", 6, "helper_b").caller, "B::new");
}

#[test]
fn method_call_on_unknown_receiver_is_not_linked_by_name() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Store;\n\
         impl Store { pub fn get(&self, _k: u32) -> u32 { 0 } }\n\
         pub fn read(map: &std::collections::HashMap<u32, u32>, other: impl Sized) -> u32 {\n\
         \x20   let _ = other;\n\
         \x20   *map.get(&1).unwrap()\n\
         }\n\
         pub fn opaque(x: &dyn std::any::Any) {\n\
         \x20   let y = x.downcast_ref::<u8>();\n\
         \x20   let _ = y;\n\
         }\n",
    )]);
    // `HashMap::get` is not `Store::get`.
    assert_unlinked(&calls, "src/lib.rs", 5, "get", "external");
}

// ---------------------------------------------------------------------------
// Receiver types
// ---------------------------------------------------------------------------

#[test]
fn receiver_type_from_self_fields_params_and_lets() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Db;\n\
         impl Db {\n\
         \x20   pub fn open() -> Db { Db }\n\
         \x20   pub fn query(&self) -> Row { Row }\n\
         }\n\
         pub struct Row;\n\
         impl Row { pub fn id(&self) -> u32 { 1 } }\n\
         pub struct App { db: Db }\n\
         impl App {\n\
         \x20   pub fn run(&self) -> u32 { self.step() }\n\
         \x20   fn step(&self) -> u32 { self.db.query().id() }\n\
         }\n\
         pub fn with_param(db: &Db) -> u32 { db.query().id() }\n\
         pub fn with_let() -> u32 {\n\
         \x20   let db = Db::open();\n\
         \x20   let row: Row = db.query();\n\
         \x20   row.id()\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 10, "step", "src/lib.rs:App::step");
    assert_target(&calls, "src/lib.rs", 11, "query", "src/lib.rs:Db::query");
    assert_target(&calls, "src/lib.rs", 11, "id", "src/lib.rs:Row::id");
    assert_target(&calls, "src/lib.rs", 13, "query", "src/lib.rs:Db::query");
    assert_target(&calls, "src/lib.rs", 13, "id", "src/lib.rs:Row::id");
    assert_target(&calls, "src/lib.rs", 16, "query", "src/lib.rs:Db::query");
    assert_target(&calls, "src/lib.rs", 17, "id", "src/lib.rs:Row::id");
}

#[test]
fn receiver_through_option_result_and_iteration() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Item;\n\
         impl Item { pub fn name(&self) -> String { String::new() } }\n\
         pub struct Bag { items: Vec<Item>, first: Option<Item> }\n\
         pub fn load() -> Result<Bag, String> { Err(String::new()) }\n\
         pub fn names() -> Result<(), String> {\n\
         \x20   let bag = load()?;\n\
         \x20   for item in &bag.items { item.name(); }\n\
         \x20   if let Some(first) = &bag.first { first.name(); }\n\
         \x20   bag.items.iter().for_each(|i| { i.name(); });\n\
         \x20   bag.first.unwrap().name();\n\
         \x20   Ok(())\n\
         }\n",
    )]);
    for line in [7, 8, 9, 10] {
        assert_target(&calls, "src/lib.rs", line, "name", "src/lib.rs:Item::name");
    }
}

#[test]
fn trait_bound_resolves_to_the_trait_method() {
    let calls = index(&[(
        "src/lib.rs",
        "pub trait Sink { fn begin(&mut self) -> bool; fn finish(&mut self) {} }\n\
         pub struct Null;\n\
         impl Sink for Null { fn begin(&mut self) -> bool { true } }\n\
         pub fn drive<S: Sink>(mut sink: S) { sink.begin(); sink.finish(); }\n\
         pub fn drive_dyn(sink: &mut dyn Sink) { sink.begin(); }\n\
         pub fn drive_concrete(mut sink: Null) { sink.begin(); sink.finish(); }\n",
    )]);
    // Through a bound, the compiler names the trait's declaration.
    assert_target(&calls, "src/lib.rs", 4, "begin", "src/lib.rs:Sink::begin");
    assert_target(&calls, "src/lib.rs", 4, "finish", "src/lib.rs:Sink::finish");
    assert_target(&calls, "src/lib.rs", 5, "begin", "src/lib.rs:Sink::begin");
    // On a concrete type, the implementation; a default method stays the trait's.
    assert_target(&calls, "src/lib.rs", 6, "begin", "src/lib.rs:Null::begin");
    assert_target(&calls, "src/lib.rs", 6, "finish", "src/lib.rs:Sink::finish");
}

#[test]
fn forwarding_impl_for_box_calls_the_trait_not_itself() {
    let calls = index(&[(
        "src/lib.rs",
        "pub trait Sink { fn matched(&mut self) -> bool; }\n\
         impl<S: Sink + ?Sized> Sink for Box<S> {\n\
         \x20   fn matched(&mut self) -> bool { (**self).matched() }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        3,
        "matched",
        "src/lib.rs:Sink::matched",
    );
}

#[test]
fn blanket_impl_method_is_not_linked_for_unrelated_receivers() {
    let calls = index(&[(
        "src/lib.rs",
        "pub trait Sink { fn matched(&mut self) -> bool; }\n\
         impl<'a, S: Sink + ?Sized> Sink for &'a mut S {\n\
         \x20   fn matched(&mut self) -> bool { (**self).matched() }\n\
         }\n\
         pub struct Gitignore;\n\
         impl Gitignore { pub fn matched(&self) -> bool { false } }\n\
         pub struct Dir { ignores: std::sync::Arc<Vec<Gitignore>> }\n\
         impl Dir {\n\
         \x20   pub fn any(&self) -> bool {\n\
         \x20       for gi in self.ignores.iter().rev() {\n\
         \x20           if gi.matched() { return true; }\n\
         \x20       }\n\
         \x20       false\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        3,
        "matched",
        "src/lib.rs:Sink::matched",
    );
    assert_target(
        &calls,
        "src/lib.rs",
        11,
        "matched",
        "src/lib.rs:Gitignore::matched",
    );
}

#[test]
fn std_trait_method_on_a_box_is_not_forwarded_to_the_contents() {
    // `Box<T>: Clone` — `boxed.clone()` runs `Box::clone`, not `T::clone`.
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Error;\n\
         impl Clone for Error { fn clone(&self) -> Error { Error } }\n\
         impl Error { pub fn code(&self) -> u32 { 1 } }\n\
         pub struct Wrapper { err: Box<Error> }\n\
         impl Wrapper {\n\
         \x20   pub fn dup(&self) -> Box<Error> { self.err.clone() }\n\
         \x20   pub fn code(&self) -> u32 { self.err.code() }\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 6, "clone", "external");
    assert_target(&calls, "src/lib.rs", 7, "code", "src/lib.rs:Error::code");
}

#[test]
fn iterator_item_type_flows_from_the_return_type() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Haystack;\n\
         impl Haystack { pub fn path(&self) -> u32 { 1 } }\n\
         pub fn sorted() -> Box<dyn Iterator<Item = Haystack>> { Box::new(std::iter::empty()) }\n\
         pub fn each() -> impl Iterator<Item = Haystack> { std::iter::empty() }\n\
         pub fn run() {\n\
         \x20   for haystack in sorted() { haystack.path(); }\n\
         \x20   for haystack in each() { haystack.path(); }\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 6, "path", "src/lib.rs:Haystack::path");
    assert_target(&calls, "src/lib.rs", 7, "path", "src/lib.rs:Haystack::path");
}

#[test]
fn derived_default_gives_the_type_itself() {
    let calls = index(&[(
        "src/lib.rs",
        "#[derive(Default)]\n\
         pub struct Builder;\n\
         impl Builder { pub fn push(&mut self) {} }\n\
         pub fn run() {\n\
         \x20   let mut b = Builder::default();\n\
         \x20   b.push();\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 5, "default", "external");
    assert_target(&calls, "src/lib.rs", 6, "push", "src/lib.rs:Builder::push");
}

#[test]
fn associated_type_of_the_receiver_is_followed() {
    let calls = index(&[(
        "src/lib.rs",
        "pub trait Matcher {\n\
         \x20   type Captures: Captures;\n\
         \x20   fn new_captures(&self) -> Result<Self::Captures, ()>;\n\
         }\n\
         pub trait Captures { fn get(&self, i: usize) -> Option<usize>; }\n\
         pub struct RegexMatcher;\n\
         pub struct RegexCaptures;\n\
         impl Captures for RegexCaptures { fn get(&self, _i: usize) -> Option<usize> { None } }\n\
         impl Matcher for RegexMatcher {\n\
         \x20   type Captures = RegexCaptures;\n\
         \x20   fn new_captures(&self) -> Result<RegexCaptures, ()> { Ok(RegexCaptures) }\n\
         }\n\
         fn matcher(_p: &str) -> RegexMatcher { RegexMatcher }\n\
         pub fn concrete() {\n\
         \x20   let matcher = matcher(\"a\");\n\
         \x20   let caps = matcher.new_captures().unwrap();\n\
         \x20   caps.get(0);\n\
         }\n\
         pub fn generic<M: Matcher>(m: &M) {\n\
         \x20   let caps = m.new_captures().unwrap();\n\
         \x20   caps.get(0);\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 15, "matcher", "src/lib.rs:matcher");
    assert_target(
        &calls,
        "src/lib.rs",
        17,
        "get",
        "src/lib.rs:RegexCaptures::get",
    );
    // Through the bound `Captures: Captures`, the trait's declaration.
    assert_target(&calls, "src/lib.rs", 21, "get", "src/lib.rs:Captures::get");
}

// ---------------------------------------------------------------------------
// Scopes, modules and imports
// ---------------------------------------------------------------------------

#[test]
fn use_inside_a_function_shadows_the_module_item() {
    let calls = index(&[(
        "src/lib.rs",
        "pub fn symlink(src: &str, dst: &str) {\n\
         \x20   use std::os::unix::fs::symlink;\n\
         \x20   symlink(src, dst).unwrap();\n\
         }\n\
         pub fn outer() { symlink(\"a\", \"b\"); }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 3, "symlink", "external");
    assert_target(&calls, "src/lib.rs", 5, "symlink", "src/lib.rs:symlink");
}

#[test]
fn paths_resolve_through_modules_uses_and_reexports() {
    let calls = index(&[
        (
            "src/lib.rs",
            "pub mod db;\n\
             pub mod util;\n\
             pub use crate::util::helpers::tidy;\n\
             use crate::db::Database;\n\
             pub fn run() {\n\
             \x20   let d = Database::open();\n\
             \x20   d.close();\n\
             \x20   crate::util::helpers::tidy();\n\
             \x20   util::top();\n\
             \x20   tidy();\n\
             }\n",
        ),
        (
            "src/db.rs",
            "pub struct Database;\n\
             impl Database {\n\
             \x20   pub fn open() -> Self { super::util::top(); Database }\n\
             \x20   pub fn close(&self) {}\n\
             }\n",
        ),
        (
            "src/util/mod.rs",
            "pub mod helpers;\n\
             pub fn top() { helpers::tidy(); }\n",
        ),
        ("src/util/helpers.rs", "pub fn tidy() {}\n"),
    ]);
    assert_target(&calls, "src/lib.rs", 6, "open", "src/db.rs:Database::open");
    assert_target(
        &calls,
        "src/lib.rs",
        7,
        "close",
        "src/db.rs:Database::close",
    );
    assert_target(&calls, "src/lib.rs", 8, "tidy", "src/util/helpers.rs:tidy");
    assert_target(&calls, "src/lib.rs", 9, "top", "src/util/mod.rs:top");
    assert_target(&calls, "src/lib.rs", 10, "tidy", "src/util/helpers.rs:tidy");
    assert_target(&calls, "src/db.rs", 3, "top", "src/util/mod.rs:top");
    assert_target(
        &calls,
        "src/util/mod.rs",
        2,
        "tidy",
        "src/util/helpers.rs:tidy",
    );
}

#[test]
fn test_module_sees_parent_items_through_a_glob() {
    let calls = index(&[(
        "src/lib.rs",
        "pub fn greet() -> u32 { 1 }\n\
         #[cfg(test)]\n\
         mod tests {\n\
         \x20   use super::*;\n\
         \x20   #[test]\n\
         \x20   fn greets() { assert_eq!(greet(), 1); }\n\
         }\n",
    )]);
    let c = call(&calls, "src/lib.rs", 6, "greet");
    assert_eq!(c.target.as_deref(), Some("src/lib.rs:greet"));
    assert_eq!(c.caller, "tests::greets");
}

#[test]
fn cfg_duplicates_are_ambiguous_not_guessed() {
    let calls = index(&[(
        "src/lib.rs",
        "#[cfg(unix)]\n\
         pub fn link() {}\n\
         #[cfg(windows)]\n\
         pub fn link() {}\n\
         pub fn run() { link(); }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 5, "link", "ambiguous");
}

#[test]
fn calls_inside_macro_arguments_are_found_where_they_are_written() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Row;\n\
         impl Row { pub fn id(&self) -> u32 { 1 } }\n\
         pub fn make() -> Row { Row }\n\
         pub fn check() {\n\
         \x20   let row = make();\n\
         \x20   assert_eq!(\n\
         \x20       row.id(),\n\
         \x20       make().id()\n\
         \x20   );\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 7, "id", "src/lib.rs:Row::id");
    assert_target(&calls, "src/lib.rs", 8, "make", "src/lib.rs:make");
    assert_target(&calls, "src/lib.rs", 8, "id", "src/lib.rs:Row::id");
}

#[test]
fn function_generated_by_a_macro_owns_the_calls_in_its_body() {
    // `rgtest!(name, |…| { … })` expands to `fn name() { … }`; the calls in
    // the closure belong to that function, not to the module.
    let calls = index(&[
        (
            "tests/tests.rs",
            "#[macro_use]\n\
             mod macros;\n\
             mod feature;\n\
             pub fn setup() {}\n",
        ),
        (
            "tests/macros.rs",
            "#[macro_export]\n\
             macro_rules! rgtest {\n\
             \x20   ($name:ident, $fun:expr) => {\n\
             \x20       #[test]\n\
             \x20       fn $name() {\n\
             \x20           let f: fn() = $fun;\n\
             \x20           f();\n\
             \x20       }\n\
             \x20   };\n\
             }\n",
        ),
        (
            "tests/feature.rs",
            "rgtest!(f1_basic, || {\n\
             \x20   crate::setup();\n\
             });\n\
             rgtest!(f2_other, || {\n\
             \x20   crate::setup();\n\
             });\n",
        ),
    ]);
    assert_eq!(
        call(&calls, "tests/feature.rs", 2, "setup").caller,
        "f1_basic"
    );
    assert_eq!(
        call(&calls, "tests/feature.rs", 5, "setup").caller,
        "f2_other"
    );
    assert_target(
        &calls,
        "tests/feature.rs",
        2,
        "setup",
        "tests/tests.rs:setup",
    );
}
