use std::collections::HashMap;

use crate::parse::types::{
    Language, ParseResult, ParsedCall, ParsedImport, ParsedSymbol, SymbolKind,
};
use crate::parse::LanguageParser;

pub struct CSharpParser;

impl Default for CSharpParser {
    fn default() -> Self {
        Self::new()
    }
}

/// Variable, parameter, field and property names in scope, mapped to the
/// name of their declared type (`Cart cart`, `var cart = new Cart()`).
///
/// With it, `cart.Total()` is recorded as a call to `Cart.Total`, which call
/// resolution matches to the `Total` method on `Cart` instead of guessing by
/// the bare method name.
type TypeEnv = HashMap<String, String>;

/// Test-framework attributes that mark a method as a test
/// (xUnit, NUnit, MSTest).
const TEST_ATTRIBUTES: [&str; 6] = [
    "Fact",
    "Theory",
    "Test",
    "TestCase",
    "TestMethod",
    "DataTestMethod",
];

fn text<'a>(node: tree_sitter::Node, source: &'a str) -> &'a str {
    node.utf8_text(source.as_bytes()).unwrap_or_default()
}

fn first_line(node: tree_sitter::Node, source: &str) -> String {
    text(node, source)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The simple name of a type, if it names a class-like type whose methods we
/// could resolve: `Cart`, `Shop.Cart` and `Cart?` give `Cart`, `List<Cart>`
/// gives `List`. Built-in types, arrays, tuples and `var` give `None`.
fn type_name(node: tree_sitter::Node, source: &str) -> Option<String> {
    match node.kind() {
        "identifier" => Some(text(node, source).to_string()),
        "generic_name" => node
            .named_child(0)
            .filter(|n| n.kind() == "identifier")
            .map(|n| text(n, source).to_string()),
        "qualified_name" | "alias_qualified_name" => node
            .child_by_field_name("name")
            .and_then(|n| type_name(n, source)),
        "nullable_type" => node
            .child_by_field_name("type")
            .or_else(|| node.named_child(0))
            .and_then(|n| type_name(n, source)),
        _ => None,
    }
}

/// The type a `var` declaration gets from its initializer:
/// `var cart = new Cart()` or `var cart = (Cart)obj`.
fn initializer_type(declarator: tree_sitter::Node, source: &str) -> Option<String> {
    let mut cursor = declarator.walk();
    let found = declarator
        .named_children(&mut cursor)
        .find_map(|n| match n.kind() {
            "object_creation_expression" | "cast_expression" => n
                .child_by_field_name("type")
                .and_then(|t| type_name(t, source)),
            _ => None,
        });
    found
}

/// Record the variables a `variable_declaration` declares.
fn declare_variables(decl: tree_sitter::Node, source: &str, env: &mut TypeEnv) {
    let declared = decl.child_by_field_name("type");
    let mut cursor = decl.walk();
    for declarator in decl.named_children(&mut cursor) {
        if declarator.kind() != "variable_declarator" {
            continue;
        }
        let Some(name) = declarator.child_by_field_name("name") else {
            continue;
        };
        let ty = match declared {
            Some(t) if t.kind() == "implicit_type" => initializer_type(declarator, source),
            Some(t) => type_name(t, source),
            None => None,
        };
        if let Some(ty) = ty {
            env.insert(text(name, source).to_string(), ty);
        }
    }
}

fn add_typed(
    env: &mut TypeEnv,
    name: Option<tree_sitter::Node>,
    ty: Option<tree_sitter::Node>,
    source: &str,
) {
    if let (Some(name), Some(ty)) = (name, ty.and_then(|t| type_name(t, source))) {
        env.insert(text(name, source).to_string(), ty);
    }
}

/// Add the parameters and locals declared anywhere under `node` (a method,
/// constructor, property or top-level statement) to `env`. Nested types are
/// skipped: their members are a separate scope.
fn collect_locals(node: tree_sitter::Node, source: &str, env: &mut TypeEnv) {
    match node.kind() {
        "class_declaration"
        | "struct_declaration"
        | "record_declaration"
        | "interface_declaration" => return,
        "variable_declaration" => {
            declare_variables(node, source, env);
            return;
        }
        "parameter" => add_typed(
            env,
            node.child_by_field_name("name"),
            node.child_by_field_name("type"),
            source,
        ),
        "foreach_statement" => add_typed(
            env,
            node.child_by_field_name("left"),
            node.child_by_field_name("type"),
            source,
        ),
        // `if (shape is Circle c)`
        "declaration_pattern" => add_typed(
            env,
            node.child_by_field_name("name").and_then(|d| {
                if d.kind() == "identifier" {
                    Some(d)
                } else {
                    d.named_child(0)
                }
            }),
            node.child_by_field_name("type"),
            source,
        ),
        _ => {}
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_locals(child, source, env);
    }
}

/// The fields and properties of a class, struct or record body, plus a
/// record's positional parameters (which become properties).
fn member_types(node: tree_sitter::Node, source: &str) -> TypeEnv {
    let mut env = TypeEnv::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "parameter_list" => collect_locals(child, source, &mut env),
            "declaration_list" => {
                let mut members = child.walk();
                for member in child.named_children(&mut members) {
                    match member.kind() {
                        "field_declaration" => {
                            let mut parts = member.walk();
                            for part in member.named_children(&mut parts) {
                                if part.kind() == "variable_declaration" {
                                    declare_variables(part, source, &mut env);
                                }
                            }
                        }
                        "property_declaration" => {
                            if let (Some(name), Some(ty)) = (
                                member.child_by_field_name("name"),
                                member
                                    .child_by_field_name("type")
                                    .and_then(|t| type_name(t, source)),
                            ) {
                                env.insert(text(name, source).to_string(), ty);
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    env
}

fn is_this(node: tree_sitter::Node) -> bool {
    matches!(
        node.kind(),
        "this" | "this_expression" | "base" | "base_expression"
    )
}

/// Whether a receiver is a plain dotted path of names (`Console`,
/// `System.Console`), safe to keep verbatim in a callee name.
fn is_name_path(node: tree_sitter::Node) -> bool {
    match node.kind() {
        "identifier" | "predefined_type" => true,
        "member_access_expression" => {
            node.child_by_field_name("expression")
                .is_some_and(is_name_path)
                && node
                    .child_by_field_name("name")
                    .is_some_and(|n| n.kind() == "identifier")
        }
        _ => false,
    }
}

/// How a call's receiver reads in the callee name.
enum Receiver {
    /// `this` or `base`: the method is on the enclosing type.
    Enclosing,
    /// A known type, or a name path to keep as written.
    Named(String),
    /// An expression we can't name (a call chain, an indexer).
    Opaque,
}

fn receiver(node: tree_sitter::Node, source: &str, env: &TypeEnv) -> Receiver {
    if is_this(node) {
        return Receiver::Enclosing;
    }
    match node.kind() {
        "identifier" => {
            let name = text(node, source);
            Receiver::Named(env.get(name).cloned().unwrap_or_else(|| name.to_string()))
        }
        "generic_name" => type_name(node, source).map_or(Receiver::Opaque, Receiver::Named),
        "object_creation_expression" => node
            .child_by_field_name("type")
            .and_then(|t| type_name(t, source))
            .map_or(Receiver::Opaque, Receiver::Named),
        "member_access_expression" => {
            let field = node.child_by_field_name("name").map(|n| text(n, source));
            match node.child_by_field_name("expression") {
                // `this.cart`: a field or property of the enclosing type.
                None => field
                    .and_then(|f| env.get(f))
                    .map_or(Receiver::Opaque, |t| Receiver::Named(t.clone())),
                Some(e) if is_this(e) => field
                    .and_then(|f| env.get(f))
                    .map_or(Receiver::Opaque, |t| Receiver::Named(t.clone())),
                Some(_) if is_name_path(node) => Receiver::Named(text(node, source).to_string()),
                Some(_) => Receiver::Opaque,
            }
        }
        "predefined_type" => Receiver::Named(text(node, source).to_string()),
        _ => Receiver::Opaque,
    }
}

/// The method name of a member access or generic call, without type
/// arguments: `Total`, `Map<int>` gives `Map`.
fn method_name(node: tree_sitter::Node, source: &str) -> String {
    match node.kind() {
        "generic_name" => type_name(node, source).unwrap_or_default(),
        _ => text(node, source).to_string(),
    }
}

/// The callee of an invocation, qualified by the receiver's type when it is
/// known: `cart.Total()` with `Cart cart` gives `Cart.Total`, and
/// `this.Save()` gives `Save`. Receivers we can't name keep their text.
fn callee_name(func: tree_sitter::Node, source: &str, env: &TypeEnv) -> String {
    let (recv, name) = match func.kind() {
        "identifier" | "generic_name" => return method_name(func, source),
        "member_access_expression" => (
            func.child_by_field_name("expression"),
            func.child_by_field_name("name"),
        ),
        // `cart?.Total()`
        "conditional_access_expression" => {
            let mut cursor = func.walk();
            let binding = func
                .named_children(&mut cursor)
                .find(|n| n.kind() == "member_binding_expression");
            (
                func.child_by_field_name("condition"),
                binding.and_then(|b| b.child_by_field_name("name")),
            )
        }
        _ => return text(func, source).to_string(),
    };
    let Some(name) = name.map(|n| method_name(n, source)) else {
        return text(func, source).to_string();
    };
    match recv.map(|r| receiver(r, source, env)) {
        None | Some(Receiver::Enclosing) => name,
        Some(Receiver::Named(ty)) => format!("{ty}.{name}"),
        Some(Receiver::Opaque) => text(func, source).to_string(),
    }
}

impl CSharpParser {
    pub fn new() -> Self {
        Self
    }

    /// Check if a C# declaration node has a public or internal modifier.
    /// In tree-sitter C#, each modifier is a separate `modifier` child node.
    /// C# default access for class members is private, so no modifier = not exported.
    fn is_exported_csharp(node: tree_sitter::Node, source: &str) -> bool {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind() == "modifier" {
                let t = text(child, source);
                if t == "public" || t == "internal" {
                    return true;
                }
            }
        }
        false
    }

    /// Whether a method carries a test attribute such as `[Fact]` or `[Test]`.
    fn has_test_attribute(node: tree_sitter::Node, source: &str) -> bool {
        let mut cursor = node.walk();
        let lists: Vec<_> = node
            .children(&mut cursor)
            .filter(|c| c.kind() == "attribute_list")
            .collect();
        lists.into_iter().any(|list| {
            let mut attrs = list.walk();
            let found = list.named_children(&mut attrs).any(|attr| {
                attr.child_by_field_name("name")
                    .and_then(|n| type_name(n, source))
                    .is_some_and(|n| {
                        let n = n.strip_suffix("Attribute").unwrap_or(&n);
                        TEST_ATTRIBUTES.contains(&n)
                    })
            });
            found
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn push_symbol(
        result: &mut ParseResult,
        node: tree_sitter::Node,
        name: &str,
        qualified: &str,
        kind: SymbolKind,
        is_exported: bool,
        signature: String,
        decorators: Vec<String>,
        parent_name: Option<&str>,
    ) {
        result.symbols.push(ParsedSymbol {
            name: name.to_string(),
            qualified_name: qualified.to_string(),
            kind,
            line_start: node.start_position().row as u32 + 1,
            line_end: node.end_position().row as u32 + 1,
            is_exported,
            signature,
            decorators,
            parent_name: parent_name.map(String::from),
        });
    }

    fn qualify(parent_name: Option<&str>, name: &str) -> String {
        match parent_name {
            Some(p) => format!("{}.{}", p, name),
            None => name.to_string(),
        }
    }

    /// Walk `node`'s children. `parent_name` is the enclosing type or member
    /// (the caller of any call found), and `env` the variable types in scope.
    fn extract_symbols(
        node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
        env: &TypeEnv,
    ) {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            match child.kind() {
                "class_declaration" | "struct_declaration" | "record_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = text(name_node, source);
                        let qualified = Self::qualify(parent_name, name);
                        let keyword = match child.kind() {
                            "struct_declaration" => "struct",
                            "record_declaration" => "record",
                            _ => "class",
                        };
                        Self::push_symbol(
                            result,
                            child,
                            name,
                            &qualified,
                            SymbolKind::Class,
                            Self::is_exported_csharp(child, source),
                            format!("{} {}", keyword, name),
                            Vec::new(),
                            parent_name,
                        );
                        let members = member_types(child, source);
                        Self::extract_symbols(child, source, result, Some(&qualified), &members);
                    }
                }
                "interface_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = text(name_node, source);
                        Self::push_symbol(
                            result,
                            child,
                            name,
                            &Self::qualify(parent_name, name),
                            SymbolKind::Interface,
                            Self::is_exported_csharp(child, source),
                            format!("interface {}", name),
                            Vec::new(),
                            parent_name,
                        );
                    }
                }
                "enum_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = text(name_node, source);
                        Self::push_symbol(
                            result,
                            child,
                            name,
                            &Self::qualify(parent_name, name),
                            SymbolKind::Enum,
                            Self::is_exported_csharp(child, source),
                            format!("enum {}", name),
                            Vec::new(),
                            parent_name,
                        );
                    }
                }
                "method_declaration" | "constructor_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = text(name_node, source);
                        let qualified = Self::qualify(parent_name, name);
                        let decorators = if Self::has_test_attribute(child, source) {
                            vec!["test".to_string()]
                        } else {
                            Vec::new()
                        };
                        Self::push_symbol(
                            result,
                            child,
                            name,
                            &qualified,
                            SymbolKind::Method,
                            Self::is_exported_csharp(child, source),
                            first_line(child, source),
                            decorators,
                            parent_name,
                        );
                        // The body's calls belong to this method; its
                        // parameters and locals join the type's members.
                        let mut scope = env.clone();
                        collect_locals(child, source, &mut scope);
                        Self::extract_symbols(child, source, result, Some(&qualified), &scope);
                    }
                }
                "property_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = text(name_node, source);
                        let qualified = Self::qualify(parent_name, name);
                        Self::push_symbol(
                            result,
                            child,
                            name,
                            &qualified,
                            SymbolKind::Variable,
                            Self::is_exported_csharp(child, source),
                            first_line(child, source),
                            Vec::new(),
                            parent_name,
                        );
                        // Getter, setter and `=> expr` bodies call on the
                        // property's behalf.
                        let mut scope = env.clone();
                        collect_locals(child, source, &mut scope);
                        Self::extract_symbols(child, source, result, Some(&qualified), &scope);
                    }
                }
                "field_declaration" => {
                    // Field declarations use `variable_declaration` -> `variable_declarator` for the name
                    let is_exported = Self::is_exported_csharp(child, source);
                    let mut field_cursor = child.walk();
                    for field_child in child.children(&mut field_cursor) {
                        if field_child.kind() != "variable_declaration" {
                            continue;
                        }
                        let mut var_cursor = field_child.walk();
                        for var_child in field_child.children(&mut var_cursor) {
                            if var_child.kind() != "variable_declarator" {
                                continue;
                            }
                            if let Some(name_node) = var_child.child_by_field_name("name") {
                                let name = text(name_node, source);
                                Self::push_symbol(
                                    result,
                                    child,
                                    name,
                                    &Self::qualify(parent_name, name),
                                    SymbolKind::Variable,
                                    is_exported,
                                    first_line(child, source),
                                    Vec::new(),
                                    parent_name,
                                );
                            }
                        }
                    }
                    // Initializers (`= new Cart()`) run on the type's behalf.
                    Self::extract_symbols(child, source, result, parent_name, env);
                }
                "using_directive" => {
                    let module = text(child, source)
                        .trim_start_matches("using ")
                        .trim_end_matches(';')
                        .trim()
                        .to_string();
                    result.imports.push(ParsedImport {
                        imported_name: module
                            .split('.')
                            .next_back()
                            .unwrap_or_default()
                            .to_string(),
                        module_path: module,
                        line: child.start_position().row as u32 + 1,
                        is_external: true,
                        original_name: None,
                    });
                }
                "invocation_expression" => {
                    if let Some(func_node) = child.child_by_field_name("function") {
                        result.calls.push(ParsedCall {
                            caller_name: parent_name.unwrap_or("<module>").to_string(),
                            callee_name: callee_name(func_node, source, env),
                            line: child.start_position().row as u32 + 1,
                        });
                    }
                    Self::extract_symbols(child, source, result, parent_name, env);
                }
                "object_creation_expression" => {
                    // C# `new Foo(...)` - extract the type being instantiated as a call
                    if let Some(type_node) = child.child_by_field_name("type") {
                        let written = text(type_node, source);
                        // `new List<Cart>()` names `List`.
                        let callee = written.split('<').next().unwrap_or(written).trim();
                        result.calls.push(ParsedCall {
                            caller_name: parent_name.unwrap_or("<module>").to_string(),
                            callee_name: callee.to_string(),
                            line: child.start_position().row as u32 + 1,
                        });
                    }
                    Self::extract_symbols(child, source, result, parent_name, env);
                }
                _ => {
                    Self::extract_symbols(child, source, result, parent_name, env);
                }
            }
        }
    }
}

impl LanguageParser for CSharpParser {
    fn language(&self) -> Language {
        Language::CSharp
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_c_sharp::LANGUAGE.into())?;

        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;

        let root = tree.root_node();
        let mut result = ParseResult {
            syntax_error_count: crate::parse::count_syntax_errors(root),
            ..ParseResult::default()
        };

        // Top-level statements (`var app = builder.Build(); app.Run();`) run
        // outside any type. Their calls belong to a synthetic `<module>`
        // symbol, as in JS/TS; without it they would be dropped at insert.
        let mut top_level = TypeEnv::new();
        let mut cursor = root.walk();
        let statements: Vec<_> = root
            .children(&mut cursor)
            .filter(|c| c.kind() == "global_statement")
            .collect();
        if !statements.is_empty() {
            result.symbols.push(ParsedSymbol {
                name: "<module>".to_string(),
                qualified_name: "<module>".to_string(),
                kind: SymbolKind::Module,
                line_start: 0,
                line_end: 0,
                is_exported: false,
                signature: String::new(),
                decorators: Vec::new(),
                parent_name: None,
            });
            for statement in statements {
                collect_locals(statement, source, &mut top_level);
            }
        }

        Self::extract_symbols(root, source, &mut result, None, &top_level);

        Ok(result)
    }
}
