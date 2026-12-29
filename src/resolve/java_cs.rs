//! Java and C# call resolution.
//!
//! The two languages bind names the same way in the parts that decide a
//! call, so one resolver serves both, with the differences spelled out
//! where they matter.
//!
//! - A bare call `m(…)` is looked up in the enclosing classes from the
//!   innermost out; the first whose members (declared or inherited) include
//!   an `m` is where it is decided. Then static imports (Java) or
//!   `using static` (C#).
//! - A call on a value goes through the value's static type: the methods of
//!   that type and of its supertypes, an override standing for what it
//!   overrides. A C# extension method is reached when the type has no
//!   member of that name.
//! - `new T(…)` names a constructor of `T`.
//! - Overloads are chosen as the languages do: the methods that can take
//!   the arguments, first without boxing and varargs, then with boxing,
//!   then with varargs, and of those the most specific. Where an argument's
//!   type cannot be read and two overloads remain, the call is ambiguous.
//!
//! Type names are found in the enclosing classes and their supertypes, the
//! file, single-type imports, the package and on-demand imports (Java), or
//! in the namespaces enclosing the code and the usings of each (C#).
//!
//! `crate::parse::class_facts` documents the facts each call row carries.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use crate::parse::class_facts::{
    ANONYMOUS, ARRAY, AWAIT, CLASS_LITERAL, CONSTRUCTOR, EACH, ENUM_CONSTANT, EXTENSION, INT,
    LAMBDA, LOCAL, METHOD_REF, NULL, OP, STATIC, SUPER, THIS,
};
use crate::parse::types::{BindingKind, CallForm, Language, TypeExpr};

use super::java_cs_lib as lib;
use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 40;
/// How many evaluations may be nested in all.
const MAX_ACTIVE: u32 = 120;
/// How many same-named definitions an unlinked call lists.
const MAX_CANDIDATES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Java,
    CSharp,
}

/// The type of a value, as far as the index can tell.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// A value of a class, interface or enum of the repository (by the
    /// first of its declarations), with type arguments.
    Inst(SymId, Vec<Ty>),
    /// A type named where a value is expected: its static members.
    Class(SymId),
    /// A type from outside the repository, by the name known for it.
    Ext(String, Vec<Ty>),
    Prim(String),
    Array(Box<Ty>),
    Null,
    IntLit,
    /// A type parameter with its bounds.
    Param(String, Vec<Ty>),
    /// A package or namespace named as the start of a path.
    Package(String),
    /// `super` (`base`) inside this class.
    Super(SymId),
    Lambda(usize),
    MethodRef,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tri {
    No,
    Maybe,
    Yes,
}

impl Tri {
    fn and(self, other: Tri) -> Tri {
        self.min(other)
    }
}

/// Where an expression is evaluated.
#[derive(Clone)]
struct Ctx {
    file: FileIdx,
    /// The definition it is written in.
    sym: Option<SymId>,
    /// C#: the namespace it is written in, dotted.
    ns: Rc<str>,
    lang: Lang,
    depth: u32,
}

impl Ctx {
    fn deeper(&self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self.clone()
        }
    }
}

/// An import, a static import or a using.
#[derive(Debug, Clone)]
struct Import {
    /// The local name; empty for an on-demand import or a using of a
    /// namespace.
    name: String,
    target: Vec<String>,
    glob: bool,
    is_static: bool,
    /// C#: the namespace block it is written in, dotted.
    scope: String,
    /// C#: `global using`, which holds in every file.
    global: bool,
}

/// The supertypes of a class, nearest first.
#[derive(Debug, Default)]
struct Closure {
    /// Repository types: the class itself first, each with the type
    /// arguments it is reached with, in terms of the class's own type
    /// parameters, and whether it is reached through superclasses only.
    entries: Vec<(SymId, Vec<Ty>, bool)>,
    /// Library supertypes.
    external: Vec<(String, Vec<Ty>)>,
    /// Some supertype could not be read.
    unresolved: bool,
}

impl Closure {
    fn contains(&self, sym: SymId) -> bool {
        self.entries.iter().any(|(s, _, _)| *s == sym)
    }

    /// Could a member come from outside the repository?
    fn open(&self) -> bool {
        self.unresolved
            || self
                .external
                .iter()
                .any(|(name, _)| !matches!(lib::simple(name), "Object"))
    }
}

/// What a type name refers to.
#[derive(Debug, Clone, PartialEq)]
enum Found {
    Sym(SymId, Label),
    Ext(String),
    Param(String, Vec<TypeExpr>, SymId),
    Unknown,
}

/// What the resolver found for a call.
enum Outcome {
    Linked {
        target: SymId,
        label: Label,
        why: String,
        /// The type the call's value has, where known.
        receiver: Option<Ty>,
    },
    Ambiguous {
        candidates: Vec<SymId>,
        why: String,
        receiver: Option<Ty>,
    },
    Unknown {
        candidates: Vec<SymId>,
        why: String,
    },
    External {
        why: String,
        /// The library type the method was looked up on, and the arity.
        on: Option<Ty>,
    },
    Local {
        why: String,
    },
}

/// One argument at a call.
struct Arg {
    ty: Ty,
    name: Option<String>,
}

/// One parameter of a candidate.
#[derive(Debug, Clone)]
struct Param {
    name: String,
    ty: Ty,
    varargs: bool,
    default: bool,
}

/// The result of choosing among overloads.
enum Choice {
    One(SymId),
    Several(Vec<SymId>),
    None,
}

/// How a method is reached: the label a link gets, and the class of the
/// value the call goes through, which decides protected access.
#[derive(Clone, Copy)]
struct Reach {
    label: Label,
    via: Option<SymId>,
}

/// A call as written.
struct Site<'a> {
    form: CallForm,
    name: &'a str,
    receiver: &'a TypeExpr,
    args: &'a [TypeExpr],
    type_args: &'a [TypeExpr],
}

/// Where a type name was written: file, definition, namespace, the name
/// and the number of type arguments (C#).
type TypeKey = (FileIdx, Option<SymId>, Rc<str>, String, Option<usize>);
/// Methods found for a name with the class that declares each, shared
/// between lookups.
type Members = Rc<Vec<(SymId, SymId)>>;

pub struct JavaCsResolver<'m> {
    m: &'m Model,
    /// Java: the package of each file, dotted.
    package: HashMap<FileIdx, String>,
    /// Every package and namespace, and every prefix of one.
    namespaces: HashSet<String>,
    /// Type declarations by full name (C#: with the number of type
    /// parameters), several for a C# partial type.
    types: HashMap<String, Vec<SymId>>,
    /// The full name of each type declaration that has one.
    full: HashMap<SymId, String>,
    /// Top-level types by package or namespace and simple name.
    top: HashMap<String, HashMap<String, Vec<SymId>>>,
    /// Declarations written directly inside another, by parent and name.
    members: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    /// Fields, properties and enum constants of each class declaration.
    fields: HashMap<SymId, HashMap<String, TypeExpr>>,
    /// Supertypes as written, by class declaration.
    supers: HashMap<SymId, Vec<TypeExpr>>,
    imports: HashMap<FileIdx, Vec<Import>>,
    /// C# extension methods by name.
    extensions: HashMap<String, Vec<SymId>>,
    /// Java and C# methods by name.
    callables: HashMap<String, Vec<SymId>>,
    /// Java and C# types by simple name.
    type_names: HashMap<String, Vec<SymId>>,
    closures: RefCell<HashMap<SymId, Rc<Closure>>>,
    in_progress: RefCell<HashSet<SymId>>,
    /// How many evaluations are under way, however each was reached:
    /// declarations are evaluated in their own context, which starts its
    /// depth afresh.
    active: std::cell::Cell<u32>,
    /// How many evaluations were cut short by that bound: what was found
    /// while one was is not kept.
    cuts: std::cell::Cell<u64>,
    /// Each symbol's own index, to lend as a group of one.
    ids: Vec<SymId>,
    /// The declarations of a C# partial type, in order, by each of them.
    groups: HashMap<SymId, Vec<SymId>>,
    /// Top-level types of each Java file, by name.
    file_types: HashMap<FileIdx, HashMap<String, SymId>>,
    /// Type names already looked up, by where they were written.
    type_cache: RefCell<HashMap<TypeKey, Found>>,
    method_cache: RefCell<HashMap<(SymId, String), Members>>,
    /// Parameters of each method as declared, before a receiver's type
    /// arguments are put in.
    param_cache: RefCell<HashMap<SymId, Rc<Vec<Param>>>>,
    /// Type parameters with their bounds, by declaration and name.
    type_param_cache: RefCell<HashMap<(SymId, String), Ty>>,
    params_in_progress: RefCell<HashSet<(SymId, String)>>,
}

fn is_marker(expr: &TypeExpr, marker: &str) -> bool {
    matches!(expr, TypeExpr::Named { path, .. } if path.first().map(String::as_str) == Some(marker))
}

fn lang_of(language: Option<Language>) -> Option<Lang> {
    match language {
        Some(Language::Java) => Some(Lang::Java),
        Some(Language::CSharp) => Some(Lang::CSharp),
        _ => None,
    }
}

fn is_primitive(name: &str, lang: Lang) -> bool {
    match lang {
        Lang::Java => matches!(
            name,
            "byte" | "short" | "int" | "long" | "char" | "float" | "double" | "boolean" | "void"
        ),
        Lang::CSharp => matches!(
            name,
            "sbyte"
                | "byte"
                | "short"
                | "ushort"
                | "int"
                | "uint"
                | "long"
                | "ulong"
                | "char"
                | "float"
                | "double"
                | "decimal"
                | "bool"
                | "void"
                | "nint"
                | "nuint"
        ),
    }
}

fn join(parts: &[String]) -> String {
    parts.join(".")
}

fn parent_ns(ns: &str) -> Option<&str> {
    if ns.is_empty() {
        None
    } else {
        Some(ns.rfind('.').map(|i| &ns[..i]).unwrap_or(""))
    }
}

impl<'m> JavaCsResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            package: HashMap::new(),
            namespaces: HashSet::new(),
            types: HashMap::new(),
            full: HashMap::new(),
            top: HashMap::new(),
            members: HashMap::new(),
            fields: HashMap::new(),
            supers: HashMap::new(),
            imports: HashMap::new(),
            extensions: HashMap::new(),
            callables: HashMap::new(),
            type_names: HashMap::new(),
            closures: RefCell::new(HashMap::new()),
            in_progress: RefCell::new(HashSet::new()),
            active: std::cell::Cell::new(0),
            cuts: std::cell::Cell::new(0),
            ids: (0..model.symbols.len()).collect(),
            groups: HashMap::new(),
            file_types: HashMap::new(),
            type_cache: RefCell::new(HashMap::new()),
            method_cache: RefCell::new(HashMap::new()),
            param_cache: RefCell::new(HashMap::new()),
            type_param_cache: RefCell::new(HashMap::new()),
            params_in_progress: RefCell::new(HashSet::new()),
        };
        for (file, info) in model.files.iter().enumerate() {
            let Some(lang) = lang_of(info.language) else {
                continue;
            };
            let mut package = String::new();
            for binding in &info.bindings {
                let scope = join(&binding.module);
                match binding.kind {
                    BindingKind::Module => package = join(&binding.target),
                    BindingKind::Item | BindingKind::Glob => {
                        let mut target = binding.target.clone();
                        let is_static = target.first().is_some_and(|t| t == STATIC);
                        if is_static {
                            target.remove(0);
                        }
                        resolver.imports.entry(file).or_default().push(Import {
                            name: binding.name.clone(),
                            target,
                            glob: binding.kind == BindingKind::Glob,
                            is_static,
                            scope,
                            global: lang == Lang::CSharp && binding.is_public,
                        });
                    }
                    _ => {}
                }
            }
            if lang == Lang::Java {
                resolver.add_namespace(&package);
                resolver.package.insert(file, package.clone());
            }
            for &sym in &info.symbols {
                let s = &model.symbols[sym];
                if s.kind == Kind::Module {
                    continue;
                }
                if let Some(parent) = s.parent {
                    resolver
                        .members
                        .entry(parent)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                }
                if s.kind.is_callable() {
                    resolver
                        .callables
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                    if s.decorators.iter().any(|d| d == EXTENSION) {
                        resolver
                            .extensions
                            .entry(s.name.clone())
                            .or_default()
                            .push(sym);
                    }
                }
                if resolver.is_type(sym) && !resolver.is_anonymous(sym) {
                    resolver
                        .type_names
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                }
            }
            for field in &info.fields {
                if let Some(&class) = field.owner_index.and_then(|i| info.symbols.get(i)) {
                    resolver
                        .fields
                        .entry(class)
                        .or_default()
                        .entry(field.name.clone())
                        .or_insert_with(|| field.ty.clone());
                }
            }
            for heritage in &info.heritage {
                if let Some(&class) = heritage.child_index.and_then(|i| info.symbols.get(i)) {
                    resolver
                        .supers
                        .entry(class)
                        .or_default()
                        .push(heritage.parent.clone());
                }
            }
        }
        // A `global using` holds in every C# file. Which files make one
        // compilation is not known here, so it is every C# file of the
        // repository.
        let mut globals: Vec<Import> = resolver
            .imports
            .values()
            .flatten()
            .filter(|i| i.global)
            .cloned()
            .collect();
        globals.sort_by(|a, b| {
            (&a.target, &a.name, a.is_static).cmp(&(&b.target, &b.name, b.is_static))
        });
        globals.dedup_by(|a, b| {
            a.target == b.target && a.name == b.name && a.is_static == b.is_static
        });
        if !globals.is_empty() {
            for (file, info) in model.files.iter().enumerate() {
                if lang_of(info.language) != Some(Lang::CSharp) {
                    continue;
                }
                let own = resolver.imports.entry(file).or_default();
                for global in &globals {
                    let present = own
                        .iter()
                        .any(|i| i.target == global.target && i.name == global.name && i.global);
                    if !present {
                        own.push(Import {
                            scope: String::new(),
                            ..global.clone()
                        });
                    }
                }
            }
        }
        // Full names, now that every package is known.
        let mut named: Vec<(SymId, String, String, String)> = Vec::new();
        for (sym, symbol) in model.symbols.iter().enumerate() {
            if !resolver.is_type(sym) || resolver.is_anonymous(sym) {
                continue;
            }
            let Some(lang) = resolver.lang(symbol.file) else {
                continue;
            };
            if let Some(full) = resolver.full_name(sym, lang) {
                let ns = resolver.ns_of(sym);
                named.push((sym, full, ns, symbol.name.clone()));
            }
        }
        for (sym, full, ns, name) in named {
            resolver.add_namespace(&ns);
            if model.symbols[sym].parent.is_none() {
                resolver
                    .file_types
                    .entry(model.symbols[sym].file)
                    .or_default()
                    .entry(model.symbols[sym].name.clone())
                    .or_insert(sym);
            }
            if model.symbols[sym]
                .parent
                .is_none_or(|p| !resolver.is_type(p))
            {
                resolver
                    .top
                    .entry(ns)
                    .or_default()
                    .entry(name)
                    .or_default()
                    .push(sym);
            }
            resolver.types.entry(full.clone()).or_default().push(sym);
            resolver.full.insert(sym, full);
        }
        for syms in resolver.types.values() {
            let csharp = syms
                .first()
                .is_some_and(|&s| resolver.lang(model.symbols[s].file) == Some(Lang::CSharp));
            if csharp && syms.len() > 1 {
                let mut group = syms.clone();
                group.sort_unstable();
                for &sym in &group {
                    resolver.groups.insert(sym, group.clone());
                }
            }
        }
        resolver
    }

    fn add_namespace(&mut self, ns: &str) {
        let mut current = ns;
        loop {
            if !self.namespaces.insert(current.to_string()) {
                break;
            }
            match parent_ns(current) {
                Some(parent) => current = parent,
                None => break,
            }
        }
    }

    fn lang(&self, file: FileIdx) -> Option<Lang> {
        lang_of(self.m.files[file].language)
    }

    fn has(&self, sym: SymId, decorator: &str) -> bool {
        self.m.symbols[sym]
            .decorators
            .iter()
            .any(|d| d == decorator)
    }

    fn is_type(&self, sym: SymId) -> bool {
        matches!(
            self.m.symbols[sym].kind,
            Kind::Class | Kind::Interface | Kind::Enum | Kind::Trait
        )
    }

    fn is_anonymous(&self, sym: SymId) -> bool {
        self.has(sym, ANONYMOUS) || self.has(sym, ENUM_CONSTANT)
    }

    fn is_method(&self, sym: SymId) -> bool {
        self.m.symbols[sym].kind.is_callable() && !self.has(sym, CONSTRUCTOR)
    }

    fn is_constructor(&self, sym: SymId) -> bool {
        self.m.symbols[sym].kind.is_callable() && self.has(sym, CONSTRUCTOR)
    }

    fn is_interface(&self, sym: SymId) -> bool {
        self.m.symbols[sym].kind == Kind::Interface
    }

    /// The package (Java) or namespace (C#) a declaration is in.
    fn ns_of(&self, sym: SymId) -> String {
        let s = &self.m.symbols[sym];
        match self.lang(s.file) {
            Some(Lang::Java) => self.package.get(&s.file).cloned().unwrap_or_default(),
            _ => join(&s.facts.module),
        }
    }

    fn full_name(&self, sym: SymId, lang: Lang) -> Option<String> {
        let s = &self.m.symbols[sym];
        let mut name = s.name.clone();
        if lang == Lang::CSharp {
            name = format!("{name}`{}", s.facts.type_params.len());
        }
        match s.parent {
            Some(parent) if self.is_type(parent) => {
                if self.is_anonymous(parent) {
                    return None;
                }
                let outer = self.full_name(parent, lang)?;
                Some(format!("{outer}.{name}"))
            }
            // A class declared in a method body has no name outside it.
            Some(_) => None,
            None => {
                let ns = self.ns_of(sym);
                Some(if ns.is_empty() {
                    name
                } else {
                    format!("{ns}.{name}")
                })
            }
        }
    }

    /// Every declaration of the same type (a C# partial class).
    fn group(&self, sym: SymId) -> &[SymId] {
        match self.groups.get(&sym) {
            Some(group) => group,
            None => std::slice::from_ref(&self.ids[sym]),
        }
    }

    fn canonical(&self, sym: SymId) -> SymId {
        self.group(sym).first().copied().unwrap_or(sym)
    }

    fn ctx_of(&self, sym: SymId) -> Ctx {
        let s = &self.m.symbols[sym];
        Ctx {
            file: s.file,
            sym: Some(sym),
            ns: Rc::from(join(&s.facts.module).as_str()),
            lang: self.lang(s.file).unwrap_or(Lang::Java),
            depth: 0,
        }
    }

    fn describe(&self, sym: SymId) -> String {
        let s = &self.m.symbols[sym];
        format!("{}:{}", self.m.files[s.file].path, s.qualified_name)
    }

    fn same_named(&self, name: &str) -> Vec<SymId> {
        let mut out: Vec<SymId> = self.callables.get(name).cloned().unwrap_or_default();
        out.sort_unstable();
        out.truncate(MAX_CANDIDATES);
        out
    }

    // ------------------------------------------------------------------
    // Type names
    // ------------------------------------------------------------------

    /// The type parameter `name` of an enclosing declaration.
    fn type_param(&self, name: &str, ctx: &Ctx) -> Option<(Vec<TypeExpr>, SymId)> {
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            let s = &self.m.symbols[sym];
            if let Some((_, bounds)) = s.facts.type_params.iter().find(|(n, _)| n == name) {
                return Some((bounds.clone(), sym));
            }
            // A static nested class does not see the outer class's
            // parameters, but nothing it writes can name them either.
            current = s.parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }

    /// A type named `name` declared in `class` or one of its supertypes.
    fn nested_type(
        &self,
        class: SymId,
        name: &str,
        arity: Option<usize>,
        depth: u32,
    ) -> Option<SymId> {
        if depth > 16 {
            return None;
        }
        let closure = self.closure(class);
        for (entry, _, _) in &closure.entries {
            for &decl in self.group(*entry) {
                if let Some(found) = self.members.get(&decl).and_then(|m| m.get(name)) {
                    for &sym in found {
                        if self.is_type(sym)
                            && !self.is_anonymous(sym)
                            && arity
                                .is_none_or(|a| self.m.symbols[sym].facts.type_params.len() == a)
                        {
                            return Some(self.canonical(sym));
                        }
                    }
                }
            }
        }
        None
    }

    fn arity_fits(&self, sym: SymId, arity: Option<usize>) -> bool {
        arity.is_none_or(|a| self.m.symbols[sym].facts.type_params.len() == a)
    }

    /// Resolve a simple type name where `ctx` is written.
    fn simple_type(&self, name: &str, arity: Option<usize>, ctx: &Ctx) -> Found {
        let key = (ctx.file, ctx.sym, ctx.ns.clone(), name.to_string(), arity);
        if let Some(found) = self.type_cache.borrow().get(&key) {
            return found.clone();
        }
        let cuts = self.cuts.get();
        let found = self.simple_type_uncached(name, arity, ctx);
        if self.cuts.get() == cuts {
            self.type_cache.borrow_mut().insert(key, found.clone());
        }
        found
    }

    fn simple_type_uncached(&self, name: &str, arity: Option<usize>, ctx: &Ctx) -> Found {
        if let Some((bounds, owner)) = self.type_param(name, ctx) {
            return Found::Param(name.to_string(), bounds, owner);
        }
        // Enclosing classes and method bodies, innermost first.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_type(sym) {
                if !self.is_anonymous(sym)
                    && self.m.symbols[sym].name == name
                    && self.arity_fits(sym, arity)
                {
                    return Found::Sym(self.canonical(sym), Label::SameFile);
                }
                if let Some(found) = self.nested_type(sym, name, arity, 0) {
                    return Found::Sym(found, self.label_for(found, ctx.file, Label::Scope));
                }
            } else if let Some(local) = self.members.get(&sym).and_then(|m| m.get(name)) {
                if let Some(&found) = local
                    .iter()
                    .find(|&&s| self.is_type(s) && !self.is_anonymous(s))
                {
                    return Found::Sym(found, Label::SameFile);
                }
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        match ctx.lang {
            Lang::Java => self.java_simple_type(name, ctx),
            Lang::CSharp => self.cs_simple_type(name, arity, ctx),
        }
    }

    fn label_for(&self, target: SymId, file: FileIdx, other: Label) -> Label {
        if self.m.symbols[target].file == file {
            Label::SameFile
        } else {
            other
        }
    }

    fn top_named(&self, ns: &str, name: &str, arity: Option<usize>) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .top
            .get(ns)
            .and_then(|t| t.get(name))
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| self.arity_fits(s, arity))
                    .map(|s| self.canonical(s))
                    .collect()
            })
            .unwrap_or_default();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The repository type at a full path, `a.b.C.D`: a package and a top
    /// type, then nested types.
    fn type_at_path(&self, path: &[String], arity: Option<usize>) -> Option<SymId> {
        for split in (0..path.len()).rev() {
            let ns = join(&path[..split]);
            if !self.namespaces.contains(&ns) {
                continue;
            }
            let rest = &path[split..];
            let last = rest.len() == 1;
            let tops = self.top_named(&ns, &rest[0], if last { arity } else { None });
            let Some(&first) = tops.first() else {
                continue;
            };
            if tops.len() > 1 {
                return None;
            }
            let mut current = first;
            for (i, segment) in rest[1..].iter().enumerate() {
                let last = i + 2 == rest.len();
                current = self.nested_type(current, segment, if last { arity } else { None }, 0)?;
            }
            return Some(current);
        }
        None
    }

    fn java_simple_type(&self, name: &str, ctx: &Ctx) -> Found {
        let file = ctx.file;
        // Top-level types of the file.
        if let Some(&sym) = self.file_types.get(&file).and_then(|t| t.get(name)) {
            return Found::Sym(sym, Label::SameFile);
        }
        let imports = self.imports.get(&file).map(Vec::as_slice).unwrap_or(&[]);
        for import in imports {
            if !import.glob && !import.is_static && import.name == name {
                return match self.type_at_path(&import.target, None) {
                    Some(sym) => Found::Sym(sym, Label::Import),
                    None => Found::Ext(join(&import.target)),
                };
            }
        }
        let package = self.package.get(&file).cloned().unwrap_or_default();
        let here = self.top_named(&package, name, None);
        if here.len() == 1 {
            return Found::Sym(here[0], self.label_for(here[0], file, Label::Scope));
        }
        if here.len() > 1 {
            return Found::Unknown;
        }
        let mut found: BTreeSet<SymId> = BTreeSet::new();
        let mut external_glob = false;
        for import in imports {
            if !import.glob || import.is_static {
                continue;
            }
            let ns = join(&import.target);
            let tops = self.top_named(&ns, name, None);
            if !tops.is_empty() {
                found.extend(tops);
                continue;
            }
            match self.type_at_path(&import.target, None) {
                Some(owner) => {
                    if let Some(nested) = self.nested_type(owner, name, None, 0) {
                        found.insert(nested);
                    }
                }
                None => {
                    if !self.namespaces.contains(&ns) {
                        external_glob = true;
                    }
                }
            }
        }
        if found.len() == 1 {
            let sym = *found.iter().next().unwrap_or(&0);
            return Found::Sym(sym, Label::Import);
        }
        if found.len() > 1 {
            return Found::Unknown;
        }
        if lib::is_java_lang(name) && !external_glob {
            return Found::Ext(format!("java.lang.{name}"));
        }
        if self.type_names.contains_key(name) {
            // The repository has such a type, but not in sight here.
            return Found::Unknown;
        }
        if lib::is_java_lang(name) {
            return Found::Ext(format!("java.lang.{name}"));
        }
        Found::Ext(name.to_string())
    }

    fn cs_simple_type(&self, name: &str, arity: Option<usize>, ctx: &Ctx) -> Found {
        let file = ctx.file;
        let imports = self.imports.get(&file).map(Vec::as_slice).unwrap_or(&[]);
        let mut ns: Option<&str> = Some(&ctx.ns);
        while let Some(current) = ns {
            let here = self.top_named(current, name, arity);
            if here.len() == 1 {
                return Found::Sym(here[0], self.label_for(here[0], file, Label::Scope));
            }
            if here.len() > 1 {
                return Found::Unknown;
            }
            // Using aliases, then usings of namespaces, written in this block.
            for import in imports {
                if import.scope == current && !import.glob && import.name == name {
                    return match self.type_at_path(&import.target, arity) {
                        Some(sym) => Found::Sym(sym, Label::Import),
                        None => Found::Ext(join(&import.target)),
                    };
                }
            }
            let mut found: BTreeSet<SymId> = BTreeSet::new();
            for import in imports {
                if import.scope == current && import.glob && !import.is_static {
                    found.extend(self.top_named(&join(&import.target), name, arity));
                }
            }
            if found.len() == 1 {
                let sym = *found.iter().next().unwrap_or(&0);
                return Found::Sym(sym, Label::Import);
            }
            if found.len() > 1 {
                return Found::Unknown;
            }
            ns = parent_ns(current);
        }
        if self.type_names.get(name).is_some_and(|syms| {
            syms.iter().any(|&s| {
                self.lang(self.m.symbols[s].file) == Some(Lang::CSharp) && self.arity_fits(s, arity)
            })
        }) {
            return Found::Unknown;
        }
        match name {
            "String" | "Object" | "Int32" | "Int64" | "Boolean" | "Char" | "Double" | "Type"
            | "Exception" | "Array" | "Enum" | "Attribute" | "Math" | "Convert" | "Console" => {
                Found::Ext(format!("System.{name}"))
            }
            _ => Found::Ext(name.to_string()),
        }
    }

    /// Resolve a type as written (`Named` path and arguments).
    fn written_type(&self, path: &[String], args: &[TypeExpr], ctx: &Ctx) -> Ty {
        let Some(first) = path.first() else {
            return Ty::Unknown;
        };
        if path.len() == 1 && is_primitive(first, ctx.lang) {
            return Ty::Prim(first.clone());
        }
        let arity = (ctx.lang == Lang::CSharp).then_some(args.len());
        let targs = || -> Vec<Ty> { args.iter().map(|a| self.eval(a, &ctx.deeper())).collect() };
        if path.len() == 1 {
            return match self.simple_type(first, arity, ctx) {
                Found::Sym(sym, _) => Ty::Inst(sym, targs()),
                Found::Ext(name) => Ty::Ext(name, targs()),
                Found::Param(name, _, owner) => self.param_ty(owner, &name),
                Found::Unknown => Ty::Unknown,
            };
        }
        match self.qualified_type(path, arity, ctx) {
            Found::Sym(sym, _) => Ty::Inst(sym, targs()),
            Found::Ext(name) => Ty::Ext(name, targs()),
            _ => Ty::Unknown,
        }
    }

    /// `a.b.C` or `Outer.Inner` as a type.
    fn qualified_type(&self, path: &[String], arity: Option<usize>, ctx: &Ctx) -> Found {
        // A type in scope, then its nested types.
        let head_arity = if path.len() == 1 { arity } else { None };
        if let Found::Sym(mut current, _) = self.simple_type(&path[0], head_arity, ctx) {
            for (i, segment) in path[1..].iter().enumerate() {
                let last = i + 2 == path.len();
                match self.nested_type(current, segment, if last { arity } else { None }, 0) {
                    Some(next) => current = next,
                    None => return Found::Unknown,
                }
            }
            return Found::Sym(current, Label::Qualified);
        }
        // C#: a namespace inside one of those enclosing the code.
        if ctx.lang == Lang::CSharp {
            let mut ns: Option<&str> = Some(&ctx.ns);
            while let Some(current) = ns {
                if !current.is_empty() {
                    let head = format!("{current}.{}", path[0]);
                    if self.namespaces.contains(&head) {
                        let mut full: Vec<String> = head.split('.').map(str::to_string).collect();
                        full.extend(path[1..].iter().cloned());
                        if let Some(sym) = self.type_at_path(&full, arity) {
                            return Found::Sym(sym, Label::Qualified);
                        }
                    }
                }
                ns = parent_ns(current);
            }
        }
        match self.simple_type(&path[0], head_arity, ctx) {
            Found::Ext(name) if !self.namespaces.contains(&path[0]) => {
                let rest = join(&path[1..]);
                return Found::Ext(format!("{name}.{rest}"));
            }
            Found::Param(..) => return Found::Unknown,
            _ => {}
        }
        // C#: a using alias of a namespace.
        if ctx.lang == Lang::CSharp {
            if let Some(imports) = self.imports.get(&ctx.file) {
                for import in imports {
                    if !import.glob && import.name == path[0] {
                        let mut full = import.target.clone();
                        full.extend(path[1..].iter().cloned());
                        return match self.type_at_path(&full, arity) {
                            Some(sym) => Found::Sym(sym, Label::Qualified),
                            None => Found::Ext(join(&full)),
                        };
                    }
                }
            }
        }
        match self.type_at_path(path, arity) {
            Some(sym) => Found::Sym(sym, Label::Qualified),
            None => {
                // A namespace of the repository that has no such type.
                let ns = join(&path[..path.len() - 1]);
                let last = path.last().map(String::as_str).unwrap_or_default();
                if self.namespaces.contains(&ns) && self.type_names.contains_key(last) {
                    Found::Unknown
                } else {
                    Found::Ext(join(path))
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Supertypes
    // ------------------------------------------------------------------

    fn own_params(&self, class: SymId) -> Vec<Ty> {
        self.m.symbols[class]
            .facts
            .type_params
            .iter()
            .map(|(name, _)| self.param_ty(class, name))
            .collect()
    }

    /// A type parameter of `owner` with its bounds, as the declaration
    /// that introduces it sees them. A bound naming the parameter itself
    /// (`T : IComparable<T>`) sees it without bounds.
    fn param_ty(&self, owner: SymId, name: &str) -> Ty {
        let key = (owner, name.to_string());
        if let Some(found) = self.type_param_cache.borrow().get(&key) {
            return found.clone();
        }
        if !self.params_in_progress.borrow_mut().insert(key.clone()) {
            return Ty::Param(name.to_string(), Vec::new());
        }
        let cuts = self.cuts.get();
        let written: Vec<TypeExpr> = self.m.symbols[owner]
            .facts
            .type_params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, bounds)| bounds.clone())
            .unwrap_or_default();
        let ctx = self.ctx_of(owner);
        let bounds: Vec<Ty> = written.iter().map(|b| self.eval_type(b, &ctx)).collect();
        let ty = Ty::Param(name.to_string(), bounds);
        self.params_in_progress.borrow_mut().remove(&key);
        if self.cuts.get() == cuts {
            self.type_param_cache.borrow_mut().insert(key, ty.clone());
        }
        ty
    }

    fn closure(&self, class: SymId) -> Rc<Closure> {
        let class = self.canonical(class);
        if let Some(found) = self.closures.borrow().get(&class) {
            return found.clone();
        }
        if !self.in_progress.borrow_mut().insert(class) {
            // A cycle through the type names of a supertype list.
            return Rc::new(Closure {
                entries: vec![(class, self.own_params(class), true)],
                external: Vec::new(),
                unresolved: true,
            });
        }
        let cuts = self.cuts.get();
        let mut closure = Closure::default();
        let mut queue: Vec<(SymId, Vec<Ty>, bool)> = vec![(class, self.own_params(class), true)];
        let mut seen: HashSet<SymId> = HashSet::new();
        let mut index = 0;
        while index < queue.len() && queue.len() < 256 {
            let (sym, args, chain) = queue[index].clone();
            index += 1;
            if !seen.insert(sym) {
                continue;
            }
            closure.entries.push((sym, args.clone(), chain));
            let names: Vec<String> = self.m.symbols[sym]
                .facts
                .type_params
                .iter()
                .map(|(n, _)| n.clone())
                .collect();
            for &decl in self.group(sym) {
                let Some(written) = self.supers.get(&decl) else {
                    continue;
                };
                // Supertypes are named in the scope around the class, with
                // its type parameters in sight.
                let ctx = self.ctx_of(decl);
                for parent in written {
                    let ty = self.eval_type(parent, &ctx);
                    let ty = substitute(ty, &names, &args);
                    match ty {
                        Ty::Inst(parent, parent_args) => {
                            let through_classes = chain && !self.is_interface(parent);
                            queue.push((parent, parent_args, through_classes));
                        }
                        Ty::Ext(name, parent_args) => closure.external.push((name, parent_args)),
                        _ => closure.unresolved = true,
                    }
                }
            }
        }
        self.in_progress.borrow_mut().remove(&class);
        let closure = Rc::new(closure);
        if self.cuts.get() == cuts {
            self.closures.borrow_mut().insert(class, closure.clone());
        }
        closure
    }

    fn is_subclass(&self, class: SymId, of: SymId) -> bool {
        self.closure(class).contains(self.canonical(of))
    }

    /// The type arguments `of` is reached with from a value of `class`
    /// with arguments `args`.
    fn view(&self, class: SymId, args: &[Ty], of: SymId) -> Vec<Ty> {
        let closure = self.closure(class);
        let names: Vec<String> = self.m.symbols[self.canonical(class)]
            .facts
            .type_params
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        let of = self.canonical(of);
        closure
            .entries
            .iter()
            .find(|(s, _, _)| *s == of)
            .map(|(_, reached, _)| {
                reached
                    .iter()
                    .map(|t| substitute(t.clone(), &names, args))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A library supertype of a value, with its arguments, by simple name.
    fn library_view(&self, ty: &Ty, wanted: &dyn Fn(&str) -> bool) -> Option<(String, Vec<Ty>)> {
        match ty {
            Ty::Ext(name, args) if wanted(lib::simple(name)) => Some((name.clone(), args.clone())),
            Ty::Inst(class, args) => {
                let closure = self.closure(*class);
                let names: Vec<String> = self.m.symbols[self.canonical(*class)]
                    .facts
                    .type_params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .collect();
                closure
                    .external
                    .iter()
                    .find(|(name, _)| wanted(lib::simple(name)))
                    .map(|(name, reached)| {
                        (
                            name.clone(),
                            reached
                                .iter()
                                .map(|t| substitute(t.clone(), &names, args))
                                .collect(),
                        )
                    })
            }
            Ty::Param(_, bounds) => bounds.iter().find_map(|b| self.library_view(b, wanted)),
            _ => None,
        }
    }

    // ------------------------------------------------------------------
    // Members
    // ------------------------------------------------------------------

    /// Methods named `name` of a class and its supertypes, an override
    /// standing for the methods it overrides.
    /// Methods named `name` of a class and its supertypes, nearest first,
    /// each with the class whose entry declares it.
    fn member_methods(&self, class: SymId, name: &str) -> Members {
        let key = (class, name.to_string());
        if let Some(found) = self.method_cache.borrow().get(&key) {
            return found.clone();
        }
        let cuts = self.cuts.get();
        let closure = self.closure(class);
        let mut found: Vec<(SymId, SymId)> = Vec::new();
        for (entry, _, _) in &closure.entries {
            for &decl in self.group(*entry) {
                if let Some(syms) = self.members.get(&decl).and_then(|m| m.get(name)) {
                    for &sym in syms {
                        if self.is_method(sym) && !self.has(sym, "explicit") {
                            found.push((sym, *entry));
                        }
                    }
                }
            }
        }
        let found = Rc::new(found);
        if self.cuts.get() == cuts {
            self.method_cache.borrow_mut().insert(key, found.clone());
        }
        found
    }

    /// The methods named `name` a call from `ctx` on a value of `class`
    /// can reach: those it may call, an override standing for the
    /// methods it overrides. A member the code may not call hides nothing
    /// (`protected` in a subclass, called from the base class). Where it
    /// may call none: all of them when `strict` is off, none when on.
    fn reachable_methods(
        &self,
        class: SymId,
        name: &str,
        ctx: &Ctx,
        via: Option<SymId>,
        strict: bool,
    ) -> Vec<SymId> {
        let found = self.member_methods(class, name);
        let mut usable: Vec<(SymId, SymId)> = found
            .iter()
            .copied()
            .filter(|&(m, _)| self.accessible(m, ctx, via))
            .collect();
        if usable.is_empty() && !strict {
            usable = found.as_ref().clone();
        }
        let mut kept: Vec<(SymId, SymId)> = Vec::new();
        for (sym, owner) in usable {
            let overridden = kept.iter().any(|&(nearer, nearer_owner)| {
                nearer_owner != owner
                    && self.is_subclass(nearer_owner, owner)
                    && self.same_signature(nearer, sym)
            });
            if !overridden {
                kept.push((sym, owner));
            }
        }
        kept.into_iter().map(|(s, _)| s).collect()
    }

    /// The outermost class around a declaration.
    fn top_class(&self, sym: SymId) -> SymId {
        let mut current = sym;
        let mut top = sym;
        let mut guard = 0;
        while let Some(parent) = self.m.symbols[current].parent {
            if self.is_type(parent) {
                top = parent;
            }
            current = parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        top
    }

    /// Can the code at `ctx` call `member`? `via` is the class of the
    /// value the call goes through, when it names one.
    ///
    /// Private members are reached from inside the class (Java: inside
    /// its top-level class); protected ones from the class and its
    /// subclasses, through a value of the calling class (Java: also from
    /// the package); package-private ones (Java) from the package.
    /// Members of an interface are public.
    fn accessible(&self, member: SymId, ctx: &Ctx, via: Option<SymId>) -> bool {
        let Some(owner) = self.m.symbols[member].parent.filter(|&p| self.is_type(p)) else {
            return true;
        };
        if self.is_interface(owner) {
            return true;
        }
        let has = |d: &str| self.has(member, d);
        let enclosing = self.enclosing_classes(ctx);
        let inside = |class: SymId| {
            enclosing
                .iter()
                .any(|&e| e == class || self.canonical(e) == self.canonical(class))
        };
        let derived = || {
            enclosing.iter().any(|&e| {
                self.is_subclass(e, owner)
                    && via.is_none_or(|v| self.is_subclass(v, e) || has("static"))
            })
        };
        match ctx.lang {
            Lang::CSharp => {
                if has("public") || (has("internal") && !has("private")) {
                    true
                } else if has("protected") {
                    inside(owner) || derived()
                } else {
                    // `private`, or no modifier: private in a class.
                    inside(owner)
                }
            }
            Lang::Java => {
                let same_package =
                    self.package.get(&ctx.file) == self.package.get(&self.m.symbols[member].file);
                if has("public") {
                    true
                } else if has("private") {
                    enclosing
                        .first()
                        .is_some_and(|&e| self.top_class(e) == self.top_class(owner))
                } else if has("protected") {
                    same_package || inside(owner) || derived()
                } else {
                    same_package
                }
            }
        }
    }

    /// The members of `found` the code can call, or all of them where it
    /// can call none: a rule misread is not to empty the list.
    fn accessible_or_all(&self, found: Vec<SymId>, ctx: &Ctx, via: Option<SymId>) -> Vec<SymId> {
        let reachable: Vec<SymId> = found
            .iter()
            .copied()
            .filter(|&m| self.accessible(m, ctx, via))
            .collect();
        if reachable.is_empty() {
            found
        } else {
            reachable
        }
    }

    /// Parameter types as written, reduced to what tells overloads apart:
    /// the last name of each type, `?` for a type parameter.
    fn signature_key(&self, sym: SymId) -> Vec<String> {
        let s = &self.m.symbols[sym];
        let mut params: HashSet<&str> = s
            .facts
            .type_params
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        if let Some(parent) = s.parent {
            params.extend(
                self.m.symbols[parent]
                    .facts
                    .type_params
                    .iter()
                    .map(|(n, _)| n.as_str()),
            );
        }
        fn head(ty: &TypeExpr, params: &HashSet<&str>) -> String {
            match ty {
                TypeExpr::Named { path, args }
                    if path.first().map(String::as_str) == Some(ARRAY) =>
                {
                    format!(
                        "{}[]",
                        args.first().map(|a| head(a, params)).unwrap_or_default()
                    )
                }
                TypeExpr::Named { path, .. } => {
                    let last = path.last().map(String::as_str).unwrap_or_default();
                    if path.len() == 1 && params.contains(last) {
                        "?".to_string()
                    } else {
                        last.to_string()
                    }
                }
                _ => "?".to_string(),
            }
        }
        s.facts
            .params
            .iter()
            .map(|p| match p {
                TypeExpr::Field { base, name } => {
                    let prefix = if name.starts_with('*') { "*" } else { "" };
                    format!("{prefix}{}", head(base, &params))
                }
                other => head(other, &params),
            })
            .collect()
    }

    fn same_signature(&self, a: SymId, b: SymId) -> bool {
        let (ka, kb) = (self.signature_key(a), self.signature_key(b));
        ka.len() == kb.len()
            && ka.iter().zip(&kb).all(|(x, y)| {
                x == y || x.trim_start_matches('*') == "?" || y.trim_start_matches('*') == "?"
            })
    }

    fn constructors(&self, class: SymId) -> Vec<SymId> {
        let name = &self.m.symbols[class].name;
        let mut out = Vec::new();
        for &decl in self.group(class) {
            if let Some(syms) = self.members.get(&decl).and_then(|m| m.get(name)) {
                out.extend(syms.iter().copied().filter(|&s| self.is_constructor(s)));
            }
        }
        out.sort_unstable();
        out
    }

    /// A field or property of a class or its supertypes: its declared type
    /// and the declaration it is written in.
    fn member_field(&self, class: SymId, name: &str) -> Option<(TypeExpr, SymId, SymId)> {
        let closure = self.closure(class);
        for (entry, _, _) in &closure.entries {
            for &decl in self.group(*entry) {
                if let Some(ty) = self.fields.get(&decl).and_then(|f| f.get(name)) {
                    return Some((ty.clone(), decl, *entry));
                }
            }
        }
        None
    }

    // ------------------------------------------------------------------
    // Values
    // ------------------------------------------------------------------

    /// The innermost class `ctx` is written in.
    fn enclosing_class(&self, ctx: &Ctx) -> Option<SymId> {
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_type(sym) {
                return Some(sym);
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }

    /// The enclosing classes, innermost first.
    fn enclosing_classes(&self, ctx: &Ctx) -> Vec<SymId> {
        let mut out = Vec::new();
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_type(sym) {
                out.push(sym);
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        out
    }

    fn this_type(&self, class: SymId) -> Ty {
        let canonical = if self.is_anonymous(class) {
            class
        } else {
            self.canonical(class)
        };
        Ty::Inst(canonical, self.own_params(canonical))
    }

    /// The type a type expression denotes, written where `ctx` is.
    fn eval_type(&self, expr: &TypeExpr, ctx: &Ctx) -> Ty {
        self.eval(expr, ctx)
    }

    /// The type of the value an expression gives.
    fn eval(&self, expr: &TypeExpr, ctx: &Ctx) -> Ty {
        if ctx.depth > MAX_DEPTH || self.active.get() > MAX_ACTIVE {
            self.cuts.set(self.cuts.get() + 1);
            return Ty::Unknown;
        }
        self.active.set(self.active.get() + 1);
        let ty = self.eval_inner(expr, ctx);
        self.active.set(self.active.get() - 1);
        ty
    }

    fn eval_inner(&self, expr: &TypeExpr, ctx: &Ctx) -> Ty {
        match expr {
            TypeExpr::Unknown => Ty::Unknown,
            TypeExpr::Named { path, args } => {
                let Some(first) = path.first() else {
                    return Ty::Unknown;
                };
                if first.starts_with('#') {
                    return self.eval_marker(first, path, args, ctx);
                }
                self.written_type(path, args, ctx)
            }
            TypeExpr::Item { path } => self.value_path(path, ctx),
            TypeExpr::Call {
                form,
                name,
                receiver: Some(row),
                ..
            } => {
                let TypeExpr::Tuple(parts) = row.as_ref() else {
                    return Ty::Unknown;
                };
                let [receiver, TypeExpr::Tuple(args), TypeExpr::Tuple(type_args)] =
                    parts.as_slice()
                else {
                    return Ty::Unknown;
                };
                let site = Site {
                    form: *form,
                    name,
                    receiver,
                    args,
                    type_args,
                };
                self.call_value(&site, &ctx.deeper())
            }
            TypeExpr::Field { base, name } => {
                if name.starts_with('=') {
                    return self.eval(base, ctx);
                }
                let base = self.eval(base, &ctx.deeper());
                self.member_value(&base, name, ctx)
            }
            TypeExpr::Inner(inner) => {
                let value = self.eval(inner, &ctx.deeper());
                self.element(&value, true, ctx)
            }
            TypeExpr::Union(items) => {
                let types: Vec<Ty> = items.iter().map(|i| self.eval(i, &ctx.deeper())).collect();
                self.join_types(types)
            }
            _ => Ty::Unknown,
        }
    }

    fn eval_marker(&self, first: &str, path: &[String], args: &[TypeExpr], ctx: &Ctx) -> Ty {
        match first {
            THIS => match args.first() {
                None => self
                    .enclosing_class(ctx)
                    .map(|c| self.this_type(c))
                    .unwrap_or(Ty::Unknown),
                Some(TypeExpr::Named { path: outer, .. }) => {
                    let name = outer.last().map(String::as_str).unwrap_or_default();
                    self.enclosing_classes(ctx)
                        .into_iter()
                        .find(|&c| self.m.symbols[c].name == name)
                        .map(|c| self.this_type(c))
                        .unwrap_or(Ty::Unknown)
                }
                Some(_) => Ty::Unknown,
            },
            SUPER => match args.first() {
                None => self
                    .enclosing_class(ctx)
                    .map(|c| {
                        if self.is_anonymous(c) {
                            Ty::Super(c)
                        } else {
                            Ty::Super(self.canonical(c))
                        }
                    })
                    .unwrap_or(Ty::Unknown),
                // `I.super.m()`: the interface's default method.
                Some(iface) => match self.eval_type(iface, ctx) {
                    Ty::Inst(sym, args) => Ty::Inst(sym, args),
                    other => other,
                },
            },
            NULL => Ty::Null,
            INT => Ty::IntLit,
            ARRAY => Ty::Array(Box::new(
                args.first()
                    .map(|a| self.eval_type(a, &ctx.deeper()))
                    .unwrap_or(Ty::Unknown),
            )),
            EACH => {
                let collection = args
                    .first()
                    .map(|a| self.eval(a, &ctx.deeper()))
                    .unwrap_or(Ty::Unknown);
                self.element(&collection, false, ctx)
            }
            LAMBDA => Ty::Lambda(args.len()),
            METHOD_REF => Ty::MethodRef,
            LOCAL => Ty::Unknown,
            AWAIT => {
                let task = args
                    .first()
                    .map(|a| self.eval(a, &ctx.deeper()))
                    .unwrap_or(Ty::Unknown);
                match self.library_view(&task, &|n| matches!(n, "Task" | "ValueTask")) {
                    Some((_, args)) => args.into_iter().next().unwrap_or(Ty::Unknown),
                    None => Ty::Unknown,
                }
            }
            CLASS_LITERAL => {
                let target: Vec<Ty> = args
                    .iter()
                    .map(|a| self.eval_type(a, &ctx.deeper()))
                    .collect();
                match ctx.lang {
                    Lang::Java => Ty::Ext("java.lang.Class".to_string(), target),
                    Lang::CSharp => Ty::Ext("System.Type".to_string(), Vec::new()),
                }
            }
            OP => {
                let op = path.get(1).map(String::as_str).unwrap_or_default();
                let operands: Vec<Ty> = args.iter().map(|a| self.eval(a, &ctx.deeper())).collect();
                self.operator_type(op, &operands, ctx)
            }
            _ => Ty::Unknown,
        }
    }

    fn is_string(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Ext(name, _) if lib::simple(name) == "String")
    }

    fn operator_type(&self, op: &str, operands: &[Ty], ctx: &Ctx) -> Ty {
        let promote = |t: &Ty| -> Option<String> {
            match t {
                Ty::IntLit => Some("int".to_string()),
                Ty::Prim(p) if lib::numeric_rank(p).is_some() => Some(p.clone()),
                Ty::Ext(name, _) if ctx.lang == Lang::Java => lib::unboxed(name)
                    .filter(|p| lib::numeric_rank(p).is_some())
                    .map(str::to_string),
                _ => None,
            }
        };
        if op == "unary" {
            return match operands.first() {
                Some(Ty::IntLit) => Ty::IntLit,
                Some(t) => match promote(t) {
                    Some(p) if lib::numeric_rank(&p) == Some(1) => Ty::Prim("int".to_string()),
                    Some(p) => Ty::Prim(p),
                    None => Ty::Unknown,
                },
                None => Ty::Unknown,
            };
        }
        let (Some(left), Some(right)) = (operands.first(), operands.get(1)) else {
            return Ty::Unknown;
        };
        if op == "+" && (self.is_string(left) || self.is_string(right)) {
            return left.clone().max_string(right);
        }
        if matches!(op, "&" | "|" | "^") {
            let boolean = |t: &Ty| matches!(t, Ty::Prim(p) if p == "boolean" || p == "bool");
            if boolean(left) && boolean(right) {
                return left.clone();
            }
        }
        if matches!(op, "<<" | ">>" | ">>>") {
            return match promote(left) {
                Some(p) if lib::numeric_rank(&p) == Some(1) => Ty::Prim("int".to_string()),
                Some(p) => Ty::Prim(p),
                None => Ty::Unknown,
            };
        }
        if matches!(left, Ty::IntLit) && matches!(right, Ty::IntLit) {
            return Ty::IntLit;
        }
        match (promote(left), promote(right)) {
            (Some(a), Some(b)) => {
                let (ra, rb) = (
                    lib::numeric_rank(&a).unwrap_or(1),
                    lib::numeric_rank(&b).unwrap_or(1),
                );
                let wider = if ra >= rb { a } else { b };
                if lib::numeric_rank(&wider) == Some(1) {
                    Ty::Prim("int".to_string())
                } else {
                    Ty::Prim(wider)
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn join_types(&self, types: Vec<Ty>) -> Ty {
        let known: Vec<Ty> = types
            .into_iter()
            .filter(|t| !matches!(t, Ty::Null))
            .collect();
        let Some(first) = known.first() else {
            return Ty::Null;
        };
        if known.iter().all(|t| t == first) {
            return first.clone();
        }
        if known.iter().all(|t| matches!(t, Ty::IntLit | Ty::Prim(_))) {
            // Mixed numbers: the wider, when every one is a number.
            return Ty::Unknown;
        }
        Ty::Unknown
    }

    /// What iterating or indexing a value gives.
    fn element(&self, value: &Ty, indexed: bool, _ctx: &Ctx) -> Ty {
        match value {
            Ty::Array(element) => (**element).clone(),
            Ty::Ext(..) | Ty::Inst(..) | Ty::Param(..) => {
                let found = self.library_view(value, &|n| lib::element(n, indexed).is_some());
                match found {
                    Some((name, args)) => match lib::element(&name, indexed) {
                        Some(lib::Gives::Arg(i)) => args.get(i).cloned().unwrap_or(Ty::Unknown),
                        Some(lib::Gives::Entry) => Ty::Ext(
                            if self.is_java_name(&name) {
                                "java.util.Map.Entry".to_string()
                            } else {
                                "KeyValuePair".to_string()
                            },
                            args,
                        ),
                        _ => Ty::Unknown,
                    },
                    None => {
                        if let Ty::Inst(class, args) = value {
                            // A C# indexer of a repository class.
                            if let Some((ty, decl, owner)) = self.member_field(*class, "this[]") {
                                return self.field_type(&ty, decl, owner, *class, args);
                            }
                        }
                        Ty::Unknown
                    }
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn is_java_name(&self, name: &str) -> bool {
        name.starts_with("java.") || !name.contains('.')
    }

    /// The type of a field declared in `decl` (a member of `owner`), read
    /// on a value of `class` with type arguments `args`.
    fn field_type(
        &self,
        ty: &TypeExpr,
        decl: SymId,
        owner: SymId,
        class: SymId,
        args: &[Ty],
    ) -> Ty {
        let value = self.eval_type(ty, &self.ctx_of(decl));
        let names: Vec<String> = self.m.symbols[self.canonical(owner)]
            .facts
            .type_params
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        let view = self.view(class, args, owner);
        substitute(value, &names, &view)
    }

    /// The value of `base.name`.
    fn member_value(&self, base: &Ty, name: &str, ctx: &Ctx) -> Ty {
        let instance = match base {
            Ty::Inst(class, args) => Some((*class, args.clone())),
            Ty::Super(class) => Some((*class, self.own_params(*class))),
            _ => None,
        };
        if let Some((class, args)) = instance {
            {
                if let Some((ty, decl, owner)) = self.member_field(class, name) {
                    return self.field_type(&ty, decl, owner, class, &args);
                }
                if ctx.lang == Lang::CSharp {
                    if let Some((lib_name, lib_args)) =
                        self.library_view(base, &|n| lib::property_gives(n, name).is_some())
                    {
                        return self.given(
                            lib::property_gives(&lib_name, name),
                            &lib_args,
                            base,
                            ctx,
                        );
                    }
                }
                return Ty::Unknown;
            }
        }
        match base {
            Ty::Class(class) => {
                if let Some((ty, decl, owner)) = self.member_field(*class, name) {
                    return self.field_type(&ty, decl, owner, *class, &[]);
                }
                let arity = None;
                match self.nested_type(*class, name, arity, 0) {
                    Some(nested) => Ty::Class(nested),
                    None => Ty::Unknown,
                }
            }
            Ty::Package(prefix) => {
                let full = format!("{prefix}.{name}");
                let path: Vec<String> = full.split('.').map(str::to_string).collect();
                if let Some(sym) = self.type_at_path(&path, None) {
                    return Ty::Class(sym);
                }
                if self.namespaces.contains(&full) {
                    return Ty::Package(full);
                }
                Ty::Unknown
            }
            Ty::Array(_) if name == "length" || name == "Length" => Ty::Prim("int".to_string()),
            Ty::Ext(lib_name, lib_args) if ctx.lang == Lang::CSharp => {
                self.given(lib::property_gives(lib_name, name), lib_args, base, ctx)
            }
            _ => Ty::Unknown,
        }
    }

    fn given(&self, gives: Option<lib::Gives>, args: &[Ty], receiver: &Ty, ctx: &Ctx) -> Ty {
        match gives {
            Some(lib::Gives::Arg(i)) => args.get(i).cloned().unwrap_or(Ty::Unknown),
            Some(lib::Gives::Same) => receiver.clone(),
            Some(lib::Gives::Wrapping(name, i)) => {
                let inner = args.get(i).cloned().unwrap_or(Ty::Unknown);
                if name == ARRAY {
                    Ty::Array(Box::new(inner))
                } else {
                    Ty::Ext(name.to_string(), vec![inner])
                }
            }
            Some(lib::Gives::Entry) => Ty::Ext("Entry".to_string(), args.to_vec()),
            Some(lib::Gives::Plain(name)) => Ty::Ext(
                match (ctx.lang, name) {
                    (Lang::Java, "String") => "java.lang.String".to_string(),
                    (Lang::CSharp, "String") => "System.String".to_string(),
                    _ => name.to_string(),
                },
                Vec::new(),
            ),
            Some(lib::Gives::Primitive(p)) => Ty::Prim(p.to_string()),
            None => Ty::Unknown,
        }
    }

    /// The value a name or dotted chain of names gives: a field of an
    /// enclosing class, a type, or a package and what is in it.
    fn value_path(&self, path: &[String], ctx: &Ctx) -> Ty {
        let Some(head) = path.first() else {
            return Ty::Unknown;
        };
        let mut value = self.name_value(head, ctx);
        let mut rest = &path[1..];
        if matches!(value, Ty::Unknown) && path.len() > 1 {
            // A qualified type name, `a.b.C.f`.
            for split in (2..=path.len()).rev() {
                if let Found::Sym(sym, _) = self.qualified_type(&path[..split], None, ctx) {
                    value = Ty::Class(sym);
                    rest = &path[split..];
                    break;
                }
            }
        }
        for segment in rest {
            value = self.member_value(&value, segment, ctx);
            if matches!(value, Ty::Unknown) {
                break;
            }
        }
        value
    }

    /// What a bare name in an expression is, where no local binds it.
    fn name_value(&self, name: &str, ctx: &Ctx) -> Ty {
        // A field of an enclosing class, declared or inherited.
        for class in self.enclosing_classes(ctx) {
            let canonical = if self.is_anonymous(class) {
                class
            } else {
                self.canonical(class)
            };
            if let Some((ty, decl, owner)) = self.member_field(canonical, name) {
                let args = self.own_params(canonical);
                return self.field_type(&ty, decl, owner, canonical, &args);
            }
        }
        // A static import of a field.
        if let Some(imports) = self.imports.get(&ctx.file) {
            for import in imports.iter().filter(|i| i.is_static) {
                let owner_path: &[String] = if import.glob {
                    &import.target
                } else if import.name == name {
                    &import.target[..import.target.len().saturating_sub(1)]
                } else {
                    continue;
                };
                if let Some(owner) = self.type_at_path(owner_path, None) {
                    if let Some((ty, decl, field_owner)) = self.member_field(owner, name) {
                        return self.field_type(&ty, decl, field_owner, owner, &[]);
                    }
                }
            }
        }
        // A type.
        match self.simple_type(name, None, ctx) {
            Found::Sym(sym, _) => return Ty::Class(sym),
            // A library type named through an import, or one of the
            // platform's. A bare name nothing declares may be a local the
            // parser did not bind.
            Found::Ext(full) if full.contains('.') && !self.namespaces.contains(name) => {
                return Ty::Ext(full, Vec::new());
            }
            _ => {}
        }
        if self.namespaces.contains(name) {
            return Ty::Package(name.to_string());
        }
        Ty::Unknown
    }

    // ------------------------------------------------------------------
    // Arguments and overloads
    // ------------------------------------------------------------------

    fn args_of(&self, args: &[TypeExpr], ctx: &Ctx) -> Vec<Arg> {
        args.iter()
            .map(|arg| match arg {
                TypeExpr::Field { base, name } if name.starts_with('=') => Arg {
                    ty: self.eval(base, &ctx.deeper()),
                    name: Some(name.trim_start_matches('=').to_string()),
                },
                other => Arg {
                    ty: self.eval(other, &ctx.deeper()),
                    name: None,
                },
            })
            .collect()
    }

    /// The parameters of a candidate as seen from a value of `receiver`.
    fn params_of(&self, cand: SymId, receiver: Option<&Ty>) -> Vec<Param> {
        let declared = self.declared_params(cand);
        let s = &self.m.symbols[cand];
        let owner = s.parent.filter(|&p| self.is_type(p));
        match (owner, receiver) {
            (Some(owner), Some(Ty::Inst(class, args))) => {
                let names: Vec<String> = self.m.symbols[self.canonical(owner)]
                    .facts
                    .type_params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .collect();
                let view = self.view(*class, args, owner);
                declared
                    .iter()
                    .map(|p| Param {
                        ty: substitute(p.ty.clone(), &names, &view),
                        ..p.clone()
                    })
                    .collect()
            }
            _ => declared.as_ref().clone(),
        }
    }

    /// The parameters of a method as it declares them.
    fn declared_params(&self, cand: SymId) -> Rc<Vec<Param>> {
        if let Some(found) = self.param_cache.borrow().get(&cand) {
            return found.clone();
        }
        let cuts = self.cuts.get();
        let s = &self.m.symbols[cand];
        let ctx = self.ctx_of(cand);
        let params: Vec<Param> = s
            .facts
            .params
            .iter()
            .map(|p| {
                let (ty, name) = match p {
                    TypeExpr::Field { base, name } => (base.as_ref(), name.as_str()),
                    other => (other, ""),
                };
                Param {
                    name: name.trim_start_matches(['*', '=']).to_string(),
                    ty: self.eval_type(ty, &ctx),
                    varargs: name.starts_with('*'),
                    default: name.starts_with('='),
                }
            })
            .collect();
        let params = Rc::new(params);
        if self.cuts.get() == cuts {
            self.param_cache.borrow_mut().insert(cand, params.clone());
        }
        params
    }

    /// Can a value of `arg` be passed where `param` is expected? Phase 1
    /// allows no boxing, phase 2 allows boxing.
    fn compatible(&self, arg: &Ty, param: &Ty, phase: u8, lang: Lang) -> Tri {
        let boxing = phase >= 2;
        let object = |name: &str| matches!(lib::simple(name), "Object");
        match (arg, param) {
            (_, Ty::Param(_, bounds)) if bounds.is_empty() => match arg {
                Ty::Prim(_) | Ty::IntLit if lang == Lang::Java && !boxing => Tri::No,
                _ => Tri::Yes,
            },
            (Ty::Unknown, _) | (_, Ty::Unknown) => Tri::Maybe,
            (_, Ty::Param(_, bounds)) => bounds.iter().fold(Tri::Yes, |all, b| {
                all.and(self.compatible(arg, b, phase, lang))
            }),
            (Ty::Param(_, bounds), _) => {
                if bounds
                    .iter()
                    .any(|b| self.compatible(b, param, phase, lang) == Tri::Yes)
                    || matches!(param, Ty::Ext(n, _) if object(n))
                {
                    Tri::Yes
                } else {
                    Tri::Maybe
                }
            }
            (Ty::Null, Ty::Prim(_)) => Tri::No,
            (Ty::Null, _) => Tri::Yes,
            (Ty::IntLit, Ty::Prim(p)) => {
                if lib::widens("int", p, lang == Lang::CSharp) {
                    Tri::Yes
                } else if lang == Lang::CSharp && lib::numeric_rank(p).is_some() {
                    // A constant converts to a narrower type when it fits.
                    Tri::Maybe
                } else {
                    Tri::No
                }
            }
            (Ty::IntLit, _) => self.compatible(&Ty::Prim("int".to_string()), param, phase, lang),
            (Ty::Prim(a), Ty::Prim(b)) => {
                if lib::widens(a, b, lang == Lang::CSharp) {
                    Tri::Yes
                } else {
                    Tri::No
                }
            }
            (Ty::Prim(p), Ty::Ext(name, _)) => {
                if !boxing {
                    return Tri::No;
                }
                let simple = lib::simple(name);
                match lang {
                    Lang::Java => {
                        if lib::boxed(p) == Some(simple)
                            || matches!(simple, "Object" | "Serializable" | "Comparable")
                            || (simple == "Number" && lib::numeric_rank(p).is_some())
                        {
                            Tri::Yes
                        } else {
                            Tri::No
                        }
                    }
                    Lang::CSharp => {
                        if matches!(
                            simple,
                            "Object"
                                | "ValueType"
                                | "IComparable"
                                | "IConvertible"
                                | "IFormattable"
                                | "IEquatable"
                        ) || lib::cs_struct_of(p) == Some(simple)
                        {
                            Tri::Yes
                        } else if simple == "Nullable" {
                            Tri::Maybe
                        } else {
                            Tri::No
                        }
                    }
                }
            }
            (Ty::Prim(_), Ty::Inst(..) | Ty::Array(_)) => Tri::No,
            (Ty::Ext(name, _), Ty::Prim(p)) => {
                if lang == Lang::Java && boxing {
                    match lib::unboxed(name) {
                        Some(q) if lib::widens(q, p, false) => Tri::Yes,
                        Some(_) => Tri::No,
                        None if lib::supertypes(name).is_some() || lib::is_final(name) => Tri::No,
                        None => Tri::Maybe,
                    }
                } else if lang == Lang::CSharp && lib::cs_struct_of(p) == Some(lib::simple(name)) {
                    Tri::Yes
                } else if lib::supertypes(name).is_some() || lib::is_final(name) {
                    Tri::No
                } else {
                    Tri::Maybe
                }
            }
            (Ty::Array(_), Ty::Ext(name, _)) => {
                let simple = lib::simple(name);
                if matches!(
                    simple,
                    "Object"
                        | "Cloneable"
                        | "Serializable"
                        | "Array"
                        | "IEnumerable"
                        | "ICollection"
                        | "IList"
                        | "IReadOnlyList"
                        | "IReadOnlyCollection"
                ) {
                    Tri::Yes
                } else if lang == Lang::CSharp
                    && matches!(
                        simple,
                        "Span" | "ReadOnlySpan" | "Memory" | "ReadOnlyMemory"
                    )
                {
                    Tri::Maybe
                } else {
                    Tri::No
                }
            }
            (Ty::Array(a), Ty::Array(b)) => match (a.as_ref(), b.as_ref()) {
                (Ty::Prim(x), Ty::Prim(y)) => {
                    if x == y {
                        Tri::Yes
                    } else {
                        Tri::No
                    }
                }
                (Ty::Prim(_), _) | (_, Ty::Prim(_)) => Tri::No,
                (x, y) => self.compatible(x, y, 1, lang),
            },
            (Ty::Array(_), _) => Tri::No,
            (Ty::Lambda(_) | Ty::MethodRef, Ty::Prim(_) | Ty::Array(_)) => Tri::No,
            (Ty::Lambda(_) | Ty::MethodRef, Ty::Ext(name, _)) => {
                if lib::is_final(name) || lib::supertypes(name).is_some() {
                    Tri::No
                } else {
                    Tri::Maybe
                }
            }
            (Ty::Lambda(_) | Ty::MethodRef, Ty::Inst(class, _)) => {
                if self.is_interface(*class)
                    || (lang == Lang::CSharp && self.has(*class, "delegate"))
                {
                    Tri::Maybe
                } else {
                    Tri::No
                }
            }
            (Ty::Inst(a, _) | Ty::Super(a), Ty::Inst(b, _)) => {
                if self.is_subclass(*a, *b) {
                    Tri::Yes
                } else if self.closure(*a).unresolved {
                    Tri::Maybe
                } else {
                    Tri::No
                }
            }
            (Ty::Inst(class, _) | Ty::Super(class), Ty::Ext(name, _)) => {
                if object(name) {
                    return Tri::Yes;
                }
                let closure = self.closure(*class);
                let simple = lib::simple(name);
                let mut answer = Tri::No;
                for (parent, _) in &closure.external {
                    let p = lib::simple(parent);
                    if p == simple {
                        return Tri::Yes;
                    }
                    match lib::supertypes(p) {
                        Some(parents) if parents.contains(&simple) => return Tri::Yes,
                        Some(_) => {}
                        None => answer = Tri::Maybe,
                    }
                }
                if closure.unresolved {
                    Tri::Maybe
                } else {
                    answer
                }
            }
            // A library type does not extend the classes of the repository.
            (Ty::Ext(_, _), Ty::Inst(_, _)) => Tri::No,
            (Ty::Ext(a, _), Ty::Ext(b, _)) => {
                let (sa, sb) = (lib::simple(a), lib::simple(b));
                if sa == sb || object(b) {
                    Tri::Yes
                } else {
                    match lib::supertypes(sa) {
                        Some(parents) if parents.contains(&sb) => Tri::Yes,
                        Some(_) => Tri::No,
                        None if lib::is_final(b) => Tri::No,
                        None => Tri::Maybe,
                    }
                }
            }
            (Ty::Ext(_, _), Ty::Array(_)) => Tri::No,
            (Ty::Class(_) | Ty::Package(_), _) => Tri::Maybe,
            _ => Tri::Maybe,
        }
    }

    /// Can `cand` take the arguments? Phase 1: no boxing, no varargs;
    /// phase 2: boxing; phase 3: varargs (C# `params`) as well.
    fn fit(&self, params: &[Param], args: &[Arg], phase: u8, lang: Lang) -> Tri {
        let expanded = phase == 3 && params.last().is_some_and(|p| p.varargs);
        if phase == 3 && !expanded {
            return Tri::No;
        }
        let fixed = if expanded {
            params.len() - 1
        } else {
            params.len()
        };
        let mut assigned = vec![false; params.len()];
        let mut answer = Tri::Yes;
        let mut position = 0;
        for arg in args {
            let index = match &arg.name {
                Some(name) => match params.iter().position(|p| &p.name == name) {
                    Some(i) => i,
                    None => return Tri::No,
                },
                None => {
                    let i = position;
                    position += 1;
                    i
                }
            };
            let wanted = if index < fixed {
                assigned[index] = true;
                params[index].ty.clone()
            } else if expanded {
                assigned[params.len() - 1] = true;
                match &params[params.len() - 1].ty {
                    Ty::Array(element) => (**element).clone(),
                    _ => Ty::Unknown,
                }
            } else {
                return Tri::No;
            };
            answer = answer.and(self.compatible(&arg.ty, &wanted, phase.min(2), lang));
            if answer == Tri::No {
                return Tri::No;
            }
        }
        for (i, param) in params.iter().enumerate() {
            if !assigned[i] && !param.default && !(expanded && i == params.len() - 1) {
                return Tri::No;
            }
        }
        answer
    }

    /// Is `a` at least as specific as `b` for these arguments?
    fn more_specific(&self, a: &[Param], b: &[Param], count: usize, lang: Lang) -> bool {
        for i in 0..count {
            let pa = a.get(i).or(a.last()).map(|p| &p.ty);
            let pb = b.get(i).or(b.last()).map(|p| &p.ty);
            let (Some(pa), Some(pb)) = (pa, pb) else {
                return false;
            };
            if self.compatible(pa, pb, 1, lang) != Tri::Yes {
                return false;
            }
        }
        true
    }

    fn choose(&self, cands: &[SymId], args: &[Arg], receiver: Option<&Ty>, lang: Lang) -> Choice {
        if cands.is_empty() {
            return Choice::None;
        }
        let params: Vec<Vec<Param>> = cands.iter().map(|&c| self.params_of(c, receiver)).collect();
        let fits: Vec<[Tri; 3]> = params
            .iter()
            .map(|p| {
                [
                    self.fit(p, args, 1, lang),
                    self.fit(p, args, 2, lang),
                    self.fit(p, args, 3, lang),
                ]
            })
            .collect();
        let viable: Vec<usize> = (0..cands.len())
            .filter(|&i| fits[i].iter().any(|t| *t != Tri::No))
            .collect();
        if viable.is_empty() {
            return Choice::None;
        }
        if viable.len() == 1 {
            return Choice::One(cands[viable[0]]);
        }
        // Each phase is a column of `fits`, one row per candidate.
        let columns: [Vec<Tri>; 3] =
            std::array::from_fn(|phase| fits.iter().map(|row| row[phase]).collect());
        for column in &columns {
            let yes: Vec<usize> = viable
                .iter()
                .copied()
                .filter(|&i| column[i] == Tri::Yes)
                .collect();
            let maybe = viable.iter().any(|&i| column[i] == Tri::Maybe);
            if yes.is_empty() && !maybe {
                continue;
            }
            if maybe {
                return Choice::Several(viable.iter().map(|&i| cands[i]).collect());
            }
            let mut pool = yes.clone();
            if lang == Lang::CSharp {
                // Methods of a more derived type hide applicable ones of
                // its bases.
                let owners: Vec<Option<SymId>> = pool
                    .iter()
                    .map(|&i| self.m.symbols[cands[i]].parent)
                    .collect();
                let derived: Vec<usize> = pool
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| {
                        !owners.iter().enumerate().any(|(j, other)| {
                            j != *k
                                && match (owners[*k], *other) {
                                    (Some(mine), Some(other)) => {
                                        self.canonical(mine) != self.canonical(other)
                                            && self.is_type(mine)
                                            && self.is_type(other)
                                            && self.is_subclass(other, mine)
                                    }
                                    _ => false,
                                }
                        })
                    })
                    .map(|(_, &i)| i)
                    .collect();
                if !derived.is_empty() {
                    pool = derived;
                }
            }
            let best: Vec<usize> = pool
                .iter()
                .copied()
                .filter(|&i| {
                    pool.iter().all(|&j| {
                        i == j || self.more_specific(&params[i], &params[j], args.len(), lang)
                    })
                })
                .collect();
            if best.len() == 1 {
                // Strictly more specific than every other, or tied only
                // with itself.
                let i = best[0];
                let strictly = pool.iter().all(|&j| {
                    i == j || !self.more_specific(&params[j], &params[i], args.len(), lang)
                });
                if strictly {
                    return Choice::One(cands[i]);
                }
            }
            return Choice::Several(pool.iter().map(|&i| cands[i]).collect());
        }
        Choice::Several(viable.iter().map(|&i| cands[i]).collect())
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn choice_outcome(
        &self,
        choice: Choice,
        label: Label,
        why: &str,
        receiver: Option<&Ty>,
        open: bool,
        name: &str,
    ) -> Outcome {
        match choice {
            Choice::One(target) => Outcome::Linked {
                target,
                label,
                why: format!("{why}: {}", self.describe(target)),
                receiver: receiver.cloned(),
            },
            Choice::Several(mut candidates) => {
                candidates.sort_unstable();
                Outcome::Ambiguous {
                    candidates,
                    why: format!("{why}: overloads the arguments do not tell apart"),
                    receiver: receiver.cloned(),
                }
            }
            Choice::None if open => Outcome::Unknown {
                candidates: self.same_named(name),
                why: format!("{why}: no overload takes the arguments; a supertype outside the repository may"),
            },
            Choice::None => Outcome::Unknown {
                candidates: self.same_named(name),
                why: format!("{why}: no overload takes the arguments as far as they can be read"),
            },
        }
    }

    fn object_method(&self, name: &str, lang: Lang) -> bool {
        match lang {
            Lang::Java => lib::is_java_object_method(name),
            Lang::CSharp => lib::is_cs_object_method(name),
        }
    }

    /// A method called on a value of a repository class.
    fn method_on_class(
        &self,
        class: SymId,
        receiver: &Ty,
        site: &Site,
        args: &[Arg],
        ctx: &Ctx,
        reach: Reach,
    ) -> Outcome {
        let Reach { label, via } = reach;
        let candidates = self.reachable_methods(class, site.name, ctx, via, false);
        let closure = self.closure(class);
        if candidates.is_empty() {
            if ctx.lang == Lang::CSharp {
                if self.member_field(class, site.name).is_some() {
                    return Outcome::Local {
                        why: format!("`{}` is a field or property holding a delegate", site.name),
                    };
                }
                if let Some(outcome) = self.extension_call(receiver, site, args, ctx) {
                    return outcome;
                }
            }
            if closure.unresolved {
                return Outcome::Unknown {
                    candidates: self.same_named(site.name),
                    why: format!(
                        "`{}` has a supertype that cannot be read, which may declare `{}`",
                        self.m.symbols[class].name, site.name
                    ),
                };
            }
            if closure.open()
                || self.object_method(site.name, ctx.lang)
                || !self.callables.contains_key(site.name)
            {
                return Outcome::External {
                    why: format!(
                        "`{}` is inherited by `{}` from outside the repository",
                        site.name, self.m.symbols[class].name
                    ),
                    on: None,
                };
            }
            return Outcome::Unknown {
                candidates: self.same_named(site.name),
                why: format!(
                    "`{}` declares no `{}`",
                    self.m.symbols[class].name, site.name
                ),
            };
        }
        let choice = self.choose(&candidates, args, Some(receiver), ctx.lang);
        let open = closure.open() || self.object_method(site.name, ctx.lang);
        if matches!(choice, Choice::None) && open {
            return Outcome::External {
                why: format!(
                    "no `{}` of `{}` takes the arguments; one inherited from outside the repository does",
                    site.name, self.m.symbols[class].name
                ),
                on: None,
            };
        }
        self.choice_outcome(
            choice,
            label,
            &format!("`{}` on `{}`", site.name, self.m.symbols[class].name),
            Some(receiver),
            open,
            site.name,
        )
    }

    /// C#: an extension method for a receiver.
    fn extension_call(
        &self,
        receiver: &Ty,
        site: &Site,
        args: &[Arg],
        ctx: &Ctx,
    ) -> Option<Outcome> {
        let all = self.extensions.get(site.name)?;
        // Extensions in scope: in the enclosing namespaces or a namespace
        // a using names.
        let mut visible: Vec<String> = Vec::new();
        let mut ns: Option<&str> = Some(&ctx.ns);
        while let Some(current) = ns {
            visible.push(current.to_string());
            ns = parent_ns(current);
        }
        if let Some(imports) = self.imports.get(&ctx.file) {
            for import in imports.iter().filter(|i| i.glob && !i.is_static) {
                visible.push(join(&import.target));
            }
        }
        let in_scope: Vec<SymId> = all
            .iter()
            .copied()
            .filter(|&e| {
                let class_ns = self.m.symbols[e]
                    .parent
                    .map(|p| self.ns_of(p))
                    .unwrap_or_default();
                visible.contains(&class_ns)
            })
            .collect();
        if in_scope.is_empty() {
            return None;
        }
        let mut with_receiver = vec![Arg {
            ty: receiver.clone(),
            name: None,
        }];
        with_receiver.extend(args.iter().map(|a| Arg {
            ty: a.ty.clone(),
            name: a.name.clone(),
        }));
        let choice = self.choose(&in_scope, &with_receiver, None, ctx.lang);
        if matches!(choice, Choice::None) {
            return None;
        }
        // A method of the receiver's own type that can take the arguments
        // is called in preference to an extension. For a library type a
        // table says whether it has a method of that name, not what it
        // takes.
        let library = match receiver {
            Ty::Ext(name, _) => Some(name.clone()),
            Ty::Prim(p) => lib::cs_struct_of(p).map(str::to_string),
            Ty::Array(_) => Some("Array".to_string()),
            _ => None,
        };
        if let Some(library) = library {
            match lib::cs_has_instance_method(&library, site.name) {
                Some(true) => {
                    return Some(Outcome::Unknown {
                        candidates: in_scope,
                        why: format!(
                            "`{library}` has a method `{}`, called before an extension if it takes the arguments",
                            site.name
                        ),
                    })
                }
                Some(false) => {}
                None => return Some(Outcome::Unknown {
                    candidates: in_scope,
                    why: format!(
                        "an extension `{}` applies, unless `{library}` has a method of that name",
                        site.name
                    ),
                }),
            }
        }
        Some(self.choice_outcome(
            choice,
            Label::Import,
            &format!("extension `{}`", site.name),
            None,
            false,
            site.name,
        ))
    }

    fn method_call(&self, site: &Site, ctx: &Ctx) -> Outcome {
        let receiver = self.eval(site.receiver, &ctx.deeper());
        let args = self.args_of(site.args, ctx);
        match &receiver {
            Ty::Inst(class, _) => self.method_on_class(
                *class,
                &receiver,
                site,
                &args,
                ctx,
                Reach {
                    label: Label::ReceiverType,
                    via: Some(*class),
                },
            ),
            Ty::Super(class) => {
                // The superclass of the class, or its supertypes.
                let closure = self.closure(*class);
                let parents: Vec<SymId> = closure
                    .entries
                    .iter()
                    .skip(1)
                    .filter(|(s, _, _)| !self.is_interface(*s))
                    .map(|(s, _, _)| *s)
                    .take(1)
                    .collect();
                match parents.first() {
                    Some(&parent) => {
                        let args_view = self.view(*class, &self.own_params(*class), parent);
                        let ty = Ty::Inst(parent, args_view);
                        self.method_on_class(
                            parent,
                            &ty,
                            site,
                            &args,
                            ctx,
                            Reach {
                                label: Label::ReceiverType,
                                via: None,
                            },
                        )
                    }
                    None if closure.unresolved => Outcome::Unknown {
                        candidates: self.same_named(site.name),
                        why: "the superclass cannot be read".to_string(),
                    },
                    None => Outcome::External {
                        why: format!(
                            "`super.{}` is a method of a class outside the repository",
                            site.name
                        ),
                        on: None,
                    },
                }
            }
            Ty::Class(class) => self.method_on_class(
                *class,
                &receiver,
                site,
                &args,
                ctx,
                Reach {
                    label: Label::Qualified,
                    via: None,
                },
            ),
            Ty::Param(_, bounds) => {
                for bound in bounds {
                    if let Ty::Inst(class, _) = bound {
                        return self.method_on_class(
                            *class,
                            bound,
                            site,
                            &args,
                            ctx,
                            Reach {
                                label: Label::ReceiverType,
                                via: Some(*class),
                            },
                        );
                    }
                }
                if bounds.iter().any(|b| matches!(b, Ty::Unknown)) {
                    return Outcome::Unknown {
                        candidates: self.same_named(site.name),
                        why: "the bound of the type parameter cannot be read".to_string(),
                    };
                }
                if ctx.lang == Lang::CSharp {
                    if let Some(outcome) = self.extension_call(&receiver, site, &args, ctx) {
                        return outcome;
                    }
                }
                Outcome::External {
                    why: "a type parameter bounded only by library types".to_string(),
                    on: bounds.first().cloned(),
                }
            }
            Ty::Ext(name, _) => {
                if ctx.lang == Lang::CSharp {
                    if let Some(outcome) = self.extension_call(&receiver, site, &args, ctx) {
                        return outcome;
                    }
                }
                Outcome::External {
                    why: format!(
                        "`{}` is a method of `{name}`, outside the repository",
                        site.name
                    ),
                    on: Some(receiver.clone()),
                }
            }
            Ty::Prim(_) | Ty::Array(_) | Ty::IntLit | Ty::Null | Ty::Lambda(_) | Ty::MethodRef => {
                if ctx.lang == Lang::CSharp {
                    if let Some(outcome) = self.extension_call(&receiver, site, &args, ctx) {
                        return outcome;
                    }
                }
                Outcome::External {
                    why: "a method of a built-in type".to_string(),
                    on: Some(receiver.clone()),
                }
            }
            Ty::Package(_) | Ty::Unknown => {
                if !self.callables.contains_key(site.name) {
                    return Outcome::External {
                        why: format!("the repository defines no `{}`", site.name),
                        on: None,
                    };
                }
                Outcome::Unknown {
                    candidates: self.same_named(site.name),
                    why: "the receiver's type cannot be read".to_string(),
                }
            }
        }
    }

    /// A bare call `m(…)`: the enclosing classes, then static imports.
    fn free_call(&self, site: &Site, ctx: &Ctx) -> Outcome {
        if is_marker(site.receiver, LOCAL) {
            return Outcome::Local {
                why: format!("`{}` is a local value", site.name),
            };
        }
        let args = self.args_of(site.args, ctx);
        // C#: local functions of the enclosing bodies.
        if ctx.lang == Lang::CSharp {
            let mut current = ctx.sym;
            while let Some(sym) = current {
                if self.is_type(sym) {
                    break;
                }
                if let Some(local) = self.members.get(&sym).and_then(|m| m.get(site.name)) {
                    let fns: Vec<SymId> = local
                        .iter()
                        .copied()
                        .filter(|&s| self.is_method(s))
                        .collect();
                    if !fns.is_empty() {
                        let choice = self.choose(&fns, &args, None, ctx.lang);
                        return self.choice_outcome(
                            choice,
                            Label::SameFile,
                            "a local function",
                            None,
                            false,
                            site.name,
                        );
                    }
                }
                current = self.m.symbols[sym].parent;
            }
        }
        let mut open = false;
        for class in self.enclosing_classes(ctx) {
            let canonical = if self.is_anonymous(class) {
                class
            } else {
                self.canonical(class)
            };
            let candidates = self.reachable_methods(canonical, site.name, ctx, None, true);
            let closure = self.closure(canonical);
            if !candidates.is_empty() {
                let receiver = self.this_type(class);
                let choice = self.choose(&candidates, &args, Some(&receiver), ctx.lang);
                let class_open = closure.open() || self.object_method(site.name, ctx.lang);
                if matches!(choice, Choice::None) && class_open {
                    return Outcome::External {
                        why: format!(
                            "no `{}` of `{}` takes the arguments; one inherited from outside the repository does",
                            site.name, self.m.symbols[class].name
                        ),
                        on: None,
                    };
                }
                let label = match &choice {
                    Choice::One(target) => self.label_for(*target, ctx.file, Label::Scope),
                    _ => Label::Scope,
                };
                return self.choice_outcome(
                    choice,
                    label,
                    &format!(
                        "`{}` of the enclosing `{}`",
                        site.name, self.m.symbols[class].name
                    ),
                    Some(&receiver),
                    class_open,
                    site.name,
                );
            }
            if ctx.lang == Lang::CSharp && self.member_field(canonical, site.name).is_some() {
                return Outcome::Local {
                    why: format!("`{}` is a field or property holding a delegate", site.name),
                };
            }
            if self.object_method(site.name, ctx.lang) {
                return Outcome::External {
                    why: format!(
                        "`{}` is a method every class has from the platform",
                        site.name
                    ),
                    on: None,
                };
            }
            open |= closure.open();
        }
        // Static imports: single ones first, then on demand.
        let imports = self
            .imports
            .get(&ctx.file)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut statics: Vec<SymId> = Vec::new();
        let mut static_open = false;
        for single in [true, false] {
            for import in imports.iter().filter(|i| i.is_static && i.glob != single) {
                let owner_path: &[String] = if import.glob {
                    &import.target
                } else if import.name == site.name {
                    &import.target[..import.target.len().saturating_sub(1)]
                } else {
                    continue;
                };
                match self.type_at_path(owner_path, None) {
                    Some(owner) => {
                        statics.extend(self.reachable_methods(owner, site.name, ctx, None, false));
                        static_open |= self.closure(owner).open();
                    }
                    None => static_open = true,
                }
            }
            if !statics.is_empty() {
                break;
            }
        }
        if !statics.is_empty() {
            statics.sort_unstable();
            statics.dedup();
            let choice = self.choose(&statics, &args, None, ctx.lang);
            return self.choice_outcome(
                choice,
                Label::Import,
                &format!("`{}` imported statically", site.name),
                None,
                static_open,
                site.name,
            );
        }
        if !self.callables.contains_key(site.name) {
            return Outcome::External {
                why: format!("the repository defines no `{}`", site.name),
                on: None,
            };
        }
        if open || static_open {
            return Outcome::External {
                why: format!(
                    "no enclosing class of the repository declares `{}`; one it inherits from outside may",
                    site.name
                ),
                on: None,
            };
        }
        Outcome::Unknown {
            candidates: self.same_named(site.name),
            why: format!("no enclosing class declares `{}`", site.name),
        }
    }

    /// `new T(…)`.
    fn construct(&self, site: &Site, ctx: &Ctx) -> Outcome {
        let TypeExpr::Named {
            path,
            args: type_args,
        } = site.receiver
        else {
            return Outcome::Unknown {
                candidates: Vec::new(),
                why: "the type cannot be read".to_string(),
            };
        };
        let arity = (ctx.lang == Lang::CSharp).then_some(type_args.len());
        let found = if path.len() == 1 {
            self.simple_type(&path[0], arity, ctx)
        } else {
            self.qualified_type(path, arity, ctx)
        };
        let (class, label) = match found {
            Found::Sym(sym, label) => (sym, label),
            Found::Ext(name) => {
                return Outcome::External {
                    why: format!("`{name}` is defined outside the repository"),
                    on: None,
                }
            }
            _ => {
                return Outcome::Unknown {
                    candidates: self.type_names.get(site.name).cloned().unwrap_or_default(),
                    why: format!("the type `{}` cannot be found in scope", path.join(".")),
                }
            }
        };
        let ctors = self.accessible_or_all(self.constructors(class), ctx, None);
        if ctors.is_empty() {
            return Outcome::Linked {
                target: class,
                label,
                why: format!(
                    "`{}` declares no constructor: {}",
                    self.m.symbols[class].name,
                    self.describe(class)
                ),
                receiver: None,
            };
        }
        let args = self.args_of(site.args, ctx);
        let evaluated: Vec<Ty> = type_args.iter().map(|a| self.eval_type(a, ctx)).collect();
        let receiver = Ty::Inst(class, evaluated);
        let choice = self.choose(&ctors, &args, Some(&receiver), ctx.lang);
        self.choice_outcome(
            choice,
            label,
            &format!("a constructor of `{}`", self.m.symbols[class].name),
            None,
            false,
            site.name,
        )
    }

    fn decide(&self, site: &Site, ctx: &Ctx) -> Outcome {
        match site.form {
            CallForm::New => self.construct(site, ctx),
            CallForm::Method => self.method_call(site, ctx),
            _ => self.free_call(site, ctx),
        }
    }

    /// The return type of a method, called on `receiver`.
    fn result_of(&self, target: SymId, receiver: Option<&Ty>, site: &Site, ctx: &Ctx) -> Ty {
        let args = site.args;
        let s = &self.m.symbols[target];
        let Some(declared) = &s.facts.declared_type else {
            return Ty::Unknown;
        };
        // A method's own type parameter is the type argument written for
        // it, or what the argument written for a parameter of that type
        // gives.
        if let TypeExpr::Named { path, args: none } = declared {
            let position = s
                .facts
                .type_params
                .iter()
                .position(|(n, _)| path.len() == 1 && none.is_empty() && n == &path[0]);
            if let Some(position) = position {
                if site.type_args.len() == s.facts.type_params.len() {
                    return self.eval_type(&site.type_args[position], ctx);
                }
                for (i, param) in s.facts.params.iter().enumerate() {
                    let ty = match param {
                        TypeExpr::Field { base, .. } => base.as_ref(),
                        other => other,
                    };
                    if matches!(ty, TypeExpr::Named { path: p, args: a } if a.is_empty() && p == path)
                    {
                        if let Some(arg) = args.get(i) {
                            return self.eval(arg, &ctx.deeper());
                        }
                    }
                }
                return Ty::Unknown;
            }
        }
        let value = self.eval_type(declared, &self.ctx_of(target));
        match (s.parent, receiver) {
            (Some(owner), Some(Ty::Inst(class, class_args))) if self.is_type(owner) => {
                let names: Vec<String> = self.m.symbols[self.canonical(owner)]
                    .facts
                    .type_params
                    .iter()
                    .map(|(n, _)| n.clone())
                    .collect();
                let view = self.view(*class, class_args, owner);
                substitute(value, &names, &view)
            }
            _ => value,
        }
    }

    /// The type of the value a call gives.
    fn call_value(&self, site: &Site, ctx: &Ctx) -> Ty {
        if site.form == CallForm::New {
            return self.eval(site.receiver, ctx);
        }
        match self.decide(site, ctx) {
            Outcome::Linked {
                target, receiver, ..
            } => self.result_of(target, receiver.as_ref(), site, ctx),
            Outcome::Ambiguous {
                candidates,
                receiver,
                ..
            } => {
                // Overloads that all give the same type.
                let mut results = candidates
                    .iter()
                    .map(|&c| self.result_of(c, receiver.as_ref(), site, ctx));
                let Some(first) = results.next() else {
                    return Ty::Unknown;
                };
                if matches!(first, Ty::Unknown) {
                    return Ty::Unknown;
                }
                if results.all(|r| r == first) {
                    first
                } else {
                    Ty::Unknown
                }
            }
            Outcome::External { on: Some(on), .. } => {
                let csharp = ctx.lang == Lang::CSharp;
                let arity = site.args.len();
                let view = self.library_view(&on, &|n| {
                    lib::method_gives(n, site.name, arity, csharp).is_some()
                });
                match view {
                    Some((name, args)) => self.given(
                        lib::method_gives(&name, site.name, arity, csharp),
                        &args,
                        &on,
                        ctx,
                    ),
                    None => Ty::Unknown,
                }
            }
            _ => Ty::Unknown,
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let name = match call.form {
            CallForm::Method | CallForm::New => call
                .callee_name
                .rsplit('.')
                .next()
                .unwrap_or(&call.callee_name),
            _ => call.callee_name.as_str(),
        };
        let lang = self.lang(call.file).unwrap_or(Lang::Java);
        let unreadable = || {
            if !self.callables.contains_key(name) {
                return Decision::unlinked(
                    Label::External,
                    format!("the repository defines no `{name}`"),
                );
            }
            let mut decision =
                Decision::unlinked(Label::Unknown, "the call could not be described");
            decision.candidates = self.same_named(name);
            decision
        };
        let Some(TypeExpr::Tuple(parts)) = &call.receiver_type else {
            return unreadable();
        };
        let [receiver, TypeExpr::Tuple(args), TypeExpr::Tuple(type_args)] = parts.as_slice() else {
            return unreadable();
        };
        let site = Site {
            form: call.form,
            name,
            receiver,
            args,
            type_args,
        };
        let ctx = Ctx {
            file: call.file,
            sym: call
                .caller
                .filter(|&c| self.m.symbols[c].kind != Kind::Module),
            ns: Rc::from(join(&call.module).as_str()),
            lang,
            depth: 0,
        };
        match self.decide(&site, &ctx) {
            Outcome::Linked {
                target, label, why, ..
            } => Decision::linked(target, label, why),
            Outcome::Ambiguous {
                candidates, why, ..
            } => Decision::ambiguous(candidates, why),
            Outcome::Unknown { candidates, why } => {
                let mut decision = Decision::unlinked(Label::Unknown, why);
                decision.candidates = candidates;
                decision
            }
            Outcome::External { why, .. } => Decision::unlinked(Label::External, why),
            Outcome::Local { why } => Decision::unlinked(Label::Local, why),
        }
    }
}

impl Ty {
    /// `a + b` where one side is a string.
    fn max_string(self, other: &Ty) -> Ty {
        if matches!(&self, Ty::Ext(n, _) if lib::simple(n) == "String") {
            self
        } else {
            other.clone()
        }
    }
}

/// Replace the type parameters `names` by `args`.
fn substitute(ty: Ty, names: &[String], args: &[Ty]) -> Ty {
    if names.is_empty() || args.is_empty() {
        return ty;
    }
    match ty {
        Ty::Param(name, bounds) => match names.iter().position(|n| *n == name) {
            Some(i) => match args.get(i) {
                Some(Ty::Unknown) | None => Ty::Param(name, bounds),
                // The parameter itself, as the class sees it.
                Some(Ty::Param(same, theirs)) if *same == name && theirs.is_empty() => {
                    Ty::Param(name, bounds)
                }
                Some(arg) => arg.clone(),
            },
            None => Ty::Param(name, bounds),
        },
        Ty::Inst(sym, inner) => Ty::Inst(
            sym,
            inner
                .into_iter()
                .map(|t| substitute(t, names, args))
                .collect(),
        ),
        Ty::Ext(name, inner) => Ty::Ext(
            name,
            inner
                .into_iter()
                .map(|t| substitute(t, names, args))
                .collect(),
        ),
        Ty::Array(inner) => Ty::Array(Box::new(substitute(*inner, names, args))),
        other => other,
    }
}
