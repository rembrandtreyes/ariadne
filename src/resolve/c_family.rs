//! C and C++ call resolution.
//!
//! A name is looked up the way the languages do: in the enclosing class and
//! its bases, then in the enclosing namespaces from the innermost out,
//! through `using`-directives. What is found there are declarations; the
//! call is linked to the one definition those declarations stand for:
//!
//! - a function with internal linkage (`static`, an anonymous namespace) is
//!   visible only in its own file and in files that include it;
//! - overloads are told apart by the number of arguments, and by the types
//!   of the arguments where declarations tell them;
//! - when several definitions remain (two platforms, two branches of an
//!   `#if`), the files the caller includes decide, and when they do not,
//!   the call is `ambiguous`;
//! - a member call needs the receiver's type, read from declarations. The
//!   static type decides: a call through an abstract base is a call of the
//!   method declared there.
//!
//! A declaration without any definition in the repository names something
//! outside it. Nothing is ever chosen by nearness or file order.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::parse::c_family::{
    call_site_parts, ALTERNATIVE, ANONYMOUS_NAMESPACE, CALLABLE, CONDITIONAL, DECLARATION,
    DEFAULTS, MACRO, MACRO_ARGUMENT, MACRO_DEFINED, POINTER, PURE_VIRTUAL, SELF_TYPE, SPECIFIER,
    STATIC, VARIADIC,
};
use crate::parse::types::{BindingKind, CallForm, Language, TypeExpr};

use super::model::{CallRow, FileIdx, Kind, Model, Sym, SymId};
use super::{Decision, Label};

/// How far a type description is followed through aliases, return types
/// and base classes.
const MAX_DEPTH: u32 = 24;
/// How many same-named definitions an `unknown` call lists.
const MAX_CANDIDATES: usize = 20;

/// The type of a value, as far as declarations tell.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// An object of a class defined in the repository.
    Object(SymId),
    Pointer(Box<Ty>),
    /// A type the repository does not define, with its template arguments:
    /// `std::vector<Node*>`, or a bare `string` or `FILE`.
    External(Vec<String>, Vec<Ty>),
    /// What `begin()` of a library container gives: a position at an
    /// element of this type.
    Iterator(Box<Ty>),
    /// A function pointer, lambda or `std::function`.
    Callable,
    Primitive,
    Unknown,
}

/// Where a name is written.
#[derive(Debug, Clone)]
struct Ctx {
    /// The file whose includes say what is visible: the call's file.
    root: FileIdx,
    /// The file the names being read are written in.
    file: FileIdx,
    /// Enclosing namespaces, without anonymous ones.
    ns: Vec<String>,
    /// Enclosing class, or the class of the member function.
    class: Option<SymId>,
    /// C rules: no overloading, no classes.
    c: bool,
    /// The enclosing definition was written through a macro
    /// (`TEST(a, b) { … }`): the class it belongs to cannot be read.
    opaque: bool,
    /// The line of the call being decided, in `root`.
    line: Option<u32>,
}

/// A `using`-directive, `using`-declaration or namespace alias.
struct Using {
    /// Namespace it is written in.
    level: Vec<String>,
    name: String,
    target: Vec<String>,
    kind: BindingKind,
}

/// What a path names on the way to a type.
enum ScopeRef {
    Namespace(Vec<String>),
    /// Classes, aliases or enums of one name.
    Types(Vec<SymId>),
    /// A name outside the repository (`std::…`).
    External(Vec<String>),
    Missing,
}

enum TypeRef {
    Class(SymId),
    Alias(SymId),
    Enum,
    External(Vec<String>),
    Ambiguous(Vec<SymId>),
    Missing,
}

/// What an unqualified name refers to at namespace level.
enum Named {
    Symbols(Vec<SymId>),
    Variable,
    External(Vec<String>),
    None,
}

/// Members of one name found in a class or its bases.
#[derive(Default)]
struct Members {
    methods: Vec<SymId>,
    field: Option<(SymId, TypeExpr)>,
    types: Vec<SymId>,
    /// A base class is outside the repository or could not be read, so the
    /// name may be inherited from there.
    open: bool,
}

/// The outcome of choosing among same-named functions.
enum Pick {
    One(SymId),
    Several(Vec<SymId>),
    /// Declared, with no definition in the repository.
    Undefined(Vec<SymId>),
    /// Every candidate is internal to a file this one does not include.
    Hidden(Vec<SymId>),
    /// No overload takes this many arguments.
    Mismatch(Vec<SymId>),
}

/// What a call passes: how many arguments, and their types where the
/// parser could describe them.
#[derive(Clone, Copy)]
struct Passed<'c> {
    count: Option<u32>,
    types: &'c [TypeExpr],
}

/// A file-level variable: the file that declares it and its type.
type Variable = (FileIdx, TypeExpr);

/// Files a file includes, directly or not.
struct Closure {
    files: HashSet<FileIdx>,
    /// False when an `#include "…"` on the way names no file of the
    /// repository: something may be visible that is not seen here.
    complete: bool,
    /// The `using`s written in those files.
    usings: Vec<(FileIdx, usize)>,
    /// Those of `files` that are included in every configuration: not
    /// only through an include that has a header outside the repository
    /// in its place under another condition.
    always: HashSet<FileIdx>,
}

pub struct CFamilyResolver<'m> {
    m: &'m Model,
    includes: HashMap<FileIdx, Vec<FileIdx>>,
    /// Files with a quoted include that names no file of the repository.
    broken_includes: HashSet<FileIdx>,
    /// Files some other file includes: headers.
    included: HashSet<FileIdx>,
    /// Include closure of the file whose calls are being resolved.
    closure: RefCell<Option<(FileIdx, Closure)>>,
    namespaces: HashSet<Vec<String>>,
    /// Functions, classes, aliases and enums by namespace and name.
    scope: HashMap<Vec<String>, HashMap<String, Vec<SymId>>>,
    /// File-level variables by namespace and name.
    variables: HashMap<Vec<String>, HashMap<String, Vec<Variable>>>,
    macros: HashMap<String, Vec<SymId>>,
    classes: HashMap<Vec<String>, Vec<SymId>>,
    class_path: HashMap<SymId, Vec<String>>,
    /// Member functions and nested types of a class, by name. A member
    /// function defined out of line is listed with its class.
    members: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    fields: HashMap<SymId, HashMap<String, TypeExpr>>,
    bases: HashMap<SymId, Vec<TypeExpr>>,
    /// The classes an out-of-line definition may belong to.
    owner: HashMap<SymId, Vec<SymId>>,
    usings: HashMap<FileIdx, Vec<Using>>,
    /// Functions at namespace level and member functions, by name.
    free_functions: HashMap<String, Vec<SymId>>,
    member_functions: HashMap<String, Vec<SymId>>,
    /// Functions a macro makes `static`: `local int f()` after
    /// `#define local static`.
    internal: HashSet<SymId>,
    /// Names of the classes, aliases, enums and namespaces of the
    /// repository, wherever they are declared.
    scope_names: HashSet<String>,
    /// Definitions written with a qualifier that names no class or
    /// namespace of the repository.
    unplaced: HashSet<SymId>,
    /// Names passed to a macro at file level, with the macro: it may
    /// define a function of that name.
    macro_named: HashMap<String, String>,
    /// What [`CFamilyResolver::pasted_from`] found for a name.
    pasted: RefCell<HashMap<String, Option<(String, String)>>>,
    /// The branches of the preprocessor conditionals of a file: first and
    /// last line, and the tests that hold there.
    branches: HashMap<FileIdx, Vec<(u32, u32, Vec<String>)>>,
    /// Includes (from, to) written only in a branch of a conditional that
    /// includes a header outside the repository in another branch, with
    /// the tests of the branch for each time it is written.
    alternative_includes: HashMap<(FileIdx, FileIdx), Vec<Vec<String>>>,
}

fn is_c_family(language: Option<Language>) -> bool {
    matches!(language, Some(Language::C | Language::Cpp))
}

fn without_anonymous(module: &[String]) -> Vec<String> {
    module
        .iter()
        .filter(|segment| *segment != ANONYMOUS_NAMESPACE)
        .cloned()
        .collect()
}

fn joined(base: &[String], more: &[String]) -> Vec<String> {
    base.iter().chain(more).cloned().collect()
}

fn has(sym: &Sym, decorator: &str) -> bool {
    sym.decorators.iter().any(|d| d == decorator)
}

/// A function with a body (or `= default`, `= delete`).
fn has_body(sym: &Sym) -> bool {
    !has(sym, DECLARATION) && !has(sym, PURE_VIRTUAL)
}

fn is_type(kind: Kind) -> bool {
    matches!(kind, Kind::Class | Kind::Enum | Kind::TypeAlias)
}

/// `a/b/../c/./d.h` as `a/c/d.h`; none when it leaves the repository.
fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn directory(path: &str) -> &str {
    path.rfind('/').map_or("", |cut| &path[..cut])
}

fn is_primitive(name: &str) -> bool {
    name.split(' ').all(|word| {
        matches!(
            word,
            "void"
                | "bool"
                | "char"
                | "short"
                | "int"
                | "long"
                | "float"
                | "double"
                | "signed"
                | "unsigned"
                | "wchar_t"
                | "char8_t"
                | "char16_t"
                | "char32_t"
                | "auto"
                | "_Bool"
        )
    })
}

/// Types of the standard library that are commonly written without
/// `std::`, after a `using`.
fn is_standard_type(name: &str) -> bool {
    matches!(
        name,
        "string"
            | "wstring"
            | "string_view"
            | "vector"
            | "deque"
            | "list"
            | "forward_list"
            | "array"
            | "map"
            | "multimap"
            | "unordered_map"
            | "set"
            | "multiset"
            | "unordered_set"
            | "queue"
            | "priority_queue"
            | "stack"
            | "pair"
            | "tuple"
            | "optional"
            | "variant"
            | "unique_ptr"
            | "shared_ptr"
            | "weak_ptr"
            | "function"
            | "atomic"
            | "mutex"
            | "thread"
            | "condition_variable"
            | "bitset"
            | "ostream"
            | "istream"
            | "iostream"
            | "ostringstream"
            | "istringstream"
            | "stringstream"
            | "ofstream"
            | "ifstream"
            | "fstream"
            | "exception"
            | "FILE"
    )
}

/// A key that is the same for a parameter type however it is qualified:
/// `const store::Slice&` and `Slice` agree.
fn type_key(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named { path, args } => {
            let name = path.last().map(String::as_str).unwrap_or("?");
            if name == POINTER {
                return format!("*{}", args.first().map(type_key).unwrap_or_default());
            }
            if args.is_empty() {
                name.to_string()
            } else {
                let args: Vec<String> = args.iter().map(type_key).collect();
                format!("{name}<{}>", args.join(","))
            }
        }
        _ => "?".to_string(),
    }
}

/// Two parameters spelled differently: are they known to be the same
/// type? Not when either cannot be read, and not for two built-in types,
/// whose spelling is all that tells them apart here.
fn same_spelled_differently(a: Option<&Ty>, b: Option<&Ty>) -> bool {
    fn built_in(ty: &Ty) -> bool {
        match ty {
            Ty::Primitive => true,
            Ty::Pointer(inner) | Ty::Iterator(inner) => built_in(inner),
            Ty::External(_, args) => args.iter().any(built_in),
            _ => false,
        }
    }
    match (a, b) {
        (Some(a), Some(b)) => !built_in(a) && !built_in(b) && same_type(a, b) == Some(true),
        _ => false,
    }
}

/// Are these the same type, as far as both can be read? `None` when one
/// of them cannot.
fn same_type(a: &Ty, b: &Ty) -> Option<bool> {
    match (a, b) {
        (Ty::Unknown, _) | (_, Ty::Unknown) => None,
        (Ty::Object(x), Ty::Object(y)) => Some(x == y),
        (Ty::Pointer(x), Ty::Pointer(y)) | (Ty::Iterator(x), Ty::Iterator(y)) => same_type(x, y),
        (Ty::External(x, xs), Ty::External(y, ys)) => {
            if x.last() != y.last() || xs.len() != ys.len() {
                return Some(false);
            }
            let mut all = Some(true);
            for (p, q) in xs.iter().zip(ys) {
                match same_type(p, q) {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => all = None,
                }
            }
            all
        }
        // `int` and `long` are not told apart here: both count as taking
        // what was passed.
        (Ty::Primitive, Ty::Primitive) | (Ty::Callable, Ty::Callable) => Some(true),
        _ => Some(false),
    }
}

impl<'m> CFamilyResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            includes: HashMap::new(),
            broken_includes: HashSet::new(),
            included: HashSet::new(),
            closure: RefCell::new(None),
            namespaces: HashSet::new(),
            scope: HashMap::new(),
            variables: HashMap::new(),
            macros: HashMap::new(),
            classes: HashMap::new(),
            class_path: HashMap::new(),
            members: HashMap::new(),
            fields: HashMap::new(),
            bases: HashMap::new(),
            owner: HashMap::new(),
            usings: HashMap::new(),
            free_functions: HashMap::new(),
            member_functions: HashMap::new(),
            internal: HashSet::new(),
            scope_names: HashSet::new(),
            unplaced: HashSet::new(),
            macro_named: HashMap::new(),
            pasted: RefCell::new(HashMap::new()),
            branches: HashMap::new(),
            alternative_includes: HashMap::new(),
        };
        let files: Vec<FileIdx> = (0..model.files.len())
            .filter(|&f| is_c_family(model.files[f].language))
            .collect();
        resolver.read_includes(&files);
        resolver.namespaces.insert(Vec::new());

        // Definitions written in a namespace or class; those written with a
        // qualifier (`void Foo::bar()`, `struct Foo::Rep`) wait until the
        // classes they name are known.
        let mut qualified: Vec<SymId> = Vec::new();
        for &file in &files {
            for &sym in &model.files[file].symbols {
                let s = &model.symbols[sym];
                let ns = without_anonymous(&s.facts.module);
                // `namespace std { template <> struct hash<Key> … }` adds
                // to the library's namespace; it does not make `std` one
                // of the repository's, where `std::vector` would be
                // looked for and not found.
                let library = |first: &String| first == "std";
                if ns.first().is_some_and(library)
                    || (ns.is_empty() && s.kind == Kind::Module && library(&s.name))
                {
                    continue;
                }
                for end in 1..=ns.len() {
                    resolver.namespaces.insert(ns[..end].to_vec());
                }
                if has(s, MACRO) {
                    resolver.macros.entry(s.name.clone()).or_default().push(sym);
                    continue;
                }
                match s.kind {
                    Kind::Module => {
                        let mut path = ns;
                        path.push(s.name.clone());
                        resolver.namespaces.insert(path);
                    }
                    Kind::Class | Kind::Enum | Kind::TypeAlias | Kind::Function | Kind::Method => {
                        let class_parent =
                            s.parent.filter(|&p| model.symbols[p].kind == Kind::Class);
                        if is_type(s.kind) {
                            resolver.scope_names.insert(s.name.clone());
                        }
                        if s.facts.owner.is_some() {
                            qualified.push(sym);
                        } else if let Some(parent) = class_parent {
                            resolver.add_member(parent, sym);
                        } else {
                            if s.kind == Kind::Class {
                                let mut path = ns.clone();
                                path.push(s.name.clone());
                                resolver.add_class(sym, path);
                            }
                            resolver.add_to_namespace(ns, sym);
                        }
                    }
                    _ => {}
                }
            }
        }
        let segments: Vec<String> = resolver.namespaces.iter().flatten().cloned().collect();
        resolver.scope_names.extend(segments);
        // Classes nested in classes: their paths follow their parents'.
        for &file in &files {
            for &sym in &model.files[file].symbols {
                let s = &model.symbols[sym];
                if s.kind == Kind::Class && !resolver.class_path.contains_key(&sym) {
                    if let Some(path) = resolver.nested_path(sym) {
                        resolver.add_class(sym, path);
                    }
                }
            }
        }
        // Definitions written with a qualifier. A class may be qualified by
        // a class that is itself qualified, so repeat while progress is made.
        for _ in 0..4 {
            let before = qualified.len();
            qualified.retain(|&sym| !resolver.place_qualified(sym));
            if qualified.len() == before {
                break;
            }
        }
        // What is left names a class or namespace the repository does not
        // define. A function among them is still a member function.
        for sym in qualified {
            let s = &model.symbols[sym];
            if s.kind.is_callable() {
                resolver
                    .member_functions
                    .entry(s.name.clone())
                    .or_default()
                    .push(sym);
            }
            resolver.unplaced.insert(sym);
        }
        resolver.read_specifiers(&files);

        for &file in &files {
            let info = &model.files[file];
            for field in &info.fields {
                match field.owner_index.and_then(|i| info.symbols.get(i)) {
                    Some(&class) => {
                        resolver
                            .fields
                            .entry(class)
                            .or_default()
                            .entry(field.name.clone())
                            .or_insert_with(|| field.ty.clone());
                    }
                    None => {
                        resolver
                            .variables
                            .entry(without_anonymous(&field.module))
                            .or_default()
                            .entry(field.name.clone())
                            .or_default()
                            .push((file, field.ty.clone()));
                    }
                }
            }
            for heritage in &info.heritage {
                if let Some(&class) = heritage.child_index.and_then(|i| info.symbols.get(i)) {
                    resolver
                        .bases
                        .entry(class)
                        .or_default()
                        .push(heritage.parent.clone());
                }
            }
            for binding in &info.bindings {
                match binding.target.split_first() {
                    Some((marker, [macro_name])) if marker == MACRO_ARGUMENT => {
                        resolver
                            .macro_named
                            .entry(binding.name.clone())
                            .or_insert_with(|| macro_name.clone());
                        continue;
                    }
                    Some((marker, tests)) if marker == CONDITIONAL => {
                        let lines = binding
                            .name
                            .split_once('-')
                            .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
                        if let Some((first, last)) = lines {
                            resolver.branches.entry(file).or_default().push((
                                first,
                                last,
                                tests.to_vec(),
                            ));
                        }
                        continue;
                    }
                    Some((marker, _)) if marker == ALTERNATIVE || marker == MACRO_ARGUMENT => {
                        continue;
                    }
                    _ => {}
                }
                resolver.usings.entry(file).or_default().push(Using {
                    level: without_anonymous(&binding.module),
                    name: binding.name.clone(),
                    target: binding.target.clone(),
                    kind: binding.kind,
                });
            }
        }
        resolver
    }

    // ------------------------------------------------------------------
    // Building the index
    // ------------------------------------------------------------------

    fn add_class(&mut self, sym: SymId, path: Vec<String>) {
        self.classes.entry(path.clone()).or_default().push(sym);
        self.class_path.insert(sym, path);
    }

    fn add_to_namespace(&mut self, ns: Vec<String>, sym: SymId) {
        let s = &self.m.symbols[sym];
        if s.kind.is_callable() {
            self.free_functions
                .entry(s.name.clone())
                .or_default()
                .push(sym);
        }
        self.scope
            .entry(ns)
            .or_default()
            .entry(s.name.clone())
            .or_default()
            .push(sym);
    }

    fn add_member(&mut self, class: SymId, sym: SymId) {
        let s = &self.m.symbols[sym];
        if s.kind.is_callable() {
            let list = self.member_functions.entry(s.name.clone()).or_default();
            if !list.contains(&sym) {
                list.push(sym);
            }
        }
        let list = self
            .members
            .entry(class)
            .or_default()
            .entry(s.name.clone())
            .or_default();
        if !list.contains(&sym) {
            list.push(sym);
        }
    }

    /// Path of a class written inside another class.
    fn nested_path(&self, sym: SymId) -> Option<Vec<String>> {
        let s = &self.m.symbols[sym];
        let mut names = vec![s.name.clone()];
        let mut current = s.parent;
        let mut guard = 0;
        while let Some(parent) = current {
            let p = &self.m.symbols[parent];
            if p.kind != Kind::Class {
                // A class local to a function is known by its name alone.
                break;
            }
            if let Some(path) = self.class_path.get(&parent) {
                let mut path = path.clone();
                names.reverse();
                path.extend(names);
                return Some(path);
            }
            names.push(p.name.clone());
            current = p.parent;
            guard += 1;
            if guard > 32 {
                return None;
            }
        }
        let mut path = without_anonymous(&s.facts.module);
        names.reverse();
        path.extend(names);
        Some(path)
    }

    /// Put `void Foo::bar()` with the class `Foo`, `struct Foo::Rep` inside
    /// it, and `void ns::f()` in the namespace `ns`. The qualifier is looked
    /// up from the namespace the definition is written in, outwards.
    fn place_qualified(&mut self, sym: SymId) -> bool {
        let s = &self.m.symbols[sym];
        let Some(TypeExpr::Named {
            path: qualifier, ..
        }) = &s.facts.owner
        else {
            return true;
        };
        let ns = without_anonymous(&s.facts.module);
        for end in (0..=ns.len()).rev() {
            let path = joined(&ns[..end], qualifier);
            if let Some(owners) = self.classes.get(&path).cloned() {
                if s.kind == Kind::Class {
                    let mut own = path.clone();
                    own.push(s.name.clone());
                    self.add_class(sym, own);
                } else {
                    self.owner.insert(sym, owners.clone());
                }
                for class in owners {
                    self.add_member(class, sym);
                }
                return true;
            }
            if self.namespaces.contains(&path) && s.kind != Kind::Class {
                self.add_to_namespace(path, sym);
                return true;
            }
        }
        false
    }

    /// A function declared with a macro among its specifiers is `static`
    /// when every definition of that macro expands to `static`.
    fn read_specifiers(&mut self, files: &[FileIdx]) {
        for &file in files {
            for &sym in &self.m.files[file].symbols {
                let s = &self.m.symbols[sym];
                if !s.kind.is_callable() {
                    continue;
                }
                let made_static = s
                    .decorators
                    .iter()
                    .filter_map(|d| d.strip_prefix(SPECIFIER))
                    .any(|name| {
                        self.macros.get(name).is_some_and(|definitions| {
                            definitions.iter().all(|&m| has(&self.m.symbols[m], STATIC))
                        })
                    });
                if made_static {
                    self.internal.insert(sym);
                }
            }
        }
    }

    fn read_includes(&mut self, files: &[FileIdx]) {
        let mut by_name: HashMap<&str, Vec<FileIdx>> = HashMap::new();
        for &file in files {
            let path = self.m.files[file].path.as_str();
            let name = path.rsplit('/').next().unwrap_or(path);
            by_name.entry(name).or_default().push(file);
        }
        for &file in files {
            let Some(rows) = self.m.imports.get(&file) else {
                continue;
            };
            let from = self.m.files[file].path.as_str();
            // Includes with something else in their place in another
            // branch: what is included, the others, the tests of the branch.
            let alternatives: Vec<(&str, &[String], &[String])> = self.m.files[file]
                .bindings
                .iter()
                .filter_map(|binding| match binding.target.split_first() {
                    Some((marker, rest)) if marker == ALTERNATIVE => {
                        let mut parts = rest.splitn(2, |segment| segment.is_empty());
                        let others = parts.next().unwrap_or_default();
                        let tests = parts.next().unwrap_or_default();
                        Some((binding.name.as_str(), others, tests))
                    }
                    _ => None,
                })
                .collect();
            // `<name.h>` where another branch includes `"name.h"`: the two
            // are told apart, so the first is not the repository's.
            let system: HashSet<&str> = alternatives
                .iter()
                .filter(|(written, others, _)| {
                    let quoted = written.replace(['<', '>'], "\"");
                    written.starts_with('<') && others.contains(&quoted)
                })
                .map(|(written, _, _)| *written)
                .collect();
            let outside = |written: &String| {
                let quoted = written.starts_with('"');
                let path = written.trim_matches(|c| matches!(c, '<' | '>' | '"'));
                system.contains(written.as_str())
                    || self
                        .include_targets(from, path, quoted, &by_name)
                        .is_empty()
            };
            // The tests under which an include stands in a branch of a
            // conditional that has, in another branch, a header from
            // outside the repository in its place.
            let mut replaced: HashMap<&str, Vec<Vec<String>>> = HashMap::new();
            for (written, others, tests) in &alternatives {
                if others.iter().any(outside) {
                    replaced.entry(written).or_default().push(tests.to_vec());
                }
            }
            let as_written = |row: &super::model::ImportRow| {
                if row.is_external {
                    format!("<{}>", row.module_path)
                } else {
                    format!("\"{}\"", row.module_path)
                }
            };
            let mut found: Vec<FileIdx> = Vec::new();
            let mut always: HashSet<FileIdx> = HashSet::new();
            let mut sometimes: HashMap<FileIdx, Vec<Vec<String>>> = HashMap::new();
            for row in rows {
                let quoted = !row.is_external;
                let key = as_written(row);
                if system.contains(key.as_str()) {
                    continue;
                }
                let targets = self.include_targets(from, &row.module_path, quoted, &by_name);
                if targets.is_empty() && quoted {
                    self.broken_includes.insert(file);
                }
                let written = rows.iter().filter(|other| as_written(other) == key).count();
                let alternative = replaced
                    .get(key.as_str())
                    .filter(|when| when.len() >= written);
                for target in targets {
                    match alternative {
                        Some(when) => sometimes
                            .entry(target)
                            .or_default()
                            .extend(when.iter().cloned()),
                        None => {
                            always.insert(target);
                        }
                    }
                    if target != file && !found.contains(&target) {
                        found.push(target);
                    }
                }
            }
            for (target, when) in sometimes {
                if !always.contains(&target) {
                    self.alternative_includes.insert((file, target), when);
                }
            }
            self.included.extend(found.iter().copied());
            self.includes.insert(file, found);
        }
    }

    /// The files an `#include` may name: beside the including file, below
    /// one of its parent directories, or below any directory, which may be
    /// an include root of the build.
    fn include_targets(
        &self,
        from: &str,
        target: &str,
        quoted: bool,
        by_name: &HashMap<&str, Vec<FileIdx>>,
    ) -> Vec<FileIdx> {
        let mut dir = directory(from);
        if quoted {
            loop {
                let candidate = if dir.is_empty() {
                    target.to_string()
                } else {
                    format!("{dir}/{target}")
                };
                if let Some(&file) = normalize(&candidate)
                    .as_ref()
                    .and_then(|path| self.m.file_by_path.get(path))
                {
                    return vec![file];
                }
                if dir.is_empty() {
                    break;
                }
                dir = directory(dir);
            }
        }
        let Some(wanted) = normalize(target).filter(|t| !target.starts_with("..") && !t.is_empty())
        else {
            return Vec::new();
        };
        let name = wanted.rsplit('/').next().unwrap_or(&wanted);
        let suffix = format!("/{wanted}");
        by_name
            .get(name)
            .map(|files| {
                files
                    .iter()
                    .copied()
                    .filter(|&f| {
                        let path = &self.m.files[f].path;
                        *path == wanted || path.ends_with(&suffix)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // Visibility
    // ------------------------------------------------------------------

    fn compute_closure(&self, root: FileIdx) -> Closure {
        let mut files = HashSet::new();
        let mut complete = true;
        let mut usings = Vec::new();
        let mut pending = vec![root];
        while let Some(file) = pending.pop() {
            if !files.insert(file) {
                continue;
            }
            complete &= !self.broken_includes.contains(&file);
            if let Some(list) = self.usings.get(&file) {
                usings.extend((0..list.len()).map(|i| (file, i)));
            }
            if let Some(next) = self.includes.get(&file) {
                pending.extend(next.iter().copied());
            }
        }
        usings.sort_unstable();
        let mut always = HashSet::new();
        let mut pending = vec![root];
        while let Some(file) = pending.pop() {
            if !always.insert(file) {
                continue;
            }
            if let Some(next) = self.includes.get(&file) {
                pending.extend(
                    next.iter()
                        .copied()
                        .filter(|&to| !self.alternative_includes.contains_key(&(file, to))),
                );
            }
        }
        Closure {
            files,
            complete,
            usings,
            always,
        }
    }

    fn with_closure<R>(&self, root: FileIdx, read: impl FnOnce(&Closure) -> R) -> R {
        let mut slot = self.closure.borrow_mut();
        match slot.as_ref() {
            Some((cached, closure)) if *cached == root => read(closure),
            _ => {
                let closure = self.compute_closure(root);
                let result = read(&closure);
                *slot = Some((root, closure));
                result
            }
        }
    }

    /// Does `root` include `file`, directly or not (or is it that file)?
    fn sees(&self, root: FileIdx, file: FileIdx) -> bool {
        root == file || self.with_closure(root, |closure| closure.files.contains(&file))
    }

    /// Does `root` include `file` in every configuration? Not when the
    /// include stands in one branch of a conditional and another branch
    /// includes a header from outside the repository instead: there the
    /// names may be that header's.
    fn always_sees(&self, root: FileIdx, file: FileIdx) -> bool {
        root == file || self.with_closure(root, |closure| closure.always.contains(&file))
    }

    /// Does the call being decided have `file` included? As
    /// [`Self::always_sees`], and also through an include that has a
    /// header from outside in its place elsewhere, when the call stands
    /// under the test of that include.
    fn included_here(&self, ctx: &Ctx, file: FileIdx) -> bool {
        if self.always_sees(ctx.root, file) {
            return true;
        }
        let Some(line) = ctx.line else {
            return false;
        };
        let there: Vec<String> = self
            .tests_at(ctx.root, line)
            .into_iter()
            .map(str::to_string)
            .collect();
        let held: Vec<FileIdx> = self
            .alternative_includes
            .iter()
            .filter(|((from, _), when)| {
                *from == ctx.root
                    && when
                        .iter()
                        .any(|tests| tests.iter().all(|test| there.contains(test)))
            })
            .map(|((_, to), _)| *to)
            .collect();
        held.into_iter().any(|to| self.always_sees(to, file))
    }

    /// The preprocessor tests that hold at a line of a file.
    fn tests_at(&self, file: FileIdx, line: u32) -> Vec<&str> {
        self.branches
            .get(&file)
            .into_iter()
            .flatten()
            .filter(|(first, last, _)| (*first..=*last).contains(&line))
            .flat_map(|(_, _, tests)| tests.iter().map(String::as_str))
            .collect()
    }

    /// Is this definition compiled only under a test that does not hold
    /// where the call is written? Then the call may mean another one.
    fn conditional_for(&self, definition: SymId, ctx: &Ctx) -> bool {
        let Some(line) = ctx.line else {
            return false;
        };
        let s = &self.m.symbols[definition];
        let there = self.tests_at(ctx.root, line);
        s.file == ctx.root
            && self
                .tests_at(s.file, s.line_start)
                .iter()
                .any(|test| !there.contains(test))
    }

    /// Is everything this file can see known? Not when one of its includes
    /// could not be found, and not for a header, which also sees what the
    /// files including it declare before it.
    fn sees_all_it_can(&self, root: FileIdx) -> bool {
        !self.included.contains(&root) && self.with_closure(root, |closure| closure.complete)
    }

    /// May a name written in `ctx` name this definition at all? One with
    /// internal linkage is visible only in its own file and where that
    /// file is included.
    fn linked_in(&self, sym: SymId, ctx: &Ctx) -> bool {
        let s = &self.m.symbols[sym];
        (s.exported && !self.internal.contains(&sym))
            || s.file == ctx.file
            || self.sees(ctx.root, s.file)
    }

    fn path(&self, file: FileIdx) -> &str {
        &self.m.files[file].path
    }

    // ------------------------------------------------------------------
    // Contexts
    // ------------------------------------------------------------------

    /// The class a function is a member of.
    fn class_of(&self, sym: SymId, root: FileIdx) -> Option<SymId> {
        let mut current = sym;
        for _ in 0..32 {
            if let Some(owners) = self.owner.get(&current) {
                return self.one_of(owners, root);
            }
            match self.m.symbols[current].parent {
                Some(parent) if self.m.symbols[parent].kind == Kind::Class => return Some(parent),
                Some(parent) => current = parent,
                None => return None,
            }
        }
        None
    }

    /// The one class meant where several share a path: the one this file
    /// includes.
    fn one_of(&self, classes: &[SymId], root: FileIdx) -> Option<SymId> {
        match classes {
            [] => None,
            [only] => Some(*only),
            many => {
                let mut seen = many
                    .iter()
                    .copied()
                    .filter(|&c| self.sees(root, self.m.symbols[c].file));
                let first = seen.next()?;
                seen.next().is_none().then_some(first)
            }
        }
    }

    fn ctx_for_call(&self, call: &CallRow) -> Ctx {
        let class = call.caller.and_then(|caller| {
            if self.m.symbols[caller].kind == Kind::Class {
                Some(caller)
            } else {
                self.class_of(caller, call.file)
            }
        });
        // The class of the enclosing definition cannot be read when a macro
        // wrote its head, when the class it names is not in the repository,
        // and when several classes of that name are. A lambda or a local
        // class sits inside such a definition.
        let mut opaque = false;
        let mut current = call.caller;
        for _ in 0..32 {
            let Some(sym) = current else { break };
            opaque |= has(&self.m.symbols[sym], MACRO_DEFINED)
                || self.unplaced.contains(&sym)
                || (class.is_none() && self.owner.contains_key(&sym));
            current = self.m.symbols[sym].parent;
        }
        Ctx {
            root: call.file,
            file: call.file,
            ns: without_anonymous(&call.module),
            class,
            c: self.m.files[call.file].language == Some(Language::C),
            opaque,
            line: Some(call.line),
        }
    }

    /// Where the declaration of a symbol is written: its types are read
    /// from there.
    fn ctx_of(&self, sym: SymId, from: &Ctx) -> Ctx {
        let s = &self.m.symbols[sym];
        Ctx {
            root: from.root,
            file: s.file,
            ns: without_anonymous(&s.facts.module),
            class: if s.kind == Kind::Class {
                Some(sym)
            } else {
                self.class_of(sym, from.root)
            },
            c: from.c,
            opaque: false,
            line: None,
        }
    }

    /// The class a class is written inside.
    fn enclosing_class(&self, class: SymId, root: FileIdx) -> Option<SymId> {
        if let Some(parent) = self.m.symbols[class]
            .parent
            .filter(|&p| self.m.symbols[p].kind == Kind::Class)
        {
            return Some(parent);
        }
        let path = self.class_path.get(&class)?;
        let outer = self.classes.get(&path[..path.len().checked_sub(1)?])?;
        self.one_of(outer, root)
    }

    /// Is this name a template parameter where the call is written?
    fn is_type_parameter(&self, name: &str, call: &CallRow, ctx: &Ctx) -> bool {
        let declares = |sym: SymId| {
            self.m.symbols[sym]
                .facts
                .type_params
                .iter()
                .any(|(param, _)| param == name)
        };
        let mut current = call.caller;
        for _ in 0..32 {
            let Some(sym) = current else { break };
            if declares(sym) {
                return true;
            }
            current = self.m.symbols[sym].parent;
        }
        let mut class = ctx.class;
        for _ in 0..16 {
            let Some(current) = class else { break };
            if declares(current) {
                return true;
            }
            class = self.enclosing_class(current, ctx.root);
        }
        false
    }

    // ------------------------------------------------------------------
    // Names
    // ------------------------------------------------------------------

    /// The namespace a `using` target names, written at `level`.
    fn absolute_namespace(&self, level: &[String], target: &[String]) -> Option<Vec<String>> {
        (0..=level.len())
            .rev()
            .map(|end| joined(&level[..end], target))
            .find(|path| self.namespaces.contains(path))
    }

    /// The `using`s in effect in one namespace: those written there in the
    /// file being read and in the files the caller includes.
    fn usings_at(&self, ctx: &Ctx, level: &[String]) -> Vec<&Using> {
        let at_level = |file: FileIdx, index: usize| {
            self.usings
                .get(&file)
                .and_then(|list| list.get(index))
                .filter(|using| using.level == level)
        };
        let mut pairs: Vec<(FileIdx, usize)> = self.with_closure(ctx.root, |closure| {
            closure
                .usings
                .iter()
                .copied()
                .filter(|&(file, index)| at_level(file, index).is_some())
                .collect()
        });
        if !self.sees(ctx.root, ctx.file) {
            let own = self.usings.get(&ctx.file).map_or(0, Vec::len);
            pairs.extend((0..own).map(|index| (ctx.file, index)));
        }
        pairs
            .into_iter()
            .filter_map(|(file, index)| at_level(file, index))
            .collect()
    }

    /// Symbols of this name declared in one namespace, and those made
    /// visible there by `using`.
    fn at_level(
        &self,
        level: &[String],
        name: &str,
        ctx: &Ctx,
    ) -> (Vec<SymId>, Option<Vec<String>>) {
        let mut found: Vec<SymId> = self
            .scope
            .get(level)
            .and_then(|names| names.get(name))
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| self.linked_in(s, ctx))
                    .collect()
            })
            .unwrap_or_default();
        let mut outside = None;
        for using in self.usings_at(ctx, level) {
            let namespace = match using.kind {
                BindingKind::Glob => self.absolute_namespace(&using.level, &using.target),
                BindingKind::Item if using.name == name => {
                    let parent = &using.target[..using.target.len().saturating_sub(1)];
                    let namespace = self.absolute_namespace(&using.level, parent);
                    if namespace.is_none() {
                        outside = Some(using.target.clone());
                    }
                    namespace
                }
                _ => None,
            };
            let Some(namespace) = namespace else { continue };
            if let Some(syms) = self.scope.get(&namespace).and_then(|names| names.get(name)) {
                for &sym in syms {
                    if self.linked_in(sym, ctx) && !found.contains(&sym) {
                        found.push(sym);
                    }
                }
            }
        }
        (found, outside)
    }

    fn variable_at(&self, level: &[String], name: &str, ctx: &Ctx) -> bool {
        self.variables
            .get(level)
            .and_then(|names| names.get(name))
            .is_some_and(|declared| declared.iter().any(|(file, _)| self.sees(ctx.root, *file)))
    }

    /// An unqualified name, looked up from the innermost namespace out.
    fn lookup_name(&self, name: &str, ctx: &Ctx) -> Named {
        for end in (0..=ctx.ns.len()).rev() {
            let level = &ctx.ns[..end];
            let (found, outside) = self.at_level(level, name, ctx);
            if !found.is_empty() {
                return Named::Symbols(found);
            }
            if self.variable_at(level, name, ctx) {
                return Named::Variable;
            }
            if let Some(path) = outside {
                return Named::External(path);
            }
        }
        Named::None
    }

    /// Member functions, nested types and the field of one name in a class,
    /// then in its bases. A name found in a class hides its bases'.
    fn member(&self, class: SymId, name: &str, ctx: &Ctx, depth: u32) -> Members {
        let mut found = Members::default();
        let mut seen = Vec::new();
        self.member_into(class, name, ctx, depth, &mut seen, &mut found);
        found
    }

    fn member_into(
        &self,
        class: SymId,
        name: &str,
        ctx: &Ctx,
        depth: u32,
        seen: &mut Vec<SymId>,
        found: &mut Members,
    ) {
        if depth > MAX_DEPTH || seen.contains(&class) {
            return;
        }
        seen.push(class);
        let mut here = false;
        if let Some(syms) = self.members.get(&class).and_then(|m| m.get(name)) {
            for &sym in syms {
                let kind = self.m.symbols[sym].kind;
                let list = if kind.is_callable() {
                    &mut found.methods
                } else if is_type(kind) {
                    &mut found.types
                } else {
                    continue;
                };
                if !list.contains(&sym) {
                    list.push(sym);
                }
                here = true;
            }
        }
        if let Some(ty) = self.fields.get(&class).and_then(|f| f.get(name)) {
            if found.field.is_none() {
                found.field = Some((class, ty.clone()));
            }
            here = true;
        }
        if here {
            return;
        }
        let Some(bases) = self.bases.get(&class) else {
            return;
        };
        let inside = self.ctx_of(class, ctx);
        for base in bases {
            match self.eval(base, &inside, depth + 1) {
                Ty::Object(parent) => self.member_into(parent, name, ctx, depth + 1, seen, found),
                _ => found.open = true,
            }
        }
    }

    /// Is `class` the class `base` or derived from it?
    fn derives_from(&self, class: SymId, base: SymId, ctx: &Ctx, depth: u32) -> bool {
        if class == base {
            return true;
        }
        if depth > 8 {
            return false;
        }
        let Some(bases) = self.bases.get(&class) else {
            return false;
        };
        let inside = self.ctx_of(class, ctx);
        bases
            .iter()
            .any(|parent| match self.eval(parent, &inside, depth + 1) {
                Ty::Object(p) => self.derives_from(p, base, ctx, depth + 1),
                _ => false,
            })
    }

    // ------------------------------------------------------------------
    // Types
    // ------------------------------------------------------------------

    fn types_in(&self, syms: &[SymId]) -> Vec<SymId> {
        syms.iter()
            .copied()
            .filter(|&s| is_type(self.m.symbols[s].kind))
            .collect()
    }

    fn functions_in(&self, syms: &[SymId]) -> Vec<SymId> {
        syms.iter()
            .copied()
            .filter(|&s| self.m.symbols[s].kind.is_callable())
            .collect()
    }

    /// What the first segment of a type or qualifier path names.
    fn lookup_first(&self, name: &str, ctx: &Ctx, depth: u32) -> ScopeRef {
        let mut class = ctx.class;
        let mut guard = 0;
        while let Some(current) = class {
            let found = self.member(current, name, ctx, depth + 1);
            if !found.types.is_empty() {
                return ScopeRef::Types(found.types);
            }
            // A class is known by its own name inside itself.
            if self.m.symbols[current].name == name {
                return ScopeRef::Types(vec![current]);
            }
            class = self.enclosing_class(current, ctx.root);
            guard += 1;
            if guard > 16 {
                break;
            }
        }
        for end in (0..=ctx.ns.len()).rev() {
            let level = &ctx.ns[..end];
            let (found, outside) = self.at_level(level, name, ctx);
            let types = self.types_in(&found);
            if !types.is_empty() {
                return ScopeRef::Types(types);
            }
            let mut namespace = level.to_vec();
            namespace.push(name.to_string());
            if self.namespaces.contains(&namespace) {
                return ScopeRef::Namespace(namespace);
            }
            if let Some(path) = outside {
                return ScopeRef::External(path);
            }
            for using in self.usings_at(ctx, level) {
                if using.kind == BindingKind::Module && using.name == name {
                    return match self.absolute_namespace(&using.level, &using.target) {
                        Some(path) => ScopeRef::Namespace(path),
                        None => ScopeRef::External(using.target.clone()),
                    };
                }
            }
        }
        ScopeRef::Missing
    }

    /// What `scope::name` names.
    fn step(&self, scope: ScopeRef, name: &str, ctx: &Ctx, depth: u32) -> ScopeRef {
        match scope {
            ScopeRef::Namespace(namespace) => {
                let (found, _) = self.at_level(&namespace, name, ctx);
                let types = self.types_in(&found);
                if !types.is_empty() {
                    return ScopeRef::Types(types);
                }
                let mut inner = namespace;
                inner.push(name.to_string());
                if self.namespaces.contains(&inner) {
                    ScopeRef::Namespace(inner)
                } else {
                    ScopeRef::Missing
                }
            }
            ScopeRef::Types(types) => match self.class_among(&types, ctx, depth) {
                Some(class) => {
                    let found = self.member(class, name, ctx, depth + 1);
                    if found.types.is_empty() {
                        ScopeRef::Missing
                    } else {
                        ScopeRef::Types(found.types)
                    }
                }
                None => ScopeRef::Missing,
            },
            ScopeRef::External(mut path) => {
                path.push(name.to_string());
                ScopeRef::External(path)
            }
            ScopeRef::Missing => ScopeRef::Missing,
        }
    }

    fn lookup_scope(&self, path: &[String], ctx: &Ctx, depth: u32) -> ScopeRef {
        let Some((first, rest)) = path.split_first() else {
            return ScopeRef::Namespace(Vec::new());
        };
        let mut scope = self.lookup_first(first, ctx, depth);
        let unknown_here = matches!(scope, ScopeRef::Missing);
        if unknown_here && !rest.is_empty() && !self.scope_names.contains(first) {
            // `std::…`, `testing::…`: the first name is no namespace or
            // class of the repository.
            return ScopeRef::External(path.to_vec());
        }
        for segment in rest {
            scope = self.step(scope, segment, ctx, depth);
        }
        scope
    }

    /// The one type meant among same-named candidates.
    fn choose(&self, types: &[SymId], ctx: &Ctx) -> TypeRef {
        let as_ref = |sym: SymId| match self.m.symbols[sym].kind {
            Kind::Class => TypeRef::Class(sym),
            Kind::TypeAlias => TypeRef::Alias(sym),
            _ => TypeRef::Enum,
        };
        let linked: Vec<SymId> = types
            .iter()
            .copied()
            .filter(|&s| self.linked_in(s, ctx))
            .collect();
        match linked.as_slice() {
            [] => return TypeRef::Missing,
            [only] => return as_ref(*only),
            _ => {}
        }
        let seen: Vec<SymId> = linked
            .iter()
            .copied()
            .filter(|&s| self.sees(ctx.root, self.m.symbols[s].file))
            .collect();
        if let [only] = seen.as_slice() {
            return as_ref(*only);
        }
        // The same alias written in several headers.
        let first = &self.m.symbols[linked[0]];
        let same_alias = first.kind == Kind::TypeAlias
            && linked.iter().all(|&s| {
                let other = &self.m.symbols[s];
                other.kind == Kind::TypeAlias
                    && other.facts.declared_type == first.facts.declared_type
            });
        if same_alias {
            return TypeRef::Alias(linked[0]);
        }
        TypeRef::Ambiguous(linked)
    }

    fn lookup_type(&self, path: &[String], ctx: &Ctx, depth: u32) -> TypeRef {
        match self.lookup_scope(path, ctx, depth) {
            ScopeRef::Types(types) => self.choose(&types, ctx),
            ScopeRef::External(path) => TypeRef::External(path),
            ScopeRef::Namespace(_) | ScopeRef::Missing => TypeRef::Missing,
        }
    }

    /// The class among candidates, following aliases.
    fn class_among(&self, types: &[SymId], ctx: &Ctx, depth: u32) -> Option<SymId> {
        match self.choose(types, ctx) {
            TypeRef::Class(class) => Some(class),
            TypeRef::Alias(alias) => match self.alias_target(alias, ctx, depth + 1) {
                Ty::Object(class) => Some(class),
                _ => None,
            },
            _ => None,
        }
    }

    fn alias_target(&self, alias: SymId, ctx: &Ctx, depth: u32) -> Ty {
        match &self.m.symbols[alias].facts.declared_type {
            Some(target) => self.eval(target, &self.ctx_of(alias, ctx), depth + 1),
            None => Ty::Unknown,
        }
    }

    fn named_type(&self, path: &[String], args: &[TypeExpr], ctx: &Ctx, depth: u32) -> Ty {
        if let [only] = path {
            match only.as_str() {
                POINTER => {
                    let to = args
                        .first()
                        .map(|a| self.eval(a, ctx, depth + 1))
                        .unwrap_or(Ty::Unknown);
                    return Ty::Pointer(Box::new(to));
                }
                CALLABLE => return Ty::Callable,
                SELF_TYPE => return ctx.class.map(Ty::Object).unwrap_or(Ty::Unknown),
                name if is_primitive(name) => return Ty::Primitive,
                _ => {}
            }
        }
        // `Paths::iterator`, where `Paths` names a library container.
        if let [container @ .., last] = path {
            let iterator = matches!(
                last.as_str(),
                "iterator" | "const_iterator" | "reverse_iterator" | "const_reverse_iterator"
            );
            if iterator && !container.is_empty() && depth < MAX_DEPTH {
                if let Ty::External(outside, inner) =
                    self.named_type(container, args, ctx, depth + 1)
                {
                    match iterated(&outside, &inner) {
                        Ty::Unknown => {}
                        element => return Ty::Iterator(Box::new(element)),
                    }
                }
            }
        }
        let outside = match self.lookup_type(path, ctx, depth) {
            TypeRef::Class(class) => return Ty::Object(class),
            TypeRef::Alias(alias) => return self.alias_target(alias, ctx, depth),
            TypeRef::Enum => return Ty::Primitive,
            TypeRef::Ambiguous(_) => return Ty::Unknown,
            TypeRef::External(path) => path,
            TypeRef::Missing => match path {
                // A class of that name exists, out of scope here: which
                // type this is cannot be told.
                [only] if !self.scope_names.contains(only) => vec![only.clone()],
                _ => return Ty::Unknown,
            },
        };
        let args: Vec<Ty> = args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect();
        match outside.last().map(String::as_str) {
            Some("function") => Ty::Callable,
            Some("iterator" | "const_iterator" | "reverse_iterator" | "const_reverse_iterator")
                if outside.len() >= 2 =>
            {
                match iterated(&outside[..outside.len() - 1], &args) {
                    Ty::Unknown => Ty::External(outside, args),
                    element => Ty::Iterator(Box::new(element)),
                }
            }
            _ => Ty::External(outside, args),
        }
    }

    /// The type of a variable that is not local: a member of the enclosing
    /// class, or a variable of an enclosing namespace.
    fn value_named(&self, path: &[String], ctx: &Ctx, depth: u32) -> Ty {
        let Some((name, qualifier)) = path.split_last() else {
            return Ty::Unknown;
        };
        if !qualifier.is_empty() {
            // `Class::member`.
            return match self.lookup_scope(qualifier, ctx, depth) {
                ScopeRef::Types(types) => match self.class_among(&types, ctx, depth) {
                    Some(class) => self.field_type(class, name, ctx, depth),
                    None => Ty::Unknown,
                },
                ScopeRef::Namespace(namespace) => self.variable_type(&namespace, name, ctx, depth),
                _ => Ty::Unknown,
            };
        }
        let mut class = ctx.class;
        let mut guard = 0;
        while let Some(current) = class {
            let found = self.member(current, name, ctx, depth + 1);
            if let Some((owner, ty)) = found.field {
                return self.eval(&ty, &self.ctx_of(owner, ctx), depth + 1);
            }
            if !found.methods.is_empty() || !found.types.is_empty() {
                return Ty::Unknown;
            }
            class = self.enclosing_class(current, ctx.root);
            guard += 1;
            if guard > 16 {
                break;
            }
        }
        for end in (0..=ctx.ns.len()).rev() {
            let level = &ctx.ns[..end];
            if !self.at_level(level, name, ctx).0.is_empty() {
                return Ty::Unknown;
            }
            match self.variable_type(level, name, ctx, depth) {
                Ty::Unknown => {}
                found => return found,
            }
        }
        Ty::Unknown
    }

    fn variable_type(&self, namespace: &[String], name: &str, ctx: &Ctx, depth: u32) -> Ty {
        let Some(declared) = self.variables.get(namespace).and_then(|n| n.get(name)) else {
            return Ty::Unknown;
        };
        let mut result: Option<Ty> = None;
        for (file, ty) in declared {
            if !self.sees(ctx.root, *file) {
                continue;
            }
            let inside = Ctx {
                root: ctx.root,
                file: *file,
                ns: namespace.to_vec(),
                class: None,
                c: ctx.c,
                opaque: false,
                line: None,
            };
            let ty = self.eval(ty, &inside, depth + 1);
            match &result {
                None => result = Some(ty),
                Some(known) if *known == ty => {}
                Some(_) => return Ty::Unknown,
            }
        }
        result.unwrap_or(Ty::Unknown)
    }

    fn field_type(&self, class: SymId, name: &str, ctx: &Ctx, depth: u32) -> Ty {
        match self.member(class, name, ctx, depth + 1).field {
            Some((owner, ty)) => self.eval(&ty, &self.ctx_of(owner, ctx), depth + 1),
            None => Ty::Unknown,
        }
    }

    /// The declared return type of same-named functions, when they agree.
    fn result_of(&self, functions: &[SymId], ctx: &Ctx, depth: u32) -> Ty {
        let mut result: Option<Ty> = None;
        for &function in functions {
            let s = &self.m.symbols[function];
            let Some(declared) = &s.facts.declared_type else {
                continue;
            };
            let ty = self.eval(declared, &self.ctx_of(function, ctx), depth + 1);
            match &result {
                None => result = Some(ty),
                Some(known) if *known == ty => {}
                Some(_) => return Ty::Unknown,
            }
        }
        result.unwrap_or(Ty::Unknown)
    }

    fn eval(&self, expr: &TypeExpr, ctx: &Ctx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Named { path, args } => self.named_type(path, args, ctx, depth),
            TypeExpr::Item { path } => self.value_named(path, ctx, depth),
            TypeExpr::Field { base, name } => match self.eval(base, ctx, depth + 1) {
                Ty::Object(class) => self.field_type(class, name, ctx, depth),
                Ty::External(path, args) if path.last().is_some_and(|n| n == "pair") => {
                    let index = usize::from(name == "second");
                    if name == "first" || name == "second" {
                        args.get(index).cloned().unwrap_or(Ty::Unknown)
                    } else {
                        Ty::Unknown
                    }
                }
                _ => Ty::Unknown,
            },
            TypeExpr::Deref(inner) => {
                let inner = self.eval(inner, ctx, depth + 1);
                self.dereferenced(inner, ctx, depth)
            }
            TypeExpr::Inner(inner) => match self.eval(inner, ctx, depth + 1) {
                Ty::Pointer(to) => *to,
                Ty::External(path, args) => element_of(&path, &args),
                Ty::Object(class) => {
                    let found = self.member(class, "operator[]", ctx, depth + 1);
                    self.result_of(&found.methods, ctx, depth)
                }
                _ => Ty::Unknown,
            },
            TypeExpr::Call {
                form,
                name,
                qualifier,
                receiver,
            } => match (form, receiver) {
                (CallForm::Method, Some(receiver)) => {
                    let receiver = self.eval(receiver, ctx, depth + 1);
                    self.method_result(&receiver, name, ctx, depth)
                }
                // A call through a local value.
                (_, Some(_)) => Ty::Unknown,
                (CallForm::Path, None) => self.path_result(qualifier, name, ctx, depth),
                (_, None) => self.free_result(name, ctx, depth),
            },
            _ => Ty::Unknown,
        }
    }

    /// What `*value` and `value->` give.
    fn dereferenced(&self, ty: Ty, ctx: &Ctx, depth: u32) -> Ty {
        match ty {
            Ty::Pointer(to) => *to,
            Ty::Iterator(element) => *element,
            Ty::External(path, args) => match path.last().map(String::as_str) {
                Some("unique_ptr" | "shared_ptr" | "weak_ptr" | "auto_ptr" | "optional") => {
                    args.into_iter().next().unwrap_or(Ty::Unknown)
                }
                _ => Ty::Unknown,
            },
            Ty::Object(class) => {
                // A class with `operator->` or `operator*` stands for what
                // those return.
                for operator in ["operator->", "operator*"] {
                    let found = self.member(class, operator, ctx, depth + 1);
                    match self.result_of(&found.methods, ctx, depth + 1) {
                        Ty::Unknown => {}
                        Ty::Pointer(to) => return *to,
                        other => return other,
                    }
                }
                Ty::Unknown
            }
            _ => Ty::Unknown,
        }
    }

    fn method_result(&self, receiver: &Ty, name: &str, ctx: &Ctx, depth: u32) -> Ty {
        match receiver {
            Ty::Object(class) => {
                let found = self.member(*class, name, ctx, depth + 1);
                self.result_of(&found.methods, ctx, depth)
            }
            // What a range-based `for` over a plain array starts from.
            Ty::Pointer(_) if name == "begin" => receiver.clone(),
            Ty::External(path, args) => library_method(path, args, name),
            _ => Ty::Unknown,
        }
    }

    fn free_result(&self, name: &str, ctx: &Ctx, depth: u32) -> Ty {
        let mut class = ctx.class;
        let mut guard = 0;
        while let Some(current) = class {
            let found = self.member(current, name, ctx, depth + 1);
            if !found.methods.is_empty() {
                return self.result_of(&found.methods, ctx, depth);
            }
            if !found.types.is_empty() {
                return self.constructed(&found.types, ctx, depth);
            }
            if found.field.is_some() {
                return Ty::Unknown;
            }
            class = self.enclosing_class(current, ctx.root);
            guard += 1;
            if guard > 16 {
                break;
            }
        }
        match self.lookup_name(name, ctx) {
            Named::Symbols(syms) => self.result_of_named(&syms, ctx, depth),
            _ => Ty::Unknown,
        }
    }

    fn result_of_named(&self, syms: &[SymId], ctx: &Ctx, depth: u32) -> Ty {
        let functions = self.functions_in(syms);
        if !functions.is_empty() {
            return self.result_of(&functions, ctx, depth);
        }
        self.constructed(&self.types_in(syms), ctx, depth)
    }

    /// `Name(args)` where `Name` is a type: a value of that type.
    fn constructed(&self, types: &[SymId], ctx: &Ctx, depth: u32) -> Ty {
        match self.choose(types, ctx) {
            TypeRef::Class(class) => Ty::Object(class),
            TypeRef::Alias(alias) => self.alias_target(alias, ctx, depth),
            TypeRef::Enum => Ty::Primitive,
            _ => Ty::Unknown,
        }
    }

    fn path_result(&self, qualifier: &[String], name: &str, ctx: &Ctx, depth: u32) -> Ty {
        match self.lookup_scope(qualifier, ctx, depth) {
            ScopeRef::Namespace(namespace) => {
                let (found, _) = self.at_level(&namespace, name, ctx);
                self.result_of_named(&found, ctx, depth)
            }
            ScopeRef::Types(types) => match self.class_among(&types, ctx, depth) {
                Some(class) => {
                    let found = self.member(class, name, ctx, depth + 1);
                    if !found.methods.is_empty() {
                        self.result_of(&found.methods, ctx, depth)
                    } else {
                        self.constructed(&found.types, ctx, depth)
                    }
                }
                None => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    // ------------------------------------------------------------------
    // Choosing a definition
    // ------------------------------------------------------------------

    /// Declarations and definitions of the same function, grouped: one
    /// group per overload.
    fn overloads(&self, functions: &[SymId], ctx: &Ctx) -> Vec<Vec<SymId>> {
        let mut groups: Vec<(usize, Vec<String>, Vec<SymId>)> = Vec::new();
        for &function in functions {
            let params = &self.m.symbols[function].facts.params;
            let key: Vec<String> = params.iter().map(type_key).collect();
            match groups.iter_mut().find(|(_, k, _)| *k == key) {
                Some((_, _, members)) => members.push(function),
                None => groups.push((params.len(), key, vec![function])),
            }
        }
        // Parameters spelled differently may still be the same types: an
        // alias in one place, what it names in the other.
        if groups.len() > 1 {
            let types: Vec<Vec<Ty>> = groups
                .iter()
                .map(|(_, _, members)| self.parameter_types(members, ctx))
                .collect();
            for later in (1..groups.len()).rev() {
                let same = (0..later).find(|&earlier| {
                    groups[earlier].0 == groups[later].0
                        && groups[earlier]
                            .1
                            .iter()
                            .zip(&groups[later].1)
                            .enumerate()
                            .all(|(index, (a, b))| {
                                a == b
                                    || same_spelled_differently(
                                        types[earlier].get(index),
                                        types[later].get(index),
                                    )
                            })
                });
                if let Some(earlier) = same {
                    let moved = std::mem::take(&mut groups[later].2);
                    groups[earlier].2.extend(moved);
                }
            }
            groups.retain(|(_, _, members)| !members.is_empty());
        }
        // A declaration and a definition may spell a parameter differently
        // (`size_t` and `unsigned long`). A member function defined out of
        // line must be declared in its class: when one overload of some
        // arity is only declared, and one other is only defined, out of
        // line, they are one.
        let defined = |members: &[SymId]| members.iter().any(|&f| has_body(&self.m.symbols[f]));
        let declared = |members: &[SymId]| {
            members.iter().any(|&f| {
                let s = &self.m.symbols[f];
                !has_body(s) || s.facts.owner.is_none()
            })
        };
        let mut arities: Vec<usize> = groups.iter().map(|(arity, _, _)| *arity).collect();
        arities.sort_unstable();
        arities.dedup();
        for arity in arities {
            let only_declared: Vec<usize> = (0..groups.len())
                .filter(|&i| groups[i].0 == arity && !defined(&groups[i].2))
                .collect();
            let only_defined: Vec<usize> = (0..groups.len())
                .filter(|&i| groups[i].0 == arity && !declared(&groups[i].2))
                .collect();
            if let ([declaration], [definition]) =
                (only_declared.as_slice(), only_defined.as_slice())
            {
                let moved = std::mem::take(&mut groups[*definition].2);
                groups[*declaration].2.extend(moved);
            }
        }
        groups
            .into_iter()
            .map(|(_, _, members)| members)
            .filter(|members| !members.is_empty())
            .collect()
    }

    /// Can one overload take this many arguments?
    fn accepts(&self, overload: &[SymId], arguments: u32) -> bool {
        let arguments = arguments as usize;
        let mut parameters = 0;
        let mut defaults = 0;
        let mut variadic = false;
        for &function in overload {
            let s = &self.m.symbols[function];
            parameters = parameters.max(s.facts.params.len());
            variadic |= has(s, VARIADIC);
            for decorator in &s.decorators {
                if let Some(count) = decorator.strip_prefix(DEFAULTS) {
                    defaults = defaults.max(count.parse().unwrap_or(0));
                }
            }
        }
        arguments + defaults >= parameters && (variadic || arguments <= parameters)
    }

    /// The parameter types of an overload, read where it is declared.
    fn parameter_types(&self, overload: &[SymId], ctx: &Ctx) -> Vec<Ty> {
        let Some(&function) = overload.first() else {
            return Vec::new();
        };
        let inside = self.ctx_of(function, ctx);
        self.m.symbols[function]
            .facts
            .params
            .iter()
            .map(|p| self.eval(p, &inside, 1))
            .collect()
    }

    /// Drop the overloads an argument's type rules out. Where one overload
    /// takes exactly the type passed, the language prefers it to any that
    /// would need a conversion; an argument or parameter whose type cannot
    /// be read rules nothing out.
    fn by_argument_types(
        &self,
        overloads: Vec<Vec<SymId>>,
        passed: Passed,
        ctx: &Ctx,
    ) -> Vec<Vec<SymId>> {
        if overloads.len() < 2 || passed.types.is_empty() {
            return overloads;
        }
        let arguments: Vec<Ty> = passed.types.iter().map(|a| self.eval(a, ctx, 1)).collect();
        if arguments.iter().all(|a| *a == Ty::Unknown) {
            return overloads;
        }
        let parameters: Vec<Vec<Ty>> = overloads
            .iter()
            .map(|o| self.parameter_types(o, ctx))
            .collect();
        let mut keep = vec![true; overloads.len()];
        for (index, argument) in arguments.iter().enumerate() {
            let fits: Vec<Option<bool>> = parameters
                .iter()
                .map(|p| p.get(index).and_then(|p| same_type(argument, p)))
                .collect();
            let exact = fits.contains(&Some(true));
            for (overload, fit) in fits.iter().enumerate() {
                let parameter = parameters[overload].get(index);
                let cannot_take = parameter.is_some_and(|p| !self.converts(argument, p, ctx));
                if *fit == Some(false) && (exact || cannot_take) {
                    keep[overload] = false;
                }
            }
        }
        if !keep.contains(&true) {
            // Every overload was ruled out: something was misread.
            return overloads;
        }
        overloads
            .into_iter()
            .zip(keep)
            .filter_map(|(overload, kept)| kept.then_some(overload))
            .collect()
    }

    /// Could a value of type `argument` be passed where `parameter` is
    /// expected, when they are not the same type? Only a parameter that is
    /// a class of the repository can be ruled out: its constructors are
    /// all known, and one of them would have to take the argument.
    fn converts(&self, argument: &Ty, parameter: &Ty, ctx: &Ctx) -> bool {
        let Ty::Object(class) = parameter else {
            return true;
        };
        match argument {
            Ty::Unknown => return true,
            // A derived class, or one that declares a conversion.
            Ty::Object(from) => {
                if self.derives_from(*from, *class, ctx, 0) {
                    return true;
                }
                let converting = self.members.get(from).is_some_and(|members| {
                    members.keys().any(|name| name.starts_with("operator "))
                });
                if converting {
                    return true;
                }
            }
            _ => {}
        }
        let class_name = &self.m.symbols[*class].name;
        let constructors = self
            .members
            .get(class)
            .and_then(|m| m.get(class_name))
            .map(|syms| self.functions_in(syms))
            .unwrap_or_default();
        constructors.iter().any(|&constructor| {
            let params = self.parameter_types(&[constructor], ctx);
            let takes_one = self.accepts(&[constructor], 1);
            takes_one
                && params
                    .first()
                    .is_some_and(|first| same_type(argument, first) != Some(false))
        })
    }

    /// The definition a call of these same-named functions runs.
    fn pick(&self, functions: &[SymId], passed: Passed, ctx: &Ctx) -> Pick {
        let linked: Vec<SymId> = functions
            .iter()
            .copied()
            .filter(|&f| self.linked_in(f, ctx))
            .collect();
        if linked.is_empty() {
            return Pick::Hidden(functions.to_vec());
        }
        // C has one function per name.
        let mut overloads = if ctx.c {
            vec![linked]
        } else {
            self.overloads(&linked, ctx)
        };
        if let (Some(count), false) = (passed.count, ctx.c) {
            overloads.retain(|o| self.accepts(o, count));
            if overloads.is_empty() {
                return Pick::Mismatch(functions.to_vec());
            }
            overloads = self.by_argument_types(overloads, passed, ctx);
        }
        let definitions = |overload: &[SymId]| -> Vec<SymId> {
            let bodies: Vec<SymId> = overload
                .iter()
                .copied()
                .filter(|&f| has_body(&self.m.symbols[f]))
                .collect();
            if !bodies.is_empty() {
                return bodies;
            }
            // `virtual f() = 0;` with no body anywhere is what a call
            // through the interface names.
            overload
                .iter()
                .copied()
                .filter(|&f| has(&self.m.symbols[f], PURE_VIRTUAL))
                .collect()
        };
        if overloads.len() > 1 {
            let mut all: Vec<SymId> = overloads.iter().flat_map(|o| definitions(o)).collect();
            if all.is_empty() {
                all = overloads.concat();
            }
            return Pick::Several(all);
        }
        let Some(overload) = overloads.pop() else {
            return Pick::Hidden(functions.to_vec());
        };
        let found = definitions(&overload);
        match found.as_slice() {
            [] => Pick::Undefined(overload),
            [only] => Pick::One(*only),
            _ => self.narrow(found, &overload, ctx),
        }
    }

    /// Several definitions of one function: the build compiles one of
    /// them. The files this one includes may say which.
    fn narrow(&self, definitions: Vec<SymId>, overload: &[SymId], ctx: &Ctx) -> Pick {
        let near: Vec<SymId> = definitions
            .iter()
            .copied()
            .filter(|&d| self.sees(ctx.root, self.m.symbols[d].file))
            .collect();
        match near.as_slice() {
            // The one this file has itself, but only under a test that
            // does not hold at the call: without it the call means another.
            [only] if self.conditional_for(*only, ctx) => return Pick::Several(definitions),
            [only] => return Pick::One(*only),
            [] => {}
            _ => return Pick::Several(near),
        }
        // A header this file includes declares the function, and one
        // definition's file includes that header too.
        let headers: Vec<FileIdx> = overload
            .iter()
            .map(|&f| &self.m.symbols[f])
            .filter(|s| !has_body(s) && self.sees(ctx.root, s.file))
            .map(|s| s.file)
            .collect();
        let supported: Vec<SymId> = definitions
            .iter()
            .copied()
            .filter(|&d| {
                let closure = self.compute_closure(self.m.symbols[d].file);
                headers.iter().any(|h| closure.files.contains(h))
            })
            .collect();
        match supported.as_slice() {
            [only] => Pick::One(*only),
            _ => Pick::Several(definitions),
        }
    }

    // ------------------------------------------------------------------
    // Decisions
    // ------------------------------------------------------------------

    /// How a definition found by name is known to be the one meant, as
    /// the label of the link; `Label::Unknown` when nothing in the file
    /// says so.
    fn file_label(&self, target: SymId, group: &[SymId], ctx: &Ctx) -> (Label, String) {
        let name = &self.m.symbols[target].name;
        let file = self.m.symbols[target].file;
        if file == ctx.root {
            return (Label::SameFile, format!("`{name}` is defined in this file"));
        }
        if self.included_here(ctx, file) {
            return (
                Label::Import,
                format!(
                    "`{name}` is defined in `{}`, which this file includes",
                    self.path(file)
                ),
            );
        }
        let declared: Vec<FileIdx> = group
            .iter()
            .map(|&f| self.m.symbols[f].file)
            .filter(|&f| f != file)
            .collect();
        if let Some(&header) = declared.iter().find(|&&f| self.included_here(ctx, f)) {
            return (
                Label::Import,
                format!(
                    "`{name}` is declared in `{}`, which this file includes, and defined in `{}`",
                    self.path(header),
                    self.path(file)
                ),
            );
        }
        let sometimes = std::iter::once(file)
            .chain(declared)
            .find(|&f| self.sees(ctx.root, f));
        match sometimes {
            Some(seen) => (
                Label::Unknown,
                format!(
                    "`{name}` is declared in `{}`, which this file includes under a condition only; otherwise a header from outside the repository stands in its place",
                    self.path(seen)
                ),
            ),
            None => (
                Label::Unknown,
                format!(
                    "`{name}` is defined in `{}`; this file includes neither that file nor a declaration of the function",
                    self.path(file)
                ),
            ),
        }
    }

    fn same_named(&self, name: &str) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .free_functions
            .get(name)
            .into_iter()
            .chain(self.member_functions.get(name))
            .flatten()
            .copied()
            .filter(|&f| has_body(&self.m.symbols[f]))
            .collect();
        out.truncate(MAX_CANDIDATES);
        out
    }

    fn is_function_name(&self, name: &str) -> bool {
        self.free_functions.contains_key(name) || self.member_functions.contains_key(name)
    }

    fn unknown(&self, name: &str, why: impl Into<String>) -> Decision {
        let mut decision = Decision::unlinked(Label::Unknown, why);
        decision.candidates = self.same_named(name);
        decision
    }

    fn external(why: impl Into<String>) -> Decision {
        Decision::unlinked(Label::External, why)
    }

    fn undefined(&self, declarations: &[SymId], name: &str) -> Decision {
        // `const int PRIV(table)[] = …` is read as a declaration of a
        // function `PRIV`. Nothing defines one; a macro of that name does.
        if self.macros.contains_key(name) {
            return Decision::unlinked(Label::Macro, format!("`{name}` is a macro"));
        }
        if let Some(decision) = self.defined_by_macro(name) {
            return decision;
        }
        let at = declarations
            .first()
            .map(|&d| self.path(self.m.symbols[d].file))
            .unwrap_or_default();
        Self::external(format!(
            "`{name}` is declared in `{at}`; the repository has no definition of it"
        ))
    }

    /// `DEFINE_METHOD(type, name) { … }` and `DEFINE_STACK(entry)`: a
    /// macro given this name where a declaration stands may define the
    /// function, and one given a part of the name may paste the rest to
    /// it (`entry##_push`). What a macro expands to is not read.
    fn defined_by_macro(&self, name: &str) -> Option<Decision> {
        if let Some(by) = self.macro_named.get(name) {
            return Some(self.unknown(
                name,
                format!("`{name}` is passed to the macro `{by}`, which may define it"),
            ));
        }
        let (part, by) = self.pasted_from(name)?;
        Some(self.unknown(
            name,
            format!("the macro `{by}` is given `{part}` and may define `{name}`"),
        ))
    }

    /// A part of `name` that is passed to a macro, with the macro. A part
    /// is one word of the name or several, as `_` or a capital after a
    /// small letter set them apart: `sk_ENTRY_push` has `ENTRY` in it,
    /// `printf` has no `int`.
    fn pasted_from(&self, name: &str) -> Option<(String, String)> {
        if let Some(known) = self.pasted.borrow().get(name) {
            return known.clone();
        }
        let mut found = None;
        if !self.macro_named.is_empty() {
            let letters: Vec<(usize, char)> = name.char_indices().collect();
            let mut bounds = vec![0];
            for pair in letters.windows(2) {
                let ((_, before), (at, after)) = (pair[0], pair[1]);
                let capital = after.is_uppercase() && !before.is_uppercase() && before != '_';
                if before == '_' || after == '_' || capital {
                    bounds.push(at);
                }
            }
            bounds.push(name.len());
            'parts: for (nth, start) in bounds.iter().enumerate() {
                for end in bounds.iter().skip(nth + 1) {
                    let part = name.get(*start..*end).unwrap_or_default();
                    if part.len() == name.len() {
                        continue;
                    }
                    if let Some(by) = self.macro_named.get(part) {
                        found = Some((part.to_string(), by.clone()));
                        break 'parts;
                    }
                }
            }
        }
        self.pasted
            .borrow_mut()
            .insert(name.to_string(), found.clone());
        found
    }

    /// Every candidate has internal linkage in a file this one does not
    /// include.
    fn hidden(&self, name: &str, candidates: &[SymId], ctx: &Ctx) -> Decision {
        if self.sees_all_it_can(ctx.root) {
            Self::external(format!(
                "`{name}` is defined in the repository only with internal linkage, in files this one does not include"
            ))
        } else {
            let mut decision = Decision::unlinked(
                Label::Unknown,
                format!(
                    "`{name}` has internal linkage elsewhere, and what this file can see is not fully known"
                ),
            );
            decision.candidates = candidates.iter().copied().take(MAX_CANDIDATES).collect();
            decision
        }
    }

    /// The verdict on a call whose functions were found but not decided.
    fn unpicked(&self, pick: Pick, name: &str, ctx: &Ctx) -> Decision {
        match pick {
            Pick::One(_) => self.unknown(name, format!("`{name}` was found and not linked")),
            Pick::Several(candidates) => Decision::ambiguous(
                candidates,
                format!("several definitions of `{name}` fit this call"),
            ),
            Pick::Undefined(declarations) => self.undefined(&declarations, name),
            Pick::Hidden(candidates) => self.hidden(name, &candidates, ctx),
            Pick::Mismatch(candidates) => {
                let mut decision = Decision::unlinked(
                    Label::Unknown,
                    format!("no declaration of `{name}` in scope takes this many arguments"),
                );
                decision.candidates = candidates
                    .into_iter()
                    .filter(|&f| has_body(&self.m.symbols[f]))
                    .take(MAX_CANDIDATES)
                    .collect();
                decision
            }
        }
    }

    /// A call of functions found by scope rules. `why` says how they were
    /// found when it was not by plain lookup.
    fn function_decision(
        &self,
        functions: &[SymId],
        call: &CallRow,
        passed: Passed,
        ctx: &Ctx,
        why: Option<String>,
    ) -> Decision {
        match self.pick(functions, passed, ctx) {
            Pick::One(target) => {
                let (label, found) = self.file_label(target, functions, ctx);
                match why {
                    Some(why) if call.form == CallForm::Path || call.qualifier.is_some() => {
                        Decision::linked(target, Label::Qualified, why)
                    }
                    Some(why) => Decision::linked(target, Label::Scope, why),
                    None if label == Label::Unknown => self.unknown(&call.callee_name, found),
                    None => Decision::linked(target, label, found),
                }
            }
            other => self.unpicked(other, &call.callee_name, ctx),
        }
    }

    /// A call of member functions found in the receiver's class.
    fn method_decision(
        &self,
        methods: &[SymId],
        call: &CallRow,
        passed: Passed,
        ctx: &Ctx,
        why: &str,
    ) -> Decision {
        match self.pick(methods, passed, ctx) {
            Pick::One(target) => {
                let label = if call.form == CallForm::Path || call.qualifier.is_some() {
                    Label::Qualified
                } else {
                    Label::ReceiverType
                };
                Decision::linked(target, label, why)
            }
            other => self.unpicked(other, &call.callee_name, ctx),
        }
    }

    /// The constructor a call selects, when that can be told. A class
    /// always has a copy constructor, declared or not: a single argument
    /// selects a declared constructor only when its type is known not to
    /// be the class itself.
    fn constructor(&self, class: SymId, passed: Passed, ctx: &Ctx) -> Option<SymId> {
        let class_name = &self.m.symbols[class].name;
        let constructors: Vec<SymId> = self
            .members
            .get(&class)
            .and_then(|m| m.get(class_name))
            .map(|syms| self.functions_in(syms))
            .unwrap_or_default();
        if constructors.is_empty() {
            return None;
        }
        let mut candidates = constructors;
        if passed.count == Some(1) {
            let argument = passed
                .types
                .first()
                .map(|a| self.eval(a, ctx, 1))
                .unwrap_or(Ty::Unknown);
            let copies = match argument {
                Ty::Unknown => return None,
                Ty::Object(other) => self.derives_from(other, class, ctx, 0),
                _ => false,
            };
            if copies {
                // A declared copy constructor takes the class itself.
                candidates.retain(|&c| {
                    let params = self.parameter_types(&[c], ctx);
                    params.len() == 1 && params[0] == Ty::Object(class)
                });
                if candidates.is_empty() {
                    return None;
                }
            }
        }
        match self.pick(&candidates, passed, ctx) {
            Pick::One(target) => Some(target),
            _ => None,
        }
    }

    /// `Name(args)` or `new Name(args)` where `Name` is a type. The call
    /// runs the constructor the arguments select; when that cannot be
    /// told, or the class declares none, what is constructed is the class.
    fn construct(&self, types: &[SymId], call: &CallRow, passed: Passed, ctx: &Ctx) -> Decision {
        let name = &call.callee_name;
        let class = match self.choose(types, ctx) {
            TypeRef::Class(class) => class,
            TypeRef::Alias(alias) => match self.alias_target(alias, ctx, 0) {
                Ty::Object(class) => class,
                Ty::Unknown => {
                    return self
                        .unknown(name, format!("what the alias `{name}` names is not known"))
                }
                _ => {
                    return Self::external(format!(
                        "`{name}` is an alias of a type outside the repository"
                    ))
                }
            },
            TypeRef::Ambiguous(candidates) => {
                return Decision::ambiguous(
                    candidates,
                    format!("several types named `{name}` are visible here"),
                )
            }
            _ => {
                return Decision::unlinked(
                    Label::Builtin,
                    format!("`{name}(…)` converts to a type that has no constructor"),
                )
            }
        };
        let (target, what) = match self.constructor(class, passed, ctx) {
            Some(constructor) => (constructor, "its constructor"),
            None => (class, "the class"),
        };
        if let Some(qualifier) = call.qualifier.as_deref() {
            return Decision::linked(
                target,
                Label::Qualified,
                format!("`{qualifier}::{name}` names {what}"),
            );
        }
        let (label, why) = self.file_label(class, &[class], ctx);
        if label == Label::Unknown {
            return self.unknown(name, why);
        }
        Decision::linked(target, label, format!("{why}; the call runs {what}"))
    }

    /// The namespaces of the classes passed as arguments: a function
    /// declared beside the class of an argument is found through it.
    fn argument_namespaces(&self, passed: Passed, ctx: &Ctx) -> Vec<Vec<String>> {
        let mut out: Vec<Vec<String>> = Vec::new();
        for argument in passed.types {
            let mut ty = self.eval(argument, ctx, 1);
            while let Ty::Pointer(inner) = ty {
                ty = *inner;
            }
            let Ty::Object(class) = ty else { continue };
            let namespace = without_anonymous(&self.m.symbols[class].facts.module);
            if !out.contains(&namespace) {
                out.push(namespace);
            }
        }
        out
    }

    /// A name that scope rules do not reach.
    fn unreached(&self, call: &CallRow, passed: Passed, open_base: bool, ctx: &Ctx) -> Decision {
        let name = call.callee_name.as_str();
        if !ctx.c {
            // Argument-dependent lookup.
            let mut found: Vec<SymId> = Vec::new();
            let mut through = String::new();
            for namespace in self.argument_namespaces(passed, ctx) {
                let functions = self.functions_in(&self.at_level(&namespace, name, ctx).0);
                if !functions.is_empty() && through.is_empty() {
                    through = namespace.join("::");
                }
                for function in functions {
                    if !found.contains(&function) {
                        found.push(function);
                    }
                }
            }
            if !found.is_empty() {
                let why = format!(
                    "`{name}` is declared in `{through}`, the namespace of an argument's type"
                );
                return self.function_decision(&found, call, passed, ctx, Some(why));
            }
        }
        if self.macros.contains_key(name) {
            return Decision::unlinked(Label::Macro, format!("`{name}` is a macro"));
        }
        if name.starts_with("__builtin_") {
            return Decision::unlinked(Label::Builtin, format!("`{name}` is a compiler built-in"));
        }
        let functions = self
            .free_functions
            .get(name)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let reachable: Vec<SymId> = functions
            .iter()
            .copied()
            .filter(|&f| self.linked_in(f, ctx))
            .collect();
        if !reachable.is_empty() && !ctx.c {
            // Declared in a namespace this call does not name: only the
            // types of its arguments could bring it in.
            let mut decision = Decision::unlinked(
                Label::Unknown,
                format!("`{name}` is declared in a namespace that is not in scope here"),
            );
            decision.candidates = reachable.into_iter().take(MAX_CANDIDATES).collect();
            return decision;
        }
        if (open_base || ctx.opaque) && self.member_functions.contains_key(name) {
            let why = if ctx.opaque {
                format!("`{name}` may be a member of the class a macro puts this definition in")
            } else {
                format!("`{name}` may be inherited from a base class that could not be read")
            };
            return self.unknown(name, why);
        }
        if let Some(decision) = self.defined_by_macro(name) {
            return decision;
        }
        if !functions.is_empty() {
            return self.hidden(name, functions, ctx);
        }
        Self::external(format!("the repository declares no function `{name}`"))
    }

    fn resolve_free(&self, call: &CallRow, ctx: &Ctx) -> Decision {
        let name = &call.callee_name;
        let (held, types) = call_site_parts(call.receiver_type.as_ref());
        let passed = Passed {
            count: call.arg_count,
            types,
        };
        if held.is_some() {
            return Decision::unlinked(
                Label::Local,
                format!("`{name}` is a local variable: the call goes through the value it holds"),
            );
        }
        // Members of the enclosing classes: an implicit `this`.
        let mut open_base = false;
        let mut class = ctx.class;
        let mut guard = 0;
        while let Some(current) = class {
            let found = self.member(current, name, ctx, 0);
            if !found.methods.is_empty() {
                let class_name = &self.m.symbols[current].name;
                return self.method_decision(
                    &found.methods,
                    call,
                    passed,
                    ctx,
                    &format!("`{class_name}`, the class this is written in, provides `{name}`"),
                );
            }
            if found.field.is_some() {
                return Decision::unlinked(
                    Label::Local,
                    format!("`{name}` is a data member: the call goes through the value it holds"),
                );
            }
            if !found.types.is_empty() {
                return self.construct(&found.types, call, passed, ctx);
            }
            open_base |= found.open;
            class = self.enclosing_class(current, ctx.root);
            guard += 1;
            if guard > 16 {
                break;
            }
        }
        match self.lookup_name(name, ctx) {
            Named::Symbols(syms) => {
                let functions = self.functions_in(&syms);
                if functions.is_empty() && ctx.c {
                    // C has no constructors: `(count_t)(n)` is a cast.
                    Decision::unlinked(
                        Label::Builtin,
                        format!("`{name}` is a type: `({name})(…)` is a cast"),
                    )
                } else if functions.is_empty() {
                    self.construct(&self.types_in(&syms), call, passed, ctx)
                } else {
                    self.function_decision(&functions, call, passed, ctx, None)
                }
            }
            // The preprocessor runs first: a macro of that name is what
            // `name(…)` invokes, whatever variable shares the name.
            Named::Variable if self.macros.contains_key(name.as_str()) => {
                Decision::unlinked(Label::Macro, format!("`{name}` is a macro"))
            }
            Named::Variable => Decision::unlinked(
                Label::Local,
                format!("`{name}` is a variable: the call goes through the value it holds"),
            ),
            Named::External(path) => {
                Self::external(format!("`{}` is outside the repository", path.join("::")))
            }
            Named::None => self.unreached(call, passed, open_base, ctx),
        }
    }

    fn resolve_path(&self, call: &CallRow, ctx: &Ctx) -> Decision {
        let name = &call.callee_name;
        let (_, types) = call_site_parts(call.receiver_type.as_ref());
        let passed = Passed {
            count: call.arg_count,
            types,
        };
        let written = call.qualifier.as_deref().unwrap_or_default();
        let absolute = written.starts_with("::");
        let qualifier: Vec<String> = written
            .split("::")
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect();
        let global = Ctx {
            ns: Vec::new(),
            class: None,
            ..ctx.clone()
        };
        let from = if absolute { &global } else { ctx };
        let named = format!("`{}::{name}` names it", written.trim_start_matches("::"));
        match self.lookup_scope(&qualifier, from, 0) {
            ScopeRef::Namespace(namespace) => {
                let (found, _) = self.at_level(&namespace, name, ctx);
                let functions = self.functions_in(&found);
                if !functions.is_empty() {
                    return self.function_decision(&functions, call, passed, ctx, Some(named));
                }
                let types = self.types_in(&found);
                if !types.is_empty() {
                    return self.construct(&types, call, passed, ctx);
                }
                if self.variable_at(&namespace, name, ctx) {
                    return Decision::unlinked(
                        Label::Local,
                        format!(
                            "`{written}::{name}` is a variable: the call goes through its value"
                        ),
                    );
                }
                self.unknown(
                    name,
                    format!(
                        "the namespace `{written}` declares no `{name}` that this file can name"
                    ),
                )
            }
            ScopeRef::Types(types) => {
                let Some(class) = self.class_among(&types, ctx, 0) else {
                    return self.unknown(name, format!("what `{written}` names is not known"));
                };
                let found = self.member(class, name, ctx, 0);
                if !found.methods.is_empty() {
                    return self.method_decision(&found.methods, call, passed, ctx, &named);
                }
                if !found.types.is_empty() {
                    return self.construct(&found.types, call, passed, ctx);
                }
                if found.field.is_some() {
                    return Decision::unlinked(
                        Label::Local,
                        format!(
                            "`{written}::{name}` is a data member: the call goes through its value"
                        ),
                    );
                }
                self.absent(class, name, found.open)
            }
            ScopeRef::External(path) => Self::external(format!(
                "`{}::{name}` is outside the repository",
                path.join("::")
            )),
            ScopeRef::Missing => {
                let first = qualifier.first().map(String::as_str).unwrap_or_default();
                if self.is_type_parameter(first, call, ctx) {
                    self.unknown(name, format!("`{first}` is a template parameter"))
                } else if self.scope_names.contains(first) && self.is_function_name(name) {
                    self.unknown(name, format!("what `{written}` names is not in scope here"))
                } else {
                    Self::external(format!(
                        "`{written}` is no namespace or class of the repository"
                    ))
                }
            }
        }
    }

    /// A class of the repository has no member of this name.
    fn absent(&self, class: SymId, name: &str, open: bool) -> Decision {
        let class_name = &self.m.symbols[class].name;
        if open && !self.member_functions.contains_key(name) {
            return Self::external(format!(
                "`{class_name}` has no `{name}`; a base class outside the repository provides it"
            ));
        }
        self.unknown(
            name,
            format!("`{class_name}` declares no `{name}` that could be read"),
        )
    }

    fn resolve_new(&self, call: &CallRow, ctx: &Ctx) -> Decision {
        let name = &call.callee_name;
        let (_, types) = call_site_parts(call.receiver_type.as_ref());
        let passed = Passed {
            count: call.arg_count,
            types,
        };
        // In a constructor's initialiser list a data member is written like
        // a base class: `: Base(1), member_(2)`.
        if let (None, Some(class)) = (&call.qualifier, ctx.class) {
            let found = self.member(class, name, ctx, 0);
            if found.field.is_some() {
                return Decision::unlinked(
                    Label::Local,
                    format!("`{name}` is a data member being initialised, not a call"),
                );
            }
        }
        let mut path: Vec<String> = call
            .qualifier
            .as_deref()
            .unwrap_or_default()
            .split("::")
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect();
        path.push(name.clone());
        match self.lookup_scope(&path, ctx, 0) {
            ScopeRef::Types(types) => self.construct(&types, call, passed, ctx),
            ScopeRef::External(path) => Self::external(format!(
                "`{}` is a type outside the repository",
                path.join("::")
            )),
            _ => {
                let mut candidates: Vec<SymId> = self
                    .classes
                    .iter()
                    .filter(|(path, _)| path.last().is_some_and(|last| last == name))
                    .flat_map(|(_, classes)| classes.iter().copied())
                    .collect();
                if candidates.is_empty() && !self.scope_names.contains(name) {
                    Self::external(format!("the repository defines no type `{name}`"))
                } else {
                    let mut decision = Decision::unlinked(
                        Label::Unknown,
                        format!("no type `{name}` is in scope here"),
                    );
                    candidates.sort_unstable();
                    candidates.truncate(MAX_CANDIDATES);
                    decision.candidates = candidates;
                    decision
                }
            }
        }
    }

    fn resolve_method(&self, call: &CallRow, ctx: &Ctx) -> Decision {
        let name = &call.callee_name;
        if ctx.c {
            // C has no member functions.
            return Decision::unlinked(
                Label::Local,
                format!("`{name}` is a struct member: the call goes through the pointer it holds"),
            );
        }
        if call.qualifier.is_some() {
            // `p->Base::f()` says whose `f` it is.
            return self.resolve_path(call, ctx);
        }
        let (receiver, types) = call_site_parts(call.receiver_type.as_ref());
        let passed = Passed {
            count: call.arg_count,
            types,
        };
        let receiver = receiver
            .map(|r| self.eval(r, ctx, 0))
            .unwrap_or(Ty::Unknown);
        match receiver {
            Ty::Object(class) => {
                let class_name = &self.m.symbols[class].name;
                if let Some(destroyed) = name.strip_prefix('~') {
                    let found = self.member(class, &format!("~{class_name}"), ctx, 0);
                    if found.methods.is_empty() {
                        return Decision::unlinked(
                            Label::Builtin,
                            format!("`{destroyed}` declares no destructor"),
                        );
                    }
                    return self.method_decision(
                        &found.methods,
                        call,
                        passed,
                        ctx,
                        &format!("the receiver is a `{class_name}`"),
                    );
                }
                let found = self.member(class, name, ctx, 0);
                if !found.methods.is_empty() {
                    return self.method_decision(
                        &found.methods,
                        call,
                        passed,
                        ctx,
                        &format!("the receiver is a `{class_name}`, which provides `{name}`"),
                    );
                }
                if found.field.is_some() {
                    return Decision::unlinked(
                        Label::Local,
                        format!(
                            "`{name}` is a data member of `{class_name}`: the call goes through its value"
                        ),
                    );
                }
                self.absent(class, name, found.open)
            }
            Ty::External(path, _) => {
                let written = path.join("::");
                // A bare name the repository does not define is a library
                // type, unless what defines it was not read.
                let certain = path.len() > 1
                    || path.first().is_some_and(|only| is_standard_type(only))
                    || !self.member_functions.contains_key(name.as_str());
                if certain {
                    Self::external(format!(
                        "the receiver is a `{written}`, a type outside the repository"
                    ))
                } else {
                    self.unknown(
                        name,
                        format!("the receiver's type `{written}` is not defined in the repository"),
                    )
                }
            }
            Ty::Iterator(_) => Self::external("the receiver is an iterator of a library container"),
            Ty::Pointer(_) | Ty::Callable | Ty::Primitive | Ty::Unknown => {
                self.unknown(name, "the receiver's type could not be read")
            }
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let ctx = self.ctx_for_call(call);
        match call.form {
            CallForm::Method => self.resolve_method(call, &ctx),
            CallForm::Path => self.resolve_path(call, &ctx),
            CallForm::New => self.resolve_new(call, &ctx),
            CallForm::Free | CallForm::Macro => self.resolve_free(call, &ctx),
            // The C and C++ parser records no values passed by name.
            CallForm::Value => Decision::unlinked(Label::Value, "a name passed as a value"),
        }
    }
}

/// `container[i]` for a library container.
fn element_of(path: &[String], args: &[Ty]) -> Ty {
    let index = match path.last().map(String::as_str) {
        Some("map" | "unordered_map" | "multimap") => 1,
        Some("vector" | "deque" | "array" | "span" | "unique_ptr" | "basic_string_view") => 0,
        _ => return Ty::Unknown,
    };
    args.get(index).cloned().unwrap_or(Ty::Unknown)
}

/// What iterating a library container yields.
fn iterated(path: &[String], args: &[Ty]) -> Ty {
    match path.last().map(String::as_str) {
        Some("map" | "unordered_map" | "multimap") if args.len() >= 2 => Ty::External(
            vec!["std".to_string(), "pair".to_string()],
            args.iter().take(2).cloned().collect(),
        ),
        Some(
            "vector" | "deque" | "list" | "forward_list" | "array" | "set" | "multiset"
            | "unordered_set" | "span" | "initializer_list" | "queue" | "stack",
        ) => args.first().cloned().unwrap_or(Ty::Unknown),
        _ => Ty::Unknown,
    }
}

fn mentions_repository(ty: &Ty) -> bool {
    match ty {
        Ty::Object(_) | Ty::Unknown => true,
        Ty::Pointer(inner) | Ty::Iterator(inner) => mentions_repository(inner),
        Ty::External(_, args) => args.iter().any(mentions_repository),
        Ty::Callable | Ty::Primitive => false,
    }
}

/// What a member function of a library type returns, for the ones that
/// hand out what the type holds.
fn library_method(path: &[String], args: &[Ty], name: &str) -> Ty {
    let kind = path.last().map(String::as_str).unwrap_or_default();
    let first = || args.first().cloned().unwrap_or(Ty::Unknown);
    let smart = matches!(kind, "unique_ptr" | "shared_ptr" | "weak_ptr" | "auto_ptr");
    match name {
        "get" | "release" if smart => Ty::Pointer(Box::new(first())),
        "lock" if kind == "weak_ptr" => Ty::External(
            vec!["std".to_string(), "shared_ptr".to_string()],
            args.to_vec(),
        ),
        "value" if kind == "optional" => first(),
        "load" | "exchange" if kind == "atomic" => first(),
        "front" | "back" | "top" => iterated(path, args),
        "at" => element_of(path, args),
        "data" if matches!(kind, "vector" | "array" | "span") => Ty::Pointer(Box::new(first())),
        "begin" | "end" | "cbegin" | "cend" | "rbegin" | "rend" | "find" | "lower_bound"
        | "upper_bound" => match iterated(path, args) {
            Ty::Unknown => Ty::Unknown,
            element => Ty::Iterator(Box::new(element)),
        },
        // Anything else of a library type that holds no type of the
        // repository returns a library value. A bare name the repository
        // does not define stays one: that it is a library type is inferred.
        _ if !args.iter().any(mentions_repository) => {
            let returned = format!("{name}()");
            match path {
                [only] if !is_standard_type(only) => {
                    Ty::External(vec![format!("{only}::{returned}")], Vec::new())
                }
                _ => Ty::External(vec![path.join("::"), returned], Vec::new()),
            }
        }
        _ => Ty::Unknown,
    }
}
