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
            });
        }
    }

    /// Walk an import_clause node and extract all specifiers from it.
    fn extract_import_clause(
        clause_node: tree_sitter::Node,
        source: &str,
        module: &str,
        line: u32,
        is_external: bool,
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
                                });
                                found_specifier = true;
                            }
                        }
                    }
                }
            }
            if !found_specifier {
                // `export * from './b'` (incl. `export * as ns from './b'`)
                result.imports.push(ParsedImport {
                    imported_name: "*".to_string(),
                    module_path: module,
                    line,
                    is_external,
                    original_name: None,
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

        // The grammar misreads a call signature that starts with `<` on the
        // line after a member ending in `]`, `)` or `}` (it tries to continue
        // the previous member). Making the separator explicit keeps every
        // line and column where it was.
        let separated;
        let mut source = source;
        if error_count > 0 {
            if let Some(candidate) = separate_members(source) {
                if let Some(retry) = parser.parse(&candidate, None) {
                    let retry_errors = crate::parse::count_syntax_errors(retry.root_node());
                    if retry_errors < error_count {
                        tree = retry;
                        error_count = retry_errors;
                        separated = candidate;
                        source = &separated;
                    }
                }
            }
        }

        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut result = ParseResult {
            syntax_error_count: error_count,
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
