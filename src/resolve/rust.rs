//! Rust call resolution.
//!
//! Builds the crate and module tree from `mod` declarations, resolves paths
//! through `use` bindings the way the compiler's name resolution does, and
//! evaluates the parser's type descriptions to find the method a receiver's
//! type provides. A call is linked only when this evidence singles out one
//! definition.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::parse::types::{BindingKind, CallForm, FieldKind, Language, ParsedBinding, TypeExpr};

use super::model::{CallRow, FileIdx, Kind, Model, SymId};
use super::rust_ty::Ty;
use super::std_rust;
use super::{Decision, Label};

type ModId = usize;

const MAX_DEPTH: u32 = 24;

struct Module {
    file: FileIdx,
    inline: Vec<String>,
    parent: Option<ModId>,
    krate: usize,
    children: HashMap<String, ModId>,
    /// Items defined directly in the module, by name.
    items: HashMap<String, Vec<SymId>>,
    /// Indexes into the file's bindings that belong to this module.
    bindings: Vec<usize>,
}

/// Everything a name can refer to, across namespaces.
#[derive(Debug, Clone, Default)]
struct Names {
    module: Option<ModId>,
    syms: Vec<SymId>,
    variant: Option<(SymId, String)>,
    external: Option<String>,
}

impl Names {
    fn is_empty(&self) -> bool {
        self.module.is_none()
            && self.syms.is_empty()
            && self.variant.is_none()
            && self.external.is_none()
    }

    fn merge(&mut self, other: Names) {
        if self.module.is_none() {
            self.module = other.module;
        }
        for sym in other.syms {
            if !self.syms.contains(&sym) {
                self.syms.push(sym);
            }
        }
        if self.variant.is_none() {
            self.variant = other.variant;
        }
        if self.external.is_none() {
            self.external = other.external;
        }
    }
}

/// A supertype or trait implementation stated in source.
struct Super {
    parent: TypeExpr,
    module: ModId,
    assoc_types: Vec<(String, TypeExpr)>,
}

/// The `T` of an `Item = T` binding among generic arguments.
fn item_binding(args: &[Ty]) -> Option<Ty> {
    args.iter().find_map(|arg| match arg {
        Ty::External { name, args } if name == "#Item" => args.first().cloned(),
        _ => None,
    })
}

/// Scope in which a type description or a path is evaluated.
#[derive(Clone)]
struct Ctx {
    module: ModId,
    /// Innermost enclosing function, for nested items.
    func: Option<SymId>,
    self_ty: Ty,
    /// Generic parameters with a known argument.
    subst: Vec<(String, Ty)>,
    /// Generic parameters in scope with their bounds.
    type_params: Vec<(String, Vec<TypeExpr>)>,
}

/// What a call site refers to.
enum Callee {
    Target {
        sym: SymId,
        why: String,
    },
    Ambiguous {
        candidates: Vec<SymId>,
        why: String,
    },
    External(String),
    /// A tuple-struct or enum-variant constructor: not a function.
    Constructor(Ty),
    Unknown(String),
}

pub struct RustResolver<'m> {
    m: &'m Model,
    modules: Vec<Module>,
    module_by_key: HashMap<(FileIdx, Vec<String>), ModId>,
    crate_roots: Vec<ModId>,
    crate_by_name: HashMap<String, usize>,
    /// Methods and associated functions by owning type or trait.
    members: HashMap<SymId, HashMap<String, Vec<SymId>>>,
    /// Methods implemented in the repository for external types.
    ext_members: HashMap<String, HashMap<String, Vec<SymId>>>,
    /// Fields by owner; the string is the variant name, empty for structs.
    fields: HashMap<(SymId, String), HashMap<String, (TypeExpr, ModId)>>,
    /// Methods implemented for a tuple (`impl Trait for (A, B)`), by name.
    tuple_members: HashMap<String, Vec<SymId>>,
    /// Named struct fields declared by one type only: the type, or `None`
    /// once a second type declares the name.
    sole_fields: HashMap<String, Option<SymId>>,
    variants: HashMap<SymId, HashSet<String>>,
    /// Types with a macro invoked among the items of an `impl`: they may
    /// have methods the index cannot see.
    macro_members: HashSet<SymId>,
    /// Bounds of the associated types a trait declares.
    assoc_bounds: HashMap<(SymId, String), (TypeExpr, ModId)>,
    supers: HashMap<SymId, Vec<Super>>,
    binding_cache: RefCell<HashMap<(ModId, usize), Names>>,
    binding_in_progress: RefCell<HashSet<(ModId, usize)>>,
    /// The values `macro_rules!` macros expand to, by macro name: where each
    /// is defined, whether it is exported, and the expansion.
    macro_values: HashMap<String, Vec<(ModId, bool, TypeExpr)>>,
    /// Methods of blanket implementations (`impl<T: Bound> Trait for T`),
    /// by method name: the trait and the method.
    blanket_methods: HashMap<String, Vec<(SymId, SymId)>>,
}

impl<'m> RustResolver<'m> {
    pub fn new(model: &'m Model) -> Self {
        let mut resolver = Self {
            m: model,
            modules: Vec::new(),
            module_by_key: HashMap::new(),
            crate_roots: Vec::new(),
            crate_by_name: HashMap::new(),
            members: HashMap::new(),
            ext_members: HashMap::new(),
            fields: HashMap::new(),
            tuple_members: HashMap::new(),
            sole_fields: HashMap::new(),
            variants: HashMap::new(),
            macro_members: HashSet::new(),
            assoc_bounds: HashMap::new(),
            supers: HashMap::new(),
            binding_cache: RefCell::new(HashMap::new()),
            macro_values: HashMap::new(),
            blanket_methods: HashMap::new(),
            binding_in_progress: RefCell::new(HashSet::new()),
        };
        resolver.build_modules();
        resolver.build_types();
        resolver.build_macro_values();
        resolver
    }

    /// Index the values `macro_rules!` macros expand to by macro name.
    fn build_macro_values(&mut self) {
        let mut values: HashMap<String, Vec<(ModId, bool, TypeExpr)>> = HashMap::new();
        for file in self.rust_files() {
            for value in &self.m.files[file].macro_values {
                let module = self.module_of(file, &value.module);
                values.entry(value.name.clone()).or_default().push((
                    module,
                    value.exported,
                    value.value.clone(),
                ));
            }
        }
        self.macro_values = values;
    }

    /// The value of a macro call, read from what the macro expands to and
    /// evaluated where the macro is defined, `crate` there being its crate.
    /// The macro must be known without doubt: through the crate the call
    /// names (`kit::context!`), or as the one definition of its name in the
    /// caller's crate, or else the one exported by any crate.
    fn macro_result(&self, name: &str, qualifier: &[String], ctx: &Ctx, depth: u32) -> Ty {
        let Some(defs) = self.macro_values.get(name) else {
            return Ty::Unknown;
        };
        let here = self.modules[ctx.module].krate;
        let in_crate = |krate: usize, exported_only: bool| -> Vec<&(ModId, bool, TypeExpr)> {
            defs.iter()
                .filter(|(module, exported, _)| {
                    self.modules[*module].krate == krate && (*exported || !exported_only)
                })
                .collect()
        };
        let chosen = match qualifier.first().map(String::as_str) {
            Some("crate" | "self" | "super") => in_crate(here, false),
            Some(first) => match self.crate_by_name.get(first) {
                Some(&krate) => in_crate(krate, true),
                None => return Ty::Unknown,
            },
            None => {
                let local = in_crate(here, false);
                if local.is_empty() {
                    defs.iter().filter(|(_, exported, _)| *exported).collect()
                } else {
                    local
                }
            }
        };
        let [(module, _, value)] = chosen.as_slice() else {
            return Ty::Unknown;
        };
        let at_definition = Ctx {
            module: *module,
            func: None,
            self_ty: Ty::Unknown,
            subst: Vec::new(),
            type_params: Vec::new(),
        };
        self.eval(value, &at_definition, depth + 1)
    }

    // ------------------------------------------------------------------
    // Crates and modules
    // ------------------------------------------------------------------

    fn rust_files(&self) -> Vec<FileIdx> {
        (0..self.m.files.len())
            .filter(|&f| self.m.files[f].language == Some(Language::Rust))
            .collect()
    }

    fn build_modules(&mut self) {
        let files = self.rust_files();

        // One module per file, plus one per inline `mod name { … }`.
        for &file in &files {
            self.add_module(file, Vec::new());
            let mut inline_paths: Vec<Vec<String>> = self.m.files[file]
                .bindings
                .iter()
                .filter(|b| b.kind == BindingKind::Child && b.target == ["#inline"])
                .map(|b| {
                    let mut path = b.module.clone();
                    path.push(b.name.clone());
                    path
                })
                .collect();
            inline_paths.sort();
            for path in inline_paths {
                self.add_module(file, path);
            }
        }
        // Inline modules hang off their lexical parent.
        for id in 0..self.modules.len() {
            let (file, inline) = (self.modules[id].file, self.modules[id].inline.clone());
            if let Some((name, parent_path)) = inline.split_last() {
                if let Some(&parent) = self.module_by_key.get(&(file, parent_path.to_vec())) {
                    self.modules[id].parent = Some(parent);
                    self.modules[parent].children.insert(name.clone(), id);
                }
            }
        }

        // Items and bindings.
        for &file in &files {
            for &sym in &self.m.files[file].symbols {
                let s = &self.m.symbols[sym];
                if s.parent.is_some() || s.facts.owner.is_some() || s.kind == Kind::Module {
                    continue;
                }
                if let Some(&module) = self.module_by_key.get(&(file, s.facts.module.clone())) {
                    self.modules[module]
                        .items
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                }
            }
            for (index, binding) in self.m.files[file].bindings.iter().enumerate() {
                if binding.kind == BindingKind::Child {
                    continue;
                }
                if let Some(&module) = self.module_by_key.get(&(file, binding.module.clone())) {
                    self.modules[module].bindings.push(index);
                }
            }
        }

        // `mod name;` declarations attach other files.
        for &file in &files {
            let path = self.m.files[file].path.clone();
            let declarations: Vec<ParsedBinding> = self.m.files[file]
                .bindings
                .iter()
                .filter(|b| b.kind == BindingKind::Child && b.target != ["#inline"])
                .cloned()
                .collect();
            for decl in declarations {
                let Some(&parent) = self.module_by_key.get(&(file, decl.module.clone())) else {
                    continue;
                };
                let Some(child_file) = self.child_module_file(&path, &decl) else {
                    continue;
                };
                let Some(&child) = self.module_by_key.get(&(child_file, Vec::new())) else {
                    continue;
                };
                if self.modules[child].parent.is_none() && child != parent {
                    self.modules[child].parent = Some(parent);
                    self.modules[parent]
                        .children
                        .insert(decl.name.clone(), child);
                }
            }
        }

        // Every parentless file module is a crate root.
        let roots: Vec<ModId> = (0..self.modules.len())
            .filter(|&id| self.modules[id].parent.is_none() && self.modules[id].inline.is_empty())
            .collect();
        for (krate, &root) in roots.iter().enumerate() {
            self.assign_crate(root, krate);
            let file = self.modules[root].file;
            if let Some(name) = self.library_crate_name(file) {
                self.crate_by_name.entry(name).or_insert(krate);
            }
        }
        self.crate_roots = roots;
    }

    fn add_module(&mut self, file: FileIdx, inline: Vec<String>) {
        let key = (file, inline.clone());
        if self.module_by_key.contains_key(&key) {
            return;
        }
        self.module_by_key.insert(key, self.modules.len());
        self.modules.push(Module {
            file,
            inline,
            parent: None,
            krate: usize::MAX,
            children: HashMap::new(),
            items: HashMap::new(),
            bindings: Vec::new(),
        });
    }

    fn assign_crate(&mut self, root: ModId, krate: usize) {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if self.modules[id].krate != usize::MAX {
                continue;
            }
            self.modules[id].krate = krate;
            stack.extend(self.modules[id].children.values().copied());
        }
    }

    /// The file a `mod name;` declaration refers to.
    fn child_module_file(&self, declaring_path: &str, decl: &ParsedBinding) -> Option<FileIdx> {
        let path = Path::new(declaring_path);
        let dir = path.parent().unwrap_or_else(|| Path::new(""));
        if decl.target.first().map(String::as_str) == Some("#path") {
            let target = normalize(&dir.join(decl.target.get(1)?));
            return self.m.file_by_path.get(&target).copied();
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let is_dir_owner = matches!(stem, "mod" | "lib" | "main") || self.is_target_root(path);
        let mut base = if is_dir_owner {
            dir.to_path_buf()
        } else {
            dir.join(stem)
        };
        for segment in &decl.module {
            base = base.join(segment);
        }
        let candidates = [
            base.join(format!("{}.rs", decl.name)),
            base.join(&decl.name).join("mod.rs"),
        ];
        candidates
            .iter()
            .find_map(|c| self.m.file_by_path.get(&normalize(c)).copied())
    }

    /// Files Cargo compiles as their own crate root by location.
    fn is_target_root(&self, path: &Path) -> bool {
        let Some(parent) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        else {
            return false;
        };
        matches!(parent, "bin" | "tests" | "examples" | "benches")
    }

    /// Name other crates use for the library rooted at this file, read from
    /// the package's `Cargo.toml`.
    fn library_crate_name(&self, root_file: FileIdx) -> Option<String> {
        let info = &self.m.files[root_file];
        let rel = Path::new(&info.path);
        let abs = Path::new(&info.absolute_path);
        // Candidate package directories: the parent of `src/`, or the file's
        // own directory.
        let rel_dir = rel.parent()?;
        let (package_rel, lib_rel): (&Path, std::path::PathBuf) =
            if rel_dir.file_name().and_then(|n| n.to_str()) == Some("src") {
                (rel_dir.parent().unwrap_or(Path::new("")), rel.to_path_buf())
            } else {
                (rel_dir, rel.to_path_buf())
            };
        let depth = rel.components().count() - package_rel.components().count();
        let mut package_abs = abs.to_path_buf();
        for _ in 0..depth {
            package_abs = package_abs.parent()?.to_path_buf();
        }
        let manifest = std::fs::read_to_string(package_abs.join("Cargo.toml")).ok()?;
        let manifest: toml::Value = toml::from_str(&manifest).ok()?;
        let package_name = manifest.get("package")?.get("name")?.as_str()?;
        let lib = manifest.get("lib");
        let lib_path = lib
            .and_then(|l| l.get("path"))
            .and_then(|p| p.as_str())
            .unwrap_or("src/lib.rs");
        let expected = normalize(&package_rel.join(lib_path));
        if normalize(&lib_rel) != expected {
            return None;
        }
        let name = lib
            .and_then(|l| l.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or(package_name);
        Some(name.replace('-', "_"))
    }

    fn module_of(&self, file: FileIdx, inline: &[String]) -> ModId {
        let mut path = inline.to_vec();
        loop {
            if let Some(&id) = self.module_by_key.get(&(file, path.clone())) {
                return id;
            }
            if path.pop().is_none() {
                // Every Rust file has a root module.
                return self.module_by_key[&(file, Vec::new())];
            }
        }
    }

    // ------------------------------------------------------------------
    // Types: members, fields, heritage
    // ------------------------------------------------------------------

    fn build_types(&mut self) {
        let files = self.rust_files();
        let mut members: HashMap<SymId, HashMap<String, Vec<SymId>>> = HashMap::new();
        let mut ext_members: HashMap<String, HashMap<String, Vec<SymId>>> = HashMap::new();
        let mut blanket_methods: HashMap<String, Vec<(SymId, SymId)>> = HashMap::new();
        for &file in &files {
            for &sym in &self.m.files[file].symbols {
                let s = &self.m.symbols[sym];
                let Some(owner) = &s.facts.owner else {
                    continue;
                };
                let module = self.module_of(file, &s.facts.module);
                // `impl<T> Trait for T`, written for the bare parameter, not
                // `impl<M: Trait> Trait for &M`, which is for references.
                let written_for_bare_param = matches!(
                    owner,
                    TypeExpr::Named { path, args } if path.len() == 1 && args.is_empty()
                        && s.facts.type_params.iter().any(|(name, _)| *name == path[0])
                );
                // `impl Trait for &Foo` adds methods callable on a `Foo`.
                let mut owner = owner;
                while let TypeExpr::Named { path, args } = owner {
                    match (path.as_slice(), args.first()) {
                        ([amp], Some(inner)) if amp == "&" => owner = inner,
                        _ => break,
                    }
                }
                if matches!(owner, TypeExpr::Tuple(_)) {
                    self.tuple_members
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                    continue;
                }
                let TypeExpr::Named { path, .. } = owner else {
                    continue;
                };
                // `impl<T: Bound> Trait for T`: a blanket implementation
                // belongs to no single type.
                let is_param =
                    path.len() == 1 && s.facts.type_params.iter().any(|(name, _)| *name == path[0]);
                if is_param {
                    // Kept by the trait it implements, for calls on types
                    // the repository does not define.
                    if let (
                        true,
                        Some(TypeExpr::Named {
                            path: trait_path, ..
                        }),
                    ) = (written_for_bare_param, &s.facts.implements)
                    {
                        let names = self.resolve_path(module, None, trait_path);
                        let traits: Vec<SymId> = names
                            .syms
                            .iter()
                            .copied()
                            .filter(|&t| self.m.symbols[t].kind == Kind::Trait)
                            .collect();
                        if let [only] = traits.as_slice() {
                            blanket_methods
                                .entry(s.name.clone())
                                .or_default()
                                .push((*only, sym));
                        }
                    }
                    continue;
                }
                let names = self.resolve_path(module, None, path);
                let types = self.type_syms(&names);
                if let Some(&ty) = types.first() {
                    members
                        .entry(ty)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                    // An alias of an outside type (`type Request = http::Request`)
                    // is that type: its values are known by the outside name.
                    if let Some(external) = self.alias_target_outside(ty) {
                        ext_members
                            .entry(external)
                            .or_default()
                            .entry(s.name.clone())
                            .or_default()
                            .push(sym);
                    }
                } else {
                    let key = names.external.clone().unwrap_or_else(|| path.join("::"));
                    ext_members
                        .entry(key)
                        .or_default()
                        .entry(s.name.clone())
                        .or_default()
                        .push(sym);
                }
            }
        }
        self.members = members;
        self.ext_members = ext_members;
        self.blanket_methods = blanket_methods;

        for &file in &files {
            let info = &self.m.files[file];
            for field in &info.fields {
                let module = self.module_of(file, &field.module);
                if field.kind == FieldKind::MacroMembers {
                    // The block's type, resolved as a method's owner is.
                    if let TypeExpr::Named { path, .. } = &field.ty {
                        let names = self.resolve_path(module, None, path);
                        if let Some(&ty) = self.type_syms(&names).first() {
                            self.macro_members.insert(ty);
                        }
                    }
                    continue;
                }
                let Some(owner_name) = field.owner.first() else {
                    continue;
                };
                let Some(&owner) = self.modules[module]
                    .items
                    .get(owner_name)
                    .and_then(|syms| syms.iter().find(|&&s| self.m.symbols[s].kind.is_type()))
                else {
                    continue;
                };
                match field.kind {
                    FieldKind::Variant => {
                        self.variants
                            .entry(owner)
                            .or_default()
                            .insert(field.name.clone());
                    }
                    FieldKind::AssocType => {
                        self.assoc_bounds
                            .insert((owner, field.name.clone()), (field.ty.clone(), module));
                    }
                    FieldKind::MacroMembers => {}
                    FieldKind::Field | FieldKind::Inferred => {
                        let variant = field.owner.get(1).cloned().unwrap_or_default();
                        let positional = field.name.starts_with(|c: char| c.is_ascii_digit());
                        if !positional {
                            // A second declaration anywhere, an enum
                            // variant's included, ends the name's claim.
                            let sole = variant.is_empty().then_some(owner);
                            self.sole_fields
                                .entry(field.name.clone())
                                .and_modify(|seen| *seen = None)
                                .or_insert(sole);
                        }
                        self.fields
                            .entry((owner, variant))
                            .or_default()
                            .insert(field.name.clone(), (field.ty.clone(), module));
                    }
                }
            }
            for heritage in &info.heritage {
                let module = self.module_of(file, &heritage.module);
                let mut child = &heritage.child;
                while let TypeExpr::Named { path, args } = child {
                    match (path.as_slice(), args.first()) {
                        ([amp], Some(inner)) if amp == "&" => child = inner,
                        _ => break,
                    }
                }
                let TypeExpr::Named { path, .. } = child else {
                    continue;
                };
                let names = self.resolve_path(module, None, path);
                let Some(&child) = self.type_syms(&names).first() else {
                    continue;
                };
                self.supers.entry(child).or_default().push(Super {
                    parent: heritage.parent.clone(),
                    module,
                    assoc_types: heritage.assoc_types.clone(),
                });
            }
        }
    }

    /// Type symbols among resolved names, with aliases followed.
    fn type_syms(&self, names: &Names) -> Vec<SymId> {
        let mut out = Vec::new();
        for &sym in &names.syms {
            if let Some(ty) = self.follow_alias(sym, 0) {
                if !out.contains(&ty) {
                    out.push(ty);
                }
            }
        }
        out
    }

    /// The outside type a type alias of the repository stands for, as an
    /// outside type is named: `http::Request` for
    /// `type Request<T> = http::Request<T>`.
    fn alias_target_outside(&self, sym: SymId) -> Option<String> {
        let s = &self.m.symbols[sym];
        if s.kind != Kind::TypeAlias {
            return None;
        }
        let Some(TypeExpr::Named { path, .. }) = &s.facts.declared_type else {
            return None;
        };
        let module = self.module_of(s.file, &s.facts.module);
        let names = self.resolve_path(module, None, path);
        if !names.syms.is_empty() {
            return None;
        }
        names.external
    }

    /// A type alias stands for its target when the target is a repository type.
    fn follow_alias(&self, sym: SymId, depth: u32) -> Option<SymId> {
        let s = &self.m.symbols[sym];
        if !s.kind.is_type() {
            return None;
        }
        if s.kind != Kind::TypeAlias || depth > 8 {
            return Some(sym);
        }
        let Some(TypeExpr::Named { path, .. }) = &s.facts.declared_type else {
            return Some(sym);
        };
        let module = self.module_of(s.file, &s.facts.module);
        let names = self.resolve_path(module, None, path);
        names
            .syms
            .iter()
            .find_map(|&target| {
                (target != sym)
                    .then(|| self.follow_alias(target, depth + 1))
                    .flatten()
            })
            .or(Some(sym))
    }

    // ------------------------------------------------------------------
    // Name resolution
    // ------------------------------------------------------------------

    fn crate_root(&self, module: ModId) -> ModId {
        self.crate_roots
            .get(self.modules[module].krate)
            .copied()
            .unwrap_or(module)
    }

    /// Names a module defines or imports. `visited` guards glob cycles.
    fn lookup_scope(&self, module: ModId, name: &str, visited: &mut HashSet<ModId>) -> Names {
        self.lookup_scope_from(module, name, visited, module)
    }

    /// Whether `viewer` sees the private items and imports of `module`: it
    /// is that module or one inside it.
    fn sees_private(&self, viewer: ModId, module: ModId) -> bool {
        let mut at = Some(viewer);
        while let Some(m) = at {
            if m == module {
                return true;
            }
            at = self.modules[m].parent;
        }
        false
    }

    /// Names `module` defines or imports, as `viewer` sees them through a
    /// glob: everything when it is the module or one inside it, otherwise
    /// only what is public. `pub use a::*` passes on `a`'s public names,
    /// not the names `a` imports for its own use.
    fn lookup_scope_from(
        &self,
        module: ModId,
        name: &str,
        visited: &mut HashSet<ModId>,
        viewer: ModId,
    ) -> Names {
        let mut out = Names::default();
        if !visited.insert(module) {
            return out;
        }
        let private_ok = self.sees_private(viewer, module);
        let m = &self.modules[module];
        if let Some(items) = m.items.get(name) {
            out.syms.extend(
                items
                    .iter()
                    .copied()
                    .filter(|&s| private_ok || self.m.symbols[s].exported),
            );
        }
        if let Some(&child) = m.children.get(name) {
            out.module = Some(child);
        }
        let bindings = &self.m.files[m.file].bindings;
        for &index in &m.bindings {
            let binding = &bindings[index];
            if binding.kind != BindingKind::Glob
                && binding.name == name
                && (private_ok || binding.is_public)
            {
                out.merge(self.resolve_binding(module, index));
            }
        }
        if out.is_empty() {
            for &index in &m.bindings {
                if bindings[index].kind != BindingKind::Glob
                    || !(private_ok || bindings[index].is_public)
                {
                    continue;
                }
                let target = self.resolve_binding(module, index);
                if let Some(glob_module) = target.module {
                    out.merge(self.lookup_scope_from(glob_module, name, visited, module));
                }
                for &ty in &self.type_syms(&target) {
                    if self.variants.get(&ty).is_some_and(|v| v.contains(name)) {
                        out.variant = Some((ty, name.to_string()));
                    }
                }
                if out.is_empty() {
                    if let Some(external) = &target.external {
                        // `use external::*` may provide any name.
                        let _ = external;
                    }
                }
            }
        }
        out
    }

    fn resolve_binding(&self, module: ModId, index: usize) -> Names {
        let key = (module, index);
        if let Some(cached) = self.binding_cache.borrow().get(&key) {
            return cached.clone();
        }
        if !self.binding_in_progress.borrow_mut().insert(key) {
            return Names::default();
        }
        let binding = &self.m.files[self.modules[module].file].bindings[index];
        let names = if binding.kind == BindingKind::Module {
            // `extern crate name [as alias];`
            let mut names = Names::default();
            match binding
                .target
                .first()
                .and_then(|n| self.crate_by_name.get(n))
            {
                Some(&krate) => names.module = Some(self.crate_roots[krate]),
                None => names.external = binding.target.first().cloned(),
            }
            names
        } else {
            self.resolve_path(module, None, &binding.target)
        };
        self.binding_in_progress.borrow_mut().remove(&key);
        self.binding_cache.borrow_mut().insert(key, names.clone());
        names
    }

    /// First segment of a path: lexical scope, then crates, then the
    /// standard prelude.
    fn lookup_first(
        &self,
        module: ModId,
        func: Option<SymId>,
        name: &str,
        is_path_head: bool,
    ) -> Names {
        // Items declared inside the enclosing functions shadow module items.
        let mut current = func;
        let mut guard = 0;
        while let Some(f) = current {
            if let Some(children) = self.m.children.get(&f) {
                let nested: Vec<SymId> = children
                    .iter()
                    .copied()
                    .filter(|&c| self.m.symbols[c].name == name)
                    .collect();
                if !nested.is_empty() {
                    return Names {
                        syms: nested,
                        ..Names::default()
                    };
                }
            }
            current = self.m.symbols[f].parent;
            guard += 1;
            if guard > 32 {
                break;
            }
        }
        let names = self.lookup_scope(module, name, &mut HashSet::new());
        if !names.is_empty() {
            return names;
        }
        if let Some(&krate) = self.crate_by_name.get(name) {
            return Names {
                module: Some(self.crate_roots[krate]),
                ..Names::default()
            };
        }
        let mut names = Names::default();
        // A name the standard prelude provides, or one an external glob
        // import may provide. A lowercase name that starts a longer path and
        // is no module here is an external crate; a bare unknown name is
        // simply unknown.
        let crate_like = is_path_head
            && name.chars().next().is_some_and(|c| c.is_lowercase())
            && self.is_unknown_crate(name);
        if std_rust::is_prelude_or_std(name) || self.has_external_glob(module) || crate_like {
            names.external = Some(name.to_string());
        }
        names
    }

    /// A lowercase first segment that is no module or item here names an
    /// external crate.
    fn is_unknown_crate(&self, name: &str) -> bool {
        !self.crate_by_name.contains_key(name)
    }

    /// Does the module glob-import from outside the repository? If so an
    /// unknown name may come from there.
    fn has_external_glob(&self, module: ModId) -> bool {
        let m = &self.modules[module];
        let bindings = &self.m.files[m.file].bindings;
        m.bindings.iter().any(|&index| {
            bindings[index].kind == BindingKind::Glob
                && self.resolve_binding(module, index).external.is_some()
        })
    }

    /// Resolve a path as written from a module.
    fn resolve_path(&self, module: ModId, func: Option<SymId>, path: &[String]) -> Names {
        let Some((first, rest)) = path.split_first() else {
            return Names::default();
        };
        let mut current = match first.as_str() {
            "crate" => Names {
                module: Some(self.crate_root(module)),
                ..Names::default()
            },
            "self" => Names {
                module: Some(module),
                ..Names::default()
            },
            "super" => Names {
                module: self.modules[module].parent,
                ..Names::default()
            },
            name => self.lookup_first(module, func, name, !rest.is_empty()),
        };
        for segment in rest {
            current = self.member_of(&current, segment);
            if current.is_empty() {
                break;
            }
        }
        current
    }

    /// `current::segment`.
    fn member_of(&self, current: &Names, segment: &str) -> Names {
        let mut next = Names::default();
        if let Some(module) = current.module {
            if segment == "super" {
                next.module = self.modules[module].parent;
            } else if segment == "self" {
                next.module = Some(module);
            } else {
                next.merge(self.lookup_scope(module, segment, &mut HashSet::new()));
            }
        }
        for ty in self.type_syms(current) {
            if self.variants.get(&ty).is_some_and(|v| v.contains(segment)) {
                next.variant = Some((ty, segment.to_string()));
            }
            for sym in self.assoc_candidates(ty, segment) {
                if !next.syms.contains(&sym) {
                    next.syms.push(sym);
                }
            }
        }
        if next.is_empty() {
            if let Some(external) = &current.external {
                next.external = Some(format!("{external}::{segment}"));
            }
        }
        next
    }

    /// Associated functions named `name` on a type: inherent ones win over
    /// trait implementations, which win over trait defaults.
    fn assoc_candidates(&self, ty: SymId, name: &str) -> Vec<SymId> {
        let own = self
            .members
            .get(&ty)
            .and_then(|m| m.get(name))
            .cloned()
            .unwrap_or_default();
        let inherent: Vec<SymId> = own
            .iter()
            .copied()
            .filter(|&s| self.m.symbols[s].facts.implements.is_none())
            .collect();
        if !inherent.is_empty() {
            return inherent;
        }
        if !own.is_empty() {
            return own;
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        self.trait_defaults(ty, name, &mut out, &mut seen, 0);
        out
    }

    /// Methods named `name` declared by the traits a type implements, or by
    /// the supertraits of a trait.
    fn trait_defaults(
        &self,
        ty: SymId,
        name: &str,
        out: &mut Vec<SymId>,
        seen: &mut HashSet<SymId>,
        depth: u32,
    ) {
        if depth > 8 || !seen.insert(ty) {
            return;
        }
        let Some(supers) = self.supers.get(&ty) else {
            return;
        };
        for sup in supers {
            let TypeExpr::Named { path, .. } = &sup.parent else {
                continue;
            };
            let names = self.resolve_path(sup.module, None, path);
            for parent in self.type_syms(&names) {
                if let Some(methods) = self.members.get(&parent).and_then(|m| m.get(name)) {
                    for &method in methods {
                        if !out.contains(&method) {
                            out.push(method);
                        }
                    }
                }
                if out.is_empty() {
                    self.trait_defaults(parent, name, out, seen, depth + 1);
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Type evaluation
    // ------------------------------------------------------------------

    fn ctx_for_symbol(&self, sym: SymId, self_ty: Ty, subst: Vec<(String, Ty)>) -> Ctx {
        let s = &self.m.symbols[sym];
        Ctx {
            module: self.module_of(s.file, &s.facts.module),
            func: s.kind.is_callable().then_some(sym),
            self_ty,
            subst,
            type_params: s.facts.type_params.clone(),
        }
    }

    /// Context of a call site.
    fn ctx_for_call(&self, call: &CallRow) -> Ctx {
        let module = self.module_of(call.file, &call.module);
        let func = call
            .caller
            .and_then(|c| self.m.enclosing(c, |k| k.is_callable()));
        let mut ctx = Ctx {
            module,
            func,
            self_ty: Ty::Unknown,
            subst: Vec::new(),
            type_params: Vec::new(),
        };
        if let Some(f) = func {
            let facts = &self.m.symbols[f].facts;
            ctx.type_params = facts.type_params.clone();
            if let Some(owner) = &facts.owner {
                ctx.self_ty = self.eval(owner, &ctx, 0);
            }
        }
        ctx
    }

    fn bound_of(&self, name: &str, ctx: &Ctx, depth: u32) -> Option<Ty> {
        if let Some((_, ty)) = ctx.subst.iter().find(|(n, _)| n == name) {
            return Some(ty.clone());
        }
        let (_, bounds) = ctx.type_params.iter().find(|(n, _)| n == name)?;
        let bounds: Vec<Ty> = bounds
            .iter()
            .map(|b| self.eval(b, ctx, depth + 1))
            .filter(|t| *t != Ty::Unknown)
            .collect();
        Some(Ty::Bound(bounds))
    }

    fn eval(&self, expr: &TypeExpr, ctx: &Ctx, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match expr {
            TypeExpr::Unknown => Ty::Unknown,
            TypeExpr::Named { path, args } => {
                if path.len() == 1 {
                    if path[0] == "Self" {
                        return ctx.self_ty.clone();
                    }
                    // Reference layers and `Item = T` bindings are kept as
                    // they are written.
                    if path[0] == "&" || path[0].starts_with('#') {
                        return Ty::External {
                            name: path[0].clone(),
                            args: args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect(),
                        };
                    }
                    if let Some(bound) = self.bound_of(&path[0], ctx, depth) {
                        return bound;
                    }
                }
                if path.first().map(String::as_str) == Some("Self") {
                    return self.eval_self_path(&path[1..], ctx, depth);
                }
                let names = self.resolve_path(ctx.module, ctx.func, path);
                if let Some((owner, name)) = names.variant {
                    return Ty::Variant { owner, name };
                }
                let args: Vec<Ty> = args.iter().map(|a| self.eval(a, ctx, depth + 1)).collect();
                // A type alias to an external or generic type keeps its target.
                if let Some(&sym) = names
                    .syms
                    .iter()
                    .find(|&&s| self.m.symbols[s].kind.is_type())
                {
                    if let Some(target) = self.eval_alias(sym, depth) {
                        return target;
                    }
                    let sym = self.follow_alias(sym, 0).unwrap_or(sym);
                    return Ty::Sym { sym, args };
                }
                if let Some(external) = names.external {
                    // Keep the full path so two external types with the
                    // same last segment stay distinct.
                    return Ty::External {
                        name: external,
                        args,
                    };
                }
                Ty::Unknown
            }
            TypeExpr::Item { path } => {
                if path.len() == 1 {
                    if path[0] == "Self" {
                        return ctx.self_ty.clone();
                    }
                    if path[0] == "None" {
                        return Ty::external("Option", vec![Ty::Unknown]);
                    }
                }
                let names = if path.first().map(String::as_str) == Some("Self") {
                    self.self_member(&path[1..], ctx)
                } else {
                    self.resolve_path(ctx.module, ctx.func, path)
                };
                if let Some((owner, _)) = names.variant {
                    return Ty::Sym {
                        sym: owner,
                        args: Vec::new(),
                    };
                }
                for &sym in &names.syms {
                    let s = &self.m.symbols[sym];
                    match s.kind {
                        Kind::Constant | Kind::Variable => {
                            if let Some(declared) = &s.facts.declared_type {
                                let item_ctx = self.ctx_for_symbol(sym, Ty::Unknown, Vec::new());
                                return self.eval(declared, &item_ctx, depth + 1);
                            }
                        }
                        // A unit struct used as a value.
                        Kind::Class | Kind::Enum => {
                            return Ty::Sym {
                                sym,
                                args: Vec::new(),
                            }
                        }
                        _ => {}
                    }
                }
                Ty::Unknown
            }
            TypeExpr::Call {
                form,
                name,
                qualifier,
                receiver,
            } => {
                let receiver_ty = receiver.as_ref().map(|r| self.eval(r, ctx, depth + 1));
                self.call_result(*form, name, qualifier, receiver_ty.as_ref(), ctx, depth + 1)
            }
            TypeExpr::Field { base, name } => {
                let base = self.eval(base, ctx, depth + 1);
                self.field_type(&base, name, depth + 1)
            }
            TypeExpr::Inner(inner) => {
                let inner = self.eval(inner, ctx, depth + 1);
                self.payload(&inner, depth + 1)
            }
            TypeExpr::Deref(inner) => {
                let inner = self.eval(inner, ctx, depth + 1);
                self.deref(&inner, depth + 1)
            }
            TypeExpr::TupleElem { base, index } => match self.eval(base, ctx, depth + 1) {
                Ty::Tuple(items) => items.get(*index).cloned().unwrap_or(Ty::Unknown),
                _ => Ty::Unknown,
            },
            TypeExpr::Tuple(items) => {
                Ty::Tuple(items.iter().map(|i| self.eval(i, ctx, depth + 1)).collect())
            }
            TypeExpr::Bound(bounds) => Ty::Bound(
                bounds
                    .iter()
                    .map(|b| self.eval(b, ctx, depth + 1))
                    .filter(|t| *t != Ty::Unknown)
                    .collect(),
            ),
            TypeExpr::Union(items) => items
                .iter()
                .map(|i| self.eval(i, ctx, depth + 1))
                .find(|t| *t != Ty::Unknown)
                .unwrap_or(Ty::Unknown),
        }
    }

    /// The target of a type alias when it is not simply another repository
    /// type: `type Result<T> = std::result::Result<T, Error>`.
    fn eval_alias(&self, sym: SymId, depth: u32) -> Option<Ty> {
        let s = &self.m.symbols[sym];
        if s.kind != Kind::TypeAlias {
            return None;
        }
        let declared = s.facts.declared_type.as_ref()?;
        let ctx = self.ctx_for_symbol(sym, Ty::Unknown, Vec::new());
        match self.eval(declared, &ctx, depth + 1) {
            Ty::Unknown => None,
            ty => Some(ty),
        }
    }

    /// `Self::Name` in type position: an associated type.
    fn eval_self_path(&self, rest: &[String], ctx: &Ctx, depth: u32) -> Ty {
        let Some(name) = rest.first() else {
            return Ty::Unknown;
        };
        let self_ty = self.receiver_self(&ctx.self_ty);
        if let Ty::Bound(bounds) = &self_ty {
            // `Self::Name` where `Self` is only known to satisfy a trait:
            // the bounds the trait puts on that associated type.
            for bound in bounds {
                if let Ty::Sym { sym, .. } = bound {
                    if let Some(found) = self.assoc_bound(*sym, name, depth) {
                        return found;
                    }
                }
            }
            return Ty::Unknown;
        }
        let Ty::Sym { sym, .. } = &self_ty else {
            return Ty::Unknown;
        };
        if self.m.symbols[*sym].kind == Kind::Trait {
            if let Some(found) = self.assoc_bound(*sym, name, depth) {
                return found;
            }
        }
        if let Some(found) = self.assoc_type(*sym, name, depth) {
            return found;
        }
        if self.variants.get(sym).is_some_and(|v| v.contains(name)) {
            return Ty::Variant {
                owner: *sym,
                name: name.clone(),
            };
        }
        Ty::Unknown
    }

    /// Bounds a trait declares on one of its associated types.
    fn assoc_bound(&self, trait_sym: SymId, name: &str, depth: u32) -> Option<Ty> {
        let (bounds, module) = self.assoc_bounds.get(&(trait_sym, name.to_string()))?;
        let ctx = Ctx {
            module: *module,
            func: None,
            self_ty: Ty::Unknown,
            subst: Vec::new(),
            type_params: Vec::new(),
        };
        match self.eval(bounds, &ctx, depth + 1) {
            Ty::Bound(items) if items.is_empty() => None,
            Ty::Unknown => None,
            ty => Some(ty),
        }
    }

    /// `*value`: remove one reference or smart-pointer layer.
    fn deref(&self, ty: &Ty, depth: u32) -> Ty {
        match ty {
            Ty::External { name, args } if std_rust::is_deref_wrapper(name) => {
                args.first().cloned().unwrap_or(Ty::Unknown)
            }
            Ty::Sym { sym, .. } => self
                .assoc_type(*sym, "Target", depth)
                .unwrap_or_else(|| ty.clone()),
            other => other.clone(),
        }
    }

    /// `Self::name` in value position.
    fn self_member(&self, rest: &[String], ctx: &Ctx) -> Names {
        let mut names = Names::default();
        if let Ty::Sym { sym, .. } = self.receiver_self(&ctx.self_ty) {
            names.syms.push(sym);
        }
        for segment in rest {
            names = self.member_of(&names, segment);
        }
        names
    }

    /// An associated type fixed by one of the type's trait implementations.
    fn assoc_type(&self, ty: SymId, name: &str, depth: u32) -> Option<Ty> {
        let supers = self.supers.get(&ty)?;
        for sup in supers {
            if let Some((_, target)) = sup.assoc_types.iter().find(|(n, _)| n == name) {
                let ctx = Ctx {
                    module: sup.module,
                    func: None,
                    self_ty: Ty::Sym {
                        sym: ty,
                        args: Vec::new(),
                    },
                    subst: Vec::new(),
                    type_params: Vec::new(),
                };
                let found = self.eval(target, &ctx, depth + 1);
                if found != Ty::Unknown {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Whether a method implemented for a tuple pattern (`(Status, R)`) is
    /// implemented for a tuple of these element types: `Some(true)` when
    /// every element is a generic parameter of the `impl` or names the
    /// element's type, `Some(false)` when one does not, `None` when an
    /// element's type is not known.
    fn tuple_impl_fits(&self, method: SymId, items: &[Ty]) -> Option<bool> {
        let facts = &self.m.symbols[method].facts;
        let Some(TypeExpr::Tuple(pattern)) = &facts.owner else {
            return Some(false);
        };
        if pattern.len() != items.len() {
            return Some(false);
        }
        let mut certain = true;
        for (wanted, item) in pattern.iter().zip(items) {
            let TypeExpr::Named { path, .. } = wanted else {
                certain = false;
                continue;
            };
            let is_param =
                path.len() == 1 && facts.type_params.iter().any(|(name, _)| *name == path[0]);
            if is_param {
                continue;
            }
            let wanted = path.last().map(String::as_str);
            let have = match item {
                Ty::Sym { sym, .. } => Some(self.m.symbols[*sym].name.as_str()),
                Ty::External { name, .. } => name.rsplit("::").next(),
                _ => None,
            };
            match have {
                Some(have) if Some(have) == wanted => {}
                Some(_) => return Some(false),
                None => certain = false,
            }
        }
        certain.then_some(true)
    }

    /// What awaiting a value of this type gives: the `Output` of its
    /// `IntoFuture` or `Future` implementation.
    fn awaited(&self, ty: SymId, depth: u32) -> Option<Ty> {
        let supers = self.supers.get(&ty)?;
        let future = supers.iter().find(|sup| {
            matches!(
                &sup.parent,
                TypeExpr::Named { path, .. }
                    if matches!(path.last().map(String::as_str), Some("IntoFuture" | "Future"))
            )
        })?;
        let (_, output) = future.assoc_types.iter().find(|(n, _)| n == "Output")?;
        let ctx = Ctx {
            module: future.module,
            func: None,
            self_ty: Ty::Sym {
                sym: ty,
                args: Vec::new(),
            },
            subst: Vec::new(),
            type_params: Vec::new(),
        };
        match self.eval(output, &ctx, depth + 1) {
            Ty::Unknown => None,
            found => Some(found),
        }
    }

    fn field_type(&self, base: &Ty, name: &str, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match base {
            Ty::Sym { sym, args } => {
                if let Some((field, module)) = self
                    .fields
                    .get(&(*sym, String::new()))
                    .and_then(|f| f.get(name))
                {
                    let ctx = self.type_ctx(*sym, args, *module);
                    return self.eval(field, &ctx, depth + 1);
                }
                // A field reached through `Deref`.
                match self.assoc_type(*sym, "Target", depth) {
                    Some(target) => self.field_type(&target, name, depth + 1),
                    None => Ty::Unknown,
                }
            }
            Ty::Variant {
                owner,
                name: variant,
            } => {
                match self
                    .fields
                    .get(&(*owner, variant.clone()))
                    .and_then(|f| f.get(name))
                {
                    Some((field, module)) => {
                        let ctx = self.type_ctx(*owner, &[], *module);
                        self.eval(field, &ctx, depth + 1)
                    }
                    None => Ty::Unknown,
                }
            }
            Ty::Tuple(items) => name
                .parse::<usize>()
                .ok()
                .and_then(|i| items.get(i).cloned())
                .unwrap_or(Ty::Unknown),
            Ty::External {
                name: wrapper,
                args,
            } if std_rust::is_deref_wrapper(wrapper) => args
                .first()
                .map(|inner| self.field_type(inner, name, depth + 1))
                .unwrap_or(Ty::Unknown),
            // A value of unknown type: when one type in the repository
            // declares a field of this name, the value is taken to be one.
            Ty::Unknown => match self.sole_field(name) {
                Some((owner, field, module)) => {
                    let ctx = self.type_ctx(owner, &[], module);
                    self.eval(field, &ctx, depth + 1)
                }
                None => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// The one repository type declaring a field called `name`.
    fn sole_field(&self, name: &str) -> Option<(SymId, &TypeExpr, ModId)> {
        let owner = (*self.sole_fields.get(name)?)?;
        let (field, module) = self.fields.get(&(owner, String::new()))?.get(name)?;
        Some((owner, field, *module))
    }

    /// The field, if any, by whose name alone the type of `expr` was found:
    /// a field read on a value of unknown type, somewhere down the chain.
    fn typed_by_field_name(
        &self,
        expr: &TypeExpr,
        ctx: &Ctx,
        depth: u32,
    ) -> Option<(String, SymId)> {
        if depth > MAX_DEPTH {
            return None;
        }
        match expr {
            TypeExpr::Field { base, name } => {
                if self.eval(base, ctx, depth + 1) == Ty::Unknown {
                    return self
                        .sole_field(name)
                        .map(|(owner, ..)| (name.clone(), owner));
                }
                self.typed_by_field_name(base, ctx, depth + 1)
            }
            TypeExpr::Call {
                receiver: Some(receiver),
                ..
            } => self.typed_by_field_name(receiver, ctx, depth + 1),
            TypeExpr::Inner(inner) | TypeExpr::Deref(inner) => {
                self.typed_by_field_name(inner, ctx, depth + 1)
            }
            _ => None,
        }
    }

    /// Context for evaluating a type's own declarations (field types),
    /// with its generic parameters bound to the given arguments.
    fn type_ctx(&self, ty: SymId, args: &[Ty], module: ModId) -> Ctx {
        let facts = &self.m.symbols[ty].facts;
        let mut subst = Vec::new();
        for (param, arg) in facts.type_args.iter().zip(args) {
            if let TypeExpr::Named { path, .. } = param {
                if path.len() == 1 && *arg != Ty::Unknown {
                    subst.push((path[0].clone(), arg.clone()));
                }
            }
        }
        Ctx {
            module,
            func: None,
            self_ty: Ty::Sym {
                sym: ty,
                args: args.to_vec(),
            },
            subst,
            type_params: facts.type_params.clone(),
        }
    }

    /// What `?`, `unwrap`, iteration or indexing yields.
    fn payload(&self, ty: &Ty, depth: u32) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        match ty {
            Ty::External { name, args } => {
                if let Some(item) = item_binding(args) {
                    return item;
                }
                let types: Vec<&Ty> = args
                    .iter()
                    .filter(|a| !matches!(a, Ty::External { name, .. } if name.starts_with('#')))
                    .collect();
                let nth = |i: usize| types.get(i).map(|t| (*t).clone()).unwrap_or(Ty::Unknown);
                let first = || nth(0);
                match std_rust::short(name) {
                    "Enumerate" => Ty::Tuple(vec![
                        Ty::external("usize", Vec::new()),
                        self.payload(&first(), depth + 1),
                    ]),
                    "HashMap" | "BTreeMap" | "IndexMap" => Ty::Tuple(vec![nth(0), nth(1)]),
                    // Iterators over a map: `Values<K, V>` yields `V`.
                    "Values" | "ValuesMut" | "IntoValues" if types.len() == 2 => nth(1),
                    "Iter" | "IterMut" | "IntoIter" | "Drain" if types.len() == 2 => {
                        Ty::Tuple(vec![nth(0), nth(1)])
                    }
                    // A pointer to a container, or an adaptor over one.
                    wrapper
                        if std_rust::is_deref_wrapper(wrapper)
                            || std_rust::is_iterator_adaptor(wrapper) =>
                    {
                        self.payload(&first(), depth + 1)
                    }
                    // `Result<T, E>` yields `T`; so does any one-parameter
                    // container.
                    "Result" | "Keys" | "IntoKeys" => first(),
                    _ if types.len() <= 1 => first(),
                    // Which of several parameters is the item is not known.
                    _ => Ty::Unknown,
                }
            }
            Ty::Bound(bounds) => bounds
                .iter()
                .find_map(|bound| match bound {
                    Ty::External { args, .. } | Ty::Sym { args, .. } => item_binding(args),
                    _ => None,
                })
                .unwrap_or(Ty::Unknown),
            Ty::Sym { sym, .. } => {
                for assoc in ["Item", "Target", "Output"] {
                    if let Some(found) = self.assoc_type(*sym, assoc, depth) {
                        return found;
                    }
                }
                Ty::Unknown
            }
            _ => Ty::Unknown,
        }
    }

    /// The type a call evaluates to.
    fn call_result(
        &self,
        form: CallForm,
        name: &str,
        qualifier: &[String],
        receiver: Option<&Ty>,
        ctx: &Ctx,
        depth: u32,
    ) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        if form == CallForm::Macro {
            return self.macro_result(name, qualifier, ctx, depth);
        }
        match self.resolve_callee(form, name, qualifier, receiver, ctx, depth) {
            Callee::Target { sym, .. } => {
                let self_ty = match form {
                    CallForm::Method => receiver.map(|r| self.receiver_self(r)),
                    _ => self.qualifier_self(qualifier, ctx, depth),
                };
                self.return_type(sym, self_ty, depth + 1)
            }
            Callee::Constructor(ty) => ty,
            Callee::External(_) => match (form, receiver) {
                (CallForm::Method, Some(receiver)) => {
                    std_rust::method_result(name, receiver, &|t| self.payload(t, depth + 1))
                }
                (CallForm::Path, _) => {
                    // `Vec::new()`, `Builder::default()`: the qualifier type
                    // itself, for functions that construct their type.
                    if !std_rust::is_constructor_name(name) {
                        return Ty::Unknown;
                    }
                    match self.qualifier_self(qualifier, ctx, depth) {
                        Some(ty) => ty,
                        None => match qualifier.last() {
                            Some(last) => Ty::external(last, Vec::new()),
                            None => Ty::Unknown,
                        },
                    }
                }
                (CallForm::Free, _) => match name {
                    "Some" => Ty::external("Option", vec![Ty::Unknown]),
                    "Ok" => Ty::external("Result", vec![Ty::Unknown]),
                    _ => Ty::Unknown,
                },
                _ => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    /// The `Self` a method sees for a receiver: wrappers are looked through.
    fn receiver_self(&self, receiver: &Ty) -> Ty {
        match receiver {
            Ty::External { name, args } if std_rust::is_deref_wrapper(name) => args
                .first()
                .map(|inner| self.receiver_self(inner))
                .unwrap_or(Ty::Unknown),
            other => other.clone(),
        }
    }

    fn qualifier_self(&self, qualifier: &[String], ctx: &Ctx, depth: u32) -> Option<Ty> {
        if qualifier.is_empty() {
            return None;
        }
        let ty = self.eval(
            &TypeExpr::Named {
                path: qualifier.to_vec(),
                args: Vec::new(),
            },
            ctx,
            depth + 1,
        );
        (ty != Ty::Unknown).then_some(ty)
    }

    /// Declared return type of a function, evaluated where it is declared.
    fn return_type(&self, callee: SymId, self_ty: Option<Ty>, depth: u32) -> Ty {
        let s = &self.m.symbols[callee];
        let Some(declared) = &s.facts.declared_type else {
            return Ty::Unknown;
        };
        let module = self.module_of(s.file, &s.facts.module);
        // `Self` is the impl's target type; generic parameters of the impl
        // take the receiver's arguments.
        // A generic parameter in a return type stands for whatever the call
        // supplies. Without that, only its name is known: keep it out of
        // scope so it evaluates to unknown rather than to its bounds.
        let base_ctx = Ctx {
            module,
            func: Some(callee),
            self_ty: Ty::Unknown,
            subst: Vec::new(),
            type_params: s
                .facts
                .type_params
                .iter()
                .map(|(name, _)| (name.clone(), Vec::new()))
                .collect(),
        };
        let mut subst = Vec::new();
        let owner_ty = match (&s.facts.owner, &self_ty) {
            (Some(_), Some(Ty::Sym { sym, args })) => {
                for (param, arg) in s.facts.type_args.iter().zip(args) {
                    if let TypeExpr::Named { path, .. } = param {
                        if path.len() == 1 && *arg != Ty::Unknown {
                            subst.push((path[0].clone(), arg.clone()));
                        }
                    }
                }
                Ty::Sym {
                    sym: *sym,
                    args: args.clone(),
                }
            }
            (Some(_), Some(other @ (Ty::Bound(_) | Ty::External { .. }))) => other.clone(),
            (Some(owner), _) => self.eval(owner, &base_ctx, depth + 1),
            (None, _) => Ty::Unknown,
        };
        let ctx = Ctx {
            self_ty: owner_ty,
            subst,
            ..base_ctx
        };
        self.eval(declared, &ctx, depth + 1)
    }

    // ------------------------------------------------------------------
    // Callee resolution
    // ------------------------------------------------------------------

    fn pick(&self, mut candidates: Vec<SymId>, why: String) -> Callee {
        candidates.sort();
        candidates.dedup();
        match candidates.len() {
            0 => Callee::Unknown(why),
            1 => Callee::Target {
                sym: candidates[0],
                why,
            },
            _ => Callee::Ambiguous { candidates, why },
        }
    }

    fn resolve_callee(
        &self,
        form: CallForm,
        name: &str,
        qualifier: &[String],
        receiver: Option<&Ty>,
        ctx: &Ctx,
        depth: u32,
    ) -> Callee {
        match form {
            CallForm::Method => match receiver {
                Some(receiver) => match self.method_lookup(receiver, name, depth) {
                    Callee::External(why) if self.std_lacks(receiver, name, depth) => self
                        .blanket_in_scope(name, ctx)
                        .unwrap_or(Callee::External(why)),
                    found => found,
                },
                None => Callee::Unknown("receiver not recorded".to_string()),
            },
            CallForm::Free => {
                let names = self.lookup_first(ctx.module, ctx.func, name, false);
                self.callable_from_names(&names, name, "name in scope")
            }
            CallForm::Value if qualifier.is_empty() => {
                let names = self.lookup_first(ctx.module, ctx.func, name, false);
                self.callable_from_names(&names, name, "name in scope, passed as a value")
            }
            CallForm::Path | CallForm::Value => self.path_callee(name, qualifier, ctx, depth),
            CallForm::Macro | CallForm::New => Callee::Unknown("not a function call".to_string()),
        }
    }

    /// Whether `receiver` is a standard-library type, or a reference to one,
    /// which the standard-library table gives no method called `name`. A
    /// type from another crate may have a method of any name of its own,
    /// which Rust would call before a trait's.
    fn std_lacks(&self, receiver: &Ty, name: &str, depth: u32) -> bool {
        let mut ty = receiver;
        while let Ty::External {
            name: wrapper,
            args,
        } = ty
        {
            match (wrapper.as_str(), args.first()) {
                ("&" | "&mut", Some(inner)) => ty = inner,
                _ => break,
            }
        }
        let Ty::External {
            name: type_name, ..
        } = ty
        else {
            return false;
        };
        let head = type_name.split("::").next().unwrap_or_default();
        let from_std = matches!(head, "std" | "core" | "alloc")
            || (!type_name.contains("::") && std_rust::is_prelude_or_std(type_name));
        from_std
            && std_rust::method_result(name, ty, &|t| self.payload(t, depth + 1)) == Ty::Unknown
    }

    /// A method no type of the call's receiver gives, but a trait of the
    /// repository implemented for every type its bound admits does: Rust
    /// calls such a method only where the trait is in scope, so it is the
    /// target when exactly one such trait is in scope at the call.
    fn blanket_in_scope(&self, name: &str, ctx: &Ctx) -> Option<Callee> {
        let candidates = self.blanket_methods.get(name)?;
        let in_scope: Vec<(SymId, SymId)> = candidates
            .iter()
            .copied()
            .filter(|&(trait_sym, _)| {
                let trait_name = &self.m.symbols[trait_sym].name;
                self.lookup_first(ctx.module, ctx.func, trait_name, false)
                    .syms
                    .contains(&trait_sym)
            })
            .collect();
        let [(trait_sym, method)] = in_scope.as_slice() else {
            return None;
        };
        Some(Callee::Target {
            sym: *method,
            why: format!(
                "`{}` is implemented for every type its bound admits and is in scope here",
                self.m.symbols[*trait_sym].name
            ),
        })
    }

    /// Turn resolved names into a callee, for the value namespace.
    fn callable_from_names(&self, names: &Names, name: &str, how: &str) -> Callee {
        let callables: Vec<SymId> = names
            .syms
            .iter()
            .copied()
            .filter(|&s| self.m.symbols[s].kind.is_callable())
            .collect();
        if !callables.is_empty() {
            return self.pick(callables, format!("{how}: `{name}`"));
        }
        if let Some((owner, variant)) = &names.variant {
            return Callee::Constructor(Ty::Sym {
                sym: *owner,
                args: Vec::new(),
            })
            .tap_variant(variant);
        }
        if let Some(&ty) = names
            .syms
            .iter()
            .find(|&&s| matches!(self.m.symbols[s].kind, Kind::Class | Kind::Enum))
        {
            // A tuple-struct constructor.
            return Callee::Constructor(Ty::Sym {
                sym: ty,
                args: Vec::new(),
            });
        }
        if let Some(external) = &names.external {
            return Callee::External(format!("`{external}` is defined outside the repository"));
        }
        Callee::Unknown(format!("no definition of `{name}` is in scope"))
    }

    fn path_callee(&self, name: &str, qualifier: &[String], ctx: &Ctx, depth: u32) -> Callee {
        let written = format!("{}::{}", qualifier.join("::"), name);
        // `Self::name`, `T::name`: through the type the context gives.
        if qualifier.len() == 1 {
            let head = qualifier[0].as_str();
            let ty = if head == "Self" {
                Some(ctx.self_ty.clone())
            } else {
                self.bound_of(head, ctx, depth)
            };
            if let Some(ty) = ty {
                return match self.assoc_lookup(&ty, name, depth) {
                    Callee::Unknown(_) if ty == Ty::Unknown => {
                        Callee::Unknown(format!("type of `{head}` is not known here"))
                    }
                    other => other,
                };
            }
        }
        let qualifier_names = if qualifier.first().map(String::as_str) == Some("Self") {
            self.self_member(&qualifier[1..], ctx)
        } else {
            self.resolve_path(ctx.module, ctx.func, qualifier)
        };
        if let Some(external) = &qualifier_names.external {
            // A function the repository implements for an external type
            // (`impl SinkError for io::Error`).
            if let Some(methods) = self.ext_members.get(external).and_then(|m| m.get(name)) {
                return self.pick(
                    methods.clone(),
                    format!("function `{name}` implemented here for `{external}`"),
                );
            }
            // A trait function called without naming the implementing type
            // (`Default::default()`): the repository's implementations are
            // possible targets, and nothing at the call picks one.
            let last = qualifier.last().map(String::as_str).unwrap_or_default();
            let implemented_here = self.m.by_name.get(name).is_some_and(|syms| {
                syms.iter().any(|&s| {
                    matches!(
                        &self.m.symbols[s].facts.implements,
                        Some(TypeExpr::Named { path, .. }) if path.last().map(String::as_str) == Some(last)
                    )
                })
            });
            if implemented_here {
                return Callee::Unknown(format!(
                    "`{written}` is a trait function; the implementing type is not named at the call"
                ));
            }
        }
        let names = self.member_of(&qualifier_names, name);
        match self.callable_from_names(&names, name, &format!("path `{written}`")) {
            Callee::Unknown(_) => {
                let types = self.type_syms(&qualifier_names);
                if let Some(ty) = types.iter().find(|ty| self.macro_members.contains(ty)) {
                    Callee::Unknown(self.maybe_macro_member(&self.m.symbols[*ty].name, name))
                } else if !types.is_empty() {
                    // A repository type without that function: it comes
                    // from a derived or external trait.
                    Callee::External(format!(
                        "`{written}`: no such function on the repository type; it comes from a trait defined elsewhere"
                    ))
                } else if qualifier_names.is_empty() {
                    Callee::Unknown(format!("`{}` does not resolve", qualifier.join("::")))
                } else {
                    Callee::Unknown(format!("`{written}` does not resolve to a function"))
                }
            }
            other => other,
        }
    }

    /// Why a member the index does not hold may still be the type's own.
    fn maybe_macro_member(&self, type_name: &str, name: &str) -> String {
        format!(
            "`{type_name}` has members a macro generates; `{name}` may be one of them, \
             or come from a trait defined elsewhere"
        )
    }

    /// An associated function reached through a type rather than a path.
    fn assoc_lookup(&self, ty: &Ty, name: &str, depth: u32) -> Callee {
        match ty {
            Ty::Sym { sym, .. } => {
                if self.variants.get(sym).is_some_and(|v| v.contains(name)) {
                    return Callee::Constructor(ty.clone());
                }
                let candidates = self.assoc_candidates(*sym, name);
                if candidates.is_empty() && self.macro_members.contains(sym) {
                    Callee::Unknown(self.maybe_macro_member(&self.m.symbols[*sym].name, name))
                } else if candidates.is_empty() {
                    Callee::External(format!(
                        "`{}` has no function `{name}` in the repository",
                        self.m.symbols[*sym].name
                    ))
                } else {
                    self.pick(
                        candidates,
                        format!("function `{name}` of `{}`", self.m.symbols[*sym].name),
                    )
                }
            }
            _ => self.method_lookup(ty, name, depth),
        }
    }

    /// The method `name` that a value of type `ty` provides.
    fn method_lookup(&self, ty: &Ty, name: &str, depth: u32) -> Callee {
        if depth > MAX_DEPTH {
            return Callee::Unknown("type too deeply nested".to_string());
        }
        match ty {
            Ty::Sym { sym, .. } => {
                let type_name = &self.m.symbols[*sym].name;
                let candidates = self.assoc_candidates(*sym, name);
                if !candidates.is_empty() {
                    return self.pick(candidates, format!("method `{name}` of `{type_name}`"));
                }
                if let Some(target) = self.assoc_type(*sym, "Target", depth) {
                    return self.method_lookup(&target, name, depth + 1);
                }
                // `.await` is transparent in this model, so a value of a
                // type that implements `IntoFuture` may be what awaiting it
                // gives: a method the type lacks is looked up there.
                if let Some(output) = self.awaited(*sym, depth) {
                    let found = self.method_lookup(&output, name, depth + 1);
                    if matches!(found, Callee::Target { .. } | Callee::Ambiguous { .. }) {
                        return found;
                    }
                }
                if self.macro_members.contains(sym) {
                    return Callee::Unknown(self.maybe_macro_member(type_name, name));
                }
                Callee::External(format!(
                    "`{type_name}` has no method `{name}` in the repository; it comes from a trait defined elsewhere"
                ))
            }
            Ty::Bound(bounds) => {
                let mut candidates = Vec::new();
                let mut any_repo_trait = false;
                for bound in bounds {
                    if let Ty::Sym { sym, .. } = bound {
                        any_repo_trait = true;
                        if let Some(methods) = self.members.get(sym).and_then(|m| m.get(name)) {
                            candidates.extend(methods.iter().copied());
                        } else {
                            let mut seen = HashSet::new();
                            self.trait_defaults(*sym, name, &mut candidates, &mut seen, 0);
                        }
                    }
                }
                if !candidates.is_empty() {
                    return self.pick(candidates, format!("method `{name}` of a trait bound"));
                }
                if bounds.is_empty() {
                    return Callee::Unknown("generic value with no trait bound".to_string());
                }
                if any_repo_trait {
                    Callee::External(format!(
                        "no trait bound in the repository declares `{name}`"
                    ))
                } else {
                    Callee::External(format!(
                        "`{name}` comes from a trait bound defined outside the repository"
                    ))
                }
            }
            Ty::External {
                name: type_name,
                args,
            } => {
                // Methods the repository adds to an external type.
                if let Some(methods) = self.ext_members.get(type_name).and_then(|m| m.get(name)) {
                    return self.pick(
                        methods.clone(),
                        format!("method `{name}` implemented here for `{type_name}`"),
                    );
                }
                if std_rust::is_deref_wrapper(type_name) && !std_rust::wrapper_owns(type_name, name)
                {
                    if let Some(inner) = args.first() {
                        if *inner != Ty::Unknown {
                            return self.method_lookup(inner, name, depth + 1);
                        }
                    }
                    return Callee::Unknown(format!("contents of `{type_name}` are not known"));
                }
                Callee::External(format!("`{type_name}` is defined outside the repository"))
            }
            Ty::Variant { owner, .. } => self.method_lookup(
                &Ty::Sym {
                    sym: *owner,
                    args: Vec::new(),
                },
                name,
                depth + 1,
            ),
            Ty::Tuple(items) => {
                let Some(implemented) = self.tuple_members.get(name) else {
                    return Callee::External("tuples are built in".to_string());
                };
                // Only an implementation every element of which is seen to
                // fit is linked; one that merely might fit is not.
                let fitting: Vec<SymId> = implemented
                    .iter()
                    .copied()
                    .filter(|&method| self.tuple_impl_fits(method, items) == Some(true))
                    .collect();
                if fitting.is_empty() {
                    return Callee::Unknown(format!(
                        "the repository implements `{name}` for tuples, but for none the index \
                         can match to this one"
                    ));
                }
                self.pick(
                    fitting,
                    format!("method `{name}` implemented for this tuple"),
                )
            }
            Ty::Unknown => Callee::Unknown("receiver type is not known".to_string()),
        }
    }

    // ------------------------------------------------------------------
    // Entry point
    // ------------------------------------------------------------------

    pub fn resolve(&self, call: &CallRow) -> Decision {
        if call.form == CallForm::Macro {
            return Decision::unlinked(Label::Macro, "macro invocation");
        }
        let ctx = self.ctx_for_call(call);
        let qualifier: Vec<String> = call
            .qualifier
            .as_deref()
            .filter(|q| !q.is_empty())
            .map(|q| q.split("::").map(str::to_string).collect())
            .unwrap_or_default();
        let receiver = call.receiver_type.as_ref().map(|r| self.eval(r, &ctx, 0));
        let callee = self.resolve_callee(
            call.form,
            &call.callee_name,
            &qualifier,
            receiver.as_ref(),
            &ctx,
            0,
        );
        match callee {
            Callee::Target { sym, why } => {
                let label = match call.form {
                    CallForm::Method => Label::ReceiverType,
                    CallForm::Path => Label::Qualified,
                    CallForm::Value if !qualifier.is_empty() => Label::Qualified,
                    _ => {
                        if self.m.symbols[sym].file == call.file {
                            Label::SameFile
                        } else {
                            Label::Import
                        }
                    }
                };
                // Say so when the receiver's type rests on a field name.
                let guessed = call
                    .receiver_type
                    .as_ref()
                    .filter(|_| call.form == CallForm::Method)
                    .and_then(|r| self.typed_by_field_name(r, &ctx, 0));
                let why = match guessed {
                    Some((field, owner)) => format!(
                        "{why}; the receiver is typed by its field `{field}`, which only `{}` declares",
                        self.m.symbols[owner].name
                    ),
                    None => why,
                };
                Decision::linked(sym, label, why)
            }
            Callee::Ambiguous { candidates, why } => Decision::ambiguous(candidates, why),
            Callee::External(why) => Decision::unlinked(Label::External, why),
            Callee::Constructor(_) => Decision::unlinked(
                Label::Constructor,
                "tuple-struct or enum-variant constructor",
            ),
            Callee::Unknown(why) => {
                let mut decision = Decision::unlinked(Label::Unknown, why);
                // List same-named methods so a reader can see what the call
                // might reach; none of them is linked.
                if call.form == CallForm::Method {
                    decision.candidates = self.same_named_methods(&call.callee_name);
                }
                decision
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
                        self.m.symbols[s].kind == Kind::Method
                            && self.m.language_of(s) == Some(Language::Rust)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.truncate(20);
        out
    }
}

impl Callee {
    /// Constructor of a specific variant; the variant name is not kept.
    fn tap_variant(self, _variant: &str) -> Self {
        self
    }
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
