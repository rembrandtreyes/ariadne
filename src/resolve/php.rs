//! PHP call resolution.
//!
//! The parser has already resolved every class name the way PHP's compiler
//! does, against the namespace and the `use` imports of the file. What is
//! left is to find the method: on a class, its own methods first, then
//! those of the traits it uses, then its parent's, then those its
//! interfaces declare; class, method and function names compare without
//! regard to case, as PHP compares them. A receiver's class comes from
//! `$this`, `new`, a declared parameter or property type (or its `@var`),
//! a variable all of whose assignments agree, or a declared (or
//! `@return`) return type.
//!
//! An unqualified function call inside a namespace runs the namespace's
//! function of that name if one has been declared by then, and the global
//! one otherwise. Where the repository defines the namespaced function and
//! a global function of that name exists too (in the repository, or in
//! PHP and its extensions), which one runs depends on what has been
//! loaded, and the call is `ambiguous`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::parse::types::{CallForm, HeritageKind, Language, TypeExpr};

use super::model::{CallRow, Kind, Model, SymId};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 12;

/// PHP's own functions and those of its extensions, one per line.
const PHP_FUNCTIONS: &str = include_str!("php_functions.txt");

fn php_functions() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| {
        PHP_FUNCTIONS
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// An instance of a class, interface, trait or enum of the repository
    /// (lowercased full name).
    Instance(String),
    /// A class named in the call (`X::`, `self::`, `parent::`).
    Class(String),
    /// A class the repository does not define.
    External(String),
    Union(Vec<Ty>),
    /// A value of all of these types (`A&B`).
    All(Vec<Ty>),
    Unknown,
}

enum Found {
    Defs(Vec<SymId>),
    /// An ancestor outside the repository may define it.
    Open,
    Missing,
}

pub struct PhpResolver<'m> {
    m: &'m Model,
    /// Class-like symbols by lowercased full name.
    classes: HashMap<String, Vec<SymId>>,
    /// Methods by lowercased class name and lowercased method name.
    methods: HashMap<String, HashMap<String, Vec<SymId>>>,
    /// Functions by lowercased full name.
    functions: HashMap<String, Vec<SymId>>,
    /// Property types by lowercased class name and property name.
    fields: HashMap<String, HashMap<String, TypeExpr>>,
    extends: HashMap<String, Vec<String>>,
    implements: HashMap<String, Vec<String>>,
    traits: HashMap<String, Vec<String>>,
    /// Lowercased names of methods and functions the repository defines.
    method_names: HashSet<String>,
    function_names: HashSet<String>,
}

fn lower(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn short_name(full: &str) -> &str {
    full.rsplit('\\').next().unwrap_or(full)
}

impl<'m> PhpResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            classes: HashMap::new(),
            methods: HashMap::new(),
            functions: HashMap::new(),
            fields: HashMap::new(),
            extends: HashMap::new(),
            implements: HashMap::new(),
            traits: HashMap::new(),
            method_names: HashSet::new(),
            function_names: HashSet::new(),
        };
        for (sym, s) in model.symbols.iter().enumerate() {
            if model.language_of(sym) != Some(Language::Php) {
                continue;
            }
            match s.kind {
                Kind::Class | Kind::Interface | Kind::Trait | Kind::Enum => {
                    resolver
                        .classes
                        .entry(lower(&s.qualified_name))
                        .or_default()
                        .push(sym);
                }
                Kind::Method => {
                    resolver.method_names.insert(lower(&s.name));
                    if let Some(class) = s.parent {
                        resolver
                            .methods
                            .entry(lower(&model.symbols[class].qualified_name))
                            .or_default()
                            .entry(lower(&s.name))
                            .or_default()
                            .push(sym);
                    }
                }
                Kind::Function => {
                    resolver.function_names.insert(lower(&s.name));
                    resolver
                        .functions
                        .entry(lower(&s.qualified_name))
                        .or_default()
                        .push(sym);
                }
                _ => {}
            }
        }
        for file in &model.files {
            if file.language != Some(Language::Php) {
                continue;
            }
            for field in &file.fields {
                let Some(&class) = field.owner_index.and_then(|i| file.symbols.get(i)) else {
                    continue;
                };
                resolver
                    .fields
                    .entry(lower(&model.symbols[class].qualified_name))
                    .or_default()
                    .entry(field.name.clone())
                    .or_insert_with(|| field.ty.clone());
            }
            for heritage in &file.heritage {
                let Some(&child) = heritage.child_index.and_then(|i| file.symbols.get(i)) else {
                    continue;
                };
                let TypeExpr::Named { path, .. } = &heritage.parent else {
                    continue;
                };
                let Some(parent) = path.first() else {
                    continue;
                };
                let child = lower(&model.symbols[child].qualified_name);
                let table = match heritage.kind {
                    HeritageKind::Extends => &mut resolver.extends,
                    HeritageKind::Implements => &mut resolver.implements,
                    HeritageKind::Mixin => &mut resolver.traits,
                    _ => continue,
                };
                let entry = table.entry(child).or_default();
                if !entry.contains(&lower(parent)) {
                    entry.push(lower(parent));
                }
            }
        }
        resolver
    }

    fn known(&self, class: &str) -> bool {
        self.classes.contains_key(class)
    }

    /// Find a method on a class: its own, its traits', its parent's, then
    /// what its interfaces declare.
    fn find(&self, class: &str, name: &str, depth: u32, seen: &mut HashSet<String>) -> Found {
        if depth > MAX_DEPTH || !seen.insert(class.to_string()) {
            return Found::Missing;
        }
        if !self.known(class) {
            return Found::Open;
        }
        if let Some(defs) = self.methods.get(class).and_then(|m| m.get(name)) {
            return Found::Defs(defs.clone());
        }
        let mut open = false;
        // Traits: a method two traits define is a conflict the class must
        // settle with `insteadof`, which is not read.
        let mut from_traits: Vec<SymId> = Vec::new();
        for t in self.traits.get(class).into_iter().flatten() {
            match self.find(t, name, depth + 1, &mut seen.clone()) {
                Found::Defs(defs) => {
                    for d in defs {
                        if !from_traits.contains(&d) {
                            from_traits.push(d);
                        }
                    }
                }
                Found::Open => open = true,
                Found::Missing => {}
            }
        }
        if !from_traits.is_empty() {
            return Found::Defs(from_traits);
        }
        if open {
            return Found::Open;
        }
        let kind = self
            .classes
            .get(class)
            .and_then(|s| s.first())
            .map(|&s| self.m.symbols[s].kind);
        if kind != Some(Kind::Interface) {
            if let Some(parent) = self.extends.get(class).and_then(|p| p.first()) {
                match self.find(parent, name, depth + 1, seen) {
                    Found::Missing => {}
                    other => return other,
                }
            }
        }
        // Declared by an interface: a call of the declaration.
        let interfaces: Vec<String> = if kind == Some(Kind::Interface) {
            self.extends.get(class).cloned().unwrap_or_default()
        } else {
            self.implements.get(class).cloned().unwrap_or_default()
        };
        let mut declared: Vec<SymId> = Vec::new();
        for interface in &interfaces {
            match self.find(interface, name, depth + 1, &mut seen.clone()) {
                Found::Defs(defs) => {
                    for d in defs {
                        if !declared.contains(&d) {
                            declared.push(d);
                        }
                    }
                }
                Found::Open => open = true,
                Found::Missing => {}
            }
        }
        if !declared.is_empty() {
            return Found::Defs(declared);
        }
        if open {
            return Found::Open;
        }
        Found::Missing
    }

    fn find_method(&self, class: &str, name: &str) -> Found {
        self.find(class, &lower(name), 0, &mut HashSet::new())
    }

    /// The declared type of a property, looked up the class hierarchy.
    fn field_type(&self, class: &str, name: &str, depth: u32) -> Option<TypeExpr> {
        if depth > MAX_DEPTH {
            return None;
        }
        if let Some(ty) = self.fields.get(class).and_then(|f| f.get(name)) {
            return Some(ty.clone());
        }
        let uppers = self
            .traits
            .get(class)
            .into_iter()
            .flatten()
            .chain(self.extends.get(class).into_iter().flatten());
        for upper in uppers {
            if let Some(ty) = self.field_type(upper, name, depth + 1) {
                return Some(ty);
            }
        }
        None
    }

    fn named(&self, path: &[String], this_class: Option<&str>) -> Ty {
        let Some(name) = path.first() else {
            return Ty::Unknown;
        };
        if name == "static" {
            return match this_class {
                Some(class) => Ty::Instance(class.to_string()),
                None => Ty::Unknown,
            };
        }
        let key = lower(name);
        if self.known(&key) {
            Ty::Instance(key)
        } else {
            Ty::External(name.clone())
        }
    }

    /// The value of a declared type, where `static` is `this_class`.
    fn declared(&self, expr: &TypeExpr, this_class: Option<&str>) -> Ty {
        match expr {
            TypeExpr::Named { path, .. } => self.named(path, this_class),
            TypeExpr::Bound(items) => {
                Ty::All(items.iter().map(|i| self.declared(i, this_class)).collect())
            }
            TypeExpr::Union(items) => {
                let mut out = Vec::new();
                for item in items {
                    match self.declared(item, this_class) {
                        Ty::Unknown => return Ty::Unknown,
                        ty => {
                            if !out.contains(&ty) {
                                out.push(ty);
                            }
                        }
                    }
                }
                match out.len() {
                    0 => Ty::Unknown,
                    1 => out.pop().unwrap_or(Ty::Unknown),
                    _ => Ty::Union(out),
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn eval(&self, expr: &TypeExpr, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Named { path, .. } => self.named(path, None),
            TypeExpr::Item { path } => match path.as_slice() {
                [parent, class] if parent == "parent" => {
                    match self.extends.get(&lower(class)).and_then(|p| p.first()) {
                        Some(p) if self.known(p) => Ty::Class(p.clone()),
                        Some(p) => Ty::External(p.clone()),
                        None => Ty::Unknown,
                    }
                }
                [class] => {
                    let key = lower(class);
                    if self.known(&key) {
                        Ty::Class(key)
                    } else {
                        Ty::External(class.clone())
                    }
                }
                _ => Ty::Unknown,
            },
            TypeExpr::Field { base, name } => {
                let class = match self.eval(base, depth + 1) {
                    Ty::Instance(c) | Ty::Class(c) => c,
                    Ty::All(items) => {
                        match items.into_iter().find(|i| matches!(i, Ty::Instance(_))) {
                            Some(Ty::Instance(c)) => c,
                            _ => return Ty::Unknown,
                        }
                    }
                    _ => return Ty::Unknown,
                };
                match self.field_type(&class, name, 0) {
                    Some(ty) => self.declared(&ty, Some(&class)),
                    None => Ty::Unknown,
                }
            }
            TypeExpr::Call {
                form,
                name,
                qualifier,
                receiver,
            } => match form {
                CallForm::Free => match self.function_target(name, qualifier.first()) {
                    FunctionTarget::Linked(function) => {
                        match &self.m.symbols[function].facts.declared_type {
                            Some(ty) => self.declared(ty, None),
                            None => Ty::Unknown,
                        }
                    }
                    _ => Ty::Unknown,
                },
                _ => {
                    let Some(receiver) = receiver else {
                        return Ty::Unknown;
                    };
                    let receiver = self.eval(receiver, depth + 1);
                    self.method_result(&receiver, name)
                }
            },
            TypeExpr::Union(items) => {
                let mut out = Vec::new();
                for item in items {
                    match self.eval(item, depth + 1) {
                        Ty::Unknown => return Ty::Unknown,
                        ty => {
                            if !out.contains(&ty) {
                                out.push(ty);
                            }
                        }
                    }
                }
                match out.len() {
                    0 => Ty::Unknown,
                    1 => out.pop().unwrap_or(Ty::Unknown),
                    _ => Ty::Union(out),
                }
            }
            _ => Ty::Unknown,
        }
    }

    /// What a method call returns, by the method's declared return type.
    fn method_result(&self, receiver: &Ty, name: &str) -> Ty {
        match receiver {
            Ty::Instance(class) | Ty::Class(class) => match self.find_method(class, name) {
                Found::Defs(defs) => match defs[..] {
                    [method] => match &self.m.symbols[method].facts.declared_type {
                        Some(ty) => self.declared(ty, Some(class)),
                        None => Ty::Unknown,
                    },
                    _ => Ty::Unknown,
                },
                _ => Ty::Unknown,
            },
            Ty::All(items) => {
                let decision = self.method_decision(receiver, name, Label::ReceiverType);
                match decision.target {
                    Some(method) => {
                        let owner = items.iter().find_map(|i| match i {
                            Ty::Instance(c) => Some(c.as_str()),
                            _ => None,
                        });
                        match &self.m.symbols[method].facts.declared_type {
                            Some(ty) => self.declared(ty, owner),
                            None => Ty::Unknown,
                        }
                    }
                    None => Ty::Unknown,
                }
            }
            Ty::Union(items) => {
                let mut out = Vec::new();
                for item in items {
                    match self.method_result(item, name) {
                        Ty::Unknown => return Ty::Unknown,
                        ty => {
                            if !out.contains(&ty) {
                                out.push(ty);
                            }
                        }
                    }
                }
                match out.len() {
                    1 => out.pop().unwrap_or(Ty::Unknown),
                    _ => Ty::Union(out),
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn function_target(&self, full: &str, fallback: Option<&String>) -> FunctionTarget {
        let namespaced = self.functions.get(&lower(full));
        let global = fallback.map(|f| (f, self.functions.get(&lower(f))));
        match (namespaced, global) {
            (Some(defs), Some((name, global_defs))) => {
                // Which one runs depends on what has been loaded.
                let global_exists =
                    global_defs.is_some() || php_functions().contains(lower(name).as_str());
                if global_exists {
                    let mut all = defs.clone();
                    all.extend(global_defs.into_iter().flatten());
                    FunctionTarget::Ambiguous(all)
                } else {
                    single(defs)
                }
            }
            (Some(defs), None) => single(defs),
            (None, Some((_, Some(defs)))) => single(defs),
            (None, Some((name, None))) => {
                if php_functions().contains(lower(name).as_str()) {
                    FunctionTarget::Builtin
                } else {
                    FunctionTarget::Missing
                }
            }
            (None, None) => {
                if php_functions().contains(lower(full).as_str()) {
                    FunctionTarget::Builtin
                } else {
                    FunctionTarget::Missing
                }
            }
        }
    }

    fn unlinked(&self, name: &str, is_method: bool, why: String) -> Decision {
        let defined = if is_method {
            self.method_names.contains(&lower(name))
        } else {
            self.function_names.contains(&lower(name))
        };
        if !defined {
            return Decision::unlinked(
                Label::External,
                format!("{why}; the repository defines no `{name}`"),
            );
        }
        let mut decision = Decision::unlinked(Label::Unknown, why);
        decision.candidates = self
            .m
            .by_name
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| {
                        self.m.symbols[s].kind.is_callable()
                            && self.m.language_of(s) == Some(Language::Php)
                    })
                    .take(20)
                    .collect()
            })
            .unwrap_or_default();
        decision
    }

    fn method_decision(&self, receiver: &Ty, name: &str, label: Label) -> Decision {
        match receiver {
            // A value of several types: the method one of the repository's
            // types provides; a type from outside is not read.
            Ty::All(items) => {
                let mut target: Option<SymId> = None;
                for item in items {
                    if !matches!(item, Ty::Instance(_)) {
                        continue;
                    }
                    if let Some(t) = self.method_decision(item, name, label).target {
                        if target.is_some_and(|prev| prev != t) {
                            return self.unlinked(
                                name,
                                true,
                                "the receiver's types each define the method".to_string(),
                            );
                        }
                        target = Some(t);
                    }
                }
                match target {
                    Some(t) => Decision::linked(
                        t,
                        label,
                        format!("`{name}` of one of the receiver's types"),
                    ),
                    None => self.unlinked(
                        name,
                        true,
                        "none of the receiver's types defines the method in the repository"
                            .to_string(),
                    ),
                }
            }
            Ty::Instance(class) | Ty::Class(class) => match self.find_method(class, name) {
                Found::Defs(defs) => match defs[..] {
                    [target] => Decision::linked(
                        target,
                        label,
                        format!("`{name}` of `{}`", self.display(class)),
                    ),
                    _ => Decision::ambiguous(
                        defs,
                        format!(
                            "`{name}` comes from more than one trait or interface of `{}`",
                            self.display(class)
                        ),
                    ),
                },
                Found::Open => self.unlinked(
                    name,
                    true,
                    format!(
                        "`{}` has an ancestor outside the repository, which may define `{name}`",
                        self.display(class)
                    ),
                ),
                Found::Missing => self.unlinked(
                    name,
                    true,
                    format!(
                        "`{}` has no method `{name}`; it may be magic (`__call`)",
                        self.display(class)
                    ),
                ),
            },
            Ty::External(class) => self.unlinked(
                name,
                true,
                format!("`{class}` is not defined in the repository"),
            ),
            Ty::Union(items) => {
                let mut target: Option<SymId> = None;
                for item in items {
                    let decision = self.method_decision(item, name, label);
                    match (decision.target, target) {
                        (Some(t), None) => target = Some(t),
                        (Some(t), Some(prev)) if t == prev => {}
                        _ => {
                            return self.unlinked(
                                name,
                                true,
                                "the receiver may be of several classes".to_string(),
                            );
                        }
                    }
                }
                match target {
                    Some(t) => Decision::linked(
                        t,
                        label,
                        format!("`{name}` of every class the receiver may be"),
                    ),
                    None => {
                        self.unlinked(name, true, "the receiver's class is not known".to_string())
                    }
                }
            }
            Ty::Unknown => {
                self.unlinked(name, true, "the receiver's class is not known".to_string())
            }
        }
    }

    fn display(&self, class: &str) -> String {
        self.classes
            .get(class)
            .and_then(|s| s.first())
            .map(|&s| self.m.symbols[s].qualified_name.clone())
            .unwrap_or_else(|| class.to_string())
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        match call.form {
            CallForm::Free => {
                let written = call.callee_name.trim_start_matches('\\');
                let full = call
                    .qualifier
                    .clone()
                    .unwrap_or_else(|| written.to_string());
                let fallback = (!call.module.is_empty()).then(|| written.to_string());
                match self.function_target(&full, fallback.as_ref()) {
                    FunctionTarget::Linked(target) => {
                        Decision::linked(target, Label::Scope, format!("function `{full}`"))
                    }
                    FunctionTarget::Ambiguous(defs) => Decision::ambiguous(
                        defs,
                        format!("`{full}` runs if it has been declared, and the global `{written}` otherwise"),
                    ),
                    FunctionTarget::Builtin => {
                        Decision::unlinked(Label::Builtin, format!("`{written}` is a PHP function"))
                    }
                    FunctionTarget::Missing => self.unlinked(
                        short_name(&full),
                        false,
                        format!("no function `{full}` is defined in the repository"),
                    ),
                }
            }
            CallForm::New => {
                let Some(full) = call.qualifier.as_deref() else {
                    return Decision::unlinked(Label::Unknown, "the class is not named");
                };
                match self.classes.get(&lower(full)).map(Vec::as_slice) {
                    Some([class]) => {
                        Decision::linked(*class, Label::Qualified, format!("`new {full}`"))
                    }
                    Some(classes) if !classes.is_empty() => Decision::ambiguous(
                        classes.to_vec(),
                        format!("`{full}` is defined more than once"),
                    ),
                    _ => Decision::unlinked(
                        Label::External,
                        format!("`{full}` is not defined in the repository"),
                    ),
                }
            }
            CallForm::Method | CallForm::Path => {
                let name = method_name(call);
                let receiver = match &call.receiver_type {
                    Some(expr) => self.eval(expr, 0),
                    None => Ty::Unknown,
                };
                let label = if call.form == CallForm::Path {
                    Label::Qualified
                } else {
                    Label::ReceiverType
                };
                self.method_decision(&receiver, name, label)
            }
            CallForm::Macro => Decision::unlinked(Label::Macro, "not a PHP call"),
            // The PHP parser records no values passed by name.
            CallForm::Value => Decision::unlinked(Label::Value, "a name passed as a value"),
        }
    }
}

enum FunctionTarget {
    Linked(SymId),
    Ambiguous(Vec<SymId>),
    Builtin,
    Missing,
}

fn single(defs: &[SymId]) -> FunctionTarget {
    match defs {
        [one] => FunctionTarget::Linked(*one),
        _ => FunctionTarget::Ambiguous(defs.to_vec()),
    }
}

/// The method a call names: what follows `->`, `?->` or `::`.
fn method_name(call: &CallRow) -> &str {
    let text = call.callee_name.as_str();
    let arrow = text.rfind("->").map(|i| i + 2);
    let colons = text.rfind("::").map(|i| i + 2);
    match arrow.max(colons) {
        Some(start) => &text[start..],
        None => text,
    }
}
