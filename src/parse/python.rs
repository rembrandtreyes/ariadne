//! Python parser.
//!
//! Extracts symbols, imports and calls. For every call it keeps the receiver
//! as written and a syntactic description of its type, built from
//! annotations, assignments, `self` attributes and loop targets. Nothing is
//! resolved here; `crate::resolve` evaluates these facts against the index.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::types::{
    BindingKind, CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedBinding,
    ParsedCall, ParsedField, ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind,
    TypeExpr,
};
use crate::parse::LanguageParser;

pub struct PythonParser;

impl Default for PythonParser {
    fn default() -> Self {
        Self::new()
    }
}

impl PythonParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for PythonParser {
    fn language(&self) -> Language {
        Language::Python
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_python::LANGUAGE.into())?;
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
            scopes: vec![HashMap::new()],
            returns: Vec::new(),
            self_names: Vec::new(),
            declaring: false,
        };
        walker.block(root);
        Ok(walker.out)
    }
}

/// How deep a locally inferred type description may nest.
const MAX_TYPE_DEPTH: usize = 12;

#[derive(Clone, Copy, PartialEq)]
enum DefKind {
    Class,
    Function,
}

struct Walker<'a> {
    src: &'a str,
    out: ParseResult,
    /// Enclosing definitions, innermost last: (symbol index, kind).
    defs: Vec<(usize, DefKind)>,
    /// Variable bindings. The first scope is the module's; each function
    /// adds one, and closures see the scopes outside them.
    scopes: Vec<HashMap<String, TypeExpr>>,
    /// Types of the `return` expressions seen in each enclosing function.
    returns: Vec<Vec<TypeExpr>>,
    /// Name of the instance parameter (`self`) of each enclosing method,
    /// with the class's symbol index.
    self_names: Vec<(String, usize)>,
    /// True while binding the target of an annotated assignment.
    declaring: bool,
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    fn enclosing_class(&self) -> Option<usize> {
        match self.defs.last() {
            Some((index, DefKind::Class)) => Some(*index),
            _ => None,
        }
    }

    fn qualified(&self, name: &str) -> (String, Option<String>) {
        match self.defs.last() {
            Some((parent, _)) => {
                let parent = self.out.symbols[*parent].qualified_name.clone();
                (format!("{}.{}", parent, name), Some(parent))
            }
            None => (name.to_string(), None),
        }
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    fn block(&mut self, node: Node) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.statement(child);
        }
    }

    fn statement(&mut self, node: Node) {
        match node.kind() {
            "function_definition" => self.function(node, Vec::new(), node),
            "class_definition" => self.class(node, Vec::new(), node),
            "decorated_definition" => {
                let mut decorators = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "decorator" {
                        let text = self.text(child).trim();
                        decorators.push(text.strip_prefix('@').unwrap_or(text).to_string());
                        // A decorator such as `@app.route("/")` is a call
                        // made where the definition is written.
                        self.children(child);
                    }
                }
                if let Some(definition) = node.child_by_field_name("definition") {
                    match definition.kind() {
                        "function_definition" => self.function(definition, decorators, node),
                        "class_definition" => self.class(definition, decorators, node),
                        _ => {}
                    }
                }
            }
            "import_statement" => self.import(node),
            "import_from_statement" => self.import_from(node),
            "future_import_statement"
            | "comment"
            | "pass_statement"
            | "global_statement"
            | "nonlocal_statement" => {}
            "expression_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.expr(child);
                }
            }
            "return_statement" => {
                let ty = node
                    .named_child(0)
                    .map(|v| self.expr(v))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(returns) = self.returns.last_mut() {
                    if !ty.is_unknown() && returns.len() < 4 && !returns.contains(&ty) {
                        returns.push(ty);
                    }
                }
            }
            "for_statement" => {
                let iterated = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(left) = node.child_by_field_name("left") {
                    self.bind(left, TypeExpr::Inner(Box::new(iterated)));
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.block(body);
                }
                if let Some(alternative) = node.child_by_field_name("alternative") {
                    self.children(alternative);
                }
            }
            "with_statement" => {
                let enter = if node.child(0).is_some_and(|c| c.kind() == "async") {
                    "__aenter__"
                } else {
                    "__enter__"
                };
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "with_clause" => self.with_clause(child, enter),
                        "block" => self.block(child),
                        _ => {}
                    }
                }
            }
            "try_statement" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "block" => self.block(child),
                        "except_clause" | "except_group_clause" => self.except_clause(child),
                        _ => self.children(child),
                    }
                }
            }
            "if_statement" | "while_statement" | "elif_clause" | "else_clause"
            | "finally_clause" | "match_statement" | "case_clause" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "block" {
                        self.block(child);
                    } else if matches!(
                        child.kind(),
                        "elif_clause" | "else_clause" | "case_clause" | "finally_clause"
                    ) {
                        self.statement(child);
                    } else {
                        self.expr(child);
                    }
                }
            }
            "block" => self.block(node),
            _ => {
                self.expr(node);
            }
        }
    }

    fn with_clause(&mut self, clause: Node, enter: &str) {
        let mut cursor = clause.walk();
        for item in clause.named_children(&mut cursor) {
            let Some(value) = item.child_by_field_name("value") else {
                self.children(item);
                continue;
            };
            if value.kind() == "as_pattern" {
                let manager = value
                    .named_child(0)
                    .map(|v| self.expr(v))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(alias) = value.child_by_field_name("alias") {
                    if let Some(target) = alias.named_child(0) {
                        // The name holds what entering the manager returns.
                        let entered = TypeExpr::Call {
                            form: CallForm::Method,
                            name: enter.to_string(),
                            qualifier: Vec::new(),
                            receiver: Some(Box::new(manager)),
                        };
                        self.bind(target, entered);
                    }
                }
            } else {
                self.expr(value);
            }
        }
    }

    fn except_clause(&mut self, clause: Node) {
        let mut cursor = clause.walk();
        for child in clause.named_children(&mut cursor) {
            match child.kind() {
                "block" => self.block(child),
                "as_pattern" => {
                    let ty = child
                        .named_child(0)
                        .map(|t| self.annotation(t))
                        .unwrap_or(TypeExpr::Unknown);
                    if let Some(alias) = child.child_by_field_name("alias") {
                        if let Some(target) = alias.named_child(0) {
                            self.bind(target, ty);
                        }
                    }
                }
                _ => {
                    self.expr(child);
                }
            }
        }
    }

    fn class(&mut self, node: Node, decorators: Vec<String>, outer: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let (qualified_name, parent_name) = self.qualified(&name);
        let index = self.out.symbols.len();
        self.out.symbols.push(ParsedSymbol {
            name: name.clone(),
            qualified_name,
            kind: SymbolKind::Class,
            line_start: outer.start_position().row as u32 + 1,
            line_end: node.end_position().row as u32 + 1,
            is_exported: self.defs.is_empty() && !name.starts_with('_'),
            signature: format!("class {}", name),
            decorators,
            parent_name,
            parent_index: self.defs.last().map(|(i, _)| *i),
            facts: SymbolFacts::default(),
        });
        // A class statement binds its name like an assignment.
        if let Some(scope) = self.scopes.last_mut() {
            scope.remove(&name);
        }

        if let Some(bases) = node.child_by_field_name("superclasses") {
            let mut cursor = bases.walk();
            for base in bases.named_children(&mut cursor) {
                if base.kind() == "keyword_argument" {
                    if let Some(value) = base.child_by_field_name("value") {
                        self.expr(value);
                    }
                    continue;
                }
                let parent = self.annotation(base);
                self.expr(base);
                if !parent.is_unknown() {
                    self.out.heritage.push(ParsedHeritage {
                        module: Vec::new(),
                        child: TypeExpr::named(&name),
                        child_index: Some(index),
                        parent,
                        kind: HeritageKind::Extends,
                        type_params: Vec::new(),
                        assoc_types: Vec::new(),
                    });
                }
            }
        }

        self.defs.push((index, DefKind::Class));
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        self.defs.pop();
    }

    fn function(&mut self, node: Node, decorators: Vec<String>, outer: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let class = self.enclosing_class();
        let (qualified_name, parent_name) = self.qualified(&name);
        let is_static = decorators.iter().any(|d| d == "staticmethod");

        let mut facts = SymbolFacts {
            declared_type: node
                .child_by_field_name("return_type")
                .map(|t| self.annotation(t)),
            ..SymbolFacts::default()
        };

        // Parameters.
        let mut scope: HashMap<String, TypeExpr> = HashMap::new();
        let mut self_name: Option<String> = None;
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut cursor = params.walk();
            for (position, param) in params.named_children(&mut cursor).enumerate() {
                let (param_name, ty) = self.parameter(param);
                let Some(param_name) = param_name else {
                    continue;
                };
                if position == 0 && class.is_some() && !is_static {
                    // `self` or `cls`: the class itself. Both resolve
                    // methods the same way.
                    facts.has_receiver = true;
                    self_name = Some(param_name.clone());
                    scope.insert(param_name, TypeExpr::named("Self"));
                    // `def m(self: T) -> T` returns the receiver.
                    if !ty.is_unknown() && facts.declared_type.as_ref() == Some(&ty) {
                        facts.declared_type = Some(TypeExpr::named("Self"));
                    }
                    continue;
                }
                facts.params.push(ty.clone());
                scope.insert(param_name, ty);
            }
        }

        let index = self.out.symbols.len();
        self.out.symbols.push(ParsedSymbol {
            name: name.clone(),
            qualified_name,
            kind: if class.is_some() {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            },
            line_start: outer.start_position().row as u32 + 1,
            line_end: node.end_position().row as u32 + 1,
            // Only top-level functions are module exports.
            is_exported: self.defs.is_empty() && !name.starts_with('_'),
            signature: first_line(self.text(node)),
            decorators,
            parent_name,
            parent_index: self.defs.last().map(|(i, _)| *i),
            facts,
        });
        // A `def` binds its name: it hides an earlier variable of that name.
        if let Some(outer_scope) = self.scopes.last_mut() {
            outer_scope.remove(&name);
        }

        self.defs.push((index, DefKind::Function));
        self.scopes.push(scope);
        self.returns.push(Vec::new());
        if let (Some(self_name), Some(class)) = (&self_name, class) {
            self.self_names.push((self_name.clone(), class));
        }
        // Default values are evaluated in the enclosing scope, but walking
        // them here keeps their calls attributed to this definition's line
        // range, which is where they are written.
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        if self_name.is_some() && class.is_some() {
            self.self_names.pop();
        }
        let returns = self.returns.pop().unwrap_or_default();
        self.scopes.pop();
        self.defs.pop();

        // Without a return annotation, the returned expressions say what the
        // function gives back.
        if self.out.symbols[index].facts.declared_type.is_none() && !returns.is_empty() {
            let inferred = if returns.len() == 1 {
                returns.into_iter().next().unwrap_or(TypeExpr::Unknown)
            } else {
                TypeExpr::Union(returns)
            };
            if inferred.depth() <= MAX_TYPE_DEPTH {
                self.out.symbols[index].facts.declared_type = Some(inferred);
            }
        }
    }

    /// Name and declared type of one parameter.
    fn parameter(&mut self, param: Node) -> (Option<String>, TypeExpr) {
        match param.kind() {
            "identifier" => (Some(self.text(param).to_string()), TypeExpr::Unknown),
            "typed_parameter" => {
                let name = param
                    .named_child(0)
                    .filter(|n| n.kind() == "identifier")
                    .map(|n| self.text(n).to_string());
                let ty = param
                    .child_by_field_name("type")
                    .map(|t| self.annotation(t))
                    .unwrap_or(TypeExpr::Unknown);
                (name, ty)
            }
            "default_parameter" | "typed_default_parameter" => {
                let name = param
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string());
                let declared = param
                    .child_by_field_name("type")
                    .map(|t| self.annotation(t));
                let value = param
                    .child_by_field_name("value")
                    .map(|v| self.expr(v))
                    .unwrap_or(TypeExpr::Unknown);
                (name, declared.unwrap_or(value))
            }
            _ => (None, TypeExpr::Unknown),
        }
    }

    // ------------------------------------------------------------------
    // Imports
    // ------------------------------------------------------------------

    fn import(&mut self, node: Node) {
        let line = node.start_position().row as u32 + 1;
        let at_module_level = self.defs.is_empty();
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            let (module, alias) = match child.kind() {
                "dotted_name" => (self.text(child).to_string(), None),
                "aliased_import" => (
                    child
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default(),
                    child
                        .child_by_field_name("alias")
                        .map(|a| self.text(a).to_string()),
                ),
                _ => continue,
            };
            if module.is_empty() {
                continue;
            }
            let segments: Vec<String> = module.split('.').map(str::to_string).collect();
            // `import a.b` binds `a`; `import a.b as c` binds `c` to `a.b`.
            let (name, target) = match &alias {
                Some(alias) => (alias.clone(), segments.clone()),
                None => (segments[0].clone(), vec![segments[0].clone()]),
            };
            self.out.imports.push(ParsedImport {
                imported_name: alias.clone().unwrap_or_else(|| module.clone()),
                module_path: module.clone(),
                line,
                is_external: true,
                original_name: alias.as_ref().map(|_| module.clone()),
                kind: crate::parse::types::ImportKind::Named,
            });
            self.bind_import(
                at_module_level,
                ParsedBinding {
                    module: Vec::new(),
                    name,
                    target,
                    kind: BindingKind::Module,
                    is_public: true,
                },
            );
        }
    }

    fn import_from(&mut self, node: Node) {
        let line = node.start_position().row as u32 + 1;
        let at_module_level = self.defs.is_empty();
        let Some(module_node) = node.child_by_field_name("module_name") else {
            return;
        };
        let module = self.text(module_node).to_string();
        let is_relative = module.starts_with('.');
        // Leading dots stay on the first segment: `..pkg.mod` → [`..pkg`, `mod`].
        let dots = module.chars().take_while(|c| *c == '.').count();
        let rest = &module[dots..];
        let mut base: Vec<String> = Vec::new();
        let mut parts = rest.split('.').filter(|p| !p.is_empty());
        match parts.next() {
            Some(first) => base.push(format!("{}{}", ".".repeat(dots), first)),
            None => base.push(".".repeat(dots)),
        }
        base.extend(parts.map(str::to_string));

        let mut cursor = node.walk();
        let mut any = false;
        for (i, child) in node.children(&mut cursor).enumerate() {
            if node.field_name_for_child(i as u32) == Some("module_name") {
                continue;
            }
            let (original, alias) = match child.kind() {
                "dotted_name" => (self.text(child).to_string(), None),
                "aliased_import" => (
                    child
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default(),
                    child
                        .child_by_field_name("alias")
                        .map(|a| self.text(a).to_string()),
                ),
                "wildcard_import" => {
                    any = true;
                    self.out.imports.push(ParsedImport {
                        imported_name: "*".to_string(),
                        module_path: module.clone(),
                        line,
                        is_external: !is_relative,
                        original_name: None,
                        kind: crate::parse::types::ImportKind::Named,
                    });
                    self.bind_import(
                        at_module_level,
                        ParsedBinding {
                            module: Vec::new(),
                            name: String::new(),
                            target: base.clone(),
                            kind: BindingKind::Glob,
                            is_public: true,
                        },
                    );
                    continue;
                }
                _ => continue,
            };
            if original.is_empty() {
                continue;
            }
            any = true;
            let local = alias.clone().unwrap_or_else(|| original.clone());
            self.out.imports.push(ParsedImport {
                imported_name: local.clone(),
                module_path: module.clone(),
                line,
                is_external: !is_relative,
                original_name: alias.as_ref().map(|_| original.clone()),
                kind: crate::parse::types::ImportKind::Named,
            });
            let mut target = base.clone();
            target.push(original);
            self.bind_import(
                at_module_level,
                ParsedBinding {
                    module: Vec::new(),
                    name: local,
                    target,
                    kind: BindingKind::Item,
                    is_public: true,
                },
            );
        }
        if !any {
            self.out.imports.push(ParsedImport {
                imported_name: module.clone(),
                module_path: module,
                line,
                is_external: !is_relative,
                original_name: None,
                kind: crate::parse::types::ImportKind::Named,
            });
        }
    }

    /// Record an import. At module level it is a fact the resolver reads; in
    /// a function body it is a local name for the imported path.
    fn bind_import(&mut self, at_module_level: bool, binding: ParsedBinding) {
        if at_module_level {
            if let Some(scope) = self.scopes.first_mut() {
                scope.remove(&binding.name);
            }
            self.out.bindings.push(binding);
        } else if binding.kind != BindingKind::Glob {
            let mut path = binding.target.clone();
            if binding.kind == BindingKind::Module {
                path.insert(0, "#module".to_string());
            } else {
                path.insert(0, "#from".to_string());
            }
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(binding.name, TypeExpr::Item { path });
            }
        }
    }

    // ------------------------------------------------------------------
    // Bindings
    // ------------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn bind(&mut self, target: Node, ty: TypeExpr) {
        let ty = if ty.depth() > MAX_TYPE_DEPTH {
            TypeExpr::Unknown
        } else {
            ty
        };
        match target.kind() {
            "identifier" => {
                let name = self.text(target).to_string();
                self.record_variable(&name, &ty);
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name, ty);
                }
            }
            "pattern_list" | "tuple_pattern" | "list_pattern" | "tuple" | "list" => {
                let mut cursor = target.walk();
                let children: Vec<Node> = target.named_children(&mut cursor).collect();
                for (index, child) in children.into_iter().enumerate() {
                    self.bind(
                        child,
                        TypeExpr::TupleElem {
                            base: Box::new(ty.clone()),
                            index,
                        },
                    );
                }
            }
            "attribute" => {
                // `self.name = value` declares a field of the class.
                let (Some(object), Some(attribute)) = (
                    target.child_by_field_name("object"),
                    target.child_by_field_name("attribute"),
                ) else {
                    return;
                };
                // `make().attr = v` calls `make`.
                if object.kind() != "identifier" {
                    self.expr(object);
                    return;
                }
                let Some((self_name, class)) = self.self_names.last().cloned() else {
                    return;
                };
                if object.kind() == "identifier" && self.text(object) == self_name {
                    let name = self.text(attribute).to_string();
                    self.record_field(class, name, ty);
                }
            }
            "list_splat_pattern" | "parenthesized_expression" => {
                if let Some(inner) = target.named_child(0) {
                    self.bind(inner, ty);
                }
            }
            // `d[f(x)] = v`: nothing is bound, but `f` is called.
            "subscript" => {
                self.expr(target);
            }
            _ => {}
        }
    }

    /// A module-level or class-level assignment is a fact other code can
    /// read: `app = Flask(__name__)`, `registry = Registry()`.
    fn record_variable(&mut self, name: &str, ty: &TypeExpr) {
        if ty.is_unknown() {
            return;
        }
        match self.defs.last() {
            None => {
                self.out
                    .fields
                    .retain(|f| !(f.owner_index.is_none() && f.name == name));
                self.out.fields.push(ParsedField {
                    module: Vec::new(),
                    owner: Vec::new(),
                    owner_index: None,
                    name: name.to_string(),
                    ty: ty.clone(),
                    kind: FieldKind::Field,
                });
            }
            Some((class, DefKind::Class)) => {
                let class = *class;
                self.record_field(class, name.to_string(), ty.clone());
            }
            _ => {}
        }
    }

    /// A declared type replaces an inferred one; otherwise the first known
    /// type of a field stands (`__init__` usually comes first).
    fn record_field(&mut self, class: usize, name: String, ty: TypeExpr) {
        if ty.is_unknown() {
            return;
        }
        let kind = if self.declaring {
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
            if existing.kind == FieldKind::Inferred && kind == FieldKind::Field {
                existing.ty = ty;
                existing.kind = kind;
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
    // Annotations
    // ------------------------------------------------------------------

    /// A type name whose first segment was imported inside a function body
    /// stands for the imported path.
    fn expand_local_import(&self, path: Vec<String>) -> Vec<String> {
        let Some(first) = path.first() else {
            return path;
        };
        match self.lookup(first) {
            Some(TypeExpr::Item { path: target })
                if target.first().is_some_and(|m| m.starts_with('#')) =>
            {
                target.iter().chain(path.iter().skip(1)).cloned().collect()
            }
            _ => path,
        }
    }

    /// Describe a type annotation (or a base-class expression).
    fn annotation(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "type" | "parenthesized_expression" => node
                .named_child(0)
                .map(|inner| self.annotation(inner))
                .unwrap_or(TypeExpr::Unknown),
            "identifier" => {
                let name = self.text(node);
                if name == "None" {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::Named {
                        path: self.expand_local_import(vec![name.to_string()]),
                        args: Vec::new(),
                    }
                }
            }
            "attribute" => {
                let mut path = Vec::new();
                if dotted_path(node, self.src, &mut path) {
                    TypeExpr::Named {
                        path: self.expand_local_import(path),
                        args: Vec::new(),
                    }
                } else {
                    TypeExpr::Unknown
                }
            }
            "string" | "concatenated_string" => {
                // A forward reference: `"Foo"` or `"pkg.Foo"`.
                let text = self.text(node);
                let inner = text.trim_matches(|c| c == '"' || c == '\'');
                let valid = !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
                if valid {
                    TypeExpr::Named {
                        path: inner.split('.').map(str::to_string).collect(),
                        args: Vec::new(),
                    }
                } else {
                    TypeExpr::Unknown
                }
            }
            "generic_type" | "subscript" => {
                let (base, args_node) = if node.kind() == "generic_type" {
                    (node.named_child(0), node.named_child(1))
                } else {
                    (
                        node.child_by_field_name("value"),
                        node.child_by_field_name("subscript"),
                    )
                };
                let TypeExpr::Named { path, .. } = base
                    .map(|b| self.annotation(b))
                    .unwrap_or(TypeExpr::Unknown)
                else {
                    return TypeExpr::Unknown;
                };
                let mut args = Vec::new();
                if node.kind() == "generic_type" {
                    if let Some(params) = args_node {
                        let mut cursor = params.walk();
                        for arg in params.named_children(&mut cursor) {
                            args.push(self.annotation(arg));
                        }
                    }
                } else {
                    let mut cursor = node.walk();
                    for (i, child) in node.children(&mut cursor).enumerate() {
                        if node.field_name_for_child(i as u32) == Some("subscript") {
                            if child.kind() == "tuple" {
                                let mut tc = child.walk();
                                for item in child.named_children(&mut tc) {
                                    args.push(self.annotation(item));
                                }
                            } else {
                                args.push(self.annotation(child));
                            }
                        }
                    }
                }
                TypeExpr::Named { path, args }
            }
            "union_type" | "binary_operator" => {
                let mut members = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match self.annotation(child) {
                        TypeExpr::Unknown => {}
                        TypeExpr::Union(inner) => members.extend(inner),
                        other => members.push(other),
                    }
                }
                match members.len() {
                    0 => TypeExpr::Unknown,
                    1 => members.remove(0),
                    _ => TypeExpr::Union(members),
                }
            }
            "member_type" => {
                let mut path = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if let TypeExpr::Named { path: part, .. } = self.annotation(child) {
                        path.extend(part);
                    }
                }
                TypeExpr::Named {
                    path,
                    args: Vec::new(),
                }
            }
            _ => TypeExpr::Unknown,
        }
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn children(&mut self, node: Node) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.expr(child);
        }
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
        let caller_index = self.defs.last().map(|(i, _)| *i);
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

    fn arguments(&mut self, args: Option<Node>) -> (u32, Option<TypeExpr>) {
        let Some(args) = args else { return (0, None) };
        if args.kind() != "argument_list" {
            // A bare generator expression: `f(x for x in xs)`.
            self.expr(args);
            return (1, None);
        }
        let mut count = 0;
        let mut first = None;
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if arg.kind() == "comment" {
                continue;
            }
            let ty = if arg.kind() == "keyword_argument" {
                arg.child_by_field_name("value")
                    .map(|v| self.expr(v))
                    .unwrap_or(TypeExpr::Unknown)
            } else {
                self.expr(arg)
            };
            if count == 0 {
                first = Some(ty);
            }
            count += 1;
        }
        (count, first)
    }

    fn call(&mut self, node: Node) -> TypeExpr {
        let Some(function) = node.child_by_field_name("function") else {
            return TypeExpr::Unknown;
        };
        let args = node.child_by_field_name("arguments");
        match function.kind() {
            "identifier" => {
                let name = self.text(function).to_string();
                if name == "super" {
                    self.arguments(args);
                    return TypeExpr::named("#super");
                }
                let local = self.lookup(&name).cloned();
                let before = self.out.calls.len();
                let (arg_count, first_arg) = self.arguments(args);
                // `cast(T, value)` has type `T`.
                if name == "cast" {
                    if let Some(type_arg) = args.and_then(|a| a.named_child(0)) {
                        let ty = self.annotation(type_arg);
                        if !ty.is_unknown() {
                            return ty;
                        }
                    }
                }
                let _ = first_arg;
                // A call through a local name carries what that name holds.
                self.emit_call(
                    function,
                    name.clone(),
                    CallForm::Free,
                    None,
                    local.clone(),
                    arg_count,
                );
                if let Some(call) = self.out.calls.pop() {
                    self.out.calls.insert(before, call);
                }
                match local {
                    Some(held) => TypeExpr::Call {
                        form: CallForm::Free,
                        name: "#value".to_string(),
                        qualifier: Vec::new(),
                        receiver: Some(Box::new(held)),
                    },
                    None => TypeExpr::Call {
                        form: CallForm::Free,
                        name,
                        qualifier: Vec::new(),
                        receiver: None,
                    },
                }
            }
            "attribute" => {
                let (Some(object), Some(attribute)) = (
                    function.child_by_field_name("object"),
                    function.child_by_field_name("attribute"),
                ) else {
                    return TypeExpr::Unknown;
                };
                let receiver_ty = self.expr(object);
                let name = self.text(attribute).to_string();
                let before = self.out.calls.len();
                let (arg_count, _) = self.arguments(args);
                self.emit_call(
                    attribute,
                    self.text(function).split_whitespace().collect::<String>(),
                    CallForm::Method,
                    Some(self.text(object).to_string()),
                    Some(receiver_ty.clone()),
                    arg_count,
                );
                if let Some(call) = self.out.calls.pop() {
                    self.out.calls.insert(before, call);
                }
                TypeExpr::Call {
                    form: CallForm::Method,
                    name,
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(receiver_ty)),
                }
            }
            _ => {
                self.expr(function);
                self.arguments(args);
                TypeExpr::Unknown
            }
        }
    }

    /// Walk an expression: emit the calls inside it and describe its type.
    fn expr(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "identifier" => {
                let name = self.text(node);
                match self.lookup(name) {
                    Some(ty) => ty.clone(),
                    None => TypeExpr::Item {
                        path: vec![name.to_string()],
                    },
                }
            }
            "attribute" => {
                let base = node
                    .child_by_field_name("object")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                let name = node
                    .child_by_field_name("attribute")
                    .map(|a| self.text(a).to_string())
                    .unwrap_or_default();
                TypeExpr::Field {
                    base: Box::new(base),
                    name,
                }
            }
            "call" => self.call(node),
            "await" | "parenthesized_expression" => node
                .named_child(0)
                .map(|c| self.expr(c))
                .unwrap_or(TypeExpr::Unknown),
            "assignment" => {
                let right = node.child_by_field_name("right");
                let is_alias = node
                    .child_by_field_name("type")
                    .is_some_and(|t| is_type_alias_marker(self.text(t)));
                let declared = match (is_alias, right) {
                    // `X: TypeAlias = A | B` makes `X` stand for `A | B`.
                    // An alias of one name is that name, whatever it is.
                    (true, Some(r)) if !matches!(r.kind(), "identifier" | "attribute") => {
                        Some(self.annotation(r))
                    }
                    (true, _) => None,
                    (false, _) => node.child_by_field_name("type").map(|t| self.annotation(t)),
                };
                let value = right.map(|r| self.expr(r)).unwrap_or(TypeExpr::Unknown);
                self.declaring = declared.is_some();
                let ty = declared.unwrap_or(value);
                if let Some(left) = node.child_by_field_name("left") {
                    self.bind(left, ty.clone());
                }
                self.declaring = false;
                ty
            }
            "augmented_assignment" => {
                if let Some(right) = node.child_by_field_name("right") {
                    self.expr(right);
                }
                if let Some(left) = node.child_by_field_name("left") {
                    if left.kind() != "identifier" {
                        self.expr(left);
                    }
                }
                TypeExpr::Unknown
            }
            "named_expression" => {
                let value = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(name) = node.child_by_field_name("name") {
                    self.bind(name, value.clone());
                }
                value
            }
            "subscript" => {
                let base = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v))
                    .unwrap_or(TypeExpr::Unknown);
                let mut cursor = node.walk();
                let mut is_slice = false;
                for (i, child) in node.children(&mut cursor).enumerate() {
                    if node.field_name_for_child(i as u32) == Some("subscript") {
                        is_slice |= child.kind() == "slice";
                        self.expr(child);
                    }
                }
                if is_slice {
                    base
                } else {
                    // Indexing is `__getitem__`: an element of a sequence,
                    // a value of a mapping.
                    TypeExpr::Call {
                        form: CallForm::Method,
                        name: "__getitem__".to_string(),
                        qualifier: Vec::new(),
                        receiver: Some(Box::new(base)),
                    }
                }
            }
            "conditional_expression" => {
                // `a if cond else b`
                let mut cursor = node.walk();
                let parts: Vec<Node> = node.named_children(&mut cursor).collect();
                let mut members = Vec::new();
                for (i, part) in parts.iter().enumerate() {
                    let ty = self.expr(*part);
                    if i != 1 && !ty.is_unknown() {
                        members.push(ty);
                    }
                }
                union_of(members)
            }
            "boolean_operator" => {
                let left = node
                    .child_by_field_name("left")
                    .map(|l| self.expr(l))
                    .unwrap_or(TypeExpr::Unknown);
                let right = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                union_of(
                    [left, right]
                        .into_iter()
                        .filter(|t| !t.is_unknown())
                        .collect(),
                )
            }
            "lambda" => {
                let mut scope = HashMap::new();
                if let Some(params) = node.child_by_field_name("parameters") {
                    let mut cursor = params.walk();
                    for param in params.named_children(&mut cursor) {
                        let name = match param.kind() {
                            "identifier" => Some(self.text(param).to_string()),
                            _ => param
                                .child_by_field_name("name")
                                .map(|n| self.text(n).to_string()),
                        };
                        if let Some(name) = name {
                            scope.insert(name, TypeExpr::Unknown);
                        }
                    }
                }
                self.scopes.push(scope);
                if let Some(body) = node.child_by_field_name("body") {
                    self.expr(body);
                }
                self.scopes.pop();
                TypeExpr::Unknown
            }
            "list_comprehension"
            | "set_comprehension"
            | "generator_expression"
            | "dictionary_comprehension" => {
                self.scopes.push(HashMap::new());
                let mut cursor = node.walk();
                let children: Vec<Node> = node.named_children(&mut cursor).collect();
                // Clauses bind names the element expression uses.
                for child in &children {
                    match child.kind() {
                        "for_in_clause" => {
                            let iterated = child
                                .child_by_field_name("right")
                                .map(|r| self.expr(r))
                                .unwrap_or(TypeExpr::Unknown);
                            if let Some(left) = child.child_by_field_name("left") {
                                self.bind_local(left, TypeExpr::Inner(Box::new(iterated)));
                            }
                        }
                        "if_clause" => self.children(*child),
                        _ => {}
                    }
                }
                let mut element = TypeExpr::Unknown;
                if let Some(body) = node.child_by_field_name("body") {
                    element = self.expr(body);
                }
                self.scopes.pop();
                if node.kind() == "dictionary_comprehension" {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::Named {
                        path: vec!["list".to_string()],
                        args: vec![element],
                    }
                }
            }
            "list" | "set" | "tuple" => {
                let mut items = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    items.push(self.expr(child));
                }
                if node.kind() == "tuple" {
                    TypeExpr::Tuple(items)
                } else {
                    TypeExpr::Named {
                        path: vec!["list".to_string()],
                        args: vec![items.into_iter().next().unwrap_or(TypeExpr::Unknown)],
                    }
                }
            }
            "string" | "concatenated_string" => {
                // f-strings contain expressions.
                self.children(node);
                TypeExpr::named("str")
            }
            "function_definition"
            | "class_definition"
            | "decorated_definition"
            | "import_statement"
            | "import_from_statement"
            | "return_statement"
            | "for_statement"
            | "with_statement"
            | "try_statement"
            | "if_statement"
            | "while_statement"
            | "match_statement"
            | "expression_statement"
            | "block" => {
                self.statement(node);
                TypeExpr::Unknown
            }
            "comment" | "type" => TypeExpr::Unknown,
            _ => {
                self.children(node);
                TypeExpr::Unknown
            }
        }
    }

    /// Bind inside a comprehension: local to it, never a module or class fact.
    fn bind_local(&mut self, target: Node, ty: TypeExpr) {
        match target.kind() {
            "identifier" => {
                let name = self.text(target).to_string();
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name, ty);
                }
            }
            "pattern_list" | "tuple_pattern" | "tuple" => {
                let mut cursor = target.walk();
                let children: Vec<Node> = target.named_children(&mut cursor).collect();
                for (index, child) in children.into_iter().enumerate() {
                    self.bind_local(
                        child,
                        TypeExpr::TupleElem {
                            base: Box::new(ty.clone()),
                            index,
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

fn union_of(mut members: Vec<TypeExpr>) -> TypeExpr {
    members.dedup();
    match members.len() {
        0 => TypeExpr::Unknown,
        1 => members.remove(0),
        _ => TypeExpr::Union(members),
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

/// Collect `a.b.c` into segments. False when the expression is not a plain
/// dotted name.
fn dotted_path(node: Node, src: &str, out: &mut Vec<String>) -> bool {
    match node.kind() {
        "identifier" => {
            out.push(
                node.utf8_text(src.as_bytes())
                    .unwrap_or_default()
                    .to_string(),
            );
            true
        }
        "attribute" => {
            let (Some(object), Some(attribute)) = (
                node.child_by_field_name("object"),
                node.child_by_field_name("attribute"),
            ) else {
                return false;
            };
            if !dotted_path(object, src, out) {
                return false;
            }
            out.push(
                attribute
                    .utf8_text(src.as_bytes())
                    .unwrap_or_default()
                    .to_string(),
            );
            true
        }
        _ => false,
    }
}

/// The annotation that marks an assignment as a type alias.
fn is_type_alias_marker(annotation: &str) -> bool {
    let text = annotation.trim();
    text == "TypeAlias" || text.ends_with(".TypeAlias")
}
