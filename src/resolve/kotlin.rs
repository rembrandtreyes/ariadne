//! Kotlin call resolution.
//!
//! A bare name is looked up the way the language does: functions declared
//! in the enclosing bodies, then each implicit receiver from the innermost
//! out (the receiver of a lambda, the receiver of an extension, `this` of
//! each enclosing class, companion objects), members before extensions,
//! then explicit imports, the package and star imports. A call on a value
//! goes through the value's type: its members, those it inherits, then the
//! extensions declared for it. Overloads are told apart by the number of
//! arguments, by their names and by their types where both sides can be
//! read. A call is linked only when that leaves one definition.
//!
//! `crate::parse::kotlin` documents the facts each call row carries.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::parse::kotlin::{
    CONSTRUCTOR, CONTEXT, FUNCTION, INT, LAMBDA, LOCAL_FN, NON_NULL, NULL, NULLABLE, STAR, SUPER,
    THIS, TRAILING, TYPED, UNREAD,
};
use crate::parse::types::{BindingKind, CallForm, Language, TypeExpr};

use super::kotlin_std as std_lib;
use super::kotlin_std::LambdaUse;
use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 64;
/// How many same-named definitions an unlinked call lists.
const MAX_CANDIDATES: usize = 20;

/// The type of a Kotlin value, as far as the index can tell.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// A value of a class, interface, object or enum entry of the
    /// repository, with its type arguments.
    Inst(SymId, Vec<Ty>),
    /// A class named where a value is expected: its companion, nested
    /// classes and enum entries are reached through it.
    Class(SymId),
    /// `super` inside this class.
    Super(SymId),
    /// A type from outside the repository, by qualified name when an
    /// import gives one.
    Ext(String, Vec<Ty>),
    /// A function-typed value.
    Fun(Box<FunTy>),
    /// A package named as the start of a path.
    Package(String),
    Null,
    /// An integer literal: `Int`, `Long`, `Short` or `Byte` as needed.
    IntLit,
    /// A value known to be of all of these types (after an `is` check).
    Both(Vec<Ty>),
    Nullable(Box<Ty>),
    /// A type parameter with its upper bounds.
    Param(String, Vec<Ty>),
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
struct FunTy {
    receiver: Option<Ty>,
    params: Vec<Ty>,
    result: Ty,
}

impl Ty {
    fn ext(name: &str) -> Self {
        Self::Ext(name.to_string(), Vec::new())
    }

    fn function(result: Ty) -> Self {
        Self::Fun(Box::new(FunTy {
            receiver: None,
            params: Vec::new(),
            result,
        }))
    }

    fn nullable(self) -> Self {
        match self {
            Self::Unknown | Self::Null | Self::Nullable(_) => self,
            other => Self::Nullable(Box::new(other)),
        }
    }

    /// The type without `?`.
    fn strip(&self) -> &Ty {
        match self {
            Self::Nullable(inner) => inner.strip(),
            other => other,
        }
    }

    fn is_unknown(&self) -> bool {
        matches!(self.strip(), Self::Unknown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tri {
    Yes,
    No,
    Maybe,
}

impl Tri {
    fn and(self, other: Tri) -> Tri {
        match (self, other) {
            (Tri::No, _) | (_, Tri::No) => Tri::No,
            (Tri::Yes, Tri::Yes) => Tri::Yes,
            _ => Tri::Maybe,
        }
    }
}

/// Where an expression is evaluated.
#[derive(Clone, Copy)]
struct Ctx<'c> {
    file: FileIdx,
    /// The definition it is written in.
    sym: Option<SymId>,
    /// The lambdas around it, innermost first.
    lambdas: &'c [TypeExpr],
    /// A declaration whose type parameters are in scope although the
    /// expression is written outside it (a class's list of supertypes).
    also_params: Option<SymId>,
    depth: u32,
}

impl<'c> Ctx<'c> {
    fn deeper(self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self
        }
    }
}

/// One implicit receiver of a piece of code.
#[derive(Debug, Clone)]
struct Receiver {
    ty: Ty,
    /// `this` can be written for it. False for a companion object or an
    /// enclosing object reached without an instance.
    is_this: bool,
    /// The receiver of a lambda: a name it does not provide may still be
    /// one of its members when its type cannot be read.
    of_lambda: bool,
}

/// A call as written: its name and the parts of its facts.
struct Site<'a> {
    form: CallForm,
    name: &'a str,
    receiver: &'a TypeExpr,
    args: &'a [TypeExpr],
    type_args: &'a [TypeExpr],
}

/// One argument of a call.
struct Arg<'a> {
    name: Option<&'a str>,
    spread: bool,
    trailing: bool,
    lambda: bool,
    ty: &'a TypeExpr,
}

/// One declared parameter of a candidate.
struct Param<'a> {
    name: &'a str,
    ty: &'a TypeExpr,
    has_default: bool,
    vararg: bool,
}

/// Name of the type argument of `emptyList()`: whatever is asked for.
const INFERRED: &str = "_";

/// What the resolver found for a call.
enum Outcome {
    Linked {
        target: SymId,
        label: Label,
        why: String,
    },
    Ambiguous {
        candidates: Vec<SymId>,
        why: String,
    },
    Unknown {
        candidates: Vec<SymId>,
        why: String,
    },
    External {
        why: String,
    },
    Local {
        why: String,
        result: Ty,
    },
}

/// The result of choosing among overloads.
enum Choice {
    /// The one candidate that can take the arguments, and whether it takes
    /// them for certain. When it only may, it is called if nothing else in
    /// scope can be.
    One(SymId, bool),
    Several(Vec<SymId>),
    /// No candidate accepts the arguments.
    None,
}

/// What a name refers to as a type.
enum Classifier {
    Sym(SymId),
    External(String),
    Unknown,
}

/// How a lambda passed to a call is typed.
#[derive(Debug, Clone, PartialEq)]
struct LambdaShape {
    /// `None`: the lambda has no receiver. `Some(Unknown)`: it has one, or
    /// may have one, of a type that cannot be read.
    receiver: Option<Ty>,
    params: Vec<Ty>,
}

impl LambdaShape {
    fn plain() -> Self {
        Self {
            receiver: None,
            params: Vec::new(),
        }
    }
}

pub struct KotlinResolver<'m> {
    m: &'m Model,
    /// Package of each Kotlin file, dotted.
    package: HashMap<FileIdx, String>,
    packages: HashSet<String>,
    /// Top-level declarations by package and name.
    top: HashMap<String, HashMap<String, Vec<SymId>>>,
    /// Declarations written directly inside another, by parent and name.
    members: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    /// Supertypes as written, by class.
    supers: HashMap<SymId, Vec<TypeExpr>>,
    /// Explicit imports by file: the local name and the path it names.
    imports: HashMap<FileIdx, HashMap<String, Vec<Vec<String>>>>,
    /// Star imports by file.
    stars: HashMap<FileIdx, Vec<Vec<String>>>,
    /// Extension functions and properties by name.
    extensions: HashMap<String, Vec<SymId>>,
    /// Every Kotlin function, method and class by name: is a name the
    /// repository's at all?
    callables: HashMap<String, Vec<SymId>>,
    /// Names of classes of any language in the repository.
    type_names: HashSet<String>,
    /// Names of functions and classes written in other languages.
    other_names: HashSet<String>,
    /// Names declared in Kotlin text the grammar could not read.
    unread_names: HashSet<String>,
    /// The `expect` declaration an `actual` one implements, and back: the
    /// two are one declaration written in two places.
    counterparts: HashMap<SymId, Vec<SymId>>,
    /// `actual` declarations, by the `expect` they are folded into.
    expect_of: HashMap<SymId, SymId>,
    /// `expect` classes that some platform makes an alias of another type.
    aliased: HashSet<SymId>,
    symbol_types: RefCell<HashMap<SymId, Ty>>,
    resolved_supers: RefCell<HashMap<SymId, Rc<Vec<Ty>>>>,
    linearised: RefCell<HashMap<SymId, Rc<Vec<SymId>>>>,
    in_progress: RefCell<HashSet<SymId>>,
}

/// A name without the backticks it may be written in.
fn plain(name: &str) -> &str {
    name.strip_prefix('`')
        .and_then(|n| n.strip_suffix('`'))
        .unwrap_or(name)
}

fn is_marker(expr: &TypeExpr, marker: &str) -> bool {
    matches!(expr, TypeExpr::Named { path, .. } if path.len() == 1 && path[0] == marker)
}

impl<'m> KotlinResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            package: HashMap::new(),
            packages: HashSet::new(),
            top: HashMap::new(),
            members: HashMap::new(),
            supers: HashMap::new(),
            imports: HashMap::new(),
            stars: HashMap::new(),
            extensions: HashMap::new(),
            callables: HashMap::new(),
            type_names: HashSet::new(),
            other_names: HashSet::new(),
            unread_names: HashSet::new(),
            counterparts: HashMap::new(),
            expect_of: HashMap::new(),
            aliased: HashSet::new(),
            symbol_types: RefCell::new(HashMap::new()),
            resolved_supers: RefCell::new(HashMap::new()),
            linearised: RefCell::new(HashMap::new()),
            in_progress: RefCell::new(HashSet::new()),
        };
        for sym in &model.symbols {
            if sym.kind.is_type() {
                resolver.type_names.insert(plain(&sym.name).to_string());
            }
            let kotlin = model.files[sym.file].language == Some(Language::Kotlin);
            if !kotlin && (sym.kind.is_type() || sym.kind.is_callable()) {
                resolver.other_names.insert(sym.name.clone());
            }
        }
        for (file, info) in model.files.iter().enumerate() {
            if info.language != Some(Language::Kotlin) {
                continue;
            }
            let mut package = String::new();
            for binding in &info.bindings {
                match binding.kind {
                    BindingKind::Module => package = binding.target.join("."),
                    BindingKind::Item => resolver
                        .imports
                        .entry(file)
                        .or_default()
                        .entry(plain(&binding.name).to_string())
                        .or_default()
                        .push(binding.target.clone()),
                    BindingKind::Glob => resolver
                        .stars
                        .entry(file)
                        .or_default()
                        .push(binding.target.clone()),
                    BindingKind::Child if binding.target.first().is_some_and(|t| t == UNREAD) => {
                        resolver
                            .unread_names
                            .insert(plain(&binding.name).to_string());
                    }
                    _ => {}
                }
            }
            resolver.packages.insert(package.clone());
            resolver.package.insert(file, package.clone());
            for &sym in &info.symbols {
                let s = &model.symbols[sym];
                if s.kind == Kind::Module {
                    continue;
                }
                let name = plain(&s.name).to_string();
                match s.parent {
                    None => resolver
                        .top
                        .entry(package.clone())
                        .or_default()
                        .entry(name.clone())
                        .or_default()
                        .push(sym),
                    Some(parent) => resolver
                        .members
                        .entry(parent)
                        .or_default()
                        .entry(name.clone())
                        .or_default()
                        .push(sym),
                }
                if s.facts.has_receiver {
                    resolver
                        .extensions
                        .entry(name.clone())
                        .or_default()
                        .push(sym);
                }
                if s.kind.is_callable() || s.kind.is_type() {
                    resolver.callables.entry(name).or_default().push(sym);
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
        resolver.fold_actual_declarations();
        resolver
    }

    /// An `actual` declaration is the same declaration as the `expect` it
    /// implements: names reach the `expect` one, and its members are those
    /// of both.
    fn fold_actual_declarations(&mut self) {
        let mut folded: Vec<(SymId, SymId)> = Vec::new();
        for names in self.top.values() {
            for syms in names.values() {
                let expects: Vec<SymId> = syms
                    .iter()
                    .copied()
                    .filter(|&s| self.has(s, "expect"))
                    .collect();
                if expects.is_empty() {
                    continue;
                }
                for &sym in syms {
                    if !self.has(sym, "actual") {
                        continue;
                    }
                    if let Some(&expect) = expects.iter().find(|&&e| self.same_declaration(e, sym))
                    {
                        folded.push((expect, sym));
                    }
                }
            }
        }
        // In the order of the index, not of a hash map.
        folded.sort_unstable();
        for (expect, actual) in folded {
            self.counterparts.entry(expect).or_default().push(actual);
            self.counterparts.entry(actual).or_default().push(expect);
            self.expect_of.insert(actual, expect);
            if self.m.symbols[actual].kind == Kind::TypeAlias {
                self.aliased.insert(expect);
            }
        }
        let folded = &self.expect_of;
        for names in self.top.values_mut() {
            for syms in names.values_mut() {
                syms.retain(|s| !folded.contains_key(s));
            }
        }
        for syms in self.extensions.values_mut() {
            syms.retain(|s| !folded.contains_key(s));
        }
    }

    /// Can `actual` be the implementation of `expect`? Both are top-level
    /// declarations of one name in one package.
    fn same_declaration(&self, expect: SymId, actual: SymId) -> bool {
        let (e, a) = (&self.m.symbols[expect], &self.m.symbols[actual]);
        let is_type = |kind: Kind| kind.is_type();
        if is_type(e.kind) || is_type(a.kind) {
            return is_type(e.kind) && is_type(a.kind);
        }
        if e.kind.is_callable() != a.kind.is_callable() {
            return false;
        }
        let head = |ty: &Option<TypeExpr>| ty.as_ref().and_then(type_head).map(str::to_string);
        head(&e.facts.owner) == head(&a.facts.owner)
            && e.facts.params.len() == a.facts.params.len()
            && e.facts
                .params
                .iter()
                .zip(&a.facts.params)
                .all(|(x, y)| type_head(param_type(x)) == type_head(param_type(y)))
    }

    // ------------------------------------------------------------------
    // Symbols
    // ------------------------------------------------------------------

    fn name(&self, sym: SymId) -> &str {
        plain(&self.m.symbols[sym].name)
    }

    fn has(&self, sym: SymId, decorator: &str) -> bool {
        self.m.symbols[sym]
            .decorators
            .iter()
            .any(|d| d == decorator)
    }

    /// A class, interface, object, enum, or an enum entry (which may have a
    /// body of its own).
    fn is_classlike(&self, sym: SymId) -> bool {
        let kind = self.m.symbols[sym].kind;
        matches!(kind, Kind::Class | Kind::Interface | Kind::Enum) || self.has(sym, "enum_entry")
    }

    fn is_object(&self, sym: SymId) -> bool {
        self.has(sym, "object")
    }

    fn is_function(&self, sym: SymId) -> bool {
        self.m.symbols[sym].kind.is_callable()
    }

    fn is_property(&self, sym: SymId) -> bool {
        matches!(self.m.symbols[sym].kind, Kind::Constant | Kind::Variable)
            && !self.has(sym, "enum_entry")
    }

    fn is_private(&self, sym: SymId) -> bool {
        self.has(sym, "private")
    }

    fn companion(&self, class: SymId) -> Option<SymId> {
        self.m
            .children
            .get(&class)?
            .iter()
            .copied()
            .find(|&c| self.has(c, "companion"))
    }

    fn children_named(&self, parent: SymId, name: &str) -> &[SymId] {
        self.members
            .get(&parent)
            .and_then(|m| m.get(name))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn ctx_of(&self, sym: SymId) -> Ctx<'static> {
        Ctx {
            file: self.m.symbols[sym].file,
            sym: Some(sym),
            lambdas: &[],
            also_params: None,
            depth: 0,
        }
    }

    /// How many definitions enclose code written in `sym`, itself included.
    fn nesting(&self, sym: Option<SymId>) -> usize {
        let mut count = 0;
        let mut current = sym;
        while let Some(s) = current {
            count += 1;
            current = self.m.symbols[s].parent;
            if count > 64 {
                break;
            }
        }
        count
    }

    fn ancestor(&self, sym: Option<SymId>, up: usize) -> Option<SymId> {
        let mut current = sym;
        for _ in 0..up {
            current = current.and_then(|s| self.m.symbols[s].parent);
        }
        current
    }

    fn describe(&self, sym: SymId) -> String {
        format!("`{}`", self.m.symbols[sym].qualified_name)
    }

    fn describe_type(&self, ty: &Ty) -> String {
        match ty {
            Ty::Inst(sym, _) | Ty::Class(sym) | Ty::Super(sym) => {
                format!("`{}`", self.m.symbols[*sym].name)
            }
            Ty::Ext(name, _) => format!("`{name}`"),
            Ty::Nullable(inner) => self.describe_type(inner),
            Ty::Fun(_) => "a function".to_string(),
            Ty::Package(name) => format!("package `{name}`"),
            Ty::Param(name, _) => format!("type parameter `{name}`"),
            Ty::Both(parts) => parts
                .first()
                .map(|p| self.describe_type(p))
                .unwrap_or_default(),
            Ty::Null => "`null`".to_string(),
            Ty::IntLit => "`Int`".to_string(),
            Ty::Unknown => "a value of unknown type".to_string(),
        }
    }

    // ------------------------------------------------------------------
    // Type names
    // ------------------------------------------------------------------

    /// Bounds of a type parameter in scope, by name.
    fn type_param(&self, name: &str, ctx: Ctx) -> Option<Vec<TypeExpr>> {
        let mut current = ctx.sym;
        let mut guard = 0;
        let mut extra = ctx.also_params;
        loop {
            let sym = match extra.take() {
                Some(sym) => sym,
                None => {
                    let sym = current?;
                    current = self.m.symbols[sym].parent;
                    sym
                }
            };
            if let Some((_, bounds)) = self.m.symbols[sym]
                .facts
                .type_params
                .iter()
                .find(|(n, _)| plain(n) == name)
            {
                return Some(bounds.clone());
            }
            guard += 1;
            if guard > 64 {
                return None;
            }
        }
    }

    /// Does the repository declare this package, or one inside it?
    fn is_repo_package_prefix(&self, prefix: &str) -> bool {
        self.packages.iter().any(|p| {
            p == prefix
                || (p.len() > prefix.len()
                    && p.starts_with(prefix)
                    && p.as_bytes()[prefix.len()] == b'.')
        })
    }

    /// The declarations a dotted path names: a package prefix, a top-level
    /// name and then nested names.
    fn path_targets(&self, path: &[String]) -> Vec<SymId> {
        for split in (0..path.len()).rev() {
            let package = path[..split].join(".");
            let Some(names) = self.top.get(&package) else {
                continue;
            };
            let Some(first) = names.get(plain(&path[split])) else {
                continue;
            };
            let mut current: Vec<SymId> = first.clone();
            for segment in &path[split + 1..] {
                let mut next = Vec::new();
                for &sym in &current {
                    next.extend_from_slice(self.children_named(sym, plain(segment)));
                    // A member of a companion is imported through its class.
                    if let Some(companion) = self.companion(sym) {
                        next.extend_from_slice(self.children_named(companion, plain(segment)));
                    }
                }
                current = next;
            }
            if !current.is_empty() {
                return current;
            }
        }
        Vec::new()
    }

    /// Is the path inside a package the repository does not declare?
    fn path_is_external(&self, path: &[String]) -> bool {
        if path.len() == 1 && self.packages.contains("") {
            return false;
        }
        !(1..=path.len()).any(|end| self.packages.contains(&path[..end].join(".")))
    }

    fn types_in(&self, syms: &[SymId], file: FileIdx) -> Vec<SymId> {
        syms.iter()
            .copied()
            .filter(|&s| {
                (self.m.symbols[s].kind.is_type() || self.has(s, "enum_entry"))
                    && (!self.is_private(s) || self.m.symbols[s].file == file)
            })
            .collect()
    }

    /// A class nested in `class` or in one of its supertypes.
    fn nested_type(&self, class: SymId, name: &str, depth: u32) -> Option<SymId> {
        if depth > 12 {
            return None;
        }
        if let Some(&found) = self
            .children_named(class, name)
            .iter()
            .find(|&&s| self.m.symbols[s].kind.is_type())
        {
            return Some(found);
        }
        for parent in self.supertypes(class).iter() {
            if let Ty::Inst(parent, _) = parent {
                if let Some(found) = self.nested_type(*parent, name, depth + 1) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// What a simple name means as a type where `ctx` is.
    fn simple_classifier(&self, name: &str, ctx: Ctx) -> Classifier {
        // Classes nested in the enclosing classes and their supertypes.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_classlike(sym) {
                if let Some(found) = self.nested_type(sym, name, 0) {
                    return Classifier::Sym(found);
                }
                if let Some(companion) = self.companion(sym) {
                    if let Some(found) = self.nested_type(companion, name, 0) {
                        return Classifier::Sym(found);
                    }
                }
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        // Explicit imports.
        if let Some(targets) = self.imports.get(&ctx.file).and_then(|i| i.get(name)) {
            for target in targets {
                let found = self.types_in(&self.path_targets(target), ctx.file);
                match found.as_slice() {
                    [one] => return Classifier::Sym(*one),
                    [] => {}
                    _ => return Classifier::Unknown,
                }
            }
            for target in targets {
                if self.path_targets(target).is_empty() {
                    return if self.path_is_external(target) {
                        Classifier::External(target.join("."))
                    } else {
                        Classifier::Unknown
                    };
                }
            }
        }
        // The file's package.
        let package = self.package.get(&ctx.file).cloned().unwrap_or_default();
        if let Some(found) = self.top.get(&package).and_then(|t| t.get(name)) {
            let found = self.types_in(found, ctx.file);
            match found.as_slice() {
                [one] => return Classifier::Sym(*one),
                [] => {}
                _ => return Classifier::Unknown,
            }
        }
        // Star imports.
        let mut starred = Vec::new();
        let mut external_star = false;
        for star in self
            .stars
            .get(&ctx.file)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let mut path = star.clone();
            path.push(name.to_string());
            starred.extend(self.types_in(&self.path_targets(&path), ctx.file));
            external_star |= self.path_is_external(&path);
        }
        match starred.as_slice() {
            [one] => return Classifier::Sym(*one),
            [] => {}
            _ => return Classifier::Unknown,
        }
        if self.type_names.contains(name) {
            // The repository has a class of this name that the scope rules
            // above did not reach.
            return Classifier::Unknown;
        }
        match std_lib::default_import(name) {
            Some(qualified) if !external_star => Classifier::External(qualified.to_string()),
            _ => Classifier::External(name.to_string()),
        }
    }

    fn classifier(&self, path: &[String], ctx: Ctx) -> Classifier {
        let Some(first) = path.first() else {
            return Classifier::Unknown;
        };
        let mut current = match self.simple_classifier(plain(first), ctx) {
            Classifier::Sym(sym) => Classifier::Sym(sym),
            other if path.len() == 1 => return other,
            _ => {
                // A fully qualified name.
                let found = self.types_in(&self.path_targets(path), ctx.file);
                return match found.as_slice() {
                    [one] => Classifier::Sym(*one),
                    [] if self.path_is_external(path) => Classifier::External(path.join(".")),
                    _ => Classifier::Unknown,
                };
            }
        };
        for segment in &path[1..] {
            current = match current {
                Classifier::Sym(sym) => match self.nested_type(sym, plain(segment), 0) {
                    Some(nested) => Classifier::Sym(nested),
                    None => Classifier::Unknown,
                },
                other => return other,
            };
        }
        current
    }

    /// The type a written type name stands for.
    fn type_named(&self, path: &[String], args: &[TypeExpr], ctx: Ctx) -> Ty {
        if ctx.depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        if path.len() == 1 {
            if let Some(bounds) = self.type_param(plain(&path[0]), ctx) {
                let bounds = bounds.iter().map(|b| self.eval(b, ctx.deeper())).collect();
                return Ty::Param(path[0].clone(), bounds);
            }
        }
        let args =
            |this: &Self| -> Vec<Ty> { args.iter().map(|a| this.eval(a, ctx.deeper())).collect() };
        match self.classifier(path, ctx) {
            // On some platform this class is another type altogether.
            Classifier::Sym(sym) if self.aliased.contains(&sym) => Ty::Unknown,
            Classifier::Sym(sym) => {
                let s = &self.m.symbols[sym];
                if s.kind == Kind::TypeAlias {
                    return match &s.facts.declared_type {
                        Some(target) => {
                            let mut inner = self.ctx_of(sym);
                            inner.depth = ctx.depth + 1;
                            self.eval(target, inner)
                        }
                        None => Ty::Unknown,
                    };
                }
                Ty::Inst(sym, args(self))
            }
            Classifier::External(qualified) => {
                let canonical = std_lib::canonical(&qualified).to_string();
                Ty::Ext(canonical, args(self))
            }
            Classifier::Unknown => Ty::Unknown,
        }
    }

    // ------------------------------------------------------------------
    // Class hierarchy
    // ------------------------------------------------------------------

    /// Direct supertypes of a class, resolved where it is declared.
    fn supertypes(&self, class: SymId) -> Rc<Vec<Ty>> {
        if let Some(known) = self.resolved_supers.borrow().get(&class) {
            return known.clone();
        }
        if !self.in_progress.borrow_mut().insert(class) {
            return Rc::new(Vec::new());
        }
        let ctx = Ctx {
            file: self.m.symbols[class].file,
            sym: self.m.symbols[class].parent,
            lambdas: &[],
            also_params: Some(class),
            depth: 0,
        };
        let resolved: Vec<Ty> = self
            .supers
            .get(&class)
            .map(|parents| {
                parents
                    .iter()
                    .map(|p| self.eval(p, ctx))
                    .filter(|p| !matches!(p, Ty::Inst(s, _) if *s == class))
                    .collect()
            })
            .unwrap_or_default();
        self.in_progress.borrow_mut().remove(&class);
        let resolved = Rc::new(resolved);
        self.resolved_supers
            .borrow_mut()
            .insert(class, resolved.clone());
        resolved
    }

    /// The class and every repository class it inherits from, nearest
    /// first, without duplicates.
    fn linearise(&self, class: SymId) -> Rc<Vec<SymId>> {
        if let Some(known) = self.linearised.borrow().get(&class) {
            return known.clone();
        }
        let mut order = vec![class];
        let mut next = 0;
        while next < order.len() && order.len() < 256 {
            let current = order[next];
            next += 1;
            for parent in self.supertypes(current).iter() {
                if let Ty::Inst(parent, _) = parent {
                    if !order.contains(parent) {
                        order.push(*parent);
                    }
                }
            }
            // An `actual` class has the members of its `expect`; the
            // `expect` has those of every platform's class, unless the
            // walk came from one of them.
            let from_actual = order
                .iter()
                .any(|o| self.expect_of.get(o) == Some(&current));
            for other in self.counterparts.get(&current).into_iter().flatten() {
                let is_actual = self.expect_of.get(other) == Some(&current);
                if !(is_actual && from_actual) && !order.contains(other) {
                    order.push(*other);
                }
            }
        }
        let order = Rc::new(order);
        // A hierarchy still being read (a cycle) is not kept.
        if self.in_progress.borrow().is_empty() {
            self.linearised.borrow_mut().insert(class, order.clone());
        }
        order
    }

    /// Supertypes from outside the repository anywhere above a class, and
    /// whether some supertype could not be read at all.
    fn outside_supertypes(&self, class: SymId) -> (Vec<String>, bool) {
        let mut external = Vec::new();
        let mut unreadable = false;
        for &sym in self.linearise(class).iter() {
            for parent in self.supertypes(sym).iter() {
                match parent {
                    Ty::Ext(name, _) => external.push(name.clone()),
                    Ty::Inst(_, _) => {}
                    _ => unreadable = true,
                }
            }
        }
        (external, unreadable)
    }

    fn is_subclass(&self, class: SymId, of: SymId) -> bool {
        class == of || self.linearise(class).contains(&of)
    }

    /// Functions named `name` that a value of `class` has: its own and the
    /// inherited ones an override does not hide. `skip_own` starts above
    /// the class, as `super` does.
    fn member_functions(&self, class: SymId, name: &str, skip_own: bool) -> Vec<SymId> {
        let mut found: Vec<SymId> = Vec::new();
        for (i, owner) in self.linearise(class).iter().copied().enumerate() {
            if skip_own && i == 0 {
                continue;
            }
            for &member in self.children_named(owner, name) {
                if !self.is_function(member) || self.m.symbols[member].facts.has_receiver {
                    continue;
                }
                let hidden = found.iter().any(|&nearer| self.overrides(nearer, member));
                if !hidden {
                    found.push(member);
                }
            }
        }
        found
    }

    /// Does `nearer`, declared in a subclass, take the place of `base`?
    fn overrides(&self, nearer: SymId, base: SymId) -> bool {
        let (near_class, base_class) = (self.m.symbols[nearer].parent, self.m.symbols[base].parent);
        if near_class == base_class {
            // Two overloads of one class.
            return false;
        }
        if let (Some(a), Some(b)) = (near_class, base_class) {
            // The classes of two platforms do not override each other.
            let shared = self.expect_of.get(&a);
            if shared.is_some() && shared == self.expect_of.get(&b) {
                return false;
            }
        }
        let a = &self.m.symbols[nearer].facts.params;
        let b = &self.m.symbols[base].facts.params;
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| {
                match (type_head(param_type(x)), type_head(param_type(y))) {
                    (Some(x), Some(y)) => x == y,
                    _ => true,
                }
            })
    }

    /// A property named `name` of a value of `class`.
    fn member_property(&self, class: SymId, name: &str) -> Option<SymId> {
        self.linearise(class).iter().copied().find_map(|owner| {
            self.children_named(owner, name)
                .iter()
                .copied()
                .find(|&m| self.is_property(m) && !self.m.symbols[m].facts.has_receiver)
        })
    }

    // ------------------------------------------------------------------
    // Scopes
    // ------------------------------------------------------------------

    /// Top-level declarations a file can name without a qualifier, with
    /// how they are reached: explicit import, the package, a star import.
    fn visible_top_level(&self, name: &str, file: FileIdx) -> Vec<(SymId, Label, u8)> {
        let mut out: Vec<(SymId, Label, u8)> = Vec::new();
        let push = |sym: SymId, label: Label, level: u8, out: &mut Vec<(SymId, Label, u8)>| {
            let visible = !self.is_private(sym) || self.m.symbols[sym].file == file;
            if visible && !out.iter().any(|(s, _, _)| *s == sym) {
                out.push((sym, label, level));
            }
        };
        if let Some(targets) = self.imports.get(&file).and_then(|i| i.get(name)) {
            for target in targets {
                for sym in self.path_targets(target) {
                    push(sym, Label::Import, 0, &mut out);
                }
            }
        }
        let package = self.package.get(&file).cloned().unwrap_or_default();
        if let Some(found) = self.top.get(&package).and_then(|t| t.get(name)) {
            for &sym in found {
                let label = if self.m.symbols[sym].file == file {
                    Label::SameFile
                } else {
                    Label::Scope
                };
                push(sym, label, 1, &mut out);
            }
        }
        for star in self.stars.get(&file).map(Vec::as_slice).unwrap_or_default() {
            let mut path = star.clone();
            path.push(name.to_string());
            for sym in self.path_targets(&path) {
                push(sym, Label::Import, 2, &mut out);
            }
        }
        out
    }

    /// Is an import of this name one the repository cannot satisfy?
    fn imported_from_outside(&self, name: &str, file: FileIdx) -> bool {
        self.imports
            .get(&file)
            .and_then(|i| i.get(name))
            .is_some_and(|targets| {
                targets.iter().all(|t| {
                    self.path_targets(t).is_empty()
                        && self.path_is_external(t)
                        && !t.last().is_some_and(|last| self.other_names.contains(last))
                })
            })
    }

    /// The implicit receivers of code at `ctx`, innermost first.
    fn receivers(&self, ctx: Ctx) -> Vec<Receiver> {
        let mut out = Vec::new();
        if ctx.depth > MAX_DEPTH {
            return out;
        }
        let mut sym = ctx.sym;
        let mut level = self.nesting(sym);
        let mut next_lambda = 0;
        // Whether code here runs with an instance of the enclosing class.
        let mut instance = true;
        loop {
            while next_lambda < ctx.lambdas.len()
                && lambda_level(&ctx.lambdas[next_lambda]).is_none_or(|l| l >= level)
            {
                let outer = Ctx {
                    sym,
                    lambdas: &ctx.lambdas[next_lambda + 1..],
                    depth: ctx.depth + 1,
                    ..ctx
                };
                if let Some(receiver) = self.lambda_shape(&ctx.lambdas[next_lambda], outer).receiver
                {
                    out.push(Receiver {
                        ty: receiver,
                        is_this: true,
                        of_lambda: !is_narrowed_this(&ctx.lambdas[next_lambda]),
                    });
                }
                next_lambda += 1;
            }
            let Some(current) = sym else { break };
            let s = &self.m.symbols[current];
            if self.is_classlike(current) {
                if instance || self.is_object(current) {
                    let params = s
                        .facts
                        .type_params
                        .iter()
                        .map(|(name, _)| Ty::Param(name.clone(), Vec::new()))
                        .collect();
                    out.push(Receiver {
                        ty: Ty::Inst(current, params),
                        is_this: instance,
                        of_lambda: false,
                    });
                }
                // Companion objects of the class and of its superclasses.
                for &class in self.linearise(current).iter() {
                    if let Some(companion) = self.companion(class) {
                        out.push(Receiver {
                            ty: Ty::Inst(companion, Vec::new()),
                            is_this: false,
                            of_lambda: false,
                        });
                    }
                }
                // A class written inside another sees that one's instance
                // only when it is `inner` or is written in a body.
                let in_class = s.parent.is_some_and(|p| self.is_classlike(p));
                instance = instance && (!in_class || self.has(current, "inner"));
            } else if s.facts.has_receiver {
                if let Some(owner) = &s.facts.owner {
                    let inner = Ctx {
                        sym: Some(current),
                        lambdas: &[],
                        depth: ctx.depth + 1,
                        ..ctx
                    };
                    out.push(Receiver {
                        ty: self.eval(owner, inner),
                        is_this: true,
                        of_lambda: false,
                    });
                }
            }
            sym = s.parent;
            level = level.saturating_sub(1);
        }
        out
    }

    /// The type of `this`.
    fn this_type(&self, ctx: Ctx) -> Ty {
        self.receivers(ctx)
            .into_iter()
            .find(|r| r.is_this)
            .map(|r| r.ty)
            .unwrap_or(Ty::Unknown)
    }

    /// The innermost class code at `ctx` is a member of.
    fn enclosing_class(&self, ctx: Ctx) -> Option<SymId> {
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_classlike(sym) {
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

    // ------------------------------------------------------------------
    // Lambdas
    // ------------------------------------------------------------------

    /// The context of the call a lambda is passed to, seen from inside.
    fn owner_ctx<'c>(&self, qualifier: &[String], ctx: Ctx<'c>) -> Ctx<'c> {
        let level = qualifier
            .iter()
            .find_map(|q| q.strip_prefix("#d"))
            .and_then(|n| n.parse::<usize>().ok());
        let keep = qualifier
            .iter()
            .find_map(|q| q.strip_prefix("#l"))
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0)
            .min(ctx.lambdas.len());
        let up = level
            .map(|l| self.nesting(ctx.sym).saturating_sub(l))
            .unwrap_or(0);
        Ctx {
            sym: self.ancestor(ctx.sym, up),
            lambdas: &ctx.lambdas[ctx.lambdas.len() - keep..],
            depth: ctx.depth + 1,
            ..ctx
        }
    }

    /// Receiver and parameter types of a lambda, from the call it is
    /// passed to. `ctx` is where that call is written.
    fn lambda_shape(&self, lambda: &TypeExpr, ctx: Ctx) -> LambdaShape {
        let TypeExpr::Bound(parts) = lambda else {
            return LambdaShape::plain();
        };
        let Some(TypeExpr::Call {
            form,
            name,
            qualifier,
            receiver: Some(facts),
        }) = parts.first()
        else {
            return LambdaShape::plain();
        };
        if ctx.depth > MAX_DEPTH {
            return LambdaShape::plain();
        }
        if name == THIS {
            // Not a lambda: `this` narrowed by an `is` check.
            return LambdaShape {
                receiver: Some(self.eval(facts, ctx)),
                params: Vec::new(),
            };
        }
        if name == TYPED {
            // A lambda written where a function type is declared.
            return match self.eval(facts, ctx).strip() {
                Ty::Fun(fun) => LambdaShape {
                    receiver: fun.receiver.clone(),
                    params: fun.params.clone(),
                },
                _ => LambdaShape {
                    receiver: Some(Ty::Unknown),
                    params: Vec::new(),
                },
            };
        }
        let Some(site) = site_of(*form, name, facts) else {
            return LambdaShape::plain();
        };
        let position = qualifier.first().map(String::as_str).unwrap_or(TRAILING);
        let (outcome, receiver) = self.decide_typed(&site, ctx);
        let candidates = match outcome {
            Outcome::Linked { target, .. } => vec![target],
            Outcome::Ambiguous { candidates, .. } | Outcome::Unknown { candidates, .. } => {
                candidates
            }
            Outcome::External { .. } | Outcome::Local { .. } => Vec::new(),
        };
        if candidates.is_empty() {
            return self.library_lambda_shape(&site, receiver.as_ref(), ctx);
        }
        let mut shapes: Vec<LambdaShape> = candidates
            .iter()
            .map(|&c| self.declared_lambda_shape(c, position, receiver.as_ref()))
            .collect();
        shapes.dedup();
        match shapes.len() {
            1 => shapes.remove(0),
            // The candidates disagree: there may be a receiver.
            _ => LambdaShape {
                receiver: Some(Ty::Unknown),
                params: Vec::new(),
            },
        }
    }

    /// How a function of the repository types a lambda passed at `position`.
    fn declared_lambda_shape(
        &self,
        function: SymId,
        position: &str,
        receiver: Option<&Ty>,
    ) -> LambdaShape {
        let s = &self.m.symbols[function];
        if s.kind == Kind::Interface {
            // `Handler { … }`: the lambda is the interface's one method.
            return self.method_lambda_shape(function);
        }
        let params: Vec<Param> = s.facts.params.iter().filter_map(param_of).collect();
        let param = if position == TRAILING {
            params.last()
        } else if let Some(name) = position.strip_prefix('=') {
            params.iter().find(|p| plain(p.name) == plain(name))
        } else {
            position.parse::<usize>().ok().and_then(|i| params.get(i))
        };
        let Some(param) = param else {
            return LambdaShape::plain();
        };
        let ctx = self.ctx_of(function);
        match self.eval(param.ty, ctx) {
            Ty::Fun(fun) => {
                let bind = |ty: Ty| {
                    let Ty::Param(name, bounds) = &ty else {
                        return ty;
                    };
                    // `fun <T> T.apply(block: T.() -> Unit)`: `T` is the
                    // type of the value the function is called on.
                    match (&s.facts.owner, receiver) {
                        (Some(owner), Some(receiver)) if is_marker(owner, name) => receiver.clone(),
                        _ => match bounds.as_slice() {
                            [one] => one.clone(),
                            _ => Ty::Unknown,
                        },
                    }
                };
                LambdaShape {
                    receiver: fun.receiver.map(&bind),
                    params: fun.params.into_iter().map(bind).collect(),
                }
            }
            // A lambda passed where a `fun interface` is wanted.
            Ty::Inst(interface, _) => self.method_lambda_shape(interface),
            _ => LambdaShape::plain(),
        }
    }

    /// The one method a lambda stands for when it is made into a
    /// `fun interface`: its parameters are the lambda's.
    fn method_lambda_shape(&self, interface: SymId) -> LambdaShape {
        if !self.has(interface, "fun") {
            return LambdaShape::plain();
        }
        let methods: Vec<SymId> = self
            .m
            .children
            .get(&interface)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&m| self.is_function(m))
            .collect();
        let [method] = methods.as_slice() else {
            return LambdaShape::plain();
        };
        let ctx = self.ctx_of(*method);
        LambdaShape {
            receiver: None,
            params: self.m.symbols[*method]
                .facts
                .params
                .iter()
                .filter_map(param_of)
                .map(|p| self.eval(p.ty, ctx))
                .collect(),
        }
    }

    /// How a library function types a lambda passed to it.
    fn library_lambda_shape(&self, site: &Site, receiver: Option<&Ty>, ctx: Ctx) -> LambdaShape {
        let on_value = site.form == CallForm::Method;
        let receiver = || receiver.cloned().unwrap_or(Ty::Unknown);
        match std_lib::lambda_use(plain(site.name), on_value) {
            Some(LambdaUse::ReceiverIsThis) => LambdaShape {
                receiver: Some(receiver()),
                params: Vec::new(),
            },
            Some(LambdaUse::FirstArgumentIsThis) => LambdaShape {
                receiver: Some(
                    site.args
                        .first()
                        .map(|a| self.eval(a, ctx))
                        .unwrap_or(Ty::Unknown),
                ),
                params: Vec::new(),
            },
            Some(LambdaUse::ThisIs(qualified)) => LambdaShape {
                receiver: Some(Ty::Ext(
                    qualified.to_string(),
                    site.type_args.iter().map(|a| self.eval(a, ctx)).collect(),
                )),
                params: Vec::new(),
            },
            Some(LambdaUse::ReceiverIsParameter) => LambdaShape {
                receiver: None,
                params: vec![receiver().strip().clone()],
            },
            Some(LambdaUse::ElementIsParameter) => LambdaShape {
                receiver: None,
                params: vec![self.element(&receiver())],
            },
            Some(LambdaUse::IndexThenElement) => LambdaShape {
                receiver: None,
                params: vec![Ty::ext("kotlin.Int"), self.element(&receiver())],
            },
            Some(LambdaUse::Plain) | None => LambdaShape::plain(),
        }
    }

    // ------------------------------------------------------------------
    // Values
    // ------------------------------------------------------------------

    fn eval(&self, expr: &TypeExpr, ctx: Ctx) -> Ty {
        if ctx.depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        let ctx = ctx.deeper();
        match expr {
            TypeExpr::Unknown | TypeExpr::Tuple(_) => Ty::Unknown,
            TypeExpr::Named { path, args } => {
                let Some(first) = path.first() else {
                    return Ty::Unknown;
                };
                match first.as_str() {
                    NULLABLE if path.len() == 1 => args
                        .first()
                        .map(|a| self.eval(a, ctx).nullable())
                        .unwrap_or(Ty::Unknown),
                    FUNCTION => {
                        let with_receiver = path.len() > 1;
                        let mut parts = args.iter().map(|a| self.eval(a, ctx));
                        let result = parts.next().unwrap_or(Ty::Unknown);
                        let receiver = if with_receiver { parts.next() } else { None };
                        Ty::Fun(Box::new(FunTy {
                            receiver,
                            params: parts.collect(),
                            result,
                        }))
                    }
                    THIS => self.this_type(ctx),
                    SUPER => self
                        .enclosing_class(ctx)
                        .map(Ty::Super)
                        .unwrap_or(Ty::Unknown),
                    NULL => Ty::Null,
                    NON_NULL => args
                        .first()
                        .map(|a| self.eval(a, ctx).strip().clone())
                        .unwrap_or(Ty::Unknown),
                    INT => Ty::IntLit,
                    // `*`: some type, as a type parameter without bounds is.
                    STAR if path.len() == 1 => Ty::Param(STAR.to_string(), Vec::new()),
                    LAMBDA | TRAILING => Ty::function(Ty::Unknown),
                    _ => self.type_named(path, args, ctx),
                }
            }
            TypeExpr::Item { path } => self.value_path(path, ctx),
            TypeExpr::Call {
                form,
                name,
                receiver: Some(facts),
                ..
            } => match site_of(*form, name, facts) {
                Some(site) => self.call_value(&site, ctx),
                None => Ty::Unknown,
            },
            TypeExpr::Call { .. } => Ty::Unknown,
            TypeExpr::Field { base, name } => {
                if let Some(spec) = name.strip_prefix(CONTEXT) {
                    let mut numbers = spec.split(':').filter_map(|n| n.parse::<usize>().ok());
                    let up = numbers.next().unwrap_or(0);
                    let keep = numbers.next().unwrap_or(0).min(ctx.lambdas.len());
                    let outer = Ctx {
                        sym: self.ancestor(ctx.sym, up),
                        lambdas: &ctx.lambdas[ctx.lambdas.len() - keep..],
                        ..ctx
                    };
                    return self.eval(base, outer);
                }
                if name.starts_with('=') {
                    return self.eval(base, ctx);
                }
                let base = self.eval(base, ctx);
                self.member_value(&base, plain(name), ctx)
            }
            TypeExpr::Inner(inner) => {
                let collection = self.eval(inner, ctx);
                self.element(&collection)
            }
            TypeExpr::Deref(inner) => self.eval(inner, ctx),
            TypeExpr::TupleElem { base, index } => match base.as_ref() {
                TypeExpr::Bound(parts) if parts.len() == 1 => {
                    // A parameter of a lambda.
                    let TypeExpr::Call { qualifier, .. } = &parts[0] else {
                        return Ty::Unknown;
                    };
                    let outer = self.owner_ctx(qualifier, ctx);
                    self.lambda_shape(base, outer)
                        .params
                        .get(*index)
                        .cloned()
                        .unwrap_or(Ty::Unknown)
                }
                _ => {
                    let whole = self.eval(base, ctx);
                    self.component(&whole, *index)
                }
            },
            TypeExpr::Bound(parts) => match parts.as_slice() {
                [narrowed, declared] => {
                    let narrowed = self.eval(narrowed, ctx);
                    let declared = self.eval(declared, ctx);
                    self.both(narrowed, declared)
                }
                _ => Ty::function(Ty::Unknown),
            },
            TypeExpr::Union(members) => {
                let types: Vec<Ty> = members.iter().map(|m| self.eval(m, ctx)).collect();
                self.join(types)
            }
        }
    }

    /// A value known to be `narrowed` and `declared` at once.
    fn both(&self, narrowed: Ty, declared: Ty) -> Ty {
        let nullable = matches!(declared, Ty::Nullable(_)) && matches!(narrowed, Ty::Nullable(_));
        let narrowed = narrowed.strip().clone();
        let declared = declared.strip().clone();
        let joined = match (&narrowed, &declared) {
            (Ty::Unknown, Ty::Unknown) => Ty::Unknown,
            (_, Ty::Unknown) => Ty::Both(vec![narrowed, Ty::Unknown]),
            (Ty::Inst(a, _), Ty::Inst(b, _)) if self.is_subclass(*a, *b) => narrowed,
            (Ty::Ext(a, _), Ty::Ext(b, _)) if self.library_subtype(a, b) == Tri::Yes => narrowed,
            _ => Ty::Both(vec![narrowed, declared]),
        };
        if nullable {
            joined.nullable()
        } else {
            joined
        }
    }

    /// The type of a value that is one of several: known when they agree.
    fn join(&self, types: Vec<Ty>) -> Ty {
        let nullable = types
            .iter()
            .any(|t| matches!(t, Ty::Null | Ty::Nullable(_)));
        let mut known: Vec<Ty> = Vec::new();
        for ty in types {
            match ty {
                Ty::Null => {}
                ty => {
                    let ty = ty.strip().clone();
                    if ty == Ty::Unknown {
                        return Ty::Unknown;
                    }
                    if !known.contains(&ty) {
                        known.push(ty);
                    }
                }
            }
        }
        let joined = match known.len() {
            0 => return Ty::Unknown,
            1 => known.remove(0),
            _ => {
                // The one that all the others are subtypes of.
                let top = known.iter().find(|candidate| {
                    known
                        .iter()
                        .all(|other| self.compatible(other, candidate) == Tri::Yes)
                });
                match top {
                    Some(top) => top.clone(),
                    None => return Ty::Unknown,
                }
            }
        };
        if nullable {
            joined.nullable()
        } else {
            joined
        }
    }

    /// What iterating or indexing a value yields.
    fn element(&self, collection: &Ty) -> Ty {
        match collection.strip() {
            Ty::Ext(name, args) => {
                if let Some(index) = std_lib::element_argument(name) {
                    return args.get(index).cloned().unwrap_or(Ty::Unknown);
                }
                if std_lib::is_map(name) {
                    return Ty::Ext("kotlin.collections.Map.Entry".to_string(), args.clone());
                }
                match name.as_str() {
                    "kotlin.String" | "kotlin.CharSequence" => Ty::ext("kotlin.Char"),
                    "kotlin.ranges.IntRange" | "kotlin.IntArray" => Ty::ext("kotlin.Int"),
                    "kotlin.ranges.LongRange" | "kotlin.LongArray" => Ty::ext("kotlin.Long"),
                    "kotlin.CharArray" | "kotlin.ranges.CharRange" => Ty::ext("kotlin.Char"),
                    "kotlin.ByteArray" => Ty::ext("kotlin.Byte"),
                    "kotlin.BooleanArray" => Ty::ext("kotlin.Boolean"),
                    "kotlin.DoubleArray" => Ty::ext("kotlin.Double"),
                    _ => Ty::Unknown,
                }
            }
            _ => Ty::Unknown,
        }
    }

    /// One part of a destructured value.
    fn component(&self, whole: &Ty, index: usize) -> Ty {
        match whole.strip() {
            Ty::Ext(name, args)
                if matches!(
                    name.as_str(),
                    "kotlin.Pair" | "kotlin.Triple" | "kotlin.collections.Map.Entry"
                ) =>
            {
                args.get(index).cloned().unwrap_or(Ty::Unknown)
            }
            Ty::Inst(class, args) if self.has(*class, "data") => {
                let s = &self.m.symbols[*class];
                match s.facts.params.get(index).and_then(param_of) {
                    Some(param) => {
                        let ty = self.eval(param.ty, self.ctx_of(*class));
                        self.substitute(ty, *class, args)
                    }
                    None => Ty::Unknown,
                }
            }
            _ => Ty::Unknown,
        }
    }

    /// Replace the type parameters of `class` by the arguments it is used
    /// with.
    fn substitute(&self, ty: Ty, class: SymId, args: &[Ty]) -> Ty {
        let params = &self.m.symbols[class].facts.type_params;
        if params.is_empty() {
            return ty;
        }
        self.substitute_named(ty, &|name: &str| {
            params
                .iter()
                .position(|(n, _)| n == name)
                .map(|i| args.get(i).cloned().unwrap_or(Ty::Unknown))
        })
    }

    fn substitute_named(&self, ty: Ty, lookup: &dyn Fn(&str) -> Option<Ty>) -> Ty {
        match ty {
            Ty::Param(name, bounds) => match lookup(&name) {
                Some(Ty::Unknown) | None => Ty::Param(name, bounds),
                Some(found) => found,
            },
            Ty::Inst(sym, args) => Ty::Inst(
                sym,
                args.into_iter()
                    .map(|a| self.substitute_named(a, lookup))
                    .collect(),
            ),
            Ty::Ext(name, args) => Ty::Ext(
                name,
                args.into_iter()
                    .map(|a| self.substitute_named(a, lookup))
                    .collect(),
            ),
            Ty::Nullable(inner) => self.substitute_named(*inner, lookup).nullable(),
            other => other,
        }
    }

    /// Declared type of a property, or return type of a function, as its
    /// declaration states it.
    fn symbol_type(&self, sym: SymId) -> Ty {
        if let Some(known) = self.symbol_types.borrow().get(&sym) {
            return known.clone();
        }
        if !self.in_progress.borrow_mut().insert(sym) {
            return Ty::Unknown;
        }
        let s = &self.m.symbols[sym];
        let ty = match &s.facts.declared_type {
            Some(declared) => {
                let ty = self.eval(declared, self.ctx_of(sym));
                // `fun f() = 1` is an `Int`.
                if ty == Ty::IntLit {
                    Ty::ext("kotlin.Int")
                } else {
                    ty
                }
            }
            None if self.is_function(sym) => Ty::ext("kotlin.Unit"),
            None => Ty::Unknown,
        };
        self.in_progress.borrow_mut().remove(&sym);
        self.symbol_types.borrow_mut().insert(sym, ty.clone());
        ty
    }

    /// The value of `base.name`.
    fn member_value(&self, base: &Ty, name: &str, ctx: Ctx) -> Ty {
        if ctx.depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match base {
            Ty::Nullable(inner) => self.member_value(inner, name, ctx),
            Ty::Inst(class, args) => {
                if let Some(property) = self.member_property(*class, name) {
                    let ty = self.symbol_type(property);
                    let owner = self.m.symbols[property].parent.unwrap_or(*class);
                    return if owner == *class {
                        self.substitute(ty, *class, args)
                    } else {
                        ty
                    };
                }
                // A class nested in an object, or an entry of an enum.
                if let Some(&nested) = self
                    .children_named(*class, name)
                    .iter()
                    .find(|&&s| self.is_classlike(s))
                {
                    return self.class_value(nested);
                }
                self.extension_property(base, name, ctx)
            }
            Ty::Class(class) => {
                if let Some(&nested) = self
                    .children_named(*class, name)
                    .iter()
                    .find(|&&s| self.is_classlike(s))
                {
                    return self.class_value(nested);
                }
                match self.companion(*class) {
                    Some(companion) => {
                        self.member_value(&Ty::Inst(companion, Vec::new()), name, ctx)
                    }
                    None => Ty::Unknown,
                }
            }
            Ty::Package(package) => {
                let longer = format!("{package}.{name}");
                if let Some(found) = self.top.get(package).and_then(|t| t.get(name)) {
                    if let Some(&class) = found.iter().find(|&&s| self.is_classlike(s)) {
                        return self.class_value(class);
                    }
                    if let Some(&property) = found.iter().find(|&&s| self.is_property(s)) {
                        return self.symbol_type(property);
                    }
                }
                if self.is_repo_package_prefix(&longer) || !self.is_repo_package_prefix(package) {
                    Ty::Package(longer)
                } else {
                    Ty::Unknown
                }
            }
            Ty::Ext(qualified, args) => {
                let known = match (qualified.as_str(), name) {
                    (collection, "keys") if std_lib::is_map(collection) => Some(Ty::Ext(
                        "kotlin.collections.Set".to_string(),
                        args.first().cloned().into_iter().collect(),
                    )),
                    (collection, "values") if std_lib::is_map(collection) => Some(Ty::Ext(
                        "kotlin.collections.Collection".to_string(),
                        args.get(1).cloned().into_iter().collect(),
                    )),
                    (collection, "entries") if std_lib::is_map(collection) => Some(Ty::Ext(
                        "kotlin.collections.Set".to_string(),
                        vec![Ty::Ext(
                            "kotlin.collections.Map.Entry".to_string(),
                            args.clone(),
                        )],
                    )),
                    _ => std_lib::property_of(qualified, name).map(|gives| self.given(gives, args)),
                };
                match known {
                    Some(ty) => ty,
                    None => self.extension_property(base, name, ctx),
                }
            }
            Ty::Both(parts) => parts
                .iter()
                .map(|p| self.member_value(p, name, ctx))
                .find(|t| !t.is_unknown())
                .unwrap_or(Ty::Unknown),
            Ty::Param(_, bounds) => bounds
                .iter()
                .map(|b| self.member_value(b, name, ctx))
                .find(|t| !t.is_unknown())
                .unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    /// The type a member of a library type gives, for a receiver with
    /// these type arguments.
    fn given(&self, gives: std_lib::Gives, args: &[Ty]) -> Ty {
        match gives {
            std_lib::Gives::Type(qualified) => Ty::ext(qualified),
            std_lib::Gives::Argument(index) => args.get(index).cloned().unwrap_or(Ty::Unknown),
            std_lib::Gives::Same(qualified) => Ty::Ext(qualified.to_string(), args.to_vec()),
        }
    }

    /// A class named as a value: an object is its one instance.
    fn class_value(&self, class: SymId) -> Ty {
        if self.aliased.contains(&class) {
            return Ty::Unknown;
        }
        if self.is_object(class) || self.has(class, "enum_entry") {
            Ty::Inst(class, Vec::new())
        } else {
            Ty::Class(class)
        }
    }

    /// The type of an extension property of the repository that applies to
    /// `base`, when exactly one does.
    fn extension_property(&self, base: &Ty, name: &str, ctx: Ctx) -> Ty {
        let mut found: Vec<SymId> = Vec::new();
        for (sym, _, _) in self.visible_top_level(name, ctx.file) {
            let s = &self.m.symbols[sym];
            if !self.is_property(sym) || !s.facts.has_receiver {
                continue;
            }
            let Some(owner) = &s.facts.owner else {
                continue;
            };
            let wanted = self.eval(owner, self.ctx_of(sym));
            if self.compatible(base, &wanted) == Tri::Yes {
                found.push(sym);
            }
        }
        match found.as_slice() {
            [one] => self.symbol_type(*one),
            _ => Ty::Unknown,
        }
    }

    /// The value a dotted path of names refers to.
    fn value_path(&self, path: &[String], ctx: Ctx) -> Ty {
        let Some(first) = path.first() else {
            return Ty::Unknown;
        };
        if first == LOCAL_FN {
            return Ty::function(Ty::Unknown);
        }
        if first == THIS {
            // `this@Label`: the enclosing class of that name.
            let label = path.get(1).map(|l| plain(l)).unwrap_or_default();
            let mut current = ctx.sym;
            let mut guard = 0;
            while let Some(sym) = current {
                if self.is_classlike(sym) && self.name(sym) == label {
                    return Ty::Inst(sym, Vec::new());
                }
                current = self.m.symbols[sym].parent;
                guard += 1;
                if guard > 64 {
                    break;
                }
            }
            return Ty::Unknown;
        }
        let mut value = self.name_value(plain(first), ctx);
        let mut rest = &path[1..];
        if value.is_unknown() && path.len() > 1 {
            // Not a value in scope: a package, when the path starts one.
            let mut taken = 0;
            for end in (1..=path.len()).rev() {
                let prefix = path[..end].join(".");
                if self.is_repo_package_prefix(&prefix) {
                    taken = end;
                    value = Ty::Package(prefix);
                    break;
                }
            }
            if taken == 0 {
                if matches!(first.as_str(), "java" | "javax" | "kotlin" | "kotlinx") {
                    value = Ty::Package(first.clone());
                    taken = 1;
                } else {
                    return Ty::Unknown;
                }
            }
            rest = &path[taken..];
        }
        for segment in rest {
            value = self.member_value(&value, plain(segment), ctx);
        }
        value
    }

    /// The value a bare name that is not a local refers to.
    fn name_value(&self, name: &str, ctx: Ctx) -> Ty {
        // A property of an implicit receiver.
        for receiver in self.receivers(ctx) {
            match receiver.ty.strip() {
                Ty::Inst(class, args) => {
                    if self.member_property(*class, name).is_some() {
                        return self.member_value(&Ty::Inst(*class, args.clone()), name, ctx);
                    }
                    if let Some(&nested) = self
                        .children_named(*class, name)
                        .iter()
                        .find(|&&s| self.is_classlike(s) && self.has(s, "enum_entry"))
                    {
                        return self.class_value(nested);
                    }
                }
                other => {
                    // A property the tables know, or an extension property.
                    let member = self.member_value(other, name, ctx);
                    if !member.is_unknown() {
                        return member;
                    }
                    if receiver.of_lambda && !self.lacks_member(other, name) {
                        // It may be a property of the lambda's receiver.
                        return Ty::Unknown;
                    }
                }
            }
            let extension = self.extension_property(&receiver.ty, name, ctx);
            if !extension.is_unknown() {
                return extension;
            }
        }
        // A property of the file, the package or an import; then a class.
        let visible = self.visible_top_level(name, ctx.file);
        let best = visible.iter().map(|(_, _, level)| *level).min();
        let nearest: Vec<SymId> = visible
            .iter()
            .filter(|(_, _, level)| Some(*level) == best)
            .map(|(sym, _, _)| *sym)
            .collect();
        let properties: Vec<SymId> = nearest
            .iter()
            .copied()
            .filter(|&s| self.is_property(s) && !self.m.symbols[s].facts.has_receiver)
            .collect();
        if let [property] = properties.as_slice() {
            return self.symbol_type(*property);
        }
        if !properties.is_empty() {
            return Ty::Unknown;
        }
        match self.simple_classifier(name, ctx) {
            Classifier::Sym(sym) if self.is_classlike(sym) => self.class_value(sym),
            Classifier::Sym(_) | Classifier::Unknown => Ty::Unknown,
            Classifier::External(qualified) => {
                // A library class named as a value (`Collections.x()`), but
                // only when the name is known to be one.
                if self.imported_from_outside(name, ctx.file)
                    || std_lib::default_import(name).is_some()
                {
                    Ty::Ext(format!("{qualified}.Companion"), Vec::new())
                } else {
                    Ty::Unknown
                }
            }
        }
    }

    /// Is it certain that a value of this type has no member `name`?
    fn lacks_member(&self, ty: &Ty, name: &str) -> bool {
        match ty.strip() {
            Ty::Ext(qualified, _) => std_lib::has_member(qualified, name) == Some(false),
            _ => false,
        }
    }

    // ------------------------------------------------------------------
    // Subtyping
    // ------------------------------------------------------------------

    fn library_subtype(&self, sub: &str, of: &str) -> Tri {
        let sub = std_lib::canonical(sub);
        let of = std_lib::canonical(of);
        if sub == of || of == "kotlin.Any" {
            return Tri::Yes;
        }
        match std_lib::supertypes(sub) {
            Some(parents) if parents.contains(&of) => Tri::Yes,
            Some(_) => Tri::No,
            None if std_lib::is_final(of) => Tri::No,
            None => Tri::Maybe,
        }
    }

    /// Can a value of type `arg` be passed where `param` is expected?
    fn compatible(&self, arg: &Ty, param: &Ty) -> Tri {
        match (arg, param) {
            // A type parameter without bounds takes any value.
            (_, Ty::Param(_, bounds)) if bounds.is_empty() => Tri::Yes,
            (Ty::Unknown, _) | (_, Ty::Unknown) => Tri::Maybe,
            (_, Ty::Param(_, bounds)) => bounds
                .iter()
                .fold(Tri::Yes, |all, bound| all.and(self.compatible(arg, bound))),
            (Ty::Param(_, bounds), _) => {
                if bounds
                    .iter()
                    .any(|bound| self.compatible(bound, param) == Tri::Yes)
                {
                    Tri::Yes
                } else {
                    Tri::Maybe
                }
            }
            (Ty::Null, Ty::Nullable(_)) => Tri::Yes,
            (Ty::Null, _) => Tri::No,
            (Ty::Nullable(arg), Ty::Nullable(param)) => self.compatible(arg, param),
            // A nullable value may have been checked for null.
            (Ty::Nullable(arg), _) => match self.compatible(arg, param) {
                Tri::No => Tri::No,
                _ => Tri::Maybe,
            },
            (_, Ty::Nullable(param)) => self.compatible(arg, param),
            (Ty::Both(parts), _) => {
                let answers: Vec<Tri> = parts.iter().map(|p| self.compatible(p, param)).collect();
                if answers.contains(&Tri::Yes) {
                    Tri::Yes
                } else if answers.iter().all(|a| *a == Tri::No) {
                    Tri::No
                } else {
                    Tri::Maybe
                }
            }
            (_, Ty::Both(parts)) => parts
                .iter()
                .fold(Tri::Yes, |all, part| all.and(self.compatible(arg, part))),
            (_, Ty::Ext(name, _)) if name == "kotlin.Any" => Tri::Yes,
            (Ty::IntLit, Ty::Ext(name, _)) => match std_lib::accepts_integer_literal(name) {
                Some(true) => Tri::Yes,
                Some(false) => Tri::No,
                None => Tri::Maybe,
            },
            (Ty::IntLit, _) => Tri::No,
            (Ty::Fun(_), Ty::Fun(_)) => Tri::Yes,
            (Ty::Fun(_), Ty::Ext(name, _)) => match std_lib::accepts_lambda(name) {
                Some(true) => Tri::Yes,
                Some(false) => Tri::No,
                None => Tri::Maybe,
            },
            (Ty::Fun(_), Ty::Inst(class, _)) => {
                if self.has(*class, "fun") {
                    Tri::Yes
                } else {
                    Tri::No
                }
            }
            (Ty::Inst(a, given), Ty::Inst(b, wanted)) => {
                if self.is_subclass(*a, *b) {
                    if self.same_class(arg, param) {
                        self.arguments_fit(None, given, wanted)
                    } else {
                        Tri::Yes
                    }
                } else if self.outside_supertypes(*a).1 {
                    Tri::Maybe
                } else {
                    Tri::No
                }
            }
            (Ty::Inst(class, _), Ty::Ext(name, _)) => {
                let (external, unreadable) = self.outside_supertypes(*class);
                let answers: Vec<Tri> = external
                    .iter()
                    .map(|parent| self.library_subtype(parent, name))
                    .collect();
                if answers.contains(&Tri::Yes) {
                    Tri::Yes
                } else if !unreadable && answers.iter().all(|a| *a == Tri::No) {
                    Tri::No
                } else {
                    Tri::Maybe
                }
            }
            (Ty::Inst(_, _), Ty::Fun(_)) => Tri::Maybe,
            // A library does not extend the classes of this repository.
            (Ty::Ext(_, _), Ty::Inst(_, _)) => Tri::No,
            (Ty::Ext(a, given), Ty::Ext(b, wanted)) => match self.library_subtype(a, b) {
                Tri::Yes => self.library_arguments_fit(a, given, b, wanted),
                other => other,
            },
            (Ty::Ext(name, _), Ty::Fun(_)) => {
                if std_lib::supertypes(std_lib::canonical(name)).is_some() {
                    Tri::No
                } else {
                    Tri::Maybe
                }
            }
            _ => Tri::Maybe,
        }
    }

    /// Do the type arguments of a value fit those asked for, the class
    /// being the same? `class` names a library class, whose variance the
    /// tables know.
    fn arguments_fit(&self, class: Option<&str>, given: &[Ty], wanted: &[Ty]) -> Tri {
        let mut answer = Tri::Yes;
        for index in 0..given.len().max(wanted.len()) {
            let g = given.get(index).unwrap_or(&Ty::Unknown);
            let w = wanted.get(index).unwrap_or(&Ty::Unknown);
            let covariant = class.is_some_and(|c| std_lib::covariant(c, index));
            answer = answer.and(self.argument_fits(g, w, covariant));
            if answer == Tri::No {
                break;
            }
        }
        answer
    }

    /// One type argument against the one asked for. The same type fits and
    /// an unrelated one does not; a narrower one fits where the parameter
    /// is declared `out`, and may fit where no declaration was read.
    fn argument_fits(&self, given: &Ty, wanted: &Ty, covariant: bool) -> Tri {
        if matches!(wanted, Ty::Param(_, bounds) if bounds.is_empty())
            || matches!(given, Ty::Param(name, _) if name == INFERRED)
            || given == wanted
        {
            return Tri::Yes;
        }
        if given.is_unknown() || wanted.is_unknown() {
            return Tri::Maybe;
        }
        match (
            self.compatible(given, wanted),
            self.compatible(wanted, given),
        ) {
            (Tri::No, Tri::No) => Tri::No,
            (Tri::Yes, _) if covariant => Tri::Yes,
            _ => Tri::Maybe,
        }
    }

    /// The type arguments of a library type against those of the library
    /// type it is passed as.
    fn library_arguments_fit(&self, a: &str, given: &[Ty], b: &str, wanted: &[Ty]) -> Tri {
        let (a, b) = (std_lib::canonical(a), std_lib::canonical(b));
        if a == b || (std_lib::is_map(a) && std_lib::is_map(b)) {
            return self.arguments_fit(Some(b), given, wanted);
        }
        // A collection passed as one of another kind: its elements.
        match (std_lib::element_argument(a), std_lib::element_argument(b)) {
            (Some(i), Some(j)) => self.argument_fits(
                given.get(i).unwrap_or(&Ty::Unknown),
                wanted.get(j).unwrap_or(&Ty::Unknown),
                std_lib::covariant(b, j),
            ),
            _ => Tri::Yes,
        }
    }

    // ------------------------------------------------------------------
    // Overloads
    // ------------------------------------------------------------------

    /// Can `function` be called with the arguments of `site`? `Maybe` when
    /// some argument's type could not be compared.
    fn applicable(&self, params: &[Param], owner: SymId, args: &[Arg], given: &[Ty]) -> Tri {
        let mut assigned = vec![false; params.len()];
        let mut answer = Tri::Yes;
        let mut next = 0;
        let mut named_seen = false;
        let owner_ctx = self.ctx_of(owner);
        for (arg, given) in args.iter().zip(given) {
            let index = if arg.trailing {
                match params.len().checked_sub(1) {
                    Some(last) => last,
                    None => return Tri::No,
                }
            } else if let Some(name) = arg.name {
                named_seen = true;
                match params.iter().position(|p| plain(p.name) == plain(name)) {
                    Some(index) => index,
                    None => return Tri::No,
                }
            } else {
                if named_seen && !params.iter().any(|p| p.vararg) {
                    // A positional argument after a named one takes the
                    // next free place.
                    next = assigned.iter().position(|a| !a).unwrap_or(params.len());
                }
                if next >= params.len() {
                    return Tri::No;
                }
                let index = next;
                if !params[index].vararg {
                    next += 1;
                }
                index
            };
            let param = &params[index];
            if assigned[index] && !param.vararg {
                return Tri::No;
            }
            assigned[index] = true;
            let wanted = self.eval(param.ty, owner_ctx);
            let fits = if arg.spread {
                // `*array` fills a `vararg`.
                if param.vararg {
                    Tri::Maybe
                } else {
                    Tri::No
                }
            } else {
                self.compatible(given, &wanted)
            };
            answer = answer.and(fits);
            if answer == Tri::No {
                return Tri::No;
            }
        }
        for (param, assigned) in params.iter().zip(&assigned) {
            if !assigned && !param.has_default && !param.vararg {
                return Tri::No;
            }
        }
        answer
    }

    /// The parameter lists a call of `sym` can use: a function's own, or
    /// those of a class's constructors.
    fn signatures(&self, sym: SymId) -> Vec<(SymId, Vec<Param<'_>>)> {
        let s = &self.m.symbols[sym];
        if !s.kind.is_type() {
            return vec![(sym, s.facts.params.iter().filter_map(param_of).collect())];
        }
        // The primary constructor; a class written without one is taken to
        // have one without parameters.
        let mut out = vec![(sym, s.facts.params.iter().filter_map(param_of).collect())];
        let secondary = self
            .children_named(sym, "constructor")
            .iter()
            .copied()
            .filter(|&c| self.is_function(c));
        for constructor in secondary {
            let params = &self.m.symbols[constructor].facts.params;
            out.push((constructor, params.iter().filter_map(param_of).collect()));
        }
        out
    }

    /// The types of the arguments of a call, as far as they can be read.
    fn given_types(&self, args: &[Arg], ctx: Ctx) -> Vec<Ty> {
        args.iter()
            .map(|arg| {
                if arg.lambda {
                    Ty::function(Ty::Unknown)
                } else {
                    self.eval(arg.ty, ctx)
                }
            })
            .collect()
    }

    /// Is this constructor `private` or `protected`, and the code at `ctx`
    /// written outside the class? Then a call there is not a call of it.
    fn constructor_hidden(&self, owner: SymId, class: SymId, ctx: Ctx) -> bool {
        if !self.m.symbols[class].kind.is_type() {
            return false;
        }
        let hidden = if owner == class {
            self.m.symbols[class]
                .decorators
                .iter()
                .any(|d| d.starts_with(CONSTRUCTOR))
        } else {
            self.has(owner, "private") || self.has(owner, "protected")
        };
        if !hidden {
            return false;
        }
        let home = |sym: SymId| self.expect_of.get(&sym).copied().unwrap_or(sym);
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if home(sym) == home(class) {
                return false;
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        true
    }

    /// The best fit among the parameter lists of `candidate` that code at
    /// `ctx` may call.
    fn signature_fit(&self, candidate: SymId, args: &[Arg], given: &[Ty], ctx: Ctx) -> Tri {
        let mut best = Tri::No;
        for (owner, params) in self.signatures(candidate) {
            if self.constructor_hidden(owner, candidate, ctx) {
                continue;
            }
            match self.applicable(&params, owner, args, given) {
                Tri::Yes => return Tri::Yes,
                Tri::Maybe => best = Tri::Maybe,
                Tri::No => {}
            }
        }
        best
    }

    /// `invoke` of the object a class name stands for when it is called
    /// and not constructed: the object itself, or the companion.
    fn invoke_of(&self, class: SymId) -> Vec<SymId> {
        let holder = if self.is_object(class) {
            Some(class)
        } else {
            self.companion(class)
        };
        holder
            .map(|h| self.member_functions(h, "invoke", false))
            .unwrap_or_default()
    }

    /// Can a call with these arguments be a call of `candidate`?
    fn candidate_fit(
        &self,
        candidate: SymId,
        site: &Site,
        args: &[Arg],
        given: &[Ty],
        ctx: Ctx,
    ) -> Tri {
        let s = &self.m.symbols[candidate];
        // `f<T>(…)` needs an `f` with one type parameter.
        if !site.type_args.is_empty()
            && self.type_parameter_count(candidate) != site.type_args.len()
        {
            return Tri::No;
        }
        if !s.kind.is_type() {
            return self.signature_fit(candidate, args, given, ctx);
        }
        // `Name(…)` constructs a class; of an interface or an object, or of
        // a class whose constructors do not take the call, it is `invoke`.
        // Which of the two is for `construct` to say.
        let from_lambda = matches!(site.args, [only] if arg_of(only).lambda);
        if s.kind == Kind::Interface && self.has(candidate, "fun") && from_lambda {
            return Tri::Maybe;
        }
        let constructed = if s.kind == Kind::Interface || self.is_object(candidate) {
            Tri::No
        } else {
            self.signature_fit(candidate, args, given, ctx)
        };
        if constructed == Tri::No
            && (self.aliased.contains(&candidate)
                || !matches!(
                    self.choose(&self.invoke_of(candidate), site, ctx),
                    Choice::None
                ))
        {
            return Tri::Maybe;
        }
        constructed
    }

    /// Choose among candidates by the arguments of the call.
    fn choose(&self, candidates: &[SymId], site: &Site, ctx: Ctx) -> Choice {
        let args: Vec<Arg> = site.args.iter().map(arg_of).collect();
        let given = self.given_types(&args, ctx);
        let mut fitting: Vec<(SymId, Tri)> = Vec::new();
        for &candidate in candidates {
            let fit = self.candidate_fit(candidate, site, &args, &given, ctx);
            if fit != Tri::No && !fitting.iter().any(|(c, _)| *c == candidate) {
                fitting.push((candidate, fit));
            }
        }
        match fitting.as_slice() {
            [] => Choice::None,
            [(one, fit)] => Choice::One(*one, *fit == Tri::Yes),
            _ => {
                // Code that compiles has one most specific overload among
                // those that take the arguments. One is known to be it when
                // it takes the arguments for certain and, against every
                // other, is the narrower or cannot be the wider.
                // Two that ask the same of every argument take the call
                // together or not at all: there the language's order of
                // preference decides, whatever the arguments are.
                let winner = fitting.iter().find(|(candidate, fit)| {
                    fitting.iter().all(|(other, _)| {
                        other == candidate
                            || self.preferred_of_equals(*candidate, *other, &args)
                            || (*fit == Tri::Yes
                                && (self.more_specific(*candidate, *other, &args, &given)
                                    == Tri::Yes
                                    || !self.may_be_narrower(*other, *candidate, &args)))
                    })
                });
                match winner {
                    Some((winner, fit)) => Choice::One(*winner, *fit == Tri::Yes),
                    None => Choice::Several(fitting.into_iter().map(|(c, _)| c).collect()),
                }
            }
        }
    }

    /// The same class with the same type arguments.
    fn same_type(&self, a: &Ty, b: &Ty) -> bool {
        self.same_class(a, b)
            && match (a, b) {
                (Ty::Inst(_, x), Ty::Inst(_, y)) | (Ty::Ext(_, x), Ty::Ext(_, y)) => x == y,
                _ => false,
            }
    }

    /// Does `a` ask no more of each argument than `b` does: the same type,
    /// or a narrower one?
    fn no_wider(&self, a: SymId, b: SymId, args: &[Arg]) -> bool {
        let (a_signatures, b_signatures) = (self.signatures(a), self.signatures(b));
        let ([(a_owner, a_params)], [(b_owner, b_params)]) =
            (a_signatures.as_slice(), b_signatures.as_slice())
        else {
            return false;
        };
        let a_placed = self.placed(a_params, args);
        let b_placed = self.placed(b_params, args);
        a_placed.iter().zip(&b_placed).all(|(pa, pb)| {
            let (Some(pa), Some(pb)) = (pa, pb) else {
                return false;
            };
            let ta = self.eval(pa.ty, self.ctx_of(*a_owner));
            let tb = self.eval(pb.ty, self.ctx_of(*b_owner));
            ta == tb || self.compatible(&ta, &tb) == Tri::Yes
        })
    }

    /// Two types of the same class, whatever their type arguments.
    fn same_class(&self, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Inst(x, _), Ty::Inst(y, _)) => {
                self.expect_of.get(x).unwrap_or(x) == self.expect_of.get(y).unwrap_or(y)
            }
            (Ty::Ext(x, _), Ty::Ext(y, _)) => std_lib::canonical(x) == std_lib::canonical(y),
            _ => false,
        }
    }

    /// How many type arguments a call of `sym` can state.
    fn type_parameter_count(&self, sym: SymId) -> usize {
        self.m.symbols[sym].facts.type_params.len()
    }

    /// The parameter each argument of a call goes to.
    fn placed<'p, 'q>(&self, params: &'p [Param<'q>], args: &[Arg]) -> Vec<Option<&'p Param<'q>>> {
        let mut next = 0;
        args.iter()
            .map(|arg| {
                if arg.trailing {
                    params.last()
                } else if let Some(name) = arg.name {
                    params.iter().find(|p| plain(p.name) == plain(name))
                } else {
                    let param = params.get(next);
                    if param.is_some_and(|p| !p.vararg) {
                        next += 1;
                    }
                    param
                }
            })
            .collect()
    }

    /// Could `b` be the more specific of the two for these arguments?
    /// Not when one of its parameters takes values that `a`'s does not.
    fn may_be_narrower(&self, b: SymId, a: SymId, args: &[Arg]) -> bool {
        let (a_signatures, b_signatures) = (self.signatures(a), self.signatures(b));
        let ([(a_owner, a_params)], [(b_owner, b_params)]) =
            (a_signatures.as_slice(), b_signatures.as_slice())
        else {
            return true;
        };
        let a_placed = self.placed(a_params, args);
        let b_placed = self.placed(b_params, args);
        for (pa, pb) in a_placed.iter().zip(&b_placed) {
            let (Some(pa), Some(pb)) = (pa, pb) else {
                return true;
            };
            let ta = self.eval(pa.ty, self.ctx_of(*a_owner));
            let tb = self.eval(pb.ty, self.ctx_of(*b_owner));
            if self.compatible(&tb, &ta) == Tri::No {
                return false;
            }
        }
        true
    }

    /// Is `a` a strictly better match than `b` for these arguments? Each of
    /// its parameters must accept no more than the other's, and something
    /// must tell them apart.
    fn more_specific(&self, a: SymId, b: SymId, args: &[Arg], given: &[Ty]) -> Tri {
        let (a_signatures, b_signatures) = (self.signatures(a), self.signatures(b));
        let ([(a_owner, a_params)], [(b_owner, b_params)]) =
            (a_signatures.as_slice(), b_signatures.as_slice())
        else {
            return Tri::Maybe;
        };
        let a_placed = self.placed(a_params, args);
        let b_placed = self.placed(b_params, args);
        let mut narrower = false;
        for ((given, pa), pb) in given.iter().zip(&a_placed).zip(&b_placed) {
            let (Some(pa), Some(pb)) = (pa, pb) else {
                return Tri::Maybe;
            };
            let ta = self.eval(pa.ty, self.ctx_of(*a_owner));
            let tb = self.eval(pb.ty, self.ctx_of(*b_owner));
            if ta == tb {
                continue;
            }
            // An argument that may be null says nothing about `T` against
            // `T?`: a null check may have narrowed it.
            if ta.strip() == tb.strip() {
                let certain = !matches!(given, Ty::Nullable(_) | Ty::Unknown | Ty::Null)
                    && !matches!(given, Ty::Param(_, _));
                if matches!(tb, Ty::Nullable(_)) && certain {
                    narrower = true;
                    continue;
                }
                return Tri::Maybe;
            }
            if matches!(ta, Ty::Param(_, _)) || matches!(tb, Ty::Param(_, _)) {
                return Tri::Maybe;
            }
            // A parameter of exactly the argument's type accepts no more
            // than any other parameter the argument fits.
            let may_be_null = matches!(given, Ty::Nullable(_)) && !matches!(ta, Ty::Nullable(_));
            let exact = match given.strip() {
                Ty::Both(parts) => parts.first().map(Ty::strip),
                other => Some(other),
            };
            if !may_be_null && exact.is_some_and(|exact| self.same_type(ta.strip(), exact)) {
                narrower = true;
                continue;
            }
            match (self.compatible(&ta, &tb), self.compatible(&tb, &ta)) {
                (Tri::Yes, Tri::No) => narrower = true,
                _ => return Tri::Maybe,
            }
        }
        if narrower {
            return Tri::Yes;
        }
        self.preferred(a, b, a_params, b_params, &a_placed, &b_placed)
    }

    /// Do `a` and `b` ask the same of every argument, `a` being the one
    /// the language then prefers?
    fn preferred_of_equals(&self, a: SymId, b: SymId, args: &[Arg]) -> bool {
        let (a_signatures, b_signatures) = (self.signatures(a), self.signatures(b));
        let ([(a_owner, a_params)], [(b_owner, b_params)]) =
            (a_signatures.as_slice(), b_signatures.as_slice())
        else {
            return false;
        };
        let a_placed = self.placed(a_params, args);
        let b_placed = self.placed(b_params, args);
        let same = a_placed.iter().zip(&b_placed).all(|(pa, pb)| {
            let (Some(pa), Some(pb)) = (pa, pb) else {
                return false;
            };
            pa.vararg == pb.vararg
                && self.eval(pa.ty, self.ctx_of(*a_owner))
                    == self.eval(pb.ty, self.ctx_of(*b_owner))
        });
        same && self.preferred(a, b, a_params, b_params, &a_placed, &b_placed) == Tri::Yes
    }

    /// Between two overloads that ask the same of the arguments: a
    /// function without type parameters wins over one with them; then the
    /// one that falls back on fewer default values; then one without a
    /// `vararg` parameter.
    fn preferred(
        &self,
        a: SymId,
        b: SymId,
        a_params: &[Param],
        b_params: &[Param],
        a_placed: &[Option<&Param>],
        b_placed: &[Option<&Param>],
    ) -> Tri {
        let generic = |sym: SymId| !self.m.symbols[sym].facts.type_params.is_empty();
        match (generic(a), generic(b)) {
            (false, true) => return Tri::Yes,
            (true, false) => return Tri::Maybe,
            _ => {}
        }
        let defaults_used = |params: &[Param], placed: &[Option<&Param>]| {
            params
                .iter()
                .filter(|p| !p.vararg && !placed.iter().flatten().any(|q| q.name == p.name))
                .count()
        };
        let (used_a, used_b) = (
            defaults_used(a_params, a_placed),
            defaults_used(b_params, b_placed),
        );
        if used_a != used_b {
            return if used_a < used_b {
                Tri::Yes
            } else {
                Tri::Maybe
            };
        }
        let variadic = |params: &[Param]| params.iter().any(|p| p.vararg);
        match (variadic(a_params), variadic(b_params)) {
            (false, true) => Tri::Yes,
            _ => Tri::Maybe,
        }
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn decide(&self, site: &Site, ctx: Ctx) -> Outcome {
        self.decide_typed(site, ctx).0
    }

    /// The verdict on a call, with the type of its receiver when it is
    /// written on a value.
    fn decide_typed(&self, site: &Site, ctx: Ctx) -> (Outcome, Option<Ty>) {
        if ctx.depth > MAX_DEPTH {
            let outcome = Outcome::Unknown {
                candidates: Vec::new(),
                why: "the expression nests too deeply to follow".to_string(),
            };
            return (outcome, None);
        }
        let ctx = ctx.deeper();
        match site.form {
            CallForm::Method => {
                let receiver = self.eval(site.receiver, ctx);
                let outcome = self.method_on(&receiver, site, ctx);
                (outcome, Some(receiver))
            }
            _ => (self.bare(site, ctx), None),
        }
    }

    /// Same-named definitions to list with a call that stays unlinked.
    fn same_named(&self, name: &str) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .callables
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| self.is_function(s))
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(MAX_CANDIDATES);
        out
    }

    /// Does the repository define a function or class of this name at all,
    /// in any language?
    fn defined(&self, name: &str) -> bool {
        self.callables.contains_key(name)
            || self.other_names.contains(name)
            || self.unread_names.contains(name)
    }

    /// Could `name`, written in this file, be a function or class of the
    /// repository? It is one's own name, or an import renames one to it.
    fn named_here(&self, name: &str, file: FileIdx) -> bool {
        self.defined(name)
            || self
                .imports
                .get(&file)
                .and_then(|i| i.get(name))
                .is_some_and(|targets| targets.iter().any(|t| !self.path_is_external(t)))
    }

    fn choice_outcome(
        &self,
        choice: Choice,
        label: impl Fn(SymId) -> Label,
        why: impl Fn(SymId) -> String,
        name: &str,
    ) -> Option<(Outcome, bool)> {
        match choice {
            Choice::One(target, certain) => Some((
                Outcome::Linked {
                    target,
                    label: label(target),
                    why: why(target),
                },
                certain,
            )),
            Choice::Several(candidates) => Some((
                Outcome::Ambiguous {
                    candidates,
                    why: format!("several overloads of `{name}` accept these arguments"),
                },
                true,
            )),
            Choice::None => None,
        }
    }

    /// A link that rests on arguments that only may fit stands when
    /// nothing else can take the call. `other` is what else can.
    fn unless(&self, tentative: Outcome, other: Option<Outcome>, name: &str) -> Outcome {
        let Outcome::Linked { target, .. } = &tentative else {
            return tentative;
        };
        let mut candidates = vec![*target];
        let add = |more: Vec<SymId>, candidates: &mut Vec<SymId>| {
            for sym in more {
                if !candidates.contains(&sym) {
                    candidates.push(sym);
                }
            }
        };
        let which = format!("the arguments do not tell which `{name}` in scope is called");
        match other {
            None => tentative,
            Some(Outcome::Linked { target: again, .. }) if again == *target => tentative,
            Some(Outcome::Linked {
                target: another, ..
            }) => {
                add(vec![another], &mut candidates);
                Outcome::Ambiguous {
                    candidates,
                    why: which,
                }
            }
            Some(Outcome::Ambiguous {
                candidates: more, ..
            }) => {
                add(more, &mut candidates);
                Outcome::Ambiguous {
                    candidates,
                    why: which,
                }
            }
            Some(Outcome::Unknown {
                candidates: more,
                why,
            }) => {
                add(more, &mut candidates);
                Outcome::Unknown { candidates, why }
            }
            Some(Outcome::External { .. } | Outcome::Local { .. }) => Outcome::Unknown {
                candidates,
                why: format!("`{name}` may be the repository's or not: the arguments do not tell"),
            },
        }
    }

    /// The answer of one more scope for a bare call, going outwards. `held`
    /// keeps a link that only may fit until the scopes further out have
    /// answered. `Some` when the call is decided.
    fn next_scope(
        &self,
        held: &mut Option<Outcome>,
        outcome: Outcome,
        certain: bool,
        name: &str,
    ) -> Option<Outcome> {
        match held.take() {
            None if certain || !matches!(outcome, Outcome::Linked { .. }) => Some(outcome),
            None => {
                *held = Some(outcome);
                None
            }
            Some(tentative) => {
                let merged = self.unless(tentative, Some(outcome), name);
                if matches!(merged, Outcome::Linked { .. }) {
                    // The same definition, seen again from further out.
                    *held = Some(merged);
                    None
                } else {
                    Some(merged)
                }
            }
        }
    }

    /// Extension functions of the repository, visible in the file, that
    /// can be called on a value of `receiver`, each with the scope it is
    /// found in (0: an enclosing class, then explicit imports, the
    /// package, star imports) and whether it takes the value for certain.
    fn extensions_for(&self, receiver: &Ty, name: &str, ctx: Ctx) -> Vec<(SymId, u8, Tri)> {
        let mut visible: Vec<(SymId, u8)> = Vec::new();
        // Extensions declared as members of the enclosing classes.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_classlike(sym) {
                for &class in self.linearise(sym).iter() {
                    visible.extend(self.children_named(class, name).iter().map(|&s| (s, 0)));
                }
                if let Some(companion) = self.companion(sym) {
                    visible.extend(self.children_named(companion, name).iter().map(|&s| (s, 0)));
                }
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        visible.extend(
            self.visible_top_level(name, ctx.file)
                .into_iter()
                .map(|(sym, _, level)| (sym, level + 1)),
        );
        let mut out: Vec<(SymId, u8, Tri)> = Vec::new();
        for (sym, level) in visible {
            let s = &self.m.symbols[sym];
            if !self.is_function(sym) || !s.facts.has_receiver {
                continue;
            }
            let Some(owner) = &s.facts.owner else {
                continue;
            };
            let wanted = self.eval(owner, self.ctx_of(sym));
            let fits = match (receiver, &wanted) {
                // `fun T?.f()` takes any value; `fun T.f()` wants one that
                // is not null, which a safe call or a check provides.
                (Ty::Nullable(inner), wanted) => self.compatible(inner, wanted.strip()),
                (receiver, wanted) => self.compatible(receiver, wanted.strip()),
            };
            if fits != Tri::No && !out.iter().any(|(seen, _, _)| *seen == sym) {
                out.push((sym, level, fits));
            }
        }
        out
    }

    /// Among extensions that all apply, the ones declared for the most
    /// specific receiver.
    fn narrowest_receiver(&self, extensions: Vec<SymId>) -> Vec<SymId> {
        if extensions.len() < 2 {
            return extensions;
        }
        let types: Vec<Ty> = extensions
            .iter()
            .map(|&e| match &self.m.symbols[e].facts.owner {
                Some(owner) => self.eval(owner, self.ctx_of(e)).strip().clone(),
                None => Ty::Unknown,
            })
            .collect();
        let best: Vec<SymId> = extensions
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                types.iter().enumerate().all(|(j, other)| {
                    *i == j
                        || types[*i] == *other
                        || (self.compatible(&types[*i], other) == Tri::Yes
                            && self.compatible(other, &types[*i]) == Tri::No)
                })
            })
            .map(|(_, e)| *e)
            .collect();
        if best.is_empty() {
            extensions
        } else {
            best
        }
    }

    /// Is `name` a function the compiler writes for this class: `copy` of
    /// a data class, `values` of an enum? It is the repository's, but no
    /// line defines it.
    fn generated(&self, class: SymId, name: &str, on_instance: bool) -> bool {
        let component = name
            .strip_prefix("component")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let by_data = on_instance
            && self.has(class, "data")
            && (component || matches!(name, "copy" | "toString" | "equals" | "hashCode"));
        let by_enum = !on_instance
            && self.m.symbols[class].kind == Kind::Enum
            && matches!(name, "values" | "valueOf");
        (by_data || by_enum) && self.children_named(class, name).is_empty()
    }

    fn generated_outcome(&self, class: SymId, name: &str) -> Outcome {
        Outcome::Unknown {
            candidates: Vec::new(),
            why: format!(
                "the compiler writes `{name}` for `{}`; no line defines it",
                self.m.symbols[class].name
            ),
        }
    }

    /// Extension functions of the repository named `name` that could take
    /// a value of this type, wherever they are declared.
    fn extensions_anywhere(&self, receiver: &Ty, name: &str) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .extensions
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&sym| {
                let s = &self.m.symbols[sym];
                let Some(owner) = &s.facts.owner else {
                    return false;
                };
                let wanted = self.eval(owner, self.ctx_of(sym));
                self.is_function(sym)
                    && self.compatible(receiver.strip(), wanted.strip()) != Tri::No
            })
            .collect();
        out.truncate(MAX_CANDIDATES);
        out
    }

    /// A call that is no member's and no visible extension's: a library
    /// function, unless the repository declares an extension it could be.
    fn outside_or_unseen(&self, receiver: &Ty, name: &str, why: String) -> Outcome {
        if self.unread_names.contains(name) {
            return Outcome::Unknown {
                candidates: Vec::new(),
                why: format!("a definition of `{name}` is in text that could not be read"),
            };
        }
        let elsewhere = self.extensions_anywhere(receiver, name);
        if elsewhere.is_empty() {
            return Outcome::External { why };
        }
        Outcome::Unknown {
            candidates: elsewhere,
            why: format!("an extension `{name}` of the repository is not in scope here"),
        }
    }

    /// A call written `receiver.name(…)`.
    fn method_on(&self, receiver: &Ty, site: &Site, ctx: Ctx) -> Outcome {
        let name = plain(site.name);
        match receiver.strip() {
            Ty::Inst(class, _) => {
                if let Some(&owner) = self
                    .linearise(*class)
                    .iter()
                    .find(|&&c| self.generated(c, name, true))
                {
                    if self.member_functions(*class, name, false).is_empty() {
                        return self.generated_outcome(owner, name);
                    }
                }
            }
            Ty::Class(class) if self.generated(*class, name, false) => {
                return self.generated_outcome(*class, name);
            }
            _ => {}
        }
        if !self.named_here(name, ctx.file) {
            // A property holding a function, called.
            if let Ty::Inst(class, _) = receiver.strip() {
                if let Some(property) = self.member_property(*class, name) {
                    let held = self.symbol_type(property);
                    if self.is_callable_value(&held) {
                        return self.call_of_value(&held, name, site, ctx);
                    }
                }
            }
            return Outcome::External {
                why: format!("the repository defines no `{name}`"),
            };
        }
        let via_type = |target: SymId| {
            let owner = self.m.symbols[target]
                .parent
                .map(|p| self.m.symbols[p].name.clone())
                .unwrap_or_default();
            format!("method `{name}` of `{owner}`")
        };
        match receiver {
            // A value that may be null, called without `?.`: a check the
            // parser did not see made it not null, or the call is of an
            // extension that takes null.
            Ty::Nullable(inner) if !matches!(**inner, Ty::Unknown) => {
                match self.method_on(inner, site, ctx) {
                    // The library has these for `Any?`: on a value that may
                    // be null they are called, not the member.
                    Outcome::Linked { target, .. }
                        if site.args.is_empty() && matches!(name, "toString" | "hashCode") =>
                    {
                        Outcome::Unknown {
                            candidates: vec![target],
                            why: format!(
                                "the value may be null here, and then `{name}` is the library's"
                            ),
                        }
                    }
                    other => other,
                }
            }
            Ty::Inst(class, _) | Ty::Super(class) => {
                let skip_own = matches!(receiver, Ty::Super(_));
                let members = self.member_functions(*class, name, skip_own);
                let instance = match receiver {
                    Ty::Inst(_, args) => Ty::Inst(*class, args.clone()),
                    _ => Ty::Inst(*class, Vec::new()),
                };
                match self.choice_outcome(
                    self.choose(&members, site, ctx),
                    |_| Label::ReceiverType,
                    via_type,
                    name,
                ) {
                    Some((outcome, true)) => return outcome,
                    // A member that only may take the arguments: an
                    // extension may take them instead.
                    Some((tentative, false)) => {
                        let other = self.extension_call(&instance, site, ctx).map(|(o, _)| o);
                        return self.unless(tentative, other, name);
                    }
                    None => {}
                }
                // A property holding a function, called.
                if !skip_own {
                    if let Some(property) = self.member_property(*class, name) {
                        let held = self.symbol_type(property);
                        if self.is_callable_value(&held) {
                            return self.call_of_value(&held, name, site, ctx);
                        }
                    }
                }
                if let Some((outcome, _)) = self.extension_call(&instance, site, ctx) {
                    return outcome;
                }
                let (external, unreadable) = self.outside_supertypes(*class);
                let class_name = &self.m.symbols[*class].name;
                if unreadable {
                    Outcome::Unknown {
                        candidates: self.same_named(name),
                        why: format!("a supertype of `{class_name}` could not be read"),
                    }
                } else if !members.is_empty() {
                    Outcome::Unknown {
                        candidates: members,
                        why: format!("no `{name}` of `{class_name}` accepts these arguments"),
                    }
                } else {
                    let _ = external;
                    self.outside_or_unseen(
                        &instance,
                        name,
                        format!(
                            "`{class_name}` and the classes it extends in the repository define no `{name}`"
                        ),
                    )
                }
            }
            Ty::Class(class) => {
                // `Outer.Nested(…)` constructs; `Type.f()` is the companion's.
                let nested: Vec<SymId> = self
                    .children_named(*class, name)
                    .iter()
                    .copied()
                    .filter(|&s| self.m.symbols[s].kind.is_type())
                    .collect();
                if let [nested] = nested.as_slice() {
                    return self.construct(*nested, site, ctx, Label::Qualified).0;
                }
                if let Some(companion) = self.companion(*class) {
                    let members = self.member_functions(companion, name, false);
                    let on_companion = Ty::Inst(companion, Vec::new());
                    match self.choice_outcome(
                        self.choose(&members, site, ctx),
                        |_| Label::Qualified,
                        |t| format!("{} of the companion object", self.describe(t)),
                        name,
                    ) {
                        Some((outcome, true)) => return outcome,
                        Some((tentative, false)) => {
                            let other = self
                                .extension_call(&on_companion, site, ctx)
                                .map(|(o, _)| o);
                            return self.unless(tentative, other, name);
                        }
                        None => {}
                    }
                    if let Some((outcome, _)) = self.extension_call(&on_companion, site, ctx) {
                        return outcome;
                    }
                }
                let class_name = &self.m.symbols[*class].name;
                Outcome::Unknown {
                    candidates: self.same_named(name),
                    why: format!("`{class_name}` has no companion member `{name}`"),
                }
            }
            Ty::Package(package) => {
                if !self.is_repo_package_prefix(package) {
                    return Outcome::External {
                        why: format!("package `{package}` is outside the repository"),
                    };
                }
                let found: Vec<SymId> = self
                    .top
                    .get(package)
                    .and_then(|t| t.get(name))
                    .map(|syms| {
                        syms.iter()
                            .copied()
                            .filter(|&s| {
                                (self.is_function(s) && !self.m.symbols[s].facts.has_receiver)
                                    || self.m.symbols[s].kind.is_type()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                match self.choice_outcome(
                    self.choose(&found, site, ctx),
                    |_| Label::Qualified,
                    |t| format!("{} of package `{package}`", self.describe(t)),
                    name,
                ) {
                    Some((outcome, _)) => outcome,
                    None => Outcome::Unknown {
                        candidates: found,
                        why: format!("package `{package}` has no `{name}` for these arguments"),
                    },
                }
            }
            Ty::Ext(qualified, _) => {
                // A member comes before any extension.
                if std_lib::declares(qualified, name) {
                    return Outcome::External {
                        why: format!("`{name}` is a member of `{qualified}`"),
                    };
                }
                if let Some((outcome, _)) = self.extension_call(receiver, site, ctx) {
                    return outcome;
                }
                self.outside_or_unseen(
                    receiver,
                    name,
                    format!("`{qualified}` is defined outside the repository"),
                )
            }
            Ty::Both(parts) => {
                let mut fallback = None;
                for part in parts {
                    match self.method_on(part, site, ctx) {
                        linked @ Outcome::Linked { .. } => return linked,
                        ambiguous @ Outcome::Ambiguous { .. } => return ambiguous,
                        other => {
                            // Not external unless every part says so.
                            let weaker = matches!(other, Outcome::Unknown { .. });
                            if fallback.is_none() || weaker {
                                fallback = Some(other);
                            }
                        }
                    }
                }
                fallback.unwrap_or(Outcome::Unknown {
                    candidates: self.same_named(name),
                    why: "the receiver's type is not known".to_string(),
                })
            }
            Ty::Param(parameter, bounds) => {
                for bound in bounds {
                    if let linked @ Outcome::Linked { .. } = self.method_on(bound, site, ctx) {
                        return linked;
                    }
                }
                if let Some((outcome, _)) = self.extension_call(receiver, site, ctx) {
                    return outcome;
                }
                Outcome::Unknown {
                    candidates: self.same_named(name),
                    why: format!("the receiver is of type parameter `{parameter}`"),
                }
            }
            Ty::Fun(_) | Ty::IntLit | Ty::Null => {
                if let Some((outcome, _)) = self.extension_call(receiver, site, ctx) {
                    return outcome;
                }
                self.outside_or_unseen(
                    receiver,
                    name,
                    format!("`{name}` of {}", self.describe_type(receiver)),
                )
            }
            Ty::Nullable(_) | Ty::Unknown => Outcome::Unknown {
                candidates: self.same_named(name),
                why: "the receiver's type is not known".to_string(),
            },
        }
    }

    /// A call of an extension function of the repository on `receiver`,
    /// and whether the arguments fit it for certain. `None` when none can
    /// apply.
    fn extension_call(&self, receiver: &Ty, site: &Site, ctx: Ctx) -> Option<(Outcome, bool)> {
        let name = plain(site.name);
        let found = self.extensions_for(receiver, name, ctx);
        let args: Vec<Arg> = site.args.iter().map(arg_of).collect();
        // The first scope with an extension that takes the call decides.
        for level in 0..=3u8 {
            let at = |fit: Tri| -> Vec<SymId> {
                found
                    .iter()
                    .filter(|(_, l, f)| *l == level && *f == fit)
                    .map(|(sym, _, _)| *sym)
                    .collect()
            };
            let (certain, possible) = (at(Tri::Yes), at(Tri::Maybe));
            // Extensions whose receiver type could not be compared with
            // the value's: one of them may be the better match.
            let mut uncertain = match self.choose(&possible, site, ctx) {
                Choice::None => Vec::new(),
                Choice::One(one, _) => vec![one],
                Choice::Several(several) => several,
            };
            let choice = self.choose(&self.narrowest_receiver(certain), site, ctx);
            if uncertain.is_empty() {
                let outcome = self.choice_outcome(
                    choice,
                    |_| Label::ReceiverType,
                    |t| {
                        format!(
                            "extension {} for {}",
                            self.describe(t),
                            self.describe_type(receiver)
                        )
                    },
                    name,
                );
                if outcome.is_some() {
                    return outcome;
                }
                continue;
            }
            match choice {
                // An extension declared for exactly the value's type is as
                // narrow as any that takes the value.
                Choice::One(one, true)
                    if self.declared_for(one, receiver)
                        && uncertain.iter().all(|u| self.no_wider(one, *u, &args)) =>
                {
                    return Some((
                        Outcome::Linked {
                            target: one,
                            label: Label::ReceiverType,
                            why: format!(
                                "extension {} is declared for exactly {}",
                                self.describe(one),
                                self.describe_type(receiver)
                            ),
                        },
                        true,
                    ));
                }
                Choice::One(one, _) => uncertain.push(one),
                Choice::Several(several) => uncertain.extend(several),
                Choice::None => {}
            }
            return Some((
                Outcome::Unknown {
                    candidates: uncertain,
                    why: format!(
                        "which extension `{name}` applies to {} is not known",
                        self.describe_type(receiver)
                    ),
                },
                true,
            ));
        }
        None
    }

    /// Is the extension `sym` declared for the very class of `receiver`?
    fn declared_for(&self, sym: SymId, receiver: &Ty) -> bool {
        match &self.m.symbols[sym].facts.owner {
            Some(owner) => {
                let wanted = self.eval(owner, self.ctx_of(sym));
                self.same_class(receiver.strip(), wanted.strip())
            }
            None => false,
        }
    }

    /// Can a value of this type be called like a function?
    fn is_callable_value(&self, held: &Ty) -> bool {
        match held.strip() {
            Ty::Fun(_) => true,
            Ty::Inst(class, _) => !self.member_functions(*class, "invoke", false).is_empty(),
            _ => false,
        }
    }

    /// `Name(…)` where `Name` is a class: a constructor call, or `invoke`
    /// of what cannot be constructed. With it, whether the arguments fit
    /// for certain.
    fn construct(&self, class: SymId, site: &Site, ctx: Ctx, label: Label) -> (Outcome, bool) {
        let s = &self.m.symbols[class];
        if self.aliased.contains(&class) {
            let outcome = Outcome::Unknown {
                candidates: vec![class],
                why: format!("`{}` is an alias of another type on some platform", s.name),
            };
            return (outcome, true);
        }
        let label = match label {
            Label::Qualified | Label::Import => label,
            _ if s.file == ctx.file => Label::SameFile,
            other => other,
        };
        // `Handler { … }` makes an instance of a `fun interface`.
        let from_lambda = matches!(site.args, [only] if arg_of(only).lambda);
        if s.kind == Kind::Interface && self.has(class, "fun") && from_lambda {
            let outcome = Outcome::Linked {
                target: class,
                label,
                why: format!("a lambda made into the `fun interface` `{}`", s.name),
            };
            return (outcome, true);
        }
        let through_invoke = self.choose(&self.invoke_of(class), site, ctx);
        if self.is_object(class) || s.kind == Kind::Interface {
            return match through_invoke {
                Choice::One(target, certain) => (
                    Outcome::Linked {
                        target,
                        label: Label::ReceiverType,
                        why: format!("`invoke` of `{}`", s.name),
                    },
                    certain,
                ),
                Choice::Several(candidates) => (
                    Outcome::Ambiguous {
                        candidates,
                        why: format!("several `invoke` of `{}` accept these arguments", s.name),
                    },
                    true,
                ),
                Choice::None => (
                    Outcome::Unknown {
                        candidates: vec![class],
                        why: format!("`{}` has no constructor", s.name),
                    },
                    true,
                ),
            };
        }
        // A constructor that code here may call and that takes the
        // arguments is called; where none does, `invoke` of the companion.
        let args: Vec<Arg> = site.args.iter().map(arg_of).collect();
        let given = self.given_types(&args, ctx);
        let fit = self.signature_fit(class, &args, &given, ctx);
        let constructed = Outcome::Linked {
            target: class,
            label,
            why: format!("constructor of `{}`", s.name),
        };
        let either = |mut candidates: Vec<SymId>| {
            candidates.insert(0, class);
            Outcome::Ambiguous {
                candidates,
                why: format!(
                    "a constructor of `{}` or `invoke` of its companion: the arguments do not tell",
                    s.name
                ),
            }
        };
        match (fit, through_invoke) {
            (Tri::Yes, _) => (constructed, true),
            (_, Choice::None) => (constructed, false),
            (Tri::No, Choice::One(target, certain)) => (
                Outcome::Linked {
                    target,
                    label: Label::ReceiverType,
                    why: format!(
                        "`invoke` of the companion of `{}`: no constructor can be called here with these arguments",
                        s.name
                    ),
                },
                certain,
            ),
            (Tri::No, Choice::Several(candidates)) => (
                Outcome::Ambiguous {
                    candidates,
                    why: format!("several `invoke` of `{}` accept these arguments", s.name),
                },
                true,
            ),
            // A constructor comes before `invoke`: where every `invoke`
            // that may take the arguments asks at least what a constructor
            // asks, the constructor takes them too.
            (Tri::Maybe, Choice::One(target, _)) if self.no_wider(target, class, &args) => {
                (constructed, false)
            }
            (Tri::Maybe, Choice::Several(candidates))
                if candidates.iter().all(|c| self.no_wider(*c, class, &args)) =>
            {
                (constructed, false)
            }
            (Tri::Maybe, Choice::One(target, _)) => (either(vec![target]), true),
            (Tri::Maybe, Choice::Several(candidates)) => (either(candidates), true),
        }
    }

    /// A call of a value held by a variable or property.
    fn call_of_value(&self, held: &Ty, name: &str, site: &Site, ctx: Ctx) -> Outcome {
        match held.strip() {
            Ty::Fun(fun) => Outcome::Local {
                why: format!("`{name}` holds a function"),
                result: fun.result.clone(),
            },
            Ty::Inst(class, _) => {
                let invoke = self.member_functions(*class, "invoke", false);
                match self.choose(&invoke, site, ctx) {
                    Choice::One(target, _) => Outcome::Linked {
                        target,
                        label: Label::ReceiverType,
                        why: format!(
                            "`{name}` holds a `{}`, called through `invoke`",
                            self.m.symbols[*class].name
                        ),
                    },
                    _ => Outcome::Unknown {
                        candidates: invoke,
                        why: format!("`{name}` holds a value that is called"),
                    },
                }
            }
            _ => Outcome::Unknown {
                candidates: self.same_named(name),
                why: format!("`{name}` holds a value whose type is not known"),
            },
        }
    }

    /// A call written as a bare name.
    fn bare(&self, site: &Site, ctx: Ctx) -> Outcome {
        let name = plain(site.name);
        // A function declared in an enclosing body.
        if matches!(site.receiver, TypeExpr::Item { path } if path.first().is_some_and(|p| p == LOCAL_FN))
        {
            let mut current = ctx.sym;
            let mut guard = 0;
            while let Some(sym) = current {
                let local: Vec<SymId> = self
                    .children_named(sym, name)
                    .iter()
                    .copied()
                    .filter(|&s| self.m.symbols[s].kind == Kind::Function)
                    .collect();
                if !local.is_empty() && !self.is_classlike(sym) {
                    return match self.choice_outcome(
                        self.choose(&local, site, ctx),
                        |_| Label::SameFile,
                        |t| format!("{} is declared in the enclosing body", self.describe(t)),
                        name,
                    ) {
                        Some((outcome, _)) => outcome,
                        None => Outcome::Unknown {
                            candidates: local,
                            why: format!("no local `{name}` accepts these arguments"),
                        },
                    };
                }
                current = self.m.symbols[sym].parent;
                guard += 1;
                if guard > 64 {
                    break;
                }
            }
            return Outcome::Unknown {
                candidates: Vec::new(),
                why: format!("the local function `{name}` was not found"),
            };
        }
        // A local value: calling it is `invoke`, unless it cannot be called
        // and the name is a function's after all.
        let mut shadow: Option<String> = None;
        if let TypeExpr::Deref(held) = site.receiver {
            let held = self.eval(held, ctx);
            match held.strip() {
                Ty::Fun(_) => return self.call_of_value(&held, name, site, ctx),
                Ty::Inst(class, _) => {
                    if !self.member_functions(*class, "invoke", false).is_empty() {
                        return self.call_of_value(&held, name, site, ctx);
                    }
                }
                Ty::Ext(_, _) | Ty::IntLit | Ty::Null => {}
                _ => shadow = Some(format!("`{name}` is also a local value")),
            }
        }
        let outcome = self.bare_in_scope(site, ctx);
        match (shadow, outcome) {
            (None, outcome) => outcome,
            (Some(why), Outcome::Linked { target, .. }) => Outcome::Unknown {
                candidates: vec![target],
                why: format!("{why} whose type is not known"),
            },
            (Some(why), Outcome::External { .. }) => Outcome::Local {
                why,
                result: Ty::Unknown,
            },
            (Some(_), other) => other,
        }
    }

    fn bare_in_scope(&self, site: &Site, ctx: Ctx) -> Outcome {
        let name = plain(site.name);
        // `copy(…)` inside a data class, `values()` inside an enum.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_classlike(sym) {
                let generated = self
                    .linearise(sym)
                    .iter()
                    .copied()
                    .find(|&c| self.generated(c, name, true) || self.generated(c, name, false));
                if let Some(owner) = generated {
                    if self.member_functions(sym, name, false).is_empty() {
                        return self.generated_outcome(owner, name);
                    }
                }
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        if !self.named_here(name, ctx.file) {
            // A property holding a function, called.
            let held = self.name_value(name, ctx);
            if self.is_callable_value(&held) {
                return self.call_of_value(&held, name, site, ctx);
            }
            return Outcome::External {
                why: format!("the repository defines no `{name}`"),
            };
        }
        // What an unreadable lambda receiver may hide.
        let mut hidden: Option<String> = None;
        let finish = |outcome: Outcome, hidden: &Option<String>| match (hidden, outcome) {
            (Some(why), Outcome::Linked { target, .. }) => Outcome::Unknown {
                candidates: vec![target],
                why: why.clone(),
            },
            (_, outcome) => outcome,
        };
        let here = |target: SymId| {
            if self.m.symbols[target].file == ctx.file {
                Label::SameFile
            } else {
                Label::ReceiverType
            }
        };
        // A link that rests on arguments that only may fit, kept until
        // the scopes further out have been asked.
        let mut held: Option<Outcome> = None;
        for receiver in self.receivers(ctx) {
            match receiver.ty.strip() {
                Ty::Inst(class, _) => {
                    let members = self.member_functions(*class, name, false);
                    if let Some((outcome, certain)) = self.choice_outcome(
                        self.choose(&members, site, ctx),
                        here,
                        |t| {
                            format!(
                                "{} of the enclosing `{}`",
                                self.describe(t),
                                self.name(*class)
                            )
                        },
                        name,
                    ) {
                        if let Some(done) = self.next_scope(&mut held, outcome, certain, name) {
                            return finish(done, &hidden);
                        }
                    }
                    // A property of the class holding something callable.
                    if let Some(property) = self.member_property(*class, name) {
                        let value = self.symbol_type(property);
                        if matches!(value.strip(), Ty::Fun(_)) {
                            let outcome = self.call_of_value(&value, name, site, ctx);
                            if let Some(done) = self.next_scope(&mut held, outcome, true, name) {
                                return done;
                            }
                        }
                    }
                    if let Some((outcome, certain)) =
                        self.extension_call(receiver.ty.strip(), site, ctx)
                    {
                        if let Some(done) = self.next_scope(&mut held, outcome, certain, name) {
                            return finish(done, &hidden);
                        }
                    }
                }
                other => {
                    if let Some((outcome, certain)) = self.extension_call(other, site, ctx) {
                        if let Some(done) = self.next_scope(&mut held, outcome, certain, name) {
                            return finish(done, &hidden);
                        }
                    }
                    if let Ty::Ext(qualified, _) = other {
                        if std_lib::has_member(qualified, name) == Some(true) {
                            let outcome = Outcome::External {
                                why: format!("`{name}` is a member of `{qualified}`"),
                            };
                            if let Some(done) = self.next_scope(&mut held, outcome, true, name) {
                                return done;
                            }
                        }
                    }
                    if receiver.of_lambda && !self.lacks_member(other, name) {
                        hidden.get_or_insert_with(|| {
                            format!(
                                "`{name}` may be a member of the lambda's receiver, {}",
                                self.describe_type(other)
                            )
                        });
                    }
                }
            }
        }
        // A class nested in an enclosing class or its supertypes.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if self.is_classlike(sym) {
                let nested = self.nested_type(sym, name, 0).or_else(|| {
                    self.companion(sym)
                        .and_then(|c| self.nested_type(c, name, 0))
                });
                if let Some(nested) = nested {
                    let (outcome, certain) = self.construct(nested, site, ctx, Label::SameFile);
                    if let Some(done) = self.next_scope(&mut held, outcome, certain, name) {
                        return finish(done, &hidden);
                    }
                }
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        // Explicit imports, then the package, then star imports.
        let visible = self.visible_top_level(name, ctx.file);
        let mut inapplicable = Vec::new();
        for level in 0..3u8 {
            let at_level: Vec<(SymId, Label)> = visible
                .iter()
                .filter(|(sym, _, l)| {
                    *l == level
                        && ((self.is_function(*sym) && !self.m.symbols[*sym].facts.has_receiver)
                            || self.m.symbols[*sym].kind.is_type())
                })
                .map(|(sym, label, _)| (*sym, *label))
                .collect();
            if at_level.is_empty() {
                continue;
            }
            let candidates: Vec<SymId> = at_level.iter().map(|(s, _)| *s).collect();
            let label_of = |target: SymId| {
                at_level
                    .iter()
                    .find(|(s, _)| *s == target)
                    .map(|(_, l)| *l)
                    .unwrap_or(Label::Scope)
            };
            match self.choose(&candidates, site, ctx) {
                Choice::One(target, certain) => {
                    let (outcome, certain) = if self.m.symbols[target].kind.is_type() {
                        self.construct(target, site, ctx, label_of(target))
                    } else {
                        let outcome = Outcome::Linked {
                            target,
                            label: label_of(target),
                            why: match label_of(target) {
                                Label::Import => format!("{} is imported", self.describe(target)),
                                Label::SameFile => {
                                    format!("{} is declared in this file", self.describe(target))
                                }
                                _ => {
                                    format!("{} is declared in this package", self.describe(target))
                                }
                            },
                        };
                        (outcome, certain)
                    };
                    if let Some(done) = self.next_scope(&mut held, outcome, certain, name) {
                        return finish(done, &hidden);
                    }
                }
                Choice::Several(candidates) => {
                    let outcome = Outcome::Ambiguous {
                        candidates,
                        why: format!("several definitions of `{name}` accept these arguments"),
                    };
                    if let Some(done) = self.next_scope(&mut held, outcome, true, name) {
                        return done;
                    }
                }
                Choice::None => inapplicable.extend(candidates),
            }
        }
        if self.imported_from_outside(name, ctx.file) {
            let outcome = Outcome::External {
                why: format!("`{name}` is imported from outside the repository"),
            };
            if let Some(done) = self.next_scope(&mut held, outcome, true, name) {
                return done;
            }
        }
        // Nothing further out takes the call: the one that may is called.
        if let Some(tentative) = held {
            return finish(tentative, &hidden);
        }
        let mut candidates = if inapplicable.is_empty() {
            self.same_named(name)
        } else {
            inapplicable
        };
        candidates.truncate(MAX_CANDIDATES);
        Outcome::Unknown {
            candidates,
            why: hidden.unwrap_or_else(|| format!("no `{name}` in scope accepts these arguments")),
        }
    }

    /// The value a call gives.
    fn call_value(&self, site: &Site, ctx: Ctx) -> Ty {
        let name = plain(site.name);
        // Every value has these as members, and an override gives what
        // the member gives.
        if site.form == CallForm::Method
            && site.args.is_empty()
            && !self.extensions.contains_key(name)
        {
            match name {
                "toString" => return Ty::ext("kotlin.String"),
                "hashCode" => return Ty::ext("kotlin.Int"),
                _ => {}
            }
        }
        let (outcome, receiver) = self.decide_typed(site, ctx);
        let receiver = receiver.as_ref();
        match outcome {
            Outcome::Linked { target, .. } => self.result_of(target, site, receiver, ctx),
            Outcome::Ambiguous { candidates, .. } => {
                // Overloads that all return the same type.
                let mut results: Vec<Ty> = candidates
                    .iter()
                    .map(|&c| self.result_of(c, site, receiver, ctx))
                    .collect();
                results.dedup();
                match results.as_slice() {
                    [one] => one.clone(),
                    _ => Ty::Unknown,
                }
            }
            Outcome::Local { result, .. } => result,
            Outcome::External { .. } => self.library_result(site, receiver, ctx),
            Outcome::Unknown { candidates, .. } => {
                if candidates.is_empty() && !self.defined(name) {
                    self.library_result(site, receiver, ctx)
                } else {
                    Ty::Unknown
                }
            }
        }
    }

    /// The type a call of `target` gives at this call site.
    fn result_of(&self, target: SymId, site: &Site, receiver: Option<&Ty>, ctx: Ctx) -> Ty {
        let s = &self.m.symbols[target];
        if s.kind.is_type() {
            let args = site.type_args.iter().map(|a| self.eval(a, ctx)).collect();
            return Ty::Inst(target, args);
        }
        let declared = self.symbol_type(target);
        let own = &s.facts.type_params;
        let class = s.parent.filter(|p| self.is_classlike(*p));
        let params: Vec<Param> = s.facts.params.iter().filter_map(param_of).collect();
        let args: Vec<Arg> = site.args.iter().map(arg_of).collect();
        let placed = self.placed(&params, &args);
        let lookup = |name: &str| -> Option<Ty> {
            if let Some(index) = own.iter().position(|(n, _)| n == name) {
                // `f<T>()`, or a `T` the receiver or an argument fixes.
                if let Some(explicit) = site.type_args.get(index) {
                    return Some(self.eval(explicit, ctx));
                }
                if let (Some(owner), Some(receiver)) = (&s.facts.owner, receiver) {
                    if is_marker(owner, name) {
                        return Some(receiver.strip().clone());
                    }
                }
                for (arg, param) in args.iter().zip(&placed) {
                    let Some(param) = param else { continue };
                    let direct = is_marker(param.ty, name)
                        || matches!(param.ty, TypeExpr::Named { path, args } if path.len() == 1 && path[0] == NULLABLE && args.first().is_some_and(|a| is_marker(a, name)));
                    if direct && !arg.lambda {
                        return Some(self.eval(arg.ty, ctx).strip().clone());
                    }
                }
                return None;
            }
            let class = class?;
            let index = self.m.symbols[class]
                .facts
                .type_params
                .iter()
                .position(|(n, _)| n == name)?;
            match receiver.map(Ty::strip) {
                Some(Ty::Inst(used, args)) if *used == class => args.get(index).cloned(),
                _ => None,
            }
        };
        self.substitute_named(declared, &lookup)
    }

    /// The type a library call gives, where the tables know it.
    fn library_result(&self, site: &Site, receiver: Option<&Ty>, ctx: Ctx) -> Ty {
        let name = plain(site.name);
        let type_args =
            || -> Vec<Ty> { site.type_args.iter().map(|a| self.eval(a, ctx)).collect() };
        let lambda_result = || -> Ty {
            site.args
                .iter()
                .rev()
                .find_map(|arg| match arg {
                    TypeExpr::Named { path, args }
                        if path.first().is_some_and(|p| p == TRAILING || p == LAMBDA) =>
                    {
                        Some(self.lambda_result(site, args.first(), ctx))
                    }
                    _ => None,
                })
                .unwrap_or(Ty::Unknown)
        };
        if site.form == CallForm::Method {
            let receiver = receiver.cloned().unwrap_or(Ty::Unknown);
            if receiver.is_unknown() && self.defined(name) {
                return Ty::Unknown;
            }
            if let Ty::Ext(qualified, args) = receiver.strip() {
                if let Some(gives) = std_lib::method_of(qualified, name) {
                    return self.given(gives, args);
                }
            }
            let text = matches!(receiver.strip(), Ty::Ext(q, _) if std_lib::canonical(q) == "kotlin.String");
            if text
                && matches!(
                    name,
                    "filter"
                        | "filterNot"
                        | "take"
                        | "drop"
                        | "takeLast"
                        | "dropLast"
                        | "reversed"
                        | "plus"
                )
            {
                // Of a string these give a string, not a list.
                return Ty::ext("kotlin.String");
            }
            return match name {
                "filterIsInstance" => match type_args().into_iter().next() {
                    Some(of) => Ty::Ext("kotlin.collections.List".to_string(), vec![of]),
                    None => Ty::Unknown,
                },
                "apply" | "also" | "onEach" | "orEmpty" => receiver,
                "takeIf" | "takeUnless" => receiver.nullable(),
                "let" | "run" => lambda_result(),
                "first" | "last" | "single" | "next" | "removeFirst" | "removeLast"
                | "removeAt" | "elementAt" | "random" | "min" | "max" => self.element(&receiver),
                "firstOrNull" | "lastOrNull" | "singleOrNull" | "getOrNull" | "find"
                | "maxOrNull" | "minOrNull" => self.element(&receiver).nullable(),
                "get" => match receiver.strip() {
                    Ty::Ext(q, args) if std_lib::is_map(q) => {
                        args.get(1).cloned().unwrap_or(Ty::Unknown).nullable()
                    }
                    other => self.element(other),
                },
                "getValue" | "getOrPut" | "getOrElse" => match receiver.strip() {
                    Ty::Ext(q, args) if std_lib::is_map(q) => {
                        args.get(1).cloned().unwrap_or(Ty::Unknown)
                    }
                    _ => Ty::Unknown,
                },
                "toList" | "toMutableList" | "asList" | "sorted" | "reversed" | "distinct"
                | "filter" | "filterNot" | "filterNotNull" | "take" | "drop" | "sortedBy"
                | "plus" | "minus" | "asReversed" | "sortedWith" => Ty::Ext(
                    "kotlin.collections.List".to_string(),
                    vec![self.element(&receiver)],
                ),
                "toSet" | "toMutableSet" => Ty::Ext(
                    "kotlin.collections.Set".to_string(),
                    vec![self.element(&receiver)],
                ),
                "toTypedArray" => {
                    Ty::Ext("kotlin.Array".to_string(), vec![self.element(&receiver)])
                }
                "iterator" | "listIterator" => Ty::Ext(
                    "kotlin.collections.Iterator".to_string(),
                    vec![self.element(&receiver)],
                ),
                "map" | "mapNotNull" => Ty::Ext(
                    "kotlin.collections.List".to_string(),
                    vec![lambda_result().strip().clone()],
                ),
                "clone" | "copyOf" | "trimEnd" | "trimStart" => match receiver.strip() {
                    ext @ Ty::Ext(_, _) => ext.clone(),
                    _ => Ty::Unknown,
                },
                _ => match std_lib::method_result(name) {
                    Some(qualified) => Ty::ext(qualified),
                    None => Ty::Unknown,
                },
            };
        }
        if let Some((qualified, from_args)) = std_lib::factory(name) {
            let slots = if std_lib::is_map(qualified) {
                2
            } else {
                usize::from(std_lib::element_argument(qualified).is_some())
            };
            if slots == 0 {
                return Ty::ext(qualified);
            }
            let mut args = type_args();
            if args.is_empty() && site.args.is_empty() {
                // `emptyList()`, `mutableMapOf()`: of whatever is asked for.
                args = vec![Ty::Param(INFERRED.to_string(), Vec::new()); slots];
            }
            if args.is_empty() && from_args {
                if let Some(first) = site.args.first() {
                    let element = self.eval(first, ctx);
                    let element = if element == Ty::IntLit {
                        Ty::ext("kotlin.Int")
                    } else {
                        element
                    };
                    args.push(element);
                }
            }
            return Ty::Ext(qualified.to_string(), args);
        }
        match name {
            "run" | "with" | "synchronized" => return lambda_result(),
            // On `this`, not written.
            "apply" | "also" => return self.this_type(ctx),
            "requireNotNull" | "checkNotNull" => {
                return site
                    .args
                    .first()
                    .map(|a| self.eval(a, ctx).strip().clone())
                    .unwrap_or(Ty::Unknown)
            }
            "lazy" => return Ty::Ext("kotlin.Lazy".to_string(), vec![lambda_result()]),
            _ => {}
        }
        // A constructor of a library class.
        match self.simple_classifier(name, ctx) {
            Classifier::External(qualified)
                if self.imported_from_outside(name, ctx.file)
                    || std_lib::default_import(name).is_some() =>
            {
                Ty::Ext(std_lib::canonical(&qualified).to_string(), type_args())
            }
            _ => Ty::Unknown,
        }
    }

    /// The value of a lambda passed to the call `site`, evaluated inside
    /// that lambda.
    fn lambda_result(&self, site: &Site, result: Option<&TypeExpr>, ctx: Ctx) -> Ty {
        let Some(result) = result else {
            return Ty::Unknown;
        };
        // The lambda as the parser describes it to the calls inside it.
        let plain_args: Vec<TypeExpr> = site
            .args
            .iter()
            .map(|arg| match arg {
                TypeExpr::Named { path, .. }
                    if path.first().is_some_and(|p| p == TRAILING || p == LAMBDA) =>
                {
                    TypeExpr::Named {
                        path: path.clone(),
                        args: Vec::new(),
                    }
                }
                other => other.clone(),
            })
            .collect();
        let owner = TypeExpr::Bound(vec![TypeExpr::Call {
            form: site.form,
            name: site.name.to_string(),
            qualifier: vec![
                TRAILING.to_string(),
                format!("#d{}", self.nesting(ctx.sym)),
                format!("#l{}", ctx.lambdas.len()),
            ],
            receiver: Some(Box::new(TypeExpr::Tuple(vec![
                site.receiver.clone(),
                TypeExpr::Tuple(plain_args),
                TypeExpr::Tuple(site.type_args.to_vec()),
            ]))),
        }]);
        let mut lambdas = Vec::with_capacity(ctx.lambdas.len() + 1);
        lambdas.push(owner);
        lambdas.extend_from_slice(ctx.lambdas);
        let inner = Ctx {
            lambdas: &lambdas,
            depth: ctx.depth + 1,
            ..ctx
        };
        self.eval(result, inner)
    }

    // ------------------------------------------------------------------
    // Decisions
    // ------------------------------------------------------------------

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let name = match call.form {
            CallForm::Method => call
                .callee_name
                .rsplit('.')
                .next()
                .unwrap_or(&call.callee_name),
            _ => call.callee_name.as_str(),
        };
        // A call written in text the grammar could not read, or nested too
        // deeply to describe: only its name is known.
        let by_name_only = |why: &str| {
            if !self.named_here(plain(name), call.file) {
                return Decision::unlinked(
                    Label::External,
                    format!("the repository defines no `{name}`"),
                );
            }
            let mut decision = Decision::unlinked(Label::Unknown, why);
            decision.candidates = self.same_named(plain(name));
            decision
        };
        let Some(TypeExpr::Tuple(parts)) = &call.receiver_type else {
            return by_name_only(if call.receiver_type.is_none() {
                "the call is written in text the grammar could not read"
            } else {
                "the call is too deeply nested to describe"
            });
        };
        let [receiver, TypeExpr::Tuple(args), TypeExpr::Tuple(type_args), TypeExpr::Tuple(lambdas)] =
            parts.as_slice()
        else {
            return by_name_only("the call is too deeply nested to describe");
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
            lambdas,
            also_params: None,
            depth: 0,
        };
        match self.decide(&site, ctx) {
            Outcome::Linked { target, label, why } => Decision::linked(target, label, why),
            Outcome::Ambiguous { candidates, why } => Decision::ambiguous(candidates, why),
            Outcome::Unknown { candidates, why } => {
                let mut decision = Decision::unlinked(Label::Unknown, why);
                decision.candidates = candidates;
                decision
            }
            Outcome::External { why } => Decision::unlinked(Label::External, why),
            Outcome::Local { why, .. } => Decision::unlinked(Label::Local, why),
        }
    }
}

/// The parts of a call's facts: receiver, arguments, type arguments.
fn site_of<'a>(form: CallForm, name: &'a str, facts: &'a TypeExpr) -> Option<Site<'a>> {
    let TypeExpr::Tuple(parts) = facts else {
        return None;
    };
    match parts.as_slice() {
        [receiver, TypeExpr::Tuple(args), TypeExpr::Tuple(type_args), ..] => Some(Site {
            form,
            name,
            receiver,
            args,
            type_args,
        }),
        _ => None,
    }
}

fn arg_of(arg: &TypeExpr) -> Arg<'_> {
    let (name, inner) = match arg {
        TypeExpr::Field { base, name } if name.starts_with('=') => {
            (Some(&name[1..]), base.as_ref())
        }
        other => (None, other),
    };
    let (spread, inner) = match inner {
        TypeExpr::Deref(spread) => (true, spread.as_ref()),
        other => (false, other),
    };
    let trailing = is_marker_path(inner, TRAILING);
    let lambda = trailing || is_marker_path(inner, LAMBDA);
    Arg {
        name,
        spread,
        trailing,
        lambda,
        ty: inner,
    }
}

fn is_marker_path(expr: &TypeExpr, marker: &str) -> bool {
    matches!(expr, TypeExpr::Named { path, .. } if path.first().is_some_and(|p| p == marker))
}

fn param_of(param: &TypeExpr) -> Option<Param<'_>> {
    let TypeExpr::Field { base, name } = param else {
        return None;
    };
    let (vararg, has_default, name) = match name.as_bytes().first() {
        Some(b'*') => (true, false, &name[1..]),
        Some(b'=') => (false, true, &name[1..]),
        _ => (false, false, name.as_str()),
    };
    Some(Param {
        name,
        ty: base,
        has_default,
        vararg,
    })
}

fn param_type(param: &TypeExpr) -> &TypeExpr {
    match param {
        TypeExpr::Field { base, .. } => base,
        other => other,
    }
}

/// The name a declared type starts with, without `?`.
fn type_head(ty: &TypeExpr) -> Option<&str> {
    match ty {
        TypeExpr::Named { path, args } if path.len() == 1 && path[0] == NULLABLE => {
            args.first().and_then(type_head)
        }
        TypeExpr::Named { path, .. } => path.last().map(String::as_str),
        _ => None,
    }
}

/// An entry among the lambdas that stands for `this` after an `is` check.
fn is_narrowed_this(lambda: &TypeExpr) -> bool {
    matches!(lambda, TypeExpr::Bound(parts)
        if matches!(parts.first(), Some(TypeExpr::Call { name, .. }) if name == THIS))
}

/// How many definitions enclosed the call a lambda is passed to.
fn lambda_level(lambda: &TypeExpr) -> Option<usize> {
    let TypeExpr::Bound(parts) = lambda else {
        return None;
    };
    let TypeExpr::Call { qualifier, .. } = parts.first()? else {
        return None;
    };
    qualifier
        .iter()
        .find_map(|q| q.strip_prefix("#d"))
        .and_then(|n| n.parse().ok())
}
