use std::collections::{HashMap, HashSet};

use crate::parse::types::{
    Language, ParseResult, ParsedCall, ParsedImport, ParsedSymbol, SymbolKind,
};
use crate::parse::LanguageParser;

pub struct RubyParser;

impl Default for RubyParser {
    fn default() -> Self {
        Self::new()
    }
}

/// Bare words that are not calls worth recording: visibility keywords, and
/// RSpec helpers that name the subject rather than call user code.
const NOT_CALLS: [&str; 9] = [
    "private",
    "protected",
    "public",
    "module_function",
    "private_class_method",
    "public_class_method",
    "described_class",
    "subject",
    "is_expected",
];

/// What is known about names in the scope being walked.
#[derive(Clone, Default)]
struct Scope {
    /// Locals and parameters. A bare identifier naming one of these reads a
    /// variable; any other bare identifier is a method call without
    /// arguments (`generate_token`).
    locals: HashSet<String>,
    /// Receiver -> class, for `cart = Cart.new`, `@cart = Cart.new`,
    /// `let(:cart) { Cart.new }` and an RSpec `described_class`. With it,
    /// `cart.total` is recorded as `Cart.total`, which call resolution
    /// matches to the method on that class.
    types: HashMap<String, String>,
}

impl Scope {
    fn type_of(&self, receiver: &str) -> Option<&str> {
        let ty = self.types.get(receiver)?;
        // `let(:cart) { described_class.new }` takes the described class.
        if ty == "described_class" {
            return self.types.get(ty).map(String::as_str);
        }
        Some(ty)
    }
}

fn text<'a>(node: tree_sitter::Node, source: &'a str) -> &'a str {
    node.utf8_text(source.as_bytes()).unwrap_or_default()
}

/// A constant or `A::B` path in the dotted form callee names use (`A.B`).
fn const_path(node: tree_sitter::Node, source: &str) -> String {
    text(node, source)
        .trim_start_matches("::")
        .replace("::", ".")
}

fn is_const(node: tree_sitter::Node) -> bool {
    matches!(node.kind(), "constant" | "scope_resolution")
}

/// The class instantiated by `Cart.new(...)` or `described_class.new`.
fn new_target(node: tree_sitter::Node, source: &str) -> Option<String> {
    if node.kind() != "call" {
        return None;
    }
    let method = node.child_by_field_name("method")?;
    if text(method, source) != "new" {
        return None;
    }
    let receiver = node.child_by_field_name("receiver")?;
    if is_const(receiver) {
        Some(const_path(receiver, source))
    } else if receiver.kind() == "identifier" && text(receiver, source) == "described_class" {
        Some("described_class".to_string())
    } else {
        None
    }
}

/// The last expression of a block (`{ Cart.new }`), which is its value.
fn block_value(block: tree_sitter::Node) -> Option<tree_sitter::Node> {
    let body = block.child_by_field_name("body")?;
    let mut cursor = body.walk();
    let last = body.named_children(&mut cursor).last();
    last
}

/// Every parameter name under a parameter list.
fn collect_params(node: tree_sitter::Node, source: &str, locals: &mut HashSet<String>) {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "identifier" => {
                locals.insert(text(child, source).to_string());
            }
            "destructured_parameter" => collect_params(child, source, locals),
            _ => {
                if let Some(name) = child.child_by_field_name("name") {
                    locals.insert(text(name, source).to_string());
                }
            }
        }
    }
}

/// Record assignment targets: `x = ...`, `x, y = ...`, `*rest = ...`.
fn collect_targets(node: tree_sitter::Node, source: &str, locals: &mut HashSet<String>) {
    match node.kind() {
        "identifier" => {
            locals.insert(text(node, source).to_string());
        }
        "left_assignment_list" | "destructured_left_assignment" | "rest_assignment" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                collect_targets(child, source, locals);
            }
        }
        _ => {}
    }
}

/// Gather the locals and receiver types declared in `node`'s scope. Nested
/// `def`, `class` and `module` bodies are separate scopes and are skipped;
/// blocks share the enclosing scope (a simplification that only widens the
/// set of names treated as variables).
fn collect_scope(node: tree_sitter::Node, source: &str, scope: &mut Scope) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "method" | "singleton_method" | "class" | "module" | "singleton_class" => continue,
            "method_parameters" | "block_parameters" | "lambda_parameters" => {
                collect_params(child, source, &mut scope.locals);
                continue;
            }
            "exception_variable" => {
                collect_targets(
                    child.named_child(0).unwrap_or(child),
                    source,
                    &mut scope.locals,
                );
            }
            "for" => {
                if let Some(pattern) = child.child_by_field_name("pattern") {
                    collect_targets(pattern, source, &mut scope.locals);
                }
            }
            "assignment" | "operator_assignment" => {
                if let Some(left) = child.child_by_field_name("left") {
                    collect_targets(left, source, &mut scope.locals);
                    let target = match left.kind() {
                        "identifier" | "instance_variable" => Some(text(left, source)),
                        _ => None,
                    };
                    let class = child
                        .child_by_field_name("right")
                        .and_then(|r| new_target(r, source));
                    if let (Some(target), Some(class)) = (target, class) {
                        scope.types.insert(target.to_string(), class);
                    }
                }
            }
            "call" => {
                // RSpec `let(:cart) { Cart.new }`, `subject(:cart) { ... }`
                // and `subject { ... }`: `cart` is a helper returning a Cart.
                let method = child
                    .child_by_field_name("method")
                    .map(|m| text(m, source))
                    .unwrap_or_default();
                if matches!(method, "let" | "let!" | "subject" | "subject!") {
                    let named = child.child_by_field_name("arguments").and_then(|args| {
                        let mut c = args.walk();
                        let first = args.named_children(&mut c).next();
                        first.filter(|a| a.kind() == "simple_symbol")
                    });
                    let name = match named {
                        Some(sym) => text(sym, source).trim_start_matches(':').to_string(),
                        None if method.starts_with("subject") => "subject".to_string(),
                        None => String::new(),
                    };
                    if !name.is_empty() {
                        scope.locals.insert(name.clone());
                        let class = child
                            .child_by_field_name("block")
                            .and_then(block_value)
                            .and_then(|v| new_target(v, source));
                        if let Some(class) = class {
                            // A named subject is also `subject`.
                            if method.starts_with("subject") {
                                scope.types.insert("subject".to_string(), class.clone());
                            }
                            scope.types.insert(name, class);
                        }
                    }
                }
            }
            _ => {}
        }
        collect_scope(child, source, scope);
    }
}

/// Instance-variable types assigned anywhere in a class (`@cart = Cart.new`
/// in `initialize`), visible to all of its methods.
fn collect_ivar_types(node: tree_sitter::Node, source: &str, types: &mut HashMap<String, String>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "class" | "module" => continue,
            "assignment" | "operator_assignment" => {
                let left = child.child_by_field_name("left");
                let class = child
                    .child_by_field_name("right")
                    .and_then(|r| new_target(r, source));
                if let (Some(left), Some(class)) = (left, class) {
                    if left.kind() == "instance_variable" {
                        types.insert(text(left, source).to_string(), class);
                    }
                }
            }
            _ => {}
        }
        collect_ivar_types(child, source, types);
    }
}

/// The callee of a call, qualified by its receiver when that names a class:
/// `Cart.build` and `cart.total` (with `cart = Cart.new`) give `Cart.build`
/// and `Cart.total`, and `Cart.new` gives the class `Cart`. Calls on other
/// receivers keep the bare method name.
fn callee_name(node: tree_sitter::Node, method: &str, source: &str, scope: &Scope) -> String {
    let Some(receiver) = node.child_by_field_name("receiver") else {
        return method.to_string();
    };
    let class = if is_const(receiver) {
        Some(const_path(receiver, source))
    } else {
        match receiver.kind() {
            "identifier" | "instance_variable" => {
                scope.type_of(text(receiver, source)).map(String::from)
            }
            "call" => new_target(receiver, source).and_then(|t| {
                if t == "described_class" {
                    scope.type_of(&t).map(String::from)
                } else {
                    Some(t)
                }
            }),
            _ => None,
        }
    };
    match class {
        Some(class) if method == "new" => class,
        Some(class) => format!("{class}.{method}"),
        None => method.to_string(),
    }
}

impl RubyParser {
    pub fn new() -> Self {
        Self
    }

    fn push_call(
        result: &mut ParseResult,
        caller: Option<&str>,
        callee: String,
        node: tree_sitter::Node,
    ) {
        result.calls.push(ParsedCall {
            caller_name: caller.unwrap_or("<module>").to_string(),
            callee_name: callee,
            line: node.start_position().row as u32 + 1,
        });
    }

    /// Visit the children of `node`.
    fn visit_children(
        node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
        scope: &Scope,
    ) {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            Self::visit(child, source, result, parent_name, scope);
        }
    }

    /// Visit one node. `parent_name` is the enclosing class, module or method
    /// (the caller of any call found; `None` at file scope), and `scope` what
    /// is known about local names.
    fn visit(
        node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
        scope: &Scope,
    ) {
        match node.kind() {
            "method" | "singleton_method" => {
                let Some(name_node) = node.child_by_field_name("name") else {
                    return;
                };
                let name = text(name_node, source).to_string();
                let singleton = node.kind() == "singleton_method";
                let qualified = match (parent_name, singleton) {
                    (Some(p), false) => format!("{}#{}", p, name),
                    (Some(p), true) => format!("{}.{}", p, name),
                    (None, _) => name.clone(),
                };
                let kind = if parent_name.is_some() || singleton {
                    SymbolKind::Method
                } else {
                    SymbolKind::Function
                };
                let signature = if singleton {
                    format!("def self.{}", name)
                } else {
                    text(node, source)
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_string()
                };
                result.symbols.push(ParsedSymbol {
                    name,
                    qualified_name: qualified.clone(),
                    kind,
                    line_start: node.start_position().row as u32 + 1,
                    line_end: node.end_position().row as u32 + 1,
                    is_exported: true,
                    signature,
                    decorators: Vec::new(),
                    parent_name: parent_name.map(String::from),
                });
                // A method sees its own locals and parameters, and the
                // receiver types of its class (instance variables, lets);
                // its own variables shadow those.
                let mut own = Scope::default();
                collect_scope(node, source, &mut own);
                let mut method_scope = Scope {
                    types: scope.types.clone(),
                    ..Scope::default()
                };
                for local in &own.locals {
                    method_scope.types.remove(local);
                }
                method_scope.types.extend(own.types);
                method_scope.locals = own.locals;
                if let Some(body) = node.child_by_field_name("body") {
                    Self::visit(body, source, result, Some(&qualified), &method_scope);
                }
            }
            "class" | "module" => {
                let Some(name_node) = node.child_by_field_name("name") else {
                    return;
                };
                // `class Shop::Cart` declares `Cart` inside `Shop`.
                let name = match name_node.kind() {
                    "scope_resolution" => name_node
                        .child_by_field_name("name")
                        .map(|n| text(n, source))
                        .unwrap_or_else(|| text(name_node, source)),
                    _ => text(name_node, source),
                }
                .to_string();
                let path = text(name_node, source).trim_start_matches("::");
                let qualified = match parent_name {
                    Some(p) => format!("{}::{}", p, path),
                    None => path.to_string(),
                };
                let (kind, keyword) = if node.kind() == "class" {
                    (SymbolKind::Class, "class")
                } else {
                    (SymbolKind::Module, "module")
                };
                result.symbols.push(ParsedSymbol {
                    name: name.clone(),
                    qualified_name: qualified.clone(),
                    kind,
                    line_start: node.start_position().row as u32 + 1,
                    line_end: node.end_position().row as u32 + 1,
                    is_exported: true,
                    signature: format!("{} {}", keyword, name),
                    decorators: Vec::new(),
                    parent_name: parent_name.map(String::from),
                });
                let mut class_scope = Scope::default();
                collect_ivar_types(node, source, &mut class_scope.types);
                collect_scope(node, source, &mut class_scope);
                if let Some(body) = node.child_by_field_name("body") {
                    Self::visit(body, source, result, Some(&qualified), &class_scope);
                }
            }
            "call" => Self::visit_call(node, source, result, parent_name, scope),
            // A bare word that isn't a variable is a call without arguments.
            "identifier" => {
                let name = text(node, source);
                // `_1` and `it` are implicit block parameters.
                let block_param = name == "it"
                    || name
                        .strip_prefix('_')
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
                if !block_param && !scope.locals.contains(name) && !NOT_CALLS.contains(&name) {
                    Self::push_call(result, parent_name, name.to_string(), node);
                }
            }
            // Only the value side runs code; the target is a variable or a
            // setter (`self.name = x`), not a call to follow.
            "assignment" | "operator_assignment" => {
                if let Some(right) = node.child_by_field_name("right") {
                    Self::visit(right, source, result, parent_name, scope);
                }
            }
            // Declarations, not code that runs.
            "method_parameters" | "block_parameters" | "lambda_parameters"
            | "exception_variable" | "alias" | "undef" => {}
            "for" => {
                for field in ["value", "body"] {
                    if let Some(part) = node.child_by_field_name(field) {
                        Self::visit(part, source, result, parent_name, scope);
                    }
                }
            }
            _ => Self::visit_children(node, source, result, parent_name, scope),
        }
    }

    fn visit_call(
        node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
        scope: &Scope,
    ) {
        let method = node
            .child_by_field_name("method")
            .map(|m| text(m, source).to_string())
            .unwrap_or_default();
        match method.as_str() {
            "require" | "require_relative" => {
                if let Some(args) = node.child_by_field_name("arguments") {
                    let path = text(args, source)
                        .trim_matches('(')
                        .trim_matches(')')
                        .trim_matches('\'')
                        .trim_matches('"')
                        .to_string();
                    let is_relative = method == "require_relative";
                    result.imports.push(ParsedImport {
                        imported_name: path.clone(),
                        module_path: path,
                        line: node.start_position().row as u32 + 1,
                        is_external: !is_relative,
                        original_name: None,
                    });
                }
                return;
            }
            "attr_accessor" | "attr_reader" | "attr_writer" => {
                // attr_accessor/attr_reader/attr_writer generate methods
                // Extract each symbol argument as a Method symbol
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut arg_cursor = args.walk();
                    for arg in args.children(&mut arg_cursor) {
                        if arg.kind() != "simple_symbol" {
                            continue;
                        }
                        let sym_text = text(arg, source).trim_start_matches(':').to_string();
                        if sym_text.is_empty() {
                            continue;
                        }
                        let qualified = match parent_name {
                            Some(p) => format!("{}#{}", p, sym_text),
                            None => sym_text.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: sym_text.clone(),
                            qualified_name: qualified,
                            kind: SymbolKind::Method,
                            line_start: node.start_position().row as u32 + 1,
                            line_end: node.end_position().row as u32 + 1,
                            is_exported: true,
                            signature: format!("{} :{}", method, sym_text),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                        });
                    }
                }
                return;
            }
            _ => {}
        }

        if !method.is_empty() && !NOT_CALLS.contains(&method.as_str()) {
            let callee = callee_name(node, &method, source, scope);
            Self::push_call(result, parent_name, callee, node);
        }

        // `RSpec.describe Cart do ... end`: inside, `described_class` is
        // Cart and so is the implicit `subject`.
        let described = if matches!(method.as_str(), "describe" | "context") {
            node.child_by_field_name("arguments").and_then(|args| {
                let mut c = args.walk();
                let first = args.named_children(&mut c).next();
                first
                    .filter(|a| is_const(*a))
                    .map(|a| const_path(a, source))
            })
        } else {
            None
        };
        let inner;
        let scope = match described {
            Some(class) => {
                let mut s = scope.clone();
                s.types.insert("described_class".to_string(), class.clone());
                s.types.entry("subject".to_string()).or_insert(class);
                inner = s;
                &inner
            }
            None => scope,
        };

        // The receiver, arguments and block hold calls of their own:
        // `expect(total(cart)).to eq(3)`, `it 'adds' do ... end`.
        for field in ["receiver", "arguments", "block"] {
            if let Some(part) = node.child_by_field_name(field) {
                Self::visit(part, source, result, parent_name, scope);
            }
        }
    }
}

impl LanguageParser for RubyParser {
    fn language(&self) -> Language {
        Language::Ruby
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_ruby::LANGUAGE.into())?;

        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;

        let root = tree.root_node();
        let mut result = ParseResult {
            syntax_error_count: crate::parse::count_syntax_errors(root),
            ..ParseResult::default()
        };

        // Synthetic symbol that owns calls made at file scope: scripts,
        // and RSpec `describe`/`it` blocks, which are top-level calls. As in
        // JS/TS, without it those calls would be dropped at insert, and it
        // is marked an entry point for dead-code analysis.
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

        let mut file_scope = Scope::default();
        collect_scope(root, source, &mut file_scope);
        Self::visit_children(root, source, &mut result, None, &file_scope);

        Ok(result)
    }
}
