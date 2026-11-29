//! Swift call resolution.
//!
//! Names resolve the way the language scopes them: definitions local to the
//! enclosing functions, members of the enclosing types (implicit `self`),
//! then the module, whose files see each other without imports, then the
//! modules a file imports. Member calls resolve through the receiver's type:
//! the type and its extensions, its superclasses, and the extensions of the
//! protocols it conforms to. A value known only by a protocol (an
//! existential, a generic parameter, `some P`) calls the protocol's
//! requirement. Overloads are told apart by argument labels, and by the
//! types of arguments where both the argument's and the parameter's are
//! readable. A call is linked only when that evidence singles out one
//! definition.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::parse::types::{CallForm, FieldKind, Language, SymbolFacts, TypeExpr};

use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::std_swift::{self, Gives};
use super::{Decision, Label};

const MAX_DEPTH: u32 = 24;
const MAX_CANDIDATES: usize = 20;

/// A type members can belong to: one defined in the repository, or one
/// defined outside it that the repository extends (`extension String`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum TypeKey {
    Repo(SymId),
    Ext(String),
}

/// The type of a Swift value, as far as the index can tell.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    /// A value of a type defined in the repository, with its generic
    /// arguments where they are known. For a protocol: a value known only
    /// to conform to it.
    Repo(SymId, Vec<Ty>),
    /// A value of a type defined outside the repository: `String`,
    /// `Array<Item>`, `Optional<Item>`.
    Ext(String, Vec<Ty>),
    /// The type itself: `Foo` in `Foo.make()`.
    Meta(Box<Ty>),
    /// A generic parameter or opaque value, known by its bounds.
    Bound(Vec<Ty>),
    Tuple(Vec<Ty>),
    /// A function value: parameter types and result.
    Function(Vec<Ty>, Box<Ty>),
    /// A literal passed as an argument: `int`, `float`, `string` or
    /// `bool`. Its type is the parameter's, if that can be written so.
    Literal(String),
    Unknown,
}

impl Ty {
    fn ext(name: &str) -> Ty {
        Ty::Ext(name.to_string(), Vec::new())
    }

    fn optional(inner: Ty) -> Ty {
        Ty::Ext("Optional".to_string(), vec![inner])
    }

    fn array(element: Ty) -> Ty {
        Ty::Ext("Array".to_string(), vec![element])
    }

    /// One optional layer removed, if there is one.
    fn unwrapped(self) -> Ty {
        match self {
            Ty::Ext(name, mut args) if name == "Optional" && args.len() == 1 => args.remove(0),
            other => other,
        }
    }

    fn key(&self) -> Option<TypeKey> {
        match self {
            Ty::Repo(sym, _) => Some(TypeKey::Repo(*sym)),
            Ty::Ext(name, _) => Some(TypeKey::Ext(name.clone())),
            _ => None,
        }
    }
}

/// A property, global or enum payload element, with where its type is
/// written.
#[derive(Debug, Clone)]
struct Field {
    ty: TypeExpr,
    file: FileIdx,
    /// The type it is declared in or on.
    home: Option<TypeKey>,
    /// The type whose braces its type is written inside; `None` in an
    /// extension and at the top of a file.
    scope: Option<SymId>,
}

#[derive(Default)]
struct Module {
    /// The target's name, as an `import` writes it. Empty for files outside
    /// a package's source directories.
    name: String,
    /// Top-level types, functions and computed globals, by name.
    top: HashMap<String, Vec<SymId>>,
    vars: HashMap<String, Vec<Field>>,
}

/// Where an expression is written.
#[derive(Debug, Clone)]
struct Ctx {
    file: FileIdx,
    /// Innermost definition around it.
    sym: Option<SymId>,
    /// What `Self` is: the enclosing type, or the receiver a member was
    /// reached through.
    self_ty: Option<Ty>,
    /// `self` is the type (a static member), or an instance. `None` where
    /// the index does not say: a property's initializer.
    is_static: Option<bool>,
    /// Generic arguments known for type parameters in scope.
    subst: Vec<(String, Ty)>,
}

/// The types whose members a value has.
#[derive(Debug, Default)]
struct Lineage {
    /// The type and its superclasses, nearest first.
    classes: Vec<TypeKey>,
    /// Protocols it conforms to, directly, through refinement or through a
    /// superclass.
    protocols: Vec<TypeKey>,
}

/// What a call was resolved to, for the types of its arguments.
enum Callee {
    None,
    /// A function or initializer, with the context its parameter types are
    /// written in.
    Function(SymId, Ctx),
    /// The memberwise initializer of a type: its labels are the stored
    /// properties.
    Memberwise(Ty),
    /// An enum case with a payload.
    Case(TypeKey, String, Ty),
    /// A library method of a sequence with these elements.
    Sequence(Ty),
}

/// The arguments of a call: a label each, and the types that are
/// readable (`Unknown` for the rest; empty when none is).
#[derive(Debug, Default)]
struct CallArgs {
    labels: Vec<String>,
    types: Vec<Ty>,
}

impl CallArgs {
    fn labelled(labels: &[String]) -> Self {
        Self {
            labels: labels.to_vec(),
            types: Vec::new(),
        }
    }
}

struct Outcome {
    decision: Decision,
    /// Type of the value the call gives.
    value: Ty,
    callee: Callee,
}

impl Outcome {
    fn unlinked(label: Label, evidence: impl Into<String>) -> Self {
        Self {
            decision: Decision::unlinked(label, evidence),
            value: Ty::Unknown,
            callee: Callee::None,
        }
    }
}

enum Pick {
    One(SymId),
    /// Several definitions take these labels.
    Many(Vec<SymId>),
    /// Definitions of that name exist; none takes these labels.
    Unfit(Vec<SymId>),
    None,
}

/// How a linked call found its target.
#[derive(Clone, Copy)]
enum Via {
    /// Scope rules: a local function, the enclosing type, the module.
    Scope,
    /// A type written before the name: `Type.f()`.
    Qualified,
    /// The receiver's type.
    Receiver,
}

pub struct SwiftResolver<'m> {
    m: &'m Model,
    modules: Vec<Module>,
    module_of: HashMap<FileIdx, usize>,
    /// Repository modules each file sees: its own first, then its imports.
    visible: HashMap<FileIdx, Vec<usize>>,
    /// Members by the type they belong to, body and extensions together.
    members: HashMap<TypeKey, HashMap<String, Vec<SymId>>>,
    /// The type each member belongs to.
    home: HashMap<SymId, TypeKey>,
    /// Definitions written directly inside a function or accessor.
    locals: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    fields: HashMap<TypeKey, HashMap<String, Vec<Field>>>,
    /// Associated types of protocols, with their bounds.
    associated: HashMap<TypeKey, HashMap<String, Field>>,
    /// Enum cases.
    variants: HashMap<TypeKey, HashSet<String>>,
    /// Payload of each enum case, in order: label or position, and type.
    payloads: HashMap<(TypeKey, String), Vec<(String, Field)>>,
    /// Superclasses and protocols as written, with where.
    supertypes: HashMap<TypeKey, Vec<Field>>,
    lineages: RefCell<HashMap<TypeKey, Rc<Lineage>>>,
}

/// The module of a file, by the layout a Swift package has: the files under
/// `Sources/<Target>/` are one module. `has_file` says whether a path is in
/// the index; the layout counts only next to a `Package.swift`.
fn module_of_path(path: &str, has_file: &dyn Fn(&str) -> bool) -> (String, String) {
    let parts: Vec<&str> = path.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        if !matches!(
            *part,
            "Sources" | "Source" | "src" | "srcs" | "Tests" | "Plugins"
        ) {
            continue;
        }
        let manifest = if i == 0 {
            "Package.swift".to_string()
        } else {
            format!("{}/Package.swift", parts[..i].join("/"))
        };
        if !has_file(&manifest) {
            continue;
        }
        if i + 2 < parts.len() {
            return (parts[..=i + 1].join("/"), parts[i + 1].to_string());
        }
        // Directly in `Sources/`: a package with one target.
        return (parts[..=i].join("/"), String::new());
    }
    (String::new(), String::new())
}

fn parse_labels(qualifier: Option<&str>) -> Vec<String> {
    qualifier
        .unwrap_or_default()
        .split(':')
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// One parameter of a definition, as a call can address it.
struct ParamShape<'a> {
    label: &'a str,
    /// May be left out: it has a default value or is variadic.
    optional: bool,
    variadic: bool,
    /// Could a trailing closure be passed to it?
    takes_closure: bool,
}

/// The parameters of a definition as a call addresses them.
/// `takes_closure` says, for parameter `i`, whether a trailing closure can
/// be passed to it.
fn shapes<'a>(
    facts: &'a SymbolFacts,
    takes_closure: &dyn Fn(usize) -> bool,
) -> Vec<ParamShape<'a>> {
    facts
        .labels
        .iter()
        .enumerate()
        .map(|(i, raw)| {
            let (label, optional, variadic) = if let Some(label) = raw.strip_suffix("...") {
                (label, true, true)
            } else if let Some(label) = raw.strip_suffix('=') {
                (label, true, false)
            } else {
                (raw.as_str(), false, false)
            };
            ParamShape {
                label,
                optional,
                variadic,
                takes_closure: takes_closure(i),
            }
        })
        .collect()
}

/// For each argument of a call, the parameter it is passed to. `None` when
/// a call with these labels cannot be a call of this definition.
fn align(params: &[ParamShape], call: &[String]) -> Option<Vec<usize>> {
    fn go(
        params: &[ParamShape],
        call: &[String],
        pi: usize,
        ai: usize,
        out: &mut Vec<usize>,
    ) -> bool {
        if ai == call.len() {
            return params[pi..].iter().all(|p| p.optional);
        }
        let Some(param) = params.get(pi) else {
            return false;
        };
        let arg = call[ai].as_str();
        let matches = if arg == "{}" {
            param.takes_closure
        } else {
            arg == param.label
        };
        if matches {
            let mark = out.len();
            out.push(pi);
            if param.variadic {
                // Unlabelled arguments that follow go to the same parameter.
                let extra = call[ai + 1..].iter().take_while(|l| *l == "_").count();
                for taken in (0..=extra).rev() {
                    out.truncate(mark + 1);
                    out.extend(std::iter::repeat_n(pi, taken));
                    if go(params, call, pi + 1, ai + 1 + taken, out) {
                        return true;
                    }
                }
            } else if go(params, call, pi + 1, ai + 1, out) {
                return true;
            }
            out.truncate(mark);
        }
        param.optional && go(params, call, pi + 1, ai, out)
    }
    let mut out = Vec::new();
    go(params, call, 0, 0, &mut out).then_some(out)
}

/// Do two parameter lists certainly name different types somewhere? `Self`
/// and generic parameters can stand for anything.
fn params_differ(a: &SymbolFacts, b: &SymbolFacts) -> bool {
    if a.params.len() != b.params.len() {
        return true;
    }
    let open = |facts: &SymbolFacts, ty: &TypeExpr| match ty {
        TypeExpr::Named { path, .. } => match path.as_slice() {
            [name] => name == "Self" || facts.type_params.iter().any(|(n, _)| n == name),
            _ => false,
        },
        _ => true,
    };
    a.params
        .iter()
        .zip(&b.params)
        .any(|(x, y)| x != y && !open(a, x) && !open(b, y))
}

impl<'m> SwiftResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let files: Vec<FileIdx> = (0..model.files.len())
            .filter(|&f| model.files[f].language == Some(Language::Swift))
            .collect();
        let has_file = |path: &str| model.file_by_path.contains_key(path);

        let mut modules: Vec<Module> = Vec::new();
        let mut module_by_key: HashMap<String, usize> = HashMap::new();
        let mut module_of: HashMap<FileIdx, usize> = HashMap::new();
        for &file in &files {
            let (key, name) = module_of_path(&model.files[file].path, &has_file);
            let index = *module_by_key.entry(key).or_insert_with(|| {
                modules.push(Module {
                    name,
                    ..Module::default()
                });
                modules.len() - 1
            });
            module_of.insert(file, index);
        }

        let mut members: HashMap<TypeKey, HashMap<String, Vec<SymId>>> = HashMap::new();
        let mut home: HashMap<SymId, TypeKey> = HashMap::new();
        let mut locals: HashMap<SymId, HashMap<String, Vec<SymId>>> = HashMap::new();
        // Members of extensions: their type is found once the modules are known.
        let mut extended: Vec<SymId> = Vec::new();
        for &file in &files {
            for &sym in &model.files[file].symbols {
                let s = &model.symbols[sym];
                if s.kind == Kind::Module {
                    continue;
                }
                match s.parent {
                    Some(parent) if model.symbols[parent].kind.is_type() => {
                        let key = TypeKey::Repo(parent);
                        members
                            .entry(key.clone())
                            .or_default()
                            .entry(s.name.clone())
                            .or_default()
                            .push(sym);
                        home.insert(sym, key);
                    }
                    Some(parent) => locals
                        .entry(parent)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym),
                    None if s.facts.owner.is_some() => extended.push(sym),
                    None => modules[module_of[&file]]
                        .top
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym),
                }
            }
        }

        let mut visible: HashMap<FileIdx, Vec<usize>> = HashMap::new();
        for &file in &files {
            let mut seen = vec![module_of[&file]];
            for import in model
                .imports
                .get(&file)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                for (index, module) in modules.iter().enumerate() {
                    if !module.name.is_empty()
                        && module.name == import.module_path
                        && !seen.contains(&index)
                    {
                        seen.push(index);
                    }
                }
            }
            visible.insert(file, seen);
        }

        let mut resolver = Self {
            m: model,
            modules,
            module_of,
            visible,
            members,
            home,
            locals,
            fields: HashMap::new(),
            associated: HashMap::new(),
            variants: HashMap::new(),
            payloads: HashMap::new(),
            supertypes: HashMap::new(),
            lineages: RefCell::new(HashMap::new()),
        };

        // Outer types first, so that a type nested in an extension is known
        // before the members of its own extensions are placed.
        let owner_path = |sym: SymId| match &model.symbols[sym].facts.owner {
            Some(TypeExpr::Named { path, .. }) => path.clone(),
            _ => Vec::new(),
        };
        extended.sort_by_key(|&sym| owner_path(sym).len());
        for sym in extended {
            let s = &model.symbols[sym];
            let key = resolver.owner_key(s.file, &owner_path(sym));
            resolver
                .members
                .entry(key.clone())
                .or_default()
                .entry(s.name.clone())
                .or_default()
                .push(sym);
            resolver.home.insert(sym, key);
        }

        // Enum cases and associated types first: a payload is told from an
        // extension's property by its case.
        for &file in &files {
            let info = &model.files[file];
            for field in &info.fields {
                let key = match field.owner_index.and_then(|i| info.symbols.get(i)) {
                    Some(&owner) => TypeKey::Repo(owner),
                    None => resolver.owner_key(file, &field.owner),
                };
                match field.kind {
                    FieldKind::Variant => {
                        resolver
                            .variants
                            .entry(key)
                            .or_default()
                            .insert(field.name.clone());
                    }
                    FieldKind::AssocType => {
                        resolver.associated.entry(key.clone()).or_default().insert(
                            field.name.clone(),
                            Field {
                                ty: field.ty.clone(),
                                file,
                                scope: match &key {
                                    TypeKey::Repo(sym) => Some(*sym),
                                    TypeKey::Ext(_) => None,
                                },
                                home: Some(key),
                            },
                        );
                    }
                    _ => {}
                }
            }
        }
        for &file in &files {
            let info = &model.files[file];
            for field in &info.fields {
                if !matches!(field.kind, FieldKind::Field | FieldKind::Inferred) {
                    continue;
                }
                let body_owner = field.owner_index.and_then(|i| info.symbols.get(i)).copied();
                let stored = |home: Option<TypeKey>, scope: Option<SymId>| Field {
                    ty: field.ty.clone(),
                    file,
                    home,
                    scope,
                };
                if let Some(owner) = body_owner {
                    let key = TypeKey::Repo(owner);
                    resolver
                        .fields
                        .entry(key.clone())
                        .or_default()
                        .entry(field.name.clone())
                        .or_default()
                        .push(stored(Some(key), Some(owner)));
                    continue;
                }
                let Some((last, outer)) = field.owner.split_last() else {
                    resolver.modules[resolver.module_of[&file]]
                        .vars
                        .entry(field.name.clone())
                        .or_default()
                        .push(stored(None, None));
                    continue;
                };
                // The payload of an enum case, or a property an extension adds.
                let case_of = (!outer.is_empty())
                    .then(|| resolver.owner_key(file, outer))
                    .filter(|key| resolver.variants.get(key).is_some_and(|v| v.contains(last)));
                match case_of {
                    // A case is declared in the body of its enum.
                    Some(key) => {
                        let scope = match &key {
                            TypeKey::Repo(sym) => Some(*sym),
                            TypeKey::Ext(_) => None,
                        };
                        resolver
                            .payloads
                            .entry((key.clone(), last.clone()))
                            .or_default()
                            .push((field.name.clone(), stored(Some(key), scope)));
                    }
                    None => {
                        let key = resolver.owner_key(file, &field.owner);
                        resolver
                            .fields
                            .entry(key.clone())
                            .or_default()
                            .entry(field.name.clone())
                            .or_default()
                            .push(stored(Some(key), None));
                    }
                }
            }
            for heritage in &info.heritage {
                let declared = heritage.child_index.and_then(|i| info.symbols.get(i));
                let key = match declared {
                    Some(&child) => TypeKey::Repo(child),
                    None => match &heritage.child {
                        TypeExpr::Named { path, .. } => resolver.owner_key(file, path),
                        _ => continue,
                    },
                };
                resolver
                    .supertypes
                    .entry(key.clone())
                    .or_default()
                    .push(Field {
                        ty: heritage.parent.clone(),
                        file,
                        home: Some(key),
                        scope: declared.copied(),
                    });
            }
        }
        resolver
    }

    // ------------------------------------------------------------------
    // Symbols
    // ------------------------------------------------------------------

    fn name(&self, sym: SymId) -> &str {
        &self.m.symbols[sym].name
    }

    fn has_decorator(&self, sym: SymId, decorator: &str) -> bool {
        self.m.symbols[sym]
            .decorators
            .iter()
            .any(|d| d == decorator)
    }

    /// A function, method or initializer: something a call can run. A
    /// computed property is code too, but it is read, not called.
    fn is_function(&self, sym: SymId) -> bool {
        self.m.symbols[sym].kind.is_callable()
            && !self.has_decorator(sym, "property")
            && !self.has_decorator(sym, "accessor")
    }

    fn is_protocol(&self, key: &TypeKey) -> bool {
        matches!(key, TypeKey::Repo(sym) if self.m.symbols[*sym].kind == Kind::Interface)
    }

    /// Can code in the file use the definition? It must be in a module
    /// the file sees, and in the file itself when it is `private` or
    /// `fileprivate`.
    fn sees(&self, from: FileIdx, sym: SymId) -> bool {
        let file = self.m.symbols[sym].file;
        if file != from
            && (self.has_decorator(sym, "private") || self.has_decorator(sym, "fileprivate"))
        {
            return false;
        }
        let Some(module) = self.module_of.get(&file) else {
            return false;
        };
        self.visible.get(&from).is_some_and(|v| v.contains(module))
    }

    /// What a module declares at its top under a name, as far as the file
    /// may use it.
    fn top_level(&self, module: usize, name: &str, from: FileIdx) -> Vec<SymId> {
        self.modules[module]
            .top
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| self.sees(from, s))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn visible_modules(&self, from: FileIdx) -> &[usize] {
        self.visible
            .get(&from)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn members_named(&self, key: &TypeKey, name: &str, from: FileIdx) -> Vec<SymId> {
        self.members
            .get(key)
            .and_then(|m| m.get(name))
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| self.sees(from, s))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn describe_ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Repo(sym, _) => self.m.symbols[*sym].name.clone(),
            Ty::Ext(name, _) => name.clone(),
            Ty::Meta(inner) => format!("{}.Type", self.describe_ty(inner)),
            Ty::Bound(bounds) => bounds
                .iter()
                .map(|b| self.describe_ty(b))
                .collect::<Vec<_>>()
                .join(" & "),
            Ty::Tuple(_) => "a tuple".to_string(),
            Ty::Function(..) => "a function".to_string(),
            Ty::Literal(kind) => format!("a {kind} literal"),
            Ty::Unknown => "an unknown type".to_string(),
        }
    }

    fn ty_of_key(&self, key: &TypeKey) -> Ty {
        match key {
            TypeKey::Repo(sym) => Ty::Repo(*sym, Vec::new()),
            TypeKey::Ext(name) => Ty::Ext(name.clone(), Vec::new()),
        }
    }

    // ------------------------------------------------------------------
    // Types by name
    // ------------------------------------------------------------------

    /// The type an extension or a nested-type path names, from the top of a
    /// file's module scope. A path that leaves the repository is the
    /// external type of that name.
    fn owner_key(&self, file: FileIdx, path: &[String]) -> TypeKey {
        self.repo_type_at(file, path, 0)
            .unwrap_or_else(|| TypeKey::Ext(external_name(path)))
    }

    fn repo_type_at(&self, file: FileIdx, path: &[String], depth: u32) -> Option<TypeKey> {
        if depth > 8 {
            return None;
        }
        let (first, rest) = path.split_first()?;
        let mut current: Option<SymId> = None;
        for &module in self.visible_modules(file) {
            let found: Vec<SymId> = self
                .top_level(module, first, file)
                .into_iter()
                .filter(|&s| self.m.symbols[s].kind.is_type())
                .collect();
            if let [only] = found.as_slice() {
                current = Some(*only);
                break;
            }
            if !found.is_empty() {
                return None;
            }
        }
        let mut key = self.through_alias(current?, depth)?;
        for segment in rest {
            let nested: Vec<SymId> = self
                .members
                .get(&key)
                .and_then(|m| m.get(segment))
                .map(|syms| {
                    syms.iter()
                        .copied()
                        .filter(|&s| self.m.symbols[s].kind.is_type())
                        .collect()
                })
                .unwrap_or_default();
            let [only] = nested.as_slice() else {
                return None;
            };
            key = self.through_alias(*only, depth)?;
        }
        Some(key)
    }

    /// The type a type symbol stands for: itself, or what an alias names.
    fn through_alias(&self, sym: SymId, depth: u32) -> Option<TypeKey> {
        let s = &self.m.symbols[sym];
        if s.kind != Kind::TypeAlias {
            return Some(TypeKey::Repo(sym));
        }
        match &s.facts.declared_type {
            Some(TypeExpr::Named { path, .. }) => Some(
                self.repo_type_at(s.file, path, depth + 1)
                    .unwrap_or_else(|| TypeKey::Ext(external_name(path))),
            ),
            _ => None,
        }
    }

    /// The type a member's body is written in, for a symbol nested anywhere
    /// inside it.
    fn member_around(&self, sym: SymId) -> Option<SymId> {
        let mut current = Some(sym);
        let mut guard = 0;
        while let Some(id) = current {
            if self.home.contains_key(&id) {
                return Some(id);
            }
            current = self.m.symbols[id].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }

    /// The types whose members code names without a qualifier, innermost
    /// first: the type it belongs to, then every type whose braces it is
    /// written inside. An extension is written at the top of a file, so
    /// nothing is around it: `extension Outer.Inner` does not see `Outer`.
    fn enclosing_types(&self, ctx: &Ctx) -> Vec<Ty> {
        let mut out: Vec<Ty> = Vec::new();
        let Some(innermost) = &ctx.self_ty else {
            return out;
        };
        out.push(innermost.clone());
        let push = |out: &mut Vec<Ty>, key: TypeKey| {
            if !out.iter().any(|t| t.key().as_ref() == Some(&key)) {
                out.push(self.ty_of_key(&key));
            }
        };
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            guard += 1;
            if guard > 64 {
                break;
            }
            let s = &self.m.symbols[sym];
            if s.kind.is_type() {
                push(&mut out, TypeKey::Repo(sym));
                // A type declared in `extension X { … }` is inside `X`.
                if s.parent.is_none() {
                    if let Some(extended) = self.home.get(&sym) {
                        push(&mut out, extended.clone());
                    }
                }
            }
            current = s.parent;
        }
        out
    }

    /// The context a definition's body is written in.
    fn ctx_of(&self, sym: SymId) -> Ctx {
        let s = &self.m.symbols[sym];
        if s.kind.is_type() {
            return Ctx {
                file: s.file,
                sym: Some(sym),
                self_ty: Some(Ty::Repo(sym, Vec::new())),
                is_static: None,
                subst: Vec::new(),
            };
        }
        let member = self.member_around(sym);
        Ctx {
            file: s.file,
            sym: Some(sym),
            self_ty: member
                .and_then(|m| self.home.get(&m))
                .map(|key| self.ty_of_key(key)),
            // The body of an initializer works on an instance.
            is_static: member.map(|m| {
                let facts = &self.m.symbols[m].facts;
                !facts.has_receiver && self.name(m) != "init"
            }),
            subst: Vec::new(),
        }
    }

    /// The context of a member reached through a receiver of type `through`.
    fn member_ctx(&self, member: SymId, through: Option<&Ty>) -> Ctx {
        let mut ctx = self.ctx_of(member);
        if let Some(through) = through {
            ctx.subst = self.substitution(through);
            ctx.self_ty = Some(through.clone());
        }
        ctx
    }

    /// Generic arguments of a value's type, by parameter name.
    fn substitution(&self, ty: &Ty) -> Vec<(String, Ty)> {
        let Ty::Repo(sym, args) = ty else {
            return Vec::new();
        };
        let params = &self.m.symbols[*sym].facts.type_args;
        if params.len() != args.len() {
            return Vec::new();
        }
        params
            .iter()
            .zip(args)
            .filter_map(|(param, arg)| match param {
                TypeExpr::Named { path, .. } if path.len() == 1 && *arg != Ty::Unknown => {
                    Some((path[0].clone(), arg.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn field_ctx(&self, field: &Field, through: Option<&Ty>) -> Ctx {
        Ctx {
            file: field.file,
            sym: field.scope,
            self_ty: through
                .cloned()
                .or_else(|| field.home.as_ref().map(|k| self.ty_of_key(k))),
            is_static: None,
            subst: through.map(|t| self.substitution(t)).unwrap_or_default(),
        }
    }

    /// A generic parameter in scope, as the type its bounds describe.
    fn generic_param(&self, name: &str, ctx: &Ctx, depth: u32) -> Option<Ty> {
        if let Some((_, ty)) = ctx.subst.iter().find(|(n, _)| n == name) {
            return Some(ty.clone());
        }
        let bound = |bounds: &[TypeExpr]| {
            Ty::Bound(
                bounds
                    .iter()
                    .map(|b| self.eval(b, ctx, depth + 1))
                    .filter(|t| *t != Ty::Unknown)
                    .collect(),
            )
        };
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            let facts = &self.m.symbols[sym].facts;
            if let Some((_, bounds)) = facts.type_params.iter().find(|(n, _)| n == name) {
                return Some(bound(bounds));
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        // A member of an extension sees the parameters of the extended type.
        if let Some(Ty::Repo(sym, _)) = &ctx.self_ty {
            let facts = &self.m.symbols[*sym].facts;
            if let Some((_, bounds)) = facts.type_params.iter().find(|(n, _)| n == name) {
                return Some(bound(bounds));
            }
        }
        None
    }

    /// What type symbols stand for, as the type of a value.
    fn type_of_symbols(&self, syms: &[SymId], args: &[TypeExpr], ctx: &Ctx, depth: u32) -> Ty {
        let [sym] = syms else {
            // Several definitions of one name: nothing picks one.
            return Ty::Unknown;
        };
        let s = &self.m.symbols[*sym];
        if s.kind == Kind::TypeAlias {
            // The alias's target is written where the alias is declared.
            let alias_ctx = match s.parent {
                Some(parent) => self.ctx_of(parent),
                None => Ctx {
                    file: s.file,
                    sym: None,
                    self_ty: self.home.get(sym).map(|k| self.ty_of_key(k)),
                    is_static: None,
                    subst: Vec::new(),
                },
            };
            return match &s.facts.declared_type {
                Some(target) => self.eval(target, &alias_ctx, depth + 1),
                None => Ty::Unknown,
            };
        }
        Ty::Repo(
            *sym,
            args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect(),
        )
    }

    /// A type a value of `ty` has as a member: a nested type, an alias or
    /// an associated type.
    fn member_type_named(&self, ty: &Ty, name: &str, ctx: &Ctx, depth: u32) -> Option<Ty> {
        if let Ty::Bound(bounds) = ty {
            return bounds
                .iter()
                .find_map(|b| self.member_type_named(b, name, ctx, depth));
        }
        let key = ty.key()?;
        let lineage = self.lineage(&key);
        for owner in lineage.classes.iter().chain(&lineage.protocols) {
            let types: Vec<SymId> = self
                .members_named(owner, name, ctx.file)
                .into_iter()
                .filter(|&s| self.m.symbols[s].kind.is_type())
                .collect();
            if !types.is_empty() {
                return Some(self.type_of_symbols(&types, &[], ctx, depth));
            }
            if let Some(field) = self.associated.get(owner).and_then(|a| a.get(name)) {
                let field_ctx = self.field_ctx(field, None);
                return Some(self.eval(&field.ty, &field_ctx, depth + 1));
            }
        }
        None
    }

    /// The type a name stands for where it is written.
    fn type_named(&self, name: &str, args: &[TypeExpr], ctx: &Ctx, depth: u32) -> Option<Ty> {
        if let Some(param) = self.generic_param(name, ctx, depth) {
            return Some(param);
        }
        // Types declared in the enclosing functions.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            let found: Vec<SymId> = self
                .locals
                .get(&sym)
                .and_then(|l| l.get(name))
                .map(|syms| {
                    syms.iter()
                        .copied()
                        .filter(|&s| self.m.symbols[s].kind.is_type())
                        .collect()
                })
                .unwrap_or_default();
            if !found.is_empty() {
                return Some(self.type_of_symbols(&found, args, ctx, depth));
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        for enclosing in self.enclosing_types(ctx) {
            // The type itself, by its own name.
            if let Ty::Repo(sym, _) = &enclosing {
                if self.name(*sym) == name && args.is_empty() {
                    return Some(enclosing);
                }
            }
            if let Some(found) = self.member_type_named(&enclosing, name, ctx, depth) {
                return Some(match found {
                    Ty::Repo(sym, _) if !args.is_empty() => Ty::Repo(
                        sym,
                        args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect(),
                    ),
                    other => other,
                });
            }
        }
        for &module in self.visible_modules(ctx.file) {
            let found: Vec<SymId> = self
                .top_level(module, name, ctx.file)
                .into_iter()
                .filter(|&s| self.m.symbols[s].kind.is_type())
                .collect();
            if !found.is_empty() {
                return Some(self.type_of_symbols(&found, args, ctx, depth));
            }
        }
        None
    }

    /// May a name that resolves to nothing be a generic parameter or an
    /// associated type the index cannot see? True inside a protocol and
    /// inside an extension of a type defined elsewhere.
    fn open_names(&self, ctx: &Ctx) -> bool {
        match &ctx.self_ty {
            Some(Ty::Repo(sym, _)) => {
                let key = TypeKey::Repo(*sym);
                self.is_protocol(&key)
                    || self
                        .lineage(&key)
                        .protocols
                        .iter()
                        .any(|p| matches!(p, TypeKey::Ext(_)))
            }
            Some(_) => true,
            None => false,
        }
    }

    /// The type a written type names.
    fn named_type(&self, path: &[String], args: &[TypeExpr], ctx: &Ctx, depth: u32) -> Ty {
        let Some((first, rest)) = path.split_first() else {
            return Ty::Unknown;
        };
        let first_args: &[TypeExpr] = if rest.is_empty() { args } else { &[] };
        // `Self.Element`: a member type of the enclosing type.
        let start = match (first.as_str(), &ctx.self_ty) {
            ("Self", Some(ty)) => Some(ty.clone()),
            _ => self.type_named(first, first_args, ctx, depth),
        };
        let Some(mut current) = start else {
            let evaluated = || args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect();
            return match rest {
                [] if std_swift::is_concrete(first) || std_swift::is_protocol(first) => {
                    Ty::Ext(first.clone(), evaluated())
                }
                [] if self.open_names(ctx) => Ty::Unknown,
                // `Swift.String`: the module is written out.
                [only] if first == "Swift" => Ty::Ext(only.clone(), evaluated()),
                _ => Ty::Ext(external_name(path), evaluated()),
            };
        };
        for (i, segment) in rest.iter().enumerate() {
            let last = i + 1 == rest.len();
            current = match self.member_type_named(&current, segment, ctx, depth) {
                Some(Ty::Repo(sym, _)) if last && !args.is_empty() => Ty::Repo(
                    sym,
                    args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect(),
                ),
                Some(found) => found,
                None => return Ty::Unknown,
            };
        }
        current
    }

    // ------------------------------------------------------------------
    // Hierarchy
    // ------------------------------------------------------------------

    fn lineage(&self, key: &TypeKey) -> Rc<Lineage> {
        if let Some(found) = self.lineages.borrow().get(key) {
            return found.clone();
        }
        // A cycle sees an empty lineage instead of recursing.
        self.lineages
            .borrow_mut()
            .insert(key.clone(), Rc::new(Lineage::default()));
        let mut lineage = Lineage::default();
        let mut seen: HashSet<TypeKey> = HashSet::new();
        self.collect_lineage(key, true, &mut lineage, &mut seen, 0);
        let lineage = Rc::new(lineage);
        self.lineages
            .borrow_mut()
            .insert(key.clone(), lineage.clone());
        lineage
    }

    fn collect_lineage(
        &self,
        key: &TypeKey,
        class_chain: bool,
        lineage: &mut Lineage,
        seen: &mut HashSet<TypeKey>,
        depth: u32,
    ) {
        if depth > 32 || !seen.insert(key.clone()) {
            return;
        }
        let protocol = self.is_protocol(key);
        if protocol || !class_chain {
            lineage.protocols.push(key.clone());
        } else {
            lineage.classes.push(key.clone());
        }
        if let TypeKey::Ext(name) = key {
            // What the standard library says about its own types.
            let known: &[&str] = if class_chain && std_swift::is_concrete(name) {
                std_swift::conformances(name)
            } else {
                std_swift::refines(name)
            };
            for parent in known {
                let parent = TypeKey::Ext(parent.to_string());
                if seen.insert(parent.clone()) {
                    lineage.protocols.push(parent);
                }
            }
        }
        let supertypes: Vec<Field> = self.supertypes.get(key).cloned().unwrap_or_default();
        for parent in supertypes {
            let ctx = self.field_ctx(&parent, None);
            let Some(parent_key) = self.eval(&parent.ty, &ctx, 1).key() else {
                continue;
            };
            // `enum Kind: String`: a raw type, not something inherited from.
            if matches!(&parent_key, TypeKey::Ext(name) if std_swift::is_concrete(name)) {
                continue;
            }
            // A superclass continues the class chain; anything else a class
            // or struct lists is a protocol.
            let is_class = class_chain
                && !protocol
                && matches!(&parent_key, TypeKey::Repo(sym) if self.m.symbols[*sym].kind == Kind::Class);
            self.collect_lineage(&parent_key, is_class, lineage, seen, depth + 1);
        }
    }

    /// Callable members named `name` that a value of `ty` has, grouped so
    /// that a group shadows the ones after it.
    fn method_levels(&self, ty: &Ty, name: &str, from: FileIdx) -> Vec<Vec<SymId>> {
        let mut levels: Vec<Vec<SymId>> = Vec::new();
        match ty {
            Ty::Bound(bounds) => {
                for bound in bounds {
                    levels.extend(self.method_levels(bound, name, from));
                }
            }
            Ty::Repo(..) | Ty::Ext(..) => {
                let Some(key) = ty.key() else {
                    return levels;
                };
                let lineage = self.lineage(&key);
                if self.is_protocol(&key) {
                    // A value known by its protocol calls the requirement,
                    // wherever in the hierarchy it is declared; an
                    // extension's member only where there is none.
                    let (requirements, added): (Vec<SymId>, Vec<SymId>) = lineage
                        .protocols
                        .iter()
                        .flat_map(|protocol| self.members_named(protocol, name, from))
                        .partition(|&s| self.m.symbols[s].parent.is_some());
                    levels.push(requirements);
                    levels.push(added);
                } else {
                    for class in &lineage.classes {
                        levels.push(self.members_named(class, name, from));
                    }
                    // What the extensions of its protocols add. A
                    // requirement is not a candidate: the type implements it.
                    let mut added = Vec::new();
                    for protocol in &lineage.protocols {
                        added.extend(
                            self.members_named(protocol, name, from)
                                .into_iter()
                                .filter(|&s| self.m.symbols[s].parent.is_none()),
                        );
                    }
                    levels.push(added);
                }
            }
            _ => {}
        }
        levels.retain(|level| !level.is_empty());
        levels
    }

    /// Can a trailing closure be passed to a parameter of this type? Not
    /// to one whose type is readably something other than a function.
    fn takes_closure(&self, param: &TypeExpr, ctx: &Ctx, depth: u32) -> bool {
        match self.eval(param, ctx, depth + 1).unwrapped() {
            Ty::Function(..) | Ty::Unknown | Ty::Bound(_) => true,
            Ty::Ext(name, _) => !std_swift::is_concrete(&name) && !std_swift::is_protocol(&name),
            Ty::Repo(..) | Ty::Tuple(_) | Ty::Meta(_) | Ty::Literal(_) => false,
        }
    }

    /// For each argument, the parameter of `sym` it is passed to; `None`
    /// when the labels cannot be a call of `sym`. `callee_ctx` is where the
    /// parameter types are written.
    fn alignment(
        &self,
        sym: SymId,
        labels: &[String],
        callee_ctx: &Ctx,
        depth: u32,
    ) -> Option<Vec<usize>> {
        let facts = &self.m.symbols[sym].facts;
        // Parameter types matter to the labels only for a trailing closure.
        let trailing = labels.iter().any(|l| l == "{}");
        let takes_closure = |i: usize| {
            !trailing
                || facts
                    .params
                    .get(i)
                    .is_none_or(|p| self.takes_closure(p, callee_ctx, depth))
        };
        align(&shapes(facts, &takes_closure), labels)
    }

    /// Is an argument of type `arg` readably not what a parameter of type
    /// `param` takes? Only where both are concrete types the index knows.
    fn conflicts(&self, param: &Ty, arg: &Ty) -> bool {
        let param = param.clone().unwrapped();
        let arg = arg.clone().unwrapped();
        let concrete = |sym: &SymId| !self.is_protocol(&TypeKey::Repo(*sym));
        if let Ty::Literal(kind) = &arg {
            // A literal is whatever type the parameter is, as long as that
            // type can be written as one. A type of the repository may be;
            // of the library's own, each is known.
            return match &param {
                Ty::Ext(name, _) => match std_swift::scalar_family(name) {
                    Some(family) => !std_swift::literal_fits(kind, family),
                    None => std_swift::is_concrete(name),
                },
                Ty::Meta(_) | Ty::Function(..) | Ty::Tuple(_) => true,
                _ => false,
            };
        }
        match (&param, &arg) {
            (Ty::Repo(p, _), Ty::Repo(a, _)) => {
                concrete(p)
                    && concrete(a)
                    && p != a
                    && !self
                        .lineage(&TypeKey::Repo(*a))
                        .classes
                        .contains(&TypeKey::Repo(*p))
            }
            (Ty::Repo(p, _), Ty::Ext(a, _)) => concrete(p) && std_swift::is_concrete(a),
            (Ty::Ext(p, _), Ty::Repo(a, _)) => std_swift::is_concrete(p) && concrete(a),
            (Ty::Ext(p, _), Ty::Ext(a, _)) => {
                match (std_swift::scalar_family(p), std_swift::scalar_family(a)) {
                    (Some(p), Some(a)) => p != a,
                    _ => false,
                }
            }
            // A type is not a value of a struct, a class or a collection,
            // and the other way round.
            (Ty::Meta(_), Ty::Meta(_)) => false,
            // Nor is it a value known by a protocol of the repository:
            // types do not conform to protocols.
            (Ty::Meta(_), other) | (other, Ty::Meta(_)) => match other {
                Ty::Repo(..) => true,
                Ty::Ext(name, _) => std_swift::is_concrete(name),
                Ty::Bound(bounds) => {
                    !bounds.is_empty() && bounds.iter().all(|b| matches!(b, Ty::Repo(..)))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Can a call with these arguments be a call of `sym`, reached through
    /// a receiver of type `through`? The labels must fit, and no argument
    /// may be readably of another type than its parameter.
    fn accepts(&self, sym: SymId, through: Option<&Ty>, args: &CallArgs, depth: u32) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let callee_ctx = self.member_ctx(sym, through);
        let Some(map) = self.alignment(sym, &args.labels, &callee_ctx, depth) else {
            return false;
        };
        let facts = &self.m.symbols[sym].facts;
        for (index, param) in map.into_iter().enumerate() {
            let Some(arg) = args.types.get(index).filter(|t| **t != Ty::Unknown) else {
                continue;
            };
            let Some(param) = facts.params.get(param) else {
                continue;
            };
            let param = self.eval(param, &callee_ctx, depth + 1);
            if self.conflicts(&param, arg) {
                return false;
            }
        }
        true
    }

    /// Does type `a` inherit from or refine type `b`?
    fn refines(&self, a: &TypeKey, b: &TypeKey) -> bool {
        if a == b {
            return false;
        }
        let lineage = self.lineage(a);
        lineage.protocols.contains(b) || lineage.classes.contains(b)
    }

    /// Among members of one name that all take the arguments, drop those
    /// another one replaces: a member of a protocol's extension gives way
    /// to the same member in an extension of a protocol that refines it.
    fn most_refined(&self, fit: Vec<SymId>) -> Vec<SymId> {
        if fit.len() < 2 {
            return fit;
        }
        let replaced = |x: SymId| {
            fit.iter().any(|&y| {
                y != x
                    && !params_differ(&self.m.symbols[x].facts, &self.m.symbols[y].facts)
                    && matches!(
                        (self.home.get(&y), self.home.get(&x)),
                        (Some(hy), Some(hx)) if self.refines(hy, hx)
                    )
            })
        };
        let kept: Vec<SymId> = fit.iter().copied().filter(|&x| !replaced(x)).collect();
        if kept.is_empty() {
            fit
        } else {
            kept
        }
    }

    /// Choose among members by argument labels and readable argument
    /// types. `want_static` keeps the members a type (true) or an instance
    /// (false) can be asked for; `through` is the receiver's type.
    fn pick(
        &self,
        levels: &[Vec<SymId>],
        args: &CallArgs,
        want_static: Option<bool>,
        through: Option<&Ty>,
        depth: u32,
    ) -> Pick {
        let callable = |sym: SymId| {
            self.is_function(sym)
                && want_static.is_none_or(|is_static| {
                    let facts = &self.m.symbols[sym].facts;
                    facts.has_receiver != is_static
                })
        };
        let mut named: Vec<SymId> = Vec::new();
        for (i, level) in levels.iter().enumerate() {
            let candidates: Vec<SymId> = level.iter().copied().filter(|&s| callable(s)).collect();
            named.extend(&candidates);
            let fit: Vec<SymId> = candidates
                .into_iter()
                .filter(|&s| self.accepts(s, through, args, depth))
                .collect();
            let fit = self.most_refined(fit);
            match fit.as_slice() {
                [] => continue,
                [only] => {
                    // A member further up that takes the same labels with
                    // other types is an overload, not something this one
                    // replaces.
                    let facts = &self.m.symbols[*only].facts;
                    let rivals: Vec<SymId> = levels[i + 1..]
                        .iter()
                        .flatten()
                        .copied()
                        .filter(|&s| {
                            callable(s)
                                && self.accepts(s, through, args, depth)
                                && params_differ(facts, &self.m.symbols[s].facts)
                        })
                        .collect();
                    if rivals.is_empty() {
                        return Pick::One(*only);
                    }
                    let mut all = vec![*only];
                    all.extend(rivals);
                    return Pick::Many(all);
                }
                _ => return Pick::Many(fit),
            }
        }
        if named.is_empty() {
            Pick::None
        } else {
            Pick::Unfit(named)
        }
    }

    /// A property a value of `ty` has, with the type it is declared on.
    fn find_field(&self, ty: &Ty, name: &str, from: FileIdx) -> Option<Field> {
        if let Ty::Bound(bounds) = ty {
            return bounds.iter().find_map(|b| self.find_field(b, name, from));
        }
        let key = ty.key()?;
        let lineage = self.lineage(&key);
        for owner in lineage.classes.iter().chain(&lineage.protocols) {
            let Some(found) = self.fields.get(owner).and_then(|f| f.get(name)) else {
                continue;
            };
            let visible: Vec<&Field> = found
                .iter()
                .filter(|f| {
                    self.module_of
                        .get(&f.file)
                        .is_some_and(|m| self.visible_modules(from).contains(m))
                })
                .collect();
            match visible.as_slice() {
                [] => continue,
                [first, rest @ ..] => {
                    // Declared more than once (`#if` branches): only when
                    // they agree.
                    if rest.iter().all(|f| f.ty == first.ty) {
                        return Some((*first).clone());
                    }
                    return None;
                }
            }
        }
        None
    }

    // ------------------------------------------------------------------
    // Types of expressions
    // ------------------------------------------------------------------

    fn eval(&self, expr: &TypeExpr, ctx: &Ctx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Unknown => Ty::Unknown,
            TypeExpr::Named { path, args } => match path.first().map(String::as_str) {
                Some("Self") if path.len() == 1 => ctx.self_ty.clone().unwrap_or(Ty::Unknown),
                Some("#super") => self.superclass(ctx),
                Some("#meta") => match args.first().map(|a| self.eval(a, ctx, depth + 1)) {
                    Some(Ty::Unknown) | None => Ty::Unknown,
                    Some(inner) => Ty::Meta(Box::new(inner)),
                },
                Some("#fn") => {
                    let mut types = args.iter().map(|a| self.eval(a, ctx, depth + 1));
                    let result = types.next().unwrap_or(Ty::Unknown);
                    Ty::Function(types.collect(), Box::new(result))
                }
                Some("#arg") => match (path.get(1), path.get(2), args.first()) {
                    (Some(label), Some(index), Some(call)) => {
                        let index = index.parse().unwrap_or(0);
                        self.argument_type(call, label, index, ctx, depth + 1)
                    }
                    _ => Ty::Unknown,
                },
                Some("#param") => {
                    let index: usize = path.get(1).and_then(|k| k.parse().ok()).unwrap_or(0);
                    let function = args
                        .first()
                        .map(|a| self.eval(a, ctx, depth + 1))
                        .unwrap_or(Ty::Unknown);
                    match function.unwrapped() {
                        Ty::Function(params, _) => match params.as_slice() {
                            // A closure may take the elements of one tuple
                            // parameter apart.
                            [Ty::Tuple(items)] if index > 0 => {
                                items.get(index).cloned().unwrap_or(Ty::Unknown)
                            }
                            _ => params.get(index).cloned().unwrap_or(Ty::Unknown),
                        },
                        _ => Ty::Unknown,
                    }
                }
                Some("#literal") => match path.get(1) {
                    Some(kind) => Ty::Literal(kind.clone()),
                    None => Ty::Unknown,
                },
                Some("#return") => {
                    let function = args
                        .first()
                        .map(|a| self.eval(a, ctx, depth + 1))
                        .unwrap_or(Ty::Unknown);
                    match function.unwrapped() {
                        Ty::Function(_, result) => *result,
                        _ => Ty::Unknown,
                    }
                }
                Some("#payload") => match (path.get(1), path.get(2), args.first()) {
                    (Some(case), Some(index), Some(subject)) => {
                        let subject = self.eval(subject, ctx, depth + 1);
                        let index: usize = index.parse().unwrap_or(0);
                        match (&subject, case.as_str()) {
                            // `case .some(let x)`: what an optional wraps.
                            (Ty::Ext(name, wrapped), "some")
                                if name == "Optional" && wrapped.len() == 1 && index == 0 =>
                            {
                                wrapped[0].clone()
                            }
                            _ => self.payload_type(&subject.unwrapped(), case, index, depth + 1),
                        }
                    }
                    _ => Ty::Unknown,
                },
                _ => self.named_type(path, args, ctx, depth),
            },
            TypeExpr::Item { path } => match path.as_slice() {
                [name] => self.value_named(name, ctx, depth),
                _ => Ty::Unknown,
            },
            TypeExpr::Call {
                form,
                name,
                qualifier,
                receiver,
            } => {
                if name == "subscript" {
                    if let Some(receiver) = receiver {
                        let base = self.eval(receiver, ctx, depth + 1);
                        return self.subscript_value(&base, qualifier, ctx, depth + 1);
                    }
                }
                let args = CallArgs::labelled(qualifier);
                self.call_outcome(*form, name, &args, receiver.as_deref(), ctx, depth + 1)
                    .value
            }
            TypeExpr::Field { base, name } => {
                let base = self.eval(base, ctx, depth + 1);
                self.member_value(&base, name, ctx, depth + 1)
            }
            TypeExpr::Inner(inner) => {
                let sequence = self.eval(inner, ctx, depth + 1);
                self.element_of(&sequence, ctx, depth + 1)
            }
            TypeExpr::Deref(inner) => self.eval(inner, ctx, depth + 1).unwrapped(),
            TypeExpr::TupleElem { base, index } => match self.eval(base, ctx, depth + 1) {
                Ty::Tuple(items) => items.get(*index).cloned().unwrap_or(Ty::Unknown),
                _ => Ty::Unknown,
            },
            TypeExpr::Tuple(items) => {
                Ty::Tuple(items.iter().map(|i| self.eval(i, ctx, depth + 1)).collect())
            }
            TypeExpr::Bound(items) => Ty::Bound(
                items
                    .iter()
                    .map(|i| self.eval(i, ctx, depth + 1))
                    .filter(|t| *t != Ty::Unknown)
                    .collect(),
            ),
            TypeExpr::Union(items) => {
                // Alternatives of one expression have one type: any that is
                // known gives it, unless two disagree.
                let mut known: Vec<Ty> = Vec::new();
                for item in items {
                    let ty = self.eval(item, ctx, depth + 1).unwrapped();
                    if ty != Ty::Unknown && !known.contains(&ty) {
                        known.push(ty);
                    }
                }
                match known.len() {
                    1 => known.remove(0),
                    _ => Ty::Unknown,
                }
            }
        }
    }

    /// `super`: the superclass of the enclosing class.
    fn superclass(&self, ctx: &Ctx) -> Ty {
        let Some(key) = ctx.self_ty.as_ref().and_then(Ty::key) else {
            return Ty::Unknown;
        };
        match self.lineage(&key).classes.get(1) {
            Some(parent) => self.ty_of_key(parent),
            None => {
                // The superclass is not in the repository.
                let external = self
                    .supertypes
                    .get(&key)
                    .and_then(|s| s.first())
                    .map(|parent| {
                        let parent_ctx = self.field_ctx(parent, None);
                        self.eval(&parent.ty, &parent_ctx, 1)
                    });
                match external {
                    Some(Ty::Ext(name, args)) => Ty::Ext(name, args),
                    _ => Ty::Unknown,
                }
            }
        }
    }

    /// A bare identifier that is not a local: a property reached through
    /// implicit `self`, a type, a generic parameter or a global.
    fn value_named(&self, name: &str, ctx: &Ctx, depth: u32) -> Ty {
        if name == "Self" {
            return match &ctx.self_ty {
                Some(ty) => Ty::Meta(Box::new(ty.clone())),
                None => Ty::Unknown,
            };
        }
        for enclosing in self.enclosing_types(ctx) {
            if let Some(field) = self.find_field(&enclosing, name, ctx.file) {
                let field_ctx = self.field_ctx(&field, Some(&enclosing));
                return self.eval(&field.ty, &field_ctx, depth + 1);
            }
        }
        if let Some(ty) = self.type_named(name, &[], ctx, depth) {
            return Ty::Meta(Box::new(ty));
        }
        for &module in self.visible_modules(ctx.file) {
            if let Some(found) = self.modules[module].vars.get(name) {
                return match found.as_slice() {
                    [only] => {
                        let var_ctx = self.field_ctx(only, None);
                        self.eval(&only.ty, &var_ctx, depth + 1)
                    }
                    _ => Ty::Unknown,
                };
            }
        }
        if std_swift::is_concrete(name) {
            return Ty::Meta(Box::new(Ty::ext(name)));
        }
        Ty::Unknown
    }

    /// The value of `base.name`.
    fn member_value(&self, base: &Ty, name: &str, ctx: &Ctx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match base {
            Ty::Meta(inner) => {
                if let Ty::Ext(type_name, args) = &**inner {
                    if type_name == "Optional" && args.len() == 1 {
                        // `.none`, or a member of the wrapped type.
                        return match name {
                            "none" | "some" => (**inner).clone(),
                            _ => self.member_value(
                                &Ty::Meta(Box::new(args[0].clone())),
                                name,
                                ctx,
                                depth + 1,
                            ),
                        };
                    }
                }
                let Some(key) = inner.key() else {
                    return Ty::Unknown;
                };
                let lineage = self.lineage(&key);
                if lineage
                    .classes
                    .iter()
                    .any(|k| self.variants.get(k).is_some_and(|v| v.contains(name)))
                {
                    return (**inner).clone();
                }
                if let Some(field) = self.find_field(inner, name, ctx.file) {
                    let field_ctx = self.field_ctx(&field, Some(inner));
                    return self.eval(&field.ty, &field_ctx, depth + 1);
                }
                match self.member_type_named(inner, name, ctx, depth) {
                    Some(nested) => Ty::Meta(Box::new(nested)),
                    None => Ty::Unknown,
                }
            }
            Ty::Repo(..) | Ty::Ext(..) | Ty::Bound(..) => {
                if let Some(field) = self.find_field(base, name, ctx.file) {
                    let field_ctx = self.field_ctx(&field, Some(base));
                    return self.eval(&field.ty, &field_ctx, depth + 1);
                }
                self.library_member(base, name, &[], ctx, depth)
            }
            _ => Ty::Unknown,
        }
    }

    /// Type of the payload element `index` of an enum case.
    fn payload_type(&self, subject: &Ty, case: &str, index: usize, depth: u32) -> Ty {
        let Some(key) = subject.key() else {
            return Ty::Unknown;
        };
        let Some(payload) = self.payloads.get(&(key, case.to_string())) else {
            return Ty::Unknown;
        };
        match payload.get(index) {
            Some((_, field)) => {
                let ctx = self.field_ctx(field, Some(subject));
                self.eval(&field.ty, &ctx, depth + 1)
            }
            None => Ty::Unknown,
        }
    }

    /// What a sequence holds.
    fn element_of(&self, sequence: &Ty, ctx: &Ctx, depth: u32) -> Ty {
        match sequence {
            Ty::Ext(name, args) => match (name.as_str(), args.as_slice()) {
                (name, [element]) if std_swift::is_array(name) || name == "Set" => element.clone(),
                ("Dictionary", [key, value]) => Ty::Tuple(vec![key.clone(), value.clone()]),
                ("EnumeratedSequence", [element]) => {
                    Ty::Tuple(vec![Ty::ext("Int"), element.clone()])
                }
                ("Range" | "ClosedRange", [bound]) => bound.clone(),
                (name, _) if std_swift::is_string(name) => Ty::ext("Character"),
                _ => Ty::Unknown,
            },
            Ty::Repo(..) => {
                // A collection of the repository says what it holds: an
                // `Element` alias, or the one subscript it declares.
                if let Some(element) = self.member_type_named(sequence, "Element", ctx, depth) {
                    return element;
                }
                let subscripts: Vec<SymId> = self
                    .method_levels(sequence, "subscript", ctx.file)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                match subscripts.as_slice() {
                    [only] => self.declared_type(*only, Some(sequence), depth),
                    _ => Ty::Unknown,
                }
            }
            _ => Ty::Unknown,
        }
    }

    /// Is the value a sequence of the standard library's kind?
    fn is_sequence(&self, ty: &Ty) -> bool {
        match ty.key() {
            Some(key) => self
                .lineage(&key)
                .protocols
                .iter()
                .any(|p| matches!(p, TypeKey::Ext(name) if name == "Sequence")),
            None => false,
        }
    }

    /// What a member the standard library defines gives: `items.first`,
    /// `text.lowercased()`.
    fn library_member(
        &self,
        base: &Ty,
        name: &str,
        labels: &[String],
        ctx: &Ctx,
        depth: u32,
    ) -> Ty {
        if let Ty::Ext(type_name, args) = base {
            match (type_name.as_str(), name, args.as_slice()) {
                ("Dictionary", "keys", [key, _]) => return Ty::array(key.clone()),
                ("Dictionary", "values", [_, value]) => return Ty::array(value.clone()),
                ("Dictionary", "removeValue" | "updateValue", [_, value]) => {
                    return Ty::optional(value.clone())
                }
                ("Dictionary", "filter", _) => return base.clone(),
                ("Set", "filter", _) => return base.clone(),
                (type_name, _, _) if std_swift::is_string(type_name) => {
                    match std_swift::string_member(name) {
                        Some(Gives::String) => return Ty::ext("String"),
                        Some(Gives::Bool) => return Ty::ext("Bool"),
                        _ => {}
                    }
                    if matches!(name, "split" | "components") {
                        return Ty::array(Ty::ext("String"));
                    }
                    // A part of a string is a string again.
                    if std_swift::sequence_member(name) == Some(Gives::Elements) {
                        return Ty::ext("Substring");
                    }
                }
                _ => {}
            }
        }
        if matches!(name, "description" | "debugDescription") && labels.is_empty() {
            return Ty::ext("String");
        }
        if !self.is_sequence(base) {
            return Ty::Unknown;
        }
        let element = self.element_of(base, ctx, depth + 1);
        match std_swift::sequence_member(name) {
            Some(Gives::Element) => element,
            Some(Gives::OptionalElement) => Ty::optional(element),
            Some(Gives::Elements) => Ty::array(element),
            Some(Gives::Enumerated) => Ty::Ext("EnumeratedSequence".to_string(), vec![element]),
            Some(Gives::Int) => Ty::ext("Int"),
            Some(Gives::Bool) => Ty::ext("Bool"),
            // `joined` gives text when the elements are text.
            Some(Gives::String) => match &element {
                Ty::Ext(name, _) if std_swift::is_string(name) || name == "Character" => {
                    Ty::ext("String")
                }
                _ => Ty::Unknown,
            },
            None => Ty::Unknown,
        }
    }

    /// `base[…]`.
    fn subscript_value(&self, base: &Ty, labels: &[String], ctx: &Ctx, depth: u32) -> Ty {
        let base = base.clone().unwrapped();
        let ranged = labels.iter().any(|l| l == "...");
        match &base {
            Ty::Ext(name, args) => match (name.as_str(), args.as_slice()) {
                (name, [element]) if std_swift::is_array(name) => {
                    if ranged {
                        base.clone()
                    } else {
                        element.clone()
                    }
                }
                ("Dictionary", [_, value]) => {
                    if labels.iter().any(|l| l == "default") {
                        value.clone()
                    } else {
                        Ty::optional(value.clone())
                    }
                }
                (name, _) if std_swift::is_string(name) => {
                    if ranged {
                        Ty::ext("Substring")
                    } else {
                        Ty::ext("Character")
                    }
                }
                _ => Ty::Unknown,
            },
            Ty::Repo(..) | Ty::Bound(..) => {
                let levels = self.method_levels(&base, "subscript", ctx.file);
                let declared: Vec<SymId> = levels.into_iter().flatten().collect();
                match declared.as_slice() {
                    [only] => self.declared_type(*only, Some(&base), depth),
                    _ => Ty::Unknown,
                }
            }
            _ => Ty::Unknown,
        }
    }

    /// The declared result of a function, or type of a property, reached
    /// through a receiver.
    fn declared_type(&self, sym: SymId, through: Option<&Ty>, depth: u32) -> Ty {
        match &self.m.symbols[sym].facts.declared_type {
            Some(declared) => {
                let ctx = self.member_ctx(sym, through);
                self.eval(declared, &ctx, depth + 1)
            }
            None => Ty::Unknown,
        }
    }

    /// The declared type of the parameter an argument of `call` goes to.
    fn argument_type(
        &self,
        call: &TypeExpr,
        label: &str,
        index: usize,
        ctx: &Ctx,
        depth: u32,
    ) -> Ty {
        let TypeExpr::Call {
            form,
            name,
            qualifier,
            receiver,
        } = call
        else {
            return Ty::Unknown;
        };
        let args = CallArgs::labelled(qualifier);
        let outcome = self.call_outcome(*form, name, &args, receiver.as_deref(), ctx, depth + 1);
        match outcome.callee {
            Callee::Function(sym, callee_ctx) => {
                let facts = &self.m.symbols[sym].facts;
                let Some(map) = self.alignment(sym, qualifier, &callee_ctx, depth) else {
                    return Ty::Unknown;
                };
                match map.get(index).and_then(|&p| facts.params.get(p)) {
                    Some(param) => self.eval(param, &callee_ctx, depth + 1),
                    None => Ty::Unknown,
                }
            }
            Callee::Memberwise(ty) => self.member_value(&ty, label, ctx, depth + 1),
            Callee::Case(key, case, enum_ty) => {
                let Some(payload) = self.payloads.get(&(key, case)) else {
                    return Ty::Unknown;
                };
                let element = payload
                    .iter()
                    .find(|(name, _)| label != "_" && name == label)
                    .or_else(|| payload.get(index));
                match element {
                    Some((_, field)) => {
                        let field_ctx = self.field_ctx(field, Some(&enum_ty));
                        self.eval(&field.ty, &field_ctx, depth + 1)
                    }
                    None => Ty::Unknown,
                }
            }
            Callee::Sequence(element) => {
                let closure = label == "{}"
                    || matches!(label, "where" | "by" | "while" | "whereSeparator")
                    || (label == "_"
                        && matches!(
                            name.as_str(),
                            "map"
                                | "flatMap"
                                | "compactMap"
                                | "filter"
                                | "forEach"
                                | "allSatisfy"
                                | "mapValues"
                                | "compactMapValues"
                        ));
                if closure && std_swift::takes_element_closure(name) {
                    let params = match name.as_str() {
                        "sorted" | "sort" | "min" | "max" => vec![element.clone(), element],
                        "reduce" => vec![Ty::Unknown, element],
                        _ => vec![element],
                    };
                    Ty::Function(params, Box::new(Ty::Unknown))
                } else if matches!(
                    (name.as_str(), label),
                    ("append" | "contains" | "insert" | "remove" | "update", "_")
                        | ("firstIndex" | "lastIndex", "of")
                        | ("update", "with")
                ) {
                    element
                } else {
                    Ty::Unknown
                }
            }
            Callee::None => Ty::Unknown,
        }
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn linked(&self, target: SymId, ctx: &Ctx, via: Via, evidence: String) -> Decision {
        let label = match via {
            Via::Receiver => Label::ReceiverType,
            Via::Qualified => Label::Qualified,
            Via::Scope => {
                let file = self.m.symbols[target].file;
                if file == ctx.file {
                    Label::SameFile
                } else if self.module_of.get(&file) == self.module_of.get(&ctx.file) {
                    Label::Scope
                } else {
                    Label::Import
                }
            }
        };
        Decision::linked(target, label, evidence)
    }

    /// A name the index has no definition for where the call can see one.
    /// It is outside the repository only if nothing in the repository goes
    /// by that name; otherwise the index cannot tell.
    fn absent(&self, name: &str, what: String) -> Decision {
        let same_named: Vec<SymId> = self
            .m
            .by_name
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| {
                        self.m.language_of(s) == Some(Language::Swift)
                            && (self.is_function(s) || self.m.symbols[s].kind.is_type())
                    })
                    .take(MAX_CANDIDATES)
                    .collect()
            })
            .unwrap_or_default();
        if same_named.is_empty() {
            return Decision::unlinked(
                Label::External,
                format!("{what}; nothing in the repository is named `{name}`"),
            );
        }
        let mut decision = Decision::unlinked(Label::Unknown, what);
        decision.candidates = same_named;
        decision
    }

    /// A member the repository does not give a type of the standard
    /// library. It is the library's own, unless an extension somewhere in
    /// the repository adds that name to a library type: the index describes
    /// library values approximately and may have the wrong one.
    fn absent_on_library(&self, name: &str, what: String) -> Decision {
        let added: Vec<SymId> = self
            .m
            .by_name
            .get(name)
            .map(|syms| {
                syms.iter()
                    .copied()
                    .filter(|&s| {
                        self.is_function(s) && matches!(self.home.get(&s), Some(TypeKey::Ext(_)))
                    })
                    .take(MAX_CANDIDATES)
                    .collect()
            })
            .unwrap_or_default();
        if added.is_empty() {
            return Decision::unlinked(Label::External, what);
        }
        let mut decision = Decision::unlinked(
            Label::Unknown,
            format!("{what}; an extension in the repository adds `{name}` to a library type"),
        );
        decision.candidates = added;
        decision
    }

    fn call_outcome(
        &self,
        form: CallForm,
        name: &str,
        args: &CallArgs,
        receiver: Option<&TypeExpr>,
        ctx: &Ctx,
        depth: u32,
    ) -> Outcome {
        if depth > MAX_DEPTH {
            return Outcome::unlinked(Label::Unknown, "the expression nests too deeply to follow");
        }
        match (form, receiver) {
            (CallForm::Method | CallForm::Path, Some(receiver)) => {
                let ty = self.eval(receiver, ctx, depth + 1);
                self.member_call(&ty, name, args, ctx, depth + 1)
            }
            (CallForm::Method | CallForm::Path, None) => Outcome {
                decision: self.absent(
                    name,
                    format!("nothing states the type `.{name}` is a member of"),
                ),
                value: Ty::Unknown,
                callee: Callee::None,
            },
            // `@Name(…)`: the initializer of the type the attribute names.
            (CallForm::New, _) => match self.type_named(name, &[], ctx, depth) {
                Some(ty) => self.init_call(&ty, args, ctx, depth + 1),
                None => Outcome {
                    decision: self.absent(name, format!("no type `{name}` is in scope")),
                    value: Ty::Unknown,
                    callee: Callee::None,
                },
            },
            _ => self.free_call(name, args, ctx, depth + 1),
        }
    }

    /// Link a call to what `pick` chose among same-named functions.
    #[allow(clippy::too_many_arguments)]
    fn picked(
        &self,
        pick: Pick,
        name: &str,
        through: Option<&Ty>,
        ctx: &Ctx,
        via: Via,
        how: &str,
        depth: u32,
    ) -> Option<Outcome> {
        match pick {
            Pick::One(target) => {
                let callee_ctx = self.member_ctx(target, through);
                Some(Outcome {
                    decision: self.linked(target, ctx, via, format!("{how} `{name}`")),
                    value: self.declared_type(target, through, depth),
                    callee: Callee::Function(target, callee_ctx),
                })
            }
            Pick::Many(candidates) => Some(Outcome {
                decision: Decision::ambiguous(
                    candidates,
                    format!("{how} `{name}`: several definitions take these argument labels"),
                ),
                value: Ty::Unknown,
                callee: Callee::None,
            }),
            Pick::Unfit(candidates) => {
                let mut decision = Decision::unlinked(
                    Label::Unknown,
                    format!("{how} `{name}`: no definition takes these argument labels"),
                );
                decision.candidates = candidates.into_iter().take(MAX_CANDIDATES).collect();
                Some(Outcome {
                    decision,
                    value: Ty::Unknown,
                    callee: Callee::None,
                })
            }
            Pick::None => None,
        }
    }

    /// `name(…)`: a bare name.
    fn free_call(&self, name: &str, args: &CallArgs, ctx: &Ctx, depth: u32) -> Outcome {
        // Functions and types declared in the enclosing functions.
        let mut current = ctx.sym;
        let mut guard = 0;
        while let Some(sym) = current {
            if let Some(found) = self.locals.get(&sym).and_then(|l| l.get(name)) {
                let found: Vec<SymId> = found
                    .iter()
                    .copied()
                    .filter(|&s| self.is_function(s) || self.m.symbols[s].kind.is_type())
                    .collect();
                if !found.is_empty() {
                    return self.call_named(&found, name, args, ctx, "local", depth);
                }
            }
            current = self.m.symbols[sym].parent;
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        // `T(…)`, `Self(…)`: an initializer of what the name stands for.
        if name == "Self" {
            if let Some(ty) = &ctx.self_ty {
                return self.init_call(ty, args, ctx, depth);
            }
        }
        if let Some(param) = self.generic_param(name, ctx, depth) {
            return self.init_call(&param, args, ctx, depth);
        }
        // Members of the enclosing types: implicit `self`. The innermost
        // type that has the name decides.
        for (level, enclosing) in self.enclosing_types(ctx).iter().enumerate() {
            let innermost = level == 0;
            let want_static = if innermost { ctx.is_static } else { Some(true) };
            let levels = self.method_levels(enclosing, name, ctx.file);
            let pick = self.pick(&levels, args, want_static, Some(enclosing), depth);
            if let Some(outcome) = self.picked(
                pick,
                name,
                Some(enclosing),
                ctx,
                Via::Scope,
                &format!("member of `{}`", self.describe_ty(enclosing)),
                depth,
            ) {
                return outcome;
            }
            if let Some(nested) = self.member_type_named(enclosing, name, ctx, depth) {
                return self.init_call(&nested, args, ctx, depth);
            }
            if self.find_field(enclosing, name, ctx.file).is_some() {
                return Outcome::unlinked(
                    Label::Local,
                    format!("`{name}` is a property holding a value that is called"),
                );
            }
        }
        // The module, then the modules the file imports.
        for &module in self.visible_modules(ctx.file) {
            let found: Vec<SymId> = self
                .top_level(module, name, ctx.file)
                .into_iter()
                .filter(|&s| self.is_function(s) || self.m.symbols[s].kind.is_type())
                .collect();
            if !found.is_empty() {
                return self.call_named(&found, name, args, ctx, "module-level", depth);
            }
            if self.modules[module].vars.contains_key(name) {
                return Outcome::unlinked(
                    Label::Local,
                    format!("`{name}` is a global holding a value that is called"),
                );
            }
        }
        if let Some(ty) = self.type_named(name, &[], ctx, depth) {
            return self.init_call(&ty, args, ctx, depth);
        }
        Outcome {
            decision: self.absent(name, format!("no definition of `{name}` is in scope")),
            value: if std_swift::is_concrete(name) {
                Ty::ext(name)
            } else {
                Ty::Unknown
            },
            callee: Callee::None,
        }
    }

    /// A call of a name that one scope defines: functions, or a type.
    fn call_named(
        &self,
        found: &[SymId],
        name: &str,
        args: &CallArgs,
        ctx: &Ctx,
        how: &str,
        depth: u32,
    ) -> Outcome {
        let types: Vec<SymId> = found
            .iter()
            .copied()
            .filter(|&s| self.m.symbols[s].kind.is_type())
            .collect();
        let functions: Vec<SymId> = found
            .iter()
            .copied()
            .filter(|&s| self.is_function(s))
            .collect();
        if !functions.is_empty() {
            let pick = self.pick(&[functions], args, None, None, depth);
            let fits = matches!(pick, Pick::One(_) | Pick::Many(_));
            if fits || types.is_empty() {
                if let Some(outcome) = self.picked(
                    pick,
                    name,
                    None,
                    ctx,
                    Via::Scope,
                    &format!("{how} function"),
                    depth,
                ) {
                    return outcome;
                }
            }
        }
        match self.type_of_symbols(&types, &[], ctx, depth) {
            Ty::Unknown => Outcome {
                decision: Decision::ambiguous(
                    types,
                    format!("`{name}` is declared more than once in the same scope"),
                ),
                value: Ty::Unknown,
                callee: Callee::None,
            },
            ty => self.init_call(&ty, args, ctx, depth),
        }
    }

    /// `receiver.name(…)`, or `.name(…)` with the type the context states.
    fn member_call(
        &self,
        receiver: &Ty,
        name: &str,
        args: &CallArgs,
        ctx: &Ctx,
        depth: u32,
    ) -> Outcome {
        match receiver {
            Ty::Unknown => Outcome {
                decision: self.absent(
                    name,
                    format!("the type of the receiver of `{name}` is not known"),
                ),
                value: Ty::Unknown,
                callee: Callee::None,
            },
            Ty::Meta(inner) => self.static_call(inner, name, args, ctx, depth),
            Ty::Repo(..) | Ty::Ext(..) | Ty::Bound(..) => {
                self.instance_call(receiver, name, args, ctx, depth)
            }
            Ty::Tuple(_) | Ty::Function(..) | Ty::Literal(_) => Outcome::unlinked(
                Label::Unknown,
                format!("`{name}` is called on {}", self.describe_ty(receiver)),
            ),
        }
    }

    fn instance_call(
        &self,
        receiver: &Ty,
        name: &str,
        args: &CallArgs,
        ctx: &Ctx,
        depth: u32,
    ) -> Outcome {
        if name == "init" {
            // `self.init(…)`, `super.init(…)`.
            return self.init_call(receiver, args, ctx, depth);
        }
        let described = self.describe_ty(receiver);
        let levels = self.method_levels(receiver, name, ctx.file);
        let pick = self.pick(&levels, args, Some(false), Some(receiver), depth);
        // No method takes the call, and a property goes by the name: the
        // call is of the value it holds.
        if matches!(pick, Pick::Unfit(_) | Pick::None)
            && self.find_field(receiver, name, ctx.file).is_some()
        {
            return Outcome::unlinked(
                Label::Local,
                format!("`{name}` is a property of `{described}` holding a value that is called"),
            );
        }
        if let Some(outcome) = self.picked(
            pick,
            name,
            Some(receiver),
            ctx,
            Via::Receiver,
            &format!("method of `{described}`"),
            depth,
        ) {
            return outcome;
        }
        // Not a member the repository defines: the library's, if the type
        // has any.
        let value = self.library_member(receiver, name, &args.labels, ctx, depth);
        let callee = match receiver {
            Ty::Ext(type_name, args) if type_name == "Optional" && args.len() == 1 => {
                Callee::Sequence(args[0].clone())
            }
            _ if self.is_sequence(receiver) => {
                Callee::Sequence(self.element_of(receiver, ctx, depth + 1))
            }
            _ => Callee::None,
        };
        let certain =
            matches!(receiver, Ty::Ext(type_name, _) if std_swift::is_concrete(type_name));
        let decision = if certain {
            self.absent_on_library(
                name,
                format!("`{name}` of `{described}`, a type of the standard library"),
            )
        } else {
            self.absent(
                name,
                format!("`{described}` has no member `{name}` in the repository"),
            )
        };
        Outcome {
            decision,
            value,
            callee,
        }
    }

    /// `Type.name(…)`: a static method, an initializer, a nested type or an
    /// enum case.
    fn static_call(&self, ty: &Ty, name: &str, args: &CallArgs, ctx: &Ctx, depth: u32) -> Outcome {
        if name == "init" {
            return self.init_call(ty, args, ctx, depth);
        }
        if let Ty::Ext(type_name, wrapped) = ty {
            if type_name == "Optional" && wrapped.len() == 1 && !matches!(name, "some" | "none") {
                // `.member` where an optional is expected: the wrapped type's.
                return self.static_call(&wrapped[0], name, args, ctx, depth);
            }
        }
        let described = self.describe_ty(ty);
        if let Some(key) = ty.key() {
            let lineage = self.lineage(&key);
            for class in &lineage.classes {
                if !self.variants.get(class).is_some_and(|v| v.contains(name)) {
                    continue;
                }
                // A static function may share the case's name: the
                // arguments say which is meant, where they can.
                let levels = self.method_levels(ty, name, ctx.file);
                let functions = match self.pick(&levels, args, Some(true), Some(ty), depth) {
                    Pick::One(function) => vec![function],
                    Pick::Many(functions) => functions,
                    Pick::Unfit(_) | Pick::None => Vec::new(),
                };
                let case_fits = self.case_accepts(class, name, ty, args, depth);
                match (functions.as_slice(), case_fits) {
                    ([only], false) => {
                        let callee_ctx = self.member_ctx(*only, Some(ty));
                        return Outcome {
                            decision: self.linked(
                                *only,
                                ctx,
                                Via::Qualified,
                                format!("static method of `{described}` `{name}`; the case of that name does not take these arguments"),
                            ),
                            value: self.declared_type(*only, Some(ty), depth),
                            callee: Callee::Function(*only, callee_ctx),
                        };
                    }
                    ([], _) => {}
                    (several, _) => {
                        return Outcome {
                            decision: Decision::ambiguous(
                                several.to_vec(),
                                format!("`{name}` of `{described}` is a case and a static method"),
                            ),
                            value: ty.clone(),
                            callee: Callee::None,
                        };
                    }
                }
                return Outcome {
                    decision: Decision::unlinked(
                        Label::Constructor,
                        format!("`{name}` is a case of the enum `{described}`"),
                    ),
                    value: ty.clone(),
                    callee: Callee::Case(class.clone(), name.to_string(), ty.clone()),
                };
            }
        }
        let levels = self.method_levels(ty, name, ctx.file);
        let pick = self.pick(&levels, args, Some(true), Some(ty), depth);
        if let Some(outcome) = self.picked(
            pick,
            name,
            Some(ty),
            ctx,
            Via::Qualified,
            &format!("static method of `{described}`"),
            depth,
        ) {
            return outcome;
        }
        if let Some(nested) = self.member_type_named(ty, name, ctx, depth) {
            return self.init_call(&nested, args, ctx, depth);
        }
        if self.find_field(ty, name, ctx.file).is_some() {
            return Outcome::unlinked(
                Label::Local,
                format!("`{name}` is a property of `{described}` holding a value that is called"),
            );
        }
        let certain = matches!(ty, Ty::Ext(type_name, _) if std_swift::is_concrete(type_name));
        let decision = if certain {
            self.absent_on_library(
                name,
                format!("`{name}` of `{described}`, a type of the standard library"),
            )
        } else {
            self.absent(
                name,
                format!("`{described}` has no static member `{name}` in the repository"),
            )
        };
        Outcome {
            decision,
            value: Ty::Unknown,
            callee: Callee::None,
        }
    }

    /// Can a call with these arguments construct the enum case? Its
    /// payload must take the labels, and no argument may be readably of
    /// another type.
    fn case_accepts(
        &self,
        key: &TypeKey,
        case: &str,
        enum_ty: &Ty,
        args: &CallArgs,
        depth: u32,
    ) -> bool {
        let empty = Vec::new();
        let payload = self
            .payloads
            .get(&(key.clone(), case.to_string()))
            .unwrap_or(&empty);
        if args.labels.len() > payload.len() {
            return false;
        }
        for (index, label) in args.labels.iter().enumerate() {
            let (name, field) = &payload[index];
            let positional = name.chars().all(|c| c.is_ascii_digit());
            let expected = if positional { "_" } else { name.as_str() };
            if label != expected {
                return false;
            }
            let Some(arg) = args.types.get(index).filter(|t| **t != Ty::Unknown) else {
                continue;
            };
            let field_ctx = self.field_ctx(field, Some(enum_ty));
            let param = self.eval(&field.ty, &field_ctx, depth + 1);
            if self.conflicts(&param, arg) {
                return false;
            }
        }
        true
    }

    /// `Type(…)`: an initializer. Links to the initializer the labels
    /// single out, or to the type when the compiler writes the initializer
    /// (memberwise, default, inherited).
    fn init_call(&self, ty: &Ty, args: &CallArgs, ctx: &Ctx, depth: u32) -> Outcome {
        let described = self.describe_ty(ty);
        match ty {
            Ty::Repo(sym, _) if !self.is_protocol(&TypeKey::Repo(*sym)) => {
                let key = TypeKey::Repo(*sym);
                let declared: Vec<SymId> = self.members_named(&key, "init", ctx.file);
                let fit: Vec<SymId> = declared
                    .iter()
                    .copied()
                    .filter(|&s| self.accepts(s, Some(ty), args, depth))
                    .collect();
                // The memberwise initializer of a struct takes these
                // arguments too: then the labels do not say which it is.
                let memberwise = !self.m.symbols[*sym].facts.labels.is_empty()
                    && self.accepts(*sym, Some(ty), args, depth);
                if let ([only], false) = (fit.as_slice(), memberwise) {
                    return Outcome {
                        decision: self.linked(
                            *only,
                            ctx,
                            Via::Scope,
                            format!("initializer of `{described}` with these argument labels"),
                        ),
                        value: ty.clone(),
                        callee: Callee::Function(*only, self.member_ctx(*only, Some(ty))),
                    };
                }
                if fit.is_empty() && !memberwise {
                    // An initializer an extension of one of its protocols adds.
                    let lineage = self.lineage(&key);
                    let added: Vec<SymId> = lineage
                        .protocols
                        .iter()
                        .flat_map(|p| self.members_named(p, "init", ctx.file))
                        .filter(|&s| {
                            self.m.symbols[s].parent.is_none()
                                && self.accepts(s, Some(ty), args, depth)
                        })
                        .collect();
                    match added.as_slice() {
                        [] => {}
                        [only] => {
                            return Outcome {
                                decision: self.linked(
                                    *only,
                                    ctx,
                                    Via::Scope,
                                    format!(
                                        "initializer `{described}` gets from an extension of a protocol"
                                    ),
                                ),
                                value: ty.clone(),
                                callee: Callee::Function(*only, self.member_ctx(*only, Some(ty))),
                            };
                        }
                        _ => {
                            return Outcome {
                                decision: Decision::ambiguous(
                                    added,
                                    format!(
                                        "initializer of `{described}`: several extensions add one with these labels"
                                    ),
                                ),
                                value: ty.clone(),
                                callee: Callee::None,
                            };
                        }
                    }
                    if self.m.symbols[*sym].kind == Kind::Enum {
                        // An enum has no initializer the compiler writes in
                        // its name: `init(rawValue:)` is `RawRepresentable`'s.
                        let mut outcome = if declared.is_empty() {
                            Outcome::unlinked(
                                Label::External,
                                format!("the enum `{described}` declares no initializer"),
                            )
                        } else {
                            let mut outcome = Outcome::unlinked(
                                Label::Unknown,
                                format!(
                                    "no initializer of the enum `{described}` takes these argument labels"
                                ),
                            );
                            outcome.decision.candidates = declared;
                            outcome
                        };
                        outcome.value = ty.clone();
                        return outcome;
                    }
                }
                // Several declared initializers take the labels, or none
                // does and the compiler writes one: either way it is an
                // initializer of this type.
                let evidence = if fit.is_empty() {
                    format!("initializer of `{described}` written by the compiler")
                } else {
                    format!(
                        "an initializer of `{described}`; {} take these argument labels",
                        fit.len()
                    )
                };
                Outcome {
                    decision: self.linked(*sym, ctx, Via::Scope, evidence),
                    value: ty.clone(),
                    callee: if fit.is_empty() {
                        Callee::Memberwise(ty.clone())
                    } else {
                        Callee::None
                    },
                }
            }
            Ty::Repo(..) | Ty::Bound(..) => {
                // A protocol's requirement, or what its extensions add.
                let levels = self.method_levels(ty, "init", ctx.file);
                let pick = self.pick(&levels, args, None, Some(ty), depth);
                let mut outcome = self
                    .picked(
                        pick,
                        "init",
                        Some(ty),
                        ctx,
                        Via::Receiver,
                        &format!("initializer required by `{described}`:"),
                        depth,
                    )
                    .unwrap_or_else(|| Outcome {
                        decision: self.absent(
                            "init",
                            format!("`{described}` declares no initializer in the repository"),
                        ),
                        value: Ty::Unknown,
                        callee: Callee::None,
                    });
                outcome.value = ty.clone();
                outcome
            }
            Ty::Ext(type_name, wrapped) if type_name == "Optional" && wrapped.len() == 1 => {
                // `.init(…)` where an optional is expected: the wrapped
                // type's initializer, unless it may be `Optional(value)`.
                if args.labels.len() == 1 && args.labels[0] == "_" {
                    // `Optional(value)` takes a value of the wrapped type.
                    let argument = args.types.first().unwrap_or(&Ty::Unknown);
                    let wraps = match (argument.key(), wrapped[0].key()) {
                        (Some(a), Some(w)) => a == w,
                        _ => false,
                    };
                    if wraps {
                        let mut outcome = Outcome::unlinked(
                            Label::External,
                            format!(
                                "`Optional`'s initializer wraps a `{}`",
                                self.describe_ty(&wrapped[0])
                            ),
                        );
                        outcome.value = ty.clone();
                        return outcome;
                    }
                    let known = !matches!(argument, Ty::Unknown | Ty::Literal(_));
                    if !(known && self.conflicts(&wrapped[0], argument)) {
                        let mut outcome = Outcome::unlinked(
                            Label::Unknown,
                            format!(
                                "`init` with one unlabelled argument may be `Optional`'s or `{}`'s",
                                self.describe_ty(&wrapped[0])
                            ),
                        );
                        outcome.value = ty.clone();
                        return outcome;
                    }
                }
                self.init_call(&wrapped[0], args, ctx, depth)
            }
            Ty::Ext(type_name, _) => {
                // An initializer an extension adds to a library type cannot
                // be told from the library's own by its labels.
                let added: Vec<SymId> = self
                    .method_levels(ty, "init", ctx.file)
                    .into_iter()
                    .flatten()
                    .filter(|&s| self.accepts(s, Some(ty), args, depth))
                    .collect();
                let mut decision = if added.is_empty() {
                    if std_swift::is_concrete(type_name) {
                        Decision::unlinked(
                            Label::External,
                            format!("initializer of `{described}`, a type of the standard library"),
                        )
                    } else {
                        // Outside the repository, unless a type of that name
                        // is defined where this file does not see it.
                        self.absent(type_name, format!("no type `{described}` is in scope"))
                    }
                } else {
                    Decision::unlinked(
                        Label::Unknown,
                        format!(
                            "`{described}` is defined outside the repository; an extension adds an initializer with these labels, and the type may have its own"
                        ),
                    )
                };
                if !added.is_empty() {
                    decision.candidates = added;
                }
                Outcome {
                    decision,
                    value: ty.clone(),
                    callee: Callee::None,
                }
            }
            Ty::Meta(_) | Ty::Tuple(_) | Ty::Function(..) | Ty::Literal(_) | Ty::Unknown => {
                Outcome::unlinked(
                    Label::Unknown,
                    format!("an initializer of {described} cannot be followed"),
                )
            }
        }
    }

    // ------------------------------------------------------------------
    // Decisions
    // ------------------------------------------------------------------

    fn ctx_for_call(&self, call: &CallRow) -> Ctx {
        let caller = call
            .caller
            .filter(|&c| self.m.symbols[c].kind != Kind::Module);
        match caller {
            Some(sym) => {
                let mut ctx = self.ctx_of(sym);
                ctx.file = call.file;
                ctx
            }
            // At the top of a file, or in the body of an extension.
            None => Ctx {
                file: call.file,
                sym: None,
                self_ty: (!call.module.is_empty())
                    .then(|| self.ty_of_key(&self.owner_key(call.file, &call.module))),
                is_static: None,
                subst: Vec::new(),
            },
        }
    }

    pub fn resolve(&self, call: &CallRow) -> Decision {
        let ctx = self.ctx_for_call(call);
        let name = call.callee_name.as_str();
        // `#call(receiver, arguments…)`: the parser read some argument types.
        let (receiver, written): (Option<&TypeExpr>, &[TypeExpr]) = match &call.receiver_type {
            Some(TypeExpr::Named { path, args }) if path.len() == 1 && path[0] == "#call" => {
                match args.split_first() {
                    Some((receiver, rest)) => (Some(receiver), rest),
                    None => (None, &[]),
                }
            }
            other => (other.as_ref(), &[]),
        };
        let wrapped = !written.is_empty();
        let args = CallArgs {
            labels: parse_labels(call.qualifier.as_deref()),
            types: written.iter().map(|t| self.eval(t, &ctx, 1)).collect(),
        };
        match (call.form, receiver) {
            (CallForm::Method | CallForm::Path | CallForm::New, receiver) => {
                self.call_outcome(call.form, name, &args, receiver, &ctx, 0)
                    .decision
            }
            // A call through a local: a closure, or a value with
            // `callAsFunction`. The call names the variable, not a definition.
            (_, Some(_)) if !wrapped => Decision::unlinked(
                Label::Local,
                format!("`{name}` is a local value that is called"),
            ),
            _ => self.free_call(name, &args, &ctx, 0).decision,
        }
    }
}

/// The name an external type goes by: its last segment.
fn external_name(path: &[String]) -> String {
    path.last().cloned().unwrap_or_default()
}
