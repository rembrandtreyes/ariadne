//! Rust parser.
//!
//! Extracts symbols, imports and calls from tree-sitter syntax. For every
//! call it keeps what was written — the qualifier of `Vec::new()`, the
//! receiver of `self.db.query()` — and a syntactic description of the
//! receiver's type built from the function's parameters, `let` bindings and
//! patterns. Nothing is resolved here; `crate::resolve` evaluates these facts
//! against the whole index.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::types::{
    BindingKind, CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedBinding,
    ParsedCall, ParsedField, ParsedHeritage, ParsedImport, ParsedMacroCall, ParsedMacroFn,
    ParsedMacroValue, ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};
use crate::parse::LanguageParser;

pub struct RustParser;

impl Default for RustParser {
    fn default() -> Self {
        Self::new()
    }
}

impl RustParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for RustParser {
    fn language(&self) -> Language {
        Language::Rust
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;
        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;

        let mut walker = Walker {
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            parser,
            module: Vec::new(),
            fn_stack: Vec::new(),
            owner: None,
            scopes: Vec::new(),
            uses: Vec::new(),
            generics: Vec::new(),
            in_test: false,
            macro_depth: 0,
        };
        let src = Src {
            text: source,
            row_off: 0,
            col_off: 0,
        };
        walker.items(root, &src);
        Ok(walker.out)
    }
}

/// Methods whose closure argument receives the payload of the receiver:
/// `xs.iter().map(|x| …)`, `opt.and_then(|x| …)`.
const PAYLOAD_CLOSURE_METHODS: &[&str] = &[
    "map",
    "filter",
    "filter_map",
    "flat_map",
    "for_each",
    "any",
    "all",
    "find",
    "find_map",
    "position",
    "take_while",
    "skip_while",
    "inspect",
    "and_then",
    "is_some_and",
    "is_ok_and",
    "map_or",
    "map_or_else",
    "retain",
    "max_by_key",
    "min_by_key",
    "sort_by_key",
    "partition",
    "try_for_each",
];

/// How deep a locally inferred type description may nest before it is
/// dropped. Long `let` chains otherwise grow without bound.
const MAX_TYPE_DEPTH: usize = 12;

/// Source text plus the offset to add to node positions. The offset is
/// non-zero when a macro's arguments are re-parsed as expressions.
struct Src<'a> {
    text: &'a str,
    row_off: u32,
    col_off: i64,
}

impl<'a> Src<'a> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.text.as_bytes()).unwrap_or_default()
    }

    /// (1-based line, 0-based column) of a node's start in the real file.
    fn pos(&self, node: Node) -> (u32, u32) {
        let p = node.start_position();
        let col = if p.row == 0 {
            (p.column as i64 + self.col_off).max(0) as u32
        } else {
            p.column as u32
        };
        (p.row as u32 + self.row_off + 1, col)
    }

    fn end_line(&self, node: Node) -> u32 {
        node.end_position().row as u32 + self.row_off + 1
    }
}

/// The `impl` or `trait` block being walked.
#[derive(Clone)]
struct Owner {
    /// Display name used in qualified names (`Foo<T>`, `Trait`).
    name: String,
    /// The type methods are defined on.
    ty: TypeExpr,
    /// The trait, for `impl Trait for Type`.
    implements: Option<TypeExpr>,
    is_trait_impl: bool,
    /// Generic arguments of the `impl` target as written.
    type_args: Vec<TypeExpr>,
}

struct Walker {
    out: ParseResult,
    parser: tree_sitter::Parser,
    module: Vec<String>,
    /// Symbol indexes of the enclosing functions, innermost last.
    fn_stack: Vec<usize>,
    owner: Option<Owner>,
    /// Local variable bindings, innermost scope last.
    scopes: Vec<HashMap<String, TypeExpr>>,
    /// Names bound by `use` inside function bodies, innermost block last.
    uses: Vec<HashMap<String, Vec<String>>>,
    /// Generic parameters in scope with their bounds, innermost list last.
    generics: Vec<Vec<(String, Vec<TypeExpr>)>>,
    in_test: bool,
    macro_depth: usize,
}

impl Walker {
    // ------------------------------------------------------------------
    // Items
    // ------------------------------------------------------------------

    /// Walk the children of a container (file, module body, impl body,
    /// block) in order. Declarations become symbols; everything else is
    /// walked as a statement so calls inside it are found.
    fn items(&mut self, node: Node, src: &Src) -> TypeExpr {
        let mut pending_attrs: Vec<String> = Vec::new();
        let mut last = TypeExpr::Unknown;
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if !child.is_named() {
                continue;
            }
            if child.kind() == "attribute_item" {
                pending_attrs.push(src.text(child).trim().to_string());
                continue;
            }
            if matches!(child.kind(), "line_comment" | "block_comment") {
                continue;
            }
            let attrs = std::mem::take(&mut pending_attrs);
            last = self.item(child, src, &attrs);
        }
        last
    }

    fn item(&mut self, node: Node, src: &Src, attrs: &[String]) -> TypeExpr {
        match node.kind() {
            "function_item" | "function_signature_item" => {
                if self.macro_depth == 0 {
                    self.function(node, src, attrs);
                }
            }
            "impl_item" => self.impl_block(node, src),
            "trait_item" => self.trait_def(node, src),
            "struct_item" | "union_item" => self.struct_def(node, src),
            "enum_item" => self.enum_def(node, src),
            "mod_item" => self.module_def(node, src, attrs),
            "use_declaration" => self.use_declaration(node, src),
            "extern_crate_declaration" => self.extern_crate(node, src),
            "const_item" | "static_item" => self.constant(node, src),
            "type_item" => self.type_alias(node, src),
            "macro_definition" => self.macro_definition(node, src, attrs),
            "macro_invocation" if self.fn_stack.is_empty() && self.macro_depth == 0 => {
                self.macro_among_members(node, src);
                self.item_macro_call(node, src);
                return self.expr(node, src);
            }
            "associated_type" | "inner_attribute_item" | "empty_statement" => {}
            "foreign_mod_item" => {
                if let Some(body) = node.child_by_field_name("body") {
                    self.items(body, src);
                }
            }
            "let_declaration" => self.let_declaration(node, src),
            "expression_statement" => {
                let mut cursor = node.walk();
                let mut ty = TypeExpr::Unknown;
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "macro_invocation"
                        && self.fn_stack.is_empty()
                        && self.macro_depth == 0
                    {
                        self.item_macro_call(child, src);
                    }
                    ty = self.expr(child, src);
                }
                // `expr;` has unit type; only a trailing expression without
                // a semicolon gives the block its value.
                let has_semicolon = node
                    .child(node.child_count().saturating_sub(1))
                    .is_some_and(|last| last.kind() == ";");
                return if has_semicolon { TypeExpr::Unknown } else { ty };
            }
            _ => return self.expr(node, src),
        }
        TypeExpr::Unknown
    }

    /// Record `macro_rules!` rules that expand to `fn $name`, with the
    /// position of `$name` among the macro's comma-separated arguments; and
    /// the value the macro gives, when every rule expands to one expression
    /// of the same description.
    fn macro_definition(&mut self, node: Node, src: &Src, attrs: &[String]) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        let mut values: Vec<Option<TypeExpr>> = Vec::new();
        let mut cursor = node.walk();
        for rule in node.named_children(&mut cursor) {
            if rule.kind() != "macro_rule" {
                continue;
            }
            let (Some(left), Some(right)) = (
                rule.child_by_field_name("left"),
                rule.child_by_field_name("right"),
            ) else {
                continue;
            };
            values.push(self.macro_rule_value(right, src));
            let body: String = src
                .text(right)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let mut index = 0;
            let mut lc = left.walk();
            for part in left.children(&mut lc) {
                if part.kind() == "," {
                    index += 1;
                    continue;
                }
                if part.kind() != "token_binding_pattern" {
                    continue;
                }
                let is_ident = part
                    .child_by_field_name("type")
                    .is_some_and(|t| src.text(t) == "ident");
                let Some(var) = part.child_by_field_name("name") else {
                    continue;
                };
                if is_ident && body.contains(&format!("fn {}", src.text(var))) {
                    self.out.macro_fns.push(ParsedMacroFn {
                        name: name.clone(),
                        arg_index: index,
                        is_test: body.contains("#[test]"),
                    });
                    break;
                }
            }
        }
        if let Some(Some(first)) = values.first() {
            if values.iter().all(|v| v.as_ref() == Some(first)) {
                self.out.macro_values.push(ParsedMacroValue {
                    name,
                    module: self.module.clone(),
                    exported: attrs.iter().any(|a| a.contains("macro_export")),
                    value: first.clone(),
                });
            }
        }
    }

    /// The description of the value one `macro_rules!` rule expands to:
    /// its transcriber read as a block whose last expression is the value.
    /// `$crate` is read as `crate`, the macro's own crate, since the value
    /// is evaluated where the macro is defined. A value that rests on what
    /// the caller passes (`$x`), or a rule that expands to items, gives none.
    fn macro_rule_value(&mut self, transcriber: Node, src: &Src) -> Option<TypeExpr> {
        let text = src.text(transcriber);
        if text.len() < 2 || self.macro_depth > 0 {
            return None;
        }
        let inner = &text[1..text.len() - 1];
        let mut body = String::with_capacity(inner.len() + 16);
        let mut rest = inner;
        while let Some(at) = rest.find('$') {
            body.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            if let Some(tail) = after.strip_prefix("crate") {
                body.push_str("crate");
                rest = tail;
                continue;
            }
            let ident_len = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            if ident_len == 0 {
                // `$( … )*`: a repetition; what it expands to varies.
                return None;
            }
            body.push_str(MACRO_FRAGMENT);
            body.push_str(&after[..ident_len]);
            rest = &after[ident_len..];
        }
        body.push_str(rest);
        let wrapped = format!("fn __m() {{ {body} }}");
        let tree = self.parser.parse(&wrapped, None)?;
        let root = tree.root_node();
        if root.has_error() || crate::parse::ensure_walkable(root, "macro rule").is_err() {
            return None;
        }
        let block = root.named_child(0)?.child_by_field_name("body")?;
        let mut cursor = block.walk();
        let statements_only = block.named_children(&mut cursor).all(|child| {
            !child.kind().ends_with("_item")
                && !matches!(
                    child.kind(),
                    "macro_definition" | "attribute_item" | "use_declaration"
                )
        });
        if !statements_only {
            return None;
        }
        let inner_src = Src {
            text: &wrapped,
            row_off: 0,
            col_off: 0,
        };
        let before = (
            self.out.calls.len(),
            self.out.symbols.len(),
            self.out.imports.len(),
            self.out.macro_calls.len(),
        );
        self.macro_depth += 1;
        let value = self.block(block, &inner_src);
        self.macro_depth -= 1;
        self.out.calls.truncate(before.0);
        self.out.symbols.truncate(before.1);
        self.out.imports.truncate(before.2);
        self.out.macro_calls.truncate(before.3);
        let written = serde_json::to_string(&value).ok()?;
        (value != TypeExpr::Unknown && !written.contains(MACRO_FRAGMENT)).then_some(value)
    }

    /// Record an item-level macro invocation and which of its arguments are
    /// bare identifiers, so a function it generates can be recognised.
    /// A macro invoked among the items of an `impl` or trait body may
    /// define methods there: record that the type has members the index
    /// cannot see.
    fn macro_among_members(&mut self, node: Node, src: &Src) {
        let Some(owner) = &self.owner else {
            return;
        };
        let name = node
            .child_by_field_name("macro")
            .map(|m| src.text(m).to_string())
            .unwrap_or_default();
        self.out.fields.push(ParsedField {
            module: self.module.clone(),
            owner: vec![owner.name.clone()],
            owner_index: None,
            name,
            ty: owner.ty.clone(),
            kind: FieldKind::MacroMembers,
        });
    }

    fn item_macro_call(&mut self, node: Node, src: &Src) {
        let Some(macro_node) = node.child_by_field_name("macro") else {
            return;
        };
        let name_node = macro_node.child_by_field_name("name").unwrap_or(macro_node);
        let mut cursor = node.walk();
        let Some(token_tree) = node
            .children(&mut cursor)
            .find(|c| c.kind() == "token_tree")
        else {
            return;
        };
        let mut ident_args: Vec<Option<String>> = Vec::new();
        let mut current: Vec<Node> = Vec::new();
        let mut tc = token_tree.walk();
        let flush = |current: &mut Vec<Node>, out: &mut Vec<Option<String>>| {
            let ident = match current.as_slice() {
                [only] if only.kind() == "identifier" => Some(src.text(*only).to_string()),
                // A keyed argument: `name: some_ident`.
                [key, colon, value]
                    if key.kind() == "identifier"
                        && colon.kind() == ":"
                        && value.kind() == "identifier" =>
                {
                    Some(src.text(*value).to_string())
                }
                _ => None,
            };
            out.push(ident);
            current.clear();
        };
        for token in token_tree.children(&mut tc) {
            match token.kind() {
                "(" | ")" | "[" | "]" | "{" | "}" => {}
                "," => flush(&mut current, &mut ident_args),
                _ => current.push(token),
            }
            if ident_args.len() >= 6 {
                break;
            }
        }
        if !current.is_empty() && ident_args.len() < 6 {
            flush(&mut current, &mut ident_args);
        }
        if ident_args.iter().all(Option::is_none) {
            return;
        }
        let (line_start, _) = src.pos(node);
        self.out.macro_calls.push(ParsedMacroCall {
            name: src.text(name_node).to_string(),
            module: self.module.clone(),
            line_start,
            line_end: src.end_line(node),
            ident_args,
        });
    }

    fn qualified(&self, name: &str) -> (String, Option<String>) {
        if let Some(&parent) = self.fn_stack.last() {
            let parent_name = self.out.symbols[parent].name.clone();
            return (format!("{}::{}", parent_name, name), Some(parent_name));
        }
        if let Some(owner) = &self.owner {
            return (
                format!("{}::{}", owner.name, name),
                Some(owner.name.clone()),
            );
        }
        if self.module.is_empty() {
            (name.to_string(), None)
        } else {
            let module = self.module.join("::");
            (format!("{}::{}", module, name), Some(module))
        }
    }

    fn base_facts(&self) -> SymbolFacts {
        SymbolFacts {
            module: self.module.clone(),
            ..SymbolFacts::default()
        }
    }

    fn generics_in_scope(&self) -> Vec<(String, Vec<TypeExpr>)> {
        let mut merged: Vec<(String, Vec<TypeExpr>)> = Vec::new();
        for list in &self.generics {
            for (name, bounds) in list {
                if let Some(existing) = merged.iter_mut().find(|(n, _)| n == name) {
                    existing.1 = bounds.clone();
                } else {
                    merged.push((name.clone(), bounds.clone()));
                }
            }
        }
        merged
    }

    #[allow(clippy::too_many_arguments)]
    fn push_symbol(
        &mut self,
        node: Node,
        src: &Src,
        name: &str,
        kind: SymbolKind,
        signature: String,
        decorators: Vec<String>,
        facts: SymbolFacts,
    ) -> usize {
        let (qualified_name, parent_name) = self.qualified(name);
        let (line_start, _) = src.pos(node);
        self.out.symbols.push(ParsedSymbol {
            name: name.to_string(),
            qualified_name,
            kind,
            line_start,
            line_end: src.end_line(node),
            is_exported: has_visibility(node, src),
            signature,
            decorators,
            parent_name,
            parent_index: self.fn_stack.last().copied(),
            facts,
        });
        self.out.symbols.len() - 1
    }

    fn function(&mut self, node: Node, src: &Src, attrs: &[String]) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        let is_test = self.in_test || is_test_attribute(attrs);

        let mut own_generics = Vec::new();
        if let Some(params) = node.child_by_field_name("type_parameters") {
            collect_type_params(params, src, &mut own_generics);
        }
        collect_where_bounds(node, src, &mut own_generics);
        self.generics.push(own_generics);

        // A function written inside another function's body is a plain
        // nested function, even when the outer one is a method.
        let owner = if self.fn_stack.is_empty() {
            self.owner.clone()
        } else {
            None
        };

        let mut facts = self.base_facts();
        facts.type_params = self.generics_in_scope();
        facts.declared_type = node
            .child_by_field_name("return_type")
            .map(|t| type_expr(t, src));
        if let Some(owner) = &owner {
            facts.owner = Some(owner.ty.clone());
            facts.implements = owner.implements.clone();
            facts.type_args = owner.type_args.clone();
        }

        // Parameters: receiver flag, declared types and local bindings.
        let mut scope: HashMap<String, TypeExpr> = HashMap::new();
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut cursor = params.walk();
            for param in params.named_children(&mut cursor) {
                match param.kind() {
                    "self_parameter" => {
                        facts.has_receiver = true;
                        let this = TypeExpr::named("Self");
                        let by_reference = src.text(param).trim_start().starts_with('&');
                        scope.insert(
                            "self".to_string(),
                            if by_reference {
                                reference_to(this)
                            } else {
                                this
                            },
                        );
                    }
                    "parameter" => {
                        let ty = param
                            .child_by_field_name("type")
                            .map(|t| type_expr(t, src))
                            .unwrap_or(TypeExpr::Unknown);
                        if let Some(pattern) = param.child_by_field_name("pattern") {
                            if src.text(pattern) == "self" {
                                // `self: Box<Self>` and friends.
                                facts.has_receiver = true;
                                scope.insert("self".to_string(), ty);
                                continue;
                            }
                            bind_pattern(pattern, src, &ty, &mut scope);
                        }
                        facts.params.push(ty);
                    }
                    _ => {}
                }
            }
        }

        let kind = if owner.is_some() {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        };
        let mut decorators = Vec::new();
        if is_test {
            decorators.push("test".to_string());
        }
        if is_test_fn_attribute(attrs) {
            decorators.push("test_fn".to_string());
        }
        if owner.as_ref().is_some_and(|o| o.is_trait_impl) {
            decorators.push("trait_impl".to_string());
        }
        let signature = first_line(src.text(node));
        let index = self.push_symbol(node, src, &name, kind, signature, decorators, facts);

        if let Some(body) = node.child_by_field_name("body") {
            // A nested function does not see the outer function's locals.
            let saved_scopes = std::mem::take(&mut self.scopes);
            let saved_uses = std::mem::take(&mut self.uses);
            let saved_test = self.in_test;
            self.in_test = is_test;
            self.fn_stack.push(index);
            self.scopes.push(scope);
            self.block(body, src);
            self.scopes = saved_scopes;
            self.uses = saved_uses;
            self.fn_stack.pop();
            self.in_test = saved_test;
        }
        self.generics.pop();
    }

    fn impl_block(&mut self, node: Node, src: &Src) {
        let Some(type_node) = node.child_by_field_name("type") else {
            if let Some(body) = node.child_by_field_name("body") {
                self.items(body, src);
            }
            return;
        };
        let mut impl_generics = Vec::new();
        if let Some(params) = node.child_by_field_name("type_parameters") {
            collect_type_params(params, src, &mut impl_generics);
        }
        collect_where_bounds(node, src, &mut impl_generics);

        let ty = type_expr(type_node, src);
        let implements = node.child_by_field_name("trait").map(|t| type_expr(t, src));
        let type_args = match &ty {
            TypeExpr::Named { args, .. } => args.clone(),
            _ => Vec::new(),
        };

        let mut assoc_types = Vec::new();
        if let Some(body) = node.child_by_field_name("body") {
            let mut cursor = body.walk();
            for child in body.named_children(&mut cursor) {
                if child.kind() == "type_item" {
                    if let (Some(n), Some(t)) = (
                        child.child_by_field_name("name"),
                        child.child_by_field_name("type"),
                    ) {
                        assoc_types.push((src.text(n).to_string(), type_expr(t, src)));
                    }
                }
            }
        }
        if let Some(parent) = &implements {
            self.out.heritage.push(ParsedHeritage {
                module: self.module.clone(),
                child: ty.clone(),
                child_index: None,
                parent: parent.clone(),
                kind: HeritageKind::Implements,
                type_params: impl_generics.clone(),
                assoc_types,
            });
        }

        let saved_owner = self.owner.replace(Owner {
            name: src.text(type_node).to_string(),
            ty,
            implements: implements.clone(),
            is_trait_impl: implements.is_some(),
            type_args,
        });
        let saved_fns = std::mem::take(&mut self.fn_stack);
        let saved_scopes = std::mem::take(&mut self.scopes);
        self.generics.push(impl_generics);
        if let Some(body) = node.child_by_field_name("body") {
            self.impl_items(body, src);
        }
        self.generics.pop();
        self.fn_stack = saved_fns;
        self.scopes = saved_scopes;
        self.owner = saved_owner;
    }

    /// Items of an `impl` or `trait` body. Associated type aliases are facts
    /// of the block, not symbols.
    fn impl_items(&mut self, body: Node, src: &Src) {
        let mut pending_attrs: Vec<String> = Vec::new();
        let mut cursor = body.walk();
        for child in body.named_children(&mut cursor) {
            match child.kind() {
                "attribute_item" => pending_attrs.push(src.text(child).trim().to_string()),
                "type_item" | "associated_type" | "line_comment" | "block_comment" => {}
                _ => {
                    let attrs = std::mem::take(&mut pending_attrs);
                    self.item(child, src, &attrs);
                }
            }
        }
    }

    fn trait_def(&mut self, node: Node, src: &Src) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        let mut trait_generics = Vec::new();
        if let Some(params) = node.child_by_field_name("type_parameters") {
            collect_type_params(params, src, &mut trait_generics);
        }
        collect_where_bounds(node, src, &mut trait_generics);

        let mut facts = self.base_facts();
        facts.type_args = trait_generics
            .iter()
            .map(|(n, _)| TypeExpr::named(n))
            .collect();
        self.push_symbol(
            node,
            src,
            &name,
            SymbolKind::Trait,
            format!("trait {}", name),
            Vec::new(),
            facts,
        );

        if let Some(bounds) = node.child_by_field_name("bounds") {
            for parent in bound_types(bounds, src) {
                self.out.heritage.push(ParsedHeritage {
                    module: self.module.clone(),
                    child: TypeExpr::named(&name),
                    child_index: None,
                    parent,
                    kind: HeritageKind::Extends,
                    type_params: trait_generics.clone(),
                    assoc_types: Vec::new(),
                });
            }
        }

        if let Some(body) = node.child_by_field_name("body") {
            let mut cursor = body.walk();
            for child in body.named_children(&mut cursor) {
                if child.kind() != "associated_type" {
                    continue;
                }
                let Some(assoc_name) = child.child_by_field_name("name") else {
                    continue;
                };
                let bounds = child
                    .child_by_field_name("bounds")
                    .map(|b| bound_types(b, src))
                    .unwrap_or_default();
                self.out.fields.push(ParsedField {
                    module: self.module.clone(),
                    owner: vec![name.clone()],
                    owner_index: None,
                    name: src.text(assoc_name).to_string(),
                    ty: TypeExpr::Bound(bounds),
                    kind: FieldKind::AssocType,
                });
            }
        }

        let (qualified, _) = self.qualified(&name);
        let saved_owner = self.owner.replace(Owner {
            name: qualified,
            ty: TypeExpr::named(&name),
            implements: None,
            is_trait_impl: false,
            type_args: Vec::new(),
        });
        let saved_fns = std::mem::take(&mut self.fn_stack);
        let saved_scopes = std::mem::take(&mut self.scopes);
        self.generics.push(trait_generics);
        if let Some(body) = node.child_by_field_name("body") {
            self.impl_items(body, src);
        }
        self.generics.pop();
        self.fn_stack = saved_fns;
        self.scopes = saved_scopes;
        self.owner = saved_owner;
    }

    fn struct_def(&mut self, node: Node, src: &Src) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        let mut generics = Vec::new();
        if let Some(params) = node.child_by_field_name("type_parameters") {
            collect_type_params(params, src, &mut generics);
        }
        let mut facts = self.base_facts();
        facts.type_args = generics.iter().map(|(n, _)| TypeExpr::named(n)).collect();
        facts.type_params = generics;
        self.push_symbol(
            node,
            src,
            &name,
            SymbolKind::Class,
            format!("struct {}", name),
            Vec::new(),
            facts,
        );
        if let Some(body) = node.child_by_field_name("body") {
            self.field_list(body, src, vec![name]);
        }
    }

    fn field_list(&mut self, body: Node, src: &Src, owner: Vec<String>) {
        match body.kind() {
            "field_declaration_list" => {
                let mut cursor = body.walk();
                for field in body.named_children(&mut cursor) {
                    if field.kind() != "field_declaration" {
                        continue;
                    }
                    if let (Some(n), Some(t)) = (
                        field.child_by_field_name("name"),
                        field.child_by_field_name("type"),
                    ) {
                        self.out.fields.push(ParsedField {
                            module: self.module.clone(),
                            owner: owner.clone(),
                            owner_index: None,
                            name: src.text(n).to_string(),
                            ty: type_expr(t, src),
                            kind: FieldKind::Field,
                        });
                    }
                }
            }
            "ordered_field_declaration_list" => {
                let mut cursor = body.walk();
                let mut index = 0;
                for (i, child) in body.children(&mut cursor).enumerate() {
                    if body.field_name_for_child(i as u32) == Some("type") {
                        self.out.fields.push(ParsedField {
                            module: self.module.clone(),
                            owner: owner.clone(),
                            owner_index: None,
                            name: index.to_string(),
                            ty: type_expr(child, src),
                            kind: FieldKind::Field,
                        });
                        index += 1;
                    }
                }
            }
            _ => {}
        }
    }

    fn enum_def(&mut self, node: Node, src: &Src) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        let mut generics = Vec::new();
        if let Some(params) = node.child_by_field_name("type_parameters") {
            collect_type_params(params, src, &mut generics);
        }
        let mut facts = self.base_facts();
        facts.type_args = generics.iter().map(|(n, _)| TypeExpr::named(n)).collect();
        facts.type_params = generics;
        self.push_symbol(
            node,
            src,
            &name,
            SymbolKind::Enum,
            format!("enum {}", name),
            Vec::new(),
            facts,
        );
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        let mut cursor = body.walk();
        for variant in body.named_children(&mut cursor) {
            if variant.kind() != "enum_variant" {
                continue;
            }
            let Some(variant_name) = variant.child_by_field_name("name") else {
                continue;
            };
            let variant_name = src.text(variant_name).to_string();
            self.out.fields.push(ParsedField {
                module: self.module.clone(),
                owner: vec![name.clone()],
                owner_index: None,
                name: variant_name.clone(),
                ty: TypeExpr::named(&name),
                kind: FieldKind::Variant,
            });
            if let Some(payload) = variant.child_by_field_name("body") {
                self.field_list(payload, src, vec![name.clone(), variant_name]);
            }
        }
    }

    fn module_def(&mut self, node: Node, src: &Src, attrs: &[String]) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        let Some(body) = node.child_by_field_name("body") else {
            // `mod name;` — the module lives in another file.
            let target = attrs
                .iter()
                .find_map(|a| path_attribute(a))
                .map(|p| vec!["#path".to_string(), p])
                .unwrap_or_default();
            self.out.bindings.push(ParsedBinding {
                module: self.module.clone(),
                name,
                target,
                kind: BindingKind::Child,
                is_public: has_visibility(node, src),
            });
            return;
        };
        self.out.bindings.push(ParsedBinding {
            module: self.module.clone(),
            name: name.clone(),
            target: vec!["#inline".to_string()],
            kind: BindingKind::Child,
            is_public: has_visibility(node, src),
        });
        let saved_test = self.in_test;
        self.in_test = self.in_test || is_cfg_test_attribute(attrs);
        let saved_owner = self.owner.take();
        let saved_fns = std::mem::take(&mut self.fn_stack);
        let saved_scopes = std::mem::take(&mut self.scopes);
        let saved_generics = std::mem::take(&mut self.generics);
        self.module.push(name);
        self.items(body, src);
        self.module.pop();
        self.generics = saved_generics;
        self.scopes = saved_scopes;
        self.fn_stack = saved_fns;
        self.owner = saved_owner;
        self.in_test = saved_test;
    }

    fn constant(&mut self, node: Node, src: &Src) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = src.text(name_node).to_string();
        if self.fn_stack.is_empty() && self.macro_depth == 0 {
            let mut facts = self.base_facts();
            facts.declared_type = node.child_by_field_name("type").map(|t| type_expr(t, src));
            if let Some(owner) = &self.owner {
                facts.owner = Some(owner.ty.clone());
            }
            let signature = first_line(src.text(node));
            self.push_symbol(
                node,
                src,
                &name,
                SymbolKind::Constant,
                signature,
                Vec::new(),
                facts,
            );
        } else if let Some(ty) = node.child_by_field_name("type") {
            // A constant inside a function body is a local binding.
            let ty = type_expr(ty, src);
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(name, ty);
            }
        }
        if let Some(value) = node.child_by_field_name("value") {
            self.expr(value, src);
        }
    }

    fn type_alias(&mut self, node: Node, src: &Src) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        if !self.fn_stack.is_empty() || self.macro_depth > 0 {
            return;
        }
        let name = src.text(name_node).to_string();
        let mut generics = Vec::new();
        if let Some(params) = node.child_by_field_name("type_parameters") {
            collect_type_params(params, src, &mut generics);
        }
        let mut facts = self.base_facts();
        facts.declared_type = node.child_by_field_name("type").map(|t| type_expr(t, src));
        facts.type_args = generics.iter().map(|(n, _)| TypeExpr::named(n)).collect();
        self.push_symbol(
            node,
            src,
            &name,
            SymbolKind::TypeAlias,
            format!("type {}", name),
            Vec::new(),
            facts,
        );
    }

    // ------------------------------------------------------------------
    // Imports
    // ------------------------------------------------------------------

    fn use_declaration(&mut self, node: Node, src: &Src) {
        let Some(argument) = node.child_by_field_name("argument") else {
            return;
        };
        let is_public = has_visibility(node, src);
        let mut leaves = Vec::new();
        use_tree(argument, src, Vec::new(), &mut leaves);
        if !self.fn_stack.is_empty() {
            // A `use` inside a function body is visible in that block only.
            if self.uses.is_empty() {
                self.uses.push(HashMap::new());
            }
            for (name, target, kind, _) in leaves {
                if kind == BindingKind::Item && !target.is_empty() {
                    let target = self.expand(target);
                    if let Some(scope) = self.uses.last_mut() {
                        scope.insert(name, target);
                    }
                }
            }
            return;
        }
        for (name, target, kind, line) in leaves {
            if target.is_empty() {
                continue;
            }
            let first = target[0].as_str();
            let is_external = !matches!(first, "crate" | "super" | "self");
            let original = target.last().cloned().unwrap_or_default();
            self.out.imports.push(ParsedImport {
                imported_name: if kind == BindingKind::Glob {
                    "*".to_string()
                } else {
                    name.clone()
                },
                module_path: target.join("::"),
                line,
                is_external,
                original_name: (kind == BindingKind::Item && original != name).then_some(original),
                kind: crate::parse::types::ImportKind::Named,
            });
            self.out.bindings.push(ParsedBinding {
                module: self.module.clone(),
                name,
                target,
                kind,
                is_public,
            });
        }
    }

    fn extern_crate(&mut self, node: Node, src: &Src) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let crate_name = src.text(name_node).to_string();
        let local = node
            .child_by_field_name("alias")
            .map(|a| src.text(a).to_string())
            .unwrap_or_else(|| crate_name.clone());
        self.out.bindings.push(ParsedBinding {
            module: self.module.clone(),
            name: local,
            target: vec![crate_name],
            kind: BindingKind::Module,
            is_public: has_visibility(node, src),
        });
    }

    // ------------------------------------------------------------------
    // Statements and expressions
    // ------------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn bind(&mut self, pattern: Node, src: &Src, ty: &TypeExpr) {
        let ty = if ty.depth() > MAX_TYPE_DEPTH {
            TypeExpr::Unknown
        } else {
            ty.clone()
        };
        if self.scopes.is_empty() {
            self.scopes.push(HashMap::new());
        }
        if let Some(scope) = self.scopes.last_mut() {
            bind_pattern(pattern, src, &ty, scope);
        }
    }

    fn let_declaration(&mut self, node: Node, src: &Src) {
        let value_ty = node
            .child_by_field_name("value")
            .map(|v| self.expr(v, src))
            .unwrap_or(TypeExpr::Unknown);
        let ty = node
            .child_by_field_name("type")
            .map(|t| self.ty(t, src))
            .unwrap_or(value_ty);
        if let Some(alternative) = node.child_by_field_name("alternative") {
            self.expr(alternative, src);
        }
        if let Some(pattern) = node.child_by_field_name("pattern") {
            self.bind(pattern, src, &ty);
        }
    }

    fn block(&mut self, node: Node, src: &Src) -> TypeExpr {
        self.scopes.push(HashMap::new());
        self.uses.push(HashMap::new());
        let ty = self.items(node, src);
        self.uses.pop();
        self.scopes.pop();
        ty
    }

    /// Replace a first segment bound by a function-local `use` with the
    /// path it stands for.
    fn expand(&self, path: Vec<String>) -> Vec<String> {
        let Some(first) = path.first() else {
            return path;
        };
        match self.uses.iter().rev().find_map(|scope| scope.get(first)) {
            Some(target) => target.iter().chain(path.iter().skip(1)).cloned().collect(),
            None => path,
        }
    }

    /// `type_expr` with function-local `use` names expanded.
    fn ty(&self, node: Node, src: &Src) -> TypeExpr {
        let mut ty = type_expr(node, src);
        if self.uses.iter().any(|scope| !scope.is_empty()) {
            self.expand_type(&mut ty);
        }
        ty
    }

    fn expand_type(&self, ty: &mut TypeExpr) {
        match ty {
            TypeExpr::Named { path, args } => {
                *path = self.expand(std::mem::take(path));
                for arg in args {
                    self.expand_type(arg);
                }
            }
            TypeExpr::Tuple(items) | TypeExpr::Bound(items) | TypeExpr::Union(items) => {
                for item in items {
                    self.expand_type(item);
                }
            }
            _ => {}
        }
    }

    /// Conditions of `if`/`while`: `let` patterns bind into the current
    /// scope so the body sees them.
    fn condition(&mut self, node: Node, src: &Src) {
        match node.kind() {
            "let_condition" => {
                let ty = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v, src))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    self.bind(pattern, src, &ty);
                }
            }
            "let_chain" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    self.condition(child, src);
                }
            }
            _ => {
                self.expr(node, src);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_call(
        &mut self,
        src: &Src,
        name_node: Node,
        callee_name: String,
        form: CallForm,
        qualifier: Option<String>,
        receiver: Option<String>,
        receiver_type: Option<TypeExpr>,
        arg_count: Option<u32>,
    ) {
        let (line, col) = src.pos(name_node);
        let caller_index = self.fn_stack.last().copied();
        let caller_name = caller_index
            .map(|i| self.out.symbols[i].name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        self.out.calls.push(ParsedCall {
            caller_name,
            callee_name,
            line,
            col: Some(col),
            form,
            qualifier,
            receiver: receiver.map(|r| truncate(&r, 120)),
            receiver_type: receiver_type.filter(|t| t.depth() <= MAX_TYPE_DEPTH),
            caller_index,
            module: self.module.clone(),
            arg_count,
        });
    }

    fn arguments(&mut self, args: Option<Node>, src: &Src, closure_hint: Option<&TypeExpr>) -> u32 {
        let Some(args) = args else { return 0 };
        let mut count = 0;
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if matches!(arg.kind(), "line_comment" | "block_comment") {
                continue;
            }
            count += 1;
            if arg.kind() == "closure_expression" {
                self.closure(arg, src, closure_hint);
            } else {
                self.value_reference(arg, src);
                self.expr(arg, src);
            }
        }
        count
    }

    /// A function named as an argument instead of called, as in
    /// `.map(identity)` or `spawn(Self::worker)`: recorded so that a
    /// function passed along is known to be used. A name bound in the
    /// function (a parameter, a `let`) is a value of its own, and a
    /// capitalised name is a type, a variant or a constant by Rust's naming
    /// rules.
    fn value_reference(&mut self, arg: Node, src: &Src) {
        let (name_node, path) = match arg.kind() {
            "identifier" => {
                if self.lookup(src.text(arg)).is_some() {
                    return;
                }
                (arg, self.expand(vec![src.text(arg).to_string()]))
            }
            "scoped_identifier" => {
                let Some(name) = arg.child_by_field_name("name") else {
                    return;
                };
                let mut path = arg
                    .child_by_field_name("path")
                    .map(|p| self.expand(path_segments(p, src)))
                    .unwrap_or_default();
                path.push(src.text(name).to_string());
                (name, path)
            }
            _ => return,
        };
        let Some((target, qualifier)) = path.split_last() else {
            return;
        };
        if !target.starts_with(|c: char| c.is_lowercase() || c == '_') {
            return;
        }
        self.emit_call(
            src,
            name_node,
            target.clone(),
            CallForm::Value,
            (!qualifier.is_empty()).then(|| qualifier.join("::")),
            None,
            None,
            None,
        );
    }

    fn closure(&mut self, node: Node, src: &Src, hint: Option<&TypeExpr>) -> TypeExpr {
        let mut scope = HashMap::new();
        if let Some(params) = node.child_by_field_name("parameters") {
            let mut cursor = params.walk();
            let named: Vec<Node> = params.named_children(&mut cursor).collect();
            let last = named.len().saturating_sub(1);
            for (i, param) in named.into_iter().enumerate() {
                if param.kind() == "parameter" {
                    let ty = param
                        .child_by_field_name("type")
                        .map(|t| type_expr(t, src))
                        .unwrap_or(TypeExpr::Unknown);
                    if let Some(pattern) = param.child_by_field_name("pattern") {
                        bind_pattern(pattern, src, &ty, &mut scope);
                    }
                } else {
                    // The payload goes to the last parameter (`fold` passes
                    // the accumulator first).
                    let ty = match hint {
                        Some(hint) if i == last => hint.clone(),
                        _ => TypeExpr::Unknown,
                    };
                    bind_pattern(param, src, &ty, &mut scope);
                }
            }
        }
        self.scopes.push(scope);
        if let Some(body) = node.child_by_field_name("body") {
            self.expr(body, src);
        }
        self.scopes.pop();
        TypeExpr::Unknown
    }

    fn call(&mut self, node: Node, src: &Src) -> TypeExpr {
        let Some(mut function) = node.child_by_field_name("function") else {
            return TypeExpr::Unknown;
        };
        if function.kind() == "generic_function" {
            if let Some(inner) = function.child_by_field_name("function") {
                function = inner;
            }
        }
        let args = node.child_by_field_name("arguments");
        match function.kind() {
            "field_expression" => {
                let (Some(value), Some(field)) = (
                    function.child_by_field_name("value"),
                    function.child_by_field_name("field"),
                ) else {
                    return TypeExpr::Unknown;
                };
                let receiver_ty = self.expr(value, src);
                let name = src.text(field).to_string();
                let hint = PAYLOAD_CLOSURE_METHODS
                    .contains(&name.as_str())
                    .then(|| TypeExpr::Inner(Box::new(receiver_ty.clone())));
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, src, hint.as_ref());
                // Emit after the arguments are walked but keep source order
                // stable: nested calls in arguments come after their parent.
                self.emit_call(
                    src,
                    field,
                    name.clone(),
                    CallForm::Method,
                    None,
                    Some(src.text(value).to_string()),
                    Some(receiver_ty.clone()),
                    Some(arg_count),
                );
                let emitted = self.out.calls.pop();
                if let Some(call) = emitted {
                    self.out.calls.insert(before, call);
                }
                TypeExpr::Call {
                    form: CallForm::Method,
                    name,
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(receiver_ty)),
                }
            }
            "scoped_identifier" => {
                let Some(name_node) = function.child_by_field_name("name") else {
                    return TypeExpr::Unknown;
                };
                let name = src.text(name_node).to_string();
                let qualifier = function
                    .child_by_field_name("path")
                    .map(|p| self.expand(path_segments(p, src)))
                    .unwrap_or_default();
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, src, None);
                self.emit_call(
                    src,
                    name_node,
                    name.clone(),
                    CallForm::Path,
                    Some(qualifier.join("::")),
                    None,
                    None,
                    Some(arg_count),
                );
                if let Some(call) = self.out.calls.pop() {
                    self.out.calls.insert(before, call);
                }
                TypeExpr::Call {
                    form: CallForm::Path,
                    name,
                    qualifier,
                    receiver: None,
                }
            }
            "identifier" => {
                let name = src.text(function).to_string();
                if self.lookup(&name).is_some() {
                    // A call through a local variable (closure or function
                    // pointer) is not a call to a named definition.
                    self.arguments(args, src, None);
                    return TypeExpr::Unknown;
                }
                // A name bound by a function-local `use` is a path call.
                let full = self.expand(vec![name.clone()]);
                let (form, qualifier, target) = match full.split_last() {
                    Some((last, rest)) if !rest.is_empty() => {
                        (CallForm::Path, rest.to_vec(), last.clone())
                    }
                    _ => (CallForm::Free, Vec::new(), name.clone()),
                };
                let before = self.out.calls.len();
                let arg_count = self.arguments(args, src, None);
                self.emit_call(
                    src,
                    function,
                    target.clone(),
                    form,
                    (form == CallForm::Path).then(|| qualifier.join("::")),
                    None,
                    None,
                    Some(arg_count),
                );
                if let Some(call) = self.out.calls.pop() {
                    self.out.calls.insert(before, call);
                }
                TypeExpr::Call {
                    form,
                    name: target,
                    qualifier,
                    receiver: None,
                }
            }
            _ => {
                self.expr(function, src);
                self.arguments(args, src, None);
                TypeExpr::Unknown
            }
        }
    }

    fn macro_invocation(&mut self, node: Node, src: &Src) -> TypeExpr {
        let Some(macro_node) = node.child_by_field_name("macro") else {
            return TypeExpr::Unknown;
        };
        let (name_node, qualifier) = if macro_node.kind() == "scoped_identifier" {
            let name = macro_node.child_by_field_name("name").unwrap_or(macro_node);
            let path = macro_node
                .child_by_field_name("path")
                .map(|p| path_segments(p, src).join("::"));
            (name, path)
        } else {
            (macro_node, None)
        };
        let name = src.text(name_node).to_string();
        self.emit_call(
            src,
            name_node,
            format!("{}!", name),
            CallForm::Macro,
            qualifier.clone(),
            None,
            None,
            None,
        );

        let mut cursor = node.walk();
        let token_tree = node
            .children(&mut cursor)
            .find(|c| c.kind() == "token_tree");
        let mut first_arg = TypeExpr::Unknown;
        if let Some(token_tree) = token_tree {
            first_arg = self.macro_arguments(token_tree, src);
        }
        match name.as_str() {
            "vec" => TypeExpr::Named {
                path: vec!["Vec".to_string()],
                args: vec![first_arg],
            },
            "format" => TypeExpr::named("String"),
            // Whatever the macro's definition expands to, read by the
            // resolver where the macro is defined.
            _ => TypeExpr::Call {
                form: CallForm::Macro,
                name: name.clone(),
                qualifier: qualifier
                    .map(|q| q.split("::").map(str::to_string).collect())
                    .unwrap_or_default(),
                receiver: None,
            },
        }
    }

    /// Macro arguments are opaque token trees to tree-sitter. Most macros
    /// take expressions, so re-parse the tokens as an argument list (or a
    /// block for `{ … }` macros) and walk the result with the current
    /// scope. Positions are mapped back to the real file.
    fn macro_arguments(&mut self, token_tree: Node, src: &Src) -> TypeExpr {
        if self.macro_depth >= 4 {
            return TypeExpr::Unknown;
        }
        let text = src.text(token_tree);
        if text.len() < 2 {
            return TypeExpr::Unknown;
        }
        let open = text.as_bytes()[0];
        let inner = &text[1..text.len() - 1];
        let (mut prefix, mut wrapped) = if open == b'{' {
            let prefix = "fn __m()";
            (prefix, format!("{prefix}{{{inner}}}"))
        } else {
            let prefix = "fn __m(){__m";
            (prefix, format!("{prefix}({inner});}}"))
        };
        let Some(mut tree) = self.parser.parse(&wrapped, None) else {
            return TypeExpr::Unknown;
        };
        let mut keyed = false;
        if tree.root_node().has_error() {
            // `key: value, …` arguments read as the body of a struct literal.
            let struct_prefix = "fn __m(){__M";
            let as_struct = format!("{struct_prefix}{{{inner}}};}}");
            if let Some(struct_tree) = self.parser.parse(&as_struct, None) {
                if !struct_tree.root_node().has_error() {
                    prefix = struct_prefix;
                    wrapped = as_struct;
                    tree = struct_tree;
                    keyed = true;
                }
            }
        }
        if !keyed && tree.root_node().has_error() {
            // `{ "key": value, … }`, as `json!` takes it, is no Rust
            // expression: read the values one by one where they stand.
            if let Some(object) = json_body(token_tree, src) {
                self.macro_depth += 1;
                self.json_value(&[object], src, 0);
                self.macro_depth -= 1;
                return TypeExpr::Unknown;
            }
            // A `{ … }` body that is no block but a list, as `formatdoc!
            // {"…", x}` takes, is an argument list too.
            let groups = token_groups(token_tree);
            let arms = groups.iter().flatten().any(|t| t.kind() == "=>");
            if open != b'{' || groups.len() > 1 || arms {
                // One argument that is no expression, such as an inline
                // snapshot (`@"…"`), spoils the list as a whole: read each
                // argument on its own, so what is not one stays in its place.
                self.macro_depth += 1;
                for group in groups {
                    self.macro_argument(&group, src);
                }
                self.macro_depth -= 1;
                return TypeExpr::Unknown;
            }
        }
        let start = token_tree.start_position();
        let (row, col) = if start.row == 0 {
            (src.row_off, start.column as i64 + src.col_off)
        } else {
            (src.row_off + start.row as u32, start.column as i64)
        };
        let inner_src = Src {
            text: &wrapped,
            row_off: row,
            col_off: col - prefix.len() as i64,
        };
        let root = tree.root_node();
        if crate::parse::ensure_walkable(root, "macro arguments").is_err() {
            return TypeExpr::Unknown;
        }
        let Some(function) = root.named_child(0) else {
            return TypeExpr::Unknown;
        };
        let Some(body) = function.child_by_field_name("body") else {
            return TypeExpr::Unknown;
        };
        self.macro_depth += 1;
        let mut first = TypeExpr::Unknown;
        if keyed {
            if let Some(fields) = find_kind(body, "struct_expression")
                .and_then(|literal| literal.child_by_field_name("body"))
            {
                self.children(fields, &inner_src);
            }
        } else if open == b'{' {
            self.block(body, &inner_src);
        } else if let Some(call) = find_kind(body, "call_expression") {
            if let Some(args) = call.child_by_field_name("arguments") {
                let mut cursor = args.walk();
                for (i, arg) in args.named_children(&mut cursor).enumerate() {
                    let ty = self.expr(arg, &inner_src);
                    if i == 0 {
                        first = ty;
                    }
                }
            }
        }
        self.macro_depth -= 1;
        first
    }

    /// Walk a JSON value written in a macro: an object and an array are
    /// walked member by member, anything else is a Rust expression.
    fn json_value(&mut self, value: &[Node], src: &Src, depth: usize) {
        let (Some(&first), Some(&last)) = (value.first(), value.last()) else {
            return;
        };
        if depth > MAX_JSON_DEPTH {
            return;
        }
        if let [single] = value {
            if single.kind() == "token_tree" {
                match opener(*single, src) {
                    b'{' => {
                        if let Some(members) = json_members(*single) {
                            for member in members {
                                self.json_value(&member, src, depth + 1);
                            }
                            return;
                        }
                    }
                    b'[' => {
                        for element in token_groups(*single) {
                            self.json_value(&element, src, depth + 1);
                        }
                        return;
                    }
                    _ => {}
                }
            }
        }
        self.reparsed_expression(first, last, src);
    }

    /// One argument of a macro, read on its own. Arms written
    /// `pattern = future => handler`, as `select!` takes them, hold two
    /// expressions each; a handler in braces ends its arm, and the next may
    /// follow without a comma.
    fn macro_argument(&mut self, group: &[Node], src: &Src) {
        let mut rest = group;
        if !rest.iter().any(|t| t.kind() == "=>") {
            self.reparsed_tokens(rest, src);
            return;
        }
        while let Some(arrow) = rest.iter().position(|t| t.kind() == "=>") {
            let head = &rest[..arrow];
            let after = &rest[arrow + 1..];
            if let Some(eq) = head.iter().position(|t| t.kind() == "=") {
                self.reparsed_tokens(&head[eq + 1..], src);
            }
            let handler = match after.first() {
                Some(first)
                    if after.len() > 1
                        && first.kind() == "token_tree"
                        && opener(*first, src) == b'{' =>
                {
                    1
                }
                _ => after.len(),
            };
            self.reparsed_tokens(&after[..handler], src);
            rest = &after[handler..];
        }
    }

    fn reparsed_tokens(&mut self, tokens: &[Node], src: &Src) {
        if let (Some(&first), Some(&last)) = (tokens.first(), tokens.last()) {
            self.reparsed_expression(first, last, src);
        }
    }

    /// Re-parse the tokens from `first` to `last` as one expression and
    /// walk it, with positions mapped back to where it is written.
    fn reparsed_expression(&mut self, first: Node, last: Node, src: &Src) {
        let Some(text) = src.text.get(first.start_byte()..last.end_byte()) else {
            return;
        };
        let prefix = "fn __m(){__m(";
        let wrapped = format!("{prefix}{text});}}");
        let Some(tree) = self.parser.parse(&wrapped, None) else {
            return;
        };
        let start = first.start_position();
        let (row, col) = if start.row == 0 {
            (src.row_off, start.column as i64 + src.col_off)
        } else {
            (src.row_off + start.row as u32, start.column as i64)
        };
        let inner_src = Src {
            text: &wrapped,
            row_off: row,
            col_off: col - prefix.len() as i64,
        };
        let root = tree.root_node();
        if crate::parse::ensure_walkable(root, "macro arguments").is_err() {
            return;
        }
        let Some(args) = root
            .named_child(0)
            .and_then(|function| function.child_by_field_name("body"))
            .and_then(|body| find_kind(body, "call_expression"))
            .and_then(|call| call.child_by_field_name("arguments"))
        else {
            return;
        };
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            self.expr(arg, &inner_src);
        }
    }

    /// Walk an expression: emit the calls inside it and describe its type.
    fn expr(&mut self, node: Node, src: &Src) -> TypeExpr {
        match node.kind() {
            "identifier" => {
                let name = src.text(node);
                match self.lookup(name) {
                    Some(ty) => ty.clone(),
                    None => TypeExpr::Item {
                        path: self.expand(vec![name.to_string()]),
                    },
                }
            }
            "self" => self
                .lookup("self")
                .cloned()
                .unwrap_or_else(|| TypeExpr::named("Self")),
            "scoped_identifier" => TypeExpr::Item {
                path: self.expand(path_segments(node, src)),
            },
            "field_expression" => {
                let base = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v, src))
                    .unwrap_or(TypeExpr::Unknown);
                let name = node
                    .child_by_field_name("field")
                    .map(|f| src.text(f).to_string())
                    .unwrap_or_default();
                TypeExpr::Field {
                    base: Box::new(base),
                    name,
                }
            }
            "call_expression" => self.call(node, src),
            "macro_invocation" => self.macro_invocation(node, src),
            "struct_expression" => {
                let ty = node
                    .child_by_field_name("name")
                    .map(|n| self.ty(n, src))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(body) = node.child_by_field_name("body") {
                    self.children(body, src);
                }
                ty
            }
            "reference_expression" | "parenthesized_expression" => {
                let mut ty = TypeExpr::Unknown;
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() != "mutable_specifier" {
                        ty = self.expr(child, src);
                    }
                }
                if node.kind() == "reference_expression" {
                    reference_to(ty)
                } else {
                    ty
                }
            }
            "unary_expression" => {
                let mut ty = TypeExpr::Unknown;
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    ty = self.expr(child, src);
                }
                let is_deref = node.child(0).is_some_and(|op| op.kind() == "*");
                if is_deref {
                    TypeExpr::Deref(Box::new(ty))
                } else {
                    TypeExpr::Unknown
                }
            }
            "try_expression" => {
                let inner = node
                    .named_child(0)
                    .map(|c| self.expr(c, src))
                    .unwrap_or(TypeExpr::Unknown);
                TypeExpr::Inner(Box::new(inner))
            }
            "await_expression" => node
                .named_child(0)
                .map(|c| self.expr(c, src))
                .unwrap_or(TypeExpr::Unknown),
            "type_cast_expression" => {
                if let Some(value) = node.child_by_field_name("value") {
                    self.expr(value, src);
                }
                node.child_by_field_name("type")
                    .map(|t| self.ty(t, src))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "index_expression" => {
                let mut cursor = node.walk();
                let children: Vec<Node> = node.named_children(&mut cursor).collect();
                let base = children
                    .first()
                    .map(|c| self.expr(*c, src))
                    .unwrap_or(TypeExpr::Unknown);
                let is_range = children
                    .get(1)
                    .is_some_and(|c| c.kind() == "range_expression");
                for child in children.iter().skip(1) {
                    self.expr(*child, src);
                }
                if is_range {
                    base
                } else {
                    TypeExpr::Inner(Box::new(base))
                }
            }
            "if_expression" => {
                self.scopes.push(HashMap::new());
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.condition(condition, src);
                }
                let mut ty = node
                    .child_by_field_name("consequence")
                    .map(|c| self.block(c, src))
                    .unwrap_or(TypeExpr::Unknown);
                self.scopes.pop();
                if let Some(alternative) = node.child_by_field_name("alternative") {
                    let mut cursor = alternative.walk();
                    for child in alternative.named_children(&mut cursor) {
                        let alt = self.expr(child, src);
                        if ty.is_unknown() {
                            ty = alt;
                        }
                    }
                }
                ty
            }
            "match_expression" => {
                let scrutinee = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v, src))
                    .unwrap_or(TypeExpr::Unknown);
                let mut ty = TypeExpr::Unknown;
                if let Some(body) = node.child_by_field_name("body") {
                    let mut cursor = body.walk();
                    for arm in body.named_children(&mut cursor) {
                        if arm.kind() != "match_arm" {
                            continue;
                        }
                        self.scopes.push(HashMap::new());
                        if let Some(pattern) = arm.child_by_field_name("pattern") {
                            let guard = pattern.child_by_field_name("condition");
                            if let Some(first) = pattern.named_child(0) {
                                if guard.map(|g| g.id()) != Some(first.id()) {
                                    self.bind(first, src, &scrutinee);
                                }
                            }
                            if let Some(guard) = guard {
                                self.condition(guard, src);
                            }
                        }
                        if let Some(value) = arm.child_by_field_name("value") {
                            let arm_ty = self.expr(value, src);
                            if ty.is_unknown() {
                                ty = arm_ty;
                            }
                        }
                        self.scopes.pop();
                    }
                }
                ty
            }
            "for_expression" => {
                let iterated = node
                    .child_by_field_name("value")
                    .map(|v| self.expr(v, src))
                    .unwrap_or(TypeExpr::Unknown);
                self.scopes.push(HashMap::new());
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    self.bind(pattern, src, &TypeExpr::Inner(Box::new(iterated)));
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.block(body, src);
                }
                self.scopes.pop();
                TypeExpr::Unknown
            }
            "while_expression" => {
                self.scopes.push(HashMap::new());
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.condition(condition, src);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.block(body, src);
                }
                self.scopes.pop();
                TypeExpr::Unknown
            }
            "block" | "unsafe_block" | "async_block" | "const_block" | "loop_expression" => {
                if node.kind() == "block" {
                    return self.block(node, src);
                }
                let mut ty = TypeExpr::Unknown;
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    ty = self.expr(child, src);
                }
                if node.kind() == "loop_expression" {
                    TypeExpr::Unknown
                } else {
                    ty
                }
            }
            "closure_expression" => self.closure(node, src, None),
            "tuple_expression" => {
                let mut items = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    items.push(self.expr(child, src));
                }
                TypeExpr::Tuple(items)
            }
            "array_expression" => {
                let mut first = TypeExpr::Unknown;
                let mut cursor = node.walk();
                for (i, child) in node.named_children(&mut cursor).enumerate() {
                    let ty = self.expr(child, src);
                    if i == 0 {
                        first = ty;
                    }
                }
                TypeExpr::Named {
                    path: vec!["Vec".to_string()],
                    args: vec![first],
                }
            }
            "string_literal" | "raw_string_literal" => TypeExpr::named("str"),
            "let_declaration" => {
                self.let_declaration(node, src);
                TypeExpr::Unknown
            }
            "let_condition" | "let_chain" => {
                self.condition(node, src);
                TypeExpr::Unknown
            }
            "function_item"
            | "impl_item"
            | "trait_item"
            | "struct_item"
            | "union_item"
            | "enum_item"
            | "mod_item"
            | "use_declaration"
            | "const_item"
            | "static_item"
            | "type_item"
            | "expression_statement"
            | "extern_crate_declaration"
            | "foreign_mod_item" => self.item(node, src, &[]),
            "attribute_item" | "inner_attribute_item" | "line_comment" | "block_comment" => {
                TypeExpr::Unknown
            }
            _ => {
                self.children(node, src);
                TypeExpr::Unknown
            }
        }
    }

    fn children(&mut self, node: Node, src: &Src) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.expr(child, src);
        }
    }
}

// ----------------------------------------------------------------------
// Syntax helpers
// ----------------------------------------------------------------------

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

fn has_visibility(node: Node, src: &Src) -> bool {
    let mut cursor = node.walk();
    let found = node
        .children(&mut cursor)
        .any(|child| child.kind() == "visibility_modifier" && src.text(child).contains("pub"));
    found
}

/// `#[test]`, `#[tokio::test]`, `#[cfg(test)]` and similar.
fn is_test_attribute(attrs: &[String]) -> bool {
    attrs.iter().any(|a| {
        let trimmed = a.trim();
        trimmed == "#[test]"
            || trimmed.starts_with("#[cfg(test)")
            || trimmed.starts_with("#[cfg(test,")
            || trimmed.ends_with("::test]")
            || trimmed.contains("::test(")
    })
}

/// An attribute that makes the test runner invoke the function: `#[test]`,
/// a `…::test` macro (`#[tokio::test]`, `#[crate::test]`), `#[rstest]` or
/// `#[test_case(…)]`. `#[cfg(test)]` only gates compilation.
fn is_test_fn_attribute(attrs: &[String]) -> bool {
    attrs.iter().any(|a| {
        let inner = a.trim().trim_start_matches("#[").trim_start();
        let path = inner
            .split(|c: char| c == '(' || c == ']' || c.is_whitespace())
            .next()
            .unwrap_or("");
        matches!(
            path.rsplit("::").next(),
            Some("test" | "rstest" | "test_case")
        )
    })
}

fn is_cfg_test_attribute(attrs: &[String]) -> bool {
    attrs.iter().any(|a| {
        let t = a.trim();
        t.starts_with("#[cfg(test") || t.contains("cfg(test)")
    })
}

/// The file named by `#[path = "…"]`.
fn path_attribute(attr: &str) -> Option<String> {
    let rest = attr.trim().strip_prefix("#[path")?;
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_string())
}

/// What a macro fragment (`$x`) is read as in a rule's expansion: a name no
/// code uses, so a value that rests on one is recognised and dropped.
const MACRO_FRAGMENT: &str = "__ariadne_fragment_";

/// How deep JSON written in a macro is followed.
const MAX_JSON_DEPTH: usize = 64;

/// The delimiter a token tree opens with: `(`, `[` or `{`.
fn opener(tree: Node, src: &Src) -> u8 {
    src.text(tree).as_bytes().first().copied().unwrap_or(0)
}

/// The tokens between a token tree's delimiters, split at its own commas.
fn token_groups(tree: Node) -> Vec<Vec<Node>> {
    let mut cursor = tree.walk();
    let children: Vec<Node> = tree.children(&mut cursor).collect();
    let mut groups: Vec<Vec<Node>> = vec![Vec::new()];
    if children.len() < 2 {
        return Vec::new();
    }
    for &child in &children[1..children.len() - 1] {
        if child.kind() == "," {
            groups.push(Vec::new());
        } else if let Some(group) = groups.last_mut() {
            group.push(child);
        }
    }
    groups.retain(|group| !group.is_empty());
    groups
}

/// The values of a `{ … }` token tree that reads as a JSON object: every
/// member a single key, a `:`, then the value.
fn json_members(object: Node) -> Option<Vec<Vec<Node>>> {
    let groups = token_groups(object);
    if groups.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(groups.len());
    for group in groups {
        let colon = group.iter().position(|token| token.kind() == ":")?;
        let key_is_one_token = colon == 1
            && matches!(
                group[0].kind(),
                "string_literal" | "raw_string_literal" | "identifier" | "token_tree"
            );
        if !key_is_one_token || colon + 1 == group.len() {
            return None;
        }
        values.push(group[colon + 1..].to_vec());
    }
    Some(values)
}

/// The JSON object a macro is given, as in `json!({ "key": value })` or
/// `json! { "key": value }`.
fn json_body<'t>(token_tree: Node<'t>, src: &Src) -> Option<Node<'t>> {
    let object = if opener(token_tree, src) == b'{' {
        token_tree
    } else {
        match token_groups(token_tree).as_slice() {
            [only]
                if only.len() == 1
                    && only[0].kind() == "token_tree"
                    && opener(only[0], src) == b'{' =>
            {
                only[0]
            }
            _ => return None,
        }
    };
    json_members(object).map(|_| object)
}

fn find_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    if node.kind() == kind {
        return Some(node);
    }
    let mut cursor = node.walk();
    let children: Vec<Node> = node.named_children(&mut cursor).collect();
    children
        .into_iter()
        .find_map(|child| find_kind(child, kind))
}

/// Segments of a path expression or type path: `a::b::C` → `[a, b, C]`.
/// Generic arguments are dropped; `<T as Trait>` contributes `Trait`.
fn path_segments(node: Node, src: &Src) -> Vec<String> {
    let mut out = Vec::new();
    collect_segments(node, src, &mut out);
    out
}

fn collect_segments(node: Node, src: &Src, out: &mut Vec<String>) {
    match node.kind() {
        "scoped_identifier" | "scoped_type_identifier" => {
            if let Some(path) = node.child_by_field_name("path") {
                collect_segments(path, src, out);
            }
            if let Some(name) = node.child_by_field_name("name") {
                out.push(src.text(name).to_string());
            }
        }
        "generic_type" | "generic_type_with_turbofish" => {
            if let Some(inner) = node.child_by_field_name("type") {
                collect_segments(inner, src, out);
            }
        }
        "bracketed_type" => {
            if let Some(inner) = node.named_child(0) {
                collect_segments(inner, src, out);
            }
        }
        "qualified_type" => {
            // `<T as Trait>::name` is a call through the trait.
            let target = node
                .child_by_field_name("alias")
                .or_else(|| node.child_by_field_name("type"));
            if let Some(target) = target {
                collect_segments(target, src, out);
            }
        }
        "reference_type" | "pointer_type" => {
            if let Some(inner) = node.child_by_field_name("type") {
                collect_segments(inner, src, out);
            }
        }
        _ => out.push(src.text(node).to_string()),
    }
}

/// Describe a type node.
fn type_expr(node: Node, src: &Src) -> TypeExpr {
    match node.kind() {
        "type_identifier" | "primitive_type" | "identifier" | "self" | "crate" | "super" => {
            TypeExpr::named(src.text(node))
        }
        "scoped_type_identifier" | "scoped_identifier" => TypeExpr::Named {
            path: path_segments(node, src),
            args: Vec::new(),
        },
        "generic_type" | "generic_type_with_turbofish" => {
            let path = node
                .child_by_field_name("type")
                .map(|t| path_segments(t, src))
                .unwrap_or_default();
            let mut args = Vec::new();
            if let Some(list) = node.child_by_field_name("type_arguments") {
                let mut cursor = list.walk();
                for arg in list.named_children(&mut cursor) {
                    match arg.kind() {
                        "lifetime" | "block" | "line_comment" => {}
                        // `Iterator<Item = T>`: keep the binding as a marker
                        // argument named `#Item`.
                        "type_binding" => {
                            if let (Some(name), Some(ty)) = (
                                arg.child_by_field_name("name"),
                                arg.child_by_field_name("type"),
                            ) {
                                args.push(TypeExpr::Named {
                                    path: vec![format!("#{}", src.text(name))],
                                    args: vec![type_expr(ty, src)],
                                });
                            }
                        }
                        k if k.ends_with("_literal") => {}
                        _ => args.push(type_expr(arg, src)),
                    }
                }
            }
            TypeExpr::Named { path, args }
        }
        "reference_type" | "pointer_type" => {
            let inner = node
                .child_by_field_name("type")
                .map(|t| type_expr(t, src))
                .unwrap_or(TypeExpr::Unknown);
            reference_to(inner)
        }
        "tuple_type" => {
            let mut cursor = node.walk();
            TypeExpr::Tuple(
                node.named_children(&mut cursor)
                    .map(|c| type_expr(c, src))
                    .collect(),
            )
        }
        "array_type" => {
            let element = node
                .child_by_field_name("element")
                .map(|t| type_expr(t, src))
                .unwrap_or(TypeExpr::Unknown);
            TypeExpr::Named {
                path: vec!["Vec".to_string()],
                args: vec![element],
            }
        }
        "dynamic_type" | "abstract_type" => node
            .child_by_field_name("trait")
            .map(|t| TypeExpr::Bound(vec![type_expr(t, src)]))
            .unwrap_or(TypeExpr::Unknown),
        "bounded_type" => {
            let mut bounds = Vec::new();
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.kind() == "lifetime" {
                    continue;
                }
                match type_expr(child, src) {
                    TypeExpr::Bound(inner) => bounds.extend(inner),
                    other => bounds.push(other),
                }
            }
            TypeExpr::Bound(bounds)
        }
        "higher_ranked_trait_bound" => node
            .child_by_field_name("type")
            .map(|t| type_expr(t, src))
            .unwrap_or(TypeExpr::Unknown),
        "unit_type" => TypeExpr::Tuple(Vec::new()),
        _ => TypeExpr::Unknown,
    }
}

/// `&T`: a reference layer that method calls look through.
fn reference_to(inner: TypeExpr) -> TypeExpr {
    TypeExpr::Named {
        path: vec!["&".to_string()],
        args: vec![inner],
    }
}

/// The types listed in a `trait_bounds` node, skipping lifetimes.
fn bound_types(bounds: Node, src: &Src) -> Vec<TypeExpr> {
    let mut out = Vec::new();
    let mut cursor = bounds.walk();
    for child in bounds.named_children(&mut cursor) {
        match child.kind() {
            "lifetime" | "removed_trait_bound" => {}
            _ => {
                let ty = type_expr(child, src);
                if !ty.is_unknown() {
                    out.push(ty);
                }
            }
        }
    }
    out
}

fn collect_type_params(params: Node, src: &Src, out: &mut Vec<(String, Vec<TypeExpr>)>) {
    let mut cursor = params.walk();
    for param in params.named_children(&mut cursor) {
        match param.kind() {
            "type_parameter" | "constrained_type_parameter" | "optional_type_parameter" => {
                let name = param
                    .child_by_field_name("name")
                    .or_else(|| param.child_by_field_name("left"))
                    .or_else(|| param.named_child(0));
                let Some(name) = name else { continue };
                let bounds = param
                    .child_by_field_name("bounds")
                    .map(|b| bound_types(b, src))
                    .unwrap_or_default();
                out.push((src.text(name).to_string(), bounds));
            }
            "type_identifier" => out.push((src.text(param).to_string(), Vec::new())),
            _ => {}
        }
    }
}

fn collect_where_bounds(node: Node, src: &Src, out: &mut Vec<(String, Vec<TypeExpr>)>) {
    let mut cursor = node.walk();
    let Some(clause) = node
        .children(&mut cursor)
        .find(|c| c.kind() == "where_clause")
    else {
        return;
    };
    let mut cursor = clause.walk();
    for predicate in clause.named_children(&mut cursor) {
        if predicate.kind() != "where_predicate" {
            continue;
        }
        let (Some(left), Some(bounds)) = (
            predicate.child_by_field_name("left"),
            predicate.child_by_field_name("bounds"),
        ) else {
            continue;
        };
        if left.kind() != "type_identifier" {
            continue;
        }
        let name = src.text(left).to_string();
        let bounds = bound_types(bounds, src);
        if let Some(existing) = out.iter_mut().find(|(n, _)| *n == name) {
            existing.1.extend(bounds);
        } else {
            out.push((name, bounds));
        }
    }
}

/// Bind the names a pattern introduces, given the type of the matched value.
fn bind_pattern(pattern: Node, src: &Src, ty: &TypeExpr, scope: &mut HashMap<String, TypeExpr>) {
    match pattern.kind() {
        "identifier" => {
            let name = src.text(pattern);
            // An uppercase name in pattern position is a constant or a unit
            // variant, not a new binding.
            if name
                .chars()
                .next()
                .is_some_and(|c| c.is_lowercase() || c == '_')
                && name != "_"
            {
                scope.insert(name.to_string(), ty.clone());
            }
        }
        "mut_pattern" | "ref_pattern" | "reference_pattern" | "parenthesized_pattern" => {
            let mut cursor = pattern.walk();
            for child in pattern.named_children(&mut cursor) {
                if child.kind() != "mutable_specifier" {
                    bind_pattern(child, src, ty, scope);
                }
            }
        }
        "captured_pattern" => {
            let mut cursor = pattern.walk();
            for child in pattern.named_children(&mut cursor) {
                bind_pattern(child, src, ty, scope);
            }
        }
        "tuple_pattern" => {
            let mut cursor = pattern.walk();
            for (index, child) in pattern.named_children(&mut cursor).enumerate() {
                let element = TypeExpr::TupleElem {
                    base: Box::new(ty.clone()),
                    index,
                };
                bind_pattern(child, src, &element, scope);
            }
        }
        "tuple_struct_pattern" => {
            let path = pattern
                .child_by_field_name("type")
                .map(|t| path_segments(t, src))
                .unwrap_or_default();
            let last = path.last().map(String::as_str).unwrap_or_default();
            let mut cursor = pattern.walk();
            let mut index = 0;
            for (i, child) in pattern.children(&mut cursor).enumerate() {
                if !child.is_named() || pattern.field_name_for_child(i as u32) == Some("type") {
                    continue;
                }
                let element = match last {
                    "Some" | "Ok" => TypeExpr::Inner(Box::new(ty.clone())),
                    "Err" | "None" => TypeExpr::Unknown,
                    _ => TypeExpr::Field {
                        base: Box::new(TypeExpr::Named {
                            path: path.clone(),
                            args: Vec::new(),
                        }),
                        name: index.to_string(),
                    },
                };
                bind_pattern(child, src, &element, scope);
                index += 1;
            }
        }
        "struct_pattern" => {
            let path = pattern
                .child_by_field_name("type")
                .map(|t| path_segments(t, src))
                .unwrap_or_default();
            let base = TypeExpr::Named {
                path,
                args: Vec::new(),
            };
            let mut cursor = pattern.walk();
            for field in pattern.named_children(&mut cursor) {
                if field.kind() != "field_pattern" {
                    continue;
                }
                let Some(name_node) = field.child_by_field_name("name") else {
                    continue;
                };
                let name = src.text(name_node).to_string();
                let field_ty = TypeExpr::Field {
                    base: Box::new(base.clone()),
                    name: name.clone(),
                };
                match field.child_by_field_name("pattern") {
                    Some(sub) => bind_pattern(sub, src, &field_ty, scope),
                    None => {
                        scope.insert(name, field_ty);
                    }
                }
            }
        }
        "slice_pattern" => {
            let element = TypeExpr::Inner(Box::new(ty.clone()));
            let mut cursor = pattern.walk();
            for child in pattern.named_children(&mut cursor) {
                bind_pattern(child, src, &element, scope);
            }
        }
        "or_pattern" => {
            if let Some(first) = pattern.named_child(0) {
                bind_pattern(first, src, ty, scope);
            }
        }
        _ => {}
    }
}

/// Flatten a `use` tree into `(local name, full path, kind, line)` leaves,
/// each on the line its name is written on.
fn use_tree(
    node: Node,
    src: &Src,
    prefix: Vec<String>,
    out: &mut Vec<(String, Vec<String>, BindingKind, u32)>,
) {
    let (line, _) = src.pos(node);
    match node.kind() {
        "identifier" | "crate" | "super" | "self" | "metavariable" => {
            let text = src.text(node).to_string();
            let mut path = prefix;
            if text == "self" && !path.is_empty() {
                // `use a::b::{self}` binds `b`.
                let name = path.last().cloned().unwrap_or_default();
                out.push((name, path, BindingKind::Item, line));
            } else {
                path.push(text.clone());
                out.push((text, path, BindingKind::Item, line));
            }
        }
        "scoped_identifier" => {
            let mut path = prefix;
            path.extend(path_segments(node, src));
            let name = path.last().cloned().unwrap_or_default();
            out.push((name, path, BindingKind::Item, line));
        }
        "use_as_clause" => {
            let mut path = prefix;
            if let Some(target) = node.child_by_field_name("path") {
                let segments = path_segments(target, src);
                if segments == ["self"] {
                    // `use a::{self as b}`
                } else {
                    path.extend(segments);
                }
            }
            let alias = node
                .child_by_field_name("alias")
                .map(|a| src.text(a).to_string())
                .unwrap_or_default();
            if !alias.is_empty() && alias != "_" {
                out.push((alias, path, BindingKind::Item, line));
            }
        }
        "use_wildcard" => {
            let mut path = prefix;
            if let Some(target) = node.named_child(0) {
                path.extend(path_segments(target, src));
            }
            out.push((String::new(), path, BindingKind::Glob, line));
        }
        "scoped_use_list" => {
            let mut path = prefix;
            if let Some(base) = node.child_by_field_name("path") {
                path.extend(path_segments(base, src));
            }
            if let Some(list) = node.child_by_field_name("list") {
                use_tree(list, src, path, out);
            }
        }
        "use_list" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                use_tree(child, src, prefix.clone(), out);
            }
        }
        _ => {}
    }
}
