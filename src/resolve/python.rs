//! Python call resolution.
//!
//! Names resolve through the module they are written in: definitions,
//! module-level variables and imports, following re-exports. Method calls
//! resolve through the receiver's class and its bases. A call is linked only
//! when that evidence singles out one definition.

use std::collections::{HashMap, HashSet};

use crate::parse::types::{BindingKind, CallForm, FieldKind, Language, ParsedBinding, TypeExpr};

use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::pymod::{PyIndex, PyModule};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 20;

/// The type of a Python value, as far as the index can tell.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// An instance of a class defined in the repository.
    Instance(SymId),
    /// The class object itself; calling it makes an instance.
    Class(SymId),
    /// `super()` inside a method of this class.
    Super(SymId),
    /// A function object.
    Function(SymId),
    Module(PyModule),
    /// A list, set, iterator or similar holding elements of one type.
    Seq(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    Union(Vec<Ty>),
    /// What a `@contextmanager` function returns: entering it gives the
    /// value the function yields.
    Manager(Box<Ty>),
    /// A built-in or third-party type or value.
    External(String),
    Unknown,
}

#[derive(Clone, Copy)]
struct Ctx {
    file: FileIdx,
    /// Enclosing class, for `Self` and `super()`.
    class: Option<SymId>,
    /// Innermost enclosing function, for nested definitions.
    func: Option<SymId>,
}

/// What a name refers to in a module.
enum Named {
    Syms(Vec<SymId>),
    Value(Ty),
    External(String),
    None,
}

enum MethodLookup {
    Found(SymId),
    /// Not defined in the repository; some base class is external.
    ExternalBase,
    Missing,
}

pub struct PythonResolver<'m> {
    m: &'m Model,
    index: PyIndex,
    /// Top-level definitions by file and name, in source order.
    top: HashMap<FileIdx, HashMap<String, Vec<SymId>>>,
    module_vars: HashMap<FileIdx, HashMap<String, TypeExpr>>,
    bindings: HashMap<FileIdx, HashMap<String, usize>>,
    globs: HashMap<FileIdx, Vec<usize>>,
    /// Fields by class; the flag says the type was declared, not inferred.
    class_fields: HashMap<SymId, HashMap<String, (TypeExpr, bool)>>,
    /// Definitions written directly inside a class or function, by name.
    members: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    bases: HashMap<SymId, Vec<TypeExpr>>,
}

impl<'m> PythonResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let python_files: Vec<FileIdx> = (0..model.files.len())
            .filter(|&f| model.files[f].language == Some(Language::Python))
            .collect();
        let index = PyIndex::new(python_files.iter().map(|&f| model.files[f].path.as_str()));
        let mut resolver = Self {
            m: model,
            index,
            top: HashMap::new(),
            module_vars: HashMap::new(),
            bindings: HashMap::new(),
            globs: HashMap::new(),
            class_fields: HashMap::new(),
            members: HashMap::new(),
            bases: HashMap::new(),
        };
        for &file in &python_files {
            let info = &model.files[file];
            for &sym in &info.symbols {
                let s = &model.symbols[sym];
                if s.kind == Kind::Module {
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
            for (i, binding) in info.bindings.iter().enumerate() {
                if binding.kind == BindingKind::Glob {
                    resolver.globs.entry(file).or_default().push(i);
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
                    Some(&class) => {
                        resolver
                            .class_fields
                            .entry(class)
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
                if let Some(&class) = heritage.child_index.and_then(|i| info.symbols.get(i)) {
                    resolver
                        .bases
                        .entry(class)
                        .or_default()
                        .push(heritage.parent.clone());
                }
            }
        }
        resolver
    }

    fn path(&self, file: FileIdx) -> &str {
        &self.m.files[file].path
    }

    fn file_of(&self, module: &PyModule) -> Option<FileIdx> {
        match module {
            PyModule::File(path) => self.m.file_by_path.get(path).copied(),
            PyModule::Dir(_) => None,
        }
    }

    fn class_of(&self, sym: SymId) -> Option<SymId> {
        self.m.symbols[sym]
            .parent
            .filter(|&p| self.m.symbols[p].kind == Kind::Class)
    }

    fn ctx_for_symbol(&self, sym: SymId) -> Ctx {
        let s = &self.m.symbols[sym];
        let func = s.kind.is_callable().then_some(sym);
        let class = if s.kind == Kind::Class {
            Some(sym)
        } else {
            self.enclosing_class(sym)
        };
        Ctx {
            file: s.file,
            class,
            func,
        }
    }

    /// The class whose method (or nested function of a method) this is.
    fn enclosing_class(&self, sym: SymId) -> Option<SymId> {
        let mut current = Some(sym);
        let mut guard = 0;
        while let Some(id) = current {
            if let Some(class) = self.class_of(id) {
                return Some(class);
            }
            current = self.m.symbols[id].parent;
            guard += 1;
            if guard > 32 {
                break;
            }
        }
        None
    }

    // ------------------------------------------------------------------
    // Names
    // ------------------------------------------------------------------

    /// When one scope defines a name several times, later definitions
    /// rebind it: `@overload` stubs end with the implementation.
    fn last_definition(&self, syms: &[SymId]) -> Vec<SymId> {
        match syms {
            [] => Vec::new(),
            [only] => vec![*only],
            many => {
                let callable_only = many.iter().all(|&s| self.m.symbols[s].kind.is_callable());
                let stubs = many[..many.len() - 1].iter().all(|&s| self.is_stub(s));
                if callable_only && stubs {
                    vec![many[many.len() - 1]]
                } else {
                    many.to_vec()
                }
            }
        }
    }

    fn is_stub(&self, sym: SymId) -> bool {
        self.m.symbols[sym]
            .decorators
            .iter()
            .any(|d| d == "overload" || d.ends_with(".overload"))
    }

    /// A name used inside a module, looked up the way Python does: enclosing
    /// function definitions, module definitions, module variables, imports.
    fn lookup(&self, ctx: Ctx, name: &str, depth: u32) -> Named {
        let mut current = ctx.func;
        let mut guard = 0;
        while let Some(f) = current {
            if self.m.symbols[f].kind.is_callable() {
                if let Some(nested) = self.members.get(&f).and_then(|m| m.get(name)) {
                    return Named::Syms(self.last_definition(nested));
                }
            }
            current = self.m.symbols[f].parent;
            guard += 1;
            if guard > 32 {
                break;
            }
        }
        self.module_attr_file(ctx.file, name, depth, &mut HashSet::new())
    }

    /// An attribute of a module: what `module.name` or
    /// `from module import name` refers to.
    fn module_attr_file(
        &self,
        file: FileIdx,
        name: &str,
        depth: u32,
        visited: &mut HashSet<(FileIdx, String)>,
    ) -> Named {
        if depth > MAX_DEPTH || !visited.insert((file, name.to_string())) {
            return Named::None;
        }
        if let Some(syms) = self.top.get(&file).and_then(|t| t.get(name)) {
            return Named::Syms(self.last_definition(syms));
        }
        if let Some(var) = self.module_vars.get(&file).and_then(|v| v.get(name)) {
            let ctx = Ctx {
                file,
                class: None,
                func: None,
            };
            return Named::Value(self.eval(var, ctx, depth + 1));
        }
        if let Some(&index) = self.bindings.get(&file).and_then(|b| b.get(name)) {
            let binding = &self.m.files[file].bindings[index];
            return self.resolve_binding(file, binding, depth + 1, visited);
        }
        for &index in self.globs.get(&file).map(Vec::as_slice).unwrap_or_default() {
            let binding = &self.m.files[file].bindings[index];
            match self.index.resolve(self.path(file), &binding.target) {
                Some(module) => {
                    if let Some(target) = self.file_of(&module) {
                        match self.module_attr_file(target, name, depth + 1, visited) {
                            Named::None => {}
                            found => return found,
                        }
                    }
                }
                None => {
                    return Named::External(format!("a name from `{}`", binding.target.join(".")))
                }
            }
        }
        Named::None
    }

    fn module_attr(&self, module: &PyModule, name: &str, depth: u32) -> Named {
        if let Some(file) = self.file_of(module) {
            match self.module_attr_file(file, name, depth, &mut HashSet::new()) {
                Named::None => {}
                found => return found,
            }
        }
        match self.index.submodule(module, name) {
            Some(sub) => Named::Value(Ty::Module(sub)),
            None => Named::None,
        }
    }

    fn resolve_binding(
        &self,
        file: FileIdx,
        binding: &ParsedBinding,
        depth: u32,
        visited: &mut HashSet<(FileIdx, String)>,
    ) -> Named {
        let importer = self.path(file);
        match binding.kind {
            BindingKind::Module => match self.index.resolve(importer, &binding.target) {
                Some(module) => Named::Value(Ty::Module(module)),
                None => Named::External(binding.target.join(".")),
            },
            BindingKind::Item => {
                let Some((name, module_path)) = binding.target.split_last() else {
                    return Named::None;
                };
                let Some(module) = self.index.resolve(importer, module_path) else {
                    return Named::External(binding.target.join("."));
                };
                if let Some(target) = self.file_of(&module) {
                    match self.module_attr_file(target, name, depth + 1, visited) {
                        Named::None => {}
                        found => return found,
                    }
                }
                match self.index.submodule(&module, name) {
                    Some(sub) => Named::Value(Ty::Module(sub)),
                    None => Named::None,
                }
            }
            _ => Named::None,
        }
    }

    /// What a `from module import name` inside a function body refers to.
    fn local_import(&self, file: FileIdx, target: &[String], depth: u32) -> Named {
        let binding = ParsedBinding {
            module: Vec::new(),
            name: String::new(),
            target: target.to_vec(),
            kind: BindingKind::Item,
            is_public: false,
        };
        self.resolve_binding(file, &binding, depth + 1, &mut HashSet::new())
    }

    fn value_of(&self, named: Named, ctx: Ctx, depth: u32) -> Ty {
        match named {
            Named::Syms(syms) => match syms.last() {
                Some(&sym) => match self.m.symbols[sym].kind {
                    Kind::Class => Ty::Class(sym),
                    Kind::Function | Kind::Method => Ty::Function(sym),
                    _ => Ty::Unknown,
                },
                None => Ty::Unknown,
            },
            Named::Value(ty) => ty,
            Named::External(name) => Ty::External(name),
            Named::None => {
                let _ = (ctx, depth);
                Ty::Unknown
            }
        }
    }

    // ------------------------------------------------------------------
    // Types
    // ------------------------------------------------------------------

    /// The type an annotation names.
    fn annotation(&self, path: &[String], args: &[TypeExpr], ctx: Ctx, depth: u32) -> Ty {
        let Some((first, rest)) = path.split_first() else {
            return Ty::Unknown;
        };
        if path.len() == 1 && first == "Self" {
            return ctx.class.map(Ty::Instance).unwrap_or(Ty::Unknown);
        }
        if path.len() == 1 && first == "#super" {
            return ctx.class.map(Ty::Super).unwrap_or(Ty::Unknown);
        }
        // A name imported inside a function body.
        if first.starts_with('#') {
            return match self.eval(
                &TypeExpr::Item {
                    path: path.to_vec(),
                },
                ctx,
                depth + 1,
            ) {
                Ty::Class(class) => Ty::Instance(class),
                other => other,
            };
        }
        // A class defined or imported here.
        let mut value = self.value_of(self.lookup(ctx, first, depth), ctx, depth);
        for segment in rest {
            value = self.attribute(&value, segment, depth + 1);
        }
        match value {
            Ty::Class(class) => return Ty::Instance(class),
            Ty::External(_) | Ty::Unknown => {}
            other => return other,
        }
        let arg = |i: usize| {
            args.get(i)
                .map(|a| self.eval(a, ctx, depth + 1))
                .unwrap_or(Ty::Unknown)
        };
        let last = path.last().map(String::as_str).unwrap_or_default();
        match last {
            "Optional" | "Final" | "ClassVar" | "Annotated" | "Awaitable" | "Required"
            | "NotRequired" => arg(0),
            "Coroutine" | "Generator" | "AsyncGenerator" if args.len() >= 3 => arg(2),
            "Union" => Ty::Union(args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect()),
            "list" | "List" | "Sequence" | "Iterable" | "Iterator" | "Collection" | "Set"
            | "FrozenSet" | "set" | "frozenset" | "deque" | "Deque" | "MutableSequence"
            | "AbstractSet" | "MutableSet" | "AsyncIterator" | "AsyncIterable" | "Generator"
            | "Reversible" => Ty::Seq(Box::new(arg(0))),
            "tuple" | "Tuple" => {
                if args.len() == 1 {
                    Ty::Seq(Box::new(arg(0)))
                } else {
                    Ty::Tuple(args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect())
                }
            }
            "dict" | "Dict" | "Mapping" | "MutableMapping" | "defaultdict" | "DefaultDict"
            | "OrderedDict" | "ChainMap" => Ty::Map(Box::new(arg(0)), Box::new(arg(1))),
            "type" | "Type" => match arg(0) {
                Ty::Instance(class) => Ty::Class(class),
                _ => Ty::Unknown,
            },
            // Anything at all: nothing is known about the value.
            "Any" | "object" => Ty::Unknown,
            _ => match value {
                Ty::External(name) => Ty::External(name),
                _ if is_builtin_type(last) => Ty::External(last.to_string()),
                _ => Ty::Unknown,
            },
        }
    }

    fn eval(&self, expr: &TypeExpr, ctx: Ctx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Unknown | TypeExpr::Bound(_) | TypeExpr::Deref(_) => Ty::Unknown,
            TypeExpr::Named { path, args } => self.annotation(path, args, ctx, depth),
            TypeExpr::Item { path } => {
                let Some((first, rest)) = path.split_first() else {
                    return Ty::Unknown;
                };
                // Names bound by an import inside a function body.
                let mut value = match first.as_str() {
                    "#module" => {
                        return match self.index.resolve(self.path(ctx.file), rest) {
                            Some(module) => Ty::Module(module),
                            None => Ty::External(rest.join(".")),
                        };
                    }
                    "#from" => {
                        let named = self.local_import(ctx.file, rest, depth);
                        return self.value_of(named, ctx, depth);
                    }
                    name => self.value_of(self.lookup(ctx, name, depth), ctx, depth),
                };
                if value == Ty::Unknown && path.len() == 1 && is_builtin_type(first) {
                    return Ty::External(first.clone());
                }
                for segment in rest {
                    value = self.attribute(&value, segment, depth + 1);
                }
                value
            }
            TypeExpr::Call {
                form,
                name,
                receiver,
                ..
            } => match (form, receiver) {
                (CallForm::Method, Some(receiver)) => {
                    let receiver = self.eval(receiver, ctx, depth + 1);
                    self.method_result(&receiver, name, depth + 1)
                }
                (_, Some(held)) => {
                    let held = self.eval(held, ctx, depth + 1);
                    self.call_result(&held, depth + 1)
                }
                (_, None) => {
                    let callee = self.value_of(self.lookup(ctx, name, depth), ctx, depth);
                    self.call_result(&callee, depth + 1)
                }
            },
            TypeExpr::Field { base, name } => {
                let base = self.eval(base, ctx, depth + 1);
                self.attribute(&base, name, depth + 1)
            }
            TypeExpr::Inner(inner) => match self.eval(inner, ctx, depth + 1) {
                Ty::Seq(element) => *element,
                // Iterating a mapping yields its keys.
                Ty::Map(key, _) => *key,
                Ty::Tuple(items) => Ty::Union(items),
                _ => Ty::Unknown,
            },
            TypeExpr::TupleElem { base, index } => match self.eval(base, ctx, depth + 1) {
                Ty::Tuple(items) => items.get(*index).cloned().unwrap_or(Ty::Unknown),
                Ty::Seq(element) => *element,
                _ => Ty::Unknown,
            },
            TypeExpr::Tuple(items) => {
                Ty::Tuple(items.iter().map(|i| self.eval(i, ctx, depth + 1)).collect())
            }
            TypeExpr::Union(items) => {
                let mut members: Vec<Ty> = Vec::new();
                for item in items {
                    match self.eval(item, ctx, depth + 1) {
                        Ty::Union(inner) => {
                            for ty in inner {
                                if !members.contains(&ty) {
                                    members.push(ty);
                                }
                            }
                        }
                        ty => {
                            if !members.contains(&ty) {
                                members.push(ty);
                            }
                        }
                    }
                }
                simplify_union(members)
            }
        }
    }

    /// What calling a value gives.
    fn call_result(&self, callee: &Ty, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match callee {
            Ty::Class(class) => Ty::Instance(*class),
            Ty::Function(function) => self.return_type(*function, None, depth + 1),
            Ty::Instance(class) => match self.find_method(*class, "__call__", false, depth) {
                MethodLookup::Found(method) => self.return_type(method, Some(*class), depth + 1),
                _ => Ty::Unknown,
            },
            Ty::Union(members) => simplify_union(
                members
                    .iter()
                    .map(|m| self.call_result(m, depth + 1))
                    .collect(),
            ),
            _ => Ty::Unknown,
        }
    }

    /// Declared (or returned) type of a function. `receiver` is the class
    /// the method was called on, so `Self` means that class.
    fn return_type(&self, function: SymId, receiver: Option<SymId>, depth: u32) -> Ty {
        let Some(declared) = &self.m.symbols[function].facts.declared_type else {
            return Ty::Unknown;
        };
        let mut ctx = self.ctx_for_symbol(function);
        if receiver.is_some() {
            ctx.class = receiver;
        }
        if self.is_context_manager(function) {
            // Annotated `Iterator[T]` or `Generator[T, …]`; entering gives `T`.
            let yielded = match declared {
                TypeExpr::Named { args, .. } => args
                    .first()
                    .map(|a| self.eval(a, ctx, depth + 1))
                    .unwrap_or(Ty::Unknown),
                _ => Ty::Unknown,
            };
            return Ty::Manager(Box::new(yielded));
        }
        self.eval(declared, ctx, depth + 1)
    }

    fn is_context_manager(&self, function: SymId) -> bool {
        self.m.symbols[function]
            .decorators
            .iter()
            .any(|d| d.ends_with("contextmanager"))
    }

    /// The value of `base.name`.
    fn attribute(&self, base: &Ty, name: &str, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match base {
            Ty::Module(module) => {
                let ctx = Ctx {
                    file: self.file_of(module).unwrap_or(0),
                    class: None,
                    func: None,
                };
                self.value_of(self.module_attr(module, name, depth), ctx, depth)
            }
            Ty::Instance(class) | Ty::Class(class) => {
                // A field declared by the class or one of its bases.
                let mut seen = HashSet::new();
                if let Some((owner, field)) = self.find_field(*class, name, &mut seen, 0) {
                    let ctx = Ctx {
                        file: self.m.symbols[owner].file,
                        class: Some(*class),
                        func: None,
                    };
                    return self.eval(&field, ctx, depth + 1);
                }
                match self.find_method(*class, name, false, depth) {
                    MethodLookup::Found(method) => {
                        // A property reads as its return value; anything
                        // else is the bound method.
                        if self.is_property(method) {
                            self.return_type(method, Some(*class), depth + 1)
                        } else {
                            Ty::Function(method)
                        }
                    }
                    _ => Ty::Unknown,
                }
            }
            Ty::Union(members) => simplify_union(
                members
                    .iter()
                    .map(|m| self.attribute(m, name, depth + 1))
                    .collect(),
            ),
            _ => Ty::Unknown,
        }
    }

    fn has_field(&self, class: SymId, name: &str) -> bool {
        self.find_field(class, name, &mut HashSet::new(), 0)
            .is_some()
    }

    fn is_property(&self, method: SymId) -> bool {
        self.m.symbols[method]
            .decorators
            .iter()
            .any(|d| d == "property" || d.ends_with("cached_property") || d.ends_with(".getter"))
    }

    /// A field of the class or its bases. A declared type anywhere in the
    /// hierarchy outranks a type inferred from an assignment.
    fn find_field(
        &self,
        class: SymId,
        name: &str,
        _seen: &mut HashSet<SymId>,
        _depth: u32,
    ) -> Option<(SymId, TypeExpr)> {
        let mut order = Vec::new();
        self.linearise(class, &mut order, &mut HashSet::new(), 0);
        let mut inferred = None;
        for owner in order {
            if let Some((ty, declared)) = self.class_fields.get(&owner).and_then(|f| f.get(name)) {
                if *declared {
                    return Some((owner, ty.clone()));
                }
                inferred.get_or_insert((owner, ty.clone()));
            }
        }
        inferred
    }

    /// Repository classes a class inherits from, in declaration order.
    fn base_classes(&self, class: SymId) -> Vec<SymId> {
        // Bases are named where the class statement is written, which may
        // be inside a function.
        let ctx = Ctx {
            file: self.m.symbols[class].file,
            class: self.class_of(class),
            func: self.m.symbols[class]
                .parent
                .filter(|&p| self.m.symbols[p].kind.is_callable()),
        };
        self.bases
            .get(&class)
            .map(|bases| {
                bases
                    .iter()
                    .filter_map(|base| match self.eval(base, ctx, 1) {
                        Ty::Instance(b) | Ty::Class(b) if b != class => Some(b),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn has_external_base(&self, class: SymId, seen: &mut HashSet<SymId>) -> bool {
        if !seen.insert(class) {
            return false;
        }
        let declared = self.bases.get(&class).map(Vec::len).unwrap_or(0);
        let resolved = self.base_classes(class);
        if resolved.len() < declared {
            return true;
        }
        resolved
            .into_iter()
            .any(|b| self.has_external_base(b, seen))
    }

    /// Find a method along the class's linearised bases. `skip_own` starts
    /// after the class itself, as `super()` does.
    fn find_method(&self, class: SymId, name: &str, skip_own: bool, depth: u32) -> MethodLookup {
        let mut order = Vec::new();
        let mut seen = HashSet::new();
        self.linearise(class, &mut order, &mut seen, 0);
        for (i, &candidate) in order.iter().enumerate() {
            if skip_own && i == 0 {
                continue;
            }
            if let Some(methods) = self.members.get(&candidate).and_then(|m| m.get(name)) {
                let callables: Vec<SymId> = methods
                    .iter()
                    .copied()
                    .filter(|&s| self.m.symbols[s].kind.is_callable())
                    .collect();
                // Getter and setter of a property share a name; later
                // definitions rebind, so the last one is what the name holds.
                if let Some(&last) = callables.last() {
                    let getter = callables
                        .iter()
                        .copied()
                        .find(|&s| self.is_property(s))
                        .unwrap_or(last);
                    return MethodLookup::Found(getter);
                }
            }
        }
        let _ = depth;
        if self.has_external_base(class, &mut HashSet::new()) {
            MethodLookup::ExternalBase
        } else {
            MethodLookup::Missing
        }
    }

    /// Depth-first, left-to-right linearisation without duplicates. It
    /// matches the C3 order for the single- and simple multiple-inheritance
    /// shapes found in practice.
    fn linearise(
        &self,
        class: SymId,
        order: &mut Vec<SymId>,
        seen: &mut HashSet<SymId>,
        depth: u32,
    ) {
        if depth > 24 || !seen.insert(class) {
            return;
        }
        order.push(class);
        for base in self.base_classes(class) {
            self.linearise(base, order, seen, depth + 1);
        }
    }

    /// Result type of `receiver.name(…)`.
    fn method_result(&self, receiver: &Ty, name: &str, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match receiver {
            Ty::Module(module) => {
                let ctx = Ctx {
                    file: self.file_of(module).unwrap_or(0),
                    class: None,
                    func: None,
                };
                let callee = self.value_of(self.module_attr(module, name, depth), ctx, depth);
                self.call_result(&callee, depth + 1)
            }
            Ty::Instance(class) | Ty::Class(class) | Ty::Super(class) => {
                let skip_own = matches!(receiver, Ty::Super(_));
                match self.find_method(*class, name, skip_own, depth) {
                    MethodLookup::Found(method) => {
                        self.return_type(method, Some(*class), depth + 1)
                    }
                    _ => {
                        // A field holding something callable.
                        let held = self.attribute(receiver, name, depth + 1);
                        self.call_result(&held, depth + 1)
                    }
                }
            }
            Ty::Manager(entered) => match name {
                "__enter__" | "__aenter__" => (**entered).clone(),
                _ => Ty::Unknown,
            },
            Ty::Seq(element) => match name {
                "__getitem__" | "pop" | "__next__" | "popleft" => (**element).clone(),
                "copy" | "__iter__" | "__reversed__" => receiver.clone(),
                _ => Ty::Unknown,
            },
            Ty::Map(key, value) => match name {
                "__getitem__" | "get" | "pop" | "setdefault" => (**value).clone(),
                "values" => Ty::Seq(value.clone()),
                "keys" => Ty::Seq(key.clone()),
                "items" => Ty::Seq(Box::new(Ty::Tuple(vec![
                    (**key).clone(),
                    (**value).clone(),
                ]))),
                "copy" => receiver.clone(),
                _ => Ty::Unknown,
            },
            Ty::Tuple(items) => match name {
                "__getitem__" => Ty::Union(items.clone()),
                _ => Ty::Unknown,
            },
            Ty::Union(members) => simplify_union(
                members
                    .iter()
                    .map(|m| self.method_result(m, name, depth + 1))
                    .collect(),
            ),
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
        };
        if let Some(caller) = call.caller {
            let s = &self.m.symbols[caller];
            match s.kind {
                Kind::Class => ctx.class = Some(caller),
                Kind::Function | Kind::Method => {
                    ctx.func = Some(caller);
                    ctx.class = self.enclosing_class(caller);
                }
                _ => {}
            }
        }
        ctx
    }

    /// Link a call that names a class or function.
    fn link_named(&self, syms: Vec<SymId>, call: &CallRow, name: &str, how: &str) -> Decision {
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
            [target] => {
                let label = if self.m.symbols[*target].file == call.file {
                    Label::SameFile
                } else {
                    Label::Import
                };
                Decision::linked(*target, label, format!("{how} `{name}`"))
            }
            many => Decision::ambiguous(
                many.to_vec(),
                format!("`{name}` is defined more than once in the same scope"),
            ),
        }
    }

    /// A call through a variable or attribute. The call names the variable,
    /// not a definition, so it is not linked; the evidence says what the
    /// variable holds when that is known.
    fn held_value(&self, held: &Ty, name: &str) -> Decision {
        let describe = |ty: &Ty| match ty {
            Ty::Class(class) => Some(format!("the class `{}`", self.m.symbols[*class].name)),
            Ty::Function(function) => {
                Some(format!("the function `{}`", self.m.symbols[*function].name))
            }
            Ty::Instance(class) => {
                Some(format!("an instance of `{}`", self.m.symbols[*class].name))
            }
            _ => None,
        };
        let mut candidates = Vec::new();
        let what = match held {
            Ty::External(what) => {
                return Decision::unlinked(
                    Label::External,
                    format!("`{what}` is defined outside the repository"),
                )
            }
            Ty::Class(sym) | Ty::Function(sym) => {
                candidates.push(*sym);
                describe(held)
            }
            other => describe(other),
        };
        let evidence = match what {
            Some(what) => format!("`{name}` is a variable holding {what}"),
            None => format!("`{name}` is a variable; what it holds is not known"),
        };
        let mut decision = Decision::unlinked(Label::Local, evidence);
        decision.candidates = candidates;
        decision
    }

    fn method_decision(&self, receiver: &Ty, name: &str, depth: u32) -> Decision {
        match receiver {
            Ty::Module(module) => {
                let described = match module {
                    PyModule::File(path) | PyModule::Dir(path) => path.clone(),
                };
                match self.module_attr(module, name, depth) {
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
                                format!("`{name}` of module `{described}`"),
                            ),
                            [] => Decision::unlinked(
                                Label::Unknown,
                                format!("`{name}` of `{described}` is not a function or class"),
                            ),
                            many => Decision::ambiguous(
                                many.to_vec(),
                                format!("`{described}` defines `{name}` more than once"),
                            ),
                        }
                    }
                    Named::Value(held) => self.held_value(&held, name),
                    Named::External(what) => Decision::unlinked(
                        Label::External,
                        format!("`{what}` is defined outside the repository"),
                    ),
                    Named::None => Decision::unlinked(
                        Label::Unknown,
                        format!("module `{described}` does not define `{name}`"),
                    ),
                }
            }
            Ty::Instance(class) | Ty::Class(class) | Ty::Super(class) => {
                let class_name = &self.m.symbols[*class].name;
                let skip_own = matches!(receiver, Ty::Super(_));
                match self.find_method(*class, name, skip_own, depth) {
                    MethodLookup::Found(method) => {
                        let owner = self
                            .class_of(method)
                            .map(|c| self.m.symbols[c].name.clone())
                            .unwrap_or_default();
                        let how = if owner == *class_name {
                            format!("method `{name}` of `{class_name}`")
                        } else {
                            format!("method `{name}` of `{class_name}`, inherited from `{owner}`")
                        };
                        Decision::linked(method, Label::ReceiverType, how)
                    }
                    MethodLookup::ExternalBase => {
                        // An attribute holding a value is not a method.
                        let held = self.attribute(receiver, name, depth + 1);
                        if held != Ty::Unknown {
                            return self.held_value(&held, name);
                        }
                        Decision::unlinked(
                            Label::External,
                            format!("`{class_name}` inherits `{name}` from a class outside the repository"),
                        )
                    }
                    MethodLookup::Missing => {
                        let held = self.attribute(receiver, name, depth + 1);
                        if held != Ty::Unknown || self.has_field(*class, name) {
                            return self.held_value(&held, name);
                        }
                        Decision::unlinked(
                            Label::Unknown,
                            format!("`{class_name}` and its bases define no `{name}`"),
                        )
                    }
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
            Ty::Seq(_) | Ty::Map(_, _) | Ty::Tuple(_) => {
                Decision::unlinked(Label::Builtin, format!("`{name}` of a built-in container"))
            }
            Ty::Manager(_) => Decision::unlinked(
                Label::External,
                format!("`{name}` of a `contextlib` context manager"),
            ),
            Ty::External(what) => Decision::unlinked(
                Label::External,
                format!("`{what}` is defined outside the repository"),
            ),
            Ty::Function(_) => {
                Decision::unlinked(Label::Unknown, format!("`{name}` of a function object"))
            }
            Ty::Unknown => Decision::unlinked(Label::Unknown, "the receiver's type is not known"),
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let ctx = self.ctx_for_call(call);
        match call.form {
            CallForm::Method => {
                let name = call
                    .callee_name
                    .rsplit('.')
                    .next()
                    .unwrap_or(&call.callee_name);
                let receiver = call
                    .receiver_type
                    .as_ref()
                    .map(|r| self.eval(r, ctx, 0))
                    .unwrap_or(Ty::Unknown);
                let mut decision = self.method_decision(&receiver, name, 0);
                if decision.label == Label::Unknown && decision.candidates.is_empty() {
                    decision.candidates = self.same_named_methods(name);
                }
                decision
            }
            _ => {
                let name = call.callee_name.as_str();
                if let Some(held) = &call.receiver_type {
                    // A name imported inside the function is still a
                    // definition's name.
                    if let TypeExpr::Item { path } = held {
                        if path.first().map(String::as_str) == Some("#from") {
                            return match self.local_import(ctx.file, &path[1..], 0) {
                                Named::Syms(syms) => {
                                    self.link_named(syms, call, name, "definition of")
                                }
                                Named::Value(held) => self.held_value(&held, name),
                                Named::External(what) => Decision::unlinked(
                                    Label::External,
                                    format!("`{what}` is imported from outside the repository"),
                                ),
                                Named::None => Decision::unlinked(
                                    Label::Unknown,
                                    format!("the import of `{name}` does not resolve"),
                                ),
                            };
                        }
                    }
                    // A call through a local name.
                    let held = self.eval(held, ctx, 0);
                    return self.held_value(&held, name);
                }
                match self.lookup(ctx, name, 0) {
                    Named::Syms(syms) => self.link_named(syms, call, name, "definition of"),
                    Named::Value(held) => self.held_value(&held, name),
                    Named::External(what) => Decision::unlinked(
                        Label::External,
                        format!("`{what}` is imported from outside the repository"),
                    ),
                    Named::None => {
                        if is_builtin_name(name) || is_builtin_type(name) {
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
                            && self.m.language_of(s) == Some(Language::Python)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(20);
        out
    }
}

/// Several possible receiver types: link only when all agree.
fn merge_decisions(decisions: Vec<Decision>, name: &str) -> Decision {
    let mut targets: Vec<SymId> = Vec::new();
    let mut unlinked: Option<Decision> = None;
    let mut first_linked: Option<Decision> = None;
    for decision in decisions {
        match decision.target {
            Some(target) => {
                if !targets.contains(&target) {
                    targets.push(target);
                }
                first_linked.get_or_insert(decision);
            }
            None => {
                for candidate in &decision.candidates {
                    if decision.label == Label::Ambiguous && !targets.contains(candidate) {
                        targets.push(*candidate);
                    }
                }
                unlinked.get_or_insert(decision);
            }
        }
    }
    match (targets.len(), first_linked, unlinked) {
        (1, Some(linked), None) => linked,
        (0, _, Some(unlinked)) => unlinked,
        (0, _, None) => Decision::unlinked(Label::Unknown, "the receiver's type is not known"),
        _ => Decision::ambiguous(
            targets,
            format!("`{name}`: the value may be one of several types"),
        ),
    }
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

fn is_builtin_type(name: &str) -> bool {
    matches!(
        name,
        "str"
            | "int"
            | "float"
            | "bool"
            | "bytes"
            | "bytearray"
            | "object"
            | "complex"
            | "list"
            | "dict"
            | "set"
            | "frozenset"
            | "tuple"
            | "type"
            | "range"
            | "slice"
            | "memoryview"
            | "Exception"
            | "BaseException"
            | "ValueError"
            | "TypeError"
            | "KeyError"
            | "IndexError"
            | "RuntimeError"
            | "AttributeError"
            | "NotImplementedError"
            | "StopIteration"
            | "OSError"
            | "IOError"
            | "AssertionError"
            | "ImportError"
            | "LookupError"
            | "FileNotFoundError"
            | "PermissionError"
            | "ZeroDivisionError"
            | "NameError"
            | "TimeoutError"
            | "UnicodeDecodeError"
            | "UnicodeEncodeError"
            | "DeprecationWarning"
            | "UserWarning"
            | "Warning"
            | "SystemExit"
            | "KeyboardInterrupt"
            | "ArithmeticError"
            | "OverflowError"
            | "RecursionError"
            | "EOFError"
            | "ConnectionError"
            | "ModuleNotFoundError"
            | "UnicodeError"
            | "BufferError"
            | "GeneratorExit"
            | "StopAsyncIteration"
            | "Any"
            | "None"
    )
}

fn is_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "print"
            | "len"
            | "isinstance"
            | "issubclass"
            | "hasattr"
            | "getattr"
            | "setattr"
            | "delattr"
            | "super"
            | "open"
            | "iter"
            | "next"
            | "enumerate"
            | "zip"
            | "map"
            | "filter"
            | "sorted"
            | "reversed"
            | "min"
            | "max"
            | "sum"
            | "any"
            | "all"
            | "abs"
            | "round"
            | "repr"
            | "id"
            | "hash"
            | "callable"
            | "vars"
            | "dir"
            | "format"
            | "property"
            | "staticmethod"
            | "classmethod"
            | "input"
            | "ord"
            | "chr"
            | "divmod"
            | "pow"
            | "hex"
            | "oct"
            | "bin"
            | "globals"
            | "locals"
            | "exec"
            | "eval"
            | "compile"
            | "__import__"
            | "breakpoint"
            | "ascii"
            | "aiter"
            | "anext"
            | "cast"
    )
}
