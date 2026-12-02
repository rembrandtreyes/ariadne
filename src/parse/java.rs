//! Java parser.
//!
//! Extracts the package, imports, declarations and calls. For every call
//! it keeps what the resolver needs to decide it: the receiver's type as
//! far as syntax tells it, the types of the arguments and explicit type
//! arguments. `crate::parse::class_facts` documents the encoding;
//! `crate::resolve::java_cs` evaluates it.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::class_facts::{
    array_of, call_row, call_value, capped, marker, marker_with, operator, path_type,
    receiver_text, ANONYMOUS, CLASS_LITERAL, CONSTRUCTOR, EACH, ENUM_CONSTANT, INT, LAMBDA,
    METHOD_REF, NULL, STATIC, SUPER, THIS,
};
use crate::parse::types::{
    BindingKind, CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedBinding,
    ParsedCall, ParsedField, ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind,
    TypeExpr,
};
use crate::parse::LanguageParser;

pub struct JavaParser;

impl Default for JavaParser {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for JavaParser {
    fn language(&self) -> Language {
        Language::Java
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_java::LANGUAGE.into())?;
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
            defs: Vec::new(),
            classes: Vec::new(),
            scopes: Vec::new(),
        };
        walker.file(root);
        Ok(walker.out)
    }
}

/// A class being walked: its symbol and its path inside the file.
struct ClassCtx {
    index: usize,
    path: Vec<String>,
}

struct Walker<'a> {
    src: &'a str,
    out: ParseResult,
    /// Enclosing definitions, innermost last: symbol indexes.
    defs: Vec<usize>,
    classes: Vec<ClassCtx>,
    /// Local names and the description of their type, innermost last.
    scopes: Vec<HashMap<String, TypeExpr>>,
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|c| c.kind() != "line_comment" && c.kind() != "block_comment")
        .collect()
}

fn is_type_declaration(kind: &str) -> bool {
    matches!(
        kind,
        "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration"
    )
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    fn line(node: Node) -> u32 {
        node.start_position().row as u32 + 1
    }

    fn qualified(&self, name: &str) -> (String, Option<String>) {
        match self.defs.last() {
            Some(&parent) => {
                let parent_name = self.out.symbols[parent].qualified_name.clone();
                (format!("{parent_name}.{name}"), Some(parent_name))
            }
            None => (name.to_string(), None),
        }
    }

    fn modifiers(&self, node: Node) -> Vec<String> {
        let mut out = Vec::new();
        for child in named_children(node) {
            if child.kind() != "modifiers" {
                continue;
            }
            let mut cursor = child.walk();
            for modifier in child.children(&mut cursor) {
                match modifier.kind() {
                    "marker_annotation" | "annotation" => {
                        if let Some(name) = modifier.child_by_field_name("name") {
                            out.push(format!("@{}", self.text(name)));
                        }
                    }
                    "line_comment" | "block_comment" => {}
                    _ => out.push(self.text(modifier).to_string()),
                }
            }
        }
        out
    }

    fn signature(&self, node: Node) -> String {
        let text = self.text(node);
        let head = text.split('{').next().unwrap_or(text);
        let line = head.lines().map(str::trim).collect::<Vec<_>>().join(" ");
        let mut end = line.len().min(200);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        line[..end].trim().to_string()
    }

    fn symbol(
        &mut self,
        node: Node,
        name: &str,
        kind: SymbolKind,
        decorators: Vec<String>,
        facts: SymbolFacts,
    ) -> usize {
        let (qualified_name, parent_name) = self.qualified(name);
        let index = self.out.symbols.len();
        let is_exported = decorators.iter().any(|d| d == "public");
        self.out.symbols.push(ParsedSymbol {
            name: name.to_string(),
            qualified_name,
            kind,
            line_start: Self::line(node),
            line_end: node.end_position().row as u32 + 1,
            is_exported,
            signature: self.signature(node),
            decorators,
            parent_name,
            parent_index: self.defs.last().copied(),
            facts,
        });
        index
    }

    // ------------------------------------------------------------------
    // Scopes
    // ------------------------------------------------------------------

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn bind(&mut self, name: &str, ty: TypeExpr) {
        if name.is_empty() || name == "_" {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), capped(ty));
        }
    }

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    /// What a bare name denotes in an expression.
    fn name_value(&self, name: &str) -> TypeExpr {
        match self.lookup(name) {
            Some(ty) => ty.clone(),
            None => TypeExpr::Item {
                path: vec![name.to_string()],
            },
        }
    }

    // ------------------------------------------------------------------
    // Types as written
    // ------------------------------------------------------------------

    fn ty(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "type_identifier" | "identifier" => TypeExpr::named(self.text(node)),
            "integral_type" | "floating_point_type" | "boolean_type" | "void_type" => {
                TypeExpr::named(self.text(node).trim())
            }
            "scoped_type_identifier" | "scoped_identifier" => {
                let mut path = Vec::new();
                self.type_path(node, &mut path);
                TypeExpr::Named {
                    path,
                    args: Vec::new(),
                }
            }
            "generic_type" => {
                let mut path = Vec::new();
                let mut args = Vec::new();
                for child in named_children(node) {
                    match child.kind() {
                        "type_arguments" => args = self.type_arguments(child),
                        _ => self.type_path(child, &mut path),
                    }
                }
                TypeExpr::Named { path, args }
            }
            "array_type" => {
                let element = node
                    .child_by_field_name("element")
                    .map(|e| self.ty(e))
                    .unwrap_or(TypeExpr::Unknown);
                let dims = node
                    .child_by_field_name("dimensions")
                    .map(|d| self.text(d).matches('[').count())
                    .unwrap_or(1)
                    .max(1);
                (0..dims).fold(element, |acc, _| array_of(acc))
            }
            "annotated_type" => named_children(node)
                .into_iter()
                .rev()
                .find(|c| !matches!(c.kind(), "marker_annotation" | "annotation"))
                .map(|c| self.ty(c))
                .unwrap_or(TypeExpr::Unknown),
            "wildcard" => {
                // `? extends T` reads as T; `?` and `? super T` say nothing.
                let text = self.text(node);
                if text.contains("extends") {
                    named_children(node)
                        .into_iter()
                        .rev()
                        .find(|c| !matches!(c.kind(), "marker_annotation" | "annotation"))
                        .map(|c| self.ty(c))
                        .unwrap_or(TypeExpr::Unknown)
                } else {
                    TypeExpr::Unknown
                }
            }
            _ => TypeExpr::Unknown,
        }
    }

    fn type_path(&self, node: Node, path: &mut Vec<String>) {
        match node.kind() {
            "type_identifier" | "identifier" => path.push(self.text(node).to_string()),
            "scoped_type_identifier" | "scoped_identifier" | "generic_type" => {
                for child in named_children(node) {
                    if !matches!(
                        child.kind(),
                        "type_arguments" | "marker_annotation" | "annotation"
                    ) {
                        self.type_path(child, path);
                    }
                }
            }
            _ => {}
        }
    }

    fn type_arguments(&self, node: Node) -> Vec<TypeExpr> {
        named_children(node)
            .into_iter()
            .map(|child| self.ty(child))
            .collect()
    }

    fn type_params(&self, node: Option<Node>) -> Vec<(String, Vec<TypeExpr>)> {
        let Some(node) = node else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for param in named_children(node) {
            if param.kind() != "type_parameter" {
                continue;
            }
            let mut name = String::new();
            let mut bounds = Vec::new();
            for child in named_children(param) {
                match child.kind() {
                    "type_identifier" | "identifier" if name.is_empty() => {
                        name = self.text(child).to_string()
                    }
                    "type_bound" => {
                        bounds = named_children(child)
                            .into_iter()
                            .map(|b| self.ty(b))
                            .collect()
                    }
                    _ => {}
                }
            }
            if !name.is_empty() {
                out.push((name, bounds));
            }
        }
        out
    }

    // ------------------------------------------------------------------
    // File and declarations
    // ------------------------------------------------------------------

    fn file(&mut self, root: Node) {
        for child in named_children(root) {
            match child.kind() {
                "package_declaration" => {
                    let mut target = Vec::new();
                    for part in named_children(child) {
                        if matches!(part.kind(), "scoped_identifier" | "identifier") {
                            self.type_path(part, &mut target);
                        }
                    }
                    self.out.bindings.push(ParsedBinding {
                        module: Vec::new(),
                        name: String::new(),
                        target,
                        kind: BindingKind::Module,
                        is_public: false,
                    });
                }
                "import_declaration" => self.import(child),
                kind if is_type_declaration(kind) => self.type_declaration(child),
                _ => {
                    self.visit(child);
                }
            }
        }
    }

    fn import(&mut self, node: Node) {
        let mut target = Vec::new();
        let mut is_static = false;
        let mut glob = false;
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            match child.kind() {
                "static" => is_static = true,
                "asterisk" | "*" => glob = true,
                "scoped_identifier" | "identifier" => self.type_path(child, &mut target),
                _ => {}
            }
        }
        let Some(last) = target.last().cloned() else {
            return;
        };
        let line = Self::line(node);
        self.out.imports.push(ParsedImport {
            imported_name: if glob { "*".to_string() } else { last.clone() },
            module_path: target.join("."),
            line,
            is_external: true,
            original_name: None,
            kind: crate::parse::types::ImportKind::Named,
        });
        if is_static {
            target.insert(0, STATIC.to_string());
        }
        self.out.bindings.push(ParsedBinding {
            module: Vec::new(),
            name: if glob { String::new() } else { last },
            target,
            kind: if glob {
                BindingKind::Glob
            } else {
                BindingKind::Item
            },
            is_public: false,
        });
    }

    /// A class, interface, enum, record or annotation type, and its body.
    fn type_declaration(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let kind = match node.kind() {
            "interface_declaration" | "annotation_type_declaration" => SymbolKind::Interface,
            "enum_declaration" => SymbolKind::Enum,
            _ => SymbolKind::Class,
        };
        let mut decorators = self.modifiers(node);
        if node.kind() == "record_declaration" {
            decorators.push("record".to_string());
        }
        if !self.scopes.is_empty() {
            decorators.push("local".to_string());
        }
        let facts = SymbolFacts {
            type_params: self.type_params(node.child_by_field_name("type_parameters")),
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, kind, decorators, facts);
        let mut path = self
            .classes
            .last()
            .map(|c| c.path.clone())
            .unwrap_or_default();
        path.push(name.clone());

        // Supertypes.
        let child_ty = TypeExpr::Named {
            path: path.clone(),
            args: Vec::new(),
        };
        if let Some(superclass) = node.child_by_field_name("superclass") {
            for parent in named_children(superclass) {
                self.heritage(&child_ty, index, self.ty(parent), HeritageKind::Extends);
            }
        }
        if let Some(interfaces) = node.child_by_field_name("interfaces") {
            for parent in self.type_list(interfaces) {
                self.heritage(&child_ty, index, parent, HeritageKind::Implements);
            }
        }
        for child in named_children(node) {
            if child.kind() == "extends_interfaces" {
                for parent in self.type_list(child) {
                    self.heritage(&child_ty, index, parent, HeritageKind::Extends);
                }
            }
        }

        self.defs.push(index);
        self.classes.push(ClassCtx {
            index,
            path: path.clone(),
        });
        // A record's components are its fields and the parameters of its
        // canonical constructor.
        if node.kind() == "record_declaration" {
            if let Some(params) = node.child_by_field_name("parameters") {
                let params = self.parameters(params, false);
                for param in &params {
                    if let TypeExpr::Field { base, name } = param {
                        self.field(index, name.trim_start_matches('*'), (**base).clone());
                    }
                }
                self.out.symbols[index].facts.params = params;
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.class_body(body, &name);
        }
        self.classes.pop();
        self.defs.pop();
    }

    fn type_list(&self, node: Node) -> Vec<TypeExpr> {
        let mut out = Vec::new();
        for child in named_children(node) {
            if child.kind() == "type_list" {
                out.extend(named_children(child).into_iter().map(|t| self.ty(t)));
            } else {
                let ty = self.ty(child);
                if !ty.is_unknown() {
                    out.push(ty);
                }
            }
        }
        out
    }

    fn heritage(&mut self, child: &TypeExpr, index: usize, parent: TypeExpr, kind: HeritageKind) {
        if parent.is_unknown() {
            return;
        }
        self.out.heritage.push(ParsedHeritage {
            module: Vec::new(),
            child: child.clone(),
            child_index: Some(index),
            parent,
            kind,
            type_params: Vec::new(),
            assoc_types: Vec::new(),
        });
    }

    fn field(&mut self, class: usize, name: &str, ty: TypeExpr) {
        self.field_of_kind(class, name, ty, FieldKind::Field);
    }

    fn field_of_kind(&mut self, class: usize, name: &str, ty: TypeExpr, kind: FieldKind) {
        let owner = self
            .classes
            .iter()
            .rev()
            .find(|c| c.index == class)
            .map(|c| c.path.clone())
            .unwrap_or_default();
        self.out.fields.push(ParsedField {
            module: Vec::new(),
            owner,
            owner_index: Some(class),
            name: name.to_string(),
            ty: capped(ty),
            kind,
        });
    }

    fn class_body(&mut self, body: Node, class_name: &str) {
        for child in named_children(body) {
            match child.kind() {
                "enum_constant" => self.enum_constant(child, class_name),
                "enum_body_declarations" => self.class_body(child, class_name),
                "field_declaration" | "constant_declaration" => self.field_declaration(child),
                "method_declaration" | "annotation_type_element_declaration" => {
                    self.method(child, false)
                }
                "constructor_declaration" | "compact_constructor_declaration" => {
                    self.method(child, true)
                }
                kind if is_type_declaration(kind) => self.type_declaration(child),
                "static_initializer" | "block" => {
                    // Initializers run as part of the class.
                    self.push_scope();
                    self.visit(child);
                    self.pop_scope();
                }
                _ => {
                    self.visit(child);
                }
            }
        }
    }

    fn enum_constant(&mut self, node: Node, enum_name: &str) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let enum_ty = TypeExpr::Named {
            path: self
                .classes
                .last()
                .map(|c| c.path.clone())
                .unwrap_or_else(|| vec![enum_name.to_string()]),
            args: Vec::new(),
        };
        if let Some(class) = self.classes.last().map(|c| c.index) {
            self.field_of_kind(class, &name, enum_ty.clone(), FieldKind::Variant);
        }
        if let Some(args) = node.child_by_field_name("arguments") {
            self.push_scope();
            self.arguments(args);
            self.pop_scope();
        }
        if let Some(body) = node.child_by_field_name("body") {
            // A constant with a body is an anonymous subclass of the enum.
            let index = self.symbol(
                node,
                &name,
                SymbolKind::Class,
                vec![ENUM_CONSTANT.to_string(), ANONYMOUS.to_string()],
                SymbolFacts::default(),
            );
            let mut path = self
                .classes
                .last()
                .map(|c| c.path.clone())
                .unwrap_or_default();
            path.push(name.clone());
            let child_ty = TypeExpr::Named {
                path: path.clone(),
                args: Vec::new(),
            };
            self.heritage(&child_ty, index, enum_ty, HeritageKind::Extends);
            self.defs.push(index);
            self.classes.push(ClassCtx { index, path });
            let saved = std::mem::take(&mut self.scopes);
            self.class_body(body, &name);
            self.scopes = saved;
            self.classes.pop();
            self.defs.pop();
        }
    }

    fn field_declaration(&mut self, node: Node) {
        let declared = node
            .child_by_field_name("type")
            .map(|t| self.ty(t))
            .unwrap_or(TypeExpr::Unknown);
        let class = self.classes.last().map(|c| c.index);
        let mut cursor = node.walk();
        let declarators: Vec<Node> = node
            .children_by_field_name("declarator", &mut cursor)
            .collect();
        for declarator in declarators {
            let Some(name_node) = declarator.child_by_field_name("name") else {
                continue;
            };
            let name = self.text(name_node).to_string();
            let ty = self.with_dimensions(declarator, declared.clone());
            if let Some(class) = class {
                self.field(class, &name, ty);
            }
            if let Some(value) = declarator.child_by_field_name("value") {
                self.push_scope();
                self.visit(value);
                self.pop_scope();
            }
        }
    }

    fn with_dimensions(&self, declarator: Node, ty: TypeExpr) -> TypeExpr {
        match declarator.child_by_field_name("dimensions") {
            Some(dims) => (0..self.text(dims).matches('[').count()).fold(ty, |t, _| array_of(t)),
            None => ty,
        }
    }

    /// Parameters as facts (`Field { base: type, name }`), bound in the
    /// current scope when `bind` is set.
    fn parameters(&mut self, list: Node, bind: bool) -> Vec<TypeExpr> {
        let mut out = Vec::new();
        for param in named_children(list) {
            match param.kind() {
                "formal_parameter" => {
                    let ty = param
                        .child_by_field_name("type")
                        .map(|t| self.ty(t))
                        .unwrap_or(TypeExpr::Unknown);
                    let ty = self.with_dimensions(param, ty);
                    let name = param
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default();
                    if bind {
                        self.bind(&name, ty.clone());
                    }
                    out.push(TypeExpr::Field {
                        base: Box::new(ty),
                        name,
                    });
                }
                "spread_parameter" => {
                    let mut element = TypeExpr::Unknown;
                    let mut name = String::new();
                    for child in named_children(param) {
                        match child.kind() {
                            "variable_declarator" => {
                                if let Some(n) = child.child_by_field_name("name") {
                                    name = self.text(n).to_string();
                                }
                            }
                            "modifiers" => {}
                            _ if element.is_unknown() => element = self.ty(child),
                            _ => {}
                        }
                    }
                    let ty = array_of(element);
                    if bind {
                        self.bind(&name, ty.clone());
                    }
                    out.push(TypeExpr::Field {
                        base: Box::new(ty),
                        name: format!("*{name}"),
                    });
                }
                _ => {}
            }
        }
        out
    }

    fn method(&mut self, node: Node, constructor: bool) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let mut decorators = self.modifiers(node);
        let in_interface = self
            .classes
            .last()
            .map(|c| self.out.symbols[c.index].kind == SymbolKind::Interface)
            .unwrap_or(false);
        if constructor {
            decorators.push(CONSTRUCTOR.to_string());
        }
        let is_static = decorators.iter().any(|d| d == "static");
        let declared_type = if constructor {
            None
        } else {
            node.child_by_field_name("type").map(|t| self.ty(t))
        };
        let declared_type = declared_type.map(|t| match node.child_by_field_name("dimensions") {
            Some(d) => (0..self.text(d).matches('[').count()).fold(t, |t, _| array_of(t)),
            None => t,
        });
        if in_interface && !is_static && node.child_by_field_name("body").is_none() {
            decorators.push("abstract".to_string());
        }
        let facts = SymbolFacts {
            declared_type,
            type_params: self.type_params(node.child_by_field_name("type_parameters")),
            has_receiver: !is_static,
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, SymbolKind::Method, decorators, facts);
        self.defs.push(index);
        // A method of a local or anonymous class sees the locals of the
        // method around it.
        self.push_scope();
        let params = match node.child_by_field_name("parameters") {
            Some(list) => self.parameters(list, true),
            None if node.kind() == "compact_constructor_declaration" => self
                .classes
                .last()
                .map(|c| self.out.symbols[c.index].facts.params.clone())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        if node.kind() == "compact_constructor_declaration" {
            for param in &params {
                if let TypeExpr::Field { base, name } = param {
                    self.bind(name.trim_start_matches('*'), (**base).clone());
                }
            }
        }
        self.out.symbols[index].facts.params = params;
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        if let Some(value) = node.child_by_field_name("value") {
            self.visit(value);
        }
        self.pop_scope();
        self.defs.pop();
    }

    // ------------------------------------------------------------------
    // Statements and expressions
    // ------------------------------------------------------------------

    fn visit_children(&mut self, node: Node) {
        for child in named_children(node) {
            self.visit(child);
        }
    }

    fn block(&mut self, node: Node) {
        self.push_scope();
        self.visit_children(node);
        self.pop_scope();
    }

    fn local_declaration(&mut self, node: Node) {
        let type_node = node.child_by_field_name("type");
        let inferred = type_node.is_some_and(|t| self.text(t) == "var");
        let declared = type_node.map(|t| self.ty(t)).unwrap_or(TypeExpr::Unknown);
        let mut cursor = node.walk();
        let declarators: Vec<Node> = node
            .children_by_field_name("declarator", &mut cursor)
            .collect();
        for declarator in declarators {
            let value = declarator
                .child_by_field_name("value")
                .map(|v| self.visit(v));
            let Some(name_node) = declarator.child_by_field_name("name") else {
                continue;
            };
            let name = self.text(name_node).to_string();
            let ty = if inferred {
                value.unwrap_or(TypeExpr::Unknown)
            } else {
                self.with_dimensions(declarator, declared.clone())
            };
            self.bind(&name, ty);
        }
    }

    /// Walk a node: record the calls in it and give the description of its
    /// value's type (`Unknown` for a statement).
    fn visit(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "line_comment" | "block_comment" => TypeExpr::Unknown,
            kind if is_type_declaration(kind) => {
                self.type_declaration(node);
                TypeExpr::Unknown
            }
            "block" | "constructor_body" | "switch_block" => {
                self.block(node);
                TypeExpr::Unknown
            }
            "local_variable_declaration" => {
                self.local_declaration(node);
                TypeExpr::Unknown
            }
            "for_statement" => {
                self.push_scope();
                self.visit_children(node);
                self.pop_scope();
                TypeExpr::Unknown
            }
            "enhanced_for_statement" => {
                let value = node
                    .child_by_field_name("value")
                    .map(|v| self.visit(v))
                    .unwrap_or(TypeExpr::Unknown);
                self.push_scope();
                if let Some(name) = node.child_by_field_name("name") {
                    let declared = node.child_by_field_name("type");
                    let ty = match declared {
                        Some(t) if self.text(t) != "var" => self.with_dimensions(node, self.ty(t)),
                        _ => marker_with(EACH, vec![value]),
                    };
                    let name = self.text(name).to_string();
                    self.bind(&name, ty);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body);
                }
                self.pop_scope();
                TypeExpr::Unknown
            }
            "catch_clause" => {
                self.push_scope();
                for child in named_children(node) {
                    if child.kind() == "catch_formal_parameter" {
                        let types: Vec<TypeExpr> = named_children(child)
                            .into_iter()
                            .filter(|c| c.kind() == "catch_type")
                            .flat_map(named_children)
                            .map(|t| self.ty(t))
                            .collect();
                        let ty = match types.len() {
                            1 => types.into_iter().next().unwrap_or(TypeExpr::Unknown),
                            _ => TypeExpr::Union(types),
                        };
                        if let Some(name) = child.child_by_field_name("name") {
                            let name = self.text(name).to_string();
                            self.bind(&name, ty);
                        }
                    } else {
                        self.visit(child);
                    }
                }
                self.pop_scope();
                TypeExpr::Unknown
            }
            "try_with_resources_statement" => {
                self.push_scope();
                self.visit_children(node);
                self.pop_scope();
                TypeExpr::Unknown
            }
            "resource" => {
                let value = node
                    .child_by_field_name("value")
                    .map(|v| self.visit(v))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(name) = node.child_by_field_name("name") {
                    let ty = match node.child_by_field_name("type") {
                        Some(t) if self.text(t) != "var" => self.ty(t),
                        _ => value,
                    };
                    let name = self.text(name).to_string();
                    self.bind(&name, ty);
                } else {
                    self.visit_children(node);
                }
                TypeExpr::Unknown
            }
            "explicit_constructor_invocation" => {
                // `this(…)` and `super(…)` run a constructor without naming
                // it; only the calls in the arguments are recorded.
                if let Some(object) = node.child_by_field_name("object") {
                    self.visit(object);
                }
                if let Some(args) = node.child_by_field_name("arguments") {
                    self.arguments(args);
                }
                TypeExpr::Unknown
            }
            "method_invocation" => self.method_invocation(node),
            "object_creation_expression" => self.object_creation(node),
            "lambda_expression" => self.lambda(node),
            "method_reference" => {
                if let Some(first) = named_children(node).first() {
                    if !matches!(
                        first.kind(),
                        "type_identifier" | "scoped_type_identifier" | "generic_type"
                    ) {
                        self.visit(*first);
                    }
                }
                marker(METHOD_REF)
            }
            "identifier" => self.name_value(self.text(node)),
            "this" => marker(THIS),
            "super" => marker(SUPER),
            "field_access" => self.field_access(node),
            "scoped_identifier" => {
                let mut path = Vec::new();
                self.type_path(node, &mut path);
                self.path_value(path)
            }
            "array_access" => {
                let array = node
                    .child_by_field_name("array")
                    .map(|a| self.visit(a))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(index) = node.child_by_field_name("index") {
                    self.visit(index);
                }
                TypeExpr::Inner(Box::new(array))
            }
            "parenthesized_expression" => named_children(node)
                .first()
                .map(|inner| self.visit(*inner))
                .unwrap_or(TypeExpr::Unknown),
            "cast_expression" => {
                if let Some(value) = node.child_by_field_name("value") {
                    self.visit(value);
                }
                node.child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "ternary_expression" => {
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.visit(condition);
                }
                let a = node
                    .child_by_field_name("consequence")
                    .map(|n| self.visit(n))
                    .unwrap_or(TypeExpr::Unknown);
                let b = node
                    .child_by_field_name("alternative")
                    .map(|n| self.visit(n))
                    .unwrap_or(TypeExpr::Unknown);
                TypeExpr::Union(vec![a, b])
            }
            "binary_expression" => {
                let left = node
                    .child_by_field_name("left")
                    .map(|n| self.visit(n))
                    .unwrap_or(TypeExpr::Unknown);
                let right = node
                    .child_by_field_name("right")
                    .map(|n| self.visit(n))
                    .unwrap_or(TypeExpr::Unknown);
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                match op {
                    "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => {
                        TypeExpr::named("boolean")
                    }
                    _ => operator(op, vec![left, right]),
                }
            }
            "unary_expression" => {
                let operand = node
                    .child_by_field_name("operand")
                    .map(|n| self.visit(n))
                    .unwrap_or(TypeExpr::Unknown);
                let op = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                if op == "!" {
                    TypeExpr::named("boolean")
                } else {
                    operator("unary", vec![operand])
                }
            }
            "update_expression" => named_children(node)
                .first()
                .map(|n| self.visit(*n))
                .map(|t| operator("unary", vec![t]))
                .unwrap_or(TypeExpr::Unknown),
            "assignment_expression" => {
                let left = node
                    .child_by_field_name("left")
                    .map(|n| self.visit(n))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(right) = node.child_by_field_name("right") {
                    self.visit(right);
                }
                left
            }
            "instanceof_expression" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.visit(left);
                }
                if let (Some(name), Some(right)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("right"),
                ) {
                    let ty = self.ty(right);
                    let name = self.text(name).to_string();
                    self.bind(&name, ty);
                }
                TypeExpr::named("boolean")
            }
            "string_literal" | "text_block" => path_type(&["java", "lang", "String"]),
            "character_literal" => TypeExpr::named("char"),
            "decimal_integer_literal"
            | "hex_integer_literal"
            | "octal_integer_literal"
            | "binary_integer_literal" => {
                let text = self.text(node);
                if text.ends_with('l') || text.ends_with('L') {
                    TypeExpr::named("long")
                } else {
                    marker(INT)
                }
            }
            "decimal_floating_point_literal" | "hex_floating_point_literal" => {
                let text = self.text(node);
                if text.ends_with('f') || text.ends_with('F') {
                    TypeExpr::named("float")
                } else {
                    TypeExpr::named("double")
                }
            }
            "true" | "false" => TypeExpr::named("boolean"),
            "null_literal" => marker(NULL),
            "class_literal" => {
                let target = named_children(node)
                    .first()
                    .map(|t| self.ty(*t))
                    .unwrap_or(TypeExpr::Unknown);
                marker_with(CLASS_LITERAL, vec![target])
            }
            "array_creation_expression" => {
                let element = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                let mut dims = 0;
                let mut cursor = node.walk();
                let children: Vec<Node> = node.named_children(&mut cursor).collect();
                for child in children {
                    match child.kind() {
                        "dimensions_expr" => {
                            dims += 1;
                            self.visit_children(child);
                        }
                        "dimensions" => dims += self.text(child).matches('[').count(),
                        "array_initializer" => {
                            self.visit_children(child);
                        }
                        _ => {}
                    }
                }
                (0..dims.max(1)).fold(element, |t, _| array_of(t))
            }
            "array_initializer" => {
                self.visit_children(node);
                TypeExpr::Unknown
            }
            "switch_expression" => {
                self.visit_children(node);
                TypeExpr::Unknown
            }
            "class_body" => {
                // An anonymous body outside `new` (not expected).
                TypeExpr::Unknown
            }
            "marker_annotation" | "annotation" | "modifiers" => TypeExpr::Unknown,
            _ => {
                self.visit_children(node);
                TypeExpr::Unknown
            }
        }
    }

    /// The value of a dotted chain of names: a local's field, or something
    /// only the resolver can name.
    fn path_value(&self, path: Vec<String>) -> TypeExpr {
        let Some(head) = path.first() else {
            return TypeExpr::Unknown;
        };
        match self.lookup(head) {
            Some(local) => path[1..]
                .iter()
                .fold(local.clone(), |base, name| TypeExpr::Field {
                    base: Box::new(base),
                    name: name.clone(),
                }),
            None => TypeExpr::Item { path },
        }
    }

    /// `a.b.c` as a list of names, when it is written as one.
    fn dotted(&self, node: Node, out: &mut Vec<String>) -> bool {
        match node.kind() {
            "identifier" => {
                out.push(self.text(node).to_string());
                true
            }
            "field_access" => {
                let (Some(object), Some(field)) = (
                    node.child_by_field_name("object"),
                    node.child_by_field_name("field"),
                ) else {
                    return false;
                };
                if field.kind() != "identifier" || !self.dotted(object, out) {
                    return false;
                }
                out.push(self.text(field).to_string());
                true
            }
            "scoped_identifier" => {
                self.type_path(node, out);
                true
            }
            _ => false,
        }
    }

    fn field_access(&mut self, node: Node) -> TypeExpr {
        let mut path = Vec::new();
        if self.dotted(node, &mut path) {
            return self.path_value(path);
        }
        let Some(object) = node.child_by_field_name("object") else {
            return TypeExpr::Unknown;
        };
        let Some(field) = node.child_by_field_name("field") else {
            return TypeExpr::Unknown;
        };
        match field.kind() {
            // `Outer.this`
            "this" => marker_with(THIS, vec![TypeExpr::named(self.text(object))]),
            "super" => marker_with(SUPER, vec![TypeExpr::named(self.text(object))]),
            _ => {
                let base = self.visit(object);
                TypeExpr::Field {
                    base: Box::new(base),
                    name: self.text(field).to_string(),
                }
            }
        }
    }

    fn arguments(&mut self, list: Node) -> Vec<TypeExpr> {
        named_children(list)
            .into_iter()
            .map(|arg| self.visit(arg))
            .collect()
    }

    fn method_invocation(&mut self, node: Node) -> TypeExpr {
        let Some(name_node) = node.child_by_field_name("name") else {
            self.visit_children(node);
            return TypeExpr::Unknown;
        };
        let name = self.text(name_node).to_string();
        let object = node.child_by_field_name("object");
        let receiver = match object {
            None => TypeExpr::Unknown,
            Some(object) => {
                // `I.super.m()` is written as a method invocation whose
                // object is `I` followed by `super`.
                let mut cursor = node.walk();
                let has_super = node
                    .children(&mut cursor)
                    .any(|c| c.kind() == "super" && c.id() != object.id());
                if has_super {
                    marker_with(SUPER, vec![TypeExpr::named(self.text(object))])
                } else {
                    self.visit(object)
                }
            }
        };
        let type_args = node
            .child_by_field_name("type_arguments")
            .map(|t| self.type_arguments(t))
            .unwrap_or_default();
        let args = node
            .child_by_field_name("arguments")
            .map(|a| self.arguments(a))
            .unwrap_or_default();
        let form = if object.is_some() {
            CallForm::Method
        } else {
            CallForm::Free
        };
        let receiver_written = object.map(|o| receiver_text(self.text(o)));
        let callee_name = match &receiver_written {
            Some(r) => format!("{r}.{name}"),
            None => name.clone(),
        };
        let arg_count = args.len() as u32;
        let row = call_row(receiver, args, type_args);
        self.push_call(
            name_node,
            callee_name,
            form,
            receiver_written,
            &row,
            arg_count,
        );
        call_value(form, &name, &row)
    }

    fn object_creation(&mut self, node: Node) -> TypeExpr {
        let Some(type_node) = node.child_by_field_name("type") else {
            self.visit_children(node);
            return TypeExpr::Unknown;
        };
        // `outer.new Inner()`: the object is walked for its calls.
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in &children {
            if child.end_byte() <= type_node.start_byte()
                && !matches!(
                    child.kind(),
                    "type_arguments" | "marker_annotation" | "annotation"
                )
            {
                self.visit(*child);
            }
        }
        let ty = self.ty(type_node);
        let type_args = node
            .child_by_field_name("type_arguments")
            .map(|t| self.type_arguments(t))
            .unwrap_or_default();
        let args = node
            .child_by_field_name("arguments")
            .map(|a| self.arguments(a))
            .unwrap_or_default();
        // The class name is the last identifier of the type.
        let name_node = last_type_identifier(type_node);
        let path = match &ty {
            TypeExpr::Named { path, .. } => path.join("."),
            _ => self.text(type_node).to_string(),
        };
        let arg_count = args.len() as u32;
        let row = call_row(ty.clone(), args, type_args);
        if let Some(name_node) = name_node {
            self.push_call(name_node, path, CallForm::New, None, &row, arg_count);
        }
        if let Some(body) = children.iter().find(|c| c.kind() == "class_body") {
            self.anonymous_class(*body, ty.clone());
        }
        ty
    }

    fn anonymous_class(&mut self, body: Node, parent: TypeExpr) {
        let index = self.symbol(
            body,
            "<anonymous>",
            SymbolKind::Class,
            vec![ANONYMOUS.to_string()],
            SymbolFacts::default(),
        );
        let mut path = self
            .classes
            .last()
            .map(|c| c.path.clone())
            .unwrap_or_default();
        path.push("<anonymous>".to_string());
        let child_ty = TypeExpr::Named {
            path: path.clone(),
            args: Vec::new(),
        };
        self.heritage(&child_ty, index, parent, HeritageKind::Extends);
        self.defs.push(index);
        self.classes.push(ClassCtx { index, path });
        // The body sees the enclosing method's locals (effectively final).
        self.class_body(body, "<anonymous>");
        self.classes.pop();
        self.defs.pop();
    }

    fn lambda(&mut self, node: Node) -> TypeExpr {
        self.push_scope();
        let mut arity = 0;
        if let Some(params) = node.child_by_field_name("parameters") {
            match params.kind() {
                "identifier" => {
                    arity = 1;
                    let name = self.text(params).to_string();
                    self.bind(&name, TypeExpr::Unknown);
                }
                "formal_parameters" => {
                    arity = self.parameters(params, true).len();
                }
                _ => {
                    for param in named_children(params) {
                        if param.kind() == "identifier" {
                            arity += 1;
                            let name = self.text(param).to_string();
                            self.bind(&name, TypeExpr::Unknown);
                        }
                    }
                }
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.pop_scope();
        marker_with(LAMBDA, vec![TypeExpr::Unknown; arity])
    }

    fn push_call(
        &mut self,
        name_node: Node,
        callee_name: String,
        form: CallForm,
        receiver: Option<String>,
        row: &TypeExpr,
        arg_count: u32,
    ) {
        let caller_index = self.defs.last().copied();
        let caller_name = caller_index
            .map(|i| self.out.symbols[i].qualified_name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        let position = name_node.start_position();
        self.out.calls.push(ParsedCall {
            caller_name,
            callee_name,
            line: position.row as u32 + 1,
            col: Some(position.column as u32),
            form,
            qualifier: None,
            receiver,
            receiver_type: Some(row.clone()),
            caller_index,
            module: Vec::new(),
            arg_count: Some(arg_count),
        });
    }
}

/// The identifier naming the class in `new a.b.C<T>()`.
fn last_type_identifier(node: Node) -> Option<Node> {
    match node.kind() {
        "type_identifier" | "identifier" => Some(node),
        "generic_type" | "scoped_type_identifier" | "annotated_type" => {
            let mut cursor = node.walk();
            let children: Vec<Node> = node.named_children(&mut cursor).collect();
            children
                .into_iter()
                .rev()
                .filter(|c| {
                    !matches!(
                        c.kind(),
                        "type_arguments" | "marker_annotation" | "annotation"
                    )
                })
                .find_map(last_type_identifier)
        }
        _ => None,
    }
}
