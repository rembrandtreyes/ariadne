use crate::parse::types::{
    Language, ParseResult, ParsedCall, ParsedImport, ParsedSymbol, SymbolKind,
};
use crate::parse::LanguageParser;

pub struct TypeScriptParser;

impl Default for TypeScriptParser {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeScriptParser {
    pub fn new() -> Self {
        Self
    }

    fn extract_symbols(
        node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
    ) {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            match child.kind() {
                // ── Function declarations ────────────────────────────────
                "function_declaration" | "generator_function_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = name_node
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        let qualified = match parent_name {
                            Some(p) => format!("{}.{}", p, name),
                            None => name.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: name.clone(),
                            qualified_name: qualified.clone(),
                            kind: SymbolKind::Function,
                            line_start: child.start_position().row as u32 + 1,
                            line_end: child.end_position().row as u32 + 1,
                            is_exported: false,
                            signature: child
                                .utf8_text(source.as_bytes())
                                .unwrap_or_default()
                                .lines()
                                .next()
                                .unwrap_or_default()
                                .to_string(),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                            parent_index: None,
                            facts: Default::default(),
                        });
                        Self::extract_symbols(child, source, result, Some(&qualified));
                    }
                }

                // ── Class declarations ───────────────────────────────────
                "class_declaration" | "abstract_class_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = name_node
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        let qualified = match parent_name {
                            Some(p) => format!("{}.{}", p, name),
                            None => name.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: name.clone(),
                            qualified_name: qualified.clone(),
                            kind: SymbolKind::Class,
                            line_start: child.start_position().row as u32 + 1,
                            line_end: child.end_position().row as u32 + 1,
                            is_exported: false,
                            signature: format!("class {}", name),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                            parent_index: None,
                            facts: Default::default(),
                        });
                        Self::extract_symbols(child, source, result, Some(&qualified));
                    }
                }

                // ── Namespaces (TS-specific) ─────────────────────────────
                // `namespace Result { export function ok() {} }`: its
                // members are reached as `Result.ok`. Often declared beside
                // a type of the same name (`type Result = …`), which the
                // namespace extends with values. A dotted name
                // (`namespace A.B`) and `declare module "x"` are read as
                // before: their members as the file's own.
                "internal_module"
                    if child
                        .child_by_field_name("name")
                        .is_some_and(|n| n.kind() == "identifier") =>
                {
                    let name = child
                        .child_by_field_name("name")
                        .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                        .unwrap_or_default()
                        .to_string();
                    let qualified = match parent_name {
                        Some(p) => format!("{}.{}", p, name),
                        None => name.clone(),
                    };
                    result.symbols.push(ParsedSymbol {
                        name: name.clone(),
                        qualified_name: qualified.clone(),
                        kind: SymbolKind::Module,
                        line_start: child.start_position().row as u32 + 1,
                        line_end: child.end_position().row as u32 + 1,
                        is_exported: false,
                        signature: format!("namespace {}", name),
                        decorators: Vec::new(),
                        parent_name: parent_name.map(String::from),
                        parent_index: None,
                        facts: Default::default(),
                    });
                    if let Some(body) = child.child_by_field_name("body") {
                        Self::extract_symbols(body, source, result, Some(&qualified));
                    }
                }

                // ── Interface declarations (TS-specific) ─────────────────
                "interface_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = name_node
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        let qualified = match parent_name {
                            Some(p) => format!("{}.{}", p, name),
                            None => name.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: name.clone(),
                            qualified_name: qualified,
                            kind: SymbolKind::Interface,
                            line_start: child.start_position().row as u32 + 1,
                            line_end: child.end_position().row as u32 + 1,
                            is_exported: false,
                            signature: format!("interface {}", name),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                            parent_index: None,
                            facts: Default::default(),
                        });
                    }
                }

                // ── Type alias declarations (TS-specific) ────────────────
                "type_alias_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = name_node
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        let qualified = match parent_name {
                            Some(p) => format!("{}.{}", p, name),
                            None => name.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: name.clone(),
                            qualified_name: qualified,
                            kind: SymbolKind::TypeAlias,
                            line_start: child.start_position().row as u32 + 1,
                            line_end: child.end_position().row as u32 + 1,
                            is_exported: false,
                            signature: format!("type {}", name),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                            parent_index: None,
                            facts: Default::default(),
                        });
                    }
                }

                // ── Enum declarations (TS-specific) ──────────────────────
                "enum_declaration" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = name_node
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        let qualified = match parent_name {
                            Some(p) => format!("{}.{}", p, name),
                            None => name.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: name.clone(),
                            qualified_name: qualified,
                            kind: SymbolKind::Enum,
                            line_start: child.start_position().row as u32 + 1,
                            line_end: child.end_position().row as u32 + 1,
                            is_exported: false,
                            signature: format!("enum {}", name),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                            parent_index: None,
                            facts: Default::default(),
                        });
                    }
                }

                // ── Method definitions (inside classes) ──────────────────
                "method_definition" => {
                    if let Some(name_node) = child.child_by_field_name("name") {
                        let name = name_node
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        let qualified = match parent_name {
                            Some(p) => format!("{}.{}", p, name),
                            None => name.clone(),
                        };
                        result.symbols.push(ParsedSymbol {
                            name: name.clone(),
                            qualified_name: qualified,
                            kind: SymbolKind::Method,
                            line_start: child.start_position().row as u32 + 1,
                            line_end: child.end_position().row as u32 + 1,
                            is_exported: false,
                            signature: child
                                .utf8_text(source.as_bytes())
                                .unwrap_or_default()
                                .lines()
                                .next()
                                .unwrap_or_default()
                                .to_string(),
                            decorators: Vec::new(),
                            parent_name: parent_name.map(String::from),
                            parent_index: None,
                            facts: Default::default(),
                        });
                    }
                }

                // ── Lexical declarations (const/let) & variable declarations (var) ──
                // Extract arrow functions and function expressions as Function symbols.
                // Extract other const bindings as Constant symbols.
                "lexical_declaration" | "variable_declaration" => {
                    Self::extract_variable_declarators(child, source, result, parent_name);
                }

                // ── Import statements ────────────────────────────────────
                // Properly extract each named import, default import, and namespace import.
                "import_statement" => {
                    Self::extract_imports(child, source, result);
                }

                // ── Call expressions ─────────────────────────────────────
                "call_expression" | "new_expression" => {
                    // Call sites are recorded by the shared semantic pass
                    // (`ecma::analyze`); recurse for nested declarations.
                    Self::extract_symbols(child, source, result, parent_name);
                }

                // ── JSX elements as calls ────────────────────────────────
                "jsx_self_closing_element" => {
                    Self::extract_jsx_call(child, source, result, parent_name);
                }
                "jsx_opening_element" => {
                    Self::extract_jsx_call(child, source, result, parent_name);
                }

                // ── Export statements ─────────────────────────────────────
                "export_statement" => {
                    Self::extract_export(child, source, result, parent_name);
                }

                // ── Default: recurse ────────────────────────────────────
                _ => {
                    Self::extract_symbols(child, source, result, parent_name);
                }
            }
        }
    }

    /// Does `node` have the keyword `word` among its own children (`type`
    /// in `import type { T }` or `import { type T }`)?
    fn has_keyword(node: tree_sitter::Node, word: &str) -> bool {
        let mut cursor = node.walk();
        let found = node
            .children(&mut cursor)
            .any(|child| !child.is_named() && child.kind() == word);
        found
    }

    /// Extract individual imports from an import_statement node.
    /// Handles: named imports, default imports, namespace imports, and side-effect imports.
    fn extract_imports(import_node: tree_sitter::Node, source: &str, result: &mut ParseResult) {
        // Get the module path from the `source` field of the import_statement
        let module = match import_node.child_by_field_name("source") {
            Some(source_node) => {
                let raw = source_node.utf8_text(source.as_bytes()).unwrap_or_default();
                raw.trim_matches('\'').trim_matches('"').to_string()
            }
            None => return,
        };
        let is_external = !module.starts_with('.') && !module.starts_with('/');
        let line = import_node.start_position().row as u32 + 1;
        // `import type …`: nothing of it is left once the code runs.
        let type_only = Self::has_keyword(import_node, "type");

        let mut found_any = false;

        // Walk direct children to find import clauses
        let mut cursor = import_node.walk();
        for child in import_node.children(&mut cursor) {
            match child.kind() {
                // `import X from 'mod'` - default import (identifier as direct child of import_clause or import_statement)
                "identifier" => {
                    let name = child
                        .utf8_text(source.as_bytes())
                        .unwrap_or_default()
                        .to_string();
                    if !name.is_empty() {
                        result.imports.push(ParsedImport {
                            imported_name: name,
                            module_path: module.clone(),
                            line,
                            is_external,
                            original_name: None,
                            kind: if type_only {
                                crate::parse::types::ImportKind::Type
                            } else {
                                crate::parse::types::ImportKind::Default
                            },
                        });
                        found_any = true;
                    }
                }
                // import_clause contains the actual specifiers
                "import_clause" => {
                    Self::extract_import_clause(
                        child,
                        source,
                        &module,
                        line,
                        is_external,
                        type_only,
                        result,
                        &mut found_any,
                    );
                }
                _ => {}
            }
        }

        // Side-effect import: `import 'module'` - no specifiers
        if !found_any {
            result.imports.push(ParsedImport {
                imported_name: module.clone(),
                module_path: module,
                line,
                is_external,
                original_name: None,
                kind: crate::parse::types::ImportKind::SideEffect,
            });
        }
    }

    /// Walk an import_clause node and extract all specifiers from it.
    #[allow(clippy::too_many_arguments)]
    fn extract_import_clause(
        clause_node: tree_sitter::Node,
        source: &str,
        module: &str,
        line: u32,
        is_external: bool,
        type_only: bool,
        result: &mut ParseResult,
        found_any: &mut bool,
    ) {
        let mut cursor = clause_node.walk();
        for child in clause_node.children(&mut cursor) {
            match child.kind() {
                // Default import: `import React from 'react'`
                "identifier" => {
                    let name = child
                        .utf8_text(source.as_bytes())
                        .unwrap_or_default()
                        .to_string();
                    if !name.is_empty() {
                        result.imports.push(ParsedImport {
                            imported_name: name,
                            module_path: module.to_string(),
                            line,
                            is_external,
                            original_name: None,
                            kind: if type_only {
                                crate::parse::types::ImportKind::Type
                            } else {
                                crate::parse::types::ImportKind::Default
                            },
                        });
                        *found_any = true;
                    }
                }
                // Namespace import: `import * as X from 'bar'`
                "namespace_import" => {
                    // The identifier after `as` is the name we want
                    let mut ns_cursor = child.walk();
                    for ns_child in child.children(&mut ns_cursor) {
                        if ns_child.kind() == "identifier" {
                            let name = ns_child
                                .utf8_text(source.as_bytes())
                                .unwrap_or_default()
                                .to_string();
                            if !name.is_empty() {
                                result.imports.push(ParsedImport {
                                    imported_name: name,
                                    module_path: module.to_string(),
                                    line,
                                    is_external,
                                    original_name: None,
                                    kind: if type_only {
                                        crate::parse::types::ImportKind::Type
                                    } else {
                                        crate::parse::types::ImportKind::Namespace
                                    },
                                });
                                *found_any = true;
                            }
                        }
                    }
                }
                // Named imports: `import { a, b as c } from 'mod'`
                "named_imports" => {
                    let mut named_cursor = child.walk();
                    for spec in child.children(&mut named_cursor) {
                        if spec.kind() == "import_specifier" {
                            // The `alias` field (if any) is the LOCAL binding;
                            // the `name` field is the name as exported by the
                            // source module. Resolution needs both: callers
                            // reference the local name, but the symbol in the
                            // target file carries the original name.
                            let name_text = spec.child_by_field_name("name").map(|n| {
                                n.utf8_text(source.as_bytes())
                                    .unwrap_or_default()
                                    .to_string()
                            });
                            let alias_text = spec.child_by_field_name("alias").map(|n| {
                                n.utf8_text(source.as_bytes())
                                    .unwrap_or_default()
                                    .to_string()
                            });
                            let (imported_name, original_name) = match (alias_text, name_text) {
                                (Some(alias), orig) => (alias, orig),
                                (None, Some(name)) => (name, None),
                                (None, None) => (
                                    spec.utf8_text(source.as_bytes())
                                        .unwrap_or_default()
                                        .trim()
                                        .to_string(),
                                    None,
                                ),
                            };
                            if !imported_name.is_empty() {
                                result.imports.push(ParsedImport {
                                    imported_name,
                                    module_path: module.to_string(),
                                    line,
                                    is_external,
                                    original_name,
                                    kind: if type_only || Self::has_keyword(spec, "type") {
                                        crate::parse::types::ImportKind::Type
                                    } else {
                                        crate::parse::types::ImportKind::Named
                                    },
                                });
                                *found_any = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Extract variable declarators from const/let/var declarations.
    /// Arrow functions and function expressions become Function symbols.
    /// Other bindings become Constant (for const) or Variable (for let/var).
    fn extract_variable_declarators(
        decl_node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
    ) {
        let is_const = decl_node.kind() == "lexical_declaration" && {
            let mut c = decl_node.walk();
            let result = decl_node.children(&mut c).any(|ch| {
                ch.kind() == "const"
                    || ch.utf8_text(source.as_bytes()).unwrap_or_default() == "const"
            });
            result
        };

        let mut cursor = decl_node.walk();
        for child in decl_node.children(&mut cursor) {
            if child.kind() == "variable_declarator" {
                let name = match child.child_by_field_name("name") {
                    Some(n) => {
                        let text = n
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        // Skip destructuring patterns (they start with { or [)
                        if text.starts_with('{') || text.starts_with('[') {
                            continue;
                        }
                        text
                    }
                    None => continue,
                };

                let qualified = match parent_name {
                    Some(p) => format!("{}.{}", p, name),
                    None => name.clone(),
                };

                // Check if the value is an arrow function or function
                // expression, unwrapping `satisfies`/`as`/parens first —
                // `export const f = ((x) => x) satisfies F` is still a
                // function.
                let value_node = child.child_by_field_name("value");
                let unwrapped_value = value_node.map(Self::unwrap_expression);
                let is_function = unwrapped_value.is_some_and(|v| {
                    matches!(
                        v.kind(),
                        "arrow_function"
                            | "function_expression"
                            | "function"
                            | "generator_function"
                    )
                });

                let kind = if is_function {
                    SymbolKind::Function
                } else if is_const {
                    SymbolKind::Constant
                } else {
                    SymbolKind::Variable
                };

                let sig = decl_node
                    .utf8_text(source.as_bytes())
                    .unwrap_or_default()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();

                result.symbols.push(ParsedSymbol {
                    name: name.clone(),
                    qualified_name: qualified.clone(),
                    kind,
                    line_start: child.start_position().row as u32 + 1,
                    line_end: child.end_position().row as u32 + 1,
                    is_exported: false,
                    signature: sig,
                    decorators: Vec::new(),
                    parent_name: parent_name.map(String::from),
                    parent_index: None,
                    facts: Default::default(),
                });

                // Recurse into the function body if it is a function value
                if is_function {
                    if let Some(v) = value_node {
                        Self::extract_symbols(v, source, result, Some(&qualified));
                    }
                } else if let Some(v) = unwrapped_value
                    .filter(|v| matches!(v.kind(), "identifier" | "member_expression"))
                {
                    // Aliased reference: `const sanitize = sanitizeForPrompt;`
                    // Emit a call edge alias -> target so references through
                    // the alias reach the target's caller list instead of
                    // silently vanishing.
                    let target = v
                        .utf8_text(source.as_bytes())
                        .unwrap_or_default()
                        .to_string();
                    if !target.is_empty() {
                        result.calls.push(ParsedCall {
                            caller_name: name.clone(),
                            callee_name: target,
                            line: child.start_position().row as u32 + 1,
                            ..Default::default()
                        });
                    }
                } else {
                    // Still recurse to find nested calls
                    Self::extract_symbols(child, source, result, parent_name);
                }
            }
        }
    }

    /// Peel wrapper expressions that carry no runtime meaning for symbol
    /// classification: `(expr)`, `expr satisfies T`, `expr as T`, `expr!`.
    fn unwrap_expression(mut node: tree_sitter::Node) -> tree_sitter::Node {
        while matches!(
            node.kind(),
            "parenthesized_expression"
                | "satisfies_expression"
                | "as_expression"
                | "non_null_expression"
        ) {
            match node.named_child(0) {
                Some(inner) => node = inner,
                None => break,
            }
        }
        node
    }

    /// Extract JSX element usage as a call expression.
    /// Only components (uppercase first letter) are treated as calls.
    fn extract_jsx_call(
        jsx_node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
    ) {
        let caller = parent_name.unwrap_or("<module>").to_string();
        // Pass 1: extract the component tag name (uppercase-first identifiers only).
        let mut cursor = jsx_node.walk();
        for child in jsx_node.children(&mut cursor) {
            match child.kind() {
                "identifier" | "member_expression" | "nested_identifier" => {
                    let tag_name = child
                        .utf8_text(source.as_bytes())
                        .unwrap_or_default()
                        .to_string();
                    // Only treat uppercase-starting tags as component calls
                    // (lowercase tags like <div> are HTML elements)
                    if tag_name.starts_with(|c: char| c.is_uppercase()) {
                        result.calls.push(ParsedCall {
                            caller_name: caller.clone(),
                            callee_name: tag_name,
                            line: jsx_node.start_position().row as u32 + 1,
                            ..Default::default()
                        });
                    }
                    break; // Only process the first identifier (the tag name)
                }
                _ => {}
            }
        }
        // Pass 2 (A2): track bare identifier prop values as call edges.
        // e.g., <Form onSubmit={handleSubmit} /> emits caller→handleSubmit.
        // Scope: bare identifiers only; ternaries and member expressions are deferred.
        let mut attr_cursor = jsx_node.walk();
        for child in jsx_node.children(&mut attr_cursor) {
            if child.kind() == "jsx_attribute" {
                let mut expr_cursor = child.walk();
                for attr_child in child.children(&mut expr_cursor) {
                    if attr_child.kind() == "jsx_expression" {
                        let mut ident_cursor = attr_child.walk();
                        for expr_child in attr_child.children(&mut ident_cursor) {
                            if expr_child.kind() == "identifier" {
                                let ident = expr_child
                                    .utf8_text(source.as_bytes())
                                    .unwrap_or_default()
                                    .to_string();
                                if !ident.is_empty() {
                                    result.calls.push(ParsedCall {
                                        caller_name: caller.clone(),
                                        callee_name: ident,
                                        line: expr_child.start_position().row as u32 + 1,
                                        ..Default::default()
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        // Recurse into children to find nested JSX calls and regular calls
        Self::extract_symbols(jsx_node, source, result, parent_name);
    }

    /// Handle export statements.
    /// - `export function/class/const ...` -- recurse and mark symbols
    /// - `export default ...` -- recurse, mark as exported
    /// - `export { a, b }` -- look up existing symbols and mark as exported
    fn extract_export(
        export_node: tree_sitter::Node,
        source: &str,
        result: &mut ParseResult,
        parent_name: Option<&str>,
    ) {
        let symbols_before = result.symbols.len();
        let mut has_default = false;
        let mut has_export_clause = false;

        // Check for `default` keyword and `export_clause`
        let mut cursor = export_node.walk();
        for child in export_node.children(&mut cursor) {
            if child.kind() == "default"
                || (child.kind() == "identifier"
                    && child.utf8_text(source.as_bytes()).unwrap_or_default() == "default")
            {
                has_default = true;
            }
            if child.kind() == "export_clause" {
                has_export_clause = true;
            }
        }

        // Re-export: `export { a } from './b'` / `export type { T } from './b'`
        // / `export * from './b'`. These reference the SOURCE module's symbols,
        // not local ones — record an import row for dependency tracking and do
        // NOT mark same-named local symbols as exported.
        if let Some(source_node) = export_node.child_by_field_name("source") {
            let module = source_node
                .utf8_text(source.as_bytes())
                .unwrap_or_default()
                .trim_matches('\'')
                .trim_matches('"')
                .to_string();
            let is_external = !module.starts_with('.') && !module.starts_with('/');
            let line = export_node.start_position().row as u32 + 1;
            // `export type { T } from …`, `export type * from …`.
            let type_only = Self::has_keyword(export_node, "type");
            let mut found_specifier = false;
            let mut clause_cursor = export_node.walk();
            for child in export_node.children(&mut clause_cursor) {
                if child.kind() == "export_clause" {
                    let mut spec_cursor = child.walk();
                    for spec in child.children(&mut spec_cursor) {
                        if spec.kind() == "export_specifier" {
                            let name = spec
                                .child_by_field_name("name")
                                .and_then(|n| n.utf8_text(source.as_bytes()).ok())
                                .unwrap_or_default()
                                .to_string();
                            if !name.is_empty() {
                                result.imports.push(ParsedImport {
                                    imported_name: name,
                                    module_path: module.clone(),
                                    line,
                                    is_external,
                                    original_name: None,
                                    kind: if type_only || Self::has_keyword(spec, "type") {
                                        crate::parse::types::ImportKind::Type
                                    } else {
                                        crate::parse::types::ImportKind::Reexport
                                    },
                                });
                                found_specifier = true;
                            }
                        }
                    }
                }
            }
            if !found_specifier {
                // `export * from './b'`, or `export * as ns from './b'`,
                // which exports one name, `ns`, standing for all of `./b`.
                let mut ns_cursor = export_node.walk();
                let namespace = export_node
                    .children(&mut ns_cursor)
                    .find(|c| c.kind() == "namespace_export")
                    .and_then(|ns| ns.named_child(0))
                    .and_then(|name| name.utf8_text(source.as_bytes()).ok())
                    .map(str::to_string);
                result.imports.push(ParsedImport {
                    imported_name: namespace.unwrap_or_else(|| "*".to_string()),
                    module_path: module,
                    line,
                    is_external,
                    original_name: None,
                    kind: if type_only {
                        crate::parse::types::ImportKind::Type
                    } else {
                        crate::parse::types::ImportKind::ReexportAll
                    },
                });
            }
            return;
        }

        if has_export_clause {
            // Handle `export { name1, name2 }` - look up existing symbols by name
            let mut clause_cursor = export_node.walk();
            for child in export_node.children(&mut clause_cursor) {
                if child.kind() == "export_clause" {
                    let mut spec_cursor = child.walk();
                    for spec in child.children(&mut spec_cursor) {
                        if spec.kind() == "export_specifier" {
                            // The `name` field is the local name being exported
                            let exported_name =
                                if let Some(name_node) = spec.child_by_field_name("name") {
                                    name_node
                                        .utf8_text(source.as_bytes())
                                        .unwrap_or_default()
                                        .to_string()
                                } else {
                                    spec.utf8_text(source.as_bytes())
                                        .unwrap_or_default()
                                        .trim()
                                        .to_string()
                                };
                            // Mark matching symbols as exported
                            for sym in result.symbols.iter_mut() {
                                if sym.name == exported_name {
                                    sym.is_exported = true;
                                }
                            }
                        }
                    }
                }
            }
        } else {
            // Recurse into the export statement to extract child declarations
            Self::extract_symbols(export_node, source, result, parent_name);

            // Mark only the symbols declared at THIS export's scope as
            // exported — never the locals nested inside an exported function's
            // body (wrongly-exported locals become name-fallback resolution
            // magnets for the whole service).
            for sym in result.symbols[symbols_before..].iter_mut() {
                if sym.parent_name.as_deref() == parent_name {
                    sym.is_exported = true;
                }
            }

            // For `export default expression` where expression is an identifier (not a declaration),
            // try to look up the existing symbol and mark it as exported
            if has_default && result.symbols.len() == symbols_before {
                let mut id_cursor = export_node.walk();
                for child in export_node.children(&mut id_cursor) {
                    if child.kind() == "identifier" {
                        let name = child
                            .utf8_text(source.as_bytes())
                            .unwrap_or_default()
                            .to_string();
                        if name != "default" {
                            for sym in result.symbols.iter_mut() {
                                if sym.name == name {
                                    sym.is_exported = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

impl LanguageParser for TypeScriptParser {
    fn language(&self) -> Language {
        Language::TypeScript
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        // .tsx needs the TSX grammar: LANGUAGE_TYPESCRIPT cannot parse JSX, and
        // LANGUAGE_TSX cannot parse `<T>expr` type assertions — that ambiguity
        // is why upstream ships two grammars. Dispatch on extension.
        let language = if file_path.ends_with(".tsx") {
            tree_sitter_typescript::LANGUAGE_TSX
        } else {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT
        };
        parser.set_language(&language.into())?;

        let mut tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;
        let mut error_count = crate::parse::count_syntax_errors(tree.root_node());

        // Syntax the grammar (tree-sitter-typescript 0.23.2, the latest
        // release) cannot read although TypeScript compiles it, written
        // over with text of the same length that it can: see
        // `rewrite_unreadable_syntax`. Offsets do not move, so names and
        // signatures are still read from the source as written.
        // The text the tree was parsed from when it is not `source`.
        let mut parsed_from: Option<String> = None;
        if error_count > 0 {
            if let Some(candidate) = rewrite_unreadable_syntax(source) {
                if let Some(retry) = parser.parse(&candidate, None) {
                    let retry_errors = crate::parse::count_syntax_errors(retry.root_node());
                    if retry_errors < error_count {
                        tree = retry;
                        error_count = retry_errors;
                        parsed_from = Some(candidate);
                    }
                }
            }
        }

        // The grammar misreads a call signature that starts with `<` on the
        // line after a member ending in `]`, `)` or `}` (it tries to continue
        // the previous member). Making the separator explicit keeps every
        // line and column where it was.
        let separated;
        let mut source = source;
        if error_count > 0 {
            let readable = rewrite_unreadable_syntax(source);
            if let Some(candidate) = separate_members(readable.as_deref().unwrap_or(source)) {
                if let Some(retry) = parser.parse(&candidate, None) {
                    let retry_errors = crate::parse::count_syntax_errors(retry.root_node());
                    if retry_errors < error_count {
                        tree = retry;
                        error_count = retry_errors;
                        separated = candidate;
                        source = &separated;
                        parsed_from = None;
                    }
                }
            }
        }

        // An `&` in JSX text that starts no character reference. Only JSX
        // text changes, so names are still read from `source`.
        if error_count > 0 {
            let text = parsed_from.as_deref().unwrap_or(source);
            if let Some((retry, retry_errors, _)) =
                crate::parse::reparse_jsx_text_ampersands(&mut parser, &tree, text, error_count)
            {
                tree = retry;
                error_count = retry_errors;
            }
        }

        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut result = ParseResult {
            syntax_error_count: error_count,
            syntax_error_line: crate::parse::first_syntax_error_line(root),
            ..ParseResult::default()
        };

        // Synthetic symbol that anchors module-level call edges.
        // Calls made at file scope have caller_name = "<module>"; without a
        // matching symbol in the DB they would be silently dropped in
        // pipeline/parsing.rs. Marked is_entry_point in dead_code.rs so the
        // BFS reachability analysis keeps all callee edges alive.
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
            parent_index: None,
            facts: Default::default(),
        });

        Self::extract_symbols(root, source, &mut result, None);
        crate::parse::ecma::analyze(root, source, &mut result);

        Ok(result)
    }
}

/// Which bytes of a source are code: not in a comment, a string, or the
/// text of a template literal. A quote opened in JSX text (`Don't`) runs to
/// the end of its line at most.
fn code_mask(source: &str) -> Vec<bool> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Code,
        LineComment,
        BlockComment,
        Quoted(u8),
        Template,
    }
    let bytes = source.as_bytes();
    let mut mask = vec![false; bytes.len()];
    let mut mode = Mode::Code;
    // Open `${` substitutions: the brace depth inside each.
    let mut substitutions: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let next = bytes.get(i + 1).copied();
        match mode {
            Mode::Code => match c {
                b'/' if next == Some(b'/') => mode = Mode::LineComment,
                b'/' if next == Some(b'*') => {
                    mode = Mode::BlockComment;
                    i += 1;
                }
                b'\'' | b'"' => mode = Mode::Quoted(c),
                b'`' => mode = Mode::Template,
                b'{' => {
                    mask[i] = true;
                    if let Some(depth) = substitutions.last_mut() {
                        *depth += 1;
                    }
                }
                b'}' => match substitutions.last_mut() {
                    Some(0) => {
                        substitutions.pop();
                        mode = Mode::Template;
                    }
                    Some(depth) => {
                        *depth -= 1;
                        mask[i] = true;
                    }
                    None => mask[i] = true,
                },
                _ => mask[i] = true,
            },
            Mode::LineComment => {
                if c == b'\n' {
                    mode = Mode::Code;
                    mask[i] = true;
                }
            }
            Mode::BlockComment => {
                if c == b'*' && next == Some(b'/') {
                    mode = Mode::Code;
                    i += 1;
                }
            }
            Mode::Quoted(quote) => {
                if c == b'\\' {
                    i += 1;
                } else if c == quote || c == b'\n' {
                    mode = Mode::Code;
                }
            }
            Mode::Template => {
                if c == b'\\' {
                    i += 1;
                } else if c == b'`' {
                    mode = Mode::Code;
                } else if c == b'$' && next == Some(b'{') {
                    substitutions.push(0);
                    mode = Mode::Code;
                    i += 1;
                }
            }
        }
        i += 1;
    }
    mask
}

/// TypeScript the grammar cannot read, written over with text of the same
/// length that it can. `None` when there is none.
///
/// - An import type among type arguments before a call,
///   `importOriginal<typeof import("./x")>()` (how vitest's `vi.mock`
///   factories are written): `import("./x")` becomes an identifier.
/// - Type arguments of a tagged template, `` styled.div<Props>`…` `` and
///   `` sql<Row[]>`…` ``: the arguments become spaces.
/// - `export type * from "./m"` and `export type * as ns from "./m"`:
///   `type` becomes spaces.
/// - Import attributes on a re-export, `export { a } from "./a.json" with
///   { type: "json" }`: the attributes become spaces.
/// - `accessor` after another modifier, `static accessor x = 1`: the
///   keyword becomes spaces (the grammar reads `accessor x` alone).
/// - Variance annotations, `type Box<in out T>`: `in` and `out` become
///   spaces.
/// - An `&` in a JSX attribute's string that starts no character reference,
///   `href="/?a=1&b=2"`: it becomes `+` (the grammar reads it as a broken
///   entity).
fn rewrite_unreadable_syntax(source: &str) -> Option<String> {
    let mask = code_mask(source);
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let mut changed = false;
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let code_at = |i: usize| mask.get(i).copied().unwrap_or(false);
    let skip_blanks_back = |mut i: usize| {
        while i > 0 && matches!(bytes[i - 1], b' ' | b'\t' | b'\n' | b'\r') {
            i -= 1;
        }
        i
    };

    for (at, _) in source.match_indices("import") {
        if !code_at(at) || (at > 0 && is_ident(bytes[at - 1])) {
            continue;
        }
        // `import` `(` string `)`, on one line.
        let mut j = at + "import".len();
        while matches!(bytes.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        if bytes.get(j) != Some(&b'(') {
            continue;
        }
        j += 1;
        while matches!(bytes.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        let Some(&quote) = bytes.get(j).filter(|q| matches!(q, b'"' | b'\'')) else {
            continue;
        };
        let Some(close_quote) = source[j + 1..]
            .find([quote as char, '\n'])
            .map(|k| j + 1 + k)
            .filter(|&k| bytes[k] == quote)
        else {
            continue;
        };
        let mut end = close_quote + 1;
        while matches!(bytes.get(end), Some(b' ' | b'\t')) {
            end += 1;
        }
        if bytes.get(end) != Some(&b')') {
            continue;
        }
        end += 1;
        // A type position: after `typeof`, or an argument of a type
        // argument list.
        let before = skip_blanks_back(at);
        let after_typeof = before >= 6
            && &source[before - 6..before] == "typeof"
            && (before == 6 || !is_ident(bytes[before - 7]));
        let in_type_arguments = before > 0 && matches!(bytes[before - 1], b'<' | b',') && {
            let mut k = end;
            while k < bytes.len() && (is_ident(bytes[k]) || bytes[k] == b'.') {
                k += 1;
            }
            while matches!(bytes.get(k), Some(b' ' | b'\t')) {
                k += 1;
            }
            matches!(bytes.get(k), Some(b'>' | b','))
        };
        // A type of the module named in an annotation, `x: import("./m").T<A>[]`.
        // A value there would be called (`import("./m").then(…)`).
        let annotates =
            before > 0 && bytes[before - 1] == b':' && bytes.get(end) == Some(&b'.') && {
                let mut k = end;
                while k < bytes.len() && (is_ident(bytes[k]) || bytes[k] == b'.') {
                    k += 1;
                }
                while matches!(bytes.get(k), Some(b' ' | b'\t')) {
                    k += 1;
                }
                !matches!(bytes.get(k), Some(b'(' | b'`'))
            };
        if !(after_typeof || in_type_arguments || annotates) {
            continue;
        }
        for byte in &mut out[at + "import".len()..end] {
            *byte = b'_';
        }
        changed = true;
    }

    for (tick, _) in source.match_indices('`') {
        // A template opens in code; its text is not code.
        if !code_at(tick.saturating_sub(1)) || tick == 0 || bytes[tick - 1] != b'>' {
            continue;
        }
        // The `<` that opens the type arguments ending just before it.
        let mut depth = 0i32;
        let mut k = tick - 1;
        let open = loop {
            let c = bytes[k];
            if code_at(k) {
                match c {
                    b'>' if k > 0 && bytes[k - 1] == b'=' => {}
                    b'>' | b')' | b']' | b'}' => depth += 1,
                    b'<' | b'(' | b'[' | b'{' => depth -= 1,
                    // Inside braces a `;` separates members of an
                    // object type; outside them the statement ended.
                    b';' if depth <= 1 => break None,
                    _ => {}
                }
                if depth == 0 {
                    break (c == b'<').then_some(k);
                }
            }
            if k == 0 {
                break None;
            }
            k -= 1;
        };
        let Some(open) = open else { continue };
        let tag_end = skip_blanks_back(open);
        if tag_end == 0
            || !(is_ident(bytes[tag_end - 1]) || matches!(bytes[tag_end - 1], b')' | b']'))
        {
            continue;
        }
        for byte in &mut out[open..tick] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        changed = true;
    }

    for (at, _) in source.match_indices("export") {
        if !code_at(at) || (at > 0 && is_ident(bytes[at - 1])) {
            continue;
        }
        let rest = &source[at + "export".len()..];
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let Some(after_type) = trimmed.strip_prefix("type") else {
            continue;
        };
        if !after_type.trim_start_matches([' ', '\t']).starts_with('*') {
            continue;
        }
        let type_at = at + "export".len() + (rest.len() - trimmed.len());
        for byte in &mut out[type_at..type_at + "type".len()] {
            *byte = b' ';
        }
        changed = true;
    }

    // Quoted strings written straight after `=`, as JSX attributes are.
    let mut at = 0;
    while let Some(eq) = source[at..].find('=').map(|k| at + k) {
        at = eq + 1;
        let Some(&quote) = bytes.get(eq + 1).filter(|q| matches!(q, b'"' | b'\'')) else {
            continue;
        };
        if !code_at(eq) || eq == 0 || !is_ident(bytes[eq - 1]) {
            continue;
        }
        let Some(close) = source[eq + 2..]
            .find([quote as char, '\n'])
            .map(|k| eq + 2 + k)
            .filter(|&k| bytes[k] == quote)
        else {
            continue;
        };
        for amp in eq + 2..close {
            if bytes[amp] != b'&' {
                continue;
            }
            if !crate::parse::starts_character_reference(&source[amp + 1..close]) {
                out[amp] = b'+';
                changed = true;
            }
        }
        at = close + 1;
    }

    // Words of code, with where each starts.
    let words: Vec<(usize, &str)> = {
        let mut words = Vec::new();
        let mut start = None;
        for (i, &b) in bytes.iter().enumerate() {
            let in_word = is_ident(b) && code_at(i);
            match (in_word, start) {
                (true, None) => start = Some(i),
                (false, Some(from)) => {
                    words.push((from, &source[from..i]));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(from) = start {
            words.push((from, &source[from..]));
        }
        words
    };
    let blank = |out: &mut Vec<u8>, from: usize, to: usize| {
        for byte in &mut out[from..to] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    for (index, &(at, word)) in words.iter().enumerate() {
        match word {
            "accessor" => {
                const MODIFIERS: &[&str] = &[
                    "static",
                    "override",
                    "public",
                    "private",
                    "protected",
                    "readonly",
                    "declare",
                    "abstract",
                ];
                let after_modifier = index > 0
                    && MODIFIERS.contains(&words[index - 1].1)
                    && source[words[index - 1].0 + words[index - 1].1.len()..at]
                        .chars()
                        .all(char::is_whitespace);
                let names_member = source[at + word.len()..]
                    .trim_start_matches([' ', '\t'])
                    .starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$' | '#' | '['));
                if after_modifier && names_member {
                    blank(&mut out, at, at + word.len());
                    changed = true;
                }
            }
            "in" | "out" => {
                // A type parameter: after `<` or `,`, or `in` before `out`,
                // and followed by the parameter's name.
                let before = skip_blanks_back(at);
                let opens = before > 0 && matches!(bytes[before - 1], b'<' | b',');
                let after_in = word == "out"
                    && index > 0
                    && words[index - 1].1 == "in"
                    && source[words[index - 1].0 + 2..at]
                        .chars()
                        .all(char::is_whitespace);
                let rest = &source[at + word.len()..];
                let spaced = rest.starts_with([' ', '\t']);
                let rest = rest.trim_start_matches([' ', '\t']);
                let named = rest.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$')
                    && !rest.starts_with("out ")
                    || (word == "in" && rest.starts_with("out "));
                let then = rest
                    .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
                    .trim_start_matches([' ', '\t']);
                let closes = then.starts_with(['>', ',', '='])
                    || then.starts_with("extends")
                    || (word == "in" && rest.starts_with("out "));
                if (opens || after_in) && spaced && named && closes {
                    blank(&mut out, at, at + word.len());
                    changed = true;
                }
            }
            "export" => {
                // `export … from "m" with { … }` on one statement.
                let Some(end) = source[at..].find([';', '\n']).map(|k| at + k) else {
                    continue;
                };
                let statement = &source[at..end];
                let Some(from) = statement.find(" from ") else {
                    continue;
                };
                let after = statement[from + " from ".len()..].trim_start();
                let Some(quote) = after.chars().next().filter(|q| matches!(q, '"' | '\'')) else {
                    continue;
                };
                let Some(close) = after[1..].find(quote) else {
                    continue;
                };
                let tail = &after[1 + close + 1..];
                let trimmed = tail.trim_start();
                if !(trimmed.starts_with("with") || trimmed.starts_with("assert"))
                    || !trimmed.trim_end().ends_with('}')
                {
                    continue;
                }
                let tail_at = end - tail.len();
                let attrs_at = tail_at + (tail.len() - trimmed.len());
                let attrs_end = tail_at + tail.trim_end().len();
                blank(&mut out, attrs_at, attrs_end);
                changed = true;
            }
            _ => {}
        }
    }

    if !changed {
        return None;
    }
    // Only ASCII was written, over ASCII.
    String::from_utf8(out).ok()
}

/// Append `;` to a line ending in `]`, `)` or `}` when the next line of code
/// starts with `<`. Returns `None` when nothing changes.
fn separate_members(source: &str) -> Option<String> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut changed = false;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_end();
        let ends_member =
            trimmed.ends_with(']') || trimmed.ends_with(')') || trimmed.ends_with('}');
        let next_code = lines[i + 1..]
            .iter()
            .map(|l| l.trim_start())
            .find(|l| !l.is_empty() && !l.starts_with("//"));
        if ends_member && next_code.is_some_and(|l| l.starts_with('<')) {
            out.push(format!("{trimmed};"));
            changed = true;
        } else {
            out.push((*line).to_string());
        }
    }
    changed.then(|| out.join("\n"))
}
