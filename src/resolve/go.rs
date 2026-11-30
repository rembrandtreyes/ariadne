//! Go call resolution.
//!
//! A package is the files of one directory that share a package clause
//! (`foo` and its external tests `foo_test` are two packages). A bare name
//! resolves in the enclosing function, then the package, then the
//! universe. A qualified name resolves through the file's imports, which
//! name a package of the repository when their path lies under the module
//! path of a `go.mod`. A selector on a value resolves through the value's
//! type: its declared methods and fields, then those promoted from
//! embedded fields, shallowest first, as the language specification
//! orders them. Go has no overloading, so a type and a name pick at most
//! one method; a call is linked only when the type is known.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::parse::go::guess_package_name;
use crate::parse::types::{BindingKind, CallForm, Language, TypeExpr};

use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 24;
const MAX_EMBEDDING: usize = 8;

type PkgId = usize;

#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// A value of a type defined in the repository.
    Named(SymId),
    /// A type used as a value: the callee of a conversion `T(x)`, or the
    /// receiver of a method expression `T.Method(v)`.
    TypeName(SymId),
    Package(PkgId),
    ExternalPackage(String),
    /// A function or method of the repository used as a value.
    Func(SymId),
    /// A value of a function type; calling it gives the result.
    FuncType(Box<Ty>),
    Slice(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Chan(Box<Ty>),
    Tuple(Vec<Ty>),
    /// A predeclared type: `string`, `error`, `int`, …
    Builtin(String),
    /// A type defined outside the repository.
    External(String),
    /// A struct type written in place: its fields, and the file whose
    /// names their types use.
    Struct(Vec<(String, TypeExpr)>, FileIdx),
    Unknown,
}

struct Package {
    dir: String,
    name: String,
    funcs: HashMap<String, Vec<SymId>>,
    types: HashMap<String, Vec<SymId>>,
    /// Package-level variables and constants: their types, and the file
    /// that declares them.
    values: HashMap<String, Vec<(TypeExpr, FileIdx)>>,
}

/// What a selector names on a type.
enum Selection {
    Method(SymId),
    Field(TypeExpr, FileIdx),
    Ambiguous(Vec<SymId>),
    /// Possibly provided by an embedded type from outside the repository.
    External,
    NotFound,
}

enum Import {
    Package(PkgId),
    External(String),
}

pub struct GoResolver<'m> {
    m: &'m Model,
    packages: Vec<Package>,
    file_package: HashMap<FileIdx, PkgId>,
    /// Imports of each file by local name, and its dot imports.
    imports: HashMap<FileIdx, HashMap<String, Import>>,
    dot_imports: HashMap<FileIdx, Vec<PkgId>>,
    /// Methods declared on each type, by name.
    methods: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    /// Fields of each struct type, by name.
    fields: HashMap<SymId, HashMap<String, (TypeExpr, FileIdx)>>,
    /// Embedded fields of a struct and embedded interfaces of an interface.
    embedded: HashMap<SymId, Vec<(TypeExpr, FileIdx)>>,
}

const BUILTIN_FUNCTIONS: &[&str] = &[
    "append", "cap", "clear", "close", "complex", "copy", "delete", "imag", "len", "make", "max",
    "min", "new", "panic", "print", "println", "real", "recover",
];

const PREDECLARED_TYPES: &[&str] = &[
    "any",
    "bool",
    "byte",
    "comparable",
    "complex64",
    "complex128",
    "error",
    "float32",
    "float64",
    "int",
    "int8",
    "int16",
    "int32",
    "int64",
    "rune",
    "string",
    "uint",
    "uint8",
    "uint16",
    "uint32",
    "uint64",
    "uintptr",
];

impl<'m> GoResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            packages: Vec::new(),
            file_package: HashMap::new(),
            imports: HashMap::new(),
            dot_imports: HashMap::new(),
            methods: HashMap::new(),
            fields: HashMap::new(),
            embedded: HashMap::new(),
        };
        resolver.load_packages();
        resolver.load_imports();
        resolver.load_members();
        resolver
    }

    // ------------------------------------------------------------------
    // Index
    // ------------------------------------------------------------------

    fn load_packages(&mut self) {
        let m = self.m;
        let mut package_of_file: HashMap<FileIdx, String> = HashMap::new();
        for (file, info) in m.files.iter().enumerate() {
            if info.language != Some(Language::Go) {
                continue;
            }
            let name = info
                .symbols
                .iter()
                .find_map(|&s| m.symbols[s].facts.module.first().cloned())
                .or_else(|| info.bindings.iter().find_map(|b| b.module.first().cloned()));
            if let Some(name) = name {
                package_of_file.insert(file, name);
            }
        }
        for call in &m.calls {
            if m.files[call.file].language == Some(Language::Go) {
                if let Some(name) = call.module.first() {
                    package_of_file
                        .entry(call.file)
                        .or_insert_with(|| name.clone());
                }
            }
        }
        let mut index: HashMap<(String, String), PkgId> = HashMap::new();
        let mut files: Vec<(FileIdx, String)> = package_of_file.into_iter().collect();
        files.sort();
        for (file, name) in files {
            let dir = parent_dir(&m.files[file].path);
            let id = *index.entry((dir.clone(), name.clone())).or_insert_with(|| {
                self.packages.push(Package {
                    dir,
                    name,
                    funcs: HashMap::new(),
                    types: HashMap::new(),
                    values: HashMap::new(),
                });
                self.packages.len() - 1
            });
            self.file_package.insert(file, id);
            let info = &m.files[file];
            for &sym in &info.symbols {
                let s = &m.symbols[sym];
                if s.parent.is_some() {
                    continue;
                }
                let package = &mut self.packages[id];
                match s.kind {
                    Kind::Function => package.funcs.entry(s.name.clone()).or_default().push(sym),
                    Kind::Class | Kind::Interface | Kind::TypeAlias => {
                        package.types.entry(s.name.clone()).or_default().push(sym)
                    }
                    _ => {}
                }
            }
            for field in &info.fields {
                if field.owner_index.is_none() && field.owner.is_empty() {
                    self.packages[id]
                        .values
                        .entry(field.name.clone())
                        .or_default()
                        .push((field.ty.clone(), file));
                }
            }
        }
    }

    fn load_imports(&mut self) {
        let modules = module_roots(self.m);
        let mut by_dir: HashMap<&str, Vec<PkgId>> = HashMap::new();
        for (id, package) in self.packages.iter().enumerate() {
            by_dir.entry(package.dir.as_str()).or_default().push(id);
        }
        let mut imports = HashMap::new();
        let mut dots = HashMap::new();
        for &file in self.file_package.keys() {
            let mut named: HashMap<String, Import> = HashMap::new();
            let mut dot = Vec::new();
            for binding in &self.m.files[file].bindings {
                let Some(path) = binding.target.first() else {
                    continue;
                };
                let target = repository_dir(&modules, path)
                    .and_then(|dir| by_dir.get(dir.as_str()))
                    .and_then(|ids| {
                        // The package of the directory, not its external tests.
                        let ids: Vec<PkgId> = ids
                            .iter()
                            .copied()
                            .filter(|&id| !self.packages[id].name.ends_with("_test"))
                            .collect();
                        (ids.len() == 1).then(|| ids[0])
                    });
                match binding.kind {
                    BindingKind::Glob => {
                        if let Some(id) = target {
                            dot.push(id);
                        }
                    }
                    BindingKind::Module => {
                        let local = if !binding.name.is_empty() {
                            binding.name.clone()
                        } else if let Some(id) = target {
                            self.packages[id].name.clone()
                        } else {
                            guess_package_name(path)
                        };
                        let import = match target {
                            Some(id) => Import::Package(id),
                            None => Import::External(path.clone()),
                        };
                        named.insert(local, import);
                    }
                    _ => {}
                }
            }
            imports.insert(file, named);
            dots.insert(file, dot);
        }
        self.imports = imports;
        self.dot_imports = dots;
    }

    fn load_members(&mut self) {
        let m = self.m;
        for (file, info) in m.files.iter().enumerate() {
            let Some(&package) = self.file_package.get(&file) else {
                continue;
            };
            for &sym in &info.symbols {
                let s = &m.symbols[sym];
                if s.kind != Kind::Method {
                    continue;
                }
                if let Some(owner) = s.parent {
                    // A method of an interface.
                    self.methods
                        .entry(owner)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                    continue;
                }
                let Some(TypeExpr::Named { path, .. }) = &s.facts.owner else {
                    continue;
                };
                let Some(owner_name) = path.first() else {
                    continue;
                };
                let owners = self.packages[package]
                    .types
                    .get(owner_name)
                    .cloned()
                    .unwrap_or_default();
                for owner in owners {
                    self.methods
                        .entry(owner)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                }
            }
            for field in &info.fields {
                if let Some(&owner) = field.owner_index.and_then(|i| info.symbols.get(i)) {
                    self.fields
                        .entry(owner)
                        .or_default()
                        .entry(field.name.clone())
                        .or_insert((field.ty.clone(), file));
                }
            }
            for heritage in &info.heritage {
                if let Some(&child) = heritage.child_index.and_then(|i| info.symbols.get(i)) {
                    self.embedded
                        .entry(child)
                        .or_default()
                        .push((heritage.parent.clone(), file));
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Names and types
    // ------------------------------------------------------------------

    fn is_alias(&self, sym: SymId) -> bool {
        self.m.symbols[sym].decorators.iter().any(|d| d == "alias")
    }

    /// A type name in a file: the package's own, a dot import's, or a
    /// predeclared one.
    fn type_named(&self, path: &[String], args: &[TypeExpr], file: FileIdx, depth: u32) -> Ty {
        let arg = |i: usize| {
            args.get(i)
                .map(|a| self.eval(a, file, depth + 1))
                .unwrap_or(Ty::Unknown)
        };
        if path.first().is_some_and(|p| p == "#struct") {
            let fields = path[1..]
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            return Ty::Struct(fields, file);
        }
        match path {
            [single] => match single.as_str() {
                "#slice" => Ty::Slice(Box::new(arg(0))),
                "#map" => Ty::Map(Box::new(arg(0)), Box::new(arg(1))),
                "#chan" => Ty::Chan(Box::new(arg(0))),
                "#func" => Ty::FuncType(Box::new(arg(0))),
                name => {
                    let Some(&package) = self.file_package.get(&file) else {
                        return Ty::Unknown;
                    };
                    let mut found: Vec<SymId> = self.packages[package]
                        .types
                        .get(name)
                        .cloned()
                        .unwrap_or_default();
                    if found.is_empty() {
                        for &dot in self
                            .dot_imports
                            .get(&file)
                            .map(Vec::as_slice)
                            .unwrap_or(&[])
                        {
                            found.extend(
                                self.packages[dot]
                                    .types
                                    .get(name)
                                    .cloned()
                                    .unwrap_or_default(),
                            );
                        }
                    }
                    match found.as_slice() {
                        [sym] => self.type_value(*sym, depth),
                        [] if PREDECLARED_TYPES.contains(&name) => Ty::Builtin(name.to_string()),
                        _ => Ty::Unknown,
                    }
                }
            },
            [package, name] => match self.imports.get(&file).and_then(|i| i.get(package)) {
                Some(Import::Package(id)) => {
                    let found = self.packages[*id]
                        .types
                        .get(name)
                        .cloned()
                        .unwrap_or_default();
                    match found.as_slice() {
                        [sym] => self.type_value(*sym, depth),
                        _ => Ty::Unknown,
                    }
                }
                Some(Import::External(path)) => Ty::External(format!("{path}.{name}")),
                None => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// A value of a type of the repository; an alias stands for its target.
    fn type_value(&self, sym: SymId, depth: u32) -> Ty {
        if self.is_alias(sym) {
            if depth > MAX_DEPTH {
                return Ty::Unknown;
            }
            return match &self.m.symbols[sym].facts.declared_type {
                Some(target) => self.eval(target, self.m.symbols[sym].file, depth + 1),
                None => Ty::Unknown,
            };
        }
        Ty::Named(sym)
    }

    /// The type a defined type is made from: `type Commands []*Command`.
    fn underlying(&self, ty: Ty, depth: u32) -> Ty {
        match ty {
            Ty::Named(sym) if self.m.symbols[sym].kind == Kind::TypeAlias && depth < MAX_DEPTH => {
                match &self.m.symbols[sym].facts.declared_type {
                    Some(target) => {
                        let inner = self.eval(target, self.m.symbols[sym].file, depth + 1);
                        self.underlying(inner, depth + 1)
                    }
                    None => Ty::Unknown,
                }
            }
            other => other,
        }
    }

    /// A package-level name seen from a file, as a value.
    fn value_named(&self, name: &str, file: FileIdx, depth: u32) -> Ty {
        let Some(&package) = self.file_package.get(&file) else {
            return Ty::Unknown;
        };
        if let Some(value) = self.package_member(package, name, depth) {
            return value;
        }
        if let Some(import) = self.imports.get(&file).and_then(|i| i.get(name)) {
            return match import {
                Import::Package(id) => Ty::Package(*id),
                Import::External(path) => Ty::ExternalPackage(path.clone()),
            };
        }
        for &dot in self
            .dot_imports
            .get(&file)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if let Some(value) = self.package_member(dot, name, depth) {
                return value;
            }
        }
        Ty::Unknown
    }

    /// A member of a package as a value: a function, a type, a variable.
    fn package_member(&self, package: PkgId, name: &str, depth: u32) -> Option<Ty> {
        let p = &self.packages[package];
        let funcs = p.funcs.get(name).map(Vec::as_slice).unwrap_or(&[]);
        let types = p.types.get(name).map(Vec::as_slice).unwrap_or(&[]);
        let values = p.values.get(name).map(Vec::as_slice).unwrap_or(&[]);
        match (funcs, types, values) {
            ([], [], []) => None,
            ([sym], [], []) => Some(Ty::Func(*sym)),
            ([], [sym], []) => Some(Ty::TypeName(*sym)),
            ([], [], [(ty, file)]) => {
                if depth > MAX_DEPTH {
                    return Some(Ty::Unknown);
                }
                Some(self.eval(ty, *file, depth + 1))
            }
            _ => Some(Ty::Unknown),
        }
    }

    fn eval(&self, expr: &TypeExpr, file: FileIdx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Unknown => Ty::Unknown,
            TypeExpr::Named { path, args } => self.type_named(path, args, file, depth),
            TypeExpr::Item { path } => match path.as_slice() {
                [name] => self.value_named(name, file, depth),
                _ => Ty::Unknown,
            },
            TypeExpr::Field { base, name } => {
                let base = self.eval(base, file, depth + 1);
                self.member_value(&base, name, depth + 1)
            }
            TypeExpr::Call {
                form,
                name,
                receiver,
                ..
            } => match (name.as_str(), receiver) {
                ("#value", Some(held)) => {
                    let held = self.eval(held, file, depth + 1);
                    self.call_result(&held, depth + 1)
                }
                ("#key", Some(ranged)) => {
                    let ranged = self.eval(ranged, file, depth + 1);
                    match self.underlying(ranged, depth + 1) {
                        Ty::Map(key, _) => *key,
                        Ty::Chan(element) => *element,
                        Ty::Slice(_) | Ty::Builtin(_) => Ty::Builtin("int".to_string()),
                        _ => Ty::Unknown,
                    }
                }
                (_, Some(receiver)) if *form == CallForm::Method => {
                    let receiver = self.eval(receiver, file, depth + 1);
                    let callee = self.member_value(&receiver, name, depth + 1);
                    self.call_result(&callee, depth + 1)
                }
                (_, None) => {
                    let callee = self.value_named(name, file, depth + 1);
                    self.call_result(&callee, depth + 1)
                }
                _ => Ty::Unknown,
            },
            TypeExpr::Inner(inner) => {
                let inner = self.eval(inner, file, depth + 1);
                match self.underlying(inner, depth + 1) {
                    Ty::Slice(element) | Ty::Chan(element) => *element,
                    Ty::Map(_, value) => *value,
                    Ty::Builtin(name) if name == "string" => Ty::Builtin("byte".to_string()),
                    _ => Ty::Unknown,
                }
            }
            TypeExpr::TupleElem { base, index } => match self.eval(base, file, depth + 1) {
                Ty::Tuple(items) => items.get(*index).cloned().unwrap_or(Ty::Unknown),
                // Every result of a function from outside is from outside.
                Ty::External(what) => Ty::External(what),
                single if *index == 0 => single,
                _ => Ty::Unknown,
            },
            TypeExpr::Tuple(items) => Ty::Tuple(
                items
                    .iter()
                    .map(|i| self.eval(i, file, depth + 1))
                    .collect(),
            ),
            _ => Ty::Unknown,
        }
    }

    /// What `base.name` is, as a value.
    fn member_value(&self, base: &Ty, name: &str, depth: u32) -> Ty {
        match base {
            Ty::Package(id) => self.package_member(*id, name, depth).unwrap_or(Ty::Unknown),
            Ty::ExternalPackage(path) => Ty::External(format!("{path}.{name}")),
            Ty::Named(sym) | Ty::TypeName(sym) => match self.select(*sym, name, depth) {
                Selection::Method(method) => Ty::Func(method),
                Selection::Field(ty, file) => self.eval(&ty, file, depth + 1),
                Selection::External => Ty::External(name.to_string()),
                Selection::Ambiguous(_) | Selection::NotFound => Ty::Unknown,
            },
            Ty::External(what) => Ty::External(format!("{what}.{name}")),
            Ty::Struct(fields, file) => match fields.iter().find(|(n, _)| n == name) {
                Some((_, ty)) => self.eval(ty, *file, depth + 1),
                None => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// What calling a value gives.
    fn call_result(&self, callee: &Ty, depth: u32) -> Ty {
        match callee {
            Ty::Func(sym) => {
                if depth > MAX_DEPTH {
                    return Ty::Unknown;
                }
                match &self.m.symbols[*sym].facts.declared_type {
                    Some(result) => self.eval(result, self.m.symbols[*sym].file, depth + 1),
                    None => Ty::Unknown,
                }
            }
            // A conversion gives a value of the type.
            Ty::TypeName(sym) => self.type_value(*sym, depth),
            Ty::FuncType(result) => (**result).clone(),
            Ty::External(what) => Ty::External(format!("{what}()")),
            Ty::Named(_) => match self.underlying(callee.clone(), depth + 1) {
                Ty::FuncType(result) => *result,
                _ => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// The method or field a selector names on a type: declared ones
    /// first, then those of embedded fields, the shallowest depth that has
    /// one; two at the same depth make the selector ambiguous.
    fn select(&self, ty: SymId, name: &str, depth: u32) -> Selection {
        let mut level = vec![ty];
        let mut seen: HashSet<SymId> = HashSet::new();
        let mut outside = false;
        for _ in 0..MAX_EMBEDDING {
            let mut methods: Vec<SymId> = Vec::new();
            let mut fields: Vec<(TypeExpr, FileIdx)> = Vec::new();
            for &t in &level {
                if !seen.insert(t) {
                    continue;
                }
                if let Some(found) = self.methods.get(&t).and_then(|m| m.get(name)) {
                    for &method in found {
                        if !methods.contains(&method) {
                            methods.push(method);
                        }
                    }
                }
                if let Some((field_ty, file)) = self.fields.get(&t).and_then(|f| f.get(name)) {
                    fields.push((field_ty.clone(), *file));
                }
            }
            match (methods.len(), fields.len()) {
                (0, 0) => {}
                (1, 0) => return Selection::Method(methods[0]),
                (0, 1) => {
                    let (ty, file) = fields.remove(0);
                    return Selection::Field(ty, file);
                }
                _ => return Selection::Ambiguous(methods),
            }
            let mut next = Vec::new();
            for &t in &level {
                for (embedded, file) in self.embedded.get(&t).map(Vec::as_slice).unwrap_or(&[]) {
                    match self.eval(embedded, *file, depth + 1) {
                        Ty::Named(sym) => next.push(sym),
                        Ty::External(_) => outside = true,
                        _ => {}
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        if outside {
            Selection::External
        } else {
            Selection::NotFound
        }
    }

    // ------------------------------------------------------------------
    // Decisions
    // ------------------------------------------------------------------

    fn describe(&self, sym: SymId) -> &str {
        &self.m.symbols[sym].name
    }

    fn link(&self, target: SymId, call: &CallRow, why: String) -> Decision {
        let label = if self.m.symbols[target].file == call.file {
            Label::SameFile
        } else {
            Label::Scope
        };
        Decision::linked(target, label, why)
    }

    /// A call through a variable, parameter or field: it names the value,
    /// not a definition.
    fn held_value(&self, held: &Ty, name: &str) -> Decision {
        let mut decision = Decision::unlinked(
            Label::Local,
            format!("`{name}` is a value of function type; what it holds is not known"),
        );
        if let Ty::Func(sym) = held {
            decision.evidence = format!("`{name}` holds the function `{}`", self.describe(*sym));
            decision.candidates = vec![*sym];
        }
        decision
    }

    fn same_named_methods(&self, name: &str) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .m
            .by_name
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| {
                        self.m.symbols[s].kind == Kind::Method
                            && self.m.language_of(s) == Some(Language::Go)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(20);
        out
    }

    fn bare(&self, call: &CallRow, name: &str) -> Decision {
        let Some(&package) = self.file_package.get(&call.file) else {
            return Decision::unlinked(Label::Unknown, "the file's package is not known");
        };
        let p = &self.packages[package];
        let funcs = p.funcs.get(name).cloned().unwrap_or_default();
        let types = p.types.get(name).map(Vec::len).unwrap_or(0);
        let values = p.values.get(name).map(Vec::len).unwrap_or(0);
        if funcs.is_empty() && types == 0 && values > 1 {
            // A variable declared once per platform is a variable on each.
            return Decision::unlinked(
                Label::Local,
                format!("`{name}` is a variable of package `{}`", p.name),
            );
        }
        if funcs.len() + types + values > 1 {
            return Decision::ambiguous(
                funcs,
                format!(
                    "`{name}` is declared more than once in package `{}`",
                    p.name
                ),
            );
        }
        if let [target] = funcs.as_slice() {
            return self.link(
                *target,
                call,
                format!("function `{name}` of package `{}`", p.name),
            );
        }
        if types == 1 {
            return Decision::unlinked(
                Label::Constructor,
                format!("`{name}` is a type: the call converts to it"),
            );
        }
        if values == 1 {
            let held = self.value_named(name, call.file, 0);
            return self.held_value(&held, name);
        }
        for &dot in self
            .dot_imports
            .get(&call.file)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if let Some(found) = self.packages[dot].funcs.get(name) {
                if let [target] = found.as_slice() {
                    return Decision::linked(
                        *target,
                        Label::Import,
                        format!(
                            "`{name}` of package `{}`, imported with `.`",
                            self.packages[dot].name
                        ),
                    );
                }
            }
        }
        if BUILTIN_FUNCTIONS.contains(&name) || PREDECLARED_TYPES.contains(&name) {
            return Decision::unlinked(Label::Builtin, format!("`{name}` is predeclared"));
        }
        Decision::unlinked(
            Label::Unknown,
            format!("no `{name}` is declared in package `{}`", p.name),
        )
    }

    fn qualified(&self, package: PkgId, name: &str, call: &CallRow) -> Decision {
        let p = &self.packages[package];
        let funcs = p.funcs.get(name).cloned().unwrap_or_default();
        let types = p.types.get(name).map(Vec::len).unwrap_or(0);
        let values = p.values.get(name).map(Vec::len).unwrap_or(0);
        match (funcs.as_slice(), types, values) {
            ([target], 0, 0) => {
                let label = if self.m.symbols[*target].file == call.file {
                    Label::SameFile
                } else {
                    Label::Import
                };
                Decision::linked(
                    *target,
                    label,
                    format!("`{name}` of package `{}`, imported", p.name),
                )
            }
            ([], 1, 0) => Decision::unlinked(
                Label::Constructor,
                format!(
                    "`{name}` is a type of package `{}`: the call converts to it",
                    p.name
                ),
            ),
            ([], 0, 1) => {
                let held = self.package_member(package, name, 0).unwrap_or(Ty::Unknown);
                self.held_value(&held, name)
            }
            ([], 0, 0) => Decision::unlinked(
                Label::Unknown,
                format!("package `{}` declares no `{name}`", p.name),
            ),
            _ => Decision::ambiguous(
                funcs,
                format!(
                    "`{name}` is declared more than once in package `{}`",
                    p.name
                ),
            ),
        }
    }

    fn method(&self, receiver: &Ty, name: &str, call: &CallRow) -> Decision {
        match receiver {
            Ty::Package(id) => self.qualified(*id, name, call),
            Ty::ExternalPackage(path) => Decision::unlinked(
                Label::External,
                format!("`{name}` of package `{path}`, outside the repository"),
            ),
            Ty::Named(sym) | Ty::TypeName(sym) => {
                let type_name = self.describe(*sym);
                match self.select(*sym, name, 0) {
                    Selection::Method(method) => Decision::linked(
                        method,
                        Label::ReceiverType,
                        format!("method `{name}` of `{type_name}`"),
                    ),
                    Selection::Field(ty, file) => {
                        let held = self.eval(&ty, file, 1);
                        self.held_value(&held, name)
                    }
                    Selection::Ambiguous(candidates) => Decision::ambiguous(
                        candidates,
                        format!("`{type_name}` has more than one `{name}` at the same depth"),
                    ),
                    Selection::External => Decision::unlinked(
                        Label::External,
                        format!(
                            "`{type_name}` may get `{name}` from a type outside the repository"
                        ),
                    ),
                    Selection::NotFound => {
                        let mut decision = Decision::unlinked(
                            Label::Unknown,
                            format!("`{type_name}` has no method or field `{name}`"),
                        );
                        decision.candidates = self.same_named_methods(name);
                        decision
                    }
                }
            }
            Ty::External(what) => Decision::unlinked(
                Label::External,
                format!("`{what}` is defined outside the repository"),
            ),
            Ty::Builtin(what) => Decision::unlinked(
                Label::Builtin,
                format!("`{name}` of the predeclared `{what}`"),
            ),
            Ty::Struct(fields, file) => match fields.iter().find(|(n, _)| n == name) {
                Some((_, ty)) => {
                    let held = self.eval(ty, *file, 1);
                    self.held_value(&held, name)
                }
                None => Decision::unlinked(
                    Label::Unknown,
                    format!("a struct written in place has no field `{name}`"),
                ),
            },
            Ty::Slice(_)
            | Ty::Map(_, _)
            | Ty::Chan(_)
            | Ty::FuncType(_)
            | Ty::Func(_)
            | Ty::Tuple(_) => Decision::unlinked(
                Label::Unknown,
                format!("`{name}` of a value without methods"),
            ),
            Ty::Unknown => {
                let mut decision =
                    Decision::unlinked(Label::Unknown, "the receiver's type is not known");
                decision.candidates = self.same_named_methods(name);
                decision
            }
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let name = call
            .callee_name
            .rsplit('.')
            .next()
            .unwrap_or(&call.callee_name);
        match call.form {
            CallForm::Method => {
                let receiver = call
                    .receiver_type
                    .as_ref()
                    .map(|r| self.eval(r, call.file, 0))
                    .unwrap_or(Ty::Unknown);
                self.method(&receiver, name, call)
            }
            _ => {
                if let Some(held) = &call.receiver_type {
                    // A local variable or parameter.
                    let held = self.eval(held, call.file, 0);
                    return self.held_value(&held, name);
                }
                self.bare(call, name)
            }
        }
    }
}

fn parent_dir(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

/// `go.mod` files above the Go sources: (directory, module path), the
/// longest module path first.
fn module_roots(model: &Model) -> Vec<(String, String)> {
    let mut dirs: HashSet<String> = HashSet::new();
    let mut root: Option<std::path::PathBuf> = None;
    for info in &model.files {
        if info.language != Some(Language::Go) {
            continue;
        }
        if root.is_none() {
            root = info
                .absolute_path
                .strip_suffix(info.path.as_str())
                .map(std::path::PathBuf::from);
        }
        let mut dir = Some(parent_dir(&info.path));
        while let Some(d) = dir {
            if !dirs.insert(d.clone()) {
                break;
            }
            dir = (!d.is_empty()).then(|| parent_dir(&d));
        }
    }
    let Some(root) = root else {
        return Vec::new();
    };
    let mut modules = Vec::new();
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(root.join(&dir).join("go.mod")) else {
            continue;
        };
        let module = text.lines().find_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix("module")?;
            let path = rest.trim().trim_matches('"');
            (!path.is_empty() && rest.starts_with(char::is_whitespace)).then(|| path.to_string())
        });
        if let Some(module) = module {
            modules.push((dir, module));
        }
    }
    modules.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    modules
}

/// The repository directory an import path names, when it lies under the
/// module path of one of the repository's `go.mod` files.
fn repository_dir(modules: &[(String, String)], path: &str) -> Option<String> {
    for (dir, module) in modules {
        let rest = if path == module {
            ""
        } else if let Some(rest) = path.strip_prefix(module.as_str()) {
            match rest.strip_prefix('/') {
                Some(rest) => rest,
                None => continue,
            }
        } else {
            continue;
        };
        let joined = match (dir.is_empty(), rest.is_empty()) {
            (true, _) => rest.to_string(),
            (false, true) => dir.clone(),
            (false, false) => format!("{dir}/{rest}"),
        };
        return Some(joined);
    }
    None
}
