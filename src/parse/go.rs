//! Go: symbols, imports and calls, with the facts the resolver needs.
//!
//! Every call is recorded as written, with the receiver's type described
//! from syntax: declared types of parameters, results, variables and struct
//! fields, `:=` from the value assigned, `range` from what is ranged over,
//! type switches and assertions. Struct fields, embedded fields and
//! embedded interfaces, package-level variables and the package clause are
//! recorded too. Nothing is resolved here; `crate::resolve::go` evaluates
//! these facts against the whole index.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::types::{
    BindingKind, CallForm, HeritageKind, Language, ParseResult, ParsedBinding, ParsedCall,
    ParsedField, ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};
use crate::parse::LanguageParser;

const MAX_TYPE_DEPTH: usize = 12;
const MAX_NAME: usize = 200;

pub struct GoParser;

impl Default for GoParser {
    fn default() -> Self {
        Self::new()
    }
}

impl GoParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for GoParser {
    fn language(&self) -> Language {
        Language::Go
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_go::LANGUAGE.into())?;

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
            package: String::new(),
            scopes: Vec::new(),
            caller: None,
            type_params: Vec::new(),
        };
        walker.file(root);
        Ok(walker.out)
    }
}

/// The type a type expression names, or the value an expression yields.
/// Pointers are transparent: a method set and a selector see through them.
struct Walker<'a> {
    src: &'a str,
    out: ParseResult,
    /// The package clause's name.
    package: String,
    /// Local scopes inside a function, innermost last: name → type.
    scopes: Vec<HashMap<String, TypeExpr>>,
    /// The function or method declaration calls are written in.
    caller: Option<usize>,
    /// Type parameters in scope.
    type_params: Vec<Vec<String>>,
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    fn line(node: Node) -> u32 {
        node.start_position().row as u32 + 1
    }

    fn module(&self) -> Vec<String> {
        if self.package.is_empty() {
            Vec::new()
        } else {
            vec![self.package.clone()]
        }
    }

    fn first_line(&self, node: Node) -> String {
        self.text(node)
            .lines()
            .next()
            .unwrap_or_default()
            .to_string()
    }

    // ------------------------------------------------------------------
    // Scopes
    // ------------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn bind(&mut self, name: &str, ty: TypeExpr) {
        if name == "_" || name.is_empty() {
            return;
        }
        let ty = if ty.depth() > MAX_TYPE_DEPTH {
            TypeExpr::Unknown
        } else {
            ty
        };
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), ty);
        }
    }

    fn is_type_param(&self, name: &str) -> bool {
        self.type_params
            .iter()
            .any(|params| params.iter().any(|p| p == name))
    }

    // ------------------------------------------------------------------
    // Types
    // ------------------------------------------------------------------

    fn ty(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "type_identifier" | "identifier" => {
                let name = self.text(node);
                if self.is_type_param(name) {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::named(name)
                }
            }
            "qualified_type" => {
                let package = node
                    .child_by_field_name("package")
                    .map(|p| self.text(p).to_string());
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n).to_string());
                match (package, name) {
                    (Some(package), Some(name)) => TypeExpr::Named {
                        path: vec![package, name],
                        args: Vec::new(),
                    },
                    _ => TypeExpr::Unknown,
                }
            }
            "selector_expression" => {
                // A qualified type written where an expression may stand.
                let operand = node.child_by_field_name("operand");
                let field = node.child_by_field_name("field");
                match (operand, field) {
                    (Some(o), Some(f)) if o.kind() == "identifier" => TypeExpr::Named {
                        path: vec![self.text(o).to_string(), self.text(f).to_string()],
                        args: Vec::new(),
                    },
                    _ => TypeExpr::Unknown,
                }
            }
            "pointer_type" | "parenthesized_type" => node
                .named_child(0)
                .map(|t| self.ty(t))
                .unwrap_or(TypeExpr::Unknown),
            "unary_expression" if self.has_token(node, "*") => node
                .child_by_field_name("operand")
                .map(|t| self.ty(t))
                .unwrap_or(TypeExpr::Unknown),
            "generic_type" => {
                let base = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                let args = node
                    .child_by_field_name("type_arguments")
                    .map(|a| self.type_list(a))
                    .unwrap_or_default();
                match base {
                    TypeExpr::Named { path, .. } => TypeExpr::Named { path, args },
                    other => other,
                }
            }
            "slice_type" | "array_type" | "implicit_length_array_type" => {
                let element = node
                    .child_by_field_name("element")
                    .map(|e| self.ty(e))
                    .unwrap_or(TypeExpr::Unknown);
                special("#slice", vec![element])
            }
            "map_type" => {
                let key = node
                    .child_by_field_name("key")
                    .map(|k| self.ty(k))
                    .unwrap_or(TypeExpr::Unknown);
                let value = node
                    .child_by_field_name("value")
                    .map(|v| self.ty(v))
                    .unwrap_or(TypeExpr::Unknown);
                special("#map", vec![key, value])
            }
            "channel_type" => {
                let element = node
                    .child_by_field_name("value")
                    .map(|v| self.ty(v))
                    .unwrap_or(TypeExpr::Unknown);
                special("#chan", vec![element])
            }
            "function_type" => {
                let result = node
                    .child_by_field_name("result")
                    .map(|r| self.result_type(r))
                    .unwrap_or(TypeExpr::Unknown);
                special("#func", vec![result])
            }
            "struct_type" => self.struct_literal_type(node),
            _ => TypeExpr::Unknown,
        }
    }

    /// A struct type written in place: `#struct` followed by its field
    /// names, with their types as arguments.
    fn struct_literal_type(&self, node: Node) -> TypeExpr {
        let mut path = vec!["#struct".to_string()];
        let mut args = Vec::new();
        if let Some(list) = node.named_child(0) {
            let mut cursor = list.walk();
            let declarations: Vec<Node> = list
                .named_children(&mut cursor)
                .filter(|d| d.kind() == "field_declaration")
                .collect();
            for declaration in declarations {
                let ty = declaration
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                let mut dc = declaration.walk();
                let names: Vec<String> = declaration
                    .children_by_field_name("name", &mut dc)
                    .map(|n| self.text(n).to_string())
                    .collect();
                if names.is_empty() {
                    // An embedded field would promote its methods; what
                    // the type then selects is not described.
                    return TypeExpr::Unknown;
                }
                for name in names {
                    path.push(name);
                    args.push(ty.clone());
                }
            }
        }
        TypeExpr::Named { path, args }
    }

    fn type_list(&self, node: Node) -> Vec<TypeExpr> {
        let mut cursor = node.walk();
        let types: Vec<Node> = node.named_children(&mut cursor).collect();
        types.into_iter().map(|t| self.ty(t)).collect()
    }

    fn has_token(&self, node: Node, token: &str) -> bool {
        let mut cursor = node.walk();
        let found = node.children(&mut cursor).any(|c| c.kind() == token);
        found
    }

    /// Parameter types in order, one per name, and the names.
    fn parameters(&self, list: Node) -> Vec<(Option<String>, TypeExpr)> {
        let mut out = Vec::new();
        let mut cursor = list.walk();
        let params: Vec<Node> = list.named_children(&mut cursor).collect();
        for param in params {
            if !matches!(
                param.kind(),
                "parameter_declaration" | "variadic_parameter_declaration"
            ) {
                continue;
            }
            let mut ty = param
                .child_by_field_name("type")
                .map(|t| self.ty(t))
                .unwrap_or(TypeExpr::Unknown);
            if param.kind() == "variadic_parameter_declaration" {
                ty = special("#slice", vec![ty]);
            }
            let mut pc = param.walk();
            let names: Vec<String> = param
                .children_by_field_name("name", &mut pc)
                .map(|n| self.text(n).to_string())
                .collect();
            if names.is_empty() {
                out.push((None, ty));
            } else {
                for name in names {
                    out.push((Some(name), ty.clone()));
                }
            }
        }
        out
    }

    /// A function's result: one type, or a tuple of several.
    fn result_type(&self, node: Node) -> TypeExpr {
        if node.kind() == "parameter_list" {
            let mut results: Vec<TypeExpr> =
                self.parameters(node).into_iter().map(|(_, t)| t).collect();
            match results.len() {
                0 => TypeExpr::Unknown,
                1 => results.remove(0),
                _ => TypeExpr::Tuple(results),
            }
        } else {
            self.ty(node)
        }
    }

    fn type_param_names(&self, node: Option<Node>) -> Vec<String> {
        let Some(node) = node else {
            return Vec::new();
        };
        let mut names = Vec::new();
        let mut cursor = node.walk();
        let decls: Vec<Node> = node.named_children(&mut cursor).collect();
        for decl in decls {
            let mut dc = decl.walk();
            for name in decl.children_by_field_name("name", &mut dc) {
                names.push(self.text(name).to_string());
            }
        }
        names
    }

    // ------------------------------------------------------------------
    // File and declarations
    // ------------------------------------------------------------------

    fn file(&mut self, root: Node) {
        let mut cursor = root.walk();
        let children: Vec<Node> = root.named_children(&mut cursor).collect();
        for child in &children {
            if child.kind() == "package_clause" {
                if let Some(name) = child.named_child(0) {
                    self.package = self.text(name).to_string();
                }
            }
        }
        for child in children {
            match child.kind() {
                "import_declaration" => self.imports(child),
                "function_declaration" => self.function(child, false),
                "method_declaration" => self.function(child, true),
                "type_declaration" => self.type_declaration(child),
                "var_declaration" | "const_declaration" => self.package_values(child),
                _ => {}
            }
        }
    }

    fn imports(&mut self, node: Node) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            match child.kind() {
                "import_spec" => self.import_spec(child),
                "import_spec_list" => self.imports(child),
                _ => {}
            }
        }
    }

    fn import_spec(&mut self, spec: Node) {
        let Some(path) = spec.child_by_field_name("path") else {
            return;
        };
        let path = self
            .text(path)
            .trim_matches(|c| c == '"' || c == '`')
            .to_string();
        if path.is_empty() {
            return;
        }
        let alias = spec
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string());
        let imported_name = match alias.as_deref() {
            Some(alias) if alias != "." && alias != "_" => alias.to_string(),
            _ => guess_package_name(&path),
        };
        self.out.imports.push(ParsedImport {
            imported_name,
            module_path: path.clone(),
            line: Self::line(spec),
            is_external: true,
            original_name: None,
            kind: crate::parse::types::ImportKind::Named,
        });
        let (name, kind) = match alias.as_deref() {
            Some("_") => return,
            Some(".") => (String::new(), BindingKind::Glob),
            Some(alias) => (alias.to_string(), BindingKind::Module),
            None => (String::new(), BindingKind::Module),
        };
        self.out.bindings.push(ParsedBinding {
            module: self.module(),
            name,
            target: vec![path],
            kind,
            is_public: false,
        });
    }

    fn push_symbol(&mut self, symbol: ParsedSymbol) -> usize {
        self.out.symbols.push(symbol);
        self.out.symbols.len() - 1
    }

    fn function(&mut self, node: Node, is_method: bool) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let mut type_params = self.type_param_names(node.child_by_field_name("type_parameters"));
        let mut facts = SymbolFacts {
            module: self.module(),
            ..SymbolFacts::default()
        };
        let mut receiver_binding = None;
        let mut receiver_text = String::new();
        if is_method {
            if let Some(receiver) = node.child_by_field_name("receiver") {
                receiver_text = self.text(receiver).to_string();
                if let Some(param) = receiver.named_child(0) {
                    let (owner, args) = self.receiver_type(param);
                    type_params.extend(args.iter().cloned());
                    facts.owner = owner.clone().map(|o| TypeExpr::Named {
                        path: vec![o],
                        args: Vec::new(),
                    });
                    facts.type_args = args.iter().map(|a| TypeExpr::named(a)).collect();
                    facts.has_receiver = true;
                    let mut pc = param.walk();
                    let receiver_name = param
                        .children_by_field_name("name", &mut pc)
                        .next()
                        .map(|n| self.text(n).to_string());
                    if let (Some(variable), Some(owner)) = (receiver_name, owner) {
                        receiver_binding = Some((variable, TypeExpr::named(&owner)));
                    }
                }
            }
        }
        self.type_params.push(type_params.clone());
        facts.type_params = type_params
            .iter()
            .map(|p| (p.clone(), Vec::new()))
            .collect();
        let params = node
            .child_by_field_name("parameters")
            .map(|p| self.parameters(p))
            .unwrap_or_default();
        facts.params = params.iter().map(|(_, t)| t.clone()).collect();
        let result = node.child_by_field_name("result");
        let named_results = result
            .filter(|r| r.kind() == "parameter_list")
            .map(|r| self.parameters(r))
            .unwrap_or_default();
        facts.declared_type = result
            .map(|r| self.result_type(r))
            .filter(|t| !t.is_unknown());

        let (qualified_name, parent_name) = if is_method {
            (
                format!("{receiver_text}.{name}"),
                Some(receiver_text.clone()),
            )
        } else {
            (name.clone(), None)
        };
        let index = self.push_symbol(ParsedSymbol {
            name: name.clone(),
            qualified_name,
            kind: if is_method {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            },
            line_start: Self::line(node),
            line_end: node.end_position().row as u32 + 1,
            is_exported: is_exported(&name),
            signature: self.first_line(node),
            decorators: Vec::new(),
            parent_name,
            parent_index: None,
            facts,
        });

        let outer_caller = self.caller.replace(index);
        self.scopes.push(HashMap::new());
        if let Some((variable, ty)) = receiver_binding {
            self.bind(&variable, ty);
        }
        for (name, ty) in params.into_iter().chain(named_results) {
            if let Some(name) = name {
                self.bind(&name, ty);
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        self.scopes.pop();
        self.caller = outer_caller;
        self.type_params.pop();
    }

    /// The receiver's base type name and its type parameters:
    /// `(l *List[T])` → `List`, `[T]`.
    fn receiver_type(&self, param: Node) -> (Option<String>, Vec<String>) {
        let Some(mut ty) = param.child_by_field_name("type") else {
            return (None, Vec::new());
        };
        while matches!(ty.kind(), "pointer_type" | "parenthesized_type") {
            match ty.named_child(0) {
                Some(inner) => ty = inner,
                None => return (None, Vec::new()),
            }
        }
        match ty.kind() {
            "type_identifier" => (Some(self.text(ty).to_string()), Vec::new()),
            "generic_type" => {
                let name = ty
                    .child_by_field_name("type")
                    .map(|t| self.text(t).to_string());
                let args = ty
                    .child_by_field_name("type_arguments")
                    .map(|a| {
                        let mut cursor = a.walk();
                        let names: Vec<String> = a
                            .named_children(&mut cursor)
                            .map(|n| self.text(n).to_string())
                            .collect();
                        names
                    })
                    .unwrap_or_default();
                (name, args)
            }
            _ => (None, Vec::new()),
        }
    }

    fn type_declaration(&mut self, node: Node) {
        let mut cursor = node.walk();
        let specs: Vec<Node> = node.named_children(&mut cursor).collect();
        for spec in specs {
            match spec.kind() {
                "type_spec" | "type_alias" => self.type_spec(spec),
                _ => {}
            }
        }
    }

    fn type_spec(&mut self, spec: Node) {
        let Some(name_node) = spec.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let params = self.type_param_names(spec.child_by_field_name("type_parameters"));
        self.type_params.push(params.clone());
        let body = spec.child_by_field_name("type");
        let kind = match body.map(|b| b.kind()) {
            Some("struct_type") => SymbolKind::Class,
            Some("interface_type") => SymbolKind::Interface,
            _ => SymbolKind::TypeAlias,
        };
        let declared_type = match (kind, body) {
            (SymbolKind::TypeAlias, Some(body)) => Some(self.ty(body)).filter(|t| !t.is_unknown()),
            _ => None,
        };
        let decorators = if spec.kind() == "type_alias" {
            vec!["alias".to_string()]
        } else {
            Vec::new()
        };
        let index = self.push_symbol(ParsedSymbol {
            name: name.clone(),
            qualified_name: name.clone(),
            kind,
            line_start: Self::line(spec),
            line_end: spec.end_position().row as u32 + 1,
            is_exported: is_exported(&name),
            signature: format!("type {name}"),
            decorators,
            parent_name: None,
            parent_index: None,
            facts: SymbolFacts {
                module: self.module(),
                declared_type,
                type_params: params.iter().map(|p| (p.clone(), Vec::new())).collect(),
                type_args: params.iter().map(|p| TypeExpr::named(p)).collect(),
                ..SymbolFacts::default()
            },
        });
        match (kind, body) {
            (SymbolKind::Class, Some(body)) => self.struct_fields(body, &name, index),
            (SymbolKind::Interface, Some(body)) => self.interface_members(body, &name, index),
            _ => {}
        }
        self.type_params.pop();
    }

    fn struct_fields(&mut self, body: Node, owner: &str, owner_index: usize) {
        let Some(list) = body.named_child(0) else {
            return;
        };
        let mut cursor = list.walk();
        let declarations: Vec<Node> = list
            .named_children(&mut cursor)
            .filter(|d| d.kind() == "field_declaration")
            .collect();
        for declaration in declarations {
            let Some(type_node) = declaration.child_by_field_name("type") else {
                continue;
            };
            let ty = self.ty(type_node);
            let mut dc = declaration.walk();
            let names: Vec<String> = declaration
                .children_by_field_name("name", &mut dc)
                .map(|n| self.text(n).to_string())
                .collect();
            if names.is_empty() {
                // An embedded field is named by its type.
                let field_name = match &ty {
                    TypeExpr::Named { path, .. } => path.last().cloned(),
                    _ => None,
                };
                let Some(field_name) = field_name else {
                    continue;
                };
                self.push_field(Some(owner_index), owner, &field_name, ty.clone());
                self.out.heritage.push(ParsedHeritage {
                    module: self.module(),
                    child: TypeExpr::named(owner),
                    child_index: Some(owner_index),
                    parent: ty,
                    kind: HeritageKind::Extends,
                    type_params: Vec::new(),
                    assoc_types: Vec::new(),
                });
            } else {
                for name in names {
                    self.push_field(Some(owner_index), owner, &name, ty.clone());
                }
            }
        }
    }

    fn push_field(&mut self, owner_index: Option<usize>, owner: &str, name: &str, ty: TypeExpr) {
        let ty = if ty.depth() > MAX_TYPE_DEPTH {
            TypeExpr::Unknown
        } else {
            ty
        };
        self.out.fields.push(ParsedField {
            module: self.module(),
            owner: if owner.is_empty() {
                Vec::new()
            } else {
                vec![owner.to_string()]
            },
            owner_index,
            name: name.to_string(),
            ty,
            kind: Default::default(),
        });
    }

    fn interface_members(&mut self, body: Node, owner: &str, owner_index: usize) {
        let mut cursor = body.walk();
        let members: Vec<Node> = body.named_children(&mut cursor).collect();
        for member in members {
            match member.kind() {
                "method_elem" => {
                    let Some(name_node) = member.child_by_field_name("name") else {
                        continue;
                    };
                    let name = self.text(name_node).to_string();
                    let params = member
                        .child_by_field_name("parameters")
                        .map(|p| self.parameters(p))
                        .unwrap_or_default();
                    let declared_type = member
                        .child_by_field_name("result")
                        .map(|r| self.result_type(r))
                        .filter(|t| !t.is_unknown());
                    self.push_symbol(ParsedSymbol {
                        name: name.clone(),
                        qualified_name: format!("{owner}.{name}"),
                        kind: SymbolKind::Method,
                        line_start: Self::line(member),
                        line_end: member.end_position().row as u32 + 1,
                        is_exported: is_exported(&name),
                        signature: self.first_line(member),
                        decorators: Vec::new(),
                        parent_name: Some(owner.to_string()),
                        parent_index: Some(owner_index),
                        facts: SymbolFacts {
                            module: self.module(),
                            owner: Some(TypeExpr::named(owner)),
                            has_receiver: true,
                            params: params.into_iter().map(|(_, t)| t).collect(),
                            declared_type,
                            ..SymbolFacts::default()
                        },
                    });
                }
                "type_elem" => {
                    // An embedded interface, or a constraint's type set.
                    let mut tc = member.walk();
                    let types: Vec<Node> = member.named_children(&mut tc).collect();
                    if types.len() != 1 {
                        continue;
                    }
                    let parent = self.ty(types[0]);
                    if matches!(parent, TypeExpr::Named { .. }) {
                        self.out.heritage.push(ParsedHeritage {
                            module: self.module(),
                            child: TypeExpr::named(owner),
                            child_index: Some(owner_index),
                            parent,
                            kind: HeritageKind::Extends,
                            type_params: Vec::new(),
                            assoc_types: Vec::new(),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// `var` and `const` at package level: symbols, their types, and the
    /// calls in their initialisers, which belong to the file.
    fn package_values(&mut self, node: Node) {
        let kind = if node.kind() == "const_declaration" {
            SymbolKind::Constant
        } else {
            SymbolKind::Variable
        };
        let mut specs = Vec::new();
        collect_specs(node, &mut specs);
        for spec in specs {
            let declared = spec.child_by_field_name("type").map(|t| self.ty(t));
            let values = spec
                .child_by_field_name("value")
                .map(|v| self.expression_list(v))
                .unwrap_or_default();
            let mut cursor = spec.walk();
            let names: Vec<Node> = spec.children_by_field_name("name", &mut cursor).collect();
            let count = names.len();
            for (i, name_node) in names.into_iter().enumerate() {
                let name = self.text(name_node).to_string();
                if name == "_" {
                    continue;
                }
                let ty = declared
                    .clone()
                    .unwrap_or_else(|| value_for(&values, i, count));
                let prefix = if kind == SymbolKind::Constant {
                    "const"
                } else {
                    "var"
                };
                self.push_symbol(ParsedSymbol {
                    name: name.clone(),
                    qualified_name: name.clone(),
                    kind,
                    line_start: Self::line(spec),
                    line_end: spec.end_position().row as u32 + 1,
                    is_exported: is_exported(&name),
                    signature: format!("{prefix} {name}"),
                    decorators: Vec::new(),
                    parent_name: None,
                    parent_index: None,
                    facts: SymbolFacts {
                        module: self.module(),
                        declared_type: Some(ty.clone()).filter(|t| !t.is_unknown()),
                        ..SymbolFacts::default()
                    },
                });
                self.push_field(None, "", &name, ty);
            }
        }
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    fn block(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        let mut cursor = node.walk();
        let statements: Vec<Node> = node.named_children(&mut cursor).collect();
        for statement in statements {
            self.statement(statement);
        }
        self.scopes.pop();
    }

    fn statement(&mut self, node: Node) {
        match node.kind() {
            "block" => self.block(node),
            "statement_list" => {
                let mut cursor = node.walk();
                let statements: Vec<Node> = node.named_children(&mut cursor).collect();
                for statement in statements {
                    self.statement(statement);
                }
            }
            "short_var_declaration" => self.short_var(node),
            "var_declaration" | "const_declaration" => self.local_values(node),
            "type_declaration" => {
                // A local type hides a package-level one of the same name.
                let mut cursor = node.walk();
                let specs: Vec<Node> = node.named_children(&mut cursor).collect();
                for spec in specs {
                    if let Some(name) = spec.child_by_field_name("name") {
                        let name = self.text(name).to_string();
                        self.bind(&name, TypeExpr::Unknown);
                    }
                }
            }
            "if_statement" => {
                self.scopes.push(HashMap::new());
                if let Some(init) = node.child_by_field_name("initializer") {
                    self.statement(init);
                }
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.expr(condition);
                }
                if let Some(consequence) = node.child_by_field_name("consequence") {
                    self.block(consequence);
                }
                if let Some(alternative) = node.child_by_field_name("alternative") {
                    self.statement(alternative);
                }
                self.scopes.pop();
            }
            "for_statement" => self.for_statement(node),
            "expression_switch_statement" => {
                self.scopes.push(HashMap::new());
                if let Some(init) = node.child_by_field_name("initializer") {
                    self.statement(init);
                }
                if let Some(value) = node.child_by_field_name("value") {
                    self.expr(value);
                }
                let mut cursor = node.walk();
                let cases: Vec<Node> = node.named_children(&mut cursor).collect();
                for case in cases {
                    match case.kind() {
                        "expression_case" => {
                            if let Some(values) = case.child_by_field_name("value") {
                                self.expression_list(values);
                            }
                            self.case_body(case);
                        }
                        "default_case" => self.case_body(case),
                        _ => {}
                    }
                }
                self.scopes.pop();
            }
            "type_switch_statement" => self.type_switch(node),
            "select_statement" => {
                let mut cursor = node.walk();
                let cases: Vec<Node> = node.named_children(&mut cursor).collect();
                for case in cases {
                    self.scopes.push(HashMap::new());
                    if let Some(communication) = case.child_by_field_name("communication") {
                        self.statement(communication);
                    }
                    self.case_body(case);
                    self.scopes.pop();
                }
            }
            "receive_statement" => {
                let channel = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(left) = node.child_by_field_name("left") {
                    if self.has_token(node, ":=") {
                        let names = self.names(left);
                        let element = TypeExpr::Inner(Box::new(channel));
                        for (i, name) in names.iter().enumerate() {
                            if i == 0 {
                                self.bind(name, element.clone());
                            } else {
                                self.bind(name, TypeExpr::named("bool"));
                            }
                        }
                    } else {
                        self.expression_list(left);
                    }
                }
            }
            "labeled_statement" => {
                let mut cursor = node.walk();
                let inner: Vec<Node> = node
                    .named_children(&mut cursor)
                    .filter(|c| c.kind() != "label_name")
                    .collect();
                for statement in inner {
                    self.statement(statement);
                }
            }
            "comment"
            | "empty_statement"
            | "label_name"
            | "break_statement"
            | "continue_statement"
            | "goto_statement"
            | "fallthrough_statement" => {}
            _ => {
                // Expression, assignment, return, go, defer, send, inc/dec.
                let mut cursor = node.walk();
                let children: Vec<Node> = node.named_children(&mut cursor).collect();
                if children.is_empty() {
                    self.expr(node);
                }
                for child in children {
                    if child.kind() == "expression_list" {
                        self.expression_list(child);
                    } else {
                        self.expr(child);
                    }
                }
            }
        }
    }

    fn case_body(&mut self, case: Node) {
        self.scopes.push(HashMap::new());
        let mut cursor = case.walk();
        let statements: Vec<Node> = case
            .named_children(&mut cursor)
            .filter(|c| {
                !matches!(c.kind(), "expression_list" | "comment")
                    && Some(*c) != case.child_by_field_name("communication")
                    && !is_type_node(c.kind())
            })
            .collect();
        for statement in statements {
            self.statement(statement);
        }
        self.scopes.pop();
    }

    fn names(&self, list: Node) -> Vec<String> {
        let mut cursor = list.walk();
        let names: Vec<String> = list
            .named_children(&mut cursor)
            .map(|n| {
                if n.kind() == "identifier" {
                    self.text(n).to_string()
                } else {
                    String::new()
                }
            })
            .collect();
        names
    }

    fn short_var(&mut self, node: Node) {
        let values = node
            .child_by_field_name("right")
            .map(|r| self.expression_list(r))
            .unwrap_or_default();
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        let names = self.names(left);
        let count = names.len();
        for (i, name) in names.iter().enumerate() {
            let ty = value_for(&values, i, count);
            self.bind(name, ty);
        }
    }

    fn local_values(&mut self, node: Node) {
        let mut specs = Vec::new();
        collect_specs(node, &mut specs);
        for spec in specs {
            let declared = spec.child_by_field_name("type").map(|t| self.ty(t));
            let values = spec
                .child_by_field_name("value")
                .map(|v| self.expression_list(v))
                .unwrap_or_default();
            let mut cursor = spec.walk();
            let names: Vec<String> = spec
                .children_by_field_name("name", &mut cursor)
                .map(|n| self.text(n).to_string())
                .collect();
            let count = names.len();
            for (i, name) in names.iter().enumerate() {
                let ty = declared
                    .clone()
                    .unwrap_or_else(|| value_for(&values, i, count));
                self.bind(name, ty);
            }
        }
    }

    fn for_statement(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            match child.kind() {
                "for_clause" => {
                    if let Some(init) = child.child_by_field_name("initializer") {
                        self.statement(init);
                    }
                    if let Some(condition) = child.child_by_field_name("condition") {
                        self.expr(condition);
                    }
                    if let Some(update) = child.child_by_field_name("update") {
                        self.statement(update);
                    }
                }
                "range_clause" => {
                    let ranged = child
                        .child_by_field_name("right")
                        .map(|r| self.expr(r))
                        .unwrap_or(TypeExpr::Unknown);
                    if let Some(left) = child.child_by_field_name("left") {
                        if self.has_token(child, ":=") {
                            let names = self.names(left);
                            for (i, name) in names.iter().enumerate() {
                                let ty = if i == 0 {
                                    TypeExpr::Call {
                                        form: CallForm::Method,
                                        name: "#key".to_string(),
                                        qualifier: Vec::new(),
                                        receiver: Some(Box::new(ranged.clone())),
                                    }
                                } else {
                                    TypeExpr::Inner(Box::new(ranged.clone()))
                                };
                                self.bind(name, ty);
                            }
                        } else {
                            self.expression_list(left);
                        }
                    }
                }
                "block" => self.block(child),
                _ => {
                    self.expr(child);
                }
            }
        }
        self.scopes.pop();
    }

    fn type_switch(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        if let Some(init) = node.child_by_field_name("initializer") {
            self.statement(init);
        }
        let value = node
            .child_by_field_name("value")
            .map(|v| self.expr(v))
            .unwrap_or(TypeExpr::Unknown);
        let alias = node
            .child_by_field_name("alias")
            .and_then(|a| self.names(a).into_iter().next());
        let mut cursor = node.walk();
        let cases: Vec<Node> = node.named_children(&mut cursor).collect();
        for case in cases {
            match case.kind() {
                "type_case" => {
                    let mut tc = case.walk();
                    let types: Vec<Node> = case.children_by_field_name("type", &mut tc).collect();
                    let types: Vec<Node> = types
                        .into_iter()
                        .filter(|t| is_type_node(t.kind()))
                        .collect();
                    self.scopes.push(HashMap::new());
                    if let Some(alias) = &alias {
                        let ty = if types.len() == 1 {
                            self.ty(types[0])
                        } else {
                            value.clone()
                        };
                        self.bind(alias, ty);
                    }
                    self.case_body(case);
                    self.scopes.pop();
                }
                "default_case" => {
                    self.scopes.push(HashMap::new());
                    if let Some(alias) = &alias {
                        self.bind(alias, value.clone());
                    }
                    self.case_body(case);
                    self.scopes.pop();
                }
                _ => {}
            }
        }
        self.scopes.pop();
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn expression_list(&mut self, node: Node) -> Vec<TypeExpr> {
        if node.kind() != "expression_list" {
            return vec![self.expr(node)];
        }
        let mut cursor = node.walk();
        let items: Vec<Node> = node.named_children(&mut cursor).collect();
        items.into_iter().map(|i| self.expr(i)).collect()
    }

    fn children_exprs(&mut self, node: Node) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            if !is_type_node(child.kind()) {
                self.expr(child);
            }
        }
    }

    /// Walk an expression, recording its calls, and describe its type.
    fn expr(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "identifier" => {
                let name = self.text(node);
                if let Some(ty) = self.lookup(name) {
                    return ty.clone();
                }
                match name {
                    "nil" | "iota" | "_" => TypeExpr::Unknown,
                    "true" | "false" => TypeExpr::named("bool"),
                    _ => TypeExpr::Item {
                        path: vec![name.to_string()],
                    },
                }
            }
            "selector_expression" => {
                let base = node
                    .child_by_field_name("operand")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                let name = node
                    .child_by_field_name("field")
                    .map(|f| self.text(f).to_string())
                    .unwrap_or_default();
                TypeExpr::Field {
                    base: Box::new(base),
                    name,
                }
            }
            "call_expression" => self.call(node),
            "composite_literal" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(body) = node.child_by_field_name("body") {
                    self.literal_body(body);
                }
                ty
            }
            "unary_expression" => {
                let operand = node
                    .child_by_field_name("operand")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                let operator = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                match operator {
                    "<-" => TypeExpr::Inner(Box::new(operand)),
                    "!" => TypeExpr::named("bool"),
                    _ => operand,
                }
            }
            "binary_expression" => {
                let left = node
                    .child_by_field_name("left")
                    .map(|l| self.expr(l))
                    .unwrap_or(TypeExpr::Unknown);
                let right = node
                    .child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown);
                let operator = node
                    .child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default();
                match operator {
                    "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||" => TypeExpr::named("bool"),
                    "<<" | ">>" => left,
                    _ if left.is_unknown() => right,
                    _ => left,
                }
            }
            "index_expression" => {
                let base = node
                    .child_by_field_name("operand")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(index) = node.child_by_field_name("index") {
                    self.expr(index);
                }
                TypeExpr::Inner(Box::new(base))
            }
            "slice_expression" => {
                let base = node
                    .child_by_field_name("operand")
                    .map(|o| self.expr(o))
                    .unwrap_or(TypeExpr::Unknown);
                for field in ["start", "end", "capacity"] {
                    if let Some(part) = node.child_by_field_name(field) {
                        self.expr(part);
                    }
                }
                base
            }
            "type_assertion_expression" => {
                if let Some(operand) = node.child_by_field_name("operand") {
                    self.expr(operand);
                }
                node.child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "type_conversion_expression" => {
                if let Some(operand) = node.child_by_field_name("operand") {
                    self.expr(operand);
                }
                node.child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "parenthesized_expression" => node
                .named_child(0)
                .map(|c| self.expr(c))
                .unwrap_or(TypeExpr::Unknown),
            "func_literal" => self.func_literal(node),
            "interpreted_string_literal" | "raw_string_literal" => TypeExpr::named("string"),
            "int_literal" => TypeExpr::named("int"),
            "float_literal" => TypeExpr::named("float64"),
            "rune_literal" => TypeExpr::named("rune"),
            "imaginary_literal" => TypeExpr::named("complex128"),
            "true" | "false" => TypeExpr::named("bool"),
            "nil" | "iota" | "comment" => TypeExpr::Unknown,
            kind if is_type_node(kind) => TypeExpr::Unknown,
            _ => {
                self.children_exprs(node);
                TypeExpr::Unknown
            }
        }
    }

    fn literal_body(&mut self, body: Node) {
        let mut cursor = body.walk();
        let elements: Vec<Node> = body.named_children(&mut cursor).collect();
        for element in elements {
            match element.kind() {
                "keyed_element" => {
                    // `Field: value`: a key that is a field name is no
                    // expression.
                    let mut ec = element.walk();
                    let parts: Vec<Node> = element.named_children(&mut ec).collect();
                    if let Some(value) = parts.last() {
                        self.literal_element(*value);
                    }
                    if parts.len() == 2 {
                        let key = parts[0];
                        let inner = if key.kind() == "literal_element" {
                            key.named_child(0)
                        } else {
                            Some(key)
                        };
                        if let Some(inner) = inner {
                            if !matches!(inner.kind(), "identifier" | "field_identifier") {
                                self.literal_element(key);
                            }
                        }
                    }
                }
                _ => self.literal_element(element),
            }
        }
    }

    fn literal_element(&mut self, node: Node) {
        match node.kind() {
            "literal_element" => {
                if let Some(inner) = node.named_child(0) {
                    self.literal_element(inner);
                }
            }
            "literal_value" => self.literal_body(node),
            _ => {
                self.expr(node);
            }
        }
    }

    fn func_literal(&mut self, node: Node) -> TypeExpr {
        let params = node
            .child_by_field_name("parameters")
            .map(|p| self.parameters(p))
            .unwrap_or_default();
        let result = node
            .child_by_field_name("result")
            .map(|r| self.result_type(r))
            .unwrap_or(TypeExpr::Unknown);
        self.scopes.push(HashMap::new());
        for (name, ty) in params {
            if let Some(name) = name {
                self.bind(&name, ty);
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.block(body);
        }
        self.scopes.pop();
        special("#func", vec![result])
    }

    fn call(&mut self, node: Node) -> TypeExpr {
        let Some(mut function) = node.child_by_field_name("function") else {
            return TypeExpr::Unknown;
        };
        let arguments = node.child_by_field_name("arguments");
        let arg_count = arguments
            .map(|a| {
                let mut cursor = a.walk();
                let count = a
                    .named_children(&mut cursor)
                    .filter(|c| c.kind() != "comment")
                    .count();
                count as u32
            })
            .unwrap_or(0);
        // `F[T](…)`: the instantiated function is the callee.
        let mut indexed = false;
        if function.kind() == "index_expression" {
            if let Some(operand) = function.child_by_field_name("operand") {
                if matches!(operand.kind(), "identifier" | "selector_expression") {
                    if let Some(index) = function.child_by_field_name("index") {
                        self.expr(index);
                    }
                    function = operand;
                    indexed = true;
                }
            }
        }
        while function.kind() == "parenthesized_expression" {
            match function.named_child(0) {
                Some(inner) => function = inner,
                None => break,
            }
        }

        let result = match function.kind() {
            "identifier" => {
                let name = self.text(function).to_string();
                let first = arguments.and_then(|a| a.named_child(0));
                let local = self.lookup(&name).cloned();
                match (name.as_str(), local, first) {
                    // `new(T)` and `make(T, …)` take a type.
                    ("new" | "make", None, Some(first)) => {
                        self.emit(function, &name, CallForm::Free, None, None, arg_count);
                        self.arguments_after_type(arguments);
                        return self.ty(first);
                    }
                    (_, Some(held), _) => {
                        self.emit(
                            function,
                            &name,
                            CallForm::Free,
                            None,
                            Some(held.clone()),
                            arg_count,
                        );
                        call_value(held)
                    }
                    (_, None, _) => {
                        let qualifier = indexed.then(|| "#index".to_string());
                        self.emit_qualified(function, &name, qualifier, arg_count);
                        if name == "append" {
                            // `append(s, …)` gives back a slice like `s`.
                            let first = arguments.and_then(|a| a.named_child(0));
                            if let Some(first) = first {
                                return self.argument_types(arguments, Some(first));
                            }
                        }
                        TypeExpr::Call {
                            form: CallForm::Free,
                            name,
                            qualifier: Vec::new(),
                            receiver: None,
                        }
                    }
                }
            }
            "selector_expression" => {
                let operand = function.child_by_field_name("operand");
                let field = function.child_by_field_name("field");
                let (Some(operand), Some(field)) = (operand, field) else {
                    self.children_exprs(node);
                    return TypeExpr::Unknown;
                };
                let receiver = self.expr(operand);
                let name = self.text(field).to_string();
                let receiver_text = compact(self.text(operand));
                let written = written_selector(&receiver_text, &name);
                self.push_call(
                    field,
                    written,
                    CallForm::Method,
                    Some(receiver_text),
                    Some(receiver.clone()),
                    indexed.then(|| "#index".to_string()),
                    arg_count,
                );
                TypeExpr::Call {
                    form: CallForm::Method,
                    name,
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(receiver)),
                }
            }
            "func_literal" => {
                // Called where it is written: its calls are the caller's.
                let ty = self.func_literal(function);
                call_value(ty)
            }
            _ => {
                let held = self.expr(function);
                call_value(held)
            }
        };
        if let Some(arguments) = arguments {
            self.children_exprs(arguments);
        }
        result
    }

    /// Arguments after the type argument of `new` or `make`.
    fn arguments_after_type(&mut self, arguments: Option<Node>) {
        let Some(arguments) = arguments else {
            return;
        };
        let mut cursor = arguments.walk();
        let rest: Vec<Node> = arguments.named_children(&mut cursor).skip(1).collect();
        for argument in rest {
            self.expr(argument);
        }
    }

    /// Walk all arguments, returning the type of `wanted`.
    fn argument_types(&mut self, arguments: Option<Node>, wanted: Option<Node>) -> TypeExpr {
        let Some(arguments) = arguments else {
            return TypeExpr::Unknown;
        };
        let mut result = TypeExpr::Unknown;
        let mut cursor = arguments.walk();
        let all: Vec<Node> = arguments.named_children(&mut cursor).collect();
        for argument in all {
            let ty = self.expr(argument);
            if Some(argument) == wanted {
                result = ty;
            }
        }
        result
    }

    fn emit_qualified(
        &mut self,
        name_node: Node,
        name: &str,
        qualifier: Option<String>,
        arg_count: u32,
    ) {
        self.push_call(
            name_node,
            name.to_string(),
            CallForm::Free,
            None,
            None,
            qualifier,
            arg_count,
        );
    }

    fn emit(
        &mut self,
        name_node: Node,
        name: &str,
        form: CallForm,
        receiver: Option<String>,
        receiver_type: Option<TypeExpr>,
        arg_count: u32,
    ) {
        self.push_call(
            name_node,
            name.to_string(),
            form,
            receiver,
            receiver_type,
            None,
            arg_count,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_call(
        &mut self,
        name_node: Node,
        callee_name: String,
        form: CallForm,
        receiver: Option<String>,
        receiver_type: Option<TypeExpr>,
        qualifier: Option<String>,
        arg_count: u32,
    ) {
        let position = name_node.start_position();
        let caller_name = self
            .caller
            .map(|i| self.out.symbols[i].qualified_name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        let module = self.module();
        self.out.calls.push(ParsedCall {
            caller_name,
            callee_name: truncate(&callee_name, MAX_NAME),
            line: position.row as u32 + 1,
            col: Some(position.column as u32),
            form,
            qualifier,
            receiver: receiver.map(|r| truncate(&r, MAX_NAME)),
            receiver_type: receiver_type.filter(|t| t.depth() <= MAX_TYPE_DEPTH),
            caller_index: self.caller,
            module,
            arg_count: Some(arg_count),
        });
    }
}

/// `var a, b = f()`: one call gives every name its own result.
fn value_for(values: &[TypeExpr], index: usize, count: usize) -> TypeExpr {
    if values.len() == count {
        return values[index].clone();
    }
    match values {
        [single] => TypeExpr::TupleElem {
            base: Box::new(single.clone()),
            index,
        },
        _ => TypeExpr::Unknown,
    }
}

fn collect_specs<'t>(node: Node<'t>, out: &mut Vec<Node<'t>>) {
    let mut cursor = node.walk();
    let children: Vec<Node> = node.named_children(&mut cursor).collect();
    for child in children {
        match child.kind() {
            "var_spec" | "const_spec" => out.push(child),
            "var_spec_list" | "const_spec_list" => collect_specs(child, out),
            _ => {}
        }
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

fn special(name: &str, args: Vec<TypeExpr>) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args,
    }
}

fn is_exported(name: &str) -> bool {
    name.starts_with(|c: char| c.is_uppercase())
}

fn is_type_node(kind: &str) -> bool {
    matches!(
        kind,
        "type_identifier"
            | "qualified_type"
            | "pointer_type"
            | "generic_type"
            | "slice_type"
            | "array_type"
            | "implicit_length_array_type"
            | "map_type"
            | "channel_type"
            | "function_type"
            | "interface_type"
            | "struct_type"
            | "parenthesized_type"
            | "negated_type"
            | "type_arguments"
    )
}

/// The name a package is usually declared with: the last element of its
/// path, without a major-version element (`/v3`), a `.vN` suffix or a
/// `go-` prefix. Only a guess; the resolver reads the package clause of a
/// package of the repository.
pub fn guess_package_name(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() > 1 {
        if let Some(last) = parts.last() {
            let rest = last.strip_prefix('v').unwrap_or("");
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                parts.pop();
            }
        }
    }
    let last = parts.last().copied().unwrap_or(path);
    let last = match last.rsplit_once(".v") {
        Some((head, tail)) if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) => head,
        _ => last,
    };
    let last = last.strip_prefix("go-").unwrap_or(last);
    let last = last.strip_suffix("-go").unwrap_or(last);
    last.replace(['-', '.'], "_")
}

/// `receiver.name` as written, kept under the length limit by shortening
/// the receiver: the name called must survive.
fn written_selector(receiver: &str, name: &str) -> String {
    let full = format!("{receiver}.{name}");
    if full.len() <= MAX_NAME {
        return full;
    }
    let keep = MAX_NAME.saturating_sub(name.len() + 4);
    format!("{}....{name}", truncate(receiver, keep))
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect()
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
