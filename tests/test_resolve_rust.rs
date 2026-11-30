//! Rust call resolution: every linked edge must rest on evidence.
//!
//! Each test indexes a small crate written to a temp dir and checks which
//! definition each call site was linked to — or that it was left unlinked
//! with an honest label. The first tests pin regressions that the old
//! name-matching resolver got wrong (a `Vec::new()` call linked to an
//! unrelated `new` in the repository).

mod common;

use common::{assert_target, assert_unlinked, call, index};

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

/// A repository trait implemented for every type its bound admits
/// (`impl<T: AsRef<Path>> Simplified for T`) gives a method to outside types
/// too. Where the trait is in scope, a call on such a type runs it; where it
/// is not, the call cannot be to it.
#[test]
fn a_blanket_trait_method_on_an_outside_type_is_linked_where_the_trait_is_in_scope() {
    let calls = index(&[
        (
            "src/lib.rs",
            "pub mod fs;\npub mod app;\npub mod other;\npub mod matcher;\npub mod search;\n",
        ),
        (
            "src/matcher.rs",
            "pub trait Matcher { fn find_at(&self) -> u32; }\n\
             impl<'a, M: Matcher + ?Sized> Matcher for &'a M {\n\
             \x20   fn find_at(&self) -> u32 { (**self).find_at() }\n\
             }\n",
        ),
        (
            "src/search.rs",
            "use crate::fs::Simplified;\n\
             use crate::matcher::Matcher;\n\
             pub fn go(re: regex::Regex, url: url::Url) -> u32 {\n\
             \x20   let _ = url.user_display();\n\
             \x20   re.find_at()\n\
             }\n",
        ),
        (
            "src/fs.rs",
            "use std::path::Path;\n\
             pub trait Simplified { fn user_display(&self) -> String; }\n\
             impl<T: AsRef<Path>> Simplified for T {\n\
             \x20   fn user_display(&self) -> String { String::new() }\n\
             }\n",
        ),
        (
            "src/app.rs",
            "use std::path::PathBuf;\n\
             use crate::fs::Simplified;\n\
             pub fn show(path: PathBuf) -> String {\n\
             \x20   path.user_display()\n\
             }\n",
        ),
        (
            "src/other.rs",
            "use std::path::PathBuf;\n\
             pub fn show(path: PathBuf) -> String {\n\
             \x20   path.user_display()\n\
             }\n",
        ),
    ]);
    let linked = call(&calls, "src/app.rs", 4, "user_display");
    assert_eq!(
        linked
            .target
            .as_deref()
            .map(|t| t.split(':').next().unwrap_or_default()),
        Some("src/fs.rs"),
        "{linked:?}"
    );
    assert!(
        linked
            .target
            .as_deref()
            .is_some_and(|t| t.ends_with("user_display")),
        "{linked:?}"
    );
    assert_unlinked(&calls, "src/other.rs", 3, "user_display", "external");
    // A type from another crate may have a method of that name of its own,
    // which Rust prefers to a trait's; nothing here says it has not.
    assert_unlinked(&calls, "src/search.rs", 4, "user_display", "external");
    // `impl Matcher for &M` is for references to matchers, not every type.
    assert_unlinked(&calls, "src/search.rs", 5, "find_at", "external");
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

/// A trait implemented for an alias of an outside type is implemented for
/// that type: `impl RequestExt for Request`, with `Request` an alias of
/// `http::Request<Body>`, gives `extract` to every such request.
#[test]
fn methods_implemented_for_an_alias_of_an_outside_type_are_found() {
    let calls = index(&[(
        "src/lib.rs",
        "pub type Request<T = u8> = http::Request<T>;\n\
         pub trait RequestExt { fn extract(self) -> u32; }\n\
         impl RequestExt for Request { fn extract(self) -> u32 { 1 } }\n\
         pub fn handle(req: Request) -> u32 {\n\
         \x20   req.extract()\n\
         }\n\
         pub fn direct(req: http::Request<u8>) -> u32 {\n\
         \x20   req.extract()\n\
         }\n",
    )]);
    for line in [5, 8] {
        let c = call(&calls, "src/lib.rs", line, "extract");
        assert!(
            c.target
                .as_deref()
                .is_some_and(|t| t.starts_with("src/lib.rs:") && t.ends_with("extract")),
            "line {line}: {c:?}"
        );
    }
}

/// A glob re-export (`pub use module::*`) passes on what the module makes
/// public, not what it imports for its own use: a private
/// `use pep::Requirement;` in one module does not make `crate::Requirement`
/// that type. A child module's `use super::*` still sees its parent's
/// private imports.
#[test]
fn a_glob_re_export_passes_on_public_names_not_private_imports() {
    let calls = index(&[
        (
            "src/lib.rs",
            "pub mod pep;\nmod metadata;\nmod requirement;\npub use crate::metadata::*;\npub use crate::requirement::*;\npub mod lock;\n",
        ),
        (
            "src/pep.rs",
            "pub struct Requirement;\nimpl Requirement { pub fn parse(&self) -> u32 { 0 } }\n",
        ),
        (
            "src/requirement.rs",
            "pub struct Requirement;\nimpl Requirement { pub fn relative_to(&self) -> u32 { 1 } }\n",
        ),
        (
            "src/metadata.rs",
            "use crate::pep::Requirement;\n\
             pub fn first(r: &Requirement) -> u32 { r.parse() }\n\
             #[cfg(test)]\n\
             mod tests {\n\
             \x20   use super::*;\n\
             \x20   fn check(r: Requirement) -> u32 { r.parse() }\n\
             }\n",
        ),
        (
            "src/lock.rs",
            "use crate::Requirement;\npub fn go(r: Requirement) -> u32 {\n    r.relative_to()\n}\n",
        ),
    ]);
    assert_target(
        &calls,
        "src/lock.rs",
        3,
        "relative_to",
        "src/requirement.rs:Requirement::relative_to",
    );
    assert_target(
        &calls,
        "src/metadata.rs",
        6,
        "parse",
        "src/pep.rs:Requirement::parse",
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

/// A `macro_rules!` macro whose every rule expands to one expression gives
/// that expression's value: `kit::context!(…)` is what
/// `$crate::Context::new(…)` returns, with `$crate` the macro's own crate.
#[test]
fn a_value_made_by_a_macro_has_the_type_of_its_expansion() {
    let calls = index(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
        (
            "crates/kit/Cargo.toml",
            "[package]\nname = \"kit\"\nversion = \"0.1.0\"\n",
        ),
        (
            "crates/kit/src/lib.rs",
            "pub struct Context;\n\
             impl Context {\n\
             \x20   pub fn new(_v: &str) -> Self { Context }\n\
             \x20   pub fn run(&self) -> u32 { 1 }\n\
             }\n\
             #[macro_export]\n\
             macro_rules! context {\n\
             \x20   ($v:expr) => {\n\
             \x20       $crate::Context::new($v)\n\
             \x20   };\n\
             }\n",
        ),
        (
            "crates/app/Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nkit = { path = \"../kit\" }\n",
        ),
        (
            "crates/app/src/lib.rs",
            "pub fn go() -> u32 {\n\
             \x20   let context = kit::context!(\"3.12\");\n\
             \x20   context.run()\n\
             }\n\
             pub fn direct() -> u32 {\n\
             \x20   kit::context!(\"3.13\").run()\n\
             }\n",
        ),
    ]);
    assert_target(
        &calls,
        "crates/app/src/lib.rs",
        3,
        "run",
        "crates/kit/src/lib.rs:Context::run",
    );
    assert_target(
        &calls,
        "crates/app/src/lib.rs",
        6,
        "run",
        "crates/kit/src/lib.rs:Context::run",
    );
}

/// No value is read from a macro whose rules expand to different things,
/// nor from one that hands back what it is given.
#[test]
fn a_macro_value_that_depends_on_the_rule_or_the_argument_is_not_assumed() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct A;\n\
         impl A { pub fn new() -> A { A } pub fn run(&self) -> u32 { 1 } }\n\
         pub struct B;\n\
         impl B { pub fn new() -> B { B } pub fn run(&self) -> u32 { 2 } }\n\
         macro_rules! make { (a) => { A::new() }; (b) => { B::new() }; }\n\
         macro_rules! same { ($x:expr) => { $x }; }\n\
         pub fn go() -> u32 {\n\
         \x20   let x = make!(a);\n\
         \x20   let y = same!(A::new());\n\
         \x20   x.run()\n\
         \x20       + y.run()\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 10, "run", "unknown");
    assert_unlinked(&calls, "src/lib.rs", 11, "run", "unknown");
}

/// A function passed along instead of called is still used, and is linked
/// where it is named: `.map(identity)`, `.map(Row::key)`. A parameter or a
/// capitalised name (a type, a variant, a constant) is not.
#[test]
fn a_function_passed_as_a_value_is_linked_where_it_is_named() {
    let calls = index(&[(
        "src/lib.rs",
        "fn identity(x: u32) -> u32 { x }\n\
         pub struct Row;\n\
         impl Row {\n\
         \x20   fn key(&self) -> u32 { 1 }\n\
         \x20   pub fn keys(rows: &[Row]) -> Vec<u32> { rows.iter().map(Row::key).collect() }\n\
         }\n\
         pub fn run(items: Vec<u32>) -> Vec<u32> {\n\
         \x20   items.into_iter().map(identity).collect()\n\
         }\n\
         pub fn apply(identity: fn(u32) -> u32, x: u32) -> u32 {\n\
         \x20   Some(x).map(identity).unwrap_or(0)\n\
         }\n\
         pub fn wrap(x: u32) -> Option<Option<u32>> { Some(x).map(Some) }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 8, "identity", "src/lib.rs:identity");
    assert_eq!(call(&calls, "src/lib.rs", 8, "identity").caller, "run");
    assert_target(&calls, "src/lib.rs", 5, "key", "src/lib.rs:Row::key");
    assert!(
        !calls.iter().any(|c| c.line == 11 && c.name == "identity"),
        "a parameter is not the function it shadows: {calls:#?}"
    );
    // The one `Some` on line 13 is the call, not the value passed to `map`.
    call(&calls, "src/lib.rs", 13, "Some");
}

/// One macro argument that is no expression, such as an inline snapshot
/// (`@"…"`) after the value it checks, does not hide the others: each is
/// read on its own.
#[test]
fn macro_arguments_beside_one_that_is_no_expression_are_read() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Ctx;\n\
         impl Ctx { pub fn filters(&self) -> u32 { 1 } pub fn run(&self) -> u32 { 2 } }\n\
         pub fn check(ctx: &Ctx) {\n\
         \x20   snapshot!(ctx.filters(), ctx\n\
         \x20       .run(), @\"\n\
         \x20   exit_code: 0 (success)\n\
         \x20   ----- stdout -----\n\
         \x20   member\n\
         \n\
         \x20   ----- stderr -----\n\
         \x20   DEBUG Found workspace root: [TEMP_DIR]/\n\
         \x20   TRACE Discovering workspace members for: [TEMP_DIR]/\n\
         \x20   TRACE Processing workspace member: packages/member\n\
         \x20   DEBUG Adding discovered workspace member: [TEMP_DIR]/packages/member\n\
         \x20   \");\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        4,
        "filters",
        "src/lib.rs:Ctx::filters",
    );
    assert_target(&calls, "src/lib.rs", 5, "run", "src/lib.rs:Ctx::run");
    // Nothing is read from the snapshot's text.
    assert!(
        calls.iter().all(|c| c.line == 4 || c.line == 5),
        "no call outside the arguments: {calls:#?}"
    );
}

/// Arms of `select!` (`pattern = future => handler`) hold two expressions,
/// the future and the handler, and the calls in both are read.
#[test]
fn calls_in_the_arms_of_a_select_are_read() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Socket;\n\
         impl Socket { pub async fn recv(&mut self) -> u32 { 1 } pub async fn send(&mut self, _m: u32) {} }\n\
         pub fn handle(_m: u32) {}\n\
         pub async fn pump(ws: &mut Socket, other: &mut Socket) {\n\
         \x20   tokio::select! {\n\
         \x20       res = ws.recv() => {\n\
         \x20           handle(res);\n\
         \x20       }\n\
         \x20       msg = other.recv() => ws.send(msg).await,\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 6, "recv", "src/lib.rs:Socket::recv");
    assert_target(&calls, "src/lib.rs", 7, "handle", "src/lib.rs:handle");
    assert_target(&calls, "src/lib.rs", 9, "recv", "src/lib.rs:Socket::recv");
    assert_target(&calls, "src/lib.rs", 9, "send", "src/lib.rs:Socket::send");
}

/// A macro in braces that takes an argument list, as `formatdoc! {"…", x}`
/// does, has its arguments read like one in parentheses.
#[test]
fn arguments_of_a_macro_in_braces_are_read() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Url;\n\
         impl Url { pub fn from_path(_p: &str) -> Url { Url } pub fn as_str(&self) -> &str { \"\" } }\n\
         pub fn doc() -> String {\n\
         \x20   formatdoc! {r#\"\n\
         \x20       <!DOCTYPE html>\n\
         \x20       <html>\n\
         \x20         <head>\n\
         \x20           <meta name=\"pypi:repository-version\" content=\"1.1\" />\n\
         \x20         </head>\n\
         \x20         <body>\n\
         \x20           <h1>Links for basic-package</h1>\n\
         \x20           <a\n\
         \x20             href=\"{}#sha256=7b6229db79b5800e4e98a351b5628c1c8a944533a2d428aeeaa7275a30d4ea82\"\n\
         \x20           >\n\
         \x20             basic_package-0.1.0-py3-none-any.whl\n\
         \x20           </a>\n\
         \x20           <a\n\
         \x20             href=\"{}#sha256=af478ff91ec60856c99a540b8df13d756513bebb65bc301fb27e0d1f974532b4\"\n\
         \x20           >\n\
         \x20             basic_package-0.1.0.tar.gz\n\
         \x20           </a>\n\
         \x20         </body>\n\
         \x20       </html>\n\
         \x20   \"#,\n\
         \x20       Url::from_path(\"a\").as_str(),\n\
         \x20       Url::from_path(\"b\").as_str(),\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        25,
        "from_path",
        "src/lib.rs:Url::from_path",
    );
    assert_target(&calls, "src/lib.rs", 25, "as_str", "src/lib.rs:Url::as_str");
    assert_target(
        &calls,
        "src/lib.rs",
        26,
        "from_path",
        "src/lib.rs:Url::from_path",
    );
}

/// `json!` takes JSON with Rust expressions for values: `{ "key": value }`
/// is no Rust expression, so the values are read one by one, in objects
/// and arrays nested to any depth.
#[test]
fn calls_inside_a_json_body_are_found_where_they_are_written() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Score { overall: f64 }\n\
         pub fn num(x: f64) -> f64 { x }\n\
         pub fn label() -> String { String::new() }\n\
         impl Score {\n\
         \x20   pub fn to_json(&self) -> serde_json::Value {\n\
         \x20       serde_json::json!({\n\
         \x20           \"overall\": num(self.overall),\n\
         \x20           \"parts\": [num(1.0), { \"name\": label() }],\n\
         \x20           \"nested\": { \"inner\": num(if self.overall > 0.0 { 1.0 } else { 2.0 }) },\n\
         \x20       })\n\
         \x20   }\n\
         }\n\
         pub fn bare() -> serde_json::Value { json!([num(3.0), label()]) }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 7, "num", "src/lib.rs:num");
    assert_target(&calls, "src/lib.rs", 8, "num", "src/lib.rs:num");
    assert_target(&calls, "src/lib.rs", 8, "label", "src/lib.rs:label");
    assert_target(&calls, "src/lib.rs", 9, "num", "src/lib.rs:num");
    assert_target(&calls, "src/lib.rs", 13, "num", "src/lib.rs:num");
    assert_target(&calls, "src/lib.rs", 13, "label", "src/lib.rs:label");
    // Each call is where it is written, and belongs to the function it is in.
    let in_object = call(&calls, "src/lib.rs", 7, "num");
    assert_eq!(in_object.caller, "Score::to_json");
    let in_array = call(&calls, "src/lib.rs", 13, "label");
    assert_eq!(in_array.caller, "bare");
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

#[test]
fn items_of_an_outside_iterator_are_not_assumed_from_its_first_argument() {
    // `btree_map::Values<K, V>` yields `V`. Taking the first type argument
    // made the item `&str`, and methods on it were labelled external.
    let calls = index(&[(
        "src/lib.rs",
        "use std::collections::{btree_map, BTreeMap};\n\
         \n\
         pub struct Alias {\n\
         \x20   public: bool,\n\
         }\n\
         \n\
         impl Alias {\n\
         \x20   pub fn is_public(&self) -> bool {\n\
         \x20       self.public\n\
         \x20   }\n\
         }\n\
         \n\
         pub struct Table<'k> {\n\
         \x20   map: BTreeMap<&'k str, Alias>,\n\
         }\n\
         \n\
         impl<'k> Table<'k> {\n\
         \x20   pub fn values(&self) -> btree_map::Values<'_, &'k str, Alias> {\n\
         \x20       self.map.values()\n\
         \x20   }\n\
         \x20   pub fn stream(&self) -> other::Stream<&'k str, Alias> {\n\
         \x20       todo!()\n\
         \x20   }\n\
         }\n\
         \n\
         pub fn count(table: &Table) -> usize {\n\
         \x20   table.values().filter(|alias| alias.is_public()).count()\n\
         }\n\
         \n\
         pub fn each(table: &Table) {\n\
         \x20   for alias in table.values() {\n\
         \x20       alias.is_public();\n\
         \x20   }\n\
         \x20   for item in table.stream() {\n\
         \x20       item.is_public();\n\
         \x20   }\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        27,
        "is_public",
        "src/lib.rs:Alias::is_public",
    );
    assert_target(
        &calls,
        "src/lib.rs",
        32,
        "is_public",
        "src/lib.rs:Alias::is_public",
    );
    // Which argument of an unfamiliar type is its item is not known.
    assert_unlinked(&calls, "src/lib.rs", 35, "is_public", "unknown");
}

#[test]
fn keyed_macro_arguments_are_walked_and_owned_by_the_generated_function() {
    // `check! { name: x, color: f(), … }` reads like a struct literal. The
    // calls in its values are real, and belong to the `fn x` it expands to.
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Color;\n\
         impl Color {\n\
         \x20   pub fn auto() -> Self {\n\
         \x20       Color\n\
         \x20   }\n\
         }\n\
         pub struct Path;\n\
         impl Path {\n\
         \x20   pub fn parse(_parts: &[&str]) -> Self {\n\
         \x20       Path\n\
         \x20   }\n\
         }\n\
         pub enum Sub {\n\
         \x20   List { path: Path },\n\
         }\n\
         \n\
         macro_rules! check {\n\
         \x20   {\n\
         \x20       name: $name:ident,\n\
         \x20       color: $color:expr,\n\
         \x20       $(sub: $sub:expr,)?\n\
         \x20   } => {\n\
         \x20       #[test]\n\
         \x20       fn $name() {\n\
         \x20           let _ = $color;\n\
         \x20       }\n\
         \x20   };\n\
         }\n\
         \n\
         check! {\n\
         \x20   name: color_default,\n\
         \x20   color: Color::auto(),\n\
         \x20   sub: Sub::List {\n\
         \x20       path: Path::parse([\"bar\"].as_slice()),\n\
         \x20   },\n\
         }\n",
    )]);
    assert_target(&calls, "src/lib.rs", 32, "auto", "src/lib.rs:Color::auto");
    assert_target(&calls, "src/lib.rs", 34, "parse", "src/lib.rs:Path::parse");
    assert_eq!(
        call(&calls, "src/lib.rs", 32, "auto").caller,
        "color_default"
    );
    assert_eq!(
        call(&calls, "src/lib.rs", 34, "parse").caller,
        "color_default"
    );
}

// ---------------------------------------------------------------------------
// Members a macro generates
// ---------------------------------------------------------------------------

#[test]
fn a_method_missing_from_a_type_with_macro_generated_members_is_unknown_not_external() {
    // `chained!(get)` inside the `impl` defines `Router::get`, which the
    // index cannot see. Calling it is not a call out of the repository, and
    // what it returns is not known: the `fallback` after it must stay a
    // possible caller of `Router::fallback`, not be written off as external.
    let calls = index(&[(
        "src/lib.rs",
        "macro_rules! chained {\n\
         \x20   ($name:ident) => {\n\
         \x20       pub fn $name(self) -> Self { self }\n\
         \x20   };\n\
         }\n\
         pub struct Router;\n\
         impl Router {\n\
         \x20   pub fn new() -> Self { Router }\n\
         \x20   chained!(get);\n\
         \x20   pub fn fallback(self) -> Self { self }\n\
         }\n\
         pub struct Plain;\n\
         impl Plain {\n\
         \x20   pub fn new() -> Self { Plain }\n\
         }\n\
         pub fn build() {\n\
         \x20   let _a = Router::new().get().fallback();\n\
         \x20   let _b = Router::new().fallback();\n\
         \x20   let _c = Plain::new().clone();\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 17, "get", "unknown");
    assert_unlinked(&calls, "src/lib.rs", 17, "fallback", "unknown");
    // Nothing in between: the type is known and the call is linked.
    assert_target(
        &calls,
        "src/lib.rs",
        18,
        "fallback",
        "src/lib.rs:Router::fallback",
    );
    // A type with no macro in its `impl` keeps the old reading: a method it
    // does not define comes from a trait outside the repository.
    assert_unlinked(&calls, "src/lib.rs", 19, "clone", "external");
}

// ---------------------------------------------------------------------------
// A receiver typed by a field name
// ---------------------------------------------------------------------------

#[test]
fn a_field_only_one_type_declares_types_a_value_of_unknown_type() {
    // `this` is bound by a macro, so its type is not known. `engine` is a
    // field of `Car` and of nothing else in the repository: `this.engine`
    // is an `Engine`. `label` is declared by two types and decides nothing.
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Engine;\n\
         impl Engine {\n\
         \x20   pub fn start(&self) {}\n\
         }\n\
         pub struct Label;\n\
         impl Label {\n\
         \x20   pub fn start(&self) {}\n\
         }\n\
         pub struct Car { engine: Engine, label: Label }\n\
         pub struct Bike { label: Label }\n\
         macro_rules! with_inner {\n\
         \x20   ($outer:expr, $this:ident => $body:block) => {{ let $this = $outer; $body }};\n\
         }\n\
         pub fn go(car: Car, bike: Bike) {\n\
         \x20   with_inner!(car, this => {\n\
         \x20       this.engine.start();\n\
         \x20       this.label.start();\n\
         \x20   });\n\
         \x20   let _ = bike;\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        16,
        "start",
        "src/lib.rs:Engine::start",
    );
    assert_unlinked(&calls, "src/lib.rs", 17, "start", "unknown");
}

#[test]
fn a_field_name_shared_with_an_enum_variant_types_nothing() {
    // `first` is a field of `Pair` and of the variant `Event::Twice`. A
    // value of unknown type with a `first` may be either: nothing is
    // inferred, and the call keeps its honest label.
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Mark;\n\
         impl Mark {\n\
         \x20   pub fn show(&self) {}\n\
         }\n\
         pub struct Pair { first: Mark }\n\
         pub enum Event { Twice { first: usize } }\n\
         macro_rules! with_inner {\n\
         \x20   ($outer:expr, $this:ident => $body:block) => {{ let $this = $outer; $body }};\n\
         }\n\
         pub fn go(pair: Pair) {\n\
         \x20   with_inner!(pair, this => {\n\
         \x20       this.first.show();\n\
         \x20   });\n\
         }\n",
    )]);
    assert_unlinked(&calls, "src/lib.rs", 12, "show", "unknown");
}

// ---------------------------------------------------------------------------
// Awaiting a type that implements `IntoFuture`
// ---------------------------------------------------------------------------

#[test]
fn a_method_on_an_awaited_builder_is_looked_up_on_its_output() {
    // `get()` returns a `Builder`; awaiting it gives a `Response`, through
    // `IntoFuture`. `text` is a method of `Response`, not of `Builder`: the
    // call stays inside the repository and must not be labelled external.
    let calls = index(&[(
        "src/lib.rs",
        "use std::future::{ready, IntoFuture, Ready};\n\
         pub struct Response;\n\
         impl Response {\n\
         \x20   pub fn text(&self) -> String { String::new() }\n\
         }\n\
         pub struct Builder;\n\
         impl Builder {\n\
         \x20   pub fn header(self) -> Self { self }\n\
         }\n\
         impl IntoFuture for Builder {\n\
         \x20   type Output = Response;\n\
         \x20   type IntoFuture = Ready<Response>;\n\
         \x20   fn into_future(self) -> Self::IntoFuture { ready(Response) }\n\
         }\n\
         pub fn get() -> Builder { Builder }\n\
         pub async fn run() {\n\
         \x20   let res = get().header().await;\n\
         \x20   let _ = res.text();\n\
         \x20   let _ = res.to_owned();\n\
         }\n",
    )]);
    assert_target(
        &calls,
        "src/lib.rs",
        17,
        "header",
        "src/lib.rs:Builder::header",
    );
    assert_target(
        &calls,
        "src/lib.rs",
        18,
        "text",
        "src/lib.rs:Response::text",
    );
    // A method neither type defines still comes from outside.
    assert_unlinked(&calls, "src/lib.rs", 19, "to_owned", "external");
}

// ---------------------------------------------------------------------------
// A trait of the repository implemented for tuples
// ---------------------------------------------------------------------------

#[test]
fn a_trait_implemented_for_a_tuple_is_found_from_a_call_on_a_tuple() {
    let calls = index(&[(
        "src/lib.rs",
        "pub struct Status;\n\
         pub struct Parts;\n\
         pub trait Reply {\n\
         \x20   fn reply(self) -> u32;\n\
         }\n\
         impl<R> Reply for (Status, R) {\n\
         \x20   fn reply(self) -> u32 { 1 }\n\
         }\n\
         impl<R> Reply for (Parts, R) {\n\
         \x20   fn reply(self) -> u32 { 2 }\n\
         }\n\
         pub fn send(body: String, other: u8) {\n\
         \x20   let _ = (Status, body).reply();\n\
         \x20   let _ = (Parts, other).reply();\n\
         \x20   let _ = (other, other).reply();\n\
         \x20   let _ = (other, other).clone();\n\
         }\n",
    )]);
    // The first element picks the implementation.
    assert_eq!(
        call(&calls, "src/lib.rs", 13, "reply").target.as_deref(),
        Some("src/lib.rs:(Status, R)::reply"),
    );
    assert_eq!(
        call(&calls, "src/lib.rs", 14, "reply").target.as_deref(),
        Some("src/lib.rs:(Parts, R)::reply"),
    );
    // No implementation the index holds fits `(u8, u8)`; the repository
    // does implement `reply` for tuples, so this is not a call out of it.
    assert_unlinked(&calls, "src/lib.rs", 15, "reply", "unknown");
    // A method no tuple implementation in the repository has is built in.
    assert_unlinked(&calls, "src/lib.rs", 16, "clone", "external");
}
