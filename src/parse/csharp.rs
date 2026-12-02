//! C# parser.
//!
//! Extracts namespaces, usings, declarations and calls. For every call it
//! keeps what the resolver needs to decide it: the receiver's type as far
//! as syntax tells it, the types and names of the arguments and explicit
//! type arguments. `crate::parse::class_facts` documents the encoding;
//! `crate::resolve::java_cs` evaluates it.
//!
//! Both branches of a preprocessor conditional are read: the grammar keeps
//! the declarations of each.

use std::borrow::Cow;
use std::collections::HashMap;

use tree_sitter::Node;

use crate::parse::class_facts::{
    array_of, call_row, call_value, capped, marker, marker_with, operator, path_type,
    receiver_text, AWAIT, CLASS_LITERAL, CONSTRUCTOR, EACH, EXTENSION, INT, LAMBDA, LOCAL,
    METHOD_REF, NULL, STATIC, SUPER, THIS,
};
use crate::parse::types::{
    BindingKind, CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedBinding,
    ParsedCall, ParsedField, ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind,
    TypeExpr,
};
use crate::parse::LanguageParser;

pub struct CSharpParser;

impl Default for CSharpParser {
    fn default() -> Self {
        Self::new()
    }
}

impl CSharpParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for CSharpParser {
    fn language(&self) -> Language {
        Language::CSharp
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_c_sharp::LANGUAGE.into())?;
        let mut tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;
        let mut text = Cow::Borrowed(source);
        let mut errors = crate::parse::count_syntax_errors(tree.root_node());
        // Text the grammar cannot read is read again with what trips it
        // taken out. No rewrite moves a byte; one is kept when it leaves
        // fewer syntax errors.
        for repair in [Repair::Conditionals, Repair::RefPartial] {
            if errors == 0 {
                break;
            }
            let Some(candidate) = repair.apply(&text) else {
                continue;
            };
            let Some(second) = parser.parse(&candidate, None) else {
                continue;
            };
            let count = crate::parse::count_syntax_errors(second.root_node());
            if count < errors {
                errors = count;
                tree = second;
                text = Cow::Owned(candidate);
            }
        }
        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut walker = Walker {
            src: &text,
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            defs: Vec::new(),
            classes: Vec::new(),
            scopes: Vec::new(),
            ns: Vec::new(),
            bound: Vec::new(),
        };
        walker.declarations(root);
        Ok(walker.out)
    }
}

/// A way of rewriting a file the grammar cannot read.
#[derive(Clone, Copy)]
enum Repair {
    /// The compiler reads one branch of `#if … #else … #endif`; the
    /// grammar reads the branches as nodes of their own, and fails where
    /// they do not stand alone (two loop heads that share one body). The
    /// directive lines are blanked and every branch kept as text, the
    /// braces each branch after the first leaves open or closes taken out.
    Conditionals,
    /// `ref partial struct` is C#; the grammar knows `ref struct` only.
    RefPartial,
}

impl Repair {
    fn apply(self, text: &str) -> Option<String> {
        match self {
            Repair::Conditionals => without_conditionals(text),
            Repair::RefPartial => without_ref_before_partial(text),
        }
    }
}

/// One `#if … #endif`: its directive lines and the text of each branch.
struct Conditional {
    directives: Vec<(usize, usize)>,
    branches: Vec<(usize, usize)>,
    depth: usize,
}

fn without_conditionals(source: &str) -> Option<String> {
    let mut conditionals: Vec<Conditional> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut pos = 0;
    for line in source.split_inclusive('\n') {
        let start = pos;
        let end = pos + line.len();
        pos = end;
        let Some(rest) = line.trim_start().strip_prefix('#') else {
            continue;
        };
        let word: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        let line_end = start + line.trim_end_matches(['\n', '\r']).len();
        match word.as_str() {
            "if" => {
                conditionals.push(Conditional {
                    directives: vec![(start, line_end)],
                    branches: vec![(end, end)],
                    depth: open.len(),
                });
                open.push(conditionals.len() - 1);
            }
            "elif" | "else" => {
                if let Some(&c) = open.last() {
                    let conditional = &mut conditionals[c];
                    if let Some(last) = conditional.branches.last_mut() {
                        last.1 = start;
                    }
                    conditional.branches.push((end, end));
                    conditional.directives.push((start, line_end));
                }
            }
            "endif" => {
                if let Some(c) = open.pop() {
                    let conditional = &mut conditionals[c];
                    if let Some(last) = conditional.branches.last_mut() {
                        last.1 = start;
                    }
                    conditional.directives.push((start, line_end));
                }
            }
            _ => {}
        }
    }
    for c in open {
        if let Some(last) = conditionals[c].branches.last_mut() {
            last.1 = source.len();
        }
    }
    if conditionals.is_empty() {
        return None;
    }
    let mut bytes = source.as_bytes().to_vec();
    // Inner conditionals first, so that an outer branch is measured with
    // its inner ones already settled.
    let mut order: Vec<usize> = (0..conditionals.len()).collect();
    order.sort_by_key(|&c| std::cmp::Reverse(conditionals[c].depth));
    for c in order {
        let conditional = &conditionals[c];
        for &(start, end) in &conditional.directives {
            for byte in &mut bytes[start..end] {
                *byte = b' ';
            }
        }
        for &(start, end) in conditional.branches.iter().skip(1) {
            let (opens, closes) = surplus_braces(&bytes[start..end.max(start)]);
            for at in opens {
                bytes[start + at] = b';';
            }
            for at in closes {
                bytes[start + at] = b' ';
            }
        }
    }
    String::from_utf8(bytes).ok()
}

/// Braces of a piece of code that it leaves open, and those it closes
/// without having opened them: their offsets. Braces in strings,
/// characters and comments do not count.
fn surplus_braces(code: &[u8]) -> (Vec<usize>, Vec<usize>) {
    let mut opens: Vec<usize> = Vec::new();
    let mut closes = Vec::new();
    let mut i = 0;
    while i < code.len() {
        match code[i] {
            b'/' if code.get(i + 1) == Some(&b'/') => {
                while i < code.len() && code[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if code.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < code.len() && !(code[i] == b'*' && code[i + 1] == b'/') {
                    i += 1;
                }
                i += 1;
            }
            b'"' if code[i..].starts_with(b"\"\"\"") => {
                let mut quotes = 0;
                while code.get(i + quotes) == Some(&b'"') {
                    quotes += 1;
                }
                i += quotes;
                while i < code.len() {
                    let run = code[i..].iter().take_while(|&&b| b == b'"').count();
                    if run >= quotes {
                        i += run - 1;
                        break;
                    }
                    i += run.max(1);
                }
            }
            b'"' => {
                let verbatim = (i > 0 && code[i - 1] == b'@')
                    || (i > 1 && code[i - 1] == b'$' && code[i - 2] == b'@');
                i += 1;
                while i < code.len() {
                    match code[i] {
                        b'\\' if !verbatim => i += 1,
                        b'"' if verbatim && code.get(i + 1) == Some(&b'"') => i += 1,
                        b'"' => break,
                        b'\n' if !verbatim => break,
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'\'' => {
                i += 1;
                while i < code.len() && code[i] != b'\'' && code[i] != b'\n' {
                    if code[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'{' => opens.push(i),
            // A `}` with nothing open closes a block opened before.
            b'}' if opens.pop().is_none() => closes.push(i),
            _ => {}
        }
        i += 1;
    }
    (opens, closes)
}

fn without_ref_before_partial(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let mut changed = false;
    let word =
        |at: usize| at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_');
    let mut i = 0;
    while let Some(found) = source[i..].find("ref") {
        let at = i + found;
        i = at + 3;
        if (at > 0 && word(at - 1)) || word(at + 3) {
            continue;
        }
        let rest = source[at + 3..].trim_start();
        if rest.starts_with("partial") && !word(source.len() - rest.len() + 7) {
            for byte in &mut out[at..at + 3] {
                *byte = b' ';
            }
            changed = true;
        }
    }
    if changed {
        String::from_utf8(out).ok()
    } else {
        None
    }
}

/// A type being walked: its symbol and its path inside the namespace.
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
    /// The namespace declarations around the code.
    ns: Vec<String>,
    /// The values `?.` binds, innermost last, with the text they are
    /// written as.
    bound: Vec<(TypeExpr, String)>,
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|c| c.kind() != "comment")
        .collect()
}

fn is_type_declaration(kind: &str) -> bool {
    matches!(
        kind,
        "class_declaration"
            | "struct_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "record_struct_declaration"
            | "delegate_declaration"
    )
}

/// The library type a C# keyword names.
fn predefined(name: &str) -> TypeExpr {
    match name {
        "string" => path_type(&["System", "String"]),
        "object" => path_type(&["System", "Object"]),
        "dynamic" => TypeExpr::Unknown,
        other => TypeExpr::named(other),
    }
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
            match child.kind() {
                "modifier" => out.push(self.text(child).trim().to_string()),
                "attribute_list" => {
                    for attribute in named_children(child) {
                        if let Some(name) = attribute.child_by_field_name("name") {
                            out.push(format!("@{}", self.text(name)));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn signature(&self, node: Node) -> String {
        let text = self.text(node);
        let head = text.split(['{', ';']).next().unwrap_or(text);
        let head = head.split("=>").next().unwrap_or(head);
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
        mut facts: SymbolFacts,
    ) -> usize {
        let (qualified_name, parent_name) = self.qualified(name);
        let index = self.out.symbols.len();
        let is_exported = decorators.iter().any(|d| d == "public" || d == "internal");
        facts.module = self.ns.clone();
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
            "identifier" => TypeExpr::named(self.text(node)),
            "predefined_type" => predefined(self.text(node).trim()),
            "generic_name" => {
                let mut name = String::new();
                let mut args = Vec::new();
                for child in named_children(node) {
                    match child.kind() {
                        "identifier" => name = self.text(child).to_string(),
                        "type_argument_list" => args = self.type_arguments(child),
                        _ => {}
                    }
                }
                TypeExpr::Named {
                    path: vec![name],
                    args,
                }
            }
            "qualified_name" => {
                let mut path = Vec::new();
                if let Some(qualifier) = node.child_by_field_name("qualifier") {
                    self.name_path(qualifier, &mut path);
                }
                let last = node.child_by_field_name("name").map(|n| self.ty(n));
                match last {
                    Some(TypeExpr::Named { path: tail, args }) => {
                        path.extend(tail);
                        TypeExpr::Named { path, args }
                    }
                    _ => TypeExpr::Unknown,
                }
            }
            "alias_qualified_name" => node
                .child_by_field_name("name")
                .map(|n| self.ty(n))
                .unwrap_or(TypeExpr::Unknown),
            "nullable_type" => {
                let inner = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                // `int?` is `Nullable<int>`; `Foo?` of a class is `Foo`.
                match node.child_by_field_name("type").map(|t| t.kind()) {
                    Some("predefined_type")
                        if !matches!(
                            self.text(node).trim_end_matches('?'),
                            "string" | "object"
                        ) =>
                    {
                        TypeExpr::Named {
                            path: vec!["System".into(), "Nullable".into()],
                            args: vec![inner],
                        }
                    }
                    _ => inner,
                }
            }
            "array_type" => {
                let element = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                array_of(element)
            }
            "ref_type" | "scoped_type" => node
                .child_by_field_name("type")
                .map(|t| self.ty(t))
                .unwrap_or(TypeExpr::Unknown),
            _ => TypeExpr::Unknown,
        }
    }

    fn name_path(&self, node: Node, path: &mut Vec<String>) {
        match node.kind() {
            "identifier" => path.push(self.text(node).to_string()),
            "generic_name" => {
                if let Some(id) = named_children(node)
                    .into_iter()
                    .find(|c| c.kind() == "identifier")
                {
                    path.push(self.text(id).to_string());
                }
            }
            "qualified_name" => {
                if let Some(qualifier) = node.child_by_field_name("qualifier") {
                    self.name_path(qualifier, path);
                }
                if let Some(name) = node.child_by_field_name("name") {
                    self.name_path(name, path);
                }
            }
            "alias_qualified_name" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.name_path(name, path);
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

    fn type_params(&self, node: Node) -> Vec<(String, Vec<TypeExpr>)> {
        let mut out: Vec<(String, Vec<TypeExpr>)> = Vec::new();
        for child in named_children(node) {
            if child.kind() == "type_parameter_list" {
                for param in named_children(child) {
                    if param.kind() != "type_parameter" {
                        continue;
                    }
                    let name = param
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default();
                    if !name.is_empty() {
                        out.push((name, Vec::new()));
                    }
                }
            }
        }
        for child in named_children(node) {
            if child.kind() != "type_parameter_constraints_clause" {
                continue;
            }
            let mut target = String::new();
            let mut bounds = Vec::new();
            for part in named_children(child) {
                match part.kind() {
                    "identifier" if target.is_empty() => target = self.text(part).to_string(),
                    "type_parameter_constraint" => {
                        if let Some(t) = part.child_by_field_name("type") {
                            bounds.push(self.ty(t));
                        } else if let Some(first) = named_children(part).first() {
                            // `notnull`, `unmanaged` and `default` say what
                            // kind of type it is, not which.
                            let keyword =
                                matches!(self.text(*first), "notnull" | "unmanaged" | "default");
                            let ty = self.ty(*first);
                            if !ty.is_unknown() && !keyword {
                                bounds.push(ty);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(entry) = out.iter_mut().find(|(n, _)| *n == target) {
                entry.1 = bounds;
            }
        }
        out
    }

    // ------------------------------------------------------------------
    // Namespaces and declarations
    // ------------------------------------------------------------------

    /// The members of a compilation unit, namespace or preprocessor block.
    fn declarations(&mut self, node: Node) {
        for child in named_children(node) {
            match child.kind() {
                "using_directive" => self.using(child),
                "namespace_declaration" => {
                    let mut path = Vec::new();
                    if let Some(name) = child.child_by_field_name("name") {
                        self.name_path(name, &mut path);
                    }
                    let depth = self.ns.len();
                    self.ns.extend(path);
                    if let Some(body) = child.child_by_field_name("body") {
                        self.declarations(body);
                    }
                    self.ns.truncate(depth);
                }
                "file_scoped_namespace_declaration" => {
                    // Applies to the rest of the file.
                    let mut path = Vec::new();
                    if let Some(name) = child.child_by_field_name("name") {
                        self.name_path(name, &mut path);
                    }
                    self.ns.extend(path);
                    self.declarations(child);
                }
                "declaration_list" | "preproc_if" | "preproc_elif" | "preproc_else" => {
                    self.declarations(child)
                }
                kind if is_type_declaration(kind) => self.type_declaration(child),
                "global_statement" => {
                    self.push_scope();
                    self.visit_children(child);
                    self.pop_scope();
                }
                _ if !self.classes.is_empty() => self.member(child),
                _ => {}
            }
        }
    }

    fn using(&mut self, node: Node) {
        let mut cursor = node.walk();
        let tokens: Vec<Node> = node.children(&mut cursor).collect();
        let is_static = tokens.iter().any(|t| t.kind() == "static");
        // `global using` holds in every file of the compilation.
        let is_global = tokens.iter().any(|t| t.kind() == "global");
        let alias = node
            .child_by_field_name("name")
            .map(|n| self.text(n).to_string());
        let mut target = Vec::new();
        for child in &tokens {
            if !child.is_named()
                || Some(child.id()) == node.child_by_field_name("name").map(|n| n.id())
            {
                continue;
            }
            if matches!(
                child.kind(),
                "identifier" | "qualified_name" | "generic_name" | "alias_qualified_name"
            ) {
                self.name_path(*child, &mut target);
            }
        }
        if target.is_empty() {
            return;
        }
        let line = Self::line(node);
        self.out.imports.push(ParsedImport {
            imported_name: alias
                .clone()
                .unwrap_or_else(|| target.last().cloned().unwrap_or_default()),
            module_path: target.join("."),
            line,
            is_external: true,
            original_name: None,
            kind: crate::parse::types::ImportKind::Named,
        });
        let (name, kind) = match &alias {
            Some(alias) => (alias.clone(), BindingKind::Item),
            None => (String::new(), BindingKind::Glob),
        };
        if is_static {
            target.insert(0, STATIC.to_string());
        }
        self.out.bindings.push(ParsedBinding {
            module: self.ns.clone(),
            name,
            target,
            kind,
            is_public: is_global,
        });
    }

    fn type_declaration(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let mut decorators = self.modifiers(node);
        let kind = match node.kind() {
            "interface_declaration" => SymbolKind::Interface,
            "enum_declaration" => SymbolKind::Enum,
            _ => SymbolKind::Class,
        };
        match node.kind() {
            "struct_declaration" | "record_struct_declaration" => decorators.push("struct".into()),
            "record_declaration" => decorators.push("record".into()),
            "delegate_declaration" => decorators.push("delegate".into()),
            _ => {}
        }
        if decorators.iter().any(|d| d == "static") {
            decorators.push("static_class".into());
        }
        let facts = SymbolFacts {
            type_params: self.type_params(node),
            declared_type: (node.kind() == "delegate_declaration")
                .then(|| node.child_by_field_name("type").map(|t| self.ty(t)))
                .flatten(),
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, kind, decorators, facts);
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
        let mut base_args = None;
        for child in named_children(node) {
            if child.kind() == "base_list" {
                for parent in named_children(child) {
                    let parent_ty = match parent.kind() {
                        "primary_constructor_base_type" => {
                            for part in named_children(parent) {
                                if part.kind() == "argument_list" {
                                    base_args = Some(part);
                                }
                            }
                            parent
                                .child_by_field_name("type")
                                .map(|t| self.ty(t))
                                .unwrap_or(TypeExpr::Unknown)
                        }
                        "argument_list" => {
                            base_args = Some(parent);
                            continue;
                        }
                        _ => self.ty(parent),
                    };
                    if !parent_ty.is_unknown() {
                        self.out.heritage.push(ParsedHeritage {
                            module: self.ns.clone(),
                            child: child_ty.clone(),
                            child_index: Some(index),
                            parent: parent_ty,
                            kind: HeritageKind::Extends,
                            type_params: Vec::new(),
                            assoc_types: Vec::new(),
                        });
                    }
                }
            }
        }
        self.defs.push(index);
        self.classes.push(ClassCtx {
            index,
            path: path.clone(),
        });
        // Parameters of a primary constructor or a delegate.
        let params = named_children(node)
            .into_iter()
            .find(|c| c.kind() == "parameter_list")
            .or_else(|| node.child_by_field_name("parameters"));
        if let Some(list) = params {
            self.push_scope();
            let params = self.parameters(list, true);
            if node.kind() == "record_declaration" || node.kind() == "record_struct_declaration" {
                for param in &params {
                    if let TypeExpr::Field { base, name } = param {
                        let plain = name.trim_start_matches(['*', '=']).to_string();
                        self.field(index, &plain, (**base).clone(), FieldKind::Field);
                    }
                }
            }
            self.out.symbols[index].facts.params = params;
            if let Some(args) = base_args {
                self.arguments(args);
            }
            // The parameters of a primary constructor are in scope in the
            // body of the type.
            if let Some(body) = node.child_by_field_name("body") {
                self.declarations_of_type(body, node.kind() == "enum_declaration");
            }
            self.pop_scope();
        } else if let Some(body) = node.child_by_field_name("body") {
            self.declarations_of_type(body, node.kind() == "enum_declaration");
        }
        self.classes.pop();
        self.defs.pop();
    }

    fn declarations_of_type(&mut self, body: Node, is_enum: bool) {
        if is_enum {
            self.enum_members(body);
        } else {
            self.declarations(body);
        }
    }

    fn enum_members(&mut self, body: Node) {
        let Some(class) = self.classes.last().map(|c| c.index) else {
            return;
        };
        let enum_ty = TypeExpr::Named {
            path: self
                .classes
                .last()
                .map(|c| c.path.clone())
                .unwrap_or_default(),
            args: Vec::new(),
        };
        for child in named_children(body) {
            match child.kind() {
                "enum_member_declaration" => {
                    if let Some(name) = child.child_by_field_name("name") {
                        let name = self.text(name).to_string();
                        self.field(class, &name, enum_ty.clone(), FieldKind::Variant);
                    }
                    if let Some(value) = child.child_by_field_name("value") {
                        self.push_scope();
                        self.visit(value);
                        self.pop_scope();
                    }
                }
                "preproc_if" | "preproc_elif" | "preproc_else" => self.enum_members(child),
                _ => {}
            }
        }
    }

    fn field(&mut self, class: usize, name: &str, ty: TypeExpr, kind: FieldKind) {
        let owner = self
            .classes
            .iter()
            .rev()
            .find(|c| c.index == class)
            .map(|c| c.path.clone())
            .unwrap_or_default();
        self.out.fields.push(ParsedField {
            module: self.ns.clone(),
            owner,
            owner_index: Some(class),
            name: name.to_string(),
            ty: capped(ty),
            kind,
        });
    }

    /// A member of a class, struct, record or interface.
    fn member(&mut self, node: Node) {
        let Some(class) = self.classes.last().map(|c| c.index) else {
            return;
        };
        match node.kind() {
            "field_declaration" | "event_field_declaration" => {
                let decorators = self.modifiers(node);
                for declaration in named_children(node) {
                    if declaration.kind() != "variable_declaration" {
                        continue;
                    }
                    let declared = declaration
                        .child_by_field_name("type")
                        .map(|t| self.ty(t))
                        .unwrap_or(TypeExpr::Unknown);
                    for declarator in named_children(declaration) {
                        if declarator.kind() != "variable_declarator" {
                            continue;
                        }
                        let Some(name) = declarator.child_by_field_name("name") else {
                            continue;
                        };
                        let name = self.text(name).to_string();
                        self.symbol(
                            node,
                            &name,
                            SymbolKind::Variable,
                            decorators.clone(),
                            SymbolFacts::default(),
                        );
                        self.field(class, &name, declared.clone(), FieldKind::Field);
                        for value in named_children(declarator) {
                            if value.kind() != "identifier" {
                                self.push_scope();
                                self.visit(value);
                                self.pop_scope();
                            }
                        }
                    }
                }
            }
            "property_declaration" | "event_declaration" | "indexer_declaration" => {
                let name = match node.kind() {
                    "indexer_declaration" => "this[]".to_string(),
                    _ => node
                        .child_by_field_name("name")
                        .map(|n| self.text(n).to_string())
                        .unwrap_or_default(),
                };
                if name.is_empty() {
                    return;
                }
                let declared = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                let explicit = named_children(node)
                    .iter()
                    .any(|c| c.kind() == "explicit_interface_specifier");
                if !explicit {
                    self.field(class, &name, declared.clone(), FieldKind::Field);
                }
                let mut decorators = self.modifiers(node);
                if explicit {
                    decorators.push("explicit".into());
                }
                let index = self.symbol(
                    node,
                    &name,
                    SymbolKind::Variable,
                    decorators,
                    SymbolFacts {
                        declared_type: Some(declared),
                        ..SymbolFacts::default()
                    },
                );
                self.defs.push(index);
                self.push_scope();
                if let Some(params) = node.child_by_field_name("parameters") {
                    self.parameters(params, true);
                }
                self.bind("value", TypeExpr::Unknown);
                for child in named_children(node) {
                    match child.kind() {
                        "accessor_list" => {
                            for accessor in named_children(child) {
                                if let Some(body) = accessor.child_by_field_name("body") {
                                    self.push_scope();
                                    self.visit(body);
                                    self.pop_scope();
                                }
                            }
                        }
                        "arrow_expression_clause" => {
                            self.visit(child);
                        }
                        _ => {}
                    }
                }
                if let Some(value) = node.child_by_field_name("value") {
                    if value.kind() != "arrow_expression_clause" {
                        self.visit(value);
                    }
                }
                self.pop_scope();
                self.defs.pop();
            }
            "method_declaration"
            | "constructor_declaration"
            | "operator_declaration"
            | "conversion_operator_declaration"
            | "destructor_declaration" => self.method(node),
            kind if is_type_declaration(kind) => self.type_declaration(node),
            _ => {}
        }
    }

    /// Parameters as facts (`Field { base: type, name }`), bound in the
    /// current scope when `bind` is set.
    fn parameters(&mut self, list: Node, bind: bool) -> Vec<TypeExpr> {
        let mut out = Vec::new();
        for param in named_children(list) {
            if param.kind() != "parameter" {
                continue;
            }
            let ty = param
                .child_by_field_name("type")
                .map(|t| self.ty(t))
                .unwrap_or(TypeExpr::Unknown);
            let name = param
                .child_by_field_name("name")
                .map(|n| self.text(n).to_string())
                .unwrap_or_default();
            let mut cursor = param.walk();
            let has_default = param.children(&mut cursor).any(|c| c.kind() == "=");
            if bind {
                self.bind(&name, ty.clone());
            }
            out.push(TypeExpr::Field {
                base: Box::new(ty),
                name: if has_default {
                    format!("={name}")
                } else {
                    name
                },
            });
        }
        // `params T[] rest` is written in the list itself.
        if let (Some(ty), Some(name)) = (
            list.child_by_field_name("type"),
            list.child_by_field_name("name"),
        ) {
            let ty = self.ty(ty);
            let name = self.text(name).to_string();
            if bind {
                self.bind(&name, ty.clone());
            }
            out.push(TypeExpr::Field {
                base: Box::new(ty),
                name: format!("*{name}"),
            });
        }
        out
    }

    fn method(&mut self, node: Node) {
        let constructor = node.kind() == "constructor_declaration";
        let name = match node.kind() {
            "operator_declaration" => format!(
                "operator {}",
                node.child_by_field_name("operator")
                    .map(|o| self.text(o))
                    .unwrap_or_default()
            ),
            "conversion_operator_declaration" => "operator implicit".to_string(),
            "destructor_declaration" => format!(
                "~{}",
                node.child_by_field_name("name")
                    .map(|n| self.text(n))
                    .unwrap_or_default()
            ),
            _ => match node.child_by_field_name("name") {
                Some(n) => self.text(n).to_string(),
                None => return,
            },
        };
        let mut decorators = self.modifiers(node);
        if constructor {
            decorators.push(CONSTRUCTOR.to_string());
        }
        if named_children(node)
            .iter()
            .any(|c| c.kind() == "explicit_interface_specifier")
        {
            decorators.push("explicit".into());
        }
        let in_interface = self
            .classes
            .last()
            .map(|c| self.out.symbols[c.index].kind == SymbolKind::Interface)
            .unwrap_or(false);
        let is_static = decorators.iter().any(|d| d == "static");
        if in_interface && !is_static && node.child_by_field_name("body").is_none() {
            decorators.push("abstract".to_string());
        }
        let declared_type = node
            .child_by_field_name("returns")
            .or_else(|| {
                (!constructor)
                    .then(|| node.child_by_field_name("type"))
                    .flatten()
            })
            .map(|t| self.ty(t));
        // An extension method: `static R F(this T x, …)` in a static class.
        let extended = node.child_by_field_name("parameters").and_then(|list| {
            let first = named_children(list)
                .into_iter()
                .find(|c| c.kind() == "parameter")?;
            let this = named_children(first)
                .iter()
                .any(|c| c.kind() == "modifier" && self.text(*c).trim() == "this");
            this.then(|| first.child_by_field_name("type").map(|t| self.ty(t)))
                .flatten()
        });
        if extended.is_some() {
            decorators.push(EXTENSION.to_string());
        }
        let facts = SymbolFacts {
            declared_type,
            type_params: self.type_params(node),
            has_receiver: !is_static,
            owner: extended,
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, SymbolKind::Method, decorators, facts);
        self.defs.push(index);
        self.push_scope();
        if let Some(list) = node.child_by_field_name("parameters") {
            let params = self.parameters(list, true);
            self.out.symbols[index].facts.params = params;
        }
        for child in named_children(node) {
            if child.kind() == "constructor_initializer" {
                // `: base(…)` and `: this(…)` run a constructor without
                // naming it; only the calls in the arguments are recorded.
                for args in named_children(child) {
                    self.arguments(args);
                }
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.pop_scope();
        self.defs.pop();
    }

    fn local_function(&mut self, node: Node) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name).to_string();
        let mut decorators = self.modifiers(node);
        decorators.push("local".into());
        let facts = SymbolFacts {
            declared_type: node.child_by_field_name("type").map(|t| self.ty(t)),
            type_params: self.type_params(node),
            has_receiver: true,
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, SymbolKind::Method, decorators, facts);
        self.defs.push(index);
        self.push_scope();
        if let Some(list) = node.child_by_field_name("parameters") {
            let params = self.parameters(list, true);
            self.out.symbols[index].facts.params = params;
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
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

    fn variable_declaration(&mut self, node: Node) {
        let type_node = node.child_by_field_name("type");
        let inferred =
            type_node.is_none_or(|t| t.kind() == "implicit_type" || self.text(t) == "var");
        let declared = type_node.map(|t| self.ty(t)).unwrap_or(TypeExpr::Unknown);
        for declarator in named_children(node) {
            if declarator.kind() != "variable_declarator" {
                continue;
            }
            let mut value = None;
            let mut deconstructed = Vec::new();
            for part in named_children(declarator) {
                if part.kind() == "identifier"
                    && Some(part.id()) == declarator.child_by_field_name("name").map(|n| n.id())
                {
                    continue;
                }
                if part.kind() == "tuple_pattern" {
                    // `var (a, b) = …`: the parts' types are not read.
                    self.identifiers(part, &mut deconstructed);
                    continue;
                }
                let v = self.visit(part);
                if value.is_none() {
                    value = Some(v);
                }
            }
            for name in deconstructed {
                self.bind(&name, TypeExpr::Unknown);
            }
            let Some(name) = declarator.child_by_field_name("name") else {
                continue;
            };
            let name = self.text(name).to_string();
            let ty = if inferred {
                value.unwrap_or(TypeExpr::Unknown)
            } else {
                declared.clone()
            };
            self.bind(&name, ty);
        }
    }

    /// Every identifier written in a node.
    fn identifiers(&self, node: Node, out: &mut Vec<String>) {
        if node.kind() == "identifier" {
            out.push(self.text(node).to_string());
            return;
        }
        for child in named_children(node) {
            self.identifiers(child, out);
        }
    }

    /// Names a pattern binds, with their types.
    fn pattern(&mut self, node: Node) {
        match node.kind() {
            "declaration_pattern" | "recursive_pattern" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(name) = node.child_by_field_name("name") {
                    let name = self.text(name).to_string();
                    self.bind(&name, ty);
                }
                for child in named_children(node) {
                    if child.kind().ends_with("pattern")
                        || child.kind() == "property_pattern_clause"
                        || child.kind() == "subpattern"
                    {
                        self.pattern(child);
                    }
                }
            }
            "var_pattern" => {
                for child in named_children(node) {
                    if child.kind() == "identifier" {
                        let name = self.text(child).to_string();
                        self.bind(&name, TypeExpr::Unknown);
                    }
                }
            }
            "constant_pattern" => {
                self.visit_children(node);
            }
            _ => {
                for child in named_children(node) {
                    self.pattern(child);
                }
            }
        }
    }

    /// Walk a node: record the calls in it and give the description of its
    /// value's type (`Unknown` for a statement).
    fn visit(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "comment" | "attribute_list" | "modifier" => TypeExpr::Unknown,
            kind if is_type_declaration(kind) => {
                self.type_declaration(node);
                TypeExpr::Unknown
            }
            "local_function_statement" => {
                self.local_function(node);
                TypeExpr::Unknown
            }
            "block" | "switch_section" => {
                self.push_scope();
                for child in named_children(node) {
                    if child.kind().ends_with("pattern") {
                        self.pattern(child);
                    } else {
                        self.visit(child);
                    }
                }
                self.pop_scope();
                TypeExpr::Unknown
            }
            "local_declaration_statement" | "using_statement" | "fixed_statement" => {
                for child in named_children(node) {
                    if child.kind() == "variable_declaration" {
                        self.variable_declaration(child);
                    } else {
                        self.visit(child);
                    }
                }
                TypeExpr::Unknown
            }
            "variable_declaration" => {
                self.variable_declaration(node);
                TypeExpr::Unknown
            }
            "for_statement" => {
                self.push_scope();
                for child in named_children(node) {
                    if child.kind() == "variable_declaration" {
                        self.variable_declaration(child);
                    } else {
                        self.visit(child);
                    }
                }
                self.pop_scope();
                TypeExpr::Unknown
            }
            "foreach_statement" => {
                let value = node
                    .child_by_field_name("right")
                    .map(|v| self.visit(v))
                    .unwrap_or(TypeExpr::Unknown);
                self.push_scope();
                if let Some(left) = node.child_by_field_name("left") {
                    let ty = match node.child_by_field_name("type") {
                        Some(t) if t.kind() != "implicit_type" && self.text(t) != "var" => {
                            self.ty(t)
                        }
                        _ => marker_with(EACH, vec![value]),
                    };
                    if left.kind() == "identifier" {
                        let name = self.text(left).to_string();
                        self.bind(&name, ty);
                    } else {
                        for name in named_children(left) {
                            if name.kind() == "identifier" {
                                let name = self.text(name).to_string();
                                self.bind(&name, TypeExpr::Unknown);
                            }
                        }
                    }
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
                    if child.kind() == "catch_declaration" {
                        let ty = child
                            .child_by_field_name("type")
                            .map(|t| self.ty(t))
                            .unwrap_or(TypeExpr::Unknown);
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
            "invocation_expression" => self.invocation(node),
            "object_creation_expression" => self.object_creation(node),
            "implicit_object_creation_expression" => {
                // `new(…)` is typed by where it is written.
                self.visit_children(node);
                TypeExpr::Unknown
            }
            "lambda_expression" | "anonymous_method_expression" => self.lambda(node),
            "conditional_access_expression" => {
                let condition = node
                    .child_by_field_name("condition")
                    .map(|c| self.visit(c))
                    .unwrap_or(TypeExpr::Unknown);
                let text = node
                    .child_by_field_name("condition")
                    .map(|c| receiver_text(self.text(c)))
                    .unwrap_or_default();
                self.bound.push((condition, text));
                let mut value = TypeExpr::Unknown;
                for child in named_children(node) {
                    if Some(child.id()) != node.child_by_field_name("condition").map(|c| c.id()) {
                        value = self.visit(child);
                    }
                }
                self.bound.pop();
                value
            }
            "member_binding_expression" => {
                let base = self
                    .bound
                    .last()
                    .map(|(ty, _)| ty.clone())
                    .unwrap_or(TypeExpr::Unknown);
                match node.child_by_field_name("name") {
                    Some(name) => TypeExpr::Field {
                        base: Box::new(base),
                        name: self.simple_name(name),
                    },
                    None => TypeExpr::Unknown,
                }
            }
            "element_binding_expression" => {
                self.visit_children(node);
                let base = self
                    .bound
                    .last()
                    .map(|(ty, _)| ty.clone())
                    .unwrap_or(TypeExpr::Unknown);
                TypeExpr::Inner(Box::new(base))
            }
            "identifier" => self.name_value(self.text(node)),
            "generic_name" => TypeExpr::Item {
                path: vec![self.simple_name(node)],
            },
            "qualified_name" | "alias_qualified_name" => {
                let mut path = Vec::new();
                self.name_path(node, &mut path);
                self.path_value(path)
            }
            "this" => marker(THIS),
            "base" => marker(SUPER),
            "predefined_type" => predefined(self.text(node).trim()),
            "member_access_expression" => self.member_access(node),
            "element_access_expression" => {
                let base = node
                    .child_by_field_name("expression")
                    .map(|e| self.visit(e))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(subscript) = node.child_by_field_name("subscript") {
                    self.visit(subscript);
                }
                TypeExpr::Inner(Box::new(base))
            }
            "parenthesized_expression" | "checked_expression" | "ref_expression" => {
                named_children(node)
                    .last()
                    .map(|inner| self.visit(*inner))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "postfix_unary_expression" => {
                // `x!` and `x++`.
                let operand = named_children(node)
                    .first()
                    .map(|n| self.visit(*n))
                    .unwrap_or(TypeExpr::Unknown);
                if self.text(node).trim_end().ends_with('!') {
                    operand
                } else {
                    operator("unary", vec![operand])
                }
            }
            "prefix_unary_expression" | "unary_expression" => {
                let operand = named_children(node)
                    .last()
                    .map(|n| self.visit(*n))
                    .unwrap_or(TypeExpr::Unknown);
                if self.text(node).trim_start().starts_with('!') {
                    TypeExpr::named("bool")
                } else {
                    operator("unary", vec![operand])
                }
            }
            "cast_expression" => {
                if let Some(value) = node.child_by_field_name("value") {
                    self.visit(value);
                }
                node.child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "as_expression" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.visit(left);
                }
                node.child_by_field_name("right")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "is_expression" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.visit(left);
                }
                TypeExpr::named("bool")
            }
            "is_pattern_expression" => {
                if let Some(expression) = node.child_by_field_name("expression") {
                    self.visit(expression);
                }
                if let Some(pattern) = node.child_by_field_name("pattern") {
                    self.pattern(pattern);
                }
                TypeExpr::named("bool")
            }
            "conditional_expression" => {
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
                    "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => TypeExpr::named("bool"),
                    "??" => TypeExpr::Union(vec![left, right]),
                    _ => operator(op, vec![left, right]),
                }
            }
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
            "await_expression" => {
                let inner = named_children(node)
                    .last()
                    .map(|n| self.visit(*n))
                    .unwrap_or(TypeExpr::Unknown);
                marker_with(AWAIT, vec![inner])
            }
            "declaration_expression" => {
                // `out var x`, `out T x`.
                let ty = match node.child_by_field_name("type") {
                    Some(t) if t.kind() != "implicit_type" && self.text(t) != "var" => self.ty(t),
                    _ => TypeExpr::Unknown,
                };
                if let Some(name) = node.child_by_field_name("name") {
                    let name = self.text(name).to_string();
                    self.bind(&name, ty.clone());
                }
                ty
            }
            "string_literal"
            | "verbatim_string_literal"
            | "raw_string_literal"
            | "interpolated_string_expression" => {
                self.visit_children(node);
                path_type(&["System", "String"])
            }
            "character_literal" => TypeExpr::named("char"),
            "integer_literal" => {
                let text = self.text(node).to_ascii_lowercase();
                if text.ends_with("ul") || text.ends_with("lu") {
                    TypeExpr::named("ulong")
                } else if text.ends_with('l') {
                    TypeExpr::named("long")
                } else if text.ends_with('u') {
                    TypeExpr::named("uint")
                } else {
                    marker(INT)
                }
            }
            "real_literal" => {
                let text = self.text(node).to_ascii_lowercase();
                if text.ends_with('f') {
                    TypeExpr::named("float")
                } else if text.ends_with('m') {
                    TypeExpr::named("decimal")
                } else {
                    TypeExpr::named("double")
                }
            }
            "boolean_literal" => TypeExpr::named("bool"),
            "null_literal" => marker(NULL),
            "typeof_expression" => marker_with(CLASS_LITERAL, Vec::new()),
            "default_expression" => node
                .child_by_field_name("type")
                .map(|t| self.ty(t))
                .unwrap_or(TypeExpr::Unknown),
            "array_creation_expression" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                self.visit_children(node);
                ty
            }
            "argument" => {
                let name = node.child_by_field_name("name").map(|n| n.id());
                named_children(node)
                    .into_iter()
                    .rev()
                    .find(|c| Some(c.id()) != name)
                    .map(|v| self.visit(v))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "switch_expression"
            | "tuple_expression"
            | "query_expression"
            | "with_expression"
            | "anonymous_object_creation_expression"
            | "implicit_array_creation_expression"
            | "stackalloc_expression"
            | "range_expression"
            | "throw_expression" => {
                self.visit_children(node);
                TypeExpr::Unknown
            }
            "switch_expression_arm" => {
                self.push_scope();
                for child in named_children(node) {
                    if child.kind().ends_with("pattern") {
                        self.pattern(child);
                    } else {
                        self.visit(child);
                    }
                }
                self.pop_scope();
                TypeExpr::Unknown
            }
            "arrow_expression_clause" => named_children(node)
                .first()
                .map(|e| self.visit(*e))
                .unwrap_or(TypeExpr::Unknown),
            _ => {
                self.visit_children(node);
                TypeExpr::Unknown
            }
        }
    }

    /// The name of an `identifier` or `generic_name`.
    fn simple_name(&self, node: Node) -> String {
        match node.kind() {
            "generic_name" => named_children(node)
                .into_iter()
                .find(|c| c.kind() == "identifier")
                .map(|c| self.text(c).to_string())
                .unwrap_or_default(),
            _ => self.text(node).to_string(),
        }
    }

    fn generic_args(&self, node: Node) -> Vec<TypeExpr> {
        if node.kind() != "generic_name" {
            return Vec::new();
        }
        named_children(node)
            .into_iter()
            .find(|c| c.kind() == "type_argument_list")
            .map(|list| self.type_arguments(list))
            .unwrap_or_default()
    }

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
            "member_access_expression" => {
                let (Some(object), Some(name)) = (
                    node.child_by_field_name("expression"),
                    node.child_by_field_name("name"),
                ) else {
                    return false;
                };
                if name.kind() != "identifier" || !self.dotted(object, out) {
                    return false;
                }
                out.push(self.text(name).to_string());
                true
            }
            "qualified_name" => {
                self.name_path(node, out);
                true
            }
            _ => false,
        }
    }

    fn member_access(&mut self, node: Node) -> TypeExpr {
        let mut path = Vec::new();
        if self.dotted(node, &mut path) {
            return self.path_value(path);
        }
        let Some(object) = node.child_by_field_name("expression") else {
            return TypeExpr::Unknown;
        };
        let Some(name) = node.child_by_field_name("name") else {
            return TypeExpr::Unknown;
        };
        let base = self.visit(object);
        TypeExpr::Field {
            base: Box::new(base),
            name: self.simple_name(name),
        }
    }

    fn arguments(&mut self, list: Node) -> Vec<TypeExpr> {
        let mut out = Vec::new();
        for arg in named_children(list) {
            if arg.kind() != "argument" {
                self.visit(arg);
                continue;
            }
            let ty = self.visit(arg);
            match arg.child_by_field_name("name") {
                Some(name) => out.push(TypeExpr::Field {
                    base: Box::new(ty),
                    name: format!("={}", self.text(name)),
                }),
                None => out.push(ty),
            }
        }
        out
    }

    fn invocation(&mut self, node: Node) -> TypeExpr {
        let Some(function) = node.child_by_field_name("function") else {
            self.visit_children(node);
            return TypeExpr::Unknown;
        };
        let (receiver, name_node, form, written) = match function.kind() {
            "identifier" | "generic_name" => {
                let name = self.simple_name(function);
                if name == "nameof" && function.kind() == "identifier" {
                    // `nameof(x)` names; it does not call.
                    return path_type(&["System", "String"]);
                }
                let receiver = if self.lookup(&name).is_some() {
                    marker(LOCAL)
                } else {
                    TypeExpr::Unknown
                };
                (receiver, function, CallForm::Free, None)
            }
            "member_access_expression" => {
                let Some(name) = function.child_by_field_name("name") else {
                    self.visit_children(node);
                    return TypeExpr::Unknown;
                };
                let object = function.child_by_field_name("expression");
                let receiver = object.map(|o| self.visit(o)).unwrap_or(TypeExpr::Unknown);
                let written = object.map(|o| receiver_text(self.text(o)));
                (receiver, name, CallForm::Method, written)
            }
            "member_binding_expression" => {
                let Some(name) = function.child_by_field_name("name") else {
                    self.visit_children(node);
                    return TypeExpr::Unknown;
                };
                let (receiver, text) = self
                    .bound
                    .last()
                    .cloned()
                    .unwrap_or((TypeExpr::Unknown, String::new()));
                (receiver, name, CallForm::Method, Some(format!("{text}?")))
            }
            // `a?.F()`, read as a call of `a?.F`.
            "conditional_access_expression"
                if named_children(function)
                    .last()
                    .is_some_and(|c| c.kind() == "member_binding_expression") =>
            {
                let condition = function.child_by_field_name("condition");
                let binding = named_children(function).last().copied();
                let Some(name) = binding.and_then(|b| b.child_by_field_name("name")) else {
                    self.visit_children(node);
                    return TypeExpr::Unknown;
                };
                let receiver = condition
                    .map(|c| self.visit(c))
                    .unwrap_or(TypeExpr::Unknown);
                let written = condition.map(|c| format!("{}?", receiver_text(self.text(c))));
                (receiver, name, CallForm::Method, written)
            }
            _ => {
                // A call of a value: a delegate, a lambda.
                self.visit(function);
                if let Some(args) = node.child_by_field_name("arguments") {
                    self.arguments(args);
                }
                return TypeExpr::Unknown;
            }
        };
        let name = self.simple_name(name_node);
        let type_args = self.generic_args(name_node);
        let args = node
            .child_by_field_name("arguments")
            .map(|a| self.arguments(a))
            .unwrap_or_default();
        let name_token = if name_node.kind() == "generic_name" {
            named_children(name_node)
                .into_iter()
                .find(|c| c.kind() == "identifier")
                .unwrap_or(name_node)
        } else {
            name_node
        };
        let callee_name = match &written {
            Some(r) => format!("{r}.{name}"),
            None => name.clone(),
        };
        let arg_count = args.len() as u32;
        let row = call_row(receiver, args, type_args);
        self.push_call(name_token, callee_name, form, written, &row, arg_count);
        call_value(form, &name, &row)
    }

    fn object_creation(&mut self, node: Node) -> TypeExpr {
        let Some(type_node) = node.child_by_field_name("type") else {
            self.visit_children(node);
            return TypeExpr::Unknown;
        };
        let ty = self.ty(type_node);
        let args = node
            .child_by_field_name("arguments")
            .map(|a| self.arguments(a))
            .unwrap_or_default();
        if let Some(initializer) = node.child_by_field_name("initializer") {
            self.visit(initializer);
        }
        let name_node = last_identifier(type_node);
        let path = match &ty {
            TypeExpr::Named { path, .. } => path.join("."),
            _ => self.text(type_node).to_string(),
        };
        let arg_count = args.len() as u32;
        let row = call_row(ty.clone(), args, Vec::new());
        if let Some(name_node) = name_node {
            if matches!(ty, TypeExpr::Named { .. }) {
                self.push_call(name_node, path, CallForm::New, None, &row, arg_count);
            }
        }
        ty
    }

    fn lambda(&mut self, node: Node) -> TypeExpr {
        self.push_scope();
        let mut arity = 0;
        if let Some(params) = node.child_by_field_name("parameters") {
            match params.kind() {
                "implicit_parameter" | "identifier" => {
                    arity = 1;
                    let name = self.text(params).to_string();
                    self.bind(&name, TypeExpr::Unknown);
                }
                _ => {
                    // Untyped parameters say nothing of their type.
                    for param in named_children(params) {
                        if param.kind() == "parameter" {
                            arity += 1;
                            let ty = param
                                .child_by_field_name("type")
                                .map(|t| self.ty(t))
                                .unwrap_or(TypeExpr::Unknown);
                            if let Some(name) = param.child_by_field_name("name") {
                                let name = self.text(name).to_string();
                                self.bind(&name, ty);
                            }
                        }
                    }
                }
            }
        } else {
            for child in named_children(node) {
                if child.kind() == "parameter_list" {
                    arity = self.parameters(child, true).len();
                }
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        } else {
            for child in named_children(node) {
                if child.kind() == "block" {
                    self.visit(child);
                }
            }
        }
        self.pop_scope();
        if node.kind() == "anonymous_method_expression" {
            marker(METHOD_REF)
        } else {
            marker_with(LAMBDA, vec![TypeExpr::Unknown; arity])
        }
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
            .unwrap_or_else(|| "<namespace>".to_string());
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
            module: self.ns.clone(),
            arg_count: Some(arg_count),
        });
    }
}

/// The identifier naming the class in `new A.B.C<T>()`.
fn last_identifier(node: Node) -> Option<Node> {
    match node.kind() {
        "identifier" => Some(node),
        "generic_name" => {
            let mut cursor = node.walk();
            let found = node
                .named_children(&mut cursor)
                .find(|c| c.kind() == "identifier");
            found
        }
        "qualified_name" | "alias_qualified_name" => {
            node.child_by_field_name("name").and_then(last_identifier)
        }
        "nullable_type" => node.child_by_field_name("type").and_then(last_identifier),
        _ => None,
    }
}
