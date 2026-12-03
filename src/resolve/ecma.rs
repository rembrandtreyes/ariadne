//! JavaScript and TypeScript call resolution.
//!
//! Names resolve through the module they are written in: definitions,
//! module-level values and import bindings, following re-exports. Member
//! calls resolve through the receiver's class or interface and what it
//! extends or implements. A call is linked only when that evidence singles
//! out one definition.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::parse::types::{
    BindingKind, CallForm, FieldKind, Language, ParsedBinding, TypeExpr, COMMONJS_MODULE,
};

use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 20;

#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// A value of a class, interface or object type defined here.
    Instance {
        sym: SymId,
        args: Vec<Ty>,
    },
    /// A class as a value: `new` makes an instance.
    Class(SymId),
    /// `super` inside a member of this class.
    Super(SymId),
    Function(SymId),
    /// A module namespace; `None` when the module is outside the repository.
    Module(Option<FileIdx>),
    Array(Box<Ty>),
    Promise(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    /// One of several types.
    Union(Vec<Ty>),
    /// All of several types at once (an intersection, or a type parameter's
    /// constraints).
    All(Vec<Ty>),
    /// A function type.
    Fn {
        params: Vec<Ty>,
        ret: Box<Ty>,
    },
    External(String),
    Unknown,
}

#[derive(Clone)]
struct Ctx {
    file: FileIdx,
    class: Option<SymId>,
    func: Option<SymId>,
    subst: Vec<(String, Ty)>,
    /// True inside the body of the declaring function, where a type
    /// parameter is known by its constraint. Seen from a caller it stands
    /// for whatever the call supplies, which is not known here.
    inside: bool,
}

/// What a name on a type refers to.
enum Member {
    /// A method, or a field initialised with a function.
    Method(SymId),
    /// A field holding a value.
    Field(SymId, TypeExpr),
}

enum Named {
    Syms(Vec<SymId>),
    Value(Ty),
    External(String),
    /// A CommonJS export assigned more than once, or to a value that cannot
    /// be followed: which one a caller gets is not known. Holds the
    /// definitions among the values.
    Conflict(Vec<SymId>),
    None,
}

pub struct EcmaResolver<'m> {
    m: &'m Model,
    /// Top-level definitions by file and name.
    top: HashMap<FileIdx, HashMap<String, Vec<SymId>>>,
    module_vars: HashMap<FileIdx, HashMap<String, TypeExpr>>,
    bindings: HashMap<FileIdx, HashMap<String, usize>>,
    globs: HashMap<FileIdx, Vec<usize>>,
    /// CommonJS exports by file and exported name, one entry per assignment.
    exports: HashMap<FileIdx, HashMap<String, Vec<usize>>>,
    /// `main` of each repository directory's `package.json`, as a path
    /// from the repository root.
    package_mains: HashMap<String, String>,
    /// Fields by owner; the flag says the type was declared.
    fields: HashMap<SymId, HashMap<String, (TypeExpr, bool)>>,
    /// Definitions written directly inside another, by name.
    members: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    parents: HashMap<SymId, Vec<TypeExpr>>,
    /// The namespaces merged with a class, enum, function or namespace of
    /// the same name in the same scope (`class A {}` and `namespace A {}`).
    merged: HashMap<SymId, Vec<SymId>>,
    /// Import specifier → file, per importing file.
    specifiers: HashMap<FileIdx, HashMap<String, Option<FileIdx>>>,
}

fn is_ecma(language: Option<Language>) -> bool {
    matches!(language, Some(Language::JavaScript | Language::TypeScript))
}

impl<'m> EcmaResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            top: HashMap::new(),
            module_vars: HashMap::new(),
            bindings: HashMap::new(),
            globs: HashMap::new(),
            exports: HashMap::new(),
            package_mains: package_mains(model),
            fields: HashMap::new(),
            members: HashMap::new(),
            parents: HashMap::new(),
            merged: HashMap::new(),
            specifiers: HashMap::new(),
        };
        for (file, info) in model.files.iter().enumerate() {
            if !is_ecma(info.language) {
                continue;
            }
            for &sym in &info.symbols {
                let s = &model.symbols[sym];
                // A test is named by a sentence, not by a name in scope:
                // `describe("parse", …)` must not stand for `parse`.
                // The file's own symbol is no name; a TypeScript namespace is.
                if (s.kind == Kind::Module && s.name == crate::db::write::MODULE_SYMBOL)
                    || s.is_test_callback()
                {
                    continue;
                }
                match s.parent {
                    None => resolver
                        .top
                        .entry(file)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym),
                    Some(parent) => resolver
                        .members
                        .entry(parent)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym),
                }
            }
            // The methods of an object literal a function returns
            // (`function createStore() { return { save() {…} } }`, recorded
            // as `createStore.save`) are members of what the function
            // returns, which is typed by the function's name.
            let functions: HashMap<&str, SymId> = info
                .symbols
                .iter()
                .copied()
                .filter(|&f| model.symbols[f].kind == Kind::Function)
                .map(|f| (model.symbols[f].qualified_name.as_str(), f))
                .collect();
            for &sym in &info.symbols {
                let s = &model.symbols[sym];
                if s.kind != Kind::Method || s.parent.is_some() {
                    continue;
                }
                let Some((owner, name)) = s.qualified_name.rsplit_once('.') else {
                    continue;
                };
                if let Some(&function) = functions.get(owner) {
                    resolver
                        .members
                        .entry(function)
                        .or_default()
                        .entry(name.to_string())
                        .or_default()
                        .push(sym);
                }
            }
            for (i, binding) in info.bindings.iter().enumerate() {
                if binding.kind == BindingKind::Glob {
                    resolver.globs.entry(file).or_default().push(i);
                } else if binding.kind == BindingKind::Export {
                    resolver
                        .exports
                        .entry(file)
                        .or_default()
                        .entry(binding.name.clone())
                        .or_default()
                        .push(i);
                } else {
                    resolver
                        .bindings
                        .entry(file)
                        .or_default()
                        .insert(binding.name.clone(), i);
                }
            }
            for field in &info.fields {
                match field.owner_index.and_then(|i| info.symbols.get(i)) {
                    Some(&owner) => {
                        resolver
                            .fields
                            .entry(owner)
                            .or_default()
                            .entry(field.name.clone())
                            .or_insert_with(|| (field.ty.clone(), field.kind == FieldKind::Field));
                    }
                    None => {
                        resolver
                            .module_vars
                            .entry(file)
                            .or_default()
                            .insert(field.name.clone(), field.ty.clone());
                    }
                }
            }
            for heritage in &info.heritage {
                if let Some(&child) = heritage.child_index.and_then(|i| info.symbols.get(i)) {
                    resolver
                        .parents
                        .entry(child)
                        .or_default()
                        .push(heritage.parent.clone());
                }
            }
            if let Some(rows) = model.imports.get(&file) {
                for row in rows {
                    let entry = resolver
                        .specifiers
                        .entry(file)
                        .or_default()
                        .entry(row.module_path.clone())
                        .or_insert(None);
                    if entry.is_none() {
                        *entry = row.resolved_file;
                    }
                }
            }
        }
        // TypeScript merges a namespace with the class, enum, function or
        // namespace of its name in the same scope: `A.f` may be either's.
        let mut merged: HashMap<SymId, Vec<SymId>> = HashMap::new();
        for syms in resolver
            .top
            .values()
            .chain(resolver.members.values())
            .flat_map(HashMap::values)
        {
            let namespaces: Vec<SymId> = syms
                .iter()
                .copied()
                .filter(|&s| model.symbols[s].kind == Kind::Module)
                .collect();
            if namespaces.is_empty() {
                continue;
            }
            for &sym in syms {
                if matches!(
                    model.symbols[sym].kind,
                    Kind::Class | Kind::Enum | Kind::Function | Kind::Module
                ) {
                    let others: Vec<SymId> =
                        namespaces.iter().copied().filter(|&n| n != sym).collect();
                    if !others.is_empty() {
                        merged.insert(sym, others);
                    }
                }
            }
        }
        resolver.merged = merged;
        resolver
    }

    /// Imports that name a definition the file they import from does not
    /// define itself but re-exports (`export { f } from "./b"`,
    /// `export * from "./b"`, an import it exports again): the row and the
    /// definition it reaches.
    pub fn reexported_imports(&self) -> Vec<(FileIdx, usize, SymId)> {
        let mut found = Vec::new();
        for (&file, rows) in &self.m.imports {
            if !is_ecma(self.m.files[file].language) {
                continue;
            }
            for (index, row) in rows.iter().enumerate() {
                let Some(target) = row.resolved_file else {
                    continue;
                };
                if row.resolved_symbol.is_some() || row.imported_name == "*" {
                    continue;
                }
                let wanted = row.original_name.as_deref().unwrap_or(&row.imported_name);
                if let Named::Syms(syms) =
                    self.file_name(target, wanted, true, 0, &mut HashSet::new())
                {
                    if let [one] = syms.as_slice() {
                        found.push((file, index, *one));
                    }
                }
            }
        }
        found
    }

    // ------------------------------------------------------------------
    // Modules and names
    // ------------------------------------------------------------------

    /// The file an import specifier names, or `None` when it is outside the
    /// repository.
    fn module_file(&self, from: FileIdx, specifier: &str) -> Option<FileIdx> {
        if let Some(resolved) = self.specifiers.get(&from).and_then(|s| s.get(specifier)) {
            if resolved.is_some() {
                return *resolved;
            }
        }
        if !specifier.starts_with('.') {
            return None;
        }
        // A relative specifier the import phase has no row for (`require`).
        let dir = Path::new(&self.m.files[from].path)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        let base = normalize(&dir.join(specifier));
        let as_directory =
            specifier == "." || specifier.ends_with('/') || specifier.ends_with("..");
        if !as_directory {
            if let Some(found) = self.m.file_by_path.get(&base) {
                return Some(*found);
            }
            if let Some(found) = typescript_sources(&base)
                .iter()
                .find_map(|c| self.m.file_by_path.get(c).copied())
            {
                return Some(found);
            }
            let candidates = [
                format!("{base}.ts"),
                format!("{base}.tsx"),
                format!("{base}.js"),
                format!("{base}.jsx"),
                format!("{base}.mjs"),
                format!("{base}.cjs"),
            ];
            if let Some(found) = candidates
                .iter()
                .find_map(|c| self.m.file_by_path.get(c).copied())
            {
                return Some(found);
            }
        }
        // A directory: the `main` its `package.json` names, then its index.
        let prefix = if base.is_empty() {
            String::new()
        } else {
            format!("{base}/")
        };
        if let Some(main) = self.package_mains.get(&base) {
            let main = normalize(Path::new(&format!("{prefix}{main}")));
            let candidates = [
                main.clone(),
                format!("{main}.js"),
                format!("{main}.ts"),
                format!("{main}/index.js"),
                format!("{main}/index.ts"),
            ];
            if let Some(found) = candidates
                .iter()
                .find_map(|c| self.m.file_by_path.get(c).copied())
            {
                return Some(found);
            }
        }
        ["index.ts", "index.tsx", "index.js", "index.jsx"]
            .iter()
            .find_map(|index| {
                self.m
                    .file_by_path
                    .get(&format!("{prefix}{index}"))
                    .copied()
            })
    }

    /// What a file's CommonJS export `name` is: `None` when the file
    /// assigns no such export. [`COMMONJS_MODULE`] is the module itself.
    fn commonjs_export(
        &self,
        file: FileIdx,
        name: &str,
        depth: u32,
        visited: &mut HashSet<(FileIdx, String)>,
    ) -> Option<Named> {
        let indexes = self.exports.get(&file)?.get(name)?;
        if depth > MAX_DEPTH || !visited.insert((file, format!("#export {name}"))) {
            return Some(Named::None);
        }
        let mut values = Vec::new();
        for &index in indexes {
            let binding = &self.m.files[file].bindings[index];
            let value = match binding.target.as_slice() {
                [local_marker, local] if local_marker.is_empty() => {
                    self.file_name(file, local, false, depth + 1, visited)
                }
                [specifier] => match self.module_file(file, specifier) {
                    Some(target) => self.module_value(target, depth + 1, visited),
                    None => Named::External(specifier.clone()),
                },
                _ => Named::Value(Ty::Unknown),
            };
            values.push(value);
        }
        if values.len() == 1 {
            return values.pop();
        }
        let mut candidates = Vec::new();
        for value in values {
            if let Named::Syms(syms) | Named::Conflict(syms) = value {
                for sym in syms {
                    if !candidates.contains(&sym) {
                        candidates.push(sym);
                    }
                }
            }
        }
        Some(Named::Conflict(candidates))
    }

    /// What `require` of a file returns: its `module.exports` when assigned
    /// as a whole, otherwise its namespace.
    fn module_value(
        &self,
        file: FileIdx,
        depth: u32,
        visited: &mut HashSet<(FileIdx, String)>,
    ) -> Named {
        match self.commonjs_export(file, COMMONJS_MODULE, depth, visited) {
            Some(named) => named,
            None => Named::Value(Ty::Module(Some(file))),
        }
    }

    /// A name visible in a file: nested definitions of the enclosing
    /// functions, top-level definitions, module-level values, imports.
    fn lookup(&self, ctx: &Ctx, name: &str, depth: u32) -> Named {
        let mut current = ctx.func;
        let mut guard = 0;
        while let Some(f) = current {
            if let Some(nested) = self.members.get(&f).and_then(|m| m.get(name)) {
                let bindings: Vec<SymId> = nested
                    .iter()
                    .copied()
                    .filter(|&s| self.m.symbols[s].kind != Kind::Method)
                    .collect();
                // What a function or a namespace declares is in scope in it.
                let kind = self.m.symbols[f].kind;
                if (kind.is_callable() || kind == Kind::Module) && !bindings.is_empty() {
                    return Named::Syms(bindings);
                }
            }
            current = self.m.symbols[f].parent;
            guard += 1;
            if guard > 32 {
                break;
            }
        }
        self.file_name(ctx.file, name, false, depth, &mut HashSet::new())
    }

    /// A name defined in, imported into, or (with `exported_only`)
    /// exported from a file.
    fn file_name(
        &self,
        file: FileIdx,
        name: &str,
        exported_only: bool,
        depth: u32,
        visited: &mut HashSet<(FileIdx, String)>,
    ) -> Named {
        if exported_only && self.exports.contains_key(&file) {
            // A CommonJS module exports what it assigns to `exports`, and
            // nothing else.
            return self
                .commonjs_export(file, name, depth + 1, visited)
                .unwrap_or(Named::None);
        }
        if depth > MAX_DEPTH || !visited.insert((file, name.to_string())) {
            return Named::None;
        }
        if let Some(syms) = self.top.get(&file).and_then(|t| t.get(name)) {
            // A module-level `const` with a known value type reads as that
            // value; functions and classes are definitions.
            // A method of an object literal is not a name in scope.
            let definitions: Vec<SymId> = syms
                .iter()
                .copied()
                .filter(|&s| {
                    let kind = self.m.symbols[s].kind;
                    (kind.is_callable() && kind != Kind::Method)
                        || kind.is_type()
                        || kind == Kind::Module
                })
                .collect();
            if !definitions.is_empty() {
                return Named::Syms(definitions);
            }
        }
        if let Some(var) = self.module_vars.get(&file).and_then(|v| v.get(name)) {
            let ctx = Ctx {
                file,
                class: None,
                func: None,
                subst: Vec::new(),
                inside: true,
            };
            return Named::Value(self.eval(var, &ctx, depth + 1));
        }
        if let Some(&index) = self.bindings.get(&file).and_then(|b| b.get(name)) {
            let binding = &self.m.files[file].bindings[index];
            if !exported_only || binding.is_public {
                return self.resolve_binding(file, binding, depth + 1, visited);
            }
        }
        if exported_only || name != "default" {
            for &index in self.globs.get(&file).map(Vec::as_slice).unwrap_or_default() {
                let binding = &self.m.files[file].bindings[index];
                let Some(specifier) = binding.target.first() else {
                    continue;
                };
                if let Some(target) = self.module_file(file, specifier) {
                    match self.file_name(target, name, true, depth + 1, visited) {
                        Named::None => {}
                        found => return found,
                    }
                }
            }
        }
        if self.top.get(&file).is_some_and(|t| t.contains_key(name)) {
            // A constant or variable whose value is not known.
            return Named::Value(Ty::Unknown);
        }
        Named::None
    }

    fn resolve_binding(
        &self,
        file: FileIdx,
        binding: &ParsedBinding,
        depth: u32,
        visited: &mut HashSet<(FileIdx, String)>,
    ) -> Named {
        let Some(specifier) = binding.target.first() else {
            return Named::None;
        };
        if specifier.is_empty() {
            // `export { local as name }`, `export default local`
            return match binding.target.get(1) {
                Some(local) => self.file_name(file, local, false, depth + 1, visited),
                None => Named::None,
            };
        }
        let Some(target) = self.module_file(file, specifier) else {
            return Named::External(specifier.clone());
        };
        match binding.kind {
            BindingKind::Module => self.module_value(target, depth + 1, visited),
            _ => match binding.target.get(1) {
                Some(name) => self.file_name(target, name, true, depth + 1, visited),
                None => Named::None,
            },
        }
    }

    fn value_of(&self, named: Named) -> Ty {
        match named {
            Named::Syms(syms) => {
                // A class, function or namespace is its own value; an
                // interface or alias has none. A namespace is read as a class
                // whose members are all static.
                syms.iter()
                    .find_map(|&sym| match self.m.symbols[sym].kind {
                        Kind::Class | Kind::Enum | Kind::Module => Some(Ty::Class(sym)),
                        Kind::Function | Kind::Method => Some(Ty::Function(sym)),
                        _ => None,
                    })
                    .unwrap_or(Ty::Unknown)
            }
            Named::Value(ty) => ty,
            Named::External(name) => Ty::External(name),
            Named::Conflict(_) | Named::None => Ty::Unknown,
        }
    }

    // ------------------------------------------------------------------
    // Types
    // ------------------------------------------------------------------

    fn ctx_for_symbol(&self, sym: SymId, receiver: Option<(SymId, &[Ty])>) -> Ctx {
        let s = &self.m.symbols[sym];
        let class = receiver
            .map(|(class, _)| class)
            .or_else(|| self.owner_of(sym));
        let mut subst = Vec::new();
        if let Some((class, args)) = receiver {
            // The declaring type's parameters take the receiver's arguments.
            let declaring = self.owner_of(sym).unwrap_or(class);
            for (param, arg) in self.m.symbols[declaring].facts.type_args.iter().zip(args) {
                if let TypeExpr::Named { path, .. } = param {
                    if path.len() == 1 && *arg != Ty::Unknown {
                        subst.push((path[0].clone(), arg.clone()));
                    }
                }
            }
        }
        Ctx {
            file: s.file,
            class,
            func: s.kind.is_callable().then_some(sym),
            subst,
            inside: false,
        }
    }

    /// The class or interface a member belongs to.
    fn owner_of(&self, sym: SymId) -> Option<SymId> {
        let mut current = self.m.symbols[sym].parent;
        let mut guard = 0;
        while let Some(parent) = current {
            if self.m.symbols[parent].kind.is_type() {
                return Some(parent);
            }
            current = self.m.symbols[parent].parent;
            guard += 1;
            if guard > 32 {
                break;
            }
        }
        None
    }

    fn type_param(&self, ctx: &Ctx, name: &str, depth: u32) -> Option<Ty> {
        if let Some((_, ty)) = ctx.subst.iter().find(|(n, _)| n == name) {
            return Some(ty.clone());
        }
        for sym in [ctx.func, ctx.class].into_iter().flatten() {
            let declared = self.m.symbols[sym]
                .facts
                .type_params
                .iter()
                .any(|(n, _)| n == name);
            if declared && !ctx.inside {
                return Some(Ty::Unknown);
            }
            if let Some((_, bounds)) = self.m.symbols[sym]
                .facts
                .type_params
                .iter()
                .find(|(n, _)| n == name)
            {
                let bounds: Vec<Ty> = bounds
                    .iter()
                    .map(|b| self.eval(b, ctx, depth + 1))
                    .filter(|t| *t != Ty::Unknown)
                    .collect();
                return Some(match bounds.len() {
                    0 => Ty::Unknown,
                    1 => bounds.into_iter().next().unwrap_or(Ty::Unknown),
                    _ => Ty::All(bounds),
                });
            }
        }
        None
    }

    /// The type a type annotation names.
    fn named_type(&self, path: &[String], args: &[TypeExpr], ctx: &Ctx, depth: u32) -> Ty {
        let Some((first, rest)) = path.split_first() else {
            return Ty::Unknown;
        };
        let arg = |i: usize| {
            args.get(i)
                .map(|a| self.eval(a, ctx, depth + 1))
                .unwrap_or(Ty::Unknown)
        };
        if path.len() == 1 {
            match first.as_str() {
                "Self" => {
                    return ctx
                        .class
                        .map(|sym| Ty::Instance {
                            sym,
                            args: Vec::new(),
                        })
                        .unwrap_or(Ty::Unknown)
                }
                "#super" => return ctx.class.map(Ty::Super).unwrap_or(Ty::Unknown),
                "#fn" => {
                    return Ty::Fn {
                        ret: Box::new(arg(0)),
                        params: (1..args.len()).map(arg).collect(),
                    }
                }
                _ => {}
            }
            if let Some(param) = self.type_param(ctx, first, depth) {
                return param;
            }
        }
        // A type defined or imported here, possibly through a namespace.
        let mut named = self.lookup(ctx, first, depth);
        for segment in rest {
            named = match self.value_of(named) {
                Ty::Module(Some(file)) => {
                    self.file_name(file, segment, true, depth + 1, &mut HashSet::new())
                }
                Ty::Module(None) => Named::External(segment.clone()),
                Ty::Class(sym) => self
                    .namespace_with(sym, segment)
                    .map_or(Named::None, |ns| self.namespace_member(ns, segment)),
                _ => Named::None,
            };
        }
        match named {
            Named::Syms(syms) => {
                let type_sym = syms
                    .iter()
                    .copied()
                    .find(|&s| self.m.symbols[s].kind.is_type());
                if let Some(sym) = type_sym {
                    let evaluated: Vec<Ty> =
                        args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect();
                    return self.instance_of(sym, evaluated, depth + 1);
                }
                // What a function that returns an object literal with
                // methods returns: the methods are its members.
                syms.iter()
                    .copied()
                    .find(|&s| {
                        self.m.symbols[s].kind == Kind::Function
                            && (self.members.contains_key(&s) || self.fields.contains_key(&s))
                    })
                    .map(|sym| Ty::Instance {
                        sym,
                        args: Vec::new(),
                    })
                    .unwrap_or(Ty::Unknown)
            }
            Named::External(name) => Ty::External(name),
            // A class reached as a value, as `export default Model;` exports
            // it: as a type it is an instance of the class.
            Named::Value(Ty::Class(sym)) => {
                let evaluated: Vec<Ty> =
                    args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect();
                self.instance_of(sym, evaluated, depth + 1)
            }
            Named::Value(_) | Named::Conflict(_) | Named::None => {
                let last = path.last().map(String::as_str).unwrap_or_default();
                match last {
                    "Array"
                    | "ReadonlyArray"
                    | "Set"
                    | "ReadonlySet"
                    | "Iterable"
                    | "IterableIterator"
                    | "Iterator"
                    | "AsyncIterable"
                    | "AsyncIterableIterator"
                    | "Generator"
                    | "AsyncGenerator"
                    | "WeakSet" => Ty::Array(Box::new(arg(0))),
                    "Promise" | "PromiseLike" => Ty::Promise(Box::new(arg(0))),
                    "Awaited" => self.awaited(arg(0), depth + 1),
                    "Map" | "ReadonlyMap" | "WeakMap" | "Record" => {
                        Ty::Map(Box::new(arg(0)), Box::new(arg(1)))
                    }
                    "Partial" | "Required" | "Readonly" | "NonNullable" | "Omit" | "Pick"
                    | "Exclude" | "Extract" => arg(0),
                    "string" | "number" | "boolean" | "bigint" | "symbol" | "object" | "any"
                    | "unknown" | "String" | "Number" | "Boolean" | "Date" | "RegExp" | "Error"
                    | "Function" | "Object" | "Request" | "Response" | "Headers" | "URL"
                    | "URLSearchParams" | "Buffer" | "Uint8Array" | "ArrayBuffer" | "FormData"
                    | "Blob" | "File" | "ReadableStream" | "WritableStream" | "AbortSignal"
                    | "AbortController" => Ty::External(last.to_string()),
                    _ => Ty::Unknown,
                }
            }
        }
    }

    /// A value of a named type. Aliases stand for their target.
    fn instance_of(&self, sym: SymId, args: Vec<Ty>, depth: u32) -> Ty {
        let s = &self.m.symbols[sym];
        if s.kind == Kind::TypeAlias {
            if let Some(target) = &s.facts.declared_type {
                let mut ctx = self.ctx_for_symbol(sym, None);
                ctx.class = None;
                for (param, arg) in s.facts.type_args.iter().zip(&args) {
                    if let TypeExpr::Named { path, .. } = param {
                        if path.len() == 1 && *arg != Ty::Unknown {
                            ctx.subst.push((path[0].clone(), arg.clone()));
                        }
                    }
                }
                if depth > MAX_DEPTH {
                    return Ty::Unknown;
                }
                return self.eval(target, &ctx, depth + 1);
            }
        }
        Ty::Instance { sym, args }
    }

    fn eval(&self, expr: &TypeExpr, ctx: &Ctx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Unknown | TypeExpr::Deref(_) => Ty::Unknown,
            TypeExpr::Named { path, args } => self.named_type(path, args, ctx, depth),
            TypeExpr::Item { path } => {
                let Some((first, rest)) = path.split_first() else {
                    return Ty::Unknown;
                };
                let mut value = self.value_of(self.lookup(ctx, first, depth));
                for segment in rest {
                    value = self.attribute(&value, segment, depth + 1);
                }
                value
            }
            TypeExpr::Call {
                form,
                name,
                qualifier,
                receiver,
            } => match (name.as_str(), receiver) {
                ("#value", Some(held)) => {
                    let held = self.eval(held, ctx, depth + 1);
                    self.call_result(&held, depth + 1)
                }
                ("#await", Some(inner)) => {
                    let value = self.eval(inner, ctx, depth + 1);
                    self.awaited(value, depth + 1)
                }
                ("#index", Some(base)) => match self.eval(base, ctx, depth + 1) {
                    Ty::Array(element) => *element,
                    Ty::Map(_, value) => *value,
                    Ty::Tuple(items) => simplify_union(items),
                    _ => Ty::Unknown,
                },
                ("#param", Some(source)) => self.callback_param(source, qualifier, ctx, depth + 1),
                (_, Some(mocked))
                    if *form == CallForm::Free
                        && qualifier.first().map(String::as_str)
                            == Some(crate::parse::ecma::MOCK_MARK) =>
                {
                    match self.lookup(ctx, name, depth) {
                        // A mock stands for a value of the type it mocks.
                        Named::External(module) if is_mocking_library(&module) => {
                            self.eval(mocked, ctx, depth + 1)
                        }
                        named => {
                            let callee = self.value_of(named);
                            self.call_result(&callee, depth + 1)
                        }
                    }
                }
                (_, Some(receiver)) if *form == CallForm::Method => {
                    let receiver = self.eval(receiver, ctx, depth + 1);
                    self.method_result(&receiver, name, depth + 1)
                }
                _ => {
                    let callee = self.value_of(self.lookup(ctx, name, depth));
                    self.call_result(&callee, depth + 1)
                }
            },
            TypeExpr::Field { base, name } => {
                let base = self.eval(base, ctx, depth + 1);
                self.attribute(&base, name, depth + 1)
            }
            TypeExpr::Inner(inner) => match self.eval(inner, ctx, depth + 1) {
                Ty::Array(element) => *element,
                Ty::Map(key, value) => Ty::Tuple(vec![*key, *value]),
                _ => Ty::Unknown,
            },
            TypeExpr::TupleElem { base, index } => match self.eval(base, ctx, depth + 1) {
                Ty::Tuple(items) => items.get(*index).cloned().unwrap_or(Ty::Unknown),
                Ty::Array(element) => *element,
                _ => Ty::Unknown,
            },
            TypeExpr::Tuple(items) => {
                Ty::Tuple(items.iter().map(|i| self.eval(i, ctx, depth + 1)).collect())
            }
            TypeExpr::Union(items) => {
                simplify_union(items.iter().map(|i| self.eval(i, ctx, depth + 1)).collect())
            }
            TypeExpr::Bound(items) => {
                let members: Vec<Ty> = items
                    .iter()
                    .map(|i| self.eval(i, ctx, depth + 1))
                    .filter(|t| *t != Ty::Unknown)
                    .collect();
                match members.len() {
                    0 => Ty::Unknown,
                    1 => members.into_iter().next().unwrap_or(Ty::Unknown),
                    _ => Ty::All(members),
                }
            }
        }
    }

    /// Type of an untyped callback parameter, from the function type the
    /// callback must have.
    fn callback_param(&self, source: &TypeExpr, selector: &[String], ctx: &Ctx, depth: u32) -> Ty {
        let (Some(which), Some(position)) = (
            selector.first(),
            selector.get(1).and_then(|p| p.parse::<usize>().ok()),
        ) else {
            return Ty::Unknown;
        };
        let function_type = if which == "#self" {
            self.eval(source, ctx, depth + 1)
        } else {
            let Ok(argument) = which.parse::<usize>() else {
                return Ty::Unknown;
            };
            // Callbacks of array and promise methods receive the payload.
            if let TypeExpr::Field { base, name } = source {
                match self.eval(base, ctx, depth + 1) {
                    Ty::Array(element)
                        if argument == 0 && crate::parse::ecma::is_element_callback(name) =>
                    {
                        return if position == 0 { *element } else { Ty::Unknown };
                    }
                    Ty::Promise(inner) if argument == 0 && name == "then" => {
                        return if position == 0 { *inner } else { Ty::Unknown };
                    }
                    _ => {}
                }
            }
            match self.eval(source, ctx, depth + 1) {
                Ty::Function(callee) => {
                    let Some(param) = self.m.symbols[callee].facts.params.get(argument) else {
                        return Ty::Unknown;
                    };
                    let callee_ctx = self.ctx_for_symbol(callee, None);
                    self.eval(param, &callee_ctx, depth + 1)
                }
                Ty::Fn { params, .. } => params.get(argument).cloned().unwrap_or(Ty::Unknown),
                _ => Ty::Unknown,
            }
        };
        fn pick(ty: &Ty, position: usize) -> Ty {
            match ty {
                Ty::Fn { params, .. } => params.get(position).cloned().unwrap_or(Ty::Unknown),
                // Every alternative must agree on the parameter.
                Ty::Union(members) => {
                    let found: Vec<Ty> = members
                        .iter()
                        .map(|m| pick(m, position))
                        .filter(|t| *t != Ty::Unknown)
                        .collect();
                    match found.split_first() {
                        Some((first, rest)) if rest.iter().all(|t| t == first) => first.clone(),
                        _ => Ty::Unknown,
                    }
                }
                _ => Ty::Unknown,
            }
        }
        pick(&function_type, position)
    }

    fn call_result(&self, callee: &Ty, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match callee {
            Ty::Class(class) => Ty::Instance {
                sym: *class,
                args: Vec::new(),
            },
            Ty::Function(function) => self.return_type(*function, None, depth + 1),
            Ty::Fn { ret, .. } => (**ret).clone(),
            Ty::Union(members) => simplify_union(
                members
                    .iter()
                    .map(|m| self.call_result(m, depth + 1))
                    .collect(),
            ),
            _ => Ty::Unknown,
        }
    }

    fn return_type(&self, function: SymId, receiver: Option<(SymId, &[Ty])>, depth: u32) -> Ty {
        let Some(declared) = &self.m.symbols[function].facts.declared_type else {
            return Ty::Unknown;
        };
        let ctx = self.ctx_for_symbol(function, receiver);
        self.eval(declared, &ctx, depth + 1)
    }

    /// What `await` gives for a value of `ty`: a promise's payload, and for
    /// an instance of a class that extends or implements `Promise` or
    /// `PromiseLike` (a thenable), the payload that declares.
    fn awaited(&self, ty: Ty, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match ty {
            Ty::Promise(inner) => *inner,
            Ty::Union(members) => simplify_union(
                members
                    .into_iter()
                    .map(|m| self.awaited(m, depth + 1))
                    .collect(),
            ),
            Ty::Instance { sym, args } => self
                .thenable_payload(sym, &args, depth + 1)
                .unwrap_or(Ty::Instance { sym, args }),
            other => other,
        }
    }

    /// The payload of a thenable class, `T` of the `Promise<T>` or
    /// `PromiseLike<T>` it extends or implements, directly or through a
    /// class of its own; its type parameters take `args`.
    fn thenable_payload(&self, sym: SymId, args: &[Ty], depth: u32) -> Option<Ty> {
        if depth > MAX_DEPTH {
            return None;
        }
        let declared = self.parents.get(&sym)?;
        let s = &self.m.symbols[sym];
        let mut ctx = Ctx {
            file: s.file,
            class: Some(sym),
            func: s.parent.filter(|&p| self.m.symbols[p].kind.is_callable()),
            subst: Vec::new(),
            inside: false,
        };
        for (param, arg) in s.facts.type_args.iter().zip(args) {
            if let TypeExpr::Named { path, .. } = param {
                if path.len() == 1 && *arg != Ty::Unknown {
                    ctx.subst.push((path[0].clone(), arg.clone()));
                }
            }
        }
        declared
            .iter()
            .find_map(|parent| match self.eval(parent, &ctx, depth + 1) {
                Ty::Promise(inner) => Some(*inner),
                Ty::Instance { sym: p, args } if p != sym => {
                    self.thenable_payload(p, &args, depth + 1)
                }
                _ => None,
            })
    }

    /// Types a class or interface extends or implements, as symbols.
    fn parent_types(&self, sym: SymId) -> Vec<SymId> {
        let ctx = Ctx {
            file: self.m.symbols[sym].file,
            class: None,
            func: self.m.symbols[sym]
                .parent
                .filter(|&p| self.m.symbols[p].kind.is_callable()),
            subst: Vec::new(),
            inside: true,
        };
        let mut out = Vec::new();
        for parent in self
            .parents
            .get(&sym)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let mut stack = vec![self.eval(parent, &ctx, 1)];
            while let Some(ty) = stack.pop() {
                match ty {
                    Ty::Instance { sym: p, .. } | Ty::Class(p) if p != sym => {
                        if !out.contains(&p) {
                            out.push(p);
                        }
                    }
                    Ty::All(members) | Ty::Union(members) => stack.extend(members),
                    _ => {}
                }
            }
        }
        out
    }

    fn has_external_parent(&self, sym: SymId, seen: &mut HashSet<SymId>) -> bool {
        if !seen.insert(sym) {
            return false;
        }
        let declared = self.parents.get(&sym).map(Vec::len).unwrap_or(0);
        let resolved = self.parent_types(sym);
        if resolved.len() < declared {
            return true;
        }
        resolved
            .into_iter()
            .any(|p| self.has_external_parent(p, seen))
    }

    fn linearise(&self, sym: SymId, order: &mut Vec<SymId>, seen: &mut HashSet<SymId>, depth: u32) {
        if depth > 24 || !seen.insert(sym) {
            return;
        }
        order.push(sym);
        for parent in self.parent_types(sym) {
            self.linearise(parent, order, seen, depth + 1);
        }
    }

    /// What `name` is on a type: the nearest declaration along the type and
    /// what it extends or implements. A field hides a method further up.
    fn member(&self, sym: SymId, name: &str, skip_own: bool) -> Option<Member> {
        let mut order = Vec::new();
        self.linearise(sym, &mut order, &mut HashSet::new(), 0);
        let mut inferred: Option<Member> = None;
        for (i, &owner) in order.iter().enumerate() {
            if skip_own && i == 0 {
                continue;
            }
            // What a function returns has the methods of the object it
            // returns; a definition inside the function is one of its
            // members only where no property of that object says otherwise.
            let shadowed = self.m.symbols[owner].kind == Kind::Function
                && self
                    .fields
                    .get(&owner)
                    .is_some_and(|f| f.contains_key(name));
            if let Some(found) = self.members.get(&owner).and_then(|m| m.get(name)) {
                let callables: Vec<SymId> = found
                    .iter()
                    .copied()
                    .filter(|&s| {
                        let kind = self.m.symbols[s].kind;
                        kind.is_callable() && (!shadowed || kind == Kind::Method)
                    })
                    .collect();
                // A getter and setter share a name; overload signatures of
                // an interface method share a symbol in the compiler too.
                if let Some(&first) = callables
                    .iter()
                    .find(|&&s| !self.has_decorator(s, "setter"))
                    .or(callables.first())
                {
                    return Some(Member::Method(first));
                }
            }
            if let Some((ty, declared)) = self.fields.get(&owner).and_then(|f| f.get(name)) {
                if *declared {
                    return Some(Member::Field(owner, ty.clone()));
                }
                inferred.get_or_insert(Member::Field(owner, ty.clone()));
            }
        }
        inferred
    }

    /// A TypeScript `namespace`, which the index records as a module.
    fn is_namespace(&self, sym: SymId) -> bool {
        self.m.symbols[sym].kind == Kind::Module
    }

    /// What a namespace declares under `name`: its functions, classes and
    /// the namespaces nested in it.
    fn namespace_member(&self, ns: SymId, name: &str) -> Named {
        match self.members.get(&ns).and_then(|m| m.get(name)) {
            Some(syms) if !syms.is_empty() => Named::Syms(syms.clone()),
            _ => Named::None,
        }
    }

    /// The namespace that declares `name` for the value `sym`: `sym` itself
    /// when it is a namespace that does, else a namespace merged with it.
    fn namespace_with(&self, sym: SymId, name: &str) -> Option<SymId> {
        let declares = |ns: SymId| self.members.get(&ns).is_some_and(|m| m.contains_key(name));
        if self.is_namespace(sym) && declares(sym) {
            return Some(sym);
        }
        self.merged
            .get(&sym)?
            .iter()
            .copied()
            .find(|&ns| declares(ns))
    }

    fn find_member(&self, sym: SymId, name: &str, skip_own: bool) -> Option<SymId> {
        match self.member(sym, name, skip_own) {
            Some(Member::Method(method)) => Some(method),
            _ => None,
        }
    }

    fn has_decorator(&self, sym: SymId, decorator: &str) -> bool {
        self.m.symbols[sym]
            .decorators
            .iter()
            .any(|d| d == decorator)
    }

    fn find_field(&self, sym: SymId, name: &str) -> Option<(SymId, TypeExpr)> {
        match self.member(sym, name, false) {
            Some(Member::Field(owner, ty)) => Some((owner, ty)),
            _ => None,
        }
    }

    /// The value of `base.name`.
    fn attribute(&self, base: &Ty, name: &str, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        if let Ty::Class(sym) | Ty::Function(sym) = base {
            if let Some(ns) = self.namespace_with(*sym, name) {
                return self.value_of(self.namespace_member(ns, name));
            }
        }
        match base {
            Ty::Module(Some(file)) => {
                self.value_of(self.file_name(*file, name, true, depth, &mut HashSet::new()))
            }
            Ty::Module(None) => Ty::External(name.to_string()),
            Ty::Class(ns) if self.is_namespace(*ns) => {
                self.value_of(self.namespace_member(*ns, name))
            }
            Ty::Instance { sym, args } => {
                if let Some((owner, field)) = self.find_field(*sym, name) {
                    let mut ctx = self.ctx_for_symbol(owner, Some((*sym, args)));
                    // A property of the object a function returns names
                    // what is in scope inside the function.
                    if !self.m.symbols[owner].kind.is_callable() {
                        ctx.func = None;
                    }
                    ctx.class = Some(*sym);
                    return self.eval(&field, &ctx, depth + 1);
                }
                match self.find_member(*sym, name, false) {
                    Some(member) if self.has_decorator(member, "getter") => {
                        self.return_type(member, Some((*sym, args)), depth + 1)
                    }
                    Some(member) => Ty::Function(member),
                    None => Ty::Unknown,
                }
            }
            Ty::Class(sym) | Ty::Super(sym) => match self.find_field(*sym, name) {
                Some((owner, field)) => {
                    let mut ctx = self.ctx_for_symbol(owner, None);
                    ctx.func = None;
                    ctx.class = Some(*sym);
                    self.eval(&field, &ctx, depth + 1)
                }
                None => self
                    .find_member(*sym, name, matches!(base, Ty::Super(_)))
                    .map(Ty::Function)
                    .unwrap_or(Ty::Unknown),
            },
            Ty::Union(members) => simplify_union(
                members
                    .iter()
                    .map(|m| self.attribute(m, name, depth + 1))
                    .collect(),
            ),
            Ty::All(members) => members
                .iter()
                .map(|m| self.attribute(m, name, depth + 1))
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    /// Result type of `receiver.name(…)`.
    fn method_result(&self, receiver: &Ty, name: &str, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        if let Ty::Class(sym) | Ty::Function(sym) = receiver {
            if let Some(ns) = self.namespace_with(*sym, name) {
                let callee = self.value_of(self.namespace_member(ns, name));
                return self.call_result(&callee, depth + 1);
            }
        }
        match receiver {
            Ty::Module(Some(file)) => {
                let callee =
                    self.value_of(self.file_name(*file, name, true, depth, &mut HashSet::new()));
                self.call_result(&callee, depth + 1)
            }
            Ty::Instance { sym, args } => match self.find_member(*sym, name, false) {
                Some(member) => self.return_type(member, Some((*sym, args)), depth + 1),
                None => {
                    let held = self.attribute(receiver, name, depth + 1);
                    self.call_result(&held, depth + 1)
                }
            },
            Ty::Class(sym) | Ty::Super(sym) => {
                match self.find_member(*sym, name, matches!(receiver, Ty::Super(_))) {
                    Some(member) => self.return_type(member, Some((*sym, &[])), depth + 1),
                    None => Ty::Unknown,
                }
            }
            Ty::Array(element) => match name {
                "find" | "findLast" | "at" | "pop" | "shift" => (**element).clone(),
                "filter" | "slice" | "concat" | "reverse" | "sort" | "toSorted" | "toReversed"
                | "splice" | "values" | "flat" => receiver.clone(),
                _ => Ty::Unknown,
            },
            Ty::Promise(_) => match name {
                "catch" | "finally" => receiver.clone(),
                _ => Ty::Unknown,
            },
            Ty::Map(key, value) => match name {
                "get" => (**value).clone(),
                "values" => Ty::Array(value.clone()),
                "keys" => Ty::Array(key.clone()),
                "entries" => Ty::Array(Box::new(Ty::Tuple(vec![
                    (**key).clone(),
                    (**value).clone(),
                ]))),
                _ => Ty::Unknown,
            },
            Ty::Union(members) => simplify_union(
                members
                    .iter()
                    .map(|m| self.method_result(m, name, depth + 1))
                    .collect(),
            ),
            Ty::All(members) => members
                .iter()
                .map(|m| self.method_result(m, name, depth + 1))
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    // ------------------------------------------------------------------
    // Decisions
    // ------------------------------------------------------------------

    fn ctx_for_call(&self, call: &CallRow) -> Ctx {
        let mut ctx = Ctx {
            file: call.file,
            class: None,
            func: None,
            subst: Vec::new(),
            inside: true,
        };
        if let Some(caller) = call.caller {
            let s = &self.m.symbols[caller];
            if s.kind.is_type() {
                ctx.class = Some(caller);
            } else if s.kind.is_callable() {
                ctx.func = Some(caller);
                ctx.class = self.owner_of(caller);
            }
        }
        ctx
    }

    fn link_named(&self, syms: Vec<SymId>, call: &CallRow, name: &str) -> Decision {
        let targets: Vec<SymId> = syms
            .into_iter()
            .filter(|&s| {
                let kind = self.m.symbols[s].kind;
                kind.is_callable() || kind == Kind::Class
            })
            .collect();
        match targets.as_slice() {
            [] => Decision::unlinked(
                Label::Unknown,
                format!("`{name}` is not a function or class"),
            ),
            [target] => self.linked_by_file(*target, call, format!("definition of `{name}`")),
            many => Decision::ambiguous(
                many.to_vec(),
                format!("`{name}` is defined more than once in the same scope"),
            ),
        }
    }

    fn linked_by_file(&self, target: SymId, call: &CallRow, why: String) -> Decision {
        let label = if self.m.symbols[target].file == call.file {
            Label::SameFile
        } else {
            Label::Import
        };
        Decision::linked(target, label, why)
    }

    /// A call through a variable, parameter or property: it names the
    /// variable, not a definition, so it is not linked.
    fn held_value(&self, held: &Ty, name: &str) -> Decision {
        let mut candidates = Vec::new();
        let what = match held {
            Ty::External(what) => {
                return Decision::unlinked(
                    Label::External,
                    format!("`{what}` is defined outside the repository"),
                )
            }
            Ty::Class(sym) => {
                candidates.push(*sym);
                Some(format!("the class `{}`", self.m.symbols[*sym].name))
            }
            Ty::Function(sym) => {
                candidates.push(*sym);
                Some(format!("the function `{}`", self.m.symbols[*sym].name))
            }
            Ty::Fn { .. } => Some("a function".to_string()),
            _ => None,
        };
        let evidence = match what {
            Some(what) => format!("`{name}` is a variable holding {what}"),
            None => format!("`{name}` is a variable; what it holds is not known"),
        };
        let mut decision = Decision::unlinked(Label::Local, evidence);
        decision.candidates = candidates;
        decision
    }

    /// `new Class(…)`: the class's own constructor when it declares one,
    /// otherwise the class. An inherited constructor is not named by the
    /// call, so it is not the target.
    fn construct(&self, class: SymId, call: &CallRow) -> Decision {
        let name = &self.m.symbols[class].name;
        let constructor = self
            .members
            .get(&class)
            .and_then(|m| m.get("constructor"))
            .and_then(|c| c.first());
        match constructor {
            Some(&constructor) => {
                self.linked_by_file(constructor, call, format!("constructor of `{name}`"))
            }
            None => self.linked_by_file(class, call, format!("class `{name}`")),
        }
    }

    fn method_decision(&self, receiver: &Ty, name: &str, depth: u32) -> Decision {
        if let Ty::Class(sym) | Ty::Function(sym) = receiver {
            match self.namespace_with(*sym, name) {
                Some(ns) if ns != *sym => {
                    return self.method_decision(&Ty::Class(ns), name, depth + 1);
                }
                _ => {}
            }
        }
        match receiver {
            Ty::Module(Some(file)) => {
                let path = &self.m.files[*file].path;
                match self.file_name(*file, name, true, depth, &mut HashSet::new()) {
                    Named::Syms(syms) => {
                        let targets: Vec<SymId> = syms
                            .into_iter()
                            .filter(|&s| {
                                let kind = self.m.symbols[s].kind;
                                kind.is_callable() || kind == Kind::Class
                            })
                            .collect();
                        match targets.as_slice() {
                            [target] => Decision::linked(
                                *target,
                                Label::Qualified,
                                format!("`{name}` exported by `{path}`"),
                            ),
                            [] => Decision::unlinked(
                                Label::Unknown,
                                format!("`{name}` of `{path}` is not a function or class"),
                            ),
                            many => Decision::ambiguous(
                                many.to_vec(),
                                format!("`{path}` defines `{name}` more than once"),
                            ),
                        }
                    }
                    Named::Value(held) => self.held_value(&held, name),
                    Named::Conflict(candidates) => Decision::ambiguous(
                        candidates,
                        format!("`{path}` assigns its export `{name}` more than once"),
                    ),
                    Named::External(what) => Decision::unlinked(
                        Label::External,
                        format!("`{what}` is defined outside the repository"),
                    ),
                    Named::None => Decision::unlinked(
                        Label::Unknown,
                        format!("`{path}` does not export `{name}`"),
                    ),
                }
            }
            Ty::Module(None) => {
                Decision::unlinked(Label::External, "a module outside the repository")
            }
            Ty::Class(ns) if self.is_namespace(*ns) => {
                let namespace = &self.m.symbols[*ns].name;
                let targets: Vec<SymId> = match self.namespace_member(*ns, name) {
                    Named::Syms(syms) => syms
                        .into_iter()
                        .filter(|&s| self.m.symbols[s].kind.is_callable())
                        .collect(),
                    _ => Vec::new(),
                };
                match targets.as_slice() {
                    [target] => Decision::linked(
                        *target,
                        Label::Qualified,
                        format!("`{name}` of namespace `{namespace}`"),
                    ),
                    [] => Decision::unlinked(
                        Label::Unknown,
                        format!("namespace `{namespace}` declares no function `{name}`"),
                    ),
                    many => Decision::ambiguous(
                        many.to_vec(),
                        format!("namespace `{namespace}` declares `{name}` more than once"),
                    ),
                }
            }
            Ty::Instance { sym, .. } | Ty::Class(sym) | Ty::Super(sym) => {
                let type_name = &self.m.symbols[*sym].name;
                let skip_own = matches!(receiver, Ty::Super(_));
                if let Some(member) = self.find_member(*sym, name, skip_own) {
                    let owner = self
                        .owner_of(member)
                        .map(|o| self.m.symbols[o].name.clone())
                        .unwrap_or_default();
                    let how = if owner == *type_name {
                        format!("method `{name}` of `{type_name}`")
                    } else {
                        format!("method `{name}` of `{type_name}`, declared by `{owner}`")
                    };
                    return Decision::linked(member, Label::ReceiverType, how);
                }
                if self.find_field(*sym, name).is_some() {
                    let held = self.attribute(receiver, name, depth + 1);
                    // `return { save }` names the function `save`: unlike a
                    // variable, the property holds that definition.
                    if let (Ty::Function(target), Kind::Function) =
                        (&held, self.m.symbols[*sym].kind)
                    {
                        return Decision::linked(
                            *target,
                            Label::ReceiverType,
                            format!(
                                "`{name}` of what `{type_name}` returns is the function `{}`",
                                self.m.symbols[*target].name
                            ),
                        );
                    }
                    return self.held_value(&held, name);
                }
                if self.has_external_parent(*sym, &mut HashSet::new()) {
                    Decision::unlinked(
                        Label::External,
                        format!(
                            "`{type_name}` inherits `{name}` from a type outside the repository"
                        ),
                    )
                } else {
                    Decision::unlinked(
                        Label::Unknown,
                        format!("`{type_name}` and the types it extends declare no `{name}`"),
                    )
                }
            }
            Ty::Union(members) => {
                let decisions: Vec<Decision> = members
                    .iter()
                    .filter(|m| **m != Ty::Unknown)
                    .map(|m| self.method_decision(m, name, depth + 1))
                    .collect();
                merge_decisions(decisions, name)
            }
            Ty::All(members) => members
                .iter()
                .map(|m| self.method_decision(m, name, depth + 1))
                .find(|d| d.target.is_some())
                .unwrap_or_else(|| {
                    Decision::unlinked(Label::Unknown, format!("no constraint declares `{name}`"))
                }),
            Ty::Array(_)
            | Ty::Promise(_)
            | Ty::Map(_, _)
            | Ty::Tuple(_)
            | Ty::Fn { .. }
            | Ty::Function(_) => {
                Decision::unlinked(Label::Builtin, format!("`{name}` of a built-in type"))
            }
            Ty::External(what) => Decision::unlinked(
                Label::External,
                format!("`{what}` is defined outside the repository"),
            ),
            Ty::Unknown => Decision::unlinked(Label::Unknown, "the receiver's type is not known"),
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let ctx = self.ctx_for_call(call);
        let name = call
            .callee_name
            .rsplit(['.', '?'])
            .next()
            .unwrap_or(&call.callee_name);
        match call.form {
            CallForm::Method => {
                let receiver = call
                    .receiver_type
                    .as_ref()
                    .map(|r| self.eval(r, &ctx, 0))
                    .unwrap_or(Ty::Unknown);
                let mut decision = self.method_decision(&receiver, name, 0);
                if decision.label == Label::Unknown && decision.candidates.is_empty() {
                    if is_runtime_object(call.receiver.as_deref().unwrap_or_default()) {
                        return Decision::unlinked(Label::Builtin, "a runtime object");
                    }
                    decision.candidates = self.same_named_methods(name);
                }
                decision
            }
            CallForm::New => {
                let class = match &call.receiver_type {
                    // `super(…)`: the parent's constructor.
                    Some(TypeExpr::Named { path, .. }) if path == &["#super"] => ctx
                        .class
                        .and_then(|sym| self.parent_types(sym).first().copied())
                        .map(Ty::Class)
                        .unwrap_or(Ty::Unknown),
                    // `new ns.Class(…)`
                    Some(held @ TypeExpr::Field { .. }) => self.eval(held, &ctx, 0),
                    // `new local(…)`: a variable holding a class.
                    Some(held) => {
                        let held = self.eval(held, &ctx, 0);
                        return self.held_value(&held, name);
                    }
                    None => self.value_of(self.lookup(&ctx, name, 0)),
                };
                match class {
                    Ty::Class(class) => self.construct(class, call),
                    Ty::External(what) => Decision::unlinked(
                        Label::External,
                        format!("`{what}` is defined outside the repository"),
                    ),
                    Ty::Module(None) => {
                        Decision::unlinked(Label::External, "a module outside the repository")
                    }
                    _ if is_builtin(name) => {
                        Decision::unlinked(Label::Builtin, format!("`{name}` is a built-in"))
                    }
                    _ => Decision::unlinked(
                        Label::Unknown,
                        format!("no class named `{name}` is in scope"),
                    ),
                }
            }
            _ => {
                if let Some(held) = &call.receiver_type {
                    let held = self.eval(held, &ctx, 0);
                    return self.held_value(&held, name);
                }
                match self.lookup(&ctx, name, 0) {
                    Named::Syms(syms) => self.link_named(syms, call, name),
                    Named::Value(held) => self.held_value(&held, name),
                    Named::Conflict(candidates) => Decision::ambiguous(
                        candidates,
                        format!("the export `{name}` is imported from is assigned more than once"),
                    ),
                    Named::External(what) => Decision::unlinked(
                        Label::External,
                        format!("`{name}` is imported from `{what}`, outside the repository"),
                    ),
                    Named::None => {
                        if is_builtin(name) {
                            Decision::unlinked(Label::Builtin, format!("`{name}` is a built-in"))
                        } else {
                            Decision::unlinked(
                                Label::Unknown,
                                format!("no definition of `{name}` is in scope"),
                            )
                        }
                    }
                }
            }
        }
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
                        self.m.symbols[s].kind.is_callable()
                            && is_ecma(self.m.language_of(s))
                            && !self.m.symbols[s].is_test_callback()
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(20);
        out
    }
}

/// Most definitions a call on a union is linked to; a wider union stays
/// `ambiguous`, its definitions listed as candidates.
const MAX_UNION_TARGETS: usize = 16;

/// Several possible receiver types. When they agree on one definition, the
/// call is linked to it. When each type that is decided provides its own,
/// the call runs one of them depending on the value, and is linked to each
/// (`receiver_union`); a member outside the repository or built in adds no
/// definition to link. When a member is undecided (`ambiguous`, `unknown`,
/// a callback), so is the call.
fn merge_decisions(decisions: Vec<Decision>, name: &str) -> Decision {
    let mut targets: Vec<SymId> = Vec::new();
    let mut unlinked: Option<Decision> = None;
    let mut first_linked: Option<Decision> = None;
    // Every member linked, or known to lie outside the repository.
    let mut decided = true;
    for decision in decisions {
        match decision.target {
            Some(target) => {
                let several = if decision.label == Label::ReceiverUnion {
                    decision.candidates.as_slice()
                } else {
                    &[]
                };
                for &t in std::iter::once(&target).chain(several) {
                    if !targets.contains(&t) {
                        targets.push(t);
                    }
                }
                first_linked.get_or_insert(decision);
            }
            None => {
                if decision.label == Label::Ambiguous {
                    for candidate in &decision.candidates {
                        if !targets.contains(candidate) {
                            targets.push(*candidate);
                        }
                    }
                }
                decided &= matches!(decision.label, Label::External | Label::Builtin);
                unlinked.get_or_insert(decision);
            }
        }
    }
    match (targets.len(), first_linked, unlinked) {
        (1, Some(linked), None) => linked,
        (0, _, Some(unlinked)) => unlinked,
        (0, _, None) => Decision::unlinked(Label::Unknown, "the receiver's type is not known"),
        (count, Some(_), _) if decided && count <= MAX_UNION_TARGETS => Decision::union(
            targets,
            format!("`{name}`: the value is one of several types, each with its own `{name}`"),
        ),
        _ => Decision::ambiguous(
            targets,
            format!("`{name}`: the value may be one of several types"),
        ),
    }
}

/// Packages whose `mock`, `instance`, `createMock` and the like return a
/// value of the type they mock.
fn is_mocking_library(specifier: &str) -> bool {
    specifier.ends_with("/ts-mockito")
        || matches!(
            specifier,
            "ts-mockito"
                | "jest-mock-extended"
                | "vitest-mock-extended"
                | "@golevelup/ts-jest"
                | "@golevelup/ts-vitest"
        )
}

fn simplify_union(members: Vec<Ty>) -> Ty {
    let mut out: Vec<Ty> = Vec::new();
    for member in members {
        match member {
            Ty::Unknown => {}
            Ty::Union(inner) => {
                for ty in inner {
                    if ty != Ty::Unknown && !out.contains(&ty) {
                        out.push(ty);
                    }
                }
            }
            ty => {
                if !out.contains(&ty) {
                    out.push(ty);
                }
            }
        }
    }
    match out.len() {
        0 => Ty::Unknown,
        1 => out.remove(0),
        _ => Ty::Union(out),
    }
}

/// `main` of every `package.json` in a directory that holds JavaScript or
/// TypeScript sources, or is above one, keyed by the directory's path from
/// the repository root (`""` for the root).
fn package_mains(model: &Model) -> HashMap<String, String> {
    let mut dirs: HashSet<String> = HashSet::new();
    let mut root: Option<std::path::PathBuf> = None;
    for info in &model.files {
        if !is_ecma(info.language) {
            continue;
        }
        if root.is_none() {
            root = info
                .absolute_path
                .strip_suffix(info.path.as_str())
                .map(std::path::PathBuf::from);
        }
        let mut dir = Path::new(&info.path).parent();
        while let Some(d) = dir {
            if !dirs.insert(normalize(d)) {
                break;
            }
            dir = d.parent();
        }
    }
    let mut mains = HashMap::new();
    let Some(root) = root else {
        return mains;
    };
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(root.join(&dir).join("package.json")) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(main) = json.get("main").and_then(|m| m.as_str()) {
            mains.insert(dir, main.to_string());
        }
    }
    mains
}

fn normalize(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                parts.pop();
            }
            std::path::Component::CurDir => {}
            other => parts.push(other.as_os_str().to_string_lossy().to_string()),
        }
    }
    parts.join("/")
}

fn is_runtime_object(receiver: &str) -> bool {
    let head = receiver
        .split(['.', '(', '[', '?', '!'])
        .next()
        .unwrap_or(receiver);
    matches!(
        head,
        "console"
            | "window"
            | "document"
            | "navigator"
            | "location"
            | "history"
            | "Math"
            | "JSON"
            | "Object"
            | "Array"
            | "Promise"
            | "Number"
            | "String"
            | "Boolean"
            | "RegExp"
            | "Date"
            | "Map"
            | "Set"
            | "WeakMap"
            | "WeakSet"
            | "Symbol"
            | "Proxy"
            | "Reflect"
            | "Intl"
            | "process"
            | "Buffer"
            | "global"
            | "globalThis"
            | "Error"
            | "URL"
            | "URLSearchParams"
            | "Headers"
            | "Request"
            | "Response"
            | "TextEncoder"
            | "TextDecoder"
            | "AbortController"
            | "AbortSignal"
            | "FormData"
            | "Blob"
            | "File"
            | "crypto"
            | "performance"
            | "Atomics"
            | "ArrayBuffer"
            | "Uint8Array"
            | "BigInt"
    )
}

fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "setTimeout"
            | "setInterval"
            | "clearTimeout"
            | "clearInterval"
            | "requestAnimationFrame"
            | "cancelAnimationFrame"
            | "parseInt"
            | "parseFloat"
            | "isNaN"
            | "isFinite"
            | "encodeURI"
            | "decodeURI"
            | "encodeURIComponent"
            | "decodeURIComponent"
            | "fetch"
            | "atob"
            | "btoa"
            | "structuredClone"
            | "eval"
            | "alert"
            | "confirm"
            | "prompt"
            | "require"
            | "import"
            | "Number"
            | "String"
            | "Boolean"
            | "Array"
            | "Object"
            | "Symbol"
            | "BigInt"
            | "Error"
            | "TypeError"
            | "RangeError"
            | "SyntaxError"
            | "ReferenceError"
            | "setImmediate"
            | "clearImmediate"
            | "queueMicrotask"
            | "Promise"
            | "Map"
            | "Set"
            | "WeakMap"
            | "WeakSet"
            | "Date"
            | "RegExp"
            | "Proxy"
            | "URL"
            | "URLSearchParams"
            | "Headers"
            | "Request"
            | "Response"
            | "TextEncoder"
            | "TextDecoder"
            | "AbortController"
            | "FormData"
            | "Blob"
            | "File"
            | "Uint8Array"
            | "ArrayBuffer"
            | "DataView"
            | "Function"
            | "Intl"
            | "WebSocket"
            | "EventSource"
            | "Worker"
            | "Event"
            | "CustomEvent"
            | "ReadableStream"
            | "WritableStream"
            | "TransformStream"
            | "CompressionStream"
            | "DecompressionStream"
            | "Int8Array"
            | "Float32Array"
            | "Float64Array"
            | "Uint16Array"
            | "Uint32Array"
            | "Int32Array"
            | "WeakRef"
    )
}

/// The TypeScript sources an emitted-file specifier can stand for:
/// `./core.js` is written for `core.ts` or `core.tsx` under ESM resolution.
pub(crate) fn typescript_sources(path: &str) -> Vec<String> {
    const EMITTED: &[(&str, &[&str])] = &[
        (".js", &[".ts", ".tsx"]),
        (".jsx", &[".tsx"]),
        (".mjs", &[".mts"]),
        (".cjs", &[".cts"]),
    ];
    EMITTED
        .iter()
        .find_map(|(emitted, sources)| {
            let stem = path.strip_suffix(emitted)?;
            Some(sources.iter().map(|s| format!("{stem}{s}")).collect())
        })
        .unwrap_or_default()
}
