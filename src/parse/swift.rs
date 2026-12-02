//! Swift parser.
//!
//! Extracts symbols, imports and calls. For every call it keeps the argument
//! labels, the receiver as written and a syntactic description of the
//! receiver's type, built from declared types, initializers, optional
//! bindings, loops and closures. Nothing is resolved here; `crate::resolve`
//! evaluates these facts against the index.
//!
//! What is a symbol:
//!
//! - struct, class, actor (`class`), enum (`enum`), protocol (`interface`)
//!   and typealias (`type_alias`), named through the types they are nested
//!   in. An extension is not a symbol: its members carry the extended type
//!   as `facts.owner`, as a Rust `impl` does.
//! - functions, methods and protocol requirements; initializers are named
//!   `init`, deinitializers `deinit`, subscripts `subscript`, operator
//!   functions by their operator.
//! - a computed property, by the property's name: it is its getter. `set`,
//!   `willSet` and `didSet` blocks are symbols of their own, written inside
//!   it. All of these carry the decorator `property` or `accessor`.
//!
//! Stored properties, protocol property requirements and enum cases are
//! fields (`ParseResult::fields`), not symbols.
//!
//! How Swift uses the shared call-site fields:
//!
//! - `callee_name` is the name written: `f`, `Type` for `Type(…)`, `init`
//!   for `x.init(…)` and `.init(…)`.
//! - `qualifier` holds the argument labels, each followed by a colon, the
//!   way Swift writes a function's full name: `_:label:` for `f(1, label: 2)`.
//!   A trailing closure is `{}`. Labels are part of the callee's identity.
//! - `form` is `free` for a bare name, `method` when something is written
//!   before the dot (a value or a type: the resolver tells them apart),
//!   `path` for an implicit member, `.name(…)`, and `new` for an attribute
//!   with arguments, `@Name(…)`, which calls the initializer of a type.
//! - `module` is the path of the type the call is written in.
//!
//! Type descriptions use these conventions on top of `TypeExpr`:
//!
//! - `Item { path: [name] }` is a bare identifier that is not a local: a
//!   property of the enclosing type, a type, or a global.
//! - `Named { path: ["Self"] }` is `self`; `["#super"]` is `super`.
//! - `Named { path: ["#meta"], args: [T] }` is the type `T` itself.
//! - `Named { path: ["#fn"], args: [R, P0, P1, …] }` is a function type.
//! - `Named { path: ["#arg", label, index], args: [call] }` is the declared
//!   type of the parameter an argument of `call` is passed to.
//! - `Named { path: ["#param", k], args: [F] }` is parameter `k` of the
//!   function type `F`.
//! - `Named { path: ["#payload", case, index], args: [E] }` is a payload
//!   value of an enum case of `E`.
//! - `Named { path: ["#return"], args: [F] }` is the result of the function
//!   type `F`.
//! - `Named { path: ["#call"], args: [R, A0, A1, …] }`, as the
//!   `receiver_type` of a call, adds the types of the arguments that are
//!   readable to the receiver's type `R`. A closure's is not: it comes
//!   from the parameter. A literal is `Named { path: ["#literal", kind] }`
//!   with kind `int`, `float`, `string` or `bool`: its type comes from the
//!   parameter too, but not every type can be written as that literal.
//! - `Deref(T)` is an optional unwrapped; `Inner(T)` an element of a
//!   sequence.
//! - `Call` carries the argument labels in `qualifier`; a subscript is a
//!   call of `subscript`.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::types::{
    CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedCall, ParsedField,
    ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};
use crate::parse::LanguageParser;

pub struct SwiftParser;

impl Default for SwiftParser {
    fn default() -> Self {
        Self::new()
    }
}

impl SwiftParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for SwiftParser {
    fn language(&self) -> Language {
        Language::Swift
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_swift::LANGUAGE.into())?;
        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;
        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut walker = Walker {
            src: source,
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            types: Vec::new(),
            fns: Vec::new(),
            scopes: vec![HashMap::new()],
            returns: Vec::new(),
        };
        walker.block(root);
        Ok(walker.out)
    }
}

/// How deep a locally inferred type description may nest.
const MAX_TYPE_DEPTH: usize = 14;

/// Shorthand closure parameters bound when a closure names none.
const SHORTHAND_PARAMS: usize = 6;

type Generics = Vec<(String, Vec<TypeExpr>)>;

/// A type or extension body being walked.
struct TypeScope {
    /// The type as other files name it: `["Outer", "Inner"]`.
    path: Vec<String>,
    /// Qualified name of the type, the prefix of its members' names.
    qualified: String,
    /// Symbol of the type; `None` inside an extension.
    index: Option<usize>,
    generics: Generics,
    is_protocol: bool,
    /// Stored instance properties in order, as the labels and types of the
    /// memberwise initializer: `name`, or `name=` where it has a default.
    memberwise: Vec<(String, TypeExpr)>,
    /// The body declares an initializer, so none is written for it.
    declares_init: bool,
}

/// A function, initializer or accessor body being walked.
struct FnScope {
    index: usize,
    /// `self` is the type, not an instance.
    is_static: bool,
    generics: Generics,
}

/// Attributes of the language that take arguments. Any other attribute
/// written with an argument list names a type and calls its initializer.
const BUILTIN_ATTRIBUTES: &[&str] = &[
    "available",
    "objc",
    "inline",
    "convention",
    "differentiable",
    "derivative",
    "transpose",
    "backDeployed",
    "storageRestrictions",
    "attached",
    "freestanding",
    "exclusivity",
    "abi",
    "lifetime",
    "specialized",
    "unsafe",
    "isolated",
    "nonisolated",
];

struct Param<'t> {
    label: String,
    name: String,
    ty: TypeExpr,
    default: Option<Node<'t>>,
    variadic: bool,
}

/// Modifiers and attributes written before a declaration.
#[derive(Default)]
struct Mods<'t> {
    is_static: bool,
    exported: bool,
    decorators: Vec<String>,
    attributes: Vec<Node<'t>>,
}

/// The arguments of one call, as written.
struct Args<'t> {
    /// `x[…]`: a subscript, not a call.
    brackets: bool,
    /// One label per argument: the label, `_`, or `{}` for the first
    /// trailing closure.
    labels: Vec<String>,
    /// Argument values, aligned with the first labels. `None` for a label
    /// of a function reference, `f(a:b:)`.
    values: Vec<Option<Node<'t>>>,
    /// Trailing closures, aligned with the last labels.
    closures: Vec<Node<'t>>,
}

impl Args<'_> {
    /// `_:label:` — the labels the way a Swift function name writes them.
    fn signature(&self) -> String {
        self.labels.iter().map(|l| format!("{l}:")).collect()
    }
}

struct NewSymbol<'s> {
    name: &'s str,
    kind: SymbolKind,
    /// Index and qualified name of the definition it is written in.
    parent: (Option<usize>, Option<String>),
    exported: bool,
    decorators: Vec<String>,
    facts: SymbolFacts,
}

struct Walker<'a> {
    src: &'a str,
    out: ParseResult,
    /// Enclosing types and extensions, innermost last.
    types: Vec<TypeScope>,
    /// Enclosing functions and accessors, innermost last. Emptied while a
    /// type declared inside a function is walked.
    fns: Vec<FnScope>,
    /// Local bindings. Closures and blocks add a scope and see those outside.
    scopes: Vec<HashMap<String, TypeExpr>>,
    /// What `return` gives in each enclosing function and closure,
    /// innermost last, where a type states it.
    returns: Vec<Option<TypeExpr>>,
}

fn kids<'t>(node: Node<'t>) -> Vec<(Node<'t>, Option<&'static str>)> {
    let mut out = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            out.push((cursor.node(), cursor.field_name()));
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

fn named_kids<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|c| !matches!(c.kind(), "comment" | "multiline_comment"))
        .collect()
}

fn named(name: &str) -> TypeExpr {
    TypeExpr::named(name)
}

fn generic(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args,
    }
}

fn meta(of: TypeExpr) -> TypeExpr {
    generic("#meta", vec![of])
}

/// The declared type of the parameter that argument `index`, written with
/// `label`, of `call` is passed to.
fn arg_type(call: &TypeExpr, label: &str, index: usize) -> TypeExpr {
    TypeExpr::Named {
        path: vec!["#arg".to_string(), label.to_string(), index.to_string()],
        args: vec![call.clone()],
    }
}

/// The result of a function type.
fn return_type_of(function: &TypeExpr) -> TypeExpr {
    generic("#return", vec![function.clone()])
}

/// Does a type description depend on the parameter an argument is passed
/// to? Such a type cannot say which function is called.
fn mentions_argument(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Named { path, args } => {
            path.first().is_some_and(|p| p == "#arg") || args.iter().any(mentions_argument)
        }
        TypeExpr::Call { receiver, .. } => receiver.as_deref().is_some_and(mentions_argument),
        TypeExpr::Field { base, .. } | TypeExpr::TupleElem { base, .. } => mentions_argument(base),
        TypeExpr::Inner(inner) | TypeExpr::Deref(inner) => mentions_argument(inner),
        TypeExpr::Tuple(items) | TypeExpr::Bound(items) | TypeExpr::Union(items) => {
            items.iter().any(mentions_argument)
        }
        TypeExpr::Item { .. } | TypeExpr::Unknown => false,
    }
}

/// Parameter `k` of a function type.
fn param_type(function: &TypeExpr, k: usize) -> TypeExpr {
    TypeExpr::Named {
        path: vec!["#param".to_string(), k.to_string()],
        args: vec![function.clone()],
    }
}

fn payload_type(subject: &TypeExpr, case: &str, index: usize) -> TypeExpr {
    TypeExpr::Named {
        path: vec!["#payload".to_string(), case.to_string(), index.to_string()],
        args: vec![subject.clone()],
    }
}

fn capped(ty: TypeExpr) -> TypeExpr {
    if ty.depth() > MAX_TYPE_DEPTH {
        TypeExpr::Unknown
    } else {
        ty
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn is_type_node(kind: &str) -> bool {
    matches!(
        kind,
        "user_type"
            | "optional_type"
            | "array_type"
            | "dictionary_type"
            | "tuple_type"
            | "function_type"
            | "opaque_type"
            | "existential_type"
            | "metatype"
            | "protocol_composition_type"
            | "type_identifier"
    )
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    /// An identifier without the backticks that escape a keyword.
    fn name_of(&self, node: Node) -> String {
        self.text(node).trim_matches('`').to_string()
    }

    // ------------------------------------------------------------------
    // Scopes
    // ------------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn bind(&mut self, name: String, ty: TypeExpr) {
        if name == "_" {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, capped(ty));
        }
    }

    /// The definition new symbols are written in.
    fn container(&self) -> (Option<usize>, Option<String>) {
        if let Some(function) = self.fns.last() {
            return (
                Some(function.index),
                Some(self.out.symbols[function.index].qualified_name.clone()),
            );
        }
        match self.types.last() {
            Some(scope) => (scope.index, Some(scope.qualified.clone())),
            None => (None, None),
        }
    }

    /// True for a member of a type or extension, false for a global or a
    /// local of a function.
    fn in_type(&self) -> bool {
        self.fns.is_empty() && !self.types.is_empty()
    }

    fn owner(&self) -> Option<TypeExpr> {
        if !self.in_type() {
            return None;
        }
        self.types.last().map(|scope| TypeExpr::Named {
            path: scope.path.clone(),
            args: Vec::new(),
        })
    }

    fn generics_in_scope(&self, own: &Generics) -> Generics {
        let mut merged: Generics = Vec::new();
        let lists = self
            .types
            .iter()
            .map(|t| &t.generics)
            .chain(self.fns.iter().map(|f| &f.generics))
            .chain(std::iter::once(own));
        for list in lists {
            for (name, bounds) in list {
                match merged.iter_mut().find(|(n, _)| n == name) {
                    Some(existing) => existing.1 = bounds.clone(),
                    None => merged.push((name.clone(), bounds.clone())),
                }
            }
        }
        merged
    }

    fn signature(&self, node: Node) -> String {
        let end = kids(node)
            .into_iter()
            .find(|(c, _)| {
                matches!(
                    c.kind(),
                    "function_body"
                        | "class_body"
                        | "enum_class_body"
                        | "protocol_body"
                        | "computed_property"
                        | "willset_didset_block"
                )
            })
            .map(|(c, _)| c.start_byte())
            .unwrap_or_else(|| node.end_byte());
        let text = self.src.get(node.start_byte()..end).unwrap_or_default();
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        truncate(&collapsed, 240)
    }

    fn push_symbol(&mut self, node: Node, new: NewSymbol) -> usize {
        let (parent_index, parent_name) = new.parent;
        let qualified_name = match &parent_name {
            Some(parent) => format!("{parent}.{}", new.name),
            None => new.name.to_string(),
        };
        self.out.symbols.push(ParsedSymbol {
            name: new.name.to_string(),
            qualified_name,
            kind: new.kind,
            line_start: node.start_position().row as u32 + 1,
            line_end: node.end_position().row as u32 + 1,
            is_exported: new.exported,
            signature: self.signature(node),
            decorators: new.decorators,
            parent_name,
            parent_index,
            facts: new.facts,
        });
        self.out.symbols.len() - 1
    }

    // ------------------------------------------------------------------
    // Statements and declarations
    // ------------------------------------------------------------------

    fn block(&mut self, node: Node) {
        for child in named_kids(node) {
            self.statement(child);
        }
    }

    fn scoped_block(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        self.block(node);
        self.scopes.pop();
    }

    fn statement(&mut self, node: Node) {
        match node.kind() {
            "directive"
            | "diagnostic"
            | "operator_declaration"
            | "precedence_group_declaration"
            | "shebang_line"
            | "statement_label"
            | "macro_declaration" => {}
            "import_declaration" => self.import(node),
            "class_declaration" => self.type_decl(node),
            "protocol_declaration" => self.protocol_decl(node),
            "function_declaration" | "protocol_function_declaration" => self.function(node),
            "init_declaration" => self.initializer(node),
            "deinit_declaration" => self.deinitializer(node),
            "subscript_declaration" => self.subscript(node),
            "property_declaration" | "protocol_property_declaration" => self.property(node),
            "typealias_declaration" => self.typealias(node),
            "associatedtype_declaration" => self.associated_type(node),
            "enum_entry" => self.enum_entry(node),
            _ => {
                self.expr(node, None);
            }
        }
    }

    fn import(&mut self, node: Node) {
        let Some(path) = named_kids(node)
            .into_iter()
            .find(|c| c.kind() == "identifier")
        else {
            return;
        };
        let Some(first) = named_kids(path)
            .into_iter()
            .find(|c| c.kind() == "simple_identifier")
        else {
            return;
        };
        let module = self.name_of(first);
        self.out.imports.push(ParsedImport {
            imported_name: module.clone(),
            module_path: module,
            line: node.start_position().row as u32 + 1,
            is_external: true,
            original_name: None,
            kind: crate::parse::types::ImportKind::Named,
        });
    }

    fn modifiers<'t>(&self, node: Node<'t>) -> Mods<'t> {
        let mut mods = Mods::default();
        for (child, _) in kids(node) {
            match child.kind() {
                "modifiers" => {
                    for (inner, _) in kids(child) {
                        self.modifier(inner, &mut mods);
                    }
                }
                "attribute" => self.modifier(child, &mut mods),
                // `class func`, `class var`.
                "class" if node.kind() != "class_declaration" => mods.is_static = true,
                _ => {}
            }
        }
        mods
    }

    fn modifier<'t>(&self, node: Node<'t>, mods: &mut Mods<'t>) {
        match node.kind() {
            "attribute" => {
                if let Some(name) = named_kids(node)
                    .into_iter()
                    .find(|c| c.kind() == "user_type")
                {
                    mods.decorators.push(self.text(name).to_string());
                }
                mods.attributes.push(node);
            }
            "property_modifier" => {
                if matches!(self.text(node), "static" | "class") {
                    mods.is_static = true;
                }
            }
            "visibility_modifier" => match self.text(node) {
                "public" | "open" => mods.exported = true,
                // Seen in its own file only; the resolver needs to know.
                access @ ("private" | "fileprivate") => mods.decorators.push(access.to_string()),
                _ => {}
            },
            "member_modifier" | "property_behavior_modifier" => {
                mods.decorators.push(self.text(node).to_string());
            }
            _ => {}
        }
    }

    /// Calls written in attribute arguments: `@Option(help: text())`.
    fn attribute_arguments(&mut self, mods: &Mods) {
        for attribute in &mods.attributes {
            self.attribute(*attribute);
        }
    }

    /// `@Name(label: value)`: an attribute with arguments is a call of the
    /// initializer of the type it names, unless it is one of the language's.
    fn attribute(&mut self, node: Node) {
        let children = kids(node);
        let mut args = Args {
            brackets: false,
            labels: Vec::new(),
            values: Vec::new(),
            closures: Vec::new(),
        };
        let mut name_node = None;
        let mut parenthesized = false;
        let mut i = 0;
        while i < children.len() {
            let (child, _) = children[i];
            i += 1;
            match child.kind() {
                "(" => parenthesized = true,
                "user_type" if !parenthesized => {
                    name_node = named_kids(child)
                        .into_iter()
                        .rfind(|c| c.kind() == "type_identifier");
                }
                _ if parenthesized && child.is_named() => {
                    let labels_next = child.kind() == "simple_identifier"
                        && children.get(i).is_some_and(|(n, _)| n.kind() == ":");
                    if labels_next {
                        if let Some((value, _)) = children.get(i + 1) {
                            args.labels.push(self.name_of(child));
                            args.values.push(Some(*value));
                            i += 2;
                        }
                    } else if !self.text(child).is_empty() {
                        args.labels.push("_".to_string());
                        args.values.push(Some(child));
                    }
                }
                _ => {}
            }
        }
        let called = name_node.filter(|n| {
            let name = self.text(*n);
            parenthesized && !name.starts_with('_') && !BUILTIN_ATTRIBUTES.contains(&name)
        });
        let Some(name_node) = called else {
            self.walk_arguments(&args, None);
            return;
        };
        let name = self.name_of(name_node);
        let call = TypeExpr::Call {
            form: CallForm::New,
            name: name.clone(),
            qualifier: args.labels.clone(),
            receiver: None,
        };
        let row = self.record(name_node, &name, CallForm::New, None, None, &args);
        let values = self.walk_arguments(&args, Some(&call));
        self.argument_types(row, &values);
    }

    fn type_parameters(&self, node: Node) -> Generics {
        let mut generics = Generics::new();
        let Some(list) = named_kids(node)
            .into_iter()
            .find(|c| c.kind() == "type_parameters")
        else {
            return generics;
        };
        for param in named_kids(list) {
            if param.kind() != "type_parameter" {
                continue;
            }
            let mut name = None;
            let mut bounds = Vec::new();
            for child in named_kids(param) {
                match child.kind() {
                    "type_identifier" if name.is_none() => name = Some(self.name_of(child)),
                    kind if is_type_node(kind) => bounds.extend(self.bounds(child)),
                    _ => {}
                }
            }
            if let Some(name) = name {
                generics.push((name, bounds));
            }
        }
        generics
    }

    /// The protocols a bound names: `P & Q` is two.
    fn bounds(&self, node: Node) -> Vec<TypeExpr> {
        match self.ty(node) {
            TypeExpr::Bound(items) => items,
            other => vec![other],
        }
    }

    /// Bounds a `where` clause adds: `where T: P`.
    fn where_bounds(&self, node: Node, generics: &mut Generics) {
        let Some(constraints) = named_kids(node)
            .into_iter()
            .find(|c| c.kind() == "type_constraints")
        else {
            return;
        };
        for constraint in named_kids(constraints) {
            for inner in named_kids(constraint) {
                if inner.kind() != "inheritance_constraint" {
                    continue;
                }
                let Some(constrained) = inner.child_by_field_name("constrained_type") else {
                    continue;
                };
                let name = self.text(constrained).to_string();
                if name.contains('.') {
                    continue;
                }
                let bound: Vec<TypeExpr> = named_kids(inner)
                    .into_iter()
                    .filter(|c| c.id() != constrained.id() && is_type_node(c.kind()))
                    .flat_map(|c| self.bounds(c))
                    .collect();
                match generics.iter_mut().find(|(n, _)| *n == name) {
                    Some(existing) => existing.1.extend(bound),
                    None => generics.push((name, bound)),
                }
            }
        }
    }

    fn heritage(&mut self, node: Node, path: &[String], index: Option<usize>, kind: HeritageKind) {
        for child in named_kids(node) {
            if child.kind() != "inheritance_specifier" {
                continue;
            }
            for parent in named_kids(child) {
                if !is_type_node(parent.kind()) {
                    continue;
                }
                for parent in self.bounds(parent) {
                    self.out.heritage.push(ParsedHeritage {
                        module: Vec::new(),
                        child: TypeExpr::Named {
                            path: path.to_vec(),
                            args: Vec::new(),
                        },
                        child_index: index,
                        parent,
                        kind,
                        type_params: Vec::new(),
                        assoc_types: Vec::new(),
                    });
                }
            }
        }
    }

    /// struct, class, actor, enum or extension.
    fn type_decl(&mut self, node: Node) {
        let keyword = node
            .child_by_field_name("declaration_kind")
            .map(|n| self.text(n))
            .unwrap_or("class");
        let Some(name_node) = node.child_by_field_name("name") else {
            return self.block(node);
        };
        let mods = self.modifiers(node);
        self.attribute_arguments(&mods);
        let mut generics = self.type_parameters(node);
        self.where_bounds(node, &mut generics);

        let scope = if keyword == "extension" {
            let path = self.type_path(name_node);
            if path.is_empty() {
                return self.block(node);
            }
            self.heritage(node, &path, None, HeritageKind::Implements);
            TypeScope {
                qualified: path.join("."),
                path,
                index: None,
                generics,
                is_protocol: false,
                memberwise: Vec::new(),
                declares_init: false,
            }
        } else {
            let name = self.name_of(name_node);
            let parent = self.container();
            let path = if self.fns.is_empty() {
                let mut path = self
                    .types
                    .last()
                    .map(|t| t.path.clone())
                    .unwrap_or_default();
                path.push(name.clone());
                path
            } else {
                // A type declared in a function is visible there only.
                vec![name.clone()]
            };
            let facts = SymbolFacts {
                owner: self.owner(),
                type_args: generics.iter().map(|(n, _)| named(n)).collect(),
                type_params: self.generics_in_scope(&generics),
                ..SymbolFacts::default()
            };
            let kind = if keyword == "enum" {
                SymbolKind::Enum
            } else {
                SymbolKind::Class
            };
            let index = self.push_symbol(
                node,
                NewSymbol {
                    name: &name,
                    kind,
                    parent,
                    exported: mods.exported,
                    decorators: mods.decorators.clone(),
                    facts,
                },
            );
            let heritage_kind = if keyword == "class" {
                HeritageKind::Extends
            } else {
                HeritageKind::Implements
            };
            self.heritage(node, &path, Some(index), heritage_kind);
            TypeScope {
                qualified: self.out.symbols[index].qualified_name.clone(),
                path,
                index: Some(index),
                generics,
                is_protocol: false,
                memberwise: Vec::new(),
                declares_init: false,
            }
        };
        let scope = self.type_body(node, scope);
        // A struct whose body declares no initializer gets one from the
        // compiler: its labels are the stored properties.
        if let (Some(index), "struct", false) = (scope.index, keyword, scope.declares_init) {
            let facts = &mut self.out.symbols[index].facts;
            facts.labels = scope.memberwise.iter().map(|(l, _)| l.clone()).collect();
            facts.params = scope.memberwise.into_iter().map(|(_, t)| t).collect();
        }
    }

    fn protocol_decl(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return self.block(node);
        };
        let name = self.name_of(name_node);
        let mods = self.modifiers(node);
        self.attribute_arguments(&mods);
        let parent = self.container();
        let mut path = self
            .types
            .last()
            .map(|t| t.path.clone())
            .unwrap_or_default();
        path.push(name.clone());
        let index = self.push_symbol(
            node,
            NewSymbol {
                name: &name,
                kind: SymbolKind::Interface,
                parent,
                exported: mods.exported,
                decorators: mods.decorators.clone(),
                facts: SymbolFacts {
                    owner: self.owner(),
                    ..SymbolFacts::default()
                },
            },
        );
        self.heritage(node, &path, Some(index), HeritageKind::Extends);
        let scope = TypeScope {
            qualified: self.out.symbols[index].qualified_name.clone(),
            path,
            index: Some(index),
            generics: Generics::new(),
            is_protocol: true,
            memberwise: Vec::new(),
            declares_init: false,
        };
        self.type_body(node, scope);
    }

    fn type_body(&mut self, node: Node, scope: TypeScope) -> TypeScope {
        // Members do not see the locals of a function around the type.
        let saved_fns = std::mem::take(&mut self.fns);
        let saved_scopes = std::mem::replace(&mut self.scopes, vec![HashMap::new()]);
        let saved_returns = std::mem::take(&mut self.returns);
        self.types.push(scope);
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        let scope = self.types.pop();
        self.fns = saved_fns;
        self.scopes = saved_scopes;
        self.returns = saved_returns;
        scope.unwrap_or(TypeScope {
            path: Vec::new(),
            qualified: String::new(),
            index: None,
            generics: Generics::new(),
            is_protocol: false,
            memberwise: Vec::new(),
            declares_init: false,
        })
    }

    /// The identifiers of a written type: `Outer.Inner<T>` is `[Outer, Inner]`.
    fn type_path(&self, node: Node) -> Vec<String> {
        match self.ty(node) {
            TypeExpr::Named { path, .. } => path,
            _ => Vec::new(),
        }
    }

    fn typealias(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.name_of(name_node);
        let mods = self.modifiers(node);
        let generics = self.type_parameters(node);
        let target = kids(node)
            .into_iter()
            .skip_while(|(c, _)| c.kind() != "=")
            .find(|(c, _)| is_type_node(c.kind()))
            .map(|(c, _)| self.ty(c));
        let parent = self.container();
        let facts = SymbolFacts {
            owner: self.owner(),
            declared_type: target,
            type_params: self.generics_in_scope(&generics),
            type_args: generics.iter().map(|(n, _)| named(n)).collect(),
            ..SymbolFacts::default()
        };
        self.push_symbol(
            node,
            NewSymbol {
                name: &name,
                kind: SymbolKind::TypeAlias,
                parent,
                exported: mods.exported,
                decorators: mods.decorators,
                facts,
            },
        );
    }

    /// `associatedtype Element: Bound` — a member type of a protocol.
    fn associated_type(&mut self, node: Node) {
        let Some(scope) = self.types.last() else {
            return;
        };
        let mut name = None;
        let mut bounds = Vec::new();
        let mut after_default = false;
        for (child, _) in kids(node) {
            match child.kind() {
                "=" => after_default = true,
                "type_identifier" if name.is_none() => name = Some(self.name_of(child)),
                kind if is_type_node(kind) && !after_default => bounds.extend(self.bounds(child)),
                _ => {}
            }
        }
        let Some(name) = name else { return };
        self.out.fields.push(ParsedField {
            module: Vec::new(),
            owner: scope.path.clone(),
            owner_index: scope.index,
            name,
            ty: TypeExpr::Bound(bounds),
            kind: FieldKind::AssocType,
        });
    }

    fn enum_entry(&mut self, node: Node) {
        let Some(scope) = self.types.last() else {
            return;
        };
        let owner = scope.path.clone();
        let owner_index = scope.index;
        let mut case: Option<String> = None;
        for (child, field) in kids(node) {
            match (child.kind(), field) {
                ("simple_identifier", Some("name")) => {
                    let name = self.name_of(child);
                    self.out.fields.push(ParsedField {
                        module: Vec::new(),
                        owner: owner.clone(),
                        owner_index,
                        name: name.clone(),
                        ty: TypeExpr::Named {
                            path: owner.clone(),
                            args: Vec::new(),
                        },
                        kind: FieldKind::Variant,
                    });
                    case = Some(name);
                }
                ("enum_type_parameters", _) => {
                    if let Some(case) = &case {
                        let mut case_path = owner.clone();
                        case_path.push(case.clone());
                        self.enum_payload(child, case_path);
                    }
                }
                (_, Some("raw_value")) => {
                    self.expr(child, None);
                }
                _ => {}
            }
        }
    }

    /// Payload of an enum case: one field per element, named by its label
    /// or its position.
    fn enum_payload(&mut self, node: Node, case_path: Vec<String>) {
        // Identifiers written before the `:` of one element: `label`, or
        // `_ name`.
        let mut written: Vec<String> = Vec::new();
        let mut index = 0usize;
        let mut after_default = false;
        for (child, _) in kids(node) {
            match child.kind() {
                "," => {
                    after_default = false;
                    written.clear();
                }
                "=" => after_default = true,
                "simple_identifier" | "wildcard_pattern" if !after_default => {
                    written.push(self.name_of(child));
                }
                kind if is_type_node(kind) && !after_default => {
                    let label = written.first().filter(|l| l.as_str() != "_").cloned();
                    written.clear();
                    let name = label.unwrap_or_else(|| index.to_string());
                    self.out.fields.push(ParsedField {
                        module: Vec::new(),
                        owner: case_path.clone(),
                        owner_index: None,
                        name,
                        ty: self.ty(child),
                        kind: FieldKind::Field,
                    });
                    index += 1;
                }
                _ if child.is_named() && after_default => {
                    self.expr(child, None);
                }
                _ => {}
            }
        }
    }

    /// Parameters written directly inside a declaration, with the default
    /// values that follow them.
    fn parameters<'t>(&self, node: Node<'t>, unlabeled: bool) -> Vec<Param<'t>> {
        let mut params: Vec<Param<'t>> = Vec::new();
        for (child, field) in kids(node) {
            match child.kind() {
                "parameter" => params.push(self.parameter(child, unlabeled)),
                _ if field == Some("default_value") => {
                    if let Some(last) = params.last_mut() {
                        last.default = Some(child);
                    }
                }
                _ => {}
            }
        }
        params
    }

    fn parameter<'t>(&self, node: Node<'t>, unlabeled: bool) -> Param<'t> {
        let mut names: Vec<String> = Vec::new();
        let mut ty = TypeExpr::Unknown;
        let mut variadic = false;
        for (child, _) in kids(node) {
            match child.kind() {
                "simple_identifier" => names.push(self.name_of(child)),
                "..." => variadic = true,
                kind if is_type_node(kind) => ty = self.ty(child),
                _ => {}
            }
        }
        let name = names.last().cloned().unwrap_or_default();
        let label = match names.as_slice() {
            [external, _] => external.clone(),
            // A subscript's parameters have no label unless one is written.
            [_] if unlabeled => "_".to_string(),
            [only] => only.clone(),
            _ => "_".to_string(),
        };
        Param {
            label,
            name,
            ty,
            default: None,
            variadic,
        }
    }

    fn labels(params: &[Param]) -> Vec<String> {
        params
            .iter()
            .map(|p| {
                let mark = if p.variadic {
                    "..."
                } else if p.default.is_some() {
                    "="
                } else {
                    ""
                };
                format!("{}{mark}", p.label)
            })
            .collect()
    }

    /// The type after `->`.
    fn return_type(&self, node: Node) -> Option<TypeExpr> {
        kids(node)
            .into_iter()
            .skip_while(|(c, _)| c.kind() != "->")
            .find(|(c, _)| is_type_node(c.kind()))
            .map(|(c, _)| self.ty(c))
    }

    fn enter_callable(
        &mut self,
        index: usize,
        is_static: bool,
        returns: Option<TypeExpr>,
        generics: Generics,
        params: &[Param],
    ) {
        self.fns.push(FnScope {
            index,
            is_static,
            generics,
        });
        self.returns.push(returns);
        let mut scope = HashMap::new();
        for param in params {
            let ty = if param.variadic {
                generic("Array", vec![param.ty.clone()])
            } else {
                param.ty.clone()
            };
            scope.insert(param.name.clone(), ty);
        }
        self.scopes.push(scope);
        // A default value is evaluated by the function it belongs to.
        for param in params {
            if let Some(default) = param.default {
                self.expr(default, Some(&param.ty));
            }
        }
    }

    fn exit_callable(&mut self) {
        self.returns.pop();
        self.scopes.pop();
        self.fns.pop();
    }

    /// A body whose single expression is the value returned.
    fn body(&mut self, body: Node, returns: Option<&TypeExpr>) {
        for child in named_kids(body) {
            if child.kind() == "statements" {
                self.statements_value(child, returns);
            } else {
                self.statement(child);
            }
        }
    }

    fn statements_value(&mut self, statements: Node, expected: Option<&TypeExpr>) -> TypeExpr {
        let children = named_kids(statements);
        if let [only] = children.as_slice() {
            return self.expr(*only, expected);
        }
        for child in children {
            self.statement(child);
        }
        TypeExpr::Unknown
    }

    fn function(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.name_of(name_node);
        let mods = self.modifiers(node);
        let in_type = self.in_type();
        let is_static = if in_type {
            mods.is_static
        } else {
            self.fns.last().is_some_and(|f| f.is_static)
        };
        let mut generics = self.type_parameters(node);
        self.where_bounds(node, &mut generics);
        let params = self.parameters(node, false);
        let returns = self.return_type(node);
        let facts = SymbolFacts {
            owner: self.owner(),
            declared_type: returns.clone(),
            type_params: self.generics_in_scope(&generics),
            has_receiver: in_type && !mods.is_static,
            params: params.iter().map(|p| p.ty.clone()).collect(),
            labels: Self::labels(&params),
            ..SymbolFacts::default()
        };
        let parent = self.container();
        self.attribute_arguments(&mods);
        let index = self.push_symbol(
            node,
            NewSymbol {
                name: &name,
                kind: if in_type {
                    SymbolKind::Method
                } else {
                    SymbolKind::Function
                },
                parent,
                exported: mods.exported,
                decorators: mods.decorators.clone(),
                facts,
            },
        );
        self.enter_callable(index, is_static, returns.clone(), generics, &params);
        if let Some(body) = node.child_by_field_name("body") {
            self.body(body, returns.as_ref());
        }
        self.exit_callable();
    }

    fn initializer(&mut self, node: Node) {
        let mods = self.modifiers(node);
        let mut generics = self.type_parameters(node);
        self.where_bounds(node, &mut generics);
        let params = self.parameters(node, false);
        let facts = SymbolFacts {
            owner: self.owner(),
            declared_type: Some(named("Self")),
            type_params: self.generics_in_scope(&generics),
            has_receiver: false,
            params: params.iter().map(|p| p.ty.clone()).collect(),
            labels: Self::labels(&params),
            ..SymbolFacts::default()
        };
        let parent = self.container();
        self.attribute_arguments(&mods);
        if self.in_type() {
            if let Some(scope) = self.types.last_mut() {
                scope.declares_init = true;
            }
        }
        let index = self.push_symbol(
            node,
            NewSymbol {
                name: "init",
                kind: SymbolKind::Method,
                parent,
                exported: mods.exported,
                decorators: mods.decorators.clone(),
                facts,
            },
        );
        self.enter_callable(index, false, None, generics, &params);
        if let Some(body) = node.child_by_field_name("body") {
            self.body(body, None);
        }
        self.exit_callable();
    }

    fn deinitializer(&mut self, node: Node) {
        let facts = SymbolFacts {
            owner: self.owner(),
            has_receiver: true,
            ..SymbolFacts::default()
        };
        let parent = self.container();
        let index = self.push_symbol(
            node,
            NewSymbol {
                name: "deinit",
                kind: SymbolKind::Method,
                parent,
                exported: false,
                decorators: Vec::new(),
                facts,
            },
        );
        self.enter_callable(index, false, None, Generics::new(), &[]);
        if let Some(body) = node.child_by_field_name("body") {
            self.body(body, None);
        }
        self.exit_callable();
    }

    fn subscript(&mut self, node: Node) {
        let mods = self.modifiers(node);
        let params = self.parameters(node, true);
        let returns = self.return_type(node);
        let in_protocol = self.types.last().is_some_and(|t| t.is_protocol);
        let computed = named_kids(node)
            .into_iter()
            .find(|c| c.kind() == "computed_property");
        let (Some(computed), false) = (computed, in_protocol) else {
            // A requirement: no accessor is written.
            return;
        };
        let in_type = self.in_type();
        let facts = SymbolFacts {
            owner: self.owner(),
            declared_type: returns.clone(),
            type_params: self.generics_in_scope(&Generics::new()),
            has_receiver: in_type && !mods.is_static,
            params: params.iter().map(|p| p.ty.clone()).collect(),
            labels: Self::labels(&params),
            ..SymbolFacts::default()
        };
        let parent = self.container();
        let mut decorators = mods.decorators.clone();
        decorators.push("property".to_string());
        let index = self.push_symbol(
            node,
            NewSymbol {
                name: "subscript",
                kind: SymbolKind::Method,
                parent,
                exported: mods.exported,
                decorators,
                facts,
            },
        );
        self.accessors(computed, index, mods.is_static, returns, &params);
    }

    /// The accessors of a computed property or subscript. The getter is the
    /// property's own symbol; `set` and `_modify` are symbols inside it.
    fn accessors(
        &mut self,
        computed: Node,
        getter: usize,
        is_static: bool,
        returns: Option<TypeExpr>,
        params: &[Param],
    ) {
        for child in named_kids(computed) {
            match child.kind() {
                "statements" => {
                    self.enter_callable(
                        getter,
                        is_static,
                        returns.clone(),
                        Generics::new(),
                        params,
                    );
                    self.statements_value(child, returns.as_ref());
                    self.exit_callable();
                }
                "computed_getter" => {
                    self.enter_callable(
                        getter,
                        is_static,
                        returns.clone(),
                        Generics::new(),
                        params,
                    );
                    for inner in named_kids(child) {
                        if inner.kind() == "statements" {
                            self.statements_value(inner, returns.as_ref());
                        }
                    }
                    self.exit_callable();
                }
                "computed_setter" | "computed_modify" => {
                    let keyword = if child.kind() == "computed_setter" {
                        "set"
                    } else {
                        "_modify"
                    };
                    let parent = (
                        Some(getter),
                        Some(self.out.symbols[getter].qualified_name.clone()),
                    );
                    let index = self.accessor_symbol(child, keyword, parent, getter);
                    self.enter_callable(index, is_static, None, Generics::new(), params);
                    // `set(value)` names the new value; otherwise `newValue`.
                    let value_name = named_kids(child)
                        .into_iter()
                        .find(|c| c.kind() == "simple_identifier")
                        .map(|c| self.name_of(c))
                        .unwrap_or_else(|| "newValue".to_string());
                    self.bind(value_name, returns.clone().unwrap_or(TypeExpr::Unknown));
                    for inner in named_kids(child) {
                        if inner.kind() == "statements" {
                            self.block(inner);
                        }
                    }
                    self.exit_callable();
                }
                _ => {}
            }
        }
    }

    /// A `set`, `willSet` or `didSet` block: a definition named by its
    /// keyword. `like` is the symbol whose kind and owner it shares.
    fn accessor_symbol(
        &mut self,
        node: Node,
        keyword: &str,
        parent: (Option<usize>, Option<String>),
        like: usize,
    ) -> usize {
        let facts = SymbolFacts {
            owner: self.out.symbols[like].facts.owner.clone(),
            has_receiver: self.out.symbols[like].facts.has_receiver,
            ..SymbolFacts::default()
        };
        let kind = self.out.symbols[like].kind;
        self.push_symbol(
            node,
            NewSymbol {
                name: keyword,
                kind,
                parent,
                exported: false,
                decorators: vec!["accessor".to_string()],
                facts,
            },
        )
    }

    /// `let`/`var`: a property of a type, a global, or a local.
    fn property(&mut self, node: Node) {
        let mods = self.modifiers(node);
        self.attribute_arguments(&mods);
        let children = kids(node);
        let is_binding_name = |(child, field): &(Node, Option<&str>)| {
            child.kind() == "pattern" && *field == Some("name")
        };
        let mut i = 0;
        while i < children.len() {
            if !is_binding_name(&children[i]) {
                i += 1;
                continue;
            }
            let pattern = children[i].0;
            let mut annotation = None;
            let mut value = None;
            let mut computed = None;
            let mut observers = None;
            let mut j = i + 1;
            while j < children.len() && !is_binding_name(&children[j]) {
                let (child, field) = children[j];
                match child.kind() {
                    "type_annotation" => annotation = Some(child),
                    "computed_property" => computed = Some(child),
                    "willset_didset_block" => observers = Some(child),
                    _ if field == Some("value") => value = Some(child),
                    _ => {}
                }
                j += 1;
            }
            self.binding(node, &mods, pattern, annotation, value, computed, observers);
            i = j;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn binding(
        &mut self,
        decl: Node,
        mods: &Mods,
        pattern: Node,
        annotation: Option<Node>,
        value: Option<Node>,
        computed: Option<Node>,
        observers: Option<Node>,
    ) {
        let declared = annotation.map(|a| self.annotation(a));
        // The initializer's calls belong to the enclosing function, or to
        // the type when there is none.
        let inferred = value.map(|v| self.expr(v, declared.as_ref()));
        let known = declared
            .clone()
            .or_else(|| inferred.clone().filter(|t| !t.is_unknown()));
        let ty = known.clone().unwrap_or(TypeExpr::Unknown);
        let mut names: Vec<(String, TypeExpr)> = Vec::new();
        self.pattern_bindings(pattern, &ty, &mut names);

        // A stored instance property is a parameter of the memberwise
        // initializer, unless it is a constant that already has its value.
        let constant = kids(decl)
            .iter()
            .any(|(c, _)| c.kind() == "value_binding_pattern" && self.text(*c).starts_with("let"));
        let stored = computed.is_none()
            && !mods.is_static
            && !mods.decorators.iter().any(|d| d == "lazy")
            && !(constant && value.is_some());
        if stored && self.in_type() {
            let optional = matches!(
                &declared,
                Some(TypeExpr::Named { path, .. }) if path.len() == 1 && path[0] == "Optional"
            );
            let defaulted =
                value.is_some() || !mods.attributes.is_empty() || (optional && !constant);
            if let Some(scope) = self.types.last_mut() {
                for (name, ty) in &names {
                    let mark = if defaulted { "=" } else { "" };
                    scope.memberwise.push((format!("{name}{mark}"), ty.clone()));
                }
            }
        }

        if !self.fns.is_empty() {
            for (name, ty) in names.clone() {
                self.bind(name, ty);
            }
        } else {
            let (owner, owner_index) = match self.types.last() {
                Some(scope) => (scope.path.clone(), scope.index),
                None => (Vec::new(), None),
            };
            for (name, ty) in &names {
                self.out.fields.push(ParsedField {
                    module: Vec::new(),
                    owner: owner.clone(),
                    owner_index,
                    name: name.clone(),
                    ty: capped(ty.clone()),
                    kind: if declared.is_some() {
                        FieldKind::Field
                    } else {
                        FieldKind::Inferred
                    },
                });
            }
        }

        let [(name, _)] = names.as_slice() else {
            return;
        };
        let in_protocol = self.fns.is_empty() && self.types.last().is_some_and(|t| t.is_protocol);
        if in_protocol {
            return;
        }
        let in_type = self.in_type();
        let is_static = if in_type {
            mods.is_static
        } else {
            self.fns.last().is_some_and(|f| f.is_static)
        };
        let kind = if in_type {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        };
        if let Some(computed) = computed {
            let facts = SymbolFacts {
                owner: self.owner(),
                declared_type: declared.clone(),
                type_params: self.generics_in_scope(&Generics::new()),
                has_receiver: in_type && !mods.is_static,
                ..SymbolFacts::default()
            };
            let parent = self.container();
            let mut decorators = mods.decorators.clone();
            decorators.push("property".to_string());
            let getter = self.push_symbol(
                decl,
                NewSymbol {
                    name,
                    kind,
                    parent,
                    exported: mods.exported,
                    decorators,
                    facts,
                },
            );
            self.accessors(computed, getter, is_static, declared.clone(), &[]);
        }
        if let Some(observers) = observers {
            let (parent_index, parent_name) = self.container();
            let property = match &parent_name {
                Some(parent) => format!("{parent}.{name}"),
                None => name.clone(),
            };
            for clause in named_kids(observers) {
                let (keyword, implicit) = match clause.kind() {
                    "willset_clause" => ("willSet", "newValue"),
                    "didset_clause" => ("didSet", "oldValue"),
                    _ => continue,
                };
                let facts = SymbolFacts {
                    owner: self.owner(),
                    has_receiver: in_type && !mods.is_static,
                    ..SymbolFacts::default()
                };
                let index = self.push_symbol(
                    clause,
                    NewSymbol {
                        name: keyword,
                        kind,
                        parent: (parent_index, Some(property.clone())),
                        exported: false,
                        decorators: vec!["accessor".to_string()],
                        facts,
                    },
                );
                self.enter_callable(index, is_static, None, Generics::new(), &[]);
                self.bind(implicit.to_string(), ty.clone());
                for inner in named_kids(clause) {
                    if inner.kind() == "statements" {
                        self.block(inner);
                    }
                }
                self.exit_callable();
            }
        }
    }

    /// The type a `: Type` annotation names. `T!` holds an optional.
    fn annotation(&self, node: Node) -> TypeExpr {
        let mut ty = TypeExpr::Unknown;
        let mut unwrapped = false;
        for (child, _) in kids(node) {
            match child.kind() {
                "!" => unwrapped = true,
                kind if is_type_node(kind) => ty = self.ty(child),
                _ => {}
            }
        }
        if unwrapped {
            generic("Optional", vec![ty])
        } else {
            ty
        }
    }

    /// Names a `let` pattern binds, with the part of `ty` each one gets:
    /// `let (a, b) = pair` binds the elements.
    fn pattern_bindings(&self, pattern: Node, ty: &TypeExpr, out: &mut Vec<(String, TypeExpr)>) {
        let children = named_kids(pattern);
        let nested: Vec<Node> = children
            .iter()
            .copied()
            .filter(|c| c.kind() == "pattern")
            .collect();
        if nested.is_empty() {
            if let Some(identifier) = children.iter().find(|c| c.kind() == "simple_identifier") {
                out.push((self.name_of(*identifier), ty.clone()));
            }
            return;
        }
        if let [only] = nested.as_slice() {
            // `let x`, written as a pattern inside a pattern.
            let wraps = children
                .iter()
                .all(|c| matches!(c.kind(), "pattern" | "value_binding_pattern"));
            if wraps && !self.text(pattern).trim_start().starts_with('(') {
                return self.pattern_bindings(*only, ty, out);
            }
        }
        for (index, sub) in nested.into_iter().enumerate() {
            let element = match ty {
                TypeExpr::Unknown => TypeExpr::Unknown,
                _ => TypeExpr::TupleElem {
                    base: Box::new(ty.clone()),
                    index,
                },
            };
            self.pattern_bindings(sub, &element, out);
        }
    }

    // ------------------------------------------------------------------
    // Types as written
    // ------------------------------------------------------------------

    fn ty(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "type_identifier" => named(&self.name_of(node)),
            "user_type" => {
                let mut path: Vec<String> = Vec::new();
                let mut args: Vec<TypeExpr> = Vec::new();
                for child in named_kids(node) {
                    match child.kind() {
                        "type_identifier" => {
                            path.push(self.name_of(child));
                            args.clear();
                        }
                        "type_arguments" => {
                            args = named_kids(child)
                                .into_iter()
                                .filter(|c| is_type_node(c.kind()))
                                .map(|c| self.ty(c))
                                .collect();
                        }
                        _ => {}
                    }
                }
                // `P.Type`, `P.Protocol`: the type itself.
                if path.len() > 1
                    && matches!(path.last().map(String::as_str), Some("Type" | "Protocol"))
                {
                    path.pop();
                    return meta(TypeExpr::Named {
                        path,
                        args: Vec::new(),
                    });
                }
                TypeExpr::Named { path, args }
            }
            "optional_type" => {
                let wrapped = named_kids(node)
                    .into_iter()
                    .find(|c| is_type_node(c.kind()))
                    .map(|c| self.ty(c))
                    .unwrap_or(TypeExpr::Unknown);
                generic("Optional", vec![wrapped])
            }
            "array_type" => {
                let element = named_kids(node)
                    .into_iter()
                    .find(|c| is_type_node(c.kind()))
                    .map(|c| self.ty(c))
                    .unwrap_or(TypeExpr::Unknown);
                generic("Array", vec![element])
            }
            "dictionary_type" => {
                let parts: Vec<TypeExpr> = named_kids(node)
                    .into_iter()
                    .filter(|c| is_type_node(c.kind()))
                    .map(|c| self.ty(c))
                    .collect();
                generic("Dictionary", parts)
            }
            "tuple_type" => {
                let mut items = self.tuple_items(node);
                if items.len() == 1 {
                    // Parentheses around one type.
                    items.remove(0)
                } else {
                    TypeExpr::Tuple(items)
                }
            }
            "function_type" => {
                let mut params = Vec::new();
                let mut returns = TypeExpr::Unknown;
                let mut after_arrow = false;
                for (child, _) in kids(node) {
                    match child.kind() {
                        "->" => after_arrow = true,
                        "tuple_type" if !after_arrow => params = self.tuple_items(child),
                        kind if is_type_node(kind) => {
                            if after_arrow {
                                returns = self.ty(child);
                            } else {
                                params = vec![self.ty(child)];
                            }
                        }
                        _ => {}
                    }
                }
                let mut args = vec![returns];
                args.extend(params);
                generic("#fn", args)
            }
            "opaque_type" | "existential_type" => named_kids(node)
                .into_iter()
                .find(|c| is_type_node(c.kind()))
                .map(|c| self.ty(c))
                .unwrap_or(TypeExpr::Unknown),
            "metatype" => {
                let inner = named_kids(node)
                    .into_iter()
                    .find(|c| is_type_node(c.kind()))
                    .map(|c| self.ty(c))
                    .unwrap_or(TypeExpr::Unknown);
                meta(inner)
            }
            "protocol_composition_type" => TypeExpr::Bound(
                named_kids(node)
                    .into_iter()
                    .filter(|c| is_type_node(c.kind()))
                    .map(|c| self.ty(c))
                    .collect(),
            ),
            _ => TypeExpr::Unknown,
        }
    }

    fn tuple_items(&self, node: Node) -> Vec<TypeExpr> {
        named_kids(node)
            .into_iter()
            .filter(|c| c.kind() == "tuple_type_item")
            .map(|item| {
                named_kids(item)
                    .into_iter()
                    .rev()
                    .find(|c| is_type_node(c.kind()))
                    .map(|c| self.ty(c))
                    .unwrap_or(TypeExpr::Unknown)
            })
            .collect()
    }

    /// An expression that names a type: `Int`, `Outer.Inner`, `[Item]`.
    fn type_in_expr(&self, node: Node) -> Option<TypeExpr> {
        match node.kind() {
            "simple_identifier" => Some(named(&self.name_of(node))),
            "navigation_expression" => {
                let mut path = Vec::new();
                let mut current = node;
                loop {
                    let suffix = named_kids(current)
                        .into_iter()
                        .find(|c| c.kind() == "navigation_suffix")?;
                    let member = named_kids(suffix).into_iter().next()?;
                    if member.kind() != "simple_identifier" {
                        return None;
                    }
                    path.push(self.name_of(member));
                    let target = named_kids(current).into_iter().next()?;
                    match target.kind() {
                        "simple_identifier" => {
                            path.push(self.name_of(target));
                            break;
                        }
                        "navigation_expression" => current = target,
                        _ => return None,
                    }
                }
                path.reverse();
                Some(TypeExpr::Named {
                    path,
                    args: Vec::new(),
                })
            }
            "array_literal" => {
                let elements = named_kids(node);
                let [element] = elements.as_slice() else {
                    return None;
                };
                Some(generic("Array", vec![self.type_in_expr(*element)?]))
            }
            "dictionary_literal" => {
                let parts = named_kids(node);
                let [key, value] = parts.as_slice() else {
                    return None;
                };
                Some(generic(
                    "Dictionary",
                    vec![self.type_in_expr(*key)?, self.type_in_expr(*value)?],
                ))
            }
            kind if is_type_node(kind) => Some(self.ty(node)),
            _ => None,
        }
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    /// Walk an expression, record the calls in it, and describe its value.
    /// `expected` is the type the context states for it, if any.
    fn expr(&mut self, node: Node, expected: Option<&TypeExpr>) -> TypeExpr {
        match node.kind() {
            "comment" | "multiline_comment" | "directive" | "diagnostic" => TypeExpr::Unknown,
            "simple_identifier" => self.identifier(node),
            "self_expression" => self.self_type(),
            "super_expression" => named("#super"),
            "navigation_expression" => self.navigation(node),
            "call_expression" => capped(self.call(node, expected)),
            "constructor_expression" => capped(self.constructor(node)),
            "prefix_expression" => self.prefix(node, expected),
            "postfix_expression" => {
                let target = node
                    .child_by_field_name("target")
                    .map(|t| {
                        let t = self.postfix_base(t);
                        self.expr(t, None)
                    })
                    .unwrap_or(TypeExpr::Unknown);
                let unwraps = kids(node).iter().any(|(c, _)| c.kind() == "bang");
                if unwraps && !target.is_unknown() {
                    TypeExpr::Deref(Box::new(target))
                } else {
                    target
                }
            }
            "try_expression" | "await_expression" => {
                let mut ty = TypeExpr::Unknown;
                for child in named_kids(node) {
                    if child.kind() != "try_operator" {
                        ty = self.expr(child, expected);
                    }
                }
                ty
            }
            "as_expression" => {
                let mut ty = TypeExpr::Unknown;
                let mut conditional = false;
                for child in named_kids(node) {
                    match child.kind() {
                        "as_operator" => conditional = self.text(child) == "as?",
                        kind if is_type_node(kind) => ty = self.ty(child),
                        _ => {
                            self.expr(child, None);
                        }
                    }
                }
                if conditional {
                    generic("Optional", vec![ty])
                } else {
                    ty
                }
            }
            "check_expression" => {
                for child in named_kids(node) {
                    if !is_type_node(child.kind()) {
                        self.expr(child, None);
                    }
                }
                named("Bool")
            }
            "ternary_expression" => {
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.expr(condition, None);
                }
                let mut branches = Vec::new();
                for field in ["if_true", "if_false"] {
                    if let Some(branch) = node.child_by_field_name(field) {
                        branches.push(self.expr(branch, expected));
                    }
                }
                one_of(branches)
            }
            "nil_coalescing_expression" => {
                let value = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v, expected))
                    .unwrap_or(TypeExpr::Unknown);
                let unwrapped = match value {
                    TypeExpr::Unknown => TypeExpr::Unknown,
                    other => TypeExpr::Deref(Box::new(other)),
                };
                let context = expected
                    .cloned()
                    .or_else(|| (!unwrapped.is_unknown()).then(|| unwrapped.clone()));
                let fallback = node
                    .child_by_field_name("if_nil")
                    .map(|v| self.expr(v, context.as_ref()))
                    .unwrap_or(TypeExpr::Unknown);
                one_of(vec![unwrapped, fallback])
            }
            "line_string_literal" | "multi_line_string_literal" | "raw_string_literal" => {
                self.walk_children(node);
                named("String")
            }
            "integer_literal" | "hex_literal" | "oct_literal" | "bin_literal" => named("Int"),
            "real_literal" => named("Double"),
            "boolean_literal" => named("Bool"),
            "array_literal" => {
                let element_context = match expected {
                    Some(TypeExpr::Named { path, args })
                        if path.len() == 1 && path[0] == "Array" && args.len() == 1 =>
                    {
                        Some(args[0].clone())
                    }
                    _ => None,
                };
                let mut element = element_context.clone().unwrap_or(TypeExpr::Unknown);
                for child in named_kids(node) {
                    let ty = self.expr(child, element_context.as_ref());
                    if element.is_unknown() {
                        element = ty;
                    }
                }
                generic("Array", vec![element])
            }
            "dictionary_literal" => {
                let value_context = match expected {
                    Some(TypeExpr::Named { path, args })
                        if path.len() == 1 && path[0] == "Dictionary" && args.len() == 2 =>
                    {
                        Some(args.clone())
                    }
                    _ => None,
                };
                let mut key = TypeExpr::Unknown;
                let mut value = TypeExpr::Unknown;
                for (child, field) in kids(node) {
                    if !child.is_named() {
                        continue;
                    }
                    match field {
                        Some("key") => {
                            let ty = self.expr(child, value_context.as_ref().map(|a| &a[0]));
                            if key.is_unknown() {
                                key = ty;
                            }
                        }
                        Some("value") => {
                            let ty = self.expr(child, value_context.as_ref().map(|a| &a[1]));
                            if value.is_unknown() {
                                value = ty;
                            }
                        }
                        _ => {}
                    }
                }
                match value_context {
                    Some(args) => generic("Dictionary", args),
                    None => generic("Dictionary", vec![key, value]),
                }
            }
            "tuple_expression" => {
                let mut values = Vec::new();
                let mut labelled = false;
                for (child, field) in kids(node) {
                    match field {
                        Some("name") => labelled = true,
                        Some("value") => values.push(child),
                        _ => {}
                    }
                }
                if let ([only], false) = (values.as_slice(), labelled) {
                    return self.expr(*only, expected);
                }
                // Each element takes its type from a tuple type expected.
                let elements: &[TypeExpr] = match expected {
                    Some(TypeExpr::Tuple(items)) => items,
                    Some(TypeExpr::Named { path, args })
                        if path.len() == 1 && path[0] == "Optional" =>
                    {
                        match args.first() {
                            Some(TypeExpr::Tuple(items)) => items,
                            _ => &[],
                        }
                    }
                    _ => &[],
                };
                TypeExpr::Tuple(
                    values
                        .into_iter()
                        .enumerate()
                        .map(|(i, v)| self.expr(v, elements.get(i)))
                        .collect(),
                )
            }
            "lambda_literal" => {
                self.closure(node, expected);
                TypeExpr::Unknown
            }
            "value_parameter_pack" => self.each_call(node, None),
            "assignment" => {
                let target = node
                    .child_by_field_name("target")
                    .map(|t| self.expr(t, None))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(result) = node.child_by_field_name("result") {
                    let context = (!target.is_unknown()).then_some(&target);
                    self.expr(result, context);
                }
                TypeExpr::Unknown
            }
            "directly_assignable_expression" => {
                let mut ty = TypeExpr::Unknown;
                for child in named_kids(node) {
                    ty = self.expr(child, None);
                }
                ty
            }
            "equality_expression" | "comparison_expression" => {
                // `x == .member`: the other side says whose member.
                let lhs = node.child_by_field_name("lhs");
                let rhs = node.child_by_field_name("rhs");
                let left = lhs.map(|l| self.expr(l, None)).unwrap_or(TypeExpr::Unknown);
                if let Some(rhs) = rhs {
                    let context = (!left.is_unknown()).then_some(&left);
                    self.expr(rhs, context);
                }
                named("Bool")
            }
            "conjunction_expression" | "disjunction_expression" => {
                self.walk_children(node);
                named("Bool")
            }
            "additive_expression" | "multiplicative_expression" => {
                let left = node
                    .child_by_field_name("lhs")
                    .map(|l| self.expr(l, expected))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(rhs) = node.child_by_field_name("rhs") {
                    self.expr(rhs, expected);
                }
                left
            }
            "if_statement" | "guard_statement" | "while_statement" => {
                self.conditional(node);
                TypeExpr::Unknown
            }
            "for_statement" => {
                self.for_loop(node);
                TypeExpr::Unknown
            }
            "switch_statement" => {
                self.switch(node);
                TypeExpr::Unknown
            }
            "do_statement" => {
                self.do_statement(node);
                TypeExpr::Unknown
            }
            "repeat_while_statement" => {
                for child in named_kids(node) {
                    if child.kind() == "statements" {
                        self.scoped_block(child);
                    } else {
                        self.expr(child, None);
                    }
                }
                TypeExpr::Unknown
            }
            "control_transfer_statement" => {
                let returns = kids(node)
                    .first()
                    .is_some_and(|(c, _)| c.kind() == "return");
                // `return` gives the value of the innermost function or
                // closure; `throw` throws any error.
                let context = if returns {
                    self.returns.last().cloned().flatten()
                } else {
                    None
                };
                for child in named_kids(node) {
                    if child.kind() != "throw_keyword" {
                        self.expr(child, context.as_ref());
                    }
                }
                TypeExpr::Unknown
            }
            "statements" => {
                self.scoped_block(node);
                TypeExpr::Unknown
            }
            "import_declaration"
            | "class_declaration"
            | "protocol_declaration"
            | "function_declaration"
            | "protocol_function_declaration"
            | "init_declaration"
            | "deinit_declaration"
            | "subscript_declaration"
            | "property_declaration"
            | "protocol_property_declaration"
            | "typealias_declaration"
            | "associatedtype_declaration"
            | "enum_entry"
            | "operator_declaration"
            | "precedence_group_declaration"
            | "macro_declaration" => {
                self.statement(node);
                TypeExpr::Unknown
            }
            kind if is_type_node(kind) => TypeExpr::Unknown,
            _ => {
                self.walk_children(node);
                TypeExpr::Unknown
            }
        }
    }

    fn walk_children(&mut self, node: Node) {
        for child in named_kids(node) {
            self.expr(child, None);
        }
    }

    fn identifier(&mut self, node: Node) -> TypeExpr {
        let name = self.name_of(node);
        if let Some(ty) = self.lookup(&name) {
            return ty.clone();
        }
        match name.as_str() {
            "_" | "nil" => TypeExpr::Unknown,
            _ => TypeExpr::Item { path: vec![name] },
        }
    }

    /// `self`: an instance, or the type itself in a static member.
    fn self_type(&self) -> TypeExpr {
        if self.fns.last().is_some_and(|f| f.is_static) {
            TypeExpr::Item {
                path: vec!["Self".to_string()],
            }
        } else {
            named("Self")
        }
    }

    /// The operand a postfix belongs to. The grammar gives the postfix of
    /// `a + b.c()` and `!b.c()` to the whole of `a + b` and `!b`; in Swift
    /// it belongs to `b`. Parentheses, when someone means the other
    /// reading, are a node of their own, so an arithmetic or prefix
    /// expression directly under a postfix is always this. Walks the
    /// operands that come before and returns the one the postfix applies to.
    fn postfix_base<'t>(&mut self, node: Node<'t>) -> Node<'t> {
        let mut current = node;
        loop {
            let next = match current.kind() {
                "additive_expression" | "multiplicative_expression" => {
                    if let Some(lhs) = current.child_by_field_name("lhs") {
                        self.expr(lhs, None);
                    }
                    current.child_by_field_name("rhs")
                }
                "prefix_expression" if !self.is_implicit_member(current) => {
                    current.child_by_field_name("target")
                }
                "try_expression" | "await_expression" => named_kids(current)
                    .into_iter()
                    .rev()
                    .find(|c| c.kind() != "try_operator"),
                // `repeat f(each x)`: the grammar ends `repeat` at `f`.
                "value_pack_expansion" => named_kids(current).into_iter().next(),
                _ => None,
            };
            match next {
                Some(next) => current = next,
                None => return current,
            }
        }
    }

    /// What is written before the dot, the text of it, and the member name.
    fn navigation_parts<'t>(&mut self, node: Node<'t>) -> Option<(TypeExpr, String, Node<'t>)> {
        let mut target = None;
        let mut optional = false;
        let mut suffix = None;
        for (child, _) in kids(node) {
            match child.kind() {
                "navigation_suffix" => suffix = Some(child),
                "?" => optional = true,
                _ if child.is_named() && target.is_none() => target = Some(child),
                _ => {}
            }
        }
        let target = self.postfix_base(target?);
        let member = named_kids(suffix?).into_iter().next()?;
        let mut base = if is_type_node(target.kind()) {
            meta(self.ty(target))
        } else {
            self.expr(target, None)
        };
        if optional && !base.is_unknown() {
            base = TypeExpr::Deref(Box::new(base));
        }
        Some((base, self.text(target).to_string(), member))
    }

    fn navigation(&mut self, node: Node) -> TypeExpr {
        let Some((base, _, member)) = self.navigation_parts(node) else {
            self.walk_children(node);
            return TypeExpr::Unknown;
        };
        if base.is_unknown() {
            return TypeExpr::Unknown;
        }
        if member.kind() == "integer_literal" {
            return match self.text(member).parse() {
                Ok(index) => TypeExpr::TupleElem {
                    base: Box::new(base),
                    index,
                },
                Err(_) => TypeExpr::Unknown,
            };
        }
        let name = self.name_of(member);
        if name == "self" {
            return base;
        }
        capped(TypeExpr::Field {
            base: Box::new(base),
            name,
        })
    }

    fn prefix(&mut self, node: Node, expected: Option<&TypeExpr>) -> TypeExpr {
        let operation = kids(node)
            .into_iter()
            .find(|(c, f)| *f == Some("operation") || !c.is_named())
            .map(|(c, _)| c.kind())
            .unwrap_or_default();
        let target = node.child_by_field_name("target");
        match operation {
            // `.member`: a static member of the type the context states.
            "." => match (target, expected) {
                (Some(target), Some(expected)) => TypeExpr::Field {
                    base: Box::new(meta(expected.clone())),
                    name: self.name_of(target),
                },
                _ => TypeExpr::Unknown,
            },
            "&" | "-" | "+" => target
                .map(|t| self.expr(t, expected))
                .unwrap_or(TypeExpr::Unknown),
            _ => {
                if let Some(target) = target {
                    self.expr(target, None);
                }
                TypeExpr::Unknown
            }
        }
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn arguments<'t>(&self, suffix: Node<'t>) -> Args<'t> {
        let mut args = Args {
            brackets: false,
            labels: Vec::new(),
            values: Vec::new(),
            closures: Vec::new(),
        };
        let mut closure_label: Option<String> = None;
        for (child, field) in kids(suffix) {
            match child.kind() {
                "value_arguments" => {
                    for (inner, _) in kids(child) {
                        match inner.kind() {
                            "[" => args.brackets = true,
                            "value_argument" => self.argument(inner, &mut args),
                            _ => {}
                        }
                    }
                }
                "simple_identifier" if field == Some("name") => {
                    closure_label = Some(self.name_of(child));
                }
                "lambda_literal" => {
                    let label = match closure_label.take() {
                        Some(label) if !args.closures.is_empty() => label,
                        _ => "{}".to_string(),
                    };
                    args.labels.push(label);
                    args.closures.push(child);
                }
                _ => {}
            }
        }
        args
    }

    fn argument<'t>(&self, node: Node<'t>, args: &mut Args<'t>) {
        let mut label: Option<String> = None;
        let mut references: Vec<String> = Vec::new();
        let mut value = None;
        for (child, field) in kids(node) {
            match (child.kind(), field) {
                ("value_argument_label", Some("reference_specifier")) => {
                    references.push(self.name_of(child));
                }
                ("value_argument_label", _) => label = Some(self.name_of(child)),
                (_, Some("value")) => value = Some(child),
                _ => {}
            }
        }
        match value {
            Some(value) => {
                args.labels.push(label.unwrap_or_else(|| "_".to_string()));
                args.values.push(Some(value));
            }
            // `f(a:b:)` names a function by its labels.
            None => {
                for reference in references {
                    args.labels.push(reference);
                    args.values.push(None);
                }
            }
        }
    }

    /// Walk the arguments. `call` describes the call they belong to, so an
    /// implicit member or a closure can take its type from the parameter.
    fn walk_arguments(&mut self, args: &Args, call: Option<&TypeExpr>) -> Vec<TypeExpr> {
        let call = call.filter(|c| !c.is_unknown() && c.depth() + 2 <= MAX_TYPE_DEPTH);
        let mut values = Vec::new();
        for (index, value) in args.values.iter().enumerate() {
            let Some(value) = value else {
                values.push(TypeExpr::Unknown);
                continue;
            };
            let context = call.map(|c| arg_type(c, &args.labels[index], index));
            let ty = self.expr(*value, context.as_ref());
            // A literal takes the type of the parameter it is passed to.
            values.push(if let Some(kind) = self.literal_kind(*value) {
                TypeExpr::Named {
                    path: vec!["#literal".to_string(), kind.to_string()],
                    args: Vec::new(),
                }
            } else if self.literal_like(*value) || mentions_argument(&ty) {
                TypeExpr::Unknown
            } else {
                ty
            });
        }
        let first_closure = args.values.len();
        for (offset, closure) in args.closures.iter().enumerate() {
            let index = first_closure + offset;
            let context = call.map(|c| arg_type(c, &args.labels[index], index));
            self.closure(*closure, context.as_ref());
        }
        values
    }

    fn record(
        &mut self,
        name_node: Node,
        name: &str,
        form: CallForm,
        receiver: Option<&str>,
        receiver_type: Option<TypeExpr>,
        args: &Args,
    ) -> usize {
        let position = name_node.start_position();
        let caller_index = self
            .fns
            .last()
            .map(|f| f.index)
            .or_else(|| self.types.last().and_then(|t| t.index));
        let caller_name = caller_index
            .map(|i| self.out.symbols[i].qualified_name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        self.out.calls.push(ParsedCall {
            caller_name,
            callee_name: name.to_string(),
            line: position.row as u32 + 1,
            col: Some(position.column as u32),
            form,
            qualifier: Some(args.signature()),
            receiver: receiver.map(|r| truncate(r, 120)),
            receiver_type: receiver_type.map(capped),
            caller_index,
            module: self
                .types
                .last()
                .map(|t| t.path.clone())
                .unwrap_or_default(),
            arg_count: Some(args.labels.len() as u32),
        });
        self.out.calls.len() - 1
    }

    /// Keep the types of a recorded call's arguments, where any is
    /// readable, with the receiver's: `#call(receiver, arguments…)`.
    fn argument_types(&mut self, row: usize, values: &[TypeExpr]) {
        if values.iter().all(TypeExpr::is_unknown) {
            return;
        }
        let call = &mut self.out.calls[row];
        let mut parts = vec![call.receiver_type.take().unwrap_or(TypeExpr::Unknown)];
        parts.extend(values.iter().cloned().map(capped));
        call.receiver_type = Some(generic("#call", parts));
    }

    /// The kind of a number, text or truth literal, through a sign and
    /// parentheses.
    fn literal_kind(&self, node: Node) -> Option<&'static str> {
        match node.kind() {
            "integer_literal" | "hex_literal" | "oct_literal" | "bin_literal" => Some("int"),
            "real_literal" => Some("float"),
            "line_string_literal" | "multi_line_string_literal" | "raw_string_literal" => {
                Some("string")
            }
            "boolean_literal" => Some("bool"),
            "prefix_expression" if !self.is_implicit_member(node) => {
                let signed = kids(node)
                    .iter()
                    .any(|(c, _)| matches!(c.kind(), "-" | "+"));
                let kind = node
                    .child_by_field_name("target")
                    .and_then(|t| self.literal_kind(t))?;
                (signed && matches!(kind, "int" | "float")).then_some(kind)
            }
            "tuple_expression" => {
                let parts: Vec<(Node, Option<&str>)> = kids(node)
                    .into_iter()
                    .filter(|(c, _)| c.is_named())
                    .collect();
                match parts.as_slice() {
                    [(only, Some("value"))] => self.literal_kind(*only),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Is the expression a literal, or made of literals only? Its type is
    /// whatever the context wants that a literal can express.
    fn literal_like(&self, node: Node) -> bool {
        match node.kind() {
            "line_string_literal"
            | "multi_line_string_literal"
            | "raw_string_literal"
            | "regex_literal"
            | "integer_literal"
            | "hex_literal"
            | "oct_literal"
            | "bin_literal"
            | "real_literal"
            | "boolean_literal"
            | "array_literal"
            | "dictionary_literal"
            | "lambda_literal" => true,
            "prefix_expression" => {
                self.is_implicit_member(node)
                    || node
                        .child_by_field_name("target")
                        .is_some_and(|t| self.literal_like(t))
            }
            "tuple_expression" | "ternary_expression" => {
                let parts: Vec<Node> = kids(node)
                    .into_iter()
                    .filter(|(_, f)| matches!(f, Some("value" | "if_true" | "if_false")))
                    .map(|(c, _)| c)
                    .collect();
                !parts.is_empty() && parts.into_iter().all(|p| self.literal_like(p))
            }
            "additive_expression" | "multiplicative_expression" => node
                .child_by_field_name("lhs")
                .is_some_and(|l| self.literal_like(l)),
            _ => self.text(node) == "nil",
        }
    }

    /// `base[…]`: a call of `subscript`. An index written as a range is
    /// labelled `...`: it gives a slice, not an element.
    fn subscript_of(base: TypeExpr, args: &Args) -> TypeExpr {
        if base.is_unknown() {
            return TypeExpr::Unknown;
        }
        let labels = args
            .labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let ranged = args.values.get(i).copied().flatten().is_some_and(|v| {
                    matches!(
                        v.kind(),
                        "range_expression"
                            | "open_start_range_expression"
                            | "open_end_range_expression"
                            | "fully_open_range"
                    )
                });
                if ranged {
                    "...".to_string()
                } else {
                    label.clone()
                }
            })
            .collect();
        TypeExpr::Call {
            form: CallForm::Method,
            name: "subscript".to_string(),
            qualifier: labels,
            receiver: Some(Box::new(base)),
        }
    }

    fn call(&mut self, node: Node, expected: Option<&TypeExpr>) -> TypeExpr {
        let mut callee = None;
        let mut suffix = None;
        for child in named_kids(node) {
            match child.kind() {
                "call_suffix" => suffix = Some(child),
                _ if callee.is_none() => callee = Some(child),
                _ => {}
            }
        }
        let (Some(callee), Some(suffix)) = (callee, suffix) else {
            self.walk_children(node);
            return TypeExpr::Unknown;
        };
        let callee = self.postfix_base(callee);
        let args = self.arguments(suffix);
        if callee.kind() == "value_parameter_pack" {
            return self.each_call(callee, Some(args));
        }
        match callee.kind() {
            "simple_identifier" => {
                let name = self.name_of(callee);
                if name == "defer" && args.values.is_empty() {
                    // `defer { … }` is a statement.
                    for closure in &args.closures {
                        self.closure(*closure, None);
                    }
                    return TypeExpr::Unknown;
                }
                if args.brackets {
                    let base = self.identifier(callee);
                    self.walk_arguments(&args, None);
                    return Self::subscript_of(base, &args);
                }
                if let Some(held) = self.lookup(&name).cloned() {
                    // A call through a local value: a closure, most often.
                    self.record(callee, &name, CallForm::Free, None, Some(held), &args);
                    self.walk_arguments(&args, None);
                    return TypeExpr::Unknown;
                }
                let call = TypeExpr::Call {
                    form: CallForm::Free,
                    name: name.clone(),
                    qualifier: args.labels.clone(),
                    receiver: None,
                };
                let row = self.record(callee, &name, CallForm::Free, None, None, &args);
                let values = self.walk_arguments(&args, Some(&call));
                self.argument_types(row, &values);
                // `type(of: x)` is the type of `x`.
                if let ("type", [label], [value]) =
                    (name.as_str(), args.labels.as_slice(), values.as_slice())
                {
                    if label == "of" && !value.is_unknown() {
                        return meta(value.clone());
                    }
                }
                call
            }
            "navigation_expression" => {
                let Some((base, text, member)) = self.navigation_parts(callee) else {
                    self.walk_children(callee);
                    self.walk_arguments(&args, None);
                    return TypeExpr::Unknown;
                };
                if member.kind() != "simple_identifier" {
                    self.walk_arguments(&args, None);
                    return TypeExpr::Unknown;
                }
                let name = self.name_of(member);
                if args.brackets {
                    self.walk_arguments(&args, None);
                    if base.is_unknown() {
                        return TypeExpr::Unknown;
                    }
                    let held = TypeExpr::Field {
                        base: Box::new(base),
                        name,
                    };
                    return Self::subscript_of(held, &args);
                }
                let call = if base.is_unknown() {
                    TypeExpr::Unknown
                } else {
                    capped(TypeExpr::Call {
                        form: CallForm::Method,
                        name: name.clone(),
                        qualifier: args.labels.clone(),
                        receiver: Some(Box::new(base.clone())),
                    })
                };
                let row = self.record(
                    member,
                    &name,
                    CallForm::Method,
                    Some(&text),
                    Some(base),
                    &args,
                );
                let values = self.walk_arguments(&args, Some(&call));
                self.argument_types(row, &values);
                call
            }
            "prefix_expression" if self.is_implicit_member(callee) => {
                let Some(member) = callee.child_by_field_name("target") else {
                    self.walk_arguments(&args, None);
                    return TypeExpr::Unknown;
                };
                let name = self.name_of(member);
                let receiver = expected.map(|e| meta(e.clone()));
                let call = match &receiver {
                    Some(receiver) => capped(TypeExpr::Call {
                        form: CallForm::Path,
                        name: name.clone(),
                        qualifier: args.labels.clone(),
                        receiver: Some(Box::new(receiver.clone())),
                    }),
                    None => TypeExpr::Unknown,
                };
                let row = self.record(member, &name, CallForm::Path, None, receiver, &args);
                let values = self.walk_arguments(&args, Some(&call));
                self.argument_types(row, &values);
                call
            }
            _ => {
                // `{ … }()`, `f()()`, `[T]()`, `(expr)(…)`: no name is called.
                let named_type = (!args.brackets)
                    .then(|| match callee.kind() {
                        "array_literal" | "dictionary_literal" => self.type_in_expr(callee),
                        _ => None,
                    })
                    .flatten();
                let held = self.expr(callee, None);
                self.walk_arguments(&args, None);
                match named_type {
                    Some(ty) => ty,
                    None if args.brackets => Self::subscript_of(held, &args),
                    None => TypeExpr::Unknown,
                }
            }
        }
    }

    /// `each { … }`, `each(…)`: a call of a function named `each`, which
    /// the grammar reads as the `each` of a parameter pack. A real pack
    /// reference, `each items`, names a pack and nothing else.
    fn each_call(&mut self, pack: Node, suffix: Option<Args>) -> TypeExpr {
        let Some(operand) = named_kids(pack).into_iter().next() else {
            return TypeExpr::Unknown;
        };
        let mut args = Args {
            brackets: false,
            labels: Vec::new(),
            values: Vec::new(),
            closures: Vec::new(),
        };
        match operand.kind() {
            "lambda_literal" => {
                args.labels.push("{}".to_string());
                args.closures.push(operand);
            }
            "tuple_expression" => {
                let mut label: Option<String> = None;
                for (child, field) in kids(operand) {
                    match field {
                        Some("name") => label = Some(self.name_of(child)),
                        Some("value") => {
                            args.labels
                                .push(label.take().unwrap_or_else(|| "_".to_string()));
                            args.values.push(Some(child));
                        }
                        _ => {}
                    }
                }
            }
            _ => return self.expr(operand, None),
        }
        if let Some(suffix) = suffix {
            // Trailing closures written after the parentheses.
            let first = suffix.values.len();
            args.labels.extend(suffix.labels[first..].iter().cloned());
            args.closures.extend(suffix.closures);
        }
        let call = TypeExpr::Call {
            form: CallForm::Free,
            name: "each".to_string(),
            qualifier: args.labels.clone(),
            receiver: None,
        };
        let row = self.record(pack, "each", CallForm::Free, None, None, &args);
        let values = self.walk_arguments(&args, Some(&call));
        self.argument_types(row, &values);
        call
    }

    fn is_implicit_member(&self, node: Node) -> bool {
        kids(node)
            .first()
            .is_some_and(|(first, _)| first.kind() == ".")
    }

    /// `Name<T>(…)`: a generic type written out, then called.
    fn constructor(&mut self, node: Node) -> TypeExpr {
        let mut constructed = None;
        let mut suffix = None;
        for child in named_kids(node) {
            match child.kind() {
                "constructor_suffix" | "call_suffix" => suffix = Some(child),
                kind if is_type_node(kind) && constructed.is_none() => constructed = Some(child),
                _ => {}
            }
        }
        let (Some(constructed), Some(suffix)) = (constructed, suffix) else {
            self.walk_children(node);
            return TypeExpr::Unknown;
        };
        let args = self.arguments(suffix);
        let ty = self.ty(constructed);
        let name_node = named_kids(constructed)
            .into_iter()
            .rfind(|c| c.kind() == "type_identifier");
        let (Some(name_node), TypeExpr::Named { path, .. }) = (name_node, &ty) else {
            // `[Int](…)`, `[K: V](…)`: the standard library's.
            self.walk_arguments(&args, None);
            return ty;
        };
        let name = self.name_of(name_node);
        let call = match path.split_last() {
            Some((_, [])) | None => {
                self.record(name_node, &name, CallForm::Free, None, None, &args);
                TypeExpr::Call {
                    form: CallForm::Free,
                    name: name.clone(),
                    qualifier: args.labels.clone(),
                    receiver: None,
                }
            }
            Some((_, outer)) => {
                let mut base = TypeExpr::Item {
                    path: vec![outer[0].clone()],
                };
                for segment in &outer[1..] {
                    base = TypeExpr::Field {
                        base: Box::new(base),
                        name: segment.clone(),
                    };
                }
                self.record(
                    name_node,
                    &name,
                    CallForm::Method,
                    Some(&outer.join(".")),
                    Some(base.clone()),
                    &args,
                );
                TypeExpr::Call {
                    form: CallForm::Method,
                    name: name.clone(),
                    qualifier: args.labels.clone(),
                    receiver: Some(Box::new(base)),
                }
            }
        };
        self.walk_arguments(&args, Some(&call));
        call
    }

    /// A closure literal. Its parameters take the types written, or those
    /// of the function type the context expects.
    fn closure(&mut self, node: Node, expected: Option<&TypeExpr>) {
        let expected = expected.filter(|e| !e.is_unknown() && e.depth() < MAX_TYPE_DEPTH);
        let mut scope: HashMap<String, TypeExpr> = HashMap::new();
        let mut named_params = false;
        let mut statements = None;
        let mut captures = Vec::new();
        for child in named_kids(node) {
            match child.kind() {
                "capture_list" => captures.push(child),
                "lambda_function_type" => {
                    named_params = true;
                    let mut index = 0;
                    self.closure_params(child, expected, &mut index, &mut scope);
                }
                "statements" => statements = Some(child),
                _ => {}
            }
        }
        // `[x = make()]` binds a new name; `[weak self]` and `[x]` do not.
        for list in captures {
            for item in named_kids(list) {
                let Some(value) = item.child_by_field_name("value") else {
                    continue;
                };
                let ty = self.expr(value, None);
                if let Some(name) = item.child_by_field_name("name") {
                    scope.insert(self.name_of(name), ty);
                }
            }
        }
        if !named_params {
            for k in 0..SHORTHAND_PARAMS {
                let ty = expected
                    .map(|e| param_type(e, k))
                    .unwrap_or(TypeExpr::Unknown);
                scope.insert(format!("${k}"), ty);
            }
        }
        // What the closure returns is the result of the function type
        // expected of it; a single expression is that value.
        let returns = expected.map(return_type_of);
        self.scopes.push(scope);
        self.returns.push(returns.clone());
        if let Some(statements) = statements {
            self.statements_value(statements, returns.as_ref());
        }
        self.returns.pop();
        self.scopes.pop();
    }

    fn closure_params(
        &self,
        node: Node,
        expected: Option<&TypeExpr>,
        index: &mut usize,
        scope: &mut HashMap<String, TypeExpr>,
    ) {
        for child in named_kids(node) {
            match child.kind() {
                "lambda_function_type_parameters" => {
                    self.closure_params(child, expected, index, scope)
                }
                "lambda_parameter" => {
                    let mut name = None;
                    let mut declared = None;
                    for inner in named_kids(child) {
                        match inner.kind() {
                            "simple_identifier" => name = Some(self.name_of(inner)),
                            kind if is_type_node(kind) => declared = Some(self.ty(inner)),
                            _ => {}
                        }
                    }
                    let ty = declared
                        .or_else(|| expected.map(|e| param_type(e, *index)))
                        .unwrap_or(TypeExpr::Unknown);
                    if let Some(name) = name {
                        scope.insert(name, ty);
                    }
                    *index += 1;
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------
    // Control flow
    // ------------------------------------------------------------------

    /// `if`, `guard`, `while`: conditions bind names, written as a flat
    /// list of tokens and expressions.
    fn conditional(&mut self, node: Node) {
        let is_guard = node.kind() == "guard_statement";
        if !is_guard {
            self.scopes.push(HashMap::new());
        }
        let children = kids(node);
        // `let name [: Type]` waiting for `= value`.
        let mut pending: Option<(String, Option<TypeExpr>)> = None;
        let mut awaiting_value = false;
        // `case pattern` waiting for `= subject`.
        let mut case_tokens: Option<Vec<(Node, Option<&'static str>)>> = None;
        let mut i = 0;
        while i < children.len() {
            let (child, field) = children[i];
            i += 1;
            if let Some(tokens) = &mut case_tokens {
                if child.kind() != "=" {
                    tokens.push((child, field));
                    continue;
                }
                // The subject follows.
                let subject = children
                    .get(i)
                    .map(|(next, _)| self.expr(*next, None))
                    .unwrap_or(TypeExpr::Unknown);
                i += 1;
                let tokens = case_tokens.take().unwrap_or_default();
                self.bind_case_pattern(&tokens, &subject);
                continue;
            }
            match child.kind() {
                "case" => case_tokens = Some(Vec::new()),
                "value_binding_pattern" => self.bind_shorthand(pending.take()),
                "simple_identifier" if field == Some("bound_identifier") => {
                    pending = Some((self.name_of(child), None));
                }
                "type_annotation" => {
                    if let Some(binding) = &mut pending {
                        binding.1 = Some(self.annotation(child));
                    }
                }
                "=" => awaiting_value = pending.is_some(),
                "," => {
                    self.bind_shorthand(pending.take());
                    awaiting_value = false;
                }
                "statements" => {
                    self.bind_shorthand(pending.take());
                    self.scoped_block(child);
                }
                "else" => self.bind_shorthand(pending.take()),
                "if_statement" => {
                    self.bind_shorthand(pending.take());
                    self.conditional(child);
                }
                "availability_condition" => {}
                _ if child.is_named() => {
                    let value = self.expr(child, None);
                    if awaiting_value {
                        awaiting_value = false;
                        if let Some((name, declared)) = pending.take() {
                            // `if let x = optional` unwraps.
                            let ty = declared.unwrap_or(match value {
                                TypeExpr::Unknown => TypeExpr::Unknown,
                                other => TypeExpr::Deref(Box::new(other)),
                            });
                            self.bind(name, ty);
                        }
                    }
                }
                _ => {}
            }
        }
        self.bind_shorthand(pending.take());
        if !is_guard {
            self.scopes.pop();
        }
    }

    /// `if let x`: the unwrapped value of the `x` already in scope.
    fn bind_shorthand(&mut self, pending: Option<(String, Option<TypeExpr>)>) {
        let Some((name, declared)) = pending else {
            return;
        };
        let outer = match self.lookup(&name) {
            Some(TypeExpr::Unknown) => TypeExpr::Unknown,
            Some(ty) => TypeExpr::Deref(Box::new(ty.clone())),
            None => TypeExpr::Deref(Box::new(TypeExpr::Item {
                path: vec![name.clone()],
            })),
        };
        self.bind(name, declared.unwrap_or(outer));
    }

    /// Bind the names an enum-case or cast pattern introduces. `tokens` are
    /// the children of the pattern, in order.
    fn bind_case_pattern(&mut self, tokens: &[(Node, Option<&'static str>)], subject: &TypeExpr) {
        let mut binding = false;
        let mut after_dot = false;
        let mut case: Option<String> = None;
        let mut index = 0usize;
        // `let x as T`: the last name bound, to be given the type cast to.
        let mut cast_target: Option<String> = None;
        let mut after_as = false;
        for (i, (child, field)) in tokens.iter().enumerate() {
            match child.kind() {
                "value_binding_pattern" => binding = true,
                "." => after_dot = true,
                "as" => after_as = true,
                "," if case.is_none() => index += 1,
                "simple_identifier" => {
                    let name = self.name_of(*child);
                    let is_label = tokens.get(i + 1).is_some_and(|(n, _)| n.kind() == ":");
                    if after_dot {
                        after_dot = false;
                        case = Some(name);
                        index = 0;
                    } else if is_label {
                        // A payload label.
                    } else if binding || *field == Some("bound_identifier") {
                        self.bind(name.clone(), subject.clone());
                        cast_target = Some(name);
                    }
                }
                "pattern" => {
                    let element = match (&case, subject) {
                        (_, TypeExpr::Unknown) => TypeExpr::Unknown,
                        (Some(case), _) => payload_type(subject, case, index),
                        (None, _) if tokens.iter().any(|(n, _)| n.kind() == ",") => {
                            TypeExpr::TupleElem {
                                base: Box::new(subject.clone()),
                                index,
                            }
                        }
                        (None, _) => subject.clone(),
                    };
                    let inner = kids(*child);
                    let nested_binding = binding
                        || inner
                            .iter()
                            .any(|(n, _)| n.kind() == "value_binding_pattern");
                    let single = self.single_binding(&inner, nested_binding);
                    match single {
                        Some(name) => {
                            self.bind(name.clone(), element);
                            cast_target = Some(name);
                        }
                        None => {
                            let mut nested: Vec<(Node, Option<&'static str>)> = Vec::new();
                            if binding {
                                // An outer `let` covers nested patterns.
                                if let Some(token) = tokens
                                    .iter()
                                    .find(|(n, _)| n.kind() == "value_binding_pattern")
                                {
                                    nested.push(*token);
                                }
                            }
                            nested.extend(inner);
                            self.bind_case_pattern(&nested, &element);
                        }
                    }
                    if case.is_some() {
                        index += 1;
                    }
                }
                kind if is_type_node(kind) && after_as => {
                    after_as = false;
                    if let Some(name) = cast_target.take() {
                        let ty = self.ty(*child);
                        self.bind(name, ty);
                    }
                }
                _ => {}
            }
        }
    }

    /// The one name a pattern binds, when it is just that: `let x`, or `x`
    /// under an outer `let`.
    fn single_binding(
        &self,
        tokens: &[(Node, Option<&'static str>)],
        binding: bool,
    ) -> Option<String> {
        let mut name = None;
        for (child, field) in tokens {
            match child.kind() {
                "value_binding_pattern" => {}
                "simple_identifier"
                    if name.is_none() && (binding || *field == Some("bound_identifier")) =>
                {
                    name = Some(self.name_of(*child));
                }
                _ => return None,
            }
        }
        name
    }

    fn switch(&mut self, node: Node) {
        let subject = node
            .child_by_field_name("expr")
            .map(|e| self.expr(e, None))
            .unwrap_or(TypeExpr::Unknown);
        for entry in named_kids(node) {
            if entry.kind() != "switch_entry" {
                continue;
            }
            self.scopes.push(HashMap::new());
            for child in named_kids(entry) {
                match child.kind() {
                    "switch_pattern" => {
                        for pattern in named_kids(child) {
                            if pattern.kind() == "pattern" {
                                self.bind_case_pattern(&kids(pattern), &subject);
                            } else {
                                self.expr(pattern, None);
                            }
                        }
                    }
                    "statements" => self.block(child),
                    "where_keyword" | "default_keyword" | "modifiers" => {}
                    _ => {
                        self.expr(child, None);
                    }
                }
            }
            self.scopes.pop();
        }
    }

    fn for_loop(&mut self, node: Node) {
        let collection = node
            .child_by_field_name("collection")
            .map(|c| self.expr(c, None))
            .unwrap_or(TypeExpr::Unknown);
        let element = match collection {
            TypeExpr::Unknown => TypeExpr::Unknown,
            other => TypeExpr::Inner(Box::new(other)),
        };
        self.scopes.push(HashMap::new());
        if let Some(item) = node.child_by_field_name("item") {
            let tokens = kids(item);
            if tokens.iter().any(|(n, _)| n.kind() == "case") {
                self.bind_case_pattern(&tokens, &element);
            } else {
                let mut names = Vec::new();
                self.pattern_bindings(item, &element, &mut names);
                for (name, ty) in names {
                    self.bind(name, ty);
                }
            }
        }
        for child in named_kids(node) {
            match child.kind() {
                "where_clause" => self.walk_children(child),
                "statements" => self.block(child),
                _ => {}
            }
        }
        self.scopes.pop();
    }

    fn do_statement(&mut self, node: Node) {
        for child in named_kids(node) {
            match child.kind() {
                "statements" => self.scoped_block(child),
                "catch_block" => {
                    self.scopes.push(HashMap::new());
                    self.bind("error".to_string(), named("Error"));
                    for inner in named_kids(child) {
                        match inner.kind() {
                            "pattern" => {
                                self.bind_case_pattern(&kids(inner), &TypeExpr::Unknown);
                            }
                            "statements" => self.block(inner),
                            "catch_keyword" | "where_keyword" => {}
                            _ => {
                                self.expr(inner, None);
                            }
                        }
                    }
                    self.scopes.pop();
                }
                _ => {
                    self.expr(child, None);
                }
            }
        }
    }
}

/// The value of an expression with alternatives (`a ? b : c`, `a ?? b`):
/// the alternatives have one type, so any that is known describes it.
fn one_of(mut alternatives: Vec<TypeExpr>) -> TypeExpr {
    alternatives.retain(|t| !t.is_unknown());
    alternatives.dedup();
    match alternatives.len() {
        0 => TypeExpr::Unknown,
        1 => alternatives.remove(0),
        _ => TypeExpr::Union(alternatives),
    }
}
