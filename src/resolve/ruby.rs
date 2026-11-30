//! Ruby call resolution.
//!
//! A class or module is named by its constant path, and every `class` or
//! `module` block that opens the same path adds to the same class. A
//! constant written in code is looked up the way Ruby does: in the
//! lexically enclosing classes and modules, innermost first, then in the
//! ancestors of the innermost, then at top level.
//!
//! A method call is looked up on what the receiver is: an instance of a
//! class goes through the class's ancestors in Ruby's order (prepended
//! modules, the class, its included modules last first, then the
//! superclass); a class object through its singleton methods, the modules
//! it extends and its superclass's class methods; `Foo.new` runs the
//! `initialize` the instance would find. A `def` at top level is a private
//! method of `Object`, reached by any call on `self` once the ancestors
//! written in the repository have no method of that name, unless an
//! ancestor outside the repository could have one.
//!
//! A call is linked only when that lookup ends at one definition. A
//! receiver whose class cannot be told, an ancestor outside the
//! repository, or several definitions of the method in one class leave the
//! call `unknown` or `ambiguous`; `external` and `builtin` are used only for
//! names the repository defines no method of.

use std::collections::{HashMap, HashSet};

use crate::parse::ruby::{
    ALIAS_PREFIX, DESCRIBE, IN_BLOCK, MODULE_FUNCTION, OBJECT_SINGLETON, SPEC_BLOCK,
};
use crate::parse::types::{CallForm, HeritageKind, Language, TypeExpr};

use super::model::{CallRow, Kind, Model, SymId};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 12;

/// What a value is, as far as the index can tell.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// An instance of the class or module at this path.
    Instance(String),
    /// The class or module object at this path.
    ClassObject(String),
    /// The main object, `self` at top level.
    Main,
    /// `self` inside a method defined at top level: some object.
    TopInstance,
    /// A value of a class the repository does not define.
    External(String),
    Union(Vec<Ty>),
    Unknown,
}

/// A step in a method lookup.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// A class or module of the repository; `true` looks at its singleton
    /// methods instead of its instance methods.
    Class(String, bool),
    /// `Object`, whose private methods are the top-level `def`s; `true`
    /// also looks at the main object's singleton methods.
    Object(bool),
    /// An ancestor outside the repository, or whatever class includes a
    /// module: the method may be there.
    Open,
}

enum Found {
    Defs(Vec<SymId>),
    Open,
    Missing,
}

/// What a constant names.
enum Const {
    Class(String),
    Value,
    Missing,
}

pub struct RubyResolver<'m> {
    m: &'m Model,
    /// Constant path of each class or module symbol.
    path_of: HashMap<SymId, String>,
    /// Class and module symbols by constant path; reopenings share one.
    classes: HashMap<String, Vec<SymId>>,
    /// Paths of constants that hold values.
    values: HashSet<String>,
    instance: HashMap<String, HashMap<String, Vec<SymId>>>,
    singleton: HashMap<String, HashMap<String, Vec<SymId>>>,
    top_instance: HashMap<String, Vec<SymId>>,
    top_singleton: HashMap<String, Vec<SymId>>,
    /// The superclass of each class, as resolved; `None` is outside the
    /// repository.
    superclass: HashMap<String, Option<String>>,
    /// `include`, `prepend` and `extend`, in source order; `None` is a
    /// module outside the repository.
    mixins: HashMap<String, Vec<(HeritageKind, Option<String>)>>,
    /// Method names the repository defines, for labelling.
    defined: HashSet<String>,
}

fn excluded(m: &Model, sym: SymId) -> bool {
    m.symbols[sym]
        .decorators
        .iter()
        .any(|d| d == SPEC_BLOCK || d == IN_BLOCK || d == OBJECT_SINGLETON)
}

fn is_class_like(kind: Kind) -> bool {
    matches!(kind, Kind::Class | Kind::Module)
}

impl<'m> RubyResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            path_of: HashMap::new(),
            classes: HashMap::new(),
            values: HashSet::new(),
            instance: HashMap::new(),
            singleton: HashMap::new(),
            top_instance: HashMap::new(),
            top_singleton: HashMap::new(),
            superclass: HashMap::new(),
            mixins: HashMap::new(),
            defined: HashSet::new(),
        };
        let ruby: Vec<SymId> = (0..model.symbols.len())
            .filter(|&s| model.language_of(s) == Some(Language::Ruby))
            .collect();
        resolver.name_classes(&ruby);
        for &sym in &ruby {
            let s = &model.symbols[sym];
            if s.kind == Kind::Constant {
                let path = match resolver.owner_path(sym) {
                    Some(owner) => format!("{owner}::{}", s.name),
                    None => s.name.clone(),
                };
                resolver.values.insert(path);
                continue;
            }
            if !s.kind.is_callable() {
                continue;
            }
            // A method that is never looked up still has a name a call may
            // mean; such a call is not labelled as outside the repository.
            resolver.defined.insert(s.name.clone());
            if excluded(model, sym) {
                continue;
            }
            let module_function = s.decorators.iter().any(|d| d == MODULE_FUNCTION);
            match resolver.owner_path(sym) {
                Some(owner) => {
                    if s.facts.has_receiver {
                        push(&mut resolver.instance, &owner, &s.name, sym);
                    }
                    if !s.facts.has_receiver || module_function {
                        push(&mut resolver.singleton, &owner, &s.name, sym);
                    }
                }
                None if s.parent.is_none() => {
                    let table = if s.facts.has_receiver {
                        &mut resolver.top_instance
                    } else {
                        &mut resolver.top_singleton
                    };
                    table.entry(s.name.clone()).or_default().push(sym);
                }
                None => {}
            }
        }
        resolver.read_heritage();
        resolver
    }

    /// Give every class and module its constant path.
    fn name_classes(&mut self, ruby: &[SymId]) {
        let mut classes: Vec<SymId> = ruby
            .iter()
            .copied()
            .filter(|&s| is_class_like(self.m.symbols[s].kind))
            .collect();
        // Enclosing classes first, so a nested one finds its parent's path.
        classes.sort_by_key(|&s| (self.depth(s), s));
        // A path may name a class another file defines; settle them in rounds.
        for _ in 0..4 {
            let mut changed = false;
            for &sym in &classes {
                let path = self.class_path(sym);
                if self.path_of.get(&sym) != Some(&path) {
                    self.path_of.insert(sym, path);
                    changed = true;
                }
            }
            self.classes.clear();
            for &sym in &classes {
                if let Some(path) = self.path_of.get(&sym) {
                    self.classes.entry(path.clone()).or_default().push(sym);
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn class_path(&self, sym: SymId) -> String {
        let s = &self.m.symbols[sym];
        let parent = self.enclosing_class(sym);
        // A block does not open a scope for constants: a class written in a
        // `describe` block is named where the block is.
        let scope = if self.is_describe(sym) {
            parent
        } else {
            self.enclosing_scope(sym)
        };
        let prefix = scope.and_then(|p| self.path_of.get(&p).cloned());
        let join = |rest: &str| match &prefix {
            Some(p) => format!("{p}::{rest}"),
            None => rest.to_string(),
        };
        if self.is_describe(sym) {
            return join(&s.name);
        }
        let written = match &s.facts.declared_type {
            Some(TypeExpr::Named { path, .. }) if !path.is_empty() => path.clone(),
            _ => vec![s.name.clone()],
        };
        if written[0].is_empty() {
            return written[1..].join("::");
        }
        if written.len() == 1 {
            return join(&written[0]);
        }
        // `class A::B`: `A` is a constant looked up where the block is written.
        let nesting = scope.map(|p| self.nesting(p)).unwrap_or_default();
        match self.lookup_first(&written[0], &nesting) {
            Some(base) => format!("{base}::{}", written[1..].join("::")),
            None => written.join("::"),
        }
    }

    fn depth(&self, sym: SymId) -> usize {
        let mut depth = 0;
        let mut current = self.m.symbols[sym].parent;
        while let Some(p) = current {
            depth += 1;
            if depth > 64 {
                break;
            }
            current = self.m.symbols[p].parent;
        }
        depth
    }

    fn is_describe(&self, sym: SymId) -> bool {
        self.m.symbols[sym].decorators.iter().any(|d| d == DESCRIBE)
    }

    /// The class or module a symbol is written directly inside.
    fn enclosing_class(&self, sym: SymId) -> Option<SymId> {
        let mut current = self.m.symbols[sym].parent;
        let mut guard = 0;
        while let Some(p) = current {
            if is_class_like(self.m.symbols[p].kind) {
                return Some(p);
            }
            current = self.m.symbols[p].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }

    /// The class or module that is the scope for constants a symbol
    /// defines: the enclosing one, past any `describe` blocks.
    fn enclosing_scope(&self, sym: SymId) -> Option<SymId> {
        let mut current = self.enclosing_class(sym);
        let mut guard = 0;
        while let Some(c) = current {
            if !self.is_describe(c) {
                return Some(c);
            }
            current = self.enclosing_class(c);
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }

    /// The path of the class or module a method is defined in.
    fn owner_path(&self, sym: SymId) -> Option<String> {
        self.enclosing_class(sym)
            .and_then(|c| self.path_of.get(&c).cloned())
    }

    /// Lexical scopes for constant lookup, innermost first: the classes
    /// and modules opened around `sym`, itself included. A `describe`
    /// block is a block, not a scope for constants.
    fn nesting(&self, sym: SymId) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = Some(sym);
        let mut guard = 0;
        while let Some(s) = current {
            if is_class_like(self.m.symbols[s].kind) && !self.is_describe(s) {
                if let Some(path) = self.path_of.get(&s) {
                    out.push(path.clone());
                }
            }
            current = self.m.symbols[s].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        out
    }

    fn known(&self, path: &str) -> bool {
        self.classes.contains_key(path) || self.values.contains(path)
    }

    /// The path the first segment of a constant names, from a nesting.
    fn lookup_first(&self, name: &str, nesting: &[String]) -> Option<String> {
        for scope in nesting {
            let candidate = format!("{scope}::{name}");
            if self.known(&candidate) {
                return Some(candidate);
            }
        }
        if let Some(innermost) = nesting.first() {
            for step in self.class_chain(innermost) {
                let candidate = format!("{step}::{name}");
                if self.known(&candidate) {
                    return Some(candidate);
                }
            }
        }
        self.known(name).then(|| name.to_string())
    }

    /// What a constant path names, looked up from a nesting.
    fn lookup_const(&self, path: &[String], nesting: &[String]) -> Const {
        let (mut base, rest) = match path.split_first() {
            Some((first, rest)) if first.is_empty() => match rest.split_first() {
                Some((head, tail)) => (head.clone(), tail),
                None => return Const::Missing,
            },
            Some((first, rest)) => match self.lookup_first(first, nesting) {
                Some(base) => (base, rest),
                None => return Const::Missing,
            },
            None => return Const::Missing,
        };
        if !self.known(&base) {
            return Const::Missing;
        }
        for segment in rest {
            base = format!("{base}::{segment}");
            if !self.known(&base) {
                return Const::Missing;
            }
        }
        if self.classes.contains_key(&base) {
            Const::Class(base)
        } else {
            Const::Value
        }
    }

    /// Superclasses and mixins, as written, resolved against where each
    /// is written.
    fn read_heritage(&mut self) {
        let mut superclass: HashMap<String, Option<String>> = HashMap::new();
        let mut mixins: HashMap<String, Vec<(HeritageKind, Option<String>)>> = HashMap::new();
        for file in &self.m.files {
            if file.language != Some(Language::Ruby) {
                continue;
            }
            for heritage in &file.heritage {
                let Some(&child) = heritage.child_index.and_then(|i| file.symbols.get(i)) else {
                    continue;
                };
                let Some(path) = self.path_of.get(&child).cloned() else {
                    continue;
                };
                let resolve = |nesting: &[String]| match &heritage.parent {
                    TypeExpr::Named { path: written, .. } if written == &["Self"] => {
                        Some(path.clone())
                    }
                    TypeExpr::Named { path: written, .. } => {
                        match self.lookup_const(written, nesting) {
                            Const::Class(target) => Some(target),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                match heritage.kind {
                    HeritageKind::Extends => {
                        // `class A < B`: `B` is evaluated outside `A`.
                        let nesting = self
                            .enclosing_class(child)
                            .map(|p| self.nesting(p))
                            .unwrap_or_default();
                        let target = resolve(&nesting).filter(|t| t != &path);
                        superclass.entry(path).or_insert(target);
                    }
                    kind => {
                        let target = resolve(&self.nesting(child));
                        mixins.entry(path).or_default().push((kind, target));
                    }
                }
            }
        }
        self.superclass = superclass;
        self.mixins = mixins;
    }

    fn kind_of(&self, path: &str) -> Option<Kind> {
        self.classes
            .get(path)
            .and_then(|syms| syms.first())
            .map(|&s| self.m.symbols[s].kind)
    }

    fn describe_symbol(&self, path: &str) -> Option<SymId> {
        self.classes
            .get(path)?
            .iter()
            .copied()
            .find(|&s| self.is_describe(s))
    }

    /// The superclass of a class: `Some(Some(path))` in the repository,
    /// `Some(None)` outside it, `None` for `Object` or a module.
    fn super_of(&self, path: &str) -> Option<Option<String>> {
        if let Some(sym) = self.describe_symbol(path) {
            // A nested `describe` subclasses the enclosing one; an outer
            // one subclasses `Minitest::Spec`, whose own ancestors are
            // taken to add nothing the repository defines.
            if let Some(outer) = self.enclosing_class(sym) {
                if self.is_describe(outer) {
                    return self.path_of.get(&outer).cloned().map(Some);
                }
            }
            return self
                .classes
                .contains_key("Minitest::Spec")
                .then(|| Some("Minitest::Spec".to_string()));
        }
        self.superclass.get(path).cloned()
    }

    /// The superclass chain of a class, itself first.
    fn class_chain(&self, path: &str) -> Vec<String> {
        let mut out = vec![path.to_string()];
        let mut current = path.to_string();
        while let Some(Some(next)) = self.super_of(&current) {
            if out.contains(&next) || out.len() > 32 {
                break;
            }
            out.push(next.clone());
            current = next;
        }
        out
    }

    /// A module and the modules it includes, in lookup order.
    fn module_steps(&self, path: &str, out: &mut Vec<Step>, seen: &mut HashSet<String>) {
        if !seen.insert(path.to_string()) {
            return;
        }
        let mixins = self.mixins.get(path).cloned().unwrap_or_default();
        for (kind, target) in mixins.iter().rev() {
            if *kind == HeritageKind::Prepend {
                match target {
                    Some(t) => self.module_steps(t, out, seen),
                    None => out.push(Step::Open),
                }
            }
        }
        out.push(Step::Class(path.to_string(), false));
        for (kind, target) in mixins.iter().rev() {
            if *kind == HeritageKind::Mixin {
                match target {
                    Some(t) => self.module_steps(t, out, seen),
                    None => out.push(Step::Open),
                }
            }
        }
    }

    /// The lookup order for a method called on an instance of `path`.
    fn instance_steps(&self, path: &str) -> Vec<Step> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut current = path.to_string();
        let mut guard = 0;
        loop {
            self.module_steps(&current, &mut out, &mut seen);
            if self.kind_of(&current) == Some(Kind::Module) && current == path {
                // Whatever includes the module may define the method.
                out.push(Step::Open);
                return out;
            }
            match self.super_of(&current) {
                Some(Some(next)) => current = next,
                Some(None) => {
                    out.push(Step::Open);
                    return out;
                }
                None => {
                    out.push(Step::Object(false));
                    return out;
                }
            }
            guard += 1;
            if guard > 32 {
                out.push(Step::Open);
                return out;
            }
        }
    }

    /// The lookup order for a method called on the class object `path`.
    fn singleton_steps(&self, path: &str) -> Vec<Step> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut current = path.to_string();
        let mut guard = 0;
        loop {
            out.push(Step::Class(current.clone(), true));
            let mixins = self.mixins.get(&current).cloned().unwrap_or_default();
            for (kind, target) in mixins.iter().rev() {
                if *kind == HeritageKind::SingletonMixin {
                    match target {
                        Some(t) => self.module_steps(t, &mut out, &mut seen),
                        None => out.push(Step::Open),
                    }
                }
            }
            if self.kind_of(&current) == Some(Kind::Module) {
                out.push(Step::Object(true));
                return out;
            }
            match self.super_of(&current) {
                Some(Some(next)) => current = next,
                Some(None) => {
                    out.push(Step::Open);
                    return out;
                }
                None => {
                    out.push(Step::Object(true));
                    return out;
                }
            }
            guard += 1;
            if guard > 32 {
                out.push(Step::Open);
                return out;
            }
        }
    }

    fn find(&self, steps: &[Step], name: &str) -> Found {
        for step in steps {
            match step {
                Step::Class(path, singleton) => {
                    let table = if *singleton {
                        &self.singleton
                    } else {
                        &self.instance
                    };
                    if let Some(defs) = table.get(path).and_then(|t| t.get(name)) {
                        return Found::Defs(defs.clone());
                    }
                }
                Step::Object(main) => {
                    if *main {
                        if let Some(defs) = self.top_singleton.get(name) {
                            return Found::Defs(defs.clone());
                        }
                    }
                    if let Some(defs) = self.top_instance.get(name) {
                        return Found::Defs(defs.clone());
                    }
                    return Found::Missing;
                }
                Step::Open => return Found::Open,
            }
        }
        Found::Missing
    }

    // ----------------------------------------------------------------------
    // Values
    // ----------------------------------------------------------------------

    fn eval(&self, expr: &TypeExpr, scope: &Scope, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Named { path, .. } if path == &["Self"] => match &scope.owner {
                Some(owner) => Ty::Instance(owner.clone()),
                None => Ty::TopInstance,
            },
            TypeExpr::Item { path } if path == &["Self"] => match &scope.owner {
                Some(owner) => Ty::ClassObject(owner.clone()),
                None => Ty::Main,
            },
            // A literal: an instance of a core class, unless the
            // repository reopens it.
            TypeExpr::Named { path, .. } => {
                let name = path.join("::");
                if self.classes.contains_key(&name) {
                    Ty::Instance(name)
                } else {
                    Ty::External(name)
                }
            }
            TypeExpr::Item { path } => match self.lookup_const(path, &scope.nesting) {
                Const::Class(path) => Ty::ClassObject(path),
                Const::Value => Ty::Unknown,
                Const::Missing => Ty::External(path.join("::")),
            },
            TypeExpr::Call { name, receiver, .. } => {
                let Some(receiver) = receiver else {
                    return Ty::Unknown;
                };
                let receiver = self.eval(receiver, scope, depth + 1);
                self.call_result(&receiver, name)
            }
            TypeExpr::Union(items) => {
                let mut out = Vec::new();
                for item in items {
                    match self.eval(item, scope, depth + 1) {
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

    /// What calling `name` on a value gives, where the language says.
    fn call_result(&self, receiver: &Ty, name: &str) -> Ty {
        match (receiver, name) {
            (Ty::ClassObject(path), "new") => {
                // A class that defines its own `new` may return anything.
                match self.find(&self.singleton_steps(path), "new") {
                    Found::Defs(_) => Ty::Unknown,
                    _ => Ty::Instance(path.clone()),
                }
            }
            (Ty::External(class), "new") => Ty::External(class.clone()),
            (Ty::Instance(path), "class") => Ty::ClassObject(path.clone()),
            // `Object#dup` and its kin give back an object of the same class,
            // unless the class defines the method itself.
            (Ty::Instance(path), "dup" | "clone" | "freeze" | "itself" | "tap") => {
                match self.find(&self.instance_steps(path), name) {
                    Found::Defs(_) => Ty::Unknown,
                    _ => Ty::Instance(path.clone()),
                }
            }
            (Ty::Union(items), _) => {
                let mut out = Vec::new();
                for item in items {
                    match self.call_result(item, name) {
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

    // ----------------------------------------------------------------------
    // Decisions
    // ----------------------------------------------------------------------

    fn scope_of(&self, call: &CallRow) -> Scope {
        let Some(caller) = call.caller else {
            return Scope {
                owner: None,
                nesting: Vec::new(),
            };
        };
        let class = if is_class_like(self.m.symbols[caller].kind) {
            Some(caller)
        } else {
            self.enclosing_class(caller)
        };
        Scope {
            owner: class.and_then(|c| self.path_of.get(&c).cloned()),
            nesting: class.map(|c| self.nesting(c)).unwrap_or_default(),
        }
    }

    /// The definitions found, after following aliases.
    fn settle(&self, defs: Vec<SymId>, depth: u32) -> Vec<SymId> {
        let mut out = Vec::new();
        for def in defs {
            let alias = self.m.symbols[def]
                .decorators
                .iter()
                .find_map(|d| d.strip_prefix(ALIAS_PREFIX));
            match alias {
                Some(original) if depth < 4 => {
                    let Some(owner) = self.owner_path(def) else {
                        continue;
                    };
                    let steps = if self.m.symbols[def].facts.has_receiver {
                        self.instance_steps(&owner)
                    } else {
                        self.singleton_steps(&owner)
                    };
                    if let Found::Defs(found) = self.find(&steps, original) {
                        out.extend(self.settle(found, depth + 1));
                    }
                }
                Some(_) => {}
                None => out.push(def),
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn lookup(&self, receiver: &Ty, name: &str) -> Result<Vec<SymId>, Miss> {
        let (steps, name) = match receiver {
            Ty::Instance(path) => (self.instance_steps(path), name),
            Ty::ClassObject(path) => {
                if name == "new" {
                    let steps = self.singleton_steps(path);
                    if let Found::Defs(defs) = self.find(&steps, "new") {
                        return self.found(defs);
                    }
                    (self.instance_steps(path), "initialize")
                } else {
                    (self.singleton_steps(path), name)
                }
            }
            Ty::Main => (vec![Step::Object(true)], name),
            Ty::TopInstance => (vec![Step::Object(false)], name),
            Ty::External(class) => return Err(Miss::External(class.clone())),
            Ty::Union(items) => {
                let mut target: Option<Vec<SymId>> = None;
                for item in items {
                    let found = self.lookup(item, name)?;
                    match &target {
                        None => target = Some(found),
                        Some(t) if t == &found => {}
                        Some(_) => return Err(Miss::Disagree),
                    }
                }
                return target.ok_or(Miss::Unknown);
            }
            Ty::Unknown => return Err(Miss::Unknown),
        };
        match self.find(&steps, name) {
            Found::Defs(defs) => self.found(defs),
            Found::Open => Err(Miss::Open),
            Found::Missing => Err(Miss::Missing),
        }
    }

    fn found(&self, defs: Vec<SymId>) -> Result<Vec<SymId>, Miss> {
        let defs = self.settle(defs, 0);
        if defs.is_empty() {
            Err(Miss::Missing)
        } else {
            Ok(defs)
        }
    }

    fn same_named(&self, name: &str) -> Vec<SymId> {
        let mut out: Vec<SymId> = self
            .m
            .by_name
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| {
                        self.m.symbols[s].kind.is_callable()
                            && self.m.language_of(s) == Some(Language::Ruby)
                            && !excluded(self.m, s)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(20);
        out
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let name = method_name(call);
        let scope = self.scope_of(call);
        let receiver = match &call.receiver_type {
            Some(expr) => self.eval(expr, &scope, 0),
            None => Ty::Unknown,
        };
        // `x.new(…)` makes an object and runs its `initialize`.
        let wanted = if name == "new" { "initialize" } else { name };
        match self.lookup(&receiver, name) {
            Ok(defs) => {
                if let [target] = defs[..] {
                    let label = match (&receiver, call.form) {
                        (Ty::Main | Ty::TopInstance, _) => Label::Scope,
                        (_, CallForm::Path) => Label::Qualified,
                        _ => Label::ReceiverType,
                    };
                    let owner = self
                        .owner_path(target)
                        .unwrap_or_else(|| "Object".to_string());
                    Decision::linked(
                        target,
                        label,
                        format!(
                            "`{wanted}` of `{owner}`, found from {}",
                            describe(&receiver)
                        ),
                    )
                } else {
                    Decision::ambiguous(
                        defs,
                        format!(
                            "`{wanted}` is defined more than once where {} looks",
                            describe(&receiver)
                        ),
                    )
                }
            }
            Err(miss) => {
                if wanted == "initialize" && matches!(miss, Miss::Missing) {
                    return Decision::unlinked(
                        Label::Builtin,
                        format!(
                            "{} has no `initialize` in the repository; `Class#new` allocates",
                            describe(&receiver)
                        ),
                    );
                }
                if !self.defined.contains(wanted) && !self.defined.contains(name) {
                    let label = if is_kernel_name(wanted) || matches!(miss, Miss::Missing) {
                        Label::Builtin
                    } else {
                        Label::External
                    };
                    return Decision::unlinked(
                        label,
                        format!("the repository defines no method `{wanted}`"),
                    );
                }
                let why = match miss {
                    Miss::Unknown => "the receiver's class is not known".to_string(),
                    Miss::External(class) => format!("`{class}` is not defined in the repository"),
                    Miss::Open => format!(
                        "{} has an ancestor outside the repository, which may define `{wanted}`",
                        describe(&receiver)
                    ),
                    Miss::Missing => format!("{} has no method `{wanted}`", describe(&receiver)),
                    Miss::Disagree => "the receiver may be of several classes".to_string(),
                };
                let mut decision = Decision::unlinked(Label::Unknown, why);
                decision.candidates = self.same_named(wanted);
                decision
            }
        }
    }
}

struct Scope {
    /// The class or module `self` belongs to.
    owner: Option<String>,
    nesting: Vec<String>,
}

enum Miss {
    Unknown,
    External(String),
    Open,
    Missing,
    Disagree,
}

fn push(
    table: &mut HashMap<String, HashMap<String, Vec<SymId>>>,
    owner: &str,
    name: &str,
    sym: SymId,
) {
    table
        .entry(owner.to_string())
        .or_default()
        .entry(name.to_string())
        .or_default()
        .push(sym);
}

fn describe(ty: &Ty) -> String {
    match ty {
        Ty::Instance(path) => format!("an instance of `{path}`"),
        Ty::ClassObject(path) => format!("`{path}`"),
        Ty::Main => "the main object".to_string(),
        Ty::TopInstance => "`self` of a top-level method".to_string(),
        Ty::External(class) => format!("`{class}`"),
        Ty::Union(_) => "the receiver".to_string(),
        Ty::Unknown => "the receiver".to_string(),
    }
}

/// The method a call names: what follows the receiver.
fn method_name(call: &CallRow) -> &str {
    let text = call.callee_name.as_str();
    match &call.receiver {
        Some(receiver) => {
            let rest = text.strip_prefix(receiver.as_str()).unwrap_or(text);
            rest.trim_start_matches("&.")
                .trim_start_matches("::")
                .trim_start_matches('.')
        }
        None => text,
    }
}

/// Methods of `Kernel`, `Object` and `Module` that code calls on `self`.
fn is_kernel_name(name: &str) -> bool {
    matches!(
        name,
        "puts"
            | "print"
            | "p"
            | "pp"
            | "warn"
            | "raise"
            | "fail"
            | "loop"
            | "lambda"
            | "proc"
            | "format"
            | "sprintf"
            | "printf"
            | "gets"
            | "catch"
            | "throw"
            | "require"
            | "require_relative"
            | "load"
            | "block_given?"
            | "binding"
            | "caller"
            | "sleep"
            | "rand"
            | "srand"
            | "exit"
            | "abort"
            | "at_exit"
            | "freeze"
            | "frozen?"
            | "dup"
            | "clone"
            | "send"
            | "__send__"
            | "public_send"
            | "respond_to?"
            | "is_a?"
            | "kind_of?"
            | "instance_of?"
            | "instance_variable_get"
            | "instance_variable_set"
            | "instance_variables"
            | "method"
            | "methods"
            | "class"
            | "tap"
            | "then"
            | "nil?"
            | "hash"
            | "inspect"
            | "to_s"
            | "attr_reader"
            | "attr_writer"
            | "attr_accessor"
            | "include"
            | "extend"
            | "prepend"
            | "private"
            | "public"
            | "protected"
            | "module_function"
            | "private_constant"
            | "private_class_method"
            | "public_class_method"
            | "define_method"
            | "alias_method"
            | "new"
            | "initialize"
            | "Integer"
            | "Float"
            | "String"
            | "Array"
            | "Hash"
            | "Rational"
            | "Complex"
    )
}
