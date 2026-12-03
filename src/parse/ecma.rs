//! Call-site and type facts for JavaScript and TypeScript.
//!
//! The language parsers extract symbols and imports; this pass walks the
//! same tree with scopes and records every call as it is written, with a
//! syntactic description of the receiver's type built from annotations,
//! `new` expressions, class fields, destructuring and loops. It also records
//! the facts the resolver reads: class fields, heritage, import and export
//! bindings, declared return and parameter types.
//!
//! Nothing is resolved here; `crate::resolve` evaluates these facts.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::types::{
    BindingKind, CallForm, FieldKind, HeritageKind, ParseResult, ParsedBinding, ParsedCall,
    ParsedField, ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};

const MAX_TYPE_DEPTH: usize = 12;

/// Array methods whose callback receives an element.
const ELEMENT_CALLBACKS: &[&str] = &[
    "map",
    "forEach",
    "filter",
    "find",
    "findLast",
    "some",
    "every",
    "flatMap",
    "findIndex",
    "findLastIndex",
];

/// Functions that declare a test or a group of tests in vitest, jest and
/// mocha: `it("adds", () => …)`, `describe("Cart", () => …)`.
const TEST_DECLARERS: &[&str] = &[
    "it",
    "test",
    "describe",
    "suite",
    "context",
    "specify",
    "fit",
    "xit",
    "xtest",
    "fdescribe",
    "xdescribe",
];

/// What may follow a declarer: `it.only`, `test.concurrent.each`,
/// `describe.skipIf(…)`, and Playwright's `test.describe.serial`.
const TEST_MODIFIERS: &[&str] = &[
    "only",
    "skip",
    "todo",
    "concurrent",
    "sequential",
    "shuffle",
    "fails",
    "failing",
    "each",
    "for",
    "runIf",
    "skipIf",
    "describe",
    "serial",
    "parallel",
    "fixme",
];

/// Modifiers that take arguments of their own before the test's:
/// `it.each(table)(name, fn)`, `test.runIf(condition)(name, fn)`.
const TEST_TABLES: &[&str] = &["each", "for", "runIf", "skipIf"];

/// The decorator on the symbol of a function passed to a test declaration.
/// In a test file the pipeline marks such a function a test function.
pub const TEST_CALLBACK: &str = "test_callback";

/// Longest test name kept, in characters.
const MAX_TEST_NAME: usize = 200;

#[derive(Clone, Copy, PartialEq)]
enum DefKind {
    Class,
    Function,
    /// A TypeScript `namespace`.
    Namespace,
}

/// Where an untyped callback parameter gets its type from.
#[derive(Clone)]
enum ParamSource {
    /// The function is the argument at this position of a call to `callee`.
    Argument { callee: TypeExpr, position: usize },
    /// The function has this (function) type: an annotation, or the declared
    /// return type of the function that returns it.
    Typed(TypeExpr),
}

pub fn analyze(root: Node, source: &str, out: &mut ParseResult) {
    let mut by_position = HashMap::new();
    for (index, symbol) in out.symbols.iter().enumerate() {
        by_position.insert((symbol.line_start, symbol.name.clone()), index);
    }
    // The file's own symbol, not a namespace declared in it.
    let module_index = out
        .symbols
        .iter()
        .position(|s| s.kind == SymbolKind::Module && s.name == "<module>");
    let mut walker = Walker {
        src: source,
        out,
        by_position,
        module_index,
        defs: Vec::new(),
        scopes: vec![HashMap::new()],
        returns: Vec::new(),
        return_owners: Vec::new(),
        object_fields: Vec::new(),
        generics: Vec::new(),
        return_types: Vec::new(),
        unknown_fields: Vec::new(),
        test_callbacks: HashMap::new(),
        local_exports: Vec::new(),
    };
    walker.children(root);
    // A field also assigned a value of unknown type may hold anything.
    let unknown = std::mem::take(&mut walker.unknown_fields);
    let local_exports = std::mem::take(&mut walker.local_exports);
    // `import { f } from "./b"; export { f };` exports the import.
    for binding in &mut out.bindings {
        let imported = binding.target.first().is_some_and(|m| !m.is_empty());
        if imported
            && binding.kind != BindingKind::Export
            && binding.kind != BindingKind::Glob
            && local_exports.contains(&binding.name)
        {
            binding.is_public = true;
        }
    }
    out.fields.retain(|f| {
        f.kind != FieldKind::Inferred
            || !f
                .owner_index
                .is_some_and(|owner| unknown.iter().any(|(o, n)| *o == owner && *n == f.name))
    });
    attribute_to_tests(out);
}

struct Walker<'a, 'r> {
    src: &'a str,
    out: &'r mut ParseResult,
    /// Symbols the language parser created, by (first line, name).
    by_position: HashMap<(u32, String), usize>,
    module_index: Option<usize>,
    /// Enclosing definitions, innermost last.
    defs: Vec<(usize, DefKind)>,
    scopes: Vec<HashMap<String, TypeExpr>>,
    /// Types of `return` expressions in each enclosing function.
    returns: Vec<Vec<TypeExpr>>,
    /// The symbol of each enclosing function, when it has one, innermost
    /// last: whose `return` a `return` is.
    return_owners: Vec<Option<usize>>,
    /// What the named properties of the object literal walked last hold.
    object_fields: Vec<(String, TypeExpr)>,
    generics: Vec<Vec<(String, Vec<TypeExpr>)>>,
    /// Declared return type of each enclosing function, when annotated.
    return_types: Vec<Option<TypeExpr>>,
    /// Fields of a class (by symbol index) assigned a value whose type is
    /// not known.
    unknown_fields: Vec<(usize, String)>,
    /// Functions passed to a test declaration, by node id, waiting to be
    /// walked: the symbol each will have.
    test_callbacks: HashMap<usize, ParsedSymbol>,
    /// Names exported as they are by `export { name }`.
    local_exports: Vec<String>,
}

impl<'a, 'r> Walker<'a, 'r> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    fn line(node: Node) -> u32 {
        node.start_position().row as u32 + 1
    }

    fn symbol_at(&self, node: Node, name: &str) -> Option<usize> {
        self.by_position
            .get(&(Self::line(node), name.to_string()))
            .copied()
    }

    fn enclosing_class(&self) -> Option<usize> {
        self.defs
            .iter()
            .rev()
            .find(|(_, kind)| *kind == DefKind::Class)
            .map(|(index, _)| *index)
    }

    fn at_module_level(&self) -> bool {
        self.defs.is_empty() && self.scopes.len() == 1
    }

    fn generics_in_scope(&self) -> Vec<(String, Vec<TypeExpr>)> {
        let mut merged: Vec<(String, Vec<TypeExpr>)> = Vec::new();
        for list in &self.generics {
            for (name, bounds) in list {
                merged.retain(|(n, _)| n != name);
                merged.push((name.clone(), bounds.clone()));
            }
        }
        merged
    }

    fn has_token(&self, node: Node, token: &str) -> bool {
        let mut cursor = node.walk();
        let found = node.children(&mut cursor).any(|c| c.kind() == token);
        found
    }

    // ------------------------------------------------------------------
    // Types
    // ------------------------------------------------------------------

    fn type_params(&self, node: Node) -> Vec<(String, Vec<TypeExpr>)> {
        let mut out = Vec::new();
        let Some(params) = node.child_by_field_name("type_parameters") else {
            return out;
        };
        let mut cursor = params.walk();
        for param in params.named_children(&mut cursor) {
            if param.kind() != "type_parameter" {
                continue;
            }
            let Some(name) = param.child_by_field_name("name") else {
                continue;
            };
            let bounds = param
                .child_by_field_name("constraint")
                .and_then(|c| c.named_child(0))
                .map(|t| vec![self.ty(t)])
                .unwrap_or_default();
            out.push((self.text(name).to_string(), bounds));
        }
        out
    }

    /// Describe a type node.
    fn ty(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "type_annotation" | "parenthesized_type" | "readonly_type" | "optional_type"
            | "rest_type" | "constraint" | "default_type" | "asserts_annotation" => node
                .named_child(0)
                .map(|inner| self.ty(inner))
                .unwrap_or(TypeExpr::Unknown),
            "type_identifier" | "identifier" => TypeExpr::named(self.text(node)),
            "predefined_type" => {
                let name = self.text(node);
                if matches!(name, "void" | "undefined" | "null" | "never") {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::named(name)
                }
            }
            "this_type" | "this" => TypeExpr::named("Self"),
            "nested_type_identifier" | "member_expression" | "nested_identifier" => {
                let mut path = Vec::new();
                self.type_path(node, &mut path);
                TypeExpr::Named {
                    path,
                    args: Vec::new(),
                }
            }
            "generic_type" => {
                let mut path = Vec::new();
                if let Some(name) = node.child_by_field_name("name") {
                    self.type_path(name, &mut path);
                }
                let mut args = Vec::new();
                if let Some(list) = node.child_by_field_name("type_arguments") {
                    let mut cursor = list.walk();
                    for arg in list.named_children(&mut cursor) {
                        args.push(self.ty(arg));
                    }
                }
                TypeExpr::Named { path, args }
            }
            "array_type" => TypeExpr::Named {
                path: vec!["Array".to_string()],
                args: vec![node
                    .named_child(0)
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)],
            },
            "tuple_type" => {
                let mut cursor = node.walk();
                TypeExpr::Tuple(
                    node.named_children(&mut cursor)
                        .map(|t| self.ty(t))
                        .collect(),
                )
            }
            "union_type" => {
                let mut members = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match self.ty(child) {
                        TypeExpr::Unknown => {}
                        TypeExpr::Union(inner) => members.extend(inner),
                        other => members.push(other),
                    }
                }
                union_of(members)
            }
            "intersection_type" => {
                let mut members = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match self.ty(child) {
                        TypeExpr::Unknown => {}
                        TypeExpr::Bound(inner) => members.extend(inner),
                        other => members.push(other),
                    }
                }
                match members.len() {
                    0 => TypeExpr::Unknown,
                    1 => members.remove(0),
                    _ => TypeExpr::Bound(members),
                }
            }
            "function_type" => {
                // Encoded as `#fn<return, param…>`.
                let mut args = vec![node
                    .child_by_field_name("return_type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)];
                if let Some(params) = node.child_by_field_name("parameters") {
                    let mut cursor = params.walk();
                    for param in params.named_children(&mut cursor) {
                        args.push(
                            param
                                .child_by_field_name("type")
                                .map(|t| self.ty(t))
                                .unwrap_or(TypeExpr::Unknown),
                        );
                    }
                }
                TypeExpr::Named {
                    path: vec!["#fn".to_string()],
                    args,
                }
            }
            "type_query" => {
                // `typeof value`
                let mut path = Vec::new();
                if let Some(inner) = node.named_child(0) {
                    self.type_path(inner, &mut path);
                }
                TypeExpr::Item { path }
            }
            _ => TypeExpr::Unknown,
        }
    }

    fn type_path(&self, node: Node, out: &mut Vec<String>) {
        match node.kind() {
            "nested_type_identifier" | "nested_identifier" | "member_expression" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.type_path(child, out);
                }
            }
            "generic_type" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.type_path(name, out);
                }
            }
            _ => out.push(self.text(node).to_string()),
        }
    }

    // ------------------------------------------------------------------
    // Bindings
    // ------------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    /// A name bound inside a function or block, not at module level.
    fn lookup_local(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes
            .iter()
            .skip(1)
            .rev()
            .find_map(|scope| scope.get(name))
    }

    fn bind(&mut self, pattern: Node, ty: TypeExpr) {
        let ty = if ty.depth() > MAX_TYPE_DEPTH {
            TypeExpr::Unknown
        } else {
            ty
        };
        match pattern.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                let name = self.text(pattern).to_string();
                if self.at_module_level() && !ty.is_unknown() {
                    self.out
                        .fields
                        .retain(|f| !(f.owner_index.is_none() && f.name == name));
                    self.out.fields.push(ParsedField {
                        module: Vec::new(),
                        owner: Vec::new(),
                        owner_index: None,
                        name: name.clone(),
                        ty: ty.clone(),
                        kind: FieldKind::Field,
                    });
                }
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name, ty);
                }
            }
            "object_pattern" => {
                let mut cursor = pattern.walk();
                let children: Vec<Node> = pattern.named_children(&mut cursor).collect();
                for child in children {
                    match child.kind() {
                        "shorthand_property_identifier_pattern" => {
                            let name = self.text(child).to_string();
                            let field = TypeExpr::Field {
                                base: Box::new(ty.clone()),
                                name,
                            };
                            self.bind(child, field);
                        }
                        "pair_pattern" => {
                            let key = child
                                .child_by_field_name("key")
                                .map(|k| self.text(k).to_string())
                                .unwrap_or_default();
                            if let Some(value) = child.child_by_field_name("value") {
                                let field = TypeExpr::Field {
                                    base: Box::new(ty.clone()),
                                    name: key,
                                };
                                self.bind(value, field);
                            }
                        }
                        "object_assignment_pattern" => {
                            if let Some(left) = child.child_by_field_name("left") {
                                let name = self.text(left).to_string();
                                let field = TypeExpr::Field {
                                    base: Box::new(ty.clone()),
                                    name,
                                };
                                self.bind(left, field);
                            }
                            if let Some(right) = child.child_by_field_name("right") {
                                self.expr(right);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "array_pattern" => {
                let mut cursor = pattern.walk();
                let children: Vec<Node> = pattern.named_children(&mut cursor).collect();
                for (index, child) in children.into_iter().enumerate() {
                    let element = TypeExpr::TupleElem {
                        base: Box::new(ty.clone()),
                        index,
                    };
                    self.bind(child, element);
                }
            }
            "assignment_pattern" => {
                let default = pattern
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(left) = pattern.child_by_field_name("left") {
                    self.bind(left, if ty.is_unknown() { default } else { ty });
                }
            }
            "rest_pattern" => {
                if let Some(inner) = pattern.named_child(0) {
                    self.bind(inner, ty);
                }
            }
            _ => {}
        }
    }

    fn record_field(&mut self, class: usize, name: String, ty: TypeExpr, declared: bool) {
        if ty.is_unknown() {
            return;
        }
        let kind = if declared {
            FieldKind::Field
        } else {
            FieldKind::Inferred
        };
        if let Some(existing) = self
            .out
            .fields
            .iter_mut()
            .find(|f| f.owner_index == Some(class) && f.name == name)
        {
            if existing.kind == FieldKind::Inferred && declared {
                existing.ty = ty;
                existing.kind = kind;
            } else if existing.kind == FieldKind::Inferred
                && !existing.ty.is_unknown()
                && existing.ty != ty
            {
                // Each assignment adds a type the field can hold.
                let mut members = match std::mem::replace(&mut existing.ty, TypeExpr::Unknown) {
                    TypeExpr::Union(members) => members,
                    other => vec![other],
                };
                if !members.contains(&ty) {
                    members.push(ty);
                }
                existing.ty = if members.len() > 8 {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::Union(members)
                };
            }
            return;
        }
        let owner = vec![self.out.symbols[class].name.clone()];
        self.out.fields.push(ParsedField {
            module: Vec::new(),
            owner,
            owner_index: Some(class),
            name,
            ty,
            kind,
        });
    }

    // ------------------------------------------------------------------
    // Imports and exports
    // ------------------------------------------------------------------

    fn source_of(&self, node: Node) -> Option<String> {
        let source = node.child_by_field_name("source")?;
        let text = self.text(source);
        Some(
            text.trim_matches(|c| c == '"' || c == '\'' || c == '`')
                .to_string(),
        )
    }

    fn push_binding(&mut self, name: String, target: Vec<String>, kind: BindingKind, public: bool) {
        self.out.bindings.push(ParsedBinding {
            module: Vec::new(),
            name,
            target,
            kind,
            is_public: public,
        });
    }

    fn import(&mut self, node: Node) {
        let Some(module) = self.source_of(node) else {
            return;
        };
        let mut cursor = node.walk();
        let clauses: Vec<Node> = node
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "import_clause")
            .collect();
        for clause in clauses {
            let mut cc = clause.walk();
            let parts: Vec<Node> = clause.named_children(&mut cc).collect();
            for part in parts {
                match part.kind() {
                    "identifier" => {
                        let name = self.text(part).to_string();
                        self.push_binding(
                            name,
                            vec![module.clone(), "default".to_string()],
                            BindingKind::Default,
                            false,
                        );
                    }
                    "namespace_import" => {
                        if let Some(name) = part.named_child(0) {
                            let name = self.text(name).to_string();
                            self.push_binding(
                                name,
                                vec![module.clone()],
                                BindingKind::Module,
                                false,
                            );
                        }
                    }
                    "named_imports" => {
                        let mut nc = part.walk();
                        let specifiers: Vec<Node> = part.named_children(&mut nc).collect();
                        for specifier in specifiers {
                            if specifier.kind() != "import_specifier" {
                                continue;
                            }
                            let Some(name) = specifier.child_by_field_name("name") else {
                                continue;
                            };
                            let original = self.text(name).to_string();
                            let local = specifier
                                .child_by_field_name("alias")
                                .map(|a| self.text(a).to_string())
                                .unwrap_or_else(|| original.clone());
                            let kind = if original == "default" {
                                BindingKind::Default
                            } else {
                                BindingKind::Item
                            };
                            self.push_binding(local, vec![module.clone(), original], kind, false);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn export(&mut self, node: Node) {
        let module = self.source_of(node);
        let line = Self::line(node);
        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        let is_default = children.iter().any(|c| c.kind() == "default");
        // `export type { T } from …` passes on what is erased at run time.
        let type_only = children.iter().any(|c| !c.is_named() && c.kind() == "type");
        let reexport = |kind: crate::parse::types::ImportKind| {
            if type_only {
                crate::parse::types::ImportKind::Type
            } else {
                kind
            }
        };
        let mut handled = false;
        for child in &children {
            match child.kind() {
                "export_clause" => {
                    handled = true;
                    let mut cc = child.walk();
                    let specifiers: Vec<Node> = child.named_children(&mut cc).collect();
                    for specifier in specifiers {
                        let Some(name) = specifier.child_by_field_name("name") else {
                            continue;
                        };
                        let original = self.text(name).to_string();
                        let exported = specifier
                            .child_by_field_name("alias")
                            .map(|a| self.text(a).to_string())
                            .unwrap_or_else(|| original.clone());
                        match &module {
                            Some(module) => {
                                // `export { a as b } from "./m"`
                                self.ensure_import(
                                    module,
                                    &exported,
                                    Some(&original),
                                    line,
                                    reexport(crate::parse::types::ImportKind::Reexport),
                                );
                                let kind = if original == "default" {
                                    BindingKind::Default
                                } else {
                                    BindingKind::Item
                                };
                                self.push_binding(
                                    exported,
                                    vec![module.clone(), original],
                                    kind,
                                    true,
                                );
                            }
                            None => {
                                // `export { local }`: an imported name is
                                // exported again as it is.
                                if exported == original {
                                    self.local_exports.push(original.clone());
                                }
                                // `export { local as name }`
                                if exported != original {
                                    self.push_binding(
                                        exported,
                                        vec![String::new(), original],
                                        BindingKind::Item,
                                        true,
                                    );
                                }
                            }
                        }
                    }
                }
                "namespace_export" => {
                    handled = true;
                    if let (Some(module), Some(name)) = (&module, child.named_child(0)) {
                        let name = self.text(name).to_string();
                        self.ensure_import(
                            module,
                            &name,
                            None,
                            line,
                            reexport(crate::parse::types::ImportKind::ReexportAll),
                        );
                        self.push_binding(name, vec![module.clone()], BindingKind::Module, true);
                    }
                }
                "*" => {
                    if let Some(module) = &module {
                        let has_namespace = children.iter().any(|c| c.kind() == "namespace_export");
                        if !has_namespace {
                            handled = true;
                            self.ensure_import(
                                module,
                                "*",
                                None,
                                line,
                                reexport(crate::parse::types::ImportKind::ReexportAll),
                            );
                            self.push_binding(
                                String::new(),
                                vec![module.clone()],
                                BindingKind::Glob,
                                true,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        if handled {
            return;
        }
        if let Some(declaration) = node.child_by_field_name("declaration") {
            if is_default {
                // `export default function name() {}` / `export default class Name {}`
                if let Some(name) = declaration.child_by_field_name("name") {
                    let name = self.text(name).to_string();
                    self.push_binding(
                        "default".to_string(),
                        vec![String::new(), name],
                        BindingKind::Item,
                        true,
                    );
                }
            }
            self.visit(declaration);
        } else if let Some(value) = node.child_by_field_name("value") {
            // `export default expression`
            if value.kind() == "identifier" {
                let name = self.text(value).to_string();
                self.push_binding(
                    "default".to_string(),
                    vec![String::new(), name],
                    BindingKind::Item,
                    true,
                );
            }
            let ty = self.expr(value);
            if !ty.is_unknown() && ty.depth() <= MAX_TYPE_DEPTH {
                self.out.fields.push(ParsedField {
                    module: Vec::new(),
                    owner: Vec::new(),
                    owner_index: None,
                    name: "default".to_string(),
                    ty,
                    kind: FieldKind::Field,
                });
            }
        }
    }

    /// `require("m")`, `import("m")`, `vi.mock("m")` and the like load a
    /// module by a literal path. An import row records the load, so the
    /// import phase resolves it to a file as it does an import statement:
    /// through the tsconfig's paths as well.
    fn module_load(&mut self, function: Node, args: Option<Node>, line: u32) {
        use crate::parse::types::ImportKind;
        let kind = match function.kind() {
            "import" => ImportKind::Dynamic,
            "identifier" if self.text(function) == "require" => ImportKind::Require,
            "member_expression" => {
                let object = function.child_by_field_name("object").map(|o| self.text(o));
                let property = function
                    .child_by_field_name("property")
                    .map(|p| self.text(p));
                match (object, property) {
                    (
                        Some("vi" | "jest"),
                        Some("mock" | "doMock" | "importMock" | "requireMock"),
                    ) => ImportKind::Mock,
                    (Some("vi" | "jest"), Some("importActual" | "requireActual")) => {
                        ImportKind::Actual
                    }
                    _ => return,
                }
            }
            _ => return,
        };
        let Some(first) = args.and_then(|a| a.named_child(0)) else {
            return;
        };
        let literal = match first.kind() {
            "string" => true,
            // `import(`./x`)`, with nothing substituted into it.
            "template_string" => {
                let mut cursor = first.walk();
                let substituted = first
                    .named_children(&mut cursor)
                    .any(|c| c.kind() == "template_substitution");
                !substituted
            }
            _ => false,
        };
        if !literal {
            return;
        }
        let module = self
            .text(first)
            .trim_matches(|c| c == '"' || c == '\'' || c == '`')
            .to_string();
        if module.is_empty()
            || self
                .out
                .imports
                .iter()
                .any(|i| i.module_path == module && i.kind == kind)
        {
            return;
        }
        self.out.imports.push(ParsedImport {
            imported_name: module.clone(),
            is_external: !(module.starts_with('.') || module.starts_with('/')),
            module_path: module,
            line,
            original_name: None,
            kind,
        });
    }

    /// Re-exports name a module the import phase must resolve to a file.
    fn ensure_import(
        &mut self,
        module: &str,
        name: &str,
        original: Option<&str>,
        line: u32,
        kind: crate::parse::types::ImportKind,
    ) {
        let exists = self
            .out
            .imports
            .iter()
            .any(|i| i.module_path == module && i.imported_name == name);
        if exists {
            return;
        }
        self.out.imports.push(ParsedImport {
            imported_name: name.to_string(),
            module_path: module.to_string(),
            line,
            is_external: !(module.starts_with('.') || module.starts_with('/')),
            original_name: original.filter(|o| *o != name).map(str::to_string),
            kind,
        });
    }

    // ------------------------------------------------------------------
    // Declarations
    // ------------------------------------------------------------------

    fn class(&mut self, node: Node) {
        let name = node
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string())
            .unwrap_or_default();
        let Some(index) = self.symbol_at(node, &name) else {
            self.children(node);
            return;
        };
        let generics = self.type_params(node);
        self.out.symbols[index].parent_index = self.defs.last().map(|(i, _)| *i);
        self.out.symbols[index].facts.type_args =
            generics.iter().map(|(n, _)| TypeExpr::named(n)).collect();
        self.out.symbols[index].facts.type_params = generics.clone();
        if let Some(scope) = self.scopes.last_mut() {
            scope.remove(&name);
        }

        let mut cursor = node.walk();
        let heritage: Vec<Node> = node
            .named_children(&mut cursor)
            .filter(|c| matches!(c.kind(), "class_heritage" | "extends_type_clause"))
            .collect();
        self.generics.push(generics);
        for clause in heritage {
            self.heritage(clause, index, &name);
        }

        self.defs.push((index, DefKind::Class));
        // Decorators run as the class is defined: their calls are its.
        self.decorators(node);
        if let Some(export) = node.parent().filter(|p| p.kind() == "export_statement") {
            self.decorators(export);
        }
        if let Some(body) = node.child_by_field_name("body") {
            let mut bc = body.walk();
            let members: Vec<Node> = body.named_children(&mut bc).collect();
            // A method's decorators come before it in the class body.
            let mut pending: Vec<Node> = Vec::new();
            for member in members {
                if member.kind() == "decorator" {
                    pending.push(member);
                    continue;
                }
                let method = (member.kind() == "method_definition")
                    .then(|| member.child_by_field_name("name"))
                    .flatten()
                    .and_then(|n| self.symbol_at(member, self.text(n)));
                if let Some(method) = method {
                    self.defs.push((method, DefKind::Function));
                }
                for decorator in pending.drain(..) {
                    self.decorator(decorator);
                }
                if method.is_some() {
                    self.defs.pop();
                }
                self.class_member(member, index);
            }
            for decorator in pending {
                self.decorator(decorator);
            }
        }
        self.defs.pop();
        self.generics.pop();
    }

    /// The decorators written on `node`: `@Module({ … })` on a class,
    /// `@Input()` on a field, `@Inject(TOKEN)` on a parameter.
    fn decorators(&mut self, node: Node) {
        let mut cursor = node.walk();
        let found: Vec<Node> = node
            .children(&mut cursor)
            .filter(|c| c.kind() == "decorator")
            .collect();
        for decorator in found {
            self.decorator(decorator);
        }
    }

    /// `@Public()`: the decorator's expression, walked as any other.
    fn decorator(&mut self, decorator: Node) {
        if let Some(expression) = first_operand(decorator) {
            self.expr(expression);
        }
    }

    /// `namespace Result { … }`: what it declares is its own, reached as
    /// `Result.name`.
    fn namespace(&mut self, node: Node) {
        let name = node
            .child_by_field_name("name")
            .filter(|n| n.kind() == "identifier")
            .map(|n| self.text(n).to_string());
        let index = name.as_deref().and_then(|name| self.symbol_at(node, name));
        let Some(index) = index else {
            self.children(node);
            return;
        };
        self.out.symbols[index].parent_index = self.defs.last().map(|(i, _)| *i);
        self.defs.push((index, DefKind::Namespace));
        if let Some(body) = node.child_by_field_name("body") {
            self.scoped(body);
        }
        self.defs.pop();
    }

    fn heritage(&mut self, clause: Node, child_index: usize, child_name: &str) {
        let mut cursor = clause.walk();
        let parts: Vec<Node> = clause.named_children(&mut cursor).collect();
        let record = |walker: &mut Self, parent: TypeExpr, kind: HeritageKind| {
            if parent.is_unknown() {
                return;
            }
            walker.out.heritage.push(ParsedHeritage {
                module: Vec::new(),
                child: TypeExpr::named(child_name),
                child_index: Some(child_index),
                parent,
                kind,
                type_params: Vec::new(),
                assoc_types: Vec::new(),
            });
        };
        if clause.kind() == "extends_type_clause" {
            // interface A extends B, C
            for part in parts {
                let parent = self.ty(part);
                record(self, parent, HeritageKind::Extends);
            }
            return;
        }
        for part in parts {
            match part.kind() {
                "extends_clause" => {
                    let mut path = Vec::new();
                    if let Some(value) = part.child_by_field_name("value") {
                        self.type_path(value, &mut path);
                    }
                    let mut args = Vec::new();
                    if let Some(list) = part.child_by_field_name("type_arguments") {
                        let mut ac = list.walk();
                        for arg in list.named_children(&mut ac) {
                            args.push(self.ty(arg));
                        }
                    }
                    if !path.is_empty() {
                        record(self, TypeExpr::Named { path, args }, HeritageKind::Extends);
                    }
                }
                "implements_clause" => {
                    let mut ic = part.walk();
                    let types: Vec<Node> = part.named_children(&mut ic).collect();
                    for ty in types {
                        let parent = self.ty(ty);
                        record(self, parent, HeritageKind::Implements);
                    }
                }
                // JavaScript: `class A extends expression`
                _ => {
                    let mut path = Vec::new();
                    self.type_path(part, &mut path);
                    if !path.is_empty() && path.iter().all(|p| is_identifier(p)) {
                        record(
                            self,
                            TypeExpr::Named {
                                path,
                                args: Vec::new(),
                            },
                            HeritageKind::Extends,
                        );
                    }
                }
            }
        }
    }

    fn class_member(&mut self, member: Node, class: usize) {
        match member.kind() {
            "method_definition" => {
                let name = member
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string())
                    .unwrap_or_default();
                let symbol = self.symbol_at(member, &name);
                let is_static = self.has_token(member, "static");
                if let Some(symbol) = symbol {
                    if self.has_token(member, "get") {
                        self.out.symbols[symbol]
                            .decorators
                            .push("getter".to_string());
                    }
                    if self.has_token(member, "set") {
                        self.out.symbols[symbol]
                            .decorators
                            .push("setter".to_string());
                    }
                    if is_static {
                        self.out.symbols[symbol]
                            .decorators
                            .push("static".to_string());
                    }
                }
                self.function(member, symbol, !is_static, None, Some(class));
            }
            "public_field_definition" | "field_definition" => {
                self.decorators(member);
                let name_node = member
                    .child_by_field_name("name")
                    .or_else(|| member.child_by_field_name("property"));
                let Some(name_node) = name_node else {
                    self.children(member);
                    return;
                };
                let name = self.text(name_node).to_string();
                let declared = member.child_by_field_name("type").map(|t| self.ty(t));
                let value = member.child_by_field_name("value");
                let is_function = value.is_some_and(|v| {
                    matches!(
                        v.kind(),
                        "arrow_function"
                            | "function_expression"
                            | "function"
                            | "generator_function"
                    )
                });
                if let (true, Some(value)) = (is_function, value) {
                    // `handler = () => {…}`: a method written as a field.
                    let symbol = self.add_member_symbol(member, &name, class);
                    let source = declared.clone().map(ParamSource::Typed);
                    self.function(value, Some(symbol), true, source, Some(class));
                    if let Some(declared) = declared {
                        self.record_field(class, name, declared, true);
                    }
                    return;
                }
                let value_ty = value.map(|v| self.expr(v)).unwrap_or(TypeExpr::Unknown);
                match declared {
                    Some(declared) => self.record_field(class, name, declared, true),
                    None => self.record_field(class, name, value_ty, false),
                }
            }
            "method_signature" | "abstract_method_signature" => {
                // Overload signatures of a class method share the
                // implementation's symbol; only abstract ones stand alone.
                if member.kind() == "abstract_method_signature" {
                    let name = member
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default();
                    let symbol = self.add_member_symbol(member, &name, class);
                    self.signature(member, symbol);
                }
            }
            _ => self.children(member),
        }
    }

    /// A member the language parser does not record as a symbol: a field
    /// holding a function, an abstract method, an interface method.
    fn add_member_symbol(&mut self, node: Node, name: &str, owner: usize) -> usize {
        if let Some(existing) = self.symbol_at(node, name) {
            self.out.symbols[existing].parent_index = Some(owner);
            return existing;
        }
        let owner_name = self.out.symbols[owner].qualified_name.clone();
        let index = self.out.symbols.len();
        self.out.symbols.push(ParsedSymbol {
            name: name.to_string(),
            qualified_name: format!("{}.{}", owner_name, name),
            kind: SymbolKind::Method,
            line_start: Self::line(node),
            line_end: node.end_position().row as u32 + 1,
            is_exported: false,
            signature: first_line(self.text(node)),
            decorators: Vec::new(),
            parent_name: Some(owner_name),
            parent_index: Some(owner),
            facts: SymbolFacts::default(),
        });
        self.by_position
            .insert((Self::line(node), name.to_string()), index);
        index
    }

    /// Declared types of a bodiless method.
    fn signature(&mut self, node: Node, symbol: usize) {
        let own = self.type_params(node);
        self.generics.push(own);
        let mut facts = SymbolFacts {
            has_receiver: true,
            type_params: self.generics_in_scope(),
            declared_type: node.child_by_field_name("return_type").map(|t| self.ty(t)),
            ..SymbolFacts::default()
        };
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut cursor = params.walk();
            for param in params.named_children(&mut cursor) {
                facts.params.push(
                    param
                        .child_by_field_name("type")
                        .map(|t| self.ty(t))
                        .unwrap_or(TypeExpr::Unknown),
                );
            }
        }
        self.generics.pop();
        self.out.symbols[symbol].facts = facts;
    }

    fn interface(&mut self, node: Node) {
        let name = node
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string())
            .unwrap_or_default();
        let Some(index) = self.symbol_at(node, &name) else {
            return;
        };
        let generics = self.type_params(node);
        self.out.symbols[index].facts.type_args =
            generics.iter().map(|(n, _)| TypeExpr::named(n)).collect();
        self.out.symbols[index].facts.type_params = generics.clone();
        let mut cursor = node.walk();
        let clauses: Vec<Node> = node
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "extends_type_clause")
            .collect();
        self.generics.push(generics);
        for clause in clauses {
            self.heritage(clause, index, &name);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.object_type_members(body, index);
        }
        self.generics.pop();
    }

    /// Members of an interface body or an object type literal.
    fn object_type_members(&mut self, body: Node, owner: usize) {
        let mut cursor = body.walk();
        let members: Vec<Node> = body.named_children(&mut cursor).collect();
        for member in members {
            match member.kind() {
                "method_signature" => {
                    let name = member
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default();
                    let symbol = self.add_member_symbol(member, &name, owner);
                    self.signature(member, symbol);
                }
                "property_signature" => {
                    let Some(name) = member.child_by_field_name("name") else {
                        continue;
                    };
                    let name = self.text(name).to_string();
                    if let Some(ty) = member.child_by_field_name("type") {
                        let ty = self.ty(ty);
                        self.record_field(owner, name, ty, true);
                    }
                }
                _ => {}
            }
        }
    }

    fn type_alias(&mut self, node: Node) {
        let name = node
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string())
            .unwrap_or_default();
        let Some(index) = self.symbol_at(node, &name) else {
            return;
        };
        let generics = self.type_params(node);
        self.generics.push(generics.clone());
        if let Some(value) = node.child_by_field_name("value") {
            if value.kind() == "object_type" {
                // `type T = { … }` behaves like an interface.
                self.object_type_members(value, index);
            } else {
                self.out.symbols[index].facts.declared_type = Some(self.ty(value));
            }
        }
        self.generics.pop();
        self.out.symbols[index].facts.type_args =
            generics.iter().map(|(n, _)| TypeExpr::named(n)).collect();
        self.out.symbols[index].facts.type_params = generics;
    }

    /// A function, method or arrow function. `symbol` is its definition
    /// when it has one; anonymous functions belong to the enclosing one.
    fn function(
        &mut self,
        node: Node,
        symbol: Option<usize>,
        has_receiver: bool,
        param_source: Option<ParamSource>,
        class: Option<usize>,
    ) -> TypeExpr {
        let own_generics = self.type_params(node);
        self.generics.push(own_generics);
        let declared_return = node.child_by_field_name("return_type").map(|t| self.ty(t));
        let is_async = self.has_token(node, "async");

        let mut scope: HashMap<String, TypeExpr> = HashMap::new();
        let mut param_types: Vec<TypeExpr> = Vec::new();
        self.scopes.push(HashMap::new());
        let outer_caller = self.caller();
        let calls_before_params = self.out.calls.len();
        let params: Vec<Node> = match node.child_by_field_name("parameters") {
            Some(list) => {
                let mut cursor = list.walk();
                list.named_children(&mut cursor).collect()
            }
            // `x => …`
            None => node.child_by_field_name("parameter").into_iter().collect(),
        };
        for (position, param) in params.into_iter().enumerate() {
            // `@Inject(TOKEN) db: Db`: a parameter's decorators are the
            // function's.
            self.decorators(param);
            let (pattern, annotation, default) = match param.kind() {
                "required_parameter" | "optional_parameter" => (
                    param.child_by_field_name("pattern"),
                    param.child_by_field_name("type"),
                    param.child_by_field_name("value"),
                ),
                "assignment_pattern" => (
                    param.child_by_field_name("left"),
                    None,
                    param.child_by_field_name("right"),
                ),
                _ => (Some(param), None, None),
            };
            let declared = annotation.map(|t| self.ty(t));
            let default_ty = default.map(|d| self.expr(d));
            let ty = match (declared, default_ty, &param_source) {
                (Some(declared), _, _) => declared,
                (None, Some(default), _) if !default.is_unknown() => default,
                (None, _, Some(source)) => callback_param(source, position),
                _ => TypeExpr::Unknown,
            };
            param_types.push(ty.clone());
            let Some(pattern) = pattern else { continue };
            // `constructor(private db: Db)` declares a field.
            let is_property = self.has_token(param, "accessibility_modifier")
                || self.has_token(param, "readonly")
                || {
                    let mut cursor = param.walk();
                    let found = param.children(&mut cursor).any(|c| {
                        matches!(c.kind(), "accessibility_modifier" | "override_modifier")
                    });
                    found
                };
            if is_property && pattern.kind() == "identifier" {
                if let Some(class) = class {
                    let name = self.text(pattern).to_string();
                    self.record_field(class, name, ty.clone(), true);
                }
            }
            let inner = if pattern.kind() == "rest_pattern" {
                pattern.named_child(0)
            } else {
                Some(pattern)
            };
            if let Some(inner) = inner {
                // Bind into the function's own scope, not a module fact.
                let saved = std::mem::take(&mut self.scopes);
                self.scopes = vec![HashMap::new(), HashMap::new()];
                self.bind(inner, ty);
                if let Some(bound) = self.scopes.pop() {
                    scope.extend(bound);
                }
                self.scopes = saved;
            }
        }
        self.scopes.pop();

        if let Some(symbol) = symbol {
            let facts = &mut self.out.symbols[symbol].facts;
            facts.has_receiver = has_receiver;
            facts.params = param_types;
            facts.declared_type = declared_return.clone();
            let generics = self.generics_in_scope();
            self.out.symbols[symbol].facts.type_params = generics;
            if self.out.symbols[symbol].parent_index.is_none() {
                self.out.symbols[symbol].parent_index = self.defs.last().map(|(i, _)| *i);
            }
            // A default value runs when the function is called: the calls
            // in it are this function's.
            let own_name = self.out.symbols[symbol].qualified_name.clone();
            for call in &mut self.out.calls[calls_before_params..] {
                if call.caller_index == outer_caller {
                    call.caller_index = Some(symbol);
                    call.caller_name = own_name.clone();
                }
            }
            self.defs.push((symbol, DefKind::Function));
        }
        self.scopes.push(scope);
        self.returns.push(Vec::new());
        self.return_owners.push(symbol);
        self.return_types.push(declared_return.clone());

        let mut body_ty = TypeExpr::Unknown;
        if let Some(body) = node.child_by_field_name("body") {
            if body.kind() == "statement_block" {
                self.children(body);
            } else {
                // Expression body: the value is the return value.
                body_ty = self.returned(body);
            }
        }

        self.return_types.pop();
        self.return_owners.pop();
        let mut returns = self.returns.pop().unwrap_or_default();
        self.scopes.pop();
        if symbol.is_some() {
            self.defs.pop();
        }
        self.generics.pop();

        if !body_ty.is_unknown() {
            returns.push(body_ty);
        }
        let inferred = union_of(returns);
        let result = match declared_return {
            Some(declared) => declared,
            None if inferred.is_unknown() => TypeExpr::Unknown,
            None if is_async => TypeExpr::Named {
                path: vec!["Promise".to_string()],
                args: vec![inferred],
            },
            None => inferred,
        };
        if let Some(symbol) = symbol {
            if self.out.symbols[symbol].facts.declared_type.is_none()
                && !result.is_unknown()
                && result.depth() <= MAX_TYPE_DEPTH
            {
                self.out.symbols[symbol].facts.declared_type = Some(result.clone());
            }
        }
        result
    }

    /// A returned expression. A function returned from a function with a
    /// declared return type takes its parameter types from that type.
    fn returned(&mut self, value: Node) -> TypeExpr {
        let inner = unwrap(value);
        if matches!(
            inner.kind(),
            "arrow_function" | "function_expression" | "function" | "generator_function"
        ) {
            let source = self
                .return_types
                .last()
                .cloned()
                .flatten()
                .map(ParamSource::Typed);
            let class = self.enclosing_class();
            let name = inner
                .child_by_field_name("name")
                .map(|n| self.text(n).to_string())
                .unwrap_or_default();
            let symbol = self.symbol_at(inner, &name);
            self.function(inner, symbol, false, source, class);
            return TypeExpr::Unknown;
        }
        let ty = self.expr(value);
        if ty.is_unknown() && inner.kind() == "object" {
            let fields = std::mem::take(&mut self.object_fields);
            return self.returned_object(fields);
        }
        ty
    }

    /// A function that returns an object literal (`return { save() {…} }`,
    /// `return { service, repo }`) returns a value whose members are the
    /// object's: its methods (recorded as `createStore.save`) and what its
    /// other properties hold (recorded as fields of the function). It is
    /// typed by the function's name, as a class is, so
    /// `createStore().save()` reaches `createStore.save`. Only the
    /// function's own `return` counts, not one of a callback inside it.
    fn returned_object(&mut self, fields: Vec<(String, TypeExpr)>) -> TypeExpr {
        let Some(&(index, DefKind::Function)) = self.defs.last() else {
            return TypeExpr::Unknown;
        };
        if self.return_owners.last() != Some(&Some(index)) {
            return TypeExpr::Unknown;
        }
        let function = &self.out.symbols[index];
        let (name, prefix) = (
            function.name.clone(),
            format!("{}.", function.qualified_name),
        );
        let has_methods = self.out.symbols.iter().any(|s| {
            s.kind == SymbolKind::Method
                && s.qualified_name.starts_with(&prefix)
                && !s.qualified_name[prefix.len()..].contains('.')
        });
        for (field, ty) in fields {
            let known = self
                .out
                .fields
                .iter()
                .any(|f| f.owner_index == Some(index) && f.name == field);
            if known || ty.depth() > MAX_TYPE_DEPTH {
                continue;
            }
            self.out.fields.push(ParsedField {
                module: Vec::new(),
                owner: vec![name.clone()],
                owner_index: Some(index),
                name: field,
                ty,
                kind: FieldKind::Inferred,
            });
        }
        let has_fields = self.out.fields.iter().any(|f| f.owner_index == Some(index));
        if has_methods || has_fields {
            TypeExpr::named(&name)
        } else {
            TypeExpr::Unknown
        }
    }

    fn variable_declarator(&mut self, node: Node) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let declared = node.child_by_field_name("type").map(|t| self.ty(t));
        let value = node.child_by_field_name("value");
        let function_value = value.map(unwrap).filter(|v| {
            matches!(
                v.kind(),
                "arrow_function" | "function_expression" | "function" | "generator_function"
            )
        });
        if let (Some(function), "identifier") = (function_value, name.kind()) {
            let text = self.text(name).to_string();
            let symbol = self.symbol_at(node, &text);
            let source = declared.clone().map(ParamSource::Typed);
            let class = self.enclosing_class();
            self.function(function, symbol, false, source, class);
            if symbol.is_some() && !self.reassigned(node, &text) {
                // The name is a definition, not a variable.
                if let Some(scope) = self.scopes.last_mut() {
                    scope.remove(&text);
                }
                return;
            }
            // A `let` given another function later holds whichever it was
            // given last: what it is declared as, if anything.
            self.bind(name, declared.unwrap_or(TypeExpr::Unknown));
            return;
        }
        let value_ty = value.map(|v| self.expr(v)).unwrap_or(TypeExpr::Unknown);
        // `const x = require("./m")`
        if let Some(module) = value.and_then(|v| self.require_source(v)) {
            match name.kind() {
                "identifier" => {
                    let local = self.text(name).to_string();
                    self.push_binding(local, vec![module], BindingKind::Module, false);
                    return;
                }
                "object_pattern" => {
                    let mut cursor = name.walk();
                    let parts: Vec<Node> = name.named_children(&mut cursor).collect();
                    for part in parts {
                        let (original, local) = match part.kind() {
                            "shorthand_property_identifier_pattern" => {
                                (self.text(part).to_string(), self.text(part).to_string())
                            }
                            "pair_pattern" => (
                                part.child_by_field_name("key")
                                    .map(|k| self.text(k).to_string())
                                    .unwrap_or_default(),
                                part.child_by_field_name("value")
                                    .map(|v| self.text(v).to_string())
                                    .unwrap_or_default(),
                            ),
                            _ => continue,
                        };
                        self.push_binding(
                            local,
                            vec![module.clone(), original],
                            BindingKind::Item,
                            false,
                        );
                    }
                    return;
                }
                _ => {}
            }
        }
        self.bind(name, declared.unwrap_or(value_ty));
    }

    /// Is the `let` or `var` that `declarator` declares assigned again in
    /// the block that declares it? A `const` cannot be.
    fn reassigned(&self, declarator: Node, name: &str) -> bool {
        // Past this many nodes the block is not searched: a generated file.
        const MAX_NODES: usize = 100_000;
        let Some(declaration) = declarator.parent() else {
            return false;
        };
        if declaration
            .child(0)
            .is_some_and(|k| self.text(k) == "const")
        {
            return false;
        }
        let Some(block) = declaration.parent() else {
            return false;
        };
        let mut pending = vec![block];
        let mut seen = 0;
        while let Some(node) = pending.pop() {
            seen += 1;
            if seen > MAX_NODES {
                return false;
            }
            if matches!(
                node.kind(),
                "assignment_expression" | "augmented_assignment_expression"
            ) && node
                .child_by_field_name("left")
                .is_some_and(|left| left.kind() == "identifier" && self.text(left) == name)
            {
                return true;
            }
            let mut cursor = node.walk();
            pending.extend(node.named_children(&mut cursor));
        }
        false
    }

    /// What `module.exports` or one of its properties is assigned, recorded
    /// as [`BindingKind::Export`] bindings. Anywhere in the file: an export
    /// replaced under a condition has more than one value.
    fn commonjs_export(&mut self, left: Node, right: Node) {
        let left = unwrap(left);
        if left.kind() != "member_expression" {
            return;
        }
        let (Some(object), Some(property)) = (
            left.child_by_field_name("object"),
            left.child_by_field_name("property"),
        ) else {
            return;
        };
        let object = unwrap(object);
        let property = self.text(property).to_string();
        // `module` and `exports` are the module's own unless a local
        // declaration hides them.
        let is_module_object = |walker: &Self, node: Node, name: &str| {
            node.kind() == "identifier"
                && walker.text(node) == name
                && walker.lookup(name).is_none()
        };
        let whole = is_module_object(self, object, "module") && property == "exports";
        let named = if object.kind() == "member_expression" {
            let inner_object = object.child_by_field_name("object");
            let inner_property = object.child_by_field_name("property");
            match (inner_object, inner_property) {
                (Some(o), Some(p))
                    if is_module_object(self, o, "module") && self.text(p) == "exports" =>
                {
                    Some(property.clone())
                }
                _ => None,
            }
        } else if is_module_object(self, object, "exports") {
            Some(property.clone())
        } else {
            None
        };
        if whole {
            let right = unwrap(right);
            if right.kind() == "object" {
                // The module is a namespace of the object's properties.
                let mut cursor = right.walk();
                let members: Vec<Node> = right.named_children(&mut cursor).collect();
                for member in members {
                    match member.kind() {
                        "shorthand_property_identifier" => {
                            let name = self.text(member).to_string();
                            let target = vec![String::new(), name.clone()];
                            self.push_binding(name, target, BindingKind::Export, true);
                        }
                        "pair" => {
                            let Some(key) = member.child_by_field_name("key") else {
                                continue;
                            };
                            if !matches!(key.kind(), "property_identifier" | "string") {
                                continue;
                            }
                            let name = self
                                .text(key)
                                .trim_matches(|c| c == '"' || c == '\'')
                                .to_string();
                            let target = member
                                .child_by_field_name("value")
                                .map(|v| self.export_value(v))
                                .unwrap_or_default();
                            self.push_binding(name, target, BindingKind::Export, true);
                        }
                        "method_definition" => {
                            if let Some(key) = member.child_by_field_name("name") {
                                let name = self.text(key).to_string();
                                self.push_binding(name, Vec::new(), BindingKind::Export, true);
                            }
                        }
                        _ => {}
                    }
                }
                return;
            }
            let target = self.export_value(right);
            self.push_binding(
                crate::parse::types::COMMONJS_MODULE.to_string(),
                target,
                BindingKind::Export,
                true,
            );
        } else if let Some(name) = named {
            let target = self.export_value(right);
            self.push_binding(name, target, BindingKind::Export, true);
        }
    }

    /// The target of an exported value: a name of this file, a required
    /// module, or nothing that can be followed.
    fn export_value(&self, value: Node) -> Vec<String> {
        let value = unwrap(value);
        if value.kind() == "identifier" && self.lookup_local(self.text(value)).is_none() {
            return vec![String::new(), self.text(value).to_string()];
        }
        match self.require_source(value) {
            Some(module) => vec![module],
            None => Vec::new(),
        }
    }

    /// The module a value loads whole: `require("./m")`, or `await
    /// import("./m")`, which binds what a static import would (`const { a }
    /// = await import("./m")` takes `a` as `import { a }` does).
    fn require_source(&self, value: Node) -> Option<String> {
        let mut value = unwrap(value);
        let awaited = value.kind() == "await_expression";
        if awaited {
            value = unwrap(value.named_child(0)?);
        }
        if value.kind() != "call_expression" {
            return None;
        }
        let function = value.child_by_field_name("function")?;
        let loads = match function.kind() {
            "import" => awaited,
            _ => self.text(function) == "require",
        };
        if !loads {
            return None;
        }
        let argument = value.child_by_field_name("arguments")?.named_child(0)?;
        if argument.kind() != "string" {
            return None;
        }
        Some(
            self.text(argument)
                .trim_matches(|c| c == '"' || c == '\'' || c == '`')
                .to_string(),
        )
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn caller(&self) -> Option<usize> {
        self.defs.last().map(|(i, _)| *i).or(self.module_index)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_call(
        &mut self,
        name_node: Node,
        callee_name: String,
        form: CallForm,
        receiver: Option<String>,
        receiver_type: Option<TypeExpr>,
        arg_count: u32,
    ) {
        let position = name_node.start_position();
        let caller_index = self.caller();
        let caller_name = caller_index
            .map(|i| self.out.symbols[i].qualified_name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        self.out.calls.push(ParsedCall {
            caller_name,
            callee_name,
            line: position.row as u32 + 1,
            col: Some(position.column as u32),
            form,
            qualifier: None,
            receiver: receiver.map(|r| truncate(&r, 120)),
            receiver_type: receiver_type.filter(|t| t.depth() <= MAX_TYPE_DEPTH),
            caller_index,
            module: Vec::new(),
            arg_count: Some(arg_count),
        });
    }

    /// The class a call is given as its first argument, of at most two
    /// (`get(UserService)`, `get(UserService, { strict: false })`): a name
    /// written as a class is, that is not a local value.
    fn class_argument(&self, args: Option<Node>) -> Option<String> {
        let args = args?;
        let mut cursor = args.walk();
        let list: Vec<Node> = args
            .named_children(&mut cursor)
            .filter(|a| a.kind() != "comment")
            .collect();
        if list.is_empty() || list.len() > 2 || list[0].kind() != "identifier" {
            return None;
        }
        let name = self.text(list[0]);
        let class_like = name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && name.chars().any(|c| c.is_ascii_lowercase());
        (class_like && self.lookup(name).is_none()).then(|| name.to_string())
    }

    /// What a mocking library's factory call stands for: the type argument
    /// (`mock<Repo>()`, `createMock<Repo>()`), the class it is given
    /// (`mock(Repo)`), or the value it wraps (`instance(repo)`,
    /// `instance(mock(Repo))`). Read without visiting anything again.
    fn mocked_type(&self, call: Node, args: Option<Node>) -> Option<TypeExpr> {
        if let Some(list) = call.child_by_field_name("type_arguments") {
            let mut cursor = list.walk();
            let first = list
                .named_children(&mut cursor)
                .find(|a| a.kind() != "comment")?;
            return Some(self.ty(first));
        }
        let args = args?;
        let mut cursor = args.walk();
        let first = args
            .named_children(&mut cursor)
            .find(|a| a.kind() != "comment")?;
        let first = unwrap(first);
        match first.kind() {
            "identifier" => {
                let name = self.text(first);
                if let Some(local) = self.lookup(name) {
                    return Some(local.clone());
                }
                let class_like = name.chars().next().is_some_and(|c| c.is_ascii_uppercase());
                class_like.then(|| TypeExpr::Named {
                    path: vec![name.to_string()],
                    args: Vec::new(),
                })
            }
            "call_expression" => {
                let function = first.child_by_field_name("function")?;
                let name = self.text(function);
                if function.kind() != "identifier"
                    || self.lookup(name).is_some()
                    || !MOCK_FACTORIES.contains(&name)
                {
                    return None;
                }
                let inner = self.mocked_type(first, first.child_by_field_name("arguments"))?;
                Some(mock_record(name.to_string(), inner))
            }
            _ => None,
        }
    }

    /// `vi.spyOn(service, "save")` watches `service.save`: the test that
    /// spies on a method depends on it as one that calls it does, and it is
    /// recorded as a call of it. `X.prototype` stands for any instance of
    /// `X`.
    fn spied_method(&mut self, args: Option<Node>) {
        let Some(args) = args else { return };
        let mut cursor = args.walk();
        let list: Vec<Node> = args
            .named_children(&mut cursor)
            .filter(|a| a.kind() != "comment")
            .collect();
        let [object, method, ..] = list.as_slice() else {
            return;
        };
        if method.kind() != "string" {
            return;
        }
        let method_name = self
            .text(*method)
            .trim_matches(|c| c == '"' || c == '\'')
            .to_string();
        if method_name.is_empty() {
            return;
        }
        let object = unwrap(*object);
        let prototype_of = (object.kind() == "member_expression")
            .then(|| {
                let base = object.child_by_field_name("object")?;
                let property = object.child_by_field_name("property")?;
                (self.text(property) == "prototype" && base.kind() == "identifier")
                    .then(|| self.text(base).to_string())
            })
            .flatten();
        let receiver_ty = match (&prototype_of, object.kind()) {
            (Some(class), _) => TypeExpr::Named {
                path: vec![class.clone()],
                args: Vec::new(),
            },
            (None, "identifier" | "this" | "member_expression") => self.expr(object),
            _ => return,
        };
        let receiver = self.text(object).to_string();
        self.emit_call(
            *method,
            format!("{receiver}.{method_name}"),
            CallForm::Method,
            Some(receiver),
            Some(receiver_ty),
            0,
        );
    }

    /// Walk call arguments. Function arguments take untyped parameter types
    /// from the callee's signature.
    fn arguments(&mut self, args: Option<Node>, callee: Option<&TypeExpr>) -> u32 {
        let Some(args) = args else { return 0 };
        if args.kind() != "arguments" {
            self.expr(args);
            return 1;
        }
        let mut cursor = args.walk();
        let list: Vec<Node> = args
            .named_children(&mut cursor)
            .filter(|a| a.kind() != "comment")
            .collect();
        let count = list.len() as u32;
        for (position, arg) in list.into_iter().enumerate() {
            let inner = unwrap(arg);
            if matches!(
                inner.kind(),
                "arrow_function" | "function_expression" | "function" | "generator_function"
            ) {
                let source = callee.map(|callee| ParamSource::Argument {
                    callee: callee.clone(),
                    position,
                });
                let class = self.enclosing_class();
                let symbol = self.test_callbacks.remove(&inner.id()).map(|symbol| {
                    self.out.symbols.push(symbol);
                    self.out.symbols.len() - 1
                });
                self.function(inner, symbol, false, source, class);
            } else {
                self.expr(arg);
            }
        }
        count
    }

    fn call(&mut self, node: Node) -> TypeExpr {
        let Some(function) = node.child_by_field_name("function") else {
            return TypeExpr::Unknown;
        };
        if let Some((callback, symbol)) = self.test_declaration(node) {
            self.test_callbacks.insert(callback.id(), symbol);
        }
        let args = node.child_by_field_name("arguments");
        // `await a.b<T>(x)` parses with the await inside the callee.
        let (function, awaited) = if function.kind() == "await_expression" {
            match function.named_child(0) {
                Some(inner) => (inner, true),
                None => (function, false),
            }
        } else {
            (function, false)
        };
        let function = unwrap(function);
        self.module_load(function, args, Self::line(node));
        let result = match function.kind() {
            "identifier" => {
                let name = self.text(function).to_string();
                let local = self.lookup(&name).cloned();
                let callee = local.clone().unwrap_or_else(|| TypeExpr::Item {
                    path: vec![name.clone()],
                });
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, Some(&callee));
                self.emit_call(
                    function,
                    name.clone(),
                    CallForm::Free,
                    None,
                    local.clone(),
                    arg_count,
                );
                self.reorder(before);
                let mocked = (local.is_none() && MOCK_FACTORIES.contains(&name.as_str()))
                    .then(|| self.mocked_type(node, args))
                    .flatten();
                match (local, mocked) {
                    (Some(held), _) => call_value(held),
                    (None, Some(mocked)) => mock_record(name, mocked),
                    (None, None) => TypeExpr::Call {
                        form: CallForm::Free,
                        name,
                        qualifier: Vec::new(),
                        receiver: None,
                    },
                }
            }
            "member_expression" => {
                let (Some(object), Some(property)) = (
                    function.child_by_field_name("object"),
                    function.child_by_field_name("property"),
                ) else {
                    return TypeExpr::Unknown;
                };
                let receiver_ty = self.expr(object);
                let name = self.text(property).to_string();
                let callee = TypeExpr::Field {
                    base: Box::new(receiver_ty.clone()),
                    name: name.clone(),
                };
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, Some(&callee));
                let written: String = self.text(function).split_whitespace().collect();
                self.emit_call(
                    property,
                    written,
                    CallForm::Method,
                    Some(self.text(object).to_string()),
                    Some(receiver_ty.clone()),
                    arg_count,
                );
                // A test's spy names the method it watches.
                if name == "spyOn" && matches!(self.text(object), "vi" | "jest") {
                    self.spied_method(args);
                }
                self.reorder(before);
                // A dependency-injection container hands back an instance
                // of the class it is given: `module.get(UserService)`,
                // `moduleRef.resolve(UserService)`, `TestBed.inject(Store)`.
                let injected = match name.as_str() {
                    "get" | "resolve" | "inject" => self.class_argument(args),
                    _ => None,
                };
                match injected {
                    Some(class) => TypeExpr::Named {
                        path: vec![class],
                        args: Vec::new(),
                    },
                    None => TypeExpr::Call {
                        form: CallForm::Method,
                        name,
                        qualifier: Vec::new(),
                        receiver: Some(Box::new(receiver_ty)),
                    },
                }
            }
            "super" => {
                // `super(…)` runs the parent's constructor.
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, None);
                self.emit_call(
                    function,
                    "super".to_string(),
                    CallForm::New,
                    None,
                    Some(TypeExpr::named("#super")),
                    arg_count,
                );
                self.reorder(before);
                TypeExpr::Unknown
            }
            _ => {
                let held = self.expr(function);
                self.arguments(args, Some(&held));
                call_value(held)
            }
        };
        if awaited {
            awaited_type(result)
        } else {
            result
        }
    }

    /// A test declaration, `it("adds", () => …)` in any of its forms, at
    /// module level or inside another: the function that runs the test, and
    /// the symbol it gets, named by the test's name.
    fn test_declaration<'t>(&self, call: Node<'t>) -> Option<(Node<'t>, ParsedSymbol)> {
        let parent = self.defs.last().map(|(index, _)| *index);
        if let Some(parent) = parent {
            if !self.out.symbols[parent]
                .decorators
                .iter()
                .any(|d| d == TEST_CALLBACK)
            {
                return None;
            }
        }
        let mut callee = unwrap(call.child_by_field_name("function")?);
        loop {
            match callee.kind() {
                "identifier" if TEST_DECLARERS.contains(&self.text(callee)) => break,
                "member_expression" => {
                    let property = self.text(callee.child_by_field_name("property")?);
                    if !TEST_MODIFIERS.contains(&property) {
                        return None;
                    }
                    callee = unwrap(callee.child_by_field_name("object")?);
                }
                "call_expression" => {
                    let inner = unwrap(callee.child_by_field_name("function")?);
                    let property = match inner.kind() {
                        "member_expression" => inner.child_by_field_name("property")?,
                        _ => return None,
                    };
                    if !TEST_TABLES.contains(&self.text(property)) {
                        return None;
                    }
                    callee = inner;
                }
                _ => return None,
            }
        }
        let args = call.child_by_field_name("arguments")?;
        if args.kind() != "arguments" {
            return None;
        }
        let mut cursor = args.walk();
        let list: Vec<Node> = args
            .named_children(&mut cursor)
            .filter(|a| a.kind() != "comment")
            .collect();
        let (first, rest) = list.split_first()?;
        let callback = rest.iter().map(|a| unwrap(*a)).find(|a| {
            matches!(
                a.kind(),
                "arrow_function" | "function_expression" | "function" | "generator_function"
            )
        })?;
        let name = test_name(*first, self.text(*first));
        let parent_name = parent.map(|p| self.out.symbols[p].qualified_name.clone());
        let qualified_name = match &parent_name {
            Some(outer) => format!("{outer} > {name}"),
            None => name.clone(),
        };
        let symbol = ParsedSymbol {
            name,
            qualified_name,
            kind: SymbolKind::Function,
            line_start: Self::line(call),
            line_end: call.end_position().row as u32 + 1,
            is_exported: false,
            signature: first_line(self.text(call)),
            decorators: vec![TEST_CALLBACK.to_string()],
            parent_name,
            parent_index: parent,
            facts: SymbolFacts::default(),
        };
        Some((callback, symbol))
    }

    /// Keep calls in source order: a call's own row comes before the rows
    /// of calls nested in its arguments.
    fn reorder(&mut self, before: usize) {
        if let Some(call) = self.out.calls.pop() {
            self.out.calls.insert(before, call);
        }
    }

    fn new_expression(&mut self, node: Node) -> TypeExpr {
        let Some(constructor) = node.child_by_field_name("constructor") else {
            return TypeExpr::Unknown;
        };
        let args = node.child_by_field_name("arguments");
        let mut type_args = Vec::new();
        if let Some(list) = node.child_by_field_name("type_arguments") {
            let mut cursor = list.walk();
            for arg in list.named_children(&mut cursor) {
                type_args.push(self.ty(arg));
            }
        }
        let constructor = unwrap(constructor);
        match constructor.kind() {
            "identifier" => {
                let name = self.text(constructor).to_string();
                let local = self.lookup(&name).cloned();
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, None);
                self.emit_call(
                    constructor,
                    name.clone(),
                    CallForm::New,
                    None,
                    local.clone(),
                    arg_count,
                );
                self.reorder(before);
                match local {
                    Some(held) => call_value(held),
                    None => TypeExpr::Named {
                        path: vec![name],
                        args: type_args,
                    },
                }
            }
            "member_expression" => {
                let (Some(object), Some(property)) = (
                    constructor.child_by_field_name("object"),
                    constructor.child_by_field_name("property"),
                ) else {
                    return TypeExpr::Unknown;
                };
                let receiver_ty = self.expr(object);
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, None);
                let written: String = self.text(constructor).split_whitespace().collect();
                self.emit_call(
                    property,
                    written,
                    CallForm::New,
                    Some(self.text(object).to_string()),
                    Some(TypeExpr::Field {
                        base: Box::new(receiver_ty.clone()),
                        name: self.text(property).to_string(),
                    }),
                    arg_count,
                );
                self.reorder(before);
                let mut path = Vec::new();
                self.type_path(constructor, &mut path);
                if path.iter().all(|p| is_identifier(p)) {
                    TypeExpr::Named {
                        path,
                        args: type_args,
                    }
                } else {
                    TypeExpr::Unknown
                }
            }
            _ => {
                self.expr(constructor);
                self.arguments(args, None);
                TypeExpr::Unknown
            }
        }
    }

    // ------------------------------------------------------------------
    // Statements and expressions
    // ------------------------------------------------------------------

    fn children(&mut self, node: Node) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            self.visit(child);
        }
    }

    fn scoped(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        self.children(node);
        self.scopes.pop();
    }

    /// Statements and declarations.
    fn visit(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "import_statement" => self.import(node),
            "export_statement" => self.export(node),
            "function_declaration" | "generator_function_declaration" => {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string())
                    .unwrap_or_default();
                let symbol = self.symbol_at(node, &name);
                if symbol.is_some() {
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.remove(&name);
                    }
                }
                let class = self.enclosing_class();
                self.function(node, symbol, false, None, class);
            }
            "class_declaration" | "abstract_class_declaration" | "class" => self.class(node),
            "internal_module" => self.namespace(node),
            "interface_declaration" => self.interface(node),
            "type_alias_declaration" => self.type_alias(node),
            "enum_declaration"
            | "function_signature"
            | "ambient_declaration"
            | "comment"
            | "empty_statement"
            | "debugger_statement" => {}
            "lexical_declaration" | "variable_declaration" => {
                let mut cursor = node.walk();
                let declarators: Vec<Node> = node
                    .named_children(&mut cursor)
                    .filter(|c| c.kind() == "variable_declarator")
                    .collect();
                for declarator in declarators {
                    self.variable_declarator(declarator);
                }
            }
            "return_statement" => {
                if let Some(value) = first_operand(node) {
                    let ty = self.returned(value);
                    if let Some(returns) = self.returns.last_mut() {
                        if !ty.is_unknown() && returns.len() < 4 && !returns.contains(&ty) {
                            returns.push(ty);
                        }
                    }
                }
            }
            "statement_block" | "class_static_block" | "switch_body" | "switch_case"
            | "switch_default" => self.scoped(node),
            "for_in_statement" => {
                self.scopes.push(HashMap::new());
                let iterated = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                let is_of = node
                    .child_by_field_name("operator")
                    .is_some_and(|op| self.text(op) == "of");
                if let Some(left) = node.child_by_field_name("left") {
                    let element = if is_of {
                        TypeExpr::Inner(Box::new(iterated))
                    } else {
                        TypeExpr::named("string")
                    };
                    self.bind(left, element);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body);
                }
                self.scopes.pop();
            }
            "if_statement" => {
                // `if (x instanceof C) { … }`: inside the block, `x` is a `C`.
                self.scopes.push(HashMap::new());
                let mut narrowed = Vec::new();
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.expr(condition);
                    self.instance_checks(condition, &mut narrowed);
                }
                self.scopes.push(narrowed.into_iter().collect());
                if let Some(consequence) = node.child_by_field_name("consequence") {
                    self.visit(consequence);
                }
                self.scopes.pop();
                if let Some(alternative) = node.child_by_field_name("alternative") {
                    self.visit(alternative);
                }
                self.scopes.pop();
            }
            "for_statement" | "while_statement" | "do_statement" | "else_clause"
            | "try_statement" | "catch_clause" | "finally_clause" | "switch_statement"
            | "labeled_statement" | "with_statement" => self.scoped(node),
            "expression_statement" | "throw_statement" => self.children_as_expressions(node),
            _ => return self.expr(node),
        }
        TypeExpr::Unknown
    }

    /// Collect `value instanceof Type` tests joined by `&&`, keyed by the
    /// tested expression as written.
    fn instance_checks(&self, condition: Node, out: &mut Vec<(String, TypeExpr)>) {
        let condition = unwrap(condition);
        if condition.kind() != "binary_expression" {
            return;
        }
        let operator = condition
            .child_by_field_name("operator")
            .map(|o| self.text(o))
            .unwrap_or_default();
        let (Some(left), Some(right)) = (
            condition.child_by_field_name("left"),
            condition.child_by_field_name("right"),
        ) else {
            return;
        };
        match operator {
            "&&" => {
                self.instance_checks(left, out);
                self.instance_checks(right, out);
            }
            "instanceof" => {
                let mut path = Vec::new();
                self.type_path(right, &mut path);
                if path.iter().all(|p| is_identifier(p)) && !path.is_empty() {
                    let key: String = self.text(unwrap(left)).split_whitespace().collect();
                    out.push((
                        key,
                        TypeExpr::Named {
                            path,
                            args: Vec::new(),
                        },
                    ));
                }
            }
            _ => {}
        }
    }

    fn children_as_expressions(&mut self, node: Node) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            self.expr(child);
        }
    }

    /// Walk an expression: emit the calls inside it and describe its type.
    fn expr(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "identifier" | "shorthand_property_identifier" => {
                let name = self.text(node);
                match self.lookup(name) {
                    Some(ty) => ty.clone(),
                    None => TypeExpr::Item {
                        path: vec![name.to_string()],
                    },
                }
            }
            "this" => TypeExpr::named("Self"),
            "super" => TypeExpr::named("#super"),
            "member_expression" => {
                let base = node
                    .child_by_field_name("object")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                let name = node
                    .child_by_field_name("property")
                    .map(|p| self.text(p).to_string())
                    .unwrap_or_default();
                // A member narrowed by `instanceof` in an enclosing `if`.
                let written: String = self.text(node).split_whitespace().collect();
                if let Some(narrowed) = self.lookup(&written) {
                    return narrowed.clone();
                }
                TypeExpr::Field {
                    base: Box::new(base),
                    name,
                }
            }
            "subscript_expression" => {
                let base = node
                    .child_by_field_name("object")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(index) = node.child_by_field_name("index") {
                    self.expr(index);
                }
                TypeExpr::Call {
                    form: CallForm::Method,
                    name: "#index".to_string(),
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(base)),
                }
            }
            "call_expression" => self.call(node),
            "new_expression" => self.new_expression(node),
            "await_expression" => {
                let inner = first_operand(node)
                    .map(|c| self.expr(c))
                    .unwrap_or(TypeExpr::Unknown);
                awaited_type(inner)
            }
            "parenthesized_expression" | "non_null_expression" => first_operand(node)
                .map(|c| self.expr(c))
                .unwrap_or(TypeExpr::Unknown),
            "as_expression" | "satisfies_expression" | "type_assertion" => {
                let mut cursor = node.walk();
                let parts: Vec<Node> = node.named_children(&mut cursor).collect();
                let mut value_ty = TypeExpr::Unknown;
                let mut asserted = TypeExpr::Unknown;
                for part in parts {
                    if is_type_node(part.kind()) {
                        asserted = self.ty(part);
                    } else if part.kind() != "type_arguments" {
                        value_ty = self.expr(part);
                    }
                }
                // `x as const`, `x as any` and `satisfies` keep the value's type.
                let keep_value = node.kind() == "satisfies_expression"
                    || matches!(&asserted, TypeExpr::Unknown)
                    || matches!(&asserted, TypeExpr::Named { path, .. } if path.len() == 1 && matches!(path[0].as_str(), "any" | "unknown" | "const" | "object"));
                if keep_value {
                    value_ty
                } else {
                    asserted
                }
            }
            "ternary_expression" => {
                // `e instanceof C ? e.f() : …`: in the first branch `e` is a `C`.
                let mut narrowed = Vec::new();
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.expr(condition);
                    self.instance_checks(condition, &mut narrowed);
                }
                let mut members = Vec::new();
                for field in ["consequence", "alternative"] {
                    if let Some(branch) = node.child_by_field_name(field) {
                        let scoped = field == "consequence" && !narrowed.is_empty();
                        if scoped {
                            self.scopes
                                .push(std::mem::take(&mut narrowed).into_iter().collect());
                        }
                        let ty = self.expr(branch);
                        if scoped {
                            self.scopes.pop();
                        }
                        if !ty.is_unknown() {
                            members.push(ty);
                        }
                    }
                }
                union_of(members)
            }
            "binary_expression" => {
                let operator = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                let left = node
                    .child_by_field_name("left")
                    .map(|l| self.expr(l))
                    .unwrap_or(TypeExpr::Unknown);
                // `e instanceof C && e.f()`: on the right, `e` is a `C`.
                let mut narrowed = Vec::new();
                if operator == "&&" {
                    if let Some(left) = node.child_by_field_name("left") {
                        self.instance_checks(left, &mut narrowed);
                    }
                }
                let scoped = !narrowed.is_empty();
                if scoped {
                    self.scopes.push(narrowed.into_iter().collect());
                }
                let right = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                if scoped {
                    self.scopes.pop();
                }
                match operator {
                    "||" | "??" => union_of(
                        [left, right]
                            .into_iter()
                            .filter(|t| !t.is_unknown())
                            .collect(),
                    ),
                    "&&" => right,
                    _ => TypeExpr::Unknown,
                }
            }
            "assignment_expression" => {
                if let (Some(left), Some(right)) = (
                    node.child_by_field_name("left"),
                    node.child_by_field_name("right"),
                ) {
                    self.commonjs_export(left, right);
                }
                let value = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(left) = node.child_by_field_name("left") {
                    // `this.name = value` declares a field of the class.
                    if left.kind() == "member_expression" {
                        let object = left.child_by_field_name("object");
                        let property = left.child_by_field_name("property");
                        if let (Some(object), Some(property), Some(class)) =
                            (object, property, self.enclosing_class())
                        {
                            if object.kind() == "this" {
                                let name = self.text(property).to_string();
                                let nothing = node
                                    .child_by_field_name("right")
                                    .map(unwrap)
                                    .is_some_and(|r| matches!(r.kind(), "null" | "undefined"));
                                if nothing {
                                    // `null` or `undefined` until set says
                                    // nothing about what is stored later.
                                } else if value.is_unknown() {
                                    self.unknown_fields.push((class, name));
                                } else {
                                    self.record_field(class, name, value.clone(), false);
                                }
                            } else {
                                self.expr(object);
                            }
                        }
                    } else if left.kind() != "identifier" {
                        self.expr(left);
                    } else if !value.is_unknown() && value.depth() <= MAX_TYPE_DEPTH {
                        // `service = new UserService()` gives a variable
                        // declared without a type (`let service;`) the type
                        // of what it holds: a test's `beforeEach` sets what
                        // the tests after it use.
                        let name = self.text(left).to_string();
                        let held = self
                            .scopes
                            .iter_mut()
                            .rev()
                            .find_map(|scope| scope.get_mut(&name));
                        if let Some(held) = held {
                            if held.is_unknown() {
                                *held = value.clone();
                            }
                        }
                    }
                }
                value
            }
            "arrow_function" | "function_expression" | "function" | "generator_function" => {
                let class = self.enclosing_class();
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string())
                    .unwrap_or_default();
                let symbol = self.symbol_at(node, &name).filter(|_| !name.is_empty());
                self.function(node, symbol, false, None, class);
                TypeExpr::Unknown
            }
            "object" => {
                // What each named property holds is kept for a function
                // that returns the object (see `returned_object`).
                let mut fields = Vec::new();
                let mut cursor = node.walk();
                let children: Vec<Node> = node.named_children(&mut cursor).collect();
                for child in children {
                    if is_type_node(child.kind()) {
                        continue;
                    }
                    let property = match child.kind() {
                        "shorthand_property_identifier" => {
                            Some((self.text(child).to_string(), child))
                        }
                        "pair" => match (
                            child.child_by_field_name("key"),
                            child.child_by_field_name("value"),
                        ) {
                            (Some(key), Some(value))
                                if matches!(key.kind(), "property_identifier" | "string")
                                    && !matches!(
                                        unwrap(value).kind(),
                                        "arrow_function"
                                            | "function_expression"
                                            | "function"
                                            | "generator_function"
                                    ) =>
                            {
                                let key = self.text(key).trim_matches(['"', '\'', '`']);
                                Some((key.to_string(), value))
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    match property {
                        Some((name, value)) => {
                            let ty = self.expr(value);
                            if !ty.is_unknown() {
                                fields.push((name, ty));
                            }
                        }
                        None => {
                            self.visit(child);
                        }
                    }
                }
                self.object_fields = fields;
                TypeExpr::Unknown
            }
            "array" => {
                let mut first = TypeExpr::Unknown;
                let mut cursor = node.walk();
                let items: Vec<Node> = node.named_children(&mut cursor).collect();
                for (i, item) in items.into_iter().enumerate() {
                    let ty = self.expr(item);
                    if i == 0 {
                        first = ty;
                    }
                }
                TypeExpr::Named {
                    path: vec!["Array".to_string()],
                    args: vec![first],
                }
            }
            "string" | "template_string" => {
                self.children_as_expressions(node);
                TypeExpr::named("string")
            }
            "number" => TypeExpr::named("number"),
            "class"
            | "class_declaration"
            | "function_declaration"
            | "lexical_declaration"
            | "variable_declaration"
            | "return_statement"
            | "statement_block"
            | "for_in_statement"
            | "for_statement"
            | "while_statement"
            | "do_statement"
            | "if_statement"
            | "try_statement"
            | "switch_statement"
            | "expression_statement"
            | "import_statement"
            | "export_statement"
            | "interface_declaration"
            | "type_alias_declaration"
            | "abstract_class_declaration"
            | "internal_module"
            | "throw_statement"
            | "labeled_statement"
            | "generator_function_declaration" => self.visit(node),
            "method_definition" => {
                // A method of an object literal.
                let class = self.enclosing_class();
                self.function(node, None, false, None, class);
                TypeExpr::Unknown
            }
            "type_annotation" | "type_arguments" | "type_parameters" | "comment" => {
                TypeExpr::Unknown
            }
            _ => {
                let mut cursor = node.walk();
                let children: Vec<Node> = node.named_children(&mut cursor).collect();
                for child in children {
                    if !is_type_node(child.kind()) {
                        self.visit(child);
                    }
                }
                TypeExpr::Unknown
            }
        }
    }
}

/// Free functions of mocking libraries whose result stands for a value of
/// the type they mock.
const MOCK_FACTORIES: &[&str] = &["mock", "mockDeep", "createMock", "instance", "spy"];

/// Marks a call recorded with the type it mocks (see [`mock_record`]).
pub(crate) const MOCK_MARK: &str = "#mock";

/// `name(…)` of a mocking library, holding the type it mocks. The resolver
/// reads it as that type only when `name` is imported from such a library;
/// otherwise it is the call it was.
fn mock_record(name: String, mocked: TypeExpr) -> TypeExpr {
    TypeExpr::Call {
        form: CallForm::Free,
        name,
        qualifier: vec![MOCK_MARK.to_string()],
        receiver: Some(Box::new(mocked)),
    }
}

/// The result of calling a value of the given type.
fn call_value(held: TypeExpr) -> TypeExpr {
    TypeExpr::Call {
        form: CallForm::Free,
        name: "#value".to_string(),
        qualifier: Vec::new(),
        receiver: Some(Box::new(held)),
    }
}

/// `await value`: the resolved value of a promise, or the value itself.
fn awaited_type(inner: TypeExpr) -> TypeExpr {
    TypeExpr::Call {
        form: CallForm::Method,
        name: "#await".to_string(),
        qualifier: Vec::new(),
        receiver: Some(Box::new(inner)),
    }
}

/// The type of an untyped parameter of a callback.
fn callback_param(source: &ParamSource, position: usize) -> TypeExpr {
    let (function_type, selector) = match source {
        ParamSource::Typed(ty) => (ty.clone(), "#self".to_string()),
        ParamSource::Argument { callee, position } => (callee.clone(), position.to_string()),
    };
    TypeExpr::Call {
        form: CallForm::Free,
        name: "#param".to_string(),
        qualifier: vec![selector, position.to_string()],
        receiver: Some(Box::new(function_type)),
    }
}

/// Peel wrappers that do not change what an expression is.
fn unwrap(mut node: Node) -> Node {
    loop {
        match node.kind() {
            "parenthesized_expression"
            | "non_null_expression"
            | "as_expression"
            | "satisfies_expression" => match first_operand(node) {
                Some(inner) => node = inner,
                None => return node,
            },
            _ => return node,
        }
    }
}

/// The first named child that is not a comment: `( // note\n <div /> )`
/// holds the element after the comment.
fn first_operand(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    let first = node
        .named_children(&mut cursor)
        .find(|c| c.kind() != "comment");
    first
}

fn is_type_node(kind: &str) -> bool {
    matches!(
        kind,
        "type_annotation"
            | "type_identifier"
            | "predefined_type"
            | "generic_type"
            | "nested_type_identifier"
            | "array_type"
            | "tuple_type"
            | "union_type"
            | "intersection_type"
            | "function_type"
            | "object_type"
            | "literal_type"
            | "parenthesized_type"
            | "type_query"
            | "conditional_type"
            | "lookup_type"
            | "mapped_type_clause"
            | "template_literal_type"
            | "readonly_type"
            | "this_type"
            | "index_type_query"
            | "type_arguments"
            | "type_parameters"
            | "type_predicate"
            | "constructor_type"
            | "infer_type"
            | "optional_type"
            | "rest_type"
    )
}

fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

fn union_of(mut members: Vec<TypeExpr>) -> TypeExpr {
    members.dedup();
    match members.len() {
        0 => TypeExpr::Unknown,
        1 => members.remove(0),
        _ => TypeExpr::Union(members),
    }
}

/// The name of a test as its declaration gives it: the text of a string,
/// or the expression as written.
fn test_name(node: Node, text: &str) -> String {
    let inner = match node.kind() {
        "string" => text.get(1..text.len().saturating_sub(1)).unwrap_or(text),
        "template_string" => text.trim_matches('`'),
        _ => text,
    };
    let name: String = inner.split_whitespace().collect::<Vec<_>>().join(" ");
    name.chars().take(MAX_TEST_NAME).collect()
}

/// Calls the language parser recorded by the name of their caller (JSX
/// elements) belong to the innermost test function around them, when the
/// caller it named is the module or holds that test function.
fn attribute_to_tests(out: &mut ParseResult) {
    let tests: Vec<usize> = (0..out.symbols.len())
        .filter(|&i| out.symbols[i].decorators.iter().any(|d| d == TEST_CALLBACK))
        .collect();
    if tests.is_empty() {
        return;
    }
    let symbols = &out.symbols;
    for call in out.calls.iter_mut().filter(|c| c.caller_index.is_none()) {
        let innermost = tests
            .iter()
            .copied()
            .filter(|&t| symbols[t].line_start <= call.line && call.line <= symbols[t].line_end)
            .min_by_key(|&t| symbols[t].line_end - symbols[t].line_start);
        let Some(test) = innermost else { continue };
        let holds_test = |s: &ParsedSymbol| {
            s.line_start <= symbols[test].line_start && symbols[test].line_end <= s.line_end
        };
        let named_outside = call.caller_name == "<module>"
            || symbols
                .iter()
                .filter(|s| s.name == call.caller_name || s.qualified_name == call.caller_name)
                .all(holds_test);
        if named_outside {
            call.caller_index = Some(test);
            call.caller_name = symbols[test].qualified_name.clone();
        }
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

fn truncate(text: &str, max: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// Element-callback methods, exposed for the resolver.
pub fn is_element_callback(name: &str) -> bool {
    ELEMENT_CALLBACKS.contains(&name)
}
