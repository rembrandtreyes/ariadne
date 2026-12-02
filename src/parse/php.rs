//! PHP: namespaces, `use` imports, classes and their members, and call
//! sites with what each receiver is as far as the syntax says.
//!
//! PHP resolves class names when it compiles a file: a name is relative to
//! the file's namespace unless an import or a leading `\` says otherwise.
//! The parser does that resolution itself, so every class name it records
//! is fully qualified (without the leading `\`):
//!
//! - classes, interfaces, traits and enums, named by their full name, with
//!   `extends` and `implements` as heritage and a trait `use` as a mixin;
//! - methods: `has_receiver` is false for a static method;
//!   `facts.declared_type` is the return type, declared or from
//!   `@return`; `facts.params` the declared parameter types;
//! - properties, promoted constructor parameters included, as fields with
//!   their declared or `@var` type;
//! - functions, named by their full name.
//!
//! A call records its form: `f()` is free (`qualifier` is the full name;
//! `module` is the namespace, when PHP falls back to the global function
//! of the same name), `$x->f()` a method call, `X::f()` a path, and
//! `new X` a `new`. Receiver types:
//!
//! - `Named[class]`: an instance of the class (`$this`, `new X`, a typed
//!   parameter or a variable every assignment of which agrees);
//! - `Named["static"]`: what `static` is: the class the call was made on;
//! - `Item[class]`: the class itself (`X::`, `self::`, `static::`);
//! - `Item["parent", class]`: the parent of `class` (`parent::`);
//! - `Field { base, name }`: a property of a value;
//! - `Call { … }`: what a method or function returns.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::types::{
    CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedCall, ParsedField,
    ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};
use crate::parse::LanguageParser;

pub struct PhpParser;

impl Default for PhpParser {
    fn default() -> Self {
        Self::new()
    }
}

impl PhpParser {
    pub fn new() -> Self {
        Self
    }
}

/// Type names that are not classes.
const SCALAR_TYPES: &[&str] = &[
    "int",
    "integer",
    "float",
    "double",
    "string",
    "bool",
    "boolean",
    "array",
    "iterable",
    "callable",
    "object",
    "mixed",
    "void",
    "null",
    "never",
    "false",
    "true",
    "resource",
    "numeric",
    "scalar",
    "list",
    "non-empty-string",
    "class-string",
    "positive-int",
    "negative-int",
    "non-empty-array",
    "non-empty-list",
    "array-key",
];

fn text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or_default()
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

/// Names imported by `use` in the current namespace, by kind.
#[derive(Debug, Clone, Default)]
struct Imports {
    /// Lowercased alias → full name.
    classes: HashMap<String, String>,
    functions: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct Ctx {
    /// Full name of the innermost class-like declaration.
    class_name: Option<String>,
    /// Full name of its parent class, if it has one.
    parent_name: Option<String>,
    /// The definition calls here belong to.
    caller: Option<usize>,
    /// Inside a static method or a static closure: no `$this`.
    is_static: bool,
}

/// Where a variable's value comes from.
#[derive(Clone)]
enum Source<'t> {
    Expr(Node<'t>),
    Type(TypeExpr),
    Unknown,
}

struct Walker<'s, 't> {
    src: &'s [u8],
    out: ParseResult,
    namespace: String,
    imports: Imports,
    /// Assignments to each variable of the function being walked; a
    /// closure or arrow function sees its own and what it captures.
    vars: Vec<HashMap<String, Vec<Source<'t>>>>,
    evaluating: Vec<String>,
}

impl<'s, 't> Walker<'s, 't> {
    fn text(&self, node: Node) -> &'s str {
        text(node, self.src)
    }

    // ----------------------------------------------------------------------
    // Names
    // ----------------------------------------------------------------------

    fn in_namespace(&self, name: &str) -> String {
        if self.namespace.is_empty() {
            name.to_string()
        } else {
            format!("{}\\{name}", self.namespace)
        }
    }

    /// The full name of a class name as written.
    fn class_name(&self, written: &str, ctx: &Ctx) -> Option<String> {
        let written = written.trim();
        if let Some(full) = written.strip_prefix('\\') {
            return Some(full.to_string());
        }
        match written.to_ascii_lowercase().as_str() {
            "self" | "static" => return ctx.class_name.clone(),
            "parent" => return ctx.parent_name.clone(),
            lower if SCALAR_TYPES.contains(&lower) => return None,
            _ => {}
        }
        let (first, rest) = match written.split_once('\\') {
            Some((first, rest)) => (first, Some(rest)),
            None => (written, None),
        };
        if first.eq_ignore_ascii_case("namespace") {
            return rest.map(|r| self.in_namespace(r));
        }
        let base = self
            .imports
            .classes
            .get(&first.to_ascii_lowercase())
            .cloned()
            .unwrap_or_else(|| self.in_namespace(first));
        Some(match rest {
            Some(rest) => format!("{base}\\{rest}"),
            None => base,
        })
    }

    /// A type as declared: `?Foo`, `Foo|null`, `self`, `static`.
    fn declared_type(&self, node: Node, ctx: &Ctx) -> Option<TypeExpr> {
        match node.kind() {
            "named_type" | "name" | "qualified_name" => {
                let written = self.text(node);
                if written.eq_ignore_ascii_case("static") {
                    return Some(TypeExpr::named("static"));
                }
                self.class_name(written, ctx).map(|c| TypeExpr::named(&c))
            }
            "optional_type" => named_children(node)
                .into_iter()
                .find_map(|child| self.declared_type(child, ctx)),
            // `A&B`: a value of both.
            "intersection_type" => {
                let mut types = Vec::new();
                for child in named_children(node) {
                    types.push(self.declared_type(child, ctx)?);
                }
                Some(TypeExpr::Bound(types))
            }
            "union_type" => {
                let mut types = Vec::new();
                for child in named_children(node) {
                    if self.text(child).eq_ignore_ascii_case("null") {
                        continue;
                    }
                    types.push(self.declared_type(child, ctx)?);
                }
                match types.len() {
                    0 => None,
                    1 => types.pop(),
                    _ => Some(TypeExpr::Union(types)),
                }
            }
            _ => None,
        }
    }

    /// A type written in a doc comment: `Foo`, `?Foo`, `Foo|null`, `static`.
    fn doc_type(&self, written: &str, ctx: &Ctx) -> Option<TypeExpr> {
        let mut types = Vec::new();
        for part in written.trim_start_matches('?').split('|') {
            let part = part.trim();
            if part.is_empty() || part.eq_ignore_ascii_case("null") {
                continue;
            }
            if part.eq_ignore_ascii_case("static") || part == "$this" {
                types.push(TypeExpr::named("static"));
                continue;
            }
            // Generics, arrays and shapes are not one class.
            if !part
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '\\')
            {
                return None;
            }
            types.push(TypeExpr::named(&self.class_name(part, ctx)?));
        }
        match types.len() {
            0 => None,
            1 => types.pop(),
            _ => Some(TypeExpr::Union(types)),
        }
    }

    /// The doc comment written just before a declaration.
    fn doc_comment(&self, node: Node) -> Option<&'s str> {
        let mut prev = node.prev_sibling();
        while let Some(p) = prev {
            match p.kind() {
                "comment" => {
                    let body = self.text(p);
                    return body.starts_with("/**").then_some(body);
                }
                "attribute_list" => prev = p.prev_sibling(),
                _ => return None,
            }
        }
        None
    }

    /// The type after a doc tag: `@return Foo` → `Foo`.
    fn doc_tag<'a>(comment: &'a str, tag: &str) -> Option<&'a str> {
        let at = comment.find(tag)?;
        let rest = &comment[at + tag.len()..];
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        rest.split_whitespace().next()
    }

    // ----------------------------------------------------------------------
    // Definitions
    // ----------------------------------------------------------------------

    fn push_symbol(
        &mut self,
        node: Node,
        name: String,
        qualified_name: String,
        kind: SymbolKind,
        parent: Option<usize>,
        facts: SymbolFacts,
    ) -> usize {
        let signature = self
            .text(node)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string();
        let lines = (
            node.start_position().row as u32 + 1,
            node.end_position().row as u32 + 1,
        );
        self.push_symbol_at(lines, signature, name, qualified_name, kind, parent, facts)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_symbol_at(
        &mut self,
        (line_start, line_end): (u32, u32),
        signature: String,
        name: String,
        qualified_name: String,
        kind: SymbolKind,
        parent: Option<usize>,
        facts: SymbolFacts,
    ) -> usize {
        self.out.symbols.push(ParsedSymbol {
            name,
            qualified_name,
            kind,
            line_start,
            line_end,
            is_exported: true,
            signature,
            decorators: Vec::new(),
            parent_name: parent.map(|p| self.out.symbols[p].qualified_name.clone()),
            parent_index: parent,
            facts,
        });
        self.out.symbols.len() - 1
    }

    /// `@method` and `@property` tags in a class's doc comment declare
    /// members that `__call` and `__get` provide.
    fn doc_members(&mut self, node: Node, class: usize, ctx: &Ctx) {
        let Some(comment) = self.doc_comment(node) else {
            return;
        };
        let first_line = match node.prev_sibling() {
            Some(c) if c.kind() == "comment" => c.start_position().row as u32 + 1,
            _ => return,
        };
        let class_name = ctx.class_name.clone().unwrap_or_default();
        for (offset, line) in comment.lines().enumerate() {
            let line = line.trim().trim_start_matches('*').trim();
            if let Some(rest) = line.strip_prefix("@method") {
                let Some(open) = rest.find('(') else { continue };
                let head: Vec<&str> = rest[..open].split_whitespace().collect();
                let Some((&name, before)) = head.split_last() else {
                    continue;
                };
                let is_static = before.first() == Some(&"static");
                let return_type = before
                    .iter()
                    .rev()
                    .find(|t| **t != "static")
                    .and_then(|t| self.doc_type(t, ctx));
                let facts = SymbolFacts {
                    declared_type: return_type,
                    has_receiver: !is_static,
                    ..Default::default()
                };
                let at = first_line + offset as u32;
                self.push_symbol_at(
                    (at, at),
                    line.to_string(),
                    name.to_string(),
                    format!("{class_name}::{name}"),
                    SymbolKind::Method,
                    Some(class),
                    facts,
                );
            } else if let Some(rest) = line
                .strip_prefix("@property-read")
                .or_else(|| line.strip_prefix("@property-write"))
                .or_else(|| line.strip_prefix("@property"))
            {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let (ty, name) = match parts.as_slice() {
                    [ty, name, ..] if name.starts_with('$') => (self.doc_type(ty, ctx), name),
                    [name, ..] if name.starts_with('$') => (None, name),
                    _ => continue,
                };
                self.out.fields.push(ParsedField {
                    module: Vec::new(),
                    owner: Vec::new(),
                    owner_index: Some(class),
                    name: name.trim_start_matches('$').to_string(),
                    ty: ty.unwrap_or(TypeExpr::Unknown),
                    kind: FieldKind::Field,
                });
            }
        }
    }

    fn heritage(&mut self, child: usize, parent: String, kind: HeritageKind) {
        self.out.heritage.push(ParsedHeritage {
            module: Vec::new(),
            child: TypeExpr::named(&self.out.symbols[child].qualified_name),
            child_index: Some(child),
            parent: TypeExpr::named(&parent),
            kind,
            type_params: Vec::new(),
            assoc_types: Vec::new(),
        });
    }

    fn class_like(&mut self, node: Node<'t>, kind: SymbolKind, ctx: &Ctx) {
        let (name, full) = match node.child_by_field_name("name") {
            Some(name_node) => {
                let name = self.text(name_node).to_string();
                let full = self.in_namespace(&name);
                (name, full)
            }
            // `new class { … }`: a class of its own, named by where it is.
            None if node.kind() == "anonymous_class" => {
                let at = node.start_position();
                let name = "class@anonymous".to_string();
                let full = self.in_namespace(&format!("{name}@{}:{}", at.row + 1, at.column));
                (name, full)
            }
            None => return,
        };
        let facts = SymbolFacts {
            module: self
                .namespace
                .split('\\')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            ..Default::default()
        };
        let index = self.push_symbol(node, name, full.clone(), kind, None, facts);
        let inner_ctx = Ctx {
            class_name: Some(full.clone()),
            parent_name: None,
            caller: Some(index),
            is_static: true,
        };
        let mut parent_name = None;
        for child in named_children(node) {
            match child.kind() {
                "base_clause" => {
                    for base in named_children(child) {
                        if let Some(parent) = self.class_name(self.text(base), &inner_ctx) {
                            if kind == SymbolKind::Class {
                                parent_name.get_or_insert(parent.clone());
                            }
                            self.heritage(index, parent, HeritageKind::Extends);
                        }
                    }
                }
                "class_interface_clause" => {
                    for interface in named_children(child) {
                        if let Some(parent) = self.class_name(self.text(interface), &inner_ctx) {
                            self.heritage(index, parent, HeritageKind::Implements);
                        }
                    }
                }
                _ => {}
            }
        }
        let inner = Ctx {
            parent_name,
            ..inner_ctx
        };
        self.doc_members(node, index, &inner);
        if let Some(body) = node.child_by_field_name("body") {
            self.members(body, index, &inner);
        }
        let _ = ctx;
    }

    fn members(&mut self, body: Node<'t>, class: usize, ctx: &Ctx) {
        for member in named_children(body) {
            match member.kind() {
                "method_declaration" => self.method(member, class, ctx),
                "use_declaration" => {
                    for used in named_children(member) {
                        if matches!(used.kind(), "name" | "qualified_name") {
                            if let Some(t) = self.class_name(self.text(used), ctx) {
                                self.heritage(class, t, HeritageKind::Mixin);
                            }
                        }
                    }
                }
                "property_declaration" => self.property(member, class, ctx),
                "const_declaration" | "enum_case" => self.walk_children(member, ctx),
                _ => self.walk(member, ctx),
            }
        }
    }

    fn property(&mut self, node: Node<'t>, class: usize, ctx: &Ctx) {
        let declared = node
            .child_by_field_name("type")
            .and_then(|t| self.declared_type(t, ctx));
        let ty = declared.or_else(|| {
            self.doc_comment(node)
                .and_then(|c| Self::doc_tag(c, "@var"))
                .and_then(|t| self.doc_type(t, ctx))
        });
        for element in named_children(node) {
            if element.kind() != "property_element" {
                continue;
            }
            let Some(name) = element
                .child_by_field_name("name")
                .map(|n| self.text(n).trim_start_matches('$').to_string())
            else {
                continue;
            };
            self.out.fields.push(ParsedField {
                module: Vec::new(),
                owner: Vec::new(),
                owner_index: Some(class),
                name,
                ty: ty.clone().unwrap_or(TypeExpr::Unknown),
                kind: FieldKind::Field,
            });
            if let Some(value) = element.child_by_field_name("default_value") {
                self.walk(value, ctx);
            }
        }
    }

    fn method(&mut self, node: Node<'t>, class: usize, ctx: &Ctx) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let is_static = named_children(node)
            .iter()
            .any(|c| c.kind() == "static_modifier");
        let class_name = ctx.class_name.clone().unwrap_or_default();
        let facts = self.function_facts(node, !is_static, ctx);
        let index = self.push_symbol(
            node,
            name.clone(),
            format!("{class_name}::{name}"),
            SymbolKind::Method,
            Some(class),
            facts,
        );
        // Promoted constructor parameters are properties too.
        if let Some(params) = node.child_by_field_name("parameters") {
            for param in named_children(params) {
                if param.kind() != "property_promotion_parameter" {
                    continue;
                }
                let Some(var) = param
                    .child_by_field_name("name")
                    .map(|n| self.text(n).trim_start_matches('$').to_string())
                else {
                    continue;
                };
                let ty = param
                    .child_by_field_name("type")
                    .and_then(|t| self.declared_type(t, ctx))
                    .unwrap_or(TypeExpr::Unknown);
                self.out.fields.push(ParsedField {
                    module: Vec::new(),
                    owner: Vec::new(),
                    owner_index: Some(class),
                    name: var,
                    ty,
                    kind: FieldKind::Field,
                });
            }
        }
        let inner = Ctx {
            caller: Some(index),
            is_static,
            ..ctx.clone()
        };
        self.function_body(node, &inner);
    }

    fn function_facts(&self, node: Node, has_receiver: bool, ctx: &Ctx) -> SymbolFacts {
        let declared = node
            .child_by_field_name("return_type")
            .and_then(|t| self.declared_type(t, ctx));
        let declared = declared.or_else(|| {
            self.doc_comment(node)
                .and_then(|c| Self::doc_tag(c, "@return"))
                .and_then(|t| self.doc_type(t, ctx))
        });
        let params = node
            .child_by_field_name("parameters")
            .map(|params| {
                named_children(params)
                    .into_iter()
                    .filter(|p| p.kind().ends_with("parameter"))
                    .map(|p| {
                        p.child_by_field_name("type")
                            .and_then(|t| self.declared_type(t, ctx))
                            .unwrap_or(TypeExpr::Unknown)
                    })
                    .collect()
            })
            .unwrap_or_default();
        SymbolFacts {
            declared_type: declared,
            has_receiver,
            params,
            ..Default::default()
        }
    }

    fn function(&mut self, node: Node<'t>, ctx: &Ctx) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let full = self.in_namespace(&name);
        let facts = self.function_facts(node, false, ctx);
        let index = self.push_symbol(node, name, full, SymbolKind::Function, None, facts);
        let inner = Ctx {
            caller: Some(index),
            is_static: true,
            class_name: None,
            parent_name: None,
        };
        self.function_body(node, &inner);
    }

    /// Parameters and body of a function, method, closure or arrow function.
    fn function_body(&mut self, node: Node<'t>, ctx: &Ctx) {
        let mut vars: HashMap<String, Vec<Source<'t>>> = HashMap::new();
        if let Some(params) = node.child_by_field_name("parameters") {
            for param in named_children(params) {
                let Some(var) = param
                    .child_by_field_name("name")
                    .map(|n| self.text(n).trim_start_matches('$').to_string())
                else {
                    continue;
                };
                let declared = param
                    .child_by_field_name("type")
                    .and_then(|t| self.declared_type(t, ctx));
                let source = match declared {
                    Some(TypeExpr::Named { path, .. }) if path == ["static"] => Source::Unknown,
                    Some(ty) if param.kind() != "variadic_parameter" => Source::Type(ty),
                    _ => Source::Unknown,
                };
                vars.entry(var).or_default().push(source);
                if let Some(default) = param.child_by_field_name("default_value") {
                    self.walk(default, ctx);
                }
            }
        }
        let body = node.child_by_field_name("body");
        // What a closure captures with `use ($x)` is the outer variable.
        let captured: Vec<String> = named_children(node)
            .into_iter()
            .filter(|c| c.kind() == "anonymous_function_use_clause")
            .flat_map(named_children)
            .map(|v| {
                self.text(v)
                    .trim_start_matches('&')
                    .trim_start_matches('$')
                    .to_string()
            })
            .collect();
        let arrow = node.kind() == "arrow_function";
        for name in &captured {
            let outer = self.vars.last().and_then(|v| v.get(name)).cloned();
            vars.insert(name.clone(), outer.unwrap_or_else(|| vec![Source::Unknown]));
        }
        if arrow {
            // An arrow function sees every variable of the enclosing scope.
            if let Some(outer) = self.vars.last() {
                for (name, sources) in outer {
                    vars.entry(name.clone()).or_insert_with(|| sources.clone());
                }
            }
        }
        if let Some(body) = body {
            collect_assignments(body, self.src, &mut vars);
        }
        self.vars.push(vars);
        if let Some(body) = body {
            self.walk(body, ctx);
        }
        self.vars.pop();
    }

    // ----------------------------------------------------------------------
    // Types
    // ----------------------------------------------------------------------

    fn this_type(&self, ctx: &Ctx) -> TypeExpr {
        match (&ctx.class_name, ctx.is_static) {
            (Some(class), false) => TypeExpr::named(class),
            _ => TypeExpr::Unknown,
        }
    }

    fn var_type(&mut self, name: &str, ctx: &Ctx) -> TypeExpr {
        if name == "this" {
            return self.this_type(ctx);
        }
        if self.evaluating.iter().any(|n| n == name) || self.evaluating.len() > 8 {
            return TypeExpr::Unknown;
        }
        let Some(sources) = self.vars.last().and_then(|v| v.get(name)).cloned() else {
            return TypeExpr::Unknown;
        };
        self.evaluating.push(name.to_string());
        let mut types = Vec::new();
        let mut unknown = false;
        for source in sources {
            let ty = match source {
                Source::Expr(expr) => self.ty(expr, ctx),
                Source::Type(ty) => ty,
                Source::Unknown => TypeExpr::Unknown,
            };
            match ty {
                TypeExpr::Unknown => unknown = true,
                ty => {
                    if !types.contains(&ty) {
                        types.push(ty);
                    }
                }
            }
        }
        self.evaluating.pop();
        if unknown {
            return TypeExpr::Unknown;
        }
        match types.len() {
            0 => TypeExpr::Unknown,
            1 => types.pop().unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Union(types),
        }
    }

    /// What a class reference (`X`, `self`, `static`, `parent`) names.
    fn scope_type(&self, scope: Node, ctx: &Ctx) -> TypeExpr {
        let written = self.text(scope);
        if scope.kind() == "relative_scope"
            || matches!(
                written.to_ascii_lowercase().as_str(),
                "self" | "static" | "parent"
            )
        {
            return match written.to_ascii_lowercase().as_str() {
                "parent" => match &ctx.class_name {
                    Some(class) => TypeExpr::Item {
                        path: vec!["parent".to_string(), class.clone()],
                    },
                    None => TypeExpr::Unknown,
                },
                _ => match &ctx.class_name {
                    Some(class) => TypeExpr::Item {
                        path: vec![class.clone()],
                    },
                    None => TypeExpr::Unknown,
                },
            };
        }
        match scope.kind() {
            "name" | "qualified_name" => match self.class_name(written, ctx) {
                Some(class) => TypeExpr::Item { path: vec![class] },
                None => TypeExpr::Unknown,
            },
            _ => TypeExpr::Unknown,
        }
    }

    fn ty(&mut self, node: Node<'t>, ctx: &Ctx) -> TypeExpr {
        match node.kind() {
            "variable_name" => {
                let name = self.text(node).trim_start_matches('$').to_string();
                self.var_type(&name, ctx)
            }
            "parenthesized_expression" | "clone_expression" => named_children(node)
                .into_iter()
                .next()
                .map(|inner| self.ty(inner, ctx))
                .unwrap_or(TypeExpr::Unknown),
            "object_creation_expression" => {
                let class = named_children(node)
                    .into_iter()
                    .find(|c| matches!(c.kind(), "name" | "qualified_name"));
                match class {
                    Some(class) => {
                        let written = self.text(class);
                        match self.class_name(written, ctx) {
                            Some(full) => TypeExpr::named(&full),
                            None => TypeExpr::Unknown,
                        }
                    }
                    None => TypeExpr::Unknown,
                }
            }
            "member_access_expression" | "nullsafe_member_access_expression" => {
                let (Some(object), Some(name)) = (
                    node.child_by_field_name("object"),
                    node.child_by_field_name("name"),
                ) else {
                    return TypeExpr::Unknown;
                };
                if name.kind() != "name" {
                    return TypeExpr::Unknown;
                }
                TypeExpr::Field {
                    base: Box::new(self.ty(object, ctx)),
                    name: self.text(name).to_string(),
                }
            }
            "scoped_property_access_expression" => {
                let (Some(scope), Some(name)) = (
                    node.child_by_field_name("scope"),
                    node.child_by_field_name("name"),
                ) else {
                    return TypeExpr::Unknown;
                };
                TypeExpr::Field {
                    base: Box::new(self.scope_type(scope, ctx)),
                    name: self.text(name).trim_start_matches('$').to_string(),
                }
            }
            "member_call_expression" | "nullsafe_member_call_expression" => {
                let (Some(object), Some(name)) = (
                    node.child_by_field_name("object"),
                    node.child_by_field_name("name"),
                ) else {
                    return TypeExpr::Unknown;
                };
                if name.kind() != "name" {
                    return TypeExpr::Unknown;
                }
                TypeExpr::Call {
                    form: CallForm::Method,
                    name: self.text(name).to_string(),
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(self.ty(object, ctx))),
                }
            }
            "scoped_call_expression" => {
                let (Some(scope), Some(name)) = (
                    node.child_by_field_name("scope"),
                    node.child_by_field_name("name"),
                ) else {
                    return TypeExpr::Unknown;
                };
                TypeExpr::Call {
                    form: CallForm::Path,
                    name: self.text(name).to_string(),
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(self.scope_type(scope, ctx))),
                }
            }
            "function_call_expression" => {
                let Some(function) = node.child_by_field_name("function") else {
                    return TypeExpr::Unknown;
                };
                match self.function_name(function, ctx) {
                    Some((full, fallback)) => TypeExpr::Call {
                        form: CallForm::Free,
                        name: full,
                        qualifier: fallback.into_iter().collect(),
                        receiver: None,
                    },
                    None => TypeExpr::Unknown,
                }
            }
            "binary_expression" => {
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                if op == "??" {
                    let sides = [
                        node.child_by_field_name("left"),
                        node.child_by_field_name("right"),
                    ];
                    self.union_of(sides.into_iter().flatten().collect(), ctx)
                } else {
                    TypeExpr::Unknown
                }
            }
            "conditional_expression" => {
                let branches = [
                    node.child_by_field_name("body"),
                    node.child_by_field_name("alternative"),
                ];
                self.union_of(branches.into_iter().flatten().collect(), ctx)
            }
            "assignment_expression" => node
                .child_by_field_name("right")
                .map(|r| self.ty(r, ctx))
                .unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Unknown,
        }
    }

    fn union_of(&mut self, nodes: Vec<Node<'t>>, ctx: &Ctx) -> TypeExpr {
        let mut types = Vec::new();
        for node in nodes {
            if node.kind() == "null" {
                continue;
            }
            match self.ty(node, ctx) {
                TypeExpr::Unknown => return TypeExpr::Unknown,
                ty => {
                    if !types.contains(&ty) {
                        types.push(ty);
                    }
                }
            }
        }
        match types.len() {
            0 => TypeExpr::Unknown,
            1 => types.pop().unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Union(types),
        }
    }

    /// The full name of a called function and, for an unqualified name in a
    /// namespace, the global name PHP falls back to.
    fn function_name(&self, node: Node, _ctx: &Ctx) -> Option<(String, Option<String>)> {
        if !matches!(node.kind(), "name" | "qualified_name") {
            return None;
        }
        let written = self.text(node).trim();
        if let Some(full) = written.strip_prefix('\\') {
            return Some((full.to_string(), None));
        }
        if let Some((first, rest)) = written.split_once('\\') {
            if first.eq_ignore_ascii_case("namespace") {
                return Some((self.in_namespace(rest), None));
            }
            let base = self
                .imports
                .classes
                .get(&first.to_ascii_lowercase())
                .cloned()
                .unwrap_or_else(|| self.in_namespace(first));
            return Some((format!("{base}\\{rest}"), None));
        }
        if let Some(full) = self.imports.functions.get(&written.to_ascii_lowercase()) {
            return Some((full.clone(), None));
        }
        if self.namespace.is_empty() {
            Some((written.to_string(), None))
        } else {
            Some((self.in_namespace(written), Some(written.to_string())))
        }
    }

    // ----------------------------------------------------------------------
    // Calls
    // ----------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        name_node: Node,
        callee_name: String,
        form: CallForm,
        qualifier: Option<String>,
        receiver: Option<String>,
        receiver_type: Option<TypeExpr>,
        module: Vec<String>,
        arg_count: Option<u32>,
        ctx: &Ctx,
    ) {
        self.out.calls.push(ParsedCall {
            caller_name: ctx
                .caller
                .map(|c| self.out.symbols[c].qualified_name.clone())
                .unwrap_or_else(|| "<global>".to_string()),
            callee_name,
            line: name_node.start_position().row as u32 + 1,
            col: Some(name_node.start_position().column as u32),
            form,
            qualifier,
            receiver,
            receiver_type,
            caller_index: ctx.caller,
            module,
            arg_count,
        });
    }

    fn compact(&self, node: Node) -> String {
        let compact: String = self.text(node).split_whitespace().collect();
        if compact.len() > 80 {
            "…".to_string()
        } else {
            compact
        }
    }

    fn arg_count(node: Node) -> Option<u32> {
        node.child_by_field_name("arguments")
            .map(|args| named_children(args).len() as u32)
    }

    fn call(&mut self, node: Node<'t>, ctx: &Ctx) {
        match node.kind() {
            "function_call_expression" => {
                if let Some(function) = node.child_by_field_name("function") {
                    if let Some((full, fallback)) = self.function_name(function, ctx) {
                        let module = if fallback.is_some() {
                            self.namespace.split('\\').map(String::from).collect()
                        } else {
                            Vec::new()
                        };
                        self.record(
                            function,
                            self.text(function).to_string(),
                            CallForm::Free,
                            Some(full),
                            None,
                            None,
                            module,
                            Self::arg_count(node),
                            ctx,
                        );
                    } else {
                        self.walk(function, ctx);
                    }
                }
            }
            "member_call_expression" | "nullsafe_member_call_expression" => {
                if let (Some(object), Some(name)) = (
                    node.child_by_field_name("object"),
                    node.child_by_field_name("name"),
                ) {
                    if name.kind() == "name" {
                        let receiver = self.compact(object);
                        let separator = if node.kind() == "member_call_expression" {
                            "->"
                        } else {
                            "?->"
                        };
                        let receiver_type = self.ty(object, ctx);
                        self.record(
                            name,
                            format!("{receiver}{separator}{}", self.text(name)),
                            CallForm::Method,
                            None,
                            Some(receiver),
                            Some(receiver_type),
                            Vec::new(),
                            Self::arg_count(node),
                            ctx,
                        );
                    } else {
                        self.walk(name, ctx);
                    }
                    self.walk(object, ctx);
                }
            }
            "scoped_call_expression" => {
                if let (Some(scope), Some(name)) = (
                    node.child_by_field_name("scope"),
                    node.child_by_field_name("name"),
                ) {
                    if name.kind() == "name" {
                        let receiver = self.compact(scope);
                        let receiver_type = self.scope_type(scope, ctx);
                        let qualifier = match &receiver_type {
                            TypeExpr::Item { path } => path.last().cloned(),
                            _ => None,
                        };
                        self.record(
                            name,
                            format!("{receiver}::{}", self.text(name)),
                            CallForm::Path,
                            qualifier,
                            Some(receiver),
                            Some(receiver_type),
                            Vec::new(),
                            Self::arg_count(node),
                            ctx,
                        );
                    }
                    if !matches!(scope.kind(), "name" | "qualified_name" | "relative_scope") {
                        self.walk(scope, ctx);
                    }
                }
            }
            "object_creation_expression" => {
                let class = named_children(node)
                    .into_iter()
                    .find(|c| matches!(c.kind(), "name" | "qualified_name"));
                if let Some(class) = class {
                    let written = self.text(class).to_string();
                    if let Some(full) = self.class_name(&written, ctx) {
                        self.record(
                            class,
                            written,
                            CallForm::New,
                            Some(full.clone()),
                            None,
                            Some(TypeExpr::Item { path: vec![full] }),
                            Vec::new(),
                            Self::arg_count(node),
                            ctx,
                        );
                    }
                }
            }
            _ => {}
        }
        if let Some(arguments) = node.child_by_field_name("arguments") {
            self.walk(arguments, ctx);
        }
        // `new X(…)` holds its arguments without a field name; an anonymous
        // class is a class of its own.
        for child in named_children(node) {
            let new_arguments =
                child.kind() == "arguments" && node.kind() == "object_creation_expression";
            if child.kind() == "anonymous_class" || new_arguments {
                self.walk(child, ctx);
            }
        }
    }

    // ----------------------------------------------------------------------
    // Walk
    // ----------------------------------------------------------------------

    fn walk_children(&mut self, node: Node<'t>, ctx: &Ctx) {
        for child in named_children(node) {
            self.walk(child, ctx);
        }
    }

    fn namespace_use(&mut self, node: Node) {
        let text = self.text(node).to_ascii_lowercase();
        let kind_is_function = text.starts_with("use function");
        let kind_is_const = text.starts_with("use const");
        // `use A\{B, C as D}`: a shared prefix.
        let prefix = named_children(node)
            .into_iter()
            .find(|c| c.kind() == "namespace_name")
            .map(|n| self.text(n).trim_start_matches('\\').to_string());
        let clauses: Vec<Node> = named_children(node)
            .into_iter()
            .flat_map(|c| match c.kind() {
                "namespace_use_clause" => vec![c],
                "namespace_use_group" => named_children(c)
                    .into_iter()
                    .filter(|g| g.kind() == "namespace_use_clause")
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        for clause in clauses {
            let target = named_children(clause)
                .into_iter()
                .find(|c| matches!(c.kind(), "qualified_name" | "name"))
                .map(|n| self.text(n).trim_start_matches('\\').to_string());
            let Some(target) = target else { continue };
            let full = match &prefix {
                Some(p) => format!("{p}\\{target}"),
                None => target,
            };
            let alias = clause
                .child_by_field_name("alias")
                .map(|a| self.text(a).to_string())
                .unwrap_or_else(|| full.rsplit('\\').next().unwrap_or(&full).to_string());
            let clause_text = self.text(clause).to_ascii_lowercase();
            if kind_is_const || clause_text.starts_with("const ") {
                continue;
            }
            if kind_is_function || clause_text.starts_with("function ") {
                self.imports
                    .functions
                    .insert(alias.to_ascii_lowercase(), full.clone());
            } else {
                self.imports
                    .classes
                    .insert(alias.to_ascii_lowercase(), full.clone());
            }
            self.out.imports.push(ParsedImport {
                imported_name: alias,
                module_path: full,
                line: node.start_position().row as u32 + 1,
                is_external: true,
                original_name: None,
                kind: crate::parse::types::ImportKind::Named,
            });
        }
    }

    fn walk(&mut self, node: Node<'t>, ctx: &Ctx) {
        match node.kind() {
            "namespace_definition" => {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string())
                    .unwrap_or_default();
                match node.child_by_field_name("body") {
                    // `namespace A { … }`
                    Some(body) => {
                        let saved = (
                            std::mem::replace(&mut self.namespace, name),
                            std::mem::take(&mut self.imports),
                        );
                        self.walk_children(body, ctx);
                        self.namespace = saved.0;
                        self.imports = saved.1;
                    }
                    // `namespace A;` applies to what follows.
                    None => {
                        self.namespace = name;
                        self.imports = Imports::default();
                    }
                }
            }
            "namespace_use_declaration" => self.namespace_use(node),
            "class_declaration" => self.class_like(node, SymbolKind::Class, ctx),
            "interface_declaration" => self.class_like(node, SymbolKind::Interface, ctx),
            "trait_declaration" => self.class_like(node, SymbolKind::Trait, ctx),
            "enum_declaration" => self.class_like(node, SymbolKind::Enum, ctx),
            "function_definition" => self.function(node, ctx),
            "anonymous_function" | "arrow_function" => {
                let is_static = ctx.is_static
                    || named_children(node)
                        .iter()
                        .any(|c| c.kind() == "static_modifier");
                let inner = Ctx {
                    is_static,
                    ..ctx.clone()
                };
                self.function_body(node, &inner);
            }
            "anonymous_class" => {
                if let Some(arguments) = named_children(node)
                    .into_iter()
                    .find(|c| c.kind() == "arguments")
                {
                    self.walk(arguments, ctx);
                }
                self.class_like(node, SymbolKind::Class, ctx);
            }
            "function_call_expression"
            | "member_call_expression"
            | "nullsafe_member_call_expression"
            | "scoped_call_expression"
            | "object_creation_expression" => self.call(node, ctx),
            "comment" | "php_tag" | "text" => {}
            _ => self.walk_children(node, ctx),
        }
    }
}

/// Every assignment to a variable in a function body, without descending
/// into nested functions, which have variables of their own.
fn collect_assignments<'t>(node: Node<'t>, src: &[u8], out: &mut HashMap<String, Vec<Source<'t>>>) {
    for child in named_children(node) {
        match child.kind() {
            "function_definition"
            | "class_declaration"
            | "anonymous_function"
            | "arrow_function"
            | "anonymous_class" => {}
            "assignment_expression" | "reference_assignment_expression" => {
                if let (Some(left), Some(right)) = (
                    child.child_by_field_name("left"),
                    child.child_by_field_name("right"),
                ) {
                    if left.kind() == "variable_name" {
                        let name = text(left, src).trim_start_matches('$').to_string();
                        out.entry(name).or_default().push(Source::Expr(right));
                    } else {
                        // `[$a, $b] = …`, `list(…) = …`
                        let mut stack = vec![left];
                        while let Some(n) = stack.pop() {
                            if n.kind() == "variable_name" {
                                let name = text(n, src).trim_start_matches('$').to_string();
                                out.entry(name).or_default().push(Source::Unknown);
                            }
                            stack.extend(named_children(n));
                        }
                    }
                }
                collect_assignments(child, src, out);
            }
            "augmented_assignment_expression" => {
                if let Some(left) = child.child_by_field_name("left") {
                    if left.kind() == "variable_name" {
                        let name = text(left, src).trim_start_matches('$').to_string();
                        out.entry(name).or_default().push(Source::Unknown);
                    }
                }
                collect_assignments(child, src, out);
            }
            "foreach_statement"
            | "catch_clause"
            | "global_declaration"
            | "static_variable_declaration" => {
                // A loop or `catch` variable; a typed `catch (Foo $e)` is a Foo
                // but is read as unknown here.
                let mut stack: Vec<Node> = named_children(child)
                    .into_iter()
                    .filter(|c| !matches!(c.kind(), "compound_statement"))
                    .collect();
                while let Some(n) = stack.pop() {
                    if n.kind() == "variable_name" {
                        let name = text(n, src).trim_start_matches('$').to_string();
                        out.entry(name).or_default().push(Source::Unknown);
                    }
                    if !matches!(n.kind(), "anonymous_function" | "arrow_function") {
                        stack.extend(named_children(n));
                    }
                }
                collect_assignments(child, src, out);
            }
            _ => collect_assignments(child, src, out),
        }
    }
}

impl LanguageParser for PhpParser {
    fn language(&self) -> Language {
        Language::Php
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_php::LANGUAGE_PHP.into())?;

        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;

        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut walker = Walker {
            src: source.as_bytes(),
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            namespace: String::new(),
            imports: Imports::default(),
            vars: Vec::new(),
            evaluating: Vec::new(),
        };
        let ctx = Ctx {
            class_name: None,
            parent_name: None,
            caller: None,
            is_static: true,
        };
        // Code at top level has variables of its own.
        let mut top = HashMap::new();
        collect_assignments(root, source.as_bytes(), &mut top);
        walker.vars.push(top);
        walker.walk_children(root, &ctx);
        Ok(walker.out)
    }
}
