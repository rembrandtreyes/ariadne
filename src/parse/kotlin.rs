//! Kotlin parser.
//!
//! Extracts packages, imports, declarations and calls. For every call it
//! keeps what the resolver needs to decide it: the receiver's type as far as
//! syntax tells it, the types of the arguments, explicit type arguments and
//! the lambdas the call is written inside. Nothing is resolved here;
//! `crate::resolve::kotlin` evaluates these facts against the whole index.
//!
//! # What a call row carries
//!
//! `ParsedCall::receiver_type` holds a tuple of four parts:
//!
//! 1. the receiver: the type of the expression before the dot. For a bare
//!    name it says what the name is bound to locally: nothing
//!    (`TypeExpr::Unknown`), a function declared in an enclosing body
//!    (`Item ["#fn"]`), or a value (`Deref(type of the value)`);
//! 2. the arguments, in order: the type of each. A named argument is
//!    `Field { base, name: "=name" }`, a spread one `Deref`, a lambda
//!    `Named ["#lambda"]`, and a lambda after the parentheses
//!    `Named ["#trailing"]`; a lambda's first type argument is the type of
//!    its last expression;
//! 3. the explicit type arguments (`f<T>()`);
//! 4. the lambdas around the call, innermost first: each is
//!    `Bound [Call …]`, the call the lambda is passed to. Its `qualifier`
//!    says which argument the lambda is (`#trailing`, an index or `=name`),
//!    how many definitions (`#d2`) and how many lambdas (`#l1`) enclosed
//!    that call.
//!
//! The value of a call expression is `TypeExpr::Call` whose `receiver` is
//! the first three parts.
//!
//! # Types of local names
//!
//! Parameters, `val`s and `var`s are replaced by the description of their
//! type where they are used. A description written in an outer definition
//! or outside a lambda is wrapped as `Field { base, name: "#ctx:<up>:<keep>" }`:
//! evaluate `base` as seen from the definition `up` levels out, inside only
//! the outermost `keep` lambdas. The parameter `i` of a lambda is
//! `TupleElem { base: Bound [Call …], index: i }`. A value narrowed by an
//! `is` check is `Bound [narrowed, declared]`.
//!
//! Other markers: `Named ["?", T]` is `T?`, `Named ["->", R, P…]` a function
//! type (`["->", "this"]` when the first argument after `R` is its
//! receiver), `Named ["#this"]`, `Named ["#super"]`, `Named ["#null"]`,
//! `Named ["#int"]` an integer literal, and `Named ["kotlin", "String"]`
//! and the like the types of other literals.
//!
//! # Declarations
//!
//! A function's `facts.params` are `Field { base: type, name }`, the name
//! prefixed with `*` for `vararg` and `=` when it has a default value;
//! `facts.owner` is the receiver type of an extension. A class's
//! `facts.params` are those of its primary constructor. Decorators hold the
//! modifiers and annotation names as written, and `object`, `companion`,
//! `enum_entry` and `anonymous` for those kinds of declaration.
//!
//! The package is a `ParsedBinding` of kind `Module` with an empty name; an
//! import is an `Item` (or a `Glob` for `.*`).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use tree_sitter::Node;

use crate::parse::types::{
    BindingKind, CallForm, HeritageKind, Language, ParseResult, ParsedBinding, ParsedCall,
    ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind, TypeExpr,
};
use crate::parse::LanguageParser;

/// `this`, as a type description.
pub const THIS: &str = "#this";
/// `super`, as a type description.
pub const SUPER: &str = "#super";
/// The `null` literal.
pub const NULL: &str = "#null";
/// An integer literal without a suffix.
pub const INT: &str = "#int";
/// A lambda, anonymous function or callable reference passed as a value.
pub const LAMBDA: &str = "#lambda";
/// A lambda written after the parentheses of a call.
pub const TRAILING: &str = "#trailing";
/// A bare name bound to a function declared in an enclosing body.
pub const LOCAL_FN: &str = "#fn";
/// `T?`.
pub const NULLABLE: &str = "?";
/// A value known not to be null after a check: its one argument is the
/// type it was declared with.
pub const NON_NULL: &str = "#nonnull";
/// A function type.
pub const FUNCTION: &str = "->";
/// Name of the pseudo call that owns a lambda written where a function
/// type is declared (`val f: (A) -> B = { … }`): the type is its facts.
pub const TYPED: &str = "#typed";
/// `*` among type arguments: some type, not said which.
pub const STAR: &str = "*";
/// Prefix of the decorator a class carries when its primary constructor is
/// `private` or `protected`: the modifier follows.
pub const CONSTRUCTOR: &str = "constructor:";
/// Prefix of the context wrapper's field name.
pub const CONTEXT: &str = "#ctx:";
/// Name of the symbol of an object expression.
pub const ANONYMOUS_OBJECT: &str = "<object>";
/// Target of the binding that names a declaration the grammar could not
/// read.
pub const UNREAD: &str = "#unparsed";

/// How deep a call row's facts may nest.
const MAX_FACTS_DEPTH: usize = 48;
/// How deep the description of one argument or local may nest.
const MAX_VALUE_DEPTH: usize = 24;

pub struct KotlinParser;

impl Default for KotlinParser {
    fn default() -> Self {
        Self::new()
    }
}

impl KotlinParser {
    pub fn new() -> Self {
        Self
    }
}

impl LanguageParser for KotlinParser {
    fn language(&self) -> Language {
        Language::Kotlin
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_kotlin_ng::LANGUAGE.into())?;
        let mut tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;
        if tree.root_node().has_error() {
            // The grammar cannot read some layouts and names, and then
            // loses the rest of the file. Try the same text with one byte
            // changed at each such place. No rewrite moves a byte, and
            // names are read from the original text.
            let mut errors = crate::parse::count_syntax_errors(tree.root_node());
            let mut text = Cow::Borrowed(source);
            for repair in [Repair::Constructors, Repair::Braces, Repair::ModifierNames] {
                if errors == 0 {
                    break;
                }
                let Some(repaired) = repair_text(&text, repair) else {
                    continue;
                };
                let Some(second) = parser.parse(&repaired, None) else {
                    continue;
                };
                let count = crate::parse::count_syntax_errors(second.root_node());
                if count < errors {
                    errors = count;
                    tree = second;
                    text = Cow::Owned(repaired);
                }
            }
        }
        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut walker = Walker {
            src: source,
            lines: line_starts(source),
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            defs: Vec::new(),
            scopes: vec![Scope::default()],
            floor: 0,
            lambdas: Vec::new(),
            transparent: HashSet::new(),
            taken: HashSet::new(),
        };
        walker.file(root);
        if walker.out.syntax_error_count > 0 {
            walker.unread_text(root);
        }
        Ok(walker.out)
    }
}

/// Byte offset of the start of every line.
fn line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        source
            .bytes()
            .enumerate()
            .filter(|(_, b)| *b == b'\n')
            .map(|(i, _)| i + 1),
    );
    starts
}

/// A way of rewriting a file the grammar cannot read.
#[derive(Clone, Copy, PartialEq)]
enum Repair {
    /// The grammar ends a nested class at a line break before its primary
    /// constructor (`class A\n  private constructor(…)`): that line break
    /// becomes a space.
    Constructors,
    /// The grammar wants a line break after the last member of a class
    /// body (`class A { val x = 1 }`): the space before a closing brace
    /// becomes one.
    Braces,
    /// The grammar takes `open`, `internal` and the like for modifiers
    /// where a statement starts with them as names (`open().use { … }`):
    /// the first letter of such a name becomes `_`.
    ModifierNames,
}

/// Words that are modifiers before a declaration and names anywhere else.
const MODIFIER_WORDS: &[&str] = &[
    "open",
    "final",
    "abstract",
    "sealed",
    "inline",
    "infix",
    "external",
    "internal",
    "suspend",
    "tailrec",
    "override",
    "lateinit",
    "vararg",
    "noinline",
    "crossinline",
    "public",
    "private",
    "protected",
];

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// The source rewritten for one kind of repair, byte for byte as long as
/// the original. `None` when nothing changes.
fn repair_text(source: &str, repair: Repair) -> Option<String> {
    let mut bytes = source.as_bytes().to_vec();
    let mut changed = false;
    let mut previous: Option<(usize, &str)> = None;
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        let text = line.as_bytes();
        match repair {
            Repair::Constructors => {
                if let Some((end, header)) = previous.filter(|_| !trimmed.is_empty()) {
                    if starts_primary_constructor(trimmed) && is_open_class_header(header) {
                        for byte in &mut bytes[end..offset] {
                            if *byte == b'\n' || *byte == b'\r' {
                                *byte = b' ';
                                changed = true;
                            }
                        }
                    }
                }
            }
            Repair::Braces => {
                let mut in_string = false;
                for i in 0..text.len() {
                    match text[i] {
                        b'"' if i == 0 || text[i - 1] != b'\\' => in_string = !in_string,
                        b'/' if !in_string && text.get(i + 1) == Some(&b'/') => break,
                        b' ' if !in_string && text.get(i + 1) == Some(&b'}') => {
                            bytes[offset + i] = b'\n';
                            changed = true;
                        }
                        _ => {}
                    }
                }
            }
            Repair::ModifierNames => {
                let mut i = 0;
                while i < text.len() {
                    if !is_name_byte(text[i]) || (i > 0 && is_name_byte(text[i - 1])) {
                        i += 1;
                        continue;
                    }
                    let end = (i..text.len())
                        .find(|&j| !is_name_byte(text[j]))
                        .unwrap_or(text.len());
                    let word = line.get(i..end).unwrap_or_default();
                    // A modifier is followed by the next word of the
                    // declaration; a name by anything else.
                    let next = text[end..]
                        .iter()
                        .copied()
                        .find(|b| !matches!(b, b' ' | b'\t'));
                    let used_as_name = matches!(
                        next,
                        Some(
                            b'(' | b'.'
                                | b'['
                                | b'='
                                | b'?'
                                | b'!'
                                | b')'
                                | b','
                                | b';'
                                | b'}'
                                | b'+'
                                | b'-'
                                | b'*'
                                | b'/'
                                | b'%'
                        )
                    );
                    if used_as_name && MODIFIER_WORDS.contains(&word) {
                        bytes[offset + i] = b'_';
                        changed = true;
                    }
                    i = end;
                }
            }
        }
        if !trimmed.is_empty() {
            previous = Some((offset + line.trim_end().len(), trimmed));
        }
        offset += line.len();
    }
    if !changed {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// `private constructor(`, `@Inject constructor(`, `constructor(`.
fn starts_primary_constructor(line: &str) -> bool {
    let mut rest = line;
    loop {
        rest = rest.trim_start();
        let word_end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '@' || c == '.'))
            .unwrap_or(rest.len());
        let word = &rest[..word_end];
        match word {
            "constructor" => return rest[word_end..].trim_start().starts_with('('),
            "private" | "protected" | "internal" | "public" => rest = &rest[word_end..],
            _ if word.starts_with('@') && !rest[word_end..].starts_with('(') => {
                rest = &rest[word_end..]
            }
            _ => return false,
        }
    }
}

/// A line that declares a class and stops after its name or type parameters.
fn is_open_class_header(line: &str) -> bool {
    let declares = line
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| word == "class");
    let last = line.chars().next_back().unwrap_or(' ');
    declares
        && !line.starts_with("//")
        && !line.starts_with('*')
        && (last.is_alphanumeric() || matches!(last, '_' | '>' | '`'))
}

#[derive(Clone, Copy, PartialEq)]
enum DefKind {
    /// A class, interface, object, enum entry or object expression.
    Type,
    /// A function, constructor or initializer block.
    Function,
    /// A property with its initializer and accessors.
    Property,
}

#[derive(Clone, Copy)]
struct Def {
    index: usize,
    kind: DefKind,
}

#[derive(Clone)]
enum Local {
    /// A parameter, `val` or `var`.
    Value(TypeExpr),
    /// A function declared in an enclosing body.
    Function,
}

#[derive(Clone)]
struct Binding {
    local: Local,
    /// How many definitions and lambdas enclosed the declaration.
    defs: usize,
    lambdas: usize,
}

#[derive(Default)]
struct Scope {
    names: HashMap<String, Binding>,
    /// Constructor parameters: visible in initializers, not in members.
    header: bool,
    /// The outermost scope of a function, accessor or constructor body.
    function_root: bool,
    /// How many narrowings of `this` the scope put among the lambdas.
    narrowed_this: usize,
}

/// One declared parameter.
struct Param {
    name: String,
    ty: TypeExpr,
    has_default: bool,
    vararg: bool,
}

impl Param {
    fn fact(&self) -> TypeExpr {
        let flag = if self.vararg {
            "*"
        } else if self.has_default {
            "="
        } else {
            ""
        };
        TypeExpr::Field {
            base: Box::new(self.ty.clone()),
            name: format!("{flag}{}", self.name),
        }
    }

    /// The type the parameter has inside the body.
    fn local(&self) -> TypeExpr {
        if self.vararg {
            TypeExpr::Named {
                path: vec!["kotlin".to_string(), "Array".to_string()],
                args: vec![self.ty.clone()],
            }
        } else {
            self.ty.clone()
        }
    }
}

/// The pieces of a call, however the grammar nested them.
struct CallParts<'t> {
    callee: Node<'t>,
    /// The operator expression the grammar put the callee at the end of
    /// (`x + f` for `x + f<T>(y)`).
    around: Option<Node<'t>>,
    type_args: Vec<TypeExpr>,
    /// A `value_arguments` node.
    args: Option<Node<'t>>,
    /// The one argument of a call the grammar read as a comparison.
    single_arg: Option<Node<'t>>,
    /// A lambda after the parentheses.
    lambda: Option<Node<'t>>,
}

struct Walker<'a> {
    src: &'a str,
    lines: Vec<usize>,
    out: ParseResult,
    /// Enclosing definitions, innermost last.
    defs: Vec<Def>,
    scopes: Vec<Scope>,
    /// Scopes below this index belong to code outside the current class.
    floor: usize,
    /// Lambdas passed to calls around the current position, outermost first.
    lambdas: Vec<TypeExpr>,
    /// Prefix operators being applied after the calls that follow them.
    transparent: HashSet<usize>,
    /// Callees the grammar attached to an operator before them, read apart
    /// from it.
    taken: HashSet<usize>,
}

fn marker(name: &str) -> TypeExpr {
    TypeExpr::Named {
        path: vec![name.to_string()],
        args: Vec::new(),
    }
}

fn kotlin_type(name: &str) -> TypeExpr {
    TypeExpr::Named {
        path: vec!["kotlin".to_string(), name.to_string()],
        args: Vec::new(),
    }
}

fn nullable(inner: TypeExpr) -> TypeExpr {
    match &inner {
        TypeExpr::Unknown => TypeExpr::Unknown,
        TypeExpr::Named { path, .. } if path.len() == 1 && path[0] == NULLABLE => inner,
        _ => TypeExpr::Named {
            path: vec![NULLABLE.to_string()],
            args: vec![inner],
        },
    }
}

fn is_type_kind(kind: &str) -> bool {
    matches!(
        kind,
        "user_type"
            | "nullable_type"
            | "function_type"
            | "non_nullable_type"
            | "parenthesized_type"
    )
}

fn is_comment(node: Node) -> bool {
    matches!(node.kind(), "line_comment" | "block_comment")
}

/// Does evaluating the description depend on where it is evaluated?
fn needs_context(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Unknown => false,
        TypeExpr::Named { path, args } => {
            path.first().is_some_and(|p| p == THIS || p == SUPER) || args.iter().any(needs_context)
        }
        TypeExpr::Tuple(items) | TypeExpr::Union(items) => items.iter().any(needs_context),
        _ => true,
    }
}

fn union_of(mut members: Vec<TypeExpr>) -> TypeExpr {
    members.retain(|m| !is_nothing(m));
    members.dedup();
    match members.len() {
        0 => TypeExpr::Unknown,
        1 => members.remove(0),
        _ => TypeExpr::Union(members),
    }
}

/// The type of `return` and `throw`.
fn nothing() -> TypeExpr {
    kotlin_type("Nothing")
}

fn is_nothing(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named { path, .. } if path.len() == 2 && path[0] == "kotlin" && path[1] == "Nothing")
}

fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect()
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        self.src.get(node.byte_range()).unwrap_or_default()
    }

    /// 1-based line and 0-based column of a byte offset.
    fn position(&self, byte: usize) -> (u32, u32) {
        let row = match self.lines.binary_search(&byte) {
            Ok(row) => row,
            Err(next) => next.saturating_sub(1),
        };
        (row as u32 + 1, (byte - self.lines[row]) as u32)
    }

    fn named<'t>(&self, node: Node<'t>) -> Vec<Node<'t>> {
        let mut cursor = node.walk();
        node.named_children(&mut cursor)
            .filter(|c| !is_comment(*c))
            .collect()
    }

    fn child_of_kind<'t>(&self, node: Node<'t>, kind: &str) -> Option<Node<'t>> {
        let mut cursor = node.walk();
        let found = node.named_children(&mut cursor).find(|c| c.kind() == kind);
        found
    }

    fn has_token(&self, node: Node, token: &str) -> bool {
        let mut cursor = node.walk();
        let found = node
            .children(&mut cursor)
            .any(|c| !c.is_named() && c.kind() == token);
        found
    }

    /// The operator of a binary expression or a navigation: its unnamed child.
    fn operator(&self, node: Node) -> &'a str {
        if let Some(op) = node.child_by_field_name("operator") {
            return self.text(op);
        }
        let mut cursor = node.walk();
        let found = node
            .children(&mut cursor)
            .find(|c| !c.is_named() && !matches!(c.kind(), "(" | ")"))
            .map(|c| self.text(c));
        found.unwrap_or_default()
    }

    fn in_body(&self) -> bool {
        matches!(
            self.defs.last(),
            Some(Def {
                kind: DefKind::Function | DefKind::Property,
                ..
            })
        )
    }

    fn qualified(&self, name: &str) -> (String, Option<String>) {
        match self.defs.last() {
            Some(def) => {
                let parent = self.out.symbols[def.index].qualified_name.clone();
                (format!("{parent}.{name}"), Some(parent))
            }
            None => (name.to_string(), None),
        }
    }

    // ------------------------------------------------------------------
    // Scopes
    // ------------------------------------------------------------------

    fn push_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            if let Some(scope) = self.scopes.pop() {
                let kept = self.lambdas.len().saturating_sub(scope.narrowed_this);
                self.lambdas.truncate(kept);
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        let mut crossed_function = false;
        for scope in self.scopes[self.floor..].iter().rev() {
            if !(scope.header && crossed_function) {
                if let Some(binding) = scope.names.get(name) {
                    return Some(binding);
                }
            }
            crossed_function |= scope.function_root;
        }
        None
    }

    fn bind(&mut self, name: &str, local: Local) {
        let binding = Binding {
            local,
            defs: self.defs.len(),
            lambdas: self.lambdas.len(),
        };
        if let Some(scope) = self.scopes.last_mut() {
            scope.names.insert(name.to_string(), binding);
        }
    }

    fn bind_value(&mut self, name: &str, ty: TypeExpr) {
        let ty = if ty.depth() > MAX_VALUE_DEPTH {
            TypeExpr::Unknown
        } else {
            ty
        };
        self.bind(name, Local::Value(ty));
    }

    /// The type of a local where it is used now.
    fn local_type(&self, binding: &Binding, ty: &TypeExpr) -> TypeExpr {
        let up = self.defs.len().saturating_sub(binding.defs);
        if (up > 0 || self.lambdas.len() > binding.lambdas) && needs_context(ty) {
            TypeExpr::Field {
                base: Box::new(ty.clone()),
                name: format!("{CONTEXT}{up}:{}", binding.lambdas),
            }
        } else {
            ty.clone()
        }
    }

    /// What a bare name refers to: a local, or a name for the resolver.
    fn name_type(&self, name: &str) -> TypeExpr {
        match name {
            "null" => return marker(NULL),
            "true" | "false" => return kotlin_type("Boolean"),
            _ => {}
        }
        match self.lookup(name) {
            Some(binding) => match &binding.local {
                Local::Value(ty) => self.local_type(binding, ty),
                Local::Function => marker(LAMBDA),
            },
            None => TypeExpr::Item {
                path: vec![name.to_string()],
            },
        }
    }

    // ------------------------------------------------------------------
    // Types
    // ------------------------------------------------------------------

    fn ty(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "user_type" => {
                let mut path = Vec::new();
                let mut args = Vec::new();
                for child in self.named(node) {
                    match child.kind() {
                        "identifier" => {
                            path.push(self.text(child).to_string());
                            args.clear();
                        }
                        "type_arguments" => {
                            args = self
                                .named(child)
                                .into_iter()
                                .map(|projection| self.ty(projection))
                                .collect();
                        }
                        _ => {}
                    }
                }
                if path.is_empty() {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::Named { path, args }
                }
            }
            "type_projection" => self
                .named(node)
                .into_iter()
                .find(|c| is_type_kind(c.kind()))
                .map(|c| self.ty(c))
                .unwrap_or_else(|| {
                    if self.text(node).trim() == STAR {
                        marker(STAR)
                    } else {
                        TypeExpr::Unknown
                    }
                }),
            "nullable_type" => self
                .named(node)
                .into_iter()
                .find(|c| is_type_kind(c.kind()))
                .map(|c| nullable(self.ty(c)))
                .unwrap_or(TypeExpr::Unknown),
            "parenthesized_type" | "non_nullable_type" => self
                .named(node)
                .into_iter()
                .find(|c| is_type_kind(c.kind()))
                .map(|c| self.ty(c))
                .unwrap_or(TypeExpr::Unknown),
            "function_type" => {
                let mut receiver = None;
                let mut params = Vec::new();
                let mut result = TypeExpr::Unknown;
                let mut seen_params = false;
                for child in self.named(node) {
                    match child.kind() {
                        "function_type_parameters" => {
                            seen_params = true;
                            for param in self.named(child) {
                                if param.kind() == "parameter" {
                                    let ty = self
                                        .named(param)
                                        .into_iter()
                                        .find(|c| is_type_kind(c.kind()))
                                        .map(|c| self.ty(c))
                                        .unwrap_or(TypeExpr::Unknown);
                                    params.push(ty);
                                } else if is_type_kind(param.kind()) {
                                    params.push(self.ty(param));
                                }
                            }
                        }
                        kind if is_type_kind(kind) => {
                            if seen_params {
                                result = self.ty(child);
                            } else {
                                receiver = Some(self.ty(child));
                            }
                        }
                        _ => {}
                    }
                }
                let mut path = vec![FUNCTION.to_string()];
                let mut args = vec![result];
                if let Some(receiver) = receiver {
                    path.push("this".to_string());
                    args.push(receiver);
                }
                args.extend(params);
                TypeExpr::Named { path, args }
            }
            _ => TypeExpr::Unknown,
        }
    }

    /// An expression the grammar read where a type was written (`f<a.B>(x)`).
    fn expression_as_type(&self, node: Node) -> Option<TypeExpr> {
        let mut path = Vec::new();
        self.dotted(node, &mut path).then_some(TypeExpr::Named {
            path,
            args: Vec::new(),
        })
    }

    /// Collect `a.b.c` into `out`; false when the expression is anything else.
    fn dotted(&self, node: Node, out: &mut Vec<String>) -> bool {
        match node.kind() {
            "identifier" => {
                out.push(self.text(node).to_string());
                true
            }
            "navigation_expression" if self.operator(node) == "." => {
                let children = self.named(node);
                match children.as_slice() {
                    [base, name] if name.kind() == "identifier" => {
                        if !self.dotted(*base, out) {
                            return false;
                        }
                        out.push(self.text(*name).to_string());
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// `<T : Bound, U>` and `where T : Other`.
    fn type_params(&self, node: Node) -> Vec<(String, Vec<TypeExpr>)> {
        let mut out: Vec<(String, Vec<TypeExpr>)> = Vec::new();
        if let Some(params) = self.child_of_kind(node, "type_parameters") {
            for param in self.named(params) {
                if param.kind() != "type_parameter" {
                    continue;
                }
                let mut name = None;
                let mut bounds = Vec::new();
                for child in self.named(param) {
                    if child.kind() == "identifier" {
                        name = Some(self.text(child).to_string());
                    } else if is_type_kind(child.kind()) {
                        bounds.push(self.ty(child));
                    }
                }
                if let Some(name) = name {
                    out.push((name, bounds));
                }
            }
        }
        if let Some(constraints) = self.child_of_kind(node, "type_constraints") {
            for constraint in self.named(constraints) {
                let parts = self.named(constraint);
                let (Some(name), Some(bound)) = (
                    parts.iter().find(|c| c.kind() == "identifier"),
                    parts.iter().find(|c| is_type_kind(c.kind())),
                ) else {
                    continue;
                };
                let name = self.text(*name);
                if let Some(entry) = out.iter_mut().find(|(n, _)| n == name) {
                    entry.1.push(self.ty(*bound));
                }
            }
        }
        out
    }

    // ------------------------------------------------------------------
    // Declarations
    // ------------------------------------------------------------------

    /// Modifiers and annotation names, as written.
    fn modifiers(&self, node: Node) -> Vec<String> {
        let mut out = Vec::new();
        let Some(modifiers) = self.child_of_kind(node, "modifiers") else {
            return out;
        };
        for modifier in self.named(modifiers) {
            if modifier.kind() == "annotation" {
                let text = self.text(modifier).trim_start_matches('@');
                let name = text
                    .split(|c: char| c == '(' || c.is_whitespace())
                    .next()
                    .unwrap_or_default();
                let name = name.rsplit(':').next().unwrap_or(name);
                if !name.is_empty() {
                    out.push(name.to_string());
                }
            } else {
                out.push(self.text(modifier).to_string());
            }
        }
        out
    }

    /// The declaration up to its body, on one line.
    fn signature(&self, node: Node) -> String {
        let mut end = node.end_byte();
        let mut start = node.start_byte();
        for child in self.named(node) {
            match child.kind() {
                "class_body" | "enum_class_body" | "function_body" | "block" | "getter"
                | "setter" => {
                    end = end.min(child.start_byte());
                }
                "modifiers" => {
                    // Annotations are not part of the signature.
                    let mut cursor = child.walk();
                    for modifier in child.named_children(&mut cursor) {
                        if modifier.kind() == "annotation" {
                            start = start.max(modifier.end_byte());
                        }
                    }
                }
                _ => {}
            }
        }
        let text = self.src.get(start..end.max(start)).unwrap_or_default();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        truncate(text.trim_end_matches('=').trim_end(), 200)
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
        let private = decorators.iter().any(|d| d == "private");
        let last_byte = node.end_byte().saturating_sub(1).max(node.start_byte());
        let index = self.out.symbols.len();
        self.out.symbols.push(ParsedSymbol {
            name: name.to_string(),
            qualified_name,
            kind,
            line_start: self.position(node.start_byte()).0,
            line_end: self.position(last_byte).0,
            is_exported: !private && !self.in_body(),
            signature: self.signature(node),
            decorators,
            parent_name,
            parent_index: self.defs.last().map(|d| d.index),
            facts,
        });
        index
    }

    fn file(&mut self, root: Node) {
        for child in self.named(root) {
            match child.kind() {
                "package_header" => {
                    let mut target = Vec::new();
                    if let Some(path) = self.child_of_kind(child, "qualified_identifier") {
                        target = self
                            .named(path)
                            .into_iter()
                            .map(|segment| self.text(segment).to_string())
                            .collect();
                    }
                    self.out.bindings.push(ParsedBinding {
                        module: Vec::new(),
                        name: String::new(),
                        target,
                        kind: BindingKind::Module,
                        is_public: false,
                    });
                }
                "import" => self.import(child),
                "file_annotation" => {}
                _ => self.statement(child),
            }
        }
    }

    fn import(&mut self, node: Node) {
        let Some(path) = self.child_of_kind(node, "qualified_identifier") else {
            return;
        };
        let target: Vec<String> = self
            .named(path)
            .into_iter()
            .map(|segment| self.text(segment).to_string())
            .collect();
        let Some(last) = target.last().cloned() else {
            return;
        };
        let glob = self.has_token(node, "*");
        let alias = self
            .named(node)
            .into_iter()
            .find(|c| c.kind() == "identifier")
            .map(|c| self.text(c).to_string());
        let line = self.position(node.start_byte()).0;
        if glob {
            self.out.imports.push(ParsedImport {
                imported_name: "*".to_string(),
                module_path: target.join("."),
                line,
                is_external: true,
                original_name: None,
                kind: crate::parse::types::ImportKind::Named,
            });
            self.out.bindings.push(ParsedBinding {
                module: Vec::new(),
                name: String::new(),
                target,
                kind: BindingKind::Glob,
                is_public: false,
            });
            return;
        }
        self.out.imports.push(ParsedImport {
            imported_name: alias.clone().unwrap_or_else(|| last.clone()),
            module_path: target.join("."),
            line,
            is_external: true,
            original_name: alias.as_ref().map(|_| last.clone()),
            kind: crate::parse::types::ImportKind::Named,
        });
        self.out.bindings.push(ParsedBinding {
            module: Vec::new(),
            name: alias.unwrap_or(last),
            target,
            kind: BindingKind::Item,
            is_public: false,
        });
    }

    /// Parameters of a function or constructor, bound in the current
    /// scope as they are read.
    fn parameters(&mut self, list: Node) -> Vec<Param> {
        let mut out: Vec<Param> = Vec::new();
        let mut vararg = false;
        let mut after_equals = false;
        let mut cursor = list.walk();
        let children: Vec<Node> = list.children(&mut cursor).collect();
        for child in children {
            if !child.is_named() {
                after_equals = child.kind() == "=";
                continue;
            }
            if is_comment(child) {
                continue;
            }
            match child.kind() {
                "parameter_modifiers" => {
                    vararg = self.text(child).split_whitespace().any(|w| w == "vararg");
                }
                "parameter" => {
                    let (name, ty) = self.variable(child);
                    if let Some(name) = name {
                        let param = Param {
                            name,
                            ty: ty.unwrap_or(TypeExpr::Unknown),
                            has_default: false,
                            vararg,
                        };
                        self.bind_value(&param.name, param.local());
                        out.push(param);
                    }
                    vararg = false;
                }
                _ if after_equals => {
                    // A default value.
                    if let Some(last) = out.last_mut() {
                        last.has_default = true;
                    }
                    let declared = out.last().map(|p| p.ty.clone());
                    self.typed_value(child, declared.as_ref());
                }
                _ => {}
            }
            after_equals = false;
        }
        out
    }

    fn supertypes(&mut self, node: Node, child_index: usize, child_name: &str) -> Vec<TypeExpr> {
        let mut parents = Vec::new();
        let Some(specifiers) = self.child_of_kind(node, "delegation_specifiers") else {
            return parents;
        };
        for specifier in self.named(specifiers) {
            for part in self.named(specifier) {
                let (parent, kind) = match part.kind() {
                    "constructor_invocation" => {
                        let mut parent = TypeExpr::Unknown;
                        for piece in self.named(part) {
                            if is_type_kind(piece.kind()) {
                                parent = self.ty(piece);
                            } else if piece.kind() == "value_arguments" {
                                // Arguments of the superclass constructor.
                                self.walk_arguments(piece);
                            }
                        }
                        (parent, HeritageKind::Extends)
                    }
                    "explicit_delegation" => {
                        let mut parent = TypeExpr::Unknown;
                        for piece in self.named(part) {
                            if is_type_kind(piece.kind()) && parent.is_unknown() {
                                parent = self.ty(piece);
                            } else {
                                self.expr(piece);
                            }
                        }
                        (parent, HeritageKind::Implements)
                    }
                    kind if is_type_kind(kind) => (self.ty(part), HeritageKind::Implements),
                    _ => continue,
                };
                if parent.is_unknown() {
                    continue;
                }
                parents.push(parent.clone());
                self.out.heritage.push(ParsedHeritage {
                    module: Vec::new(),
                    child: TypeExpr::named(child_name),
                    child_index: Some(child_index),
                    parent,
                    kind,
                    type_params: Vec::new(),
                    assoc_types: Vec::new(),
                });
            }
        }
        parents
    }

    fn walk_arguments(&mut self, args: Node) {
        for arg in self.named(args) {
            if let Some(value) = self.named(arg).into_iter().next_back() {
                self.expr(value);
            }
        }
    }

    /// A class, interface, object, companion object or enum class.
    fn class(&mut self, node: Node) {
        let mut decorators = self.modifiers(node);
        let (name, kind) = match node.kind() {
            "companion_object" => {
                decorators.push("companion".to_string());
                decorators.push("object".to_string());
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n))
                    .unwrap_or("Companion");
                (name.to_string(), SymbolKind::Class)
            }
            "object_declaration" => {
                decorators.push("object".to_string());
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                (self.text(name).to_string(), SymbolKind::Class)
            }
            _ => {
                let Some(name) = node.child_by_field_name("name") else {
                    return;
                };
                let kind = if self.has_token(node, "interface") {
                    if self.has_token(node, "fun") {
                        decorators.push("fun".to_string());
                    }
                    SymbolKind::Interface
                } else if decorators.iter().any(|d| d == "enum") {
                    SymbolKind::Enum
                } else {
                    SymbolKind::Class
                };
                (self.text(name).to_string(), kind)
            }
        };
        // Who may call the primary constructor.
        if let Some(constructor) = self.child_of_kind(node, "primary_constructor") {
            for modifier in self.modifiers(constructor) {
                if matches!(modifier.as_str(), "private" | "protected") {
                    decorators.push(format!("{CONSTRUCTOR}{modifier}"));
                }
            }
        }
        let local = self.in_body();
        let facts = SymbolFacts {
            type_params: self.type_params(node),
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, kind, decorators, facts);
        let saved_floor = self.floor;
        if !local {
            // A class that is not written inside a body sees no locals.
            self.floor = self.scopes.len();
        }
        self.defs.push(Def {
            index,
            kind: DefKind::Type,
        });
        self.scopes.push(Scope {
            header: true,
            ..Scope::default()
        });
        if let Some(constructor) = self.child_of_kind(node, "primary_constructor") {
            if let Some(list) = self.child_of_kind(constructor, "class_parameters") {
                self.primary_constructor(list, index);
            }
        }
        self.supertypes(node, index, &name);
        if let Some(body) = self
            .child_of_kind(node, "class_body")
            .or_else(|| self.child_of_kind(node, "enum_class_body"))
        {
            self.class_body(body, index, &name);
        }
        self.pop_scope();
        self.defs.pop();
        self.floor = saved_floor;
    }

    /// Parameters of the primary constructor: each is visible in
    /// initializers, and those written `val` or `var` are properties.
    fn primary_constructor(&mut self, list: Node, class: usize) {
        // A default value is evaluated in the constructor; it belongs to
        // the property it initialises, or to the class.
        let mut params = Vec::new();
        for parameter in self.named(list) {
            if parameter.kind() != "class_parameter" {
                continue;
            }
            let property = self.has_token(parameter, "val") || self.has_token(parameter, "var");
            let mut name = None;
            let mut ty = TypeExpr::Unknown;
            let mut default = None;
            let mut modifiers = Vec::new();
            for part in self.named(parameter) {
                match part.kind() {
                    "modifiers" => modifiers = self.modifiers(parameter),
                    "identifier" if name.is_none() => name = Some(self.text(part).to_string()),
                    kind if is_type_kind(kind) && ty.is_unknown() => ty = self.ty(part),
                    _ if name.is_some() => default = Some(part),
                    _ => {}
                }
            }
            let Some(name) = name else { continue };
            let param = Param {
                name: name.clone(),
                ty: ty.clone(),
                has_default: default.is_some(),
                vararg: modifiers.iter().any(|m| m == "vararg"),
            };
            let mut owner = None;
            if property {
                let kind = if self.has_token(parameter, "var") {
                    SymbolKind::Variable
                } else {
                    SymbolKind::Constant
                };
                let facts = SymbolFacts {
                    declared_type: Some(param.local()),
                    ..SymbolFacts::default()
                };
                owner = Some(self.symbol(parameter, &name, kind, modifiers, facts));
            }
            if let Some(default) = default {
                match owner {
                    Some(index) => {
                        self.defs.push(Def {
                            index,
                            kind: DefKind::Property,
                        });
                        self.typed_value(default, Some(&ty));
                        self.defs.pop();
                    }
                    None => {
                        self.typed_value(default, Some(&ty));
                    }
                }
            }
            self.bind_value(&name, param.local());
            params.push(param.fact());
        }
        self.out.symbols[class].facts.params = params;
    }

    fn class_body(&mut self, body: Node, class: usize, class_name: &str) {
        for member in self.named(body) {
            match member.kind() {
                "enum_entry" => self.enum_entry(member, class_name),
                "anonymous_initializer" => {
                    let index = self.symbol(
                        member,
                        "init",
                        SymbolKind::Method,
                        Vec::new(),
                        SymbolFacts::default(),
                    );
                    self.defs.push(Def {
                        index,
                        kind: DefKind::Function,
                    });
                    self.push_scope();
                    if let Some(block) = self.child_of_kind(member, "block") {
                        self.block(block);
                    }
                    self.pop_scope();
                    self.defs.pop();
                }
                "secondary_constructor" => self.secondary_constructor(member),
                _ => self.statement(member),
            }
        }
        let _ = class;
    }

    fn enum_entry(&mut self, node: Node, enum_name: &str) {
        let Some(name) = self.child_of_kind(node, "identifier") else {
            return;
        };
        let name = self.text(name).to_string();
        let mut decorators = self.modifiers(node);
        decorators.push("enum_entry".to_string());
        let facts = SymbolFacts {
            declared_type: Some(TypeExpr::named(enum_name)),
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, SymbolKind::Constant, decorators, facts);
        self.out.heritage.push(ParsedHeritage {
            module: Vec::new(),
            child: TypeExpr::named(&name),
            child_index: Some(index),
            parent: TypeExpr::named(enum_name),
            kind: HeritageKind::Extends,
            type_params: Vec::new(),
            assoc_types: Vec::new(),
        });
        self.defs.push(Def {
            index,
            kind: DefKind::Property,
        });
        if let Some(args) = self.child_of_kind(node, "value_arguments") {
            self.walk_arguments(args);
        }
        self.defs.pop();
        if let Some(body) = self.child_of_kind(node, "class_body") {
            self.defs.push(Def {
                index,
                kind: DefKind::Type,
            });
            self.scopes.push(Scope {
                header: true,
                ..Scope::default()
            });
            self.class_body(body, index, &name);
            self.pop_scope();
            self.defs.pop();
        }
    }

    fn secondary_constructor(&mut self, node: Node) {
        let decorators = self.modifiers(node);
        let index = self.symbol(
            node,
            "constructor",
            SymbolKind::Method,
            decorators,
            SymbolFacts::default(),
        );
        self.defs.push(Def {
            index,
            kind: DefKind::Function,
        });
        self.scopes.push(Scope {
            function_root: true,
            ..Scope::default()
        });
        let mut params = Vec::new();
        if let Some(list) = self.child_of_kind(node, "function_value_parameters") {
            params = self.parameters(list);
        }
        self.out.symbols[index].facts.params = params.iter().map(Param::fact).collect();
        if let Some(delegation) = self.child_of_kind(node, "constructor_delegation_call") {
            if let Some(args) = self.child_of_kind(delegation, "value_arguments") {
                self.walk_arguments(args);
            }
        }
        if let Some(block) = self.child_of_kind(node, "block") {
            self.block(block);
        }
        self.pop_scope();
        self.defs.pop();
    }

    fn function(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let decorators = self.modifiers(node);
        let local = self.in_body();
        let kind = match self.defs.last() {
            Some(Def {
                kind: DefKind::Type,
                ..
            }) => SymbolKind::Method,
            _ => SymbolKind::Function,
        };
        let mut receiver = None;
        let mut declared = None;
        let mut list = None;
        let mut body = None;
        for child in self.named(node) {
            match child.kind() {
                "function_value_parameters" => list = Some(child),
                "function_body" => body = Some(child),
                kind if is_type_kind(kind) => {
                    if child.start_byte() < name_node.start_byte() {
                        receiver = Some(self.ty(child));
                    } else {
                        declared = Some(self.ty(child));
                    }
                }
                _ => {}
            }
        }
        let facts = SymbolFacts {
            has_receiver: receiver.is_some(),
            owner: receiver,
            declared_type: declared.clone(),
            type_params: self.type_params(node),
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, kind, decorators, facts);
        if local {
            self.bind(&name, Local::Function);
        }
        self.defs.push(Def {
            index,
            kind: DefKind::Function,
        });
        self.scopes.push(Scope {
            function_root: true,
            ..Scope::default()
        });
        let params = match list {
            Some(list) => self.parameters(list),
            None => Vec::new(),
        };
        self.out.symbols[index].facts.params = params.iter().map(Param::fact).collect();
        if let Some(body) = body {
            let value = self.function_body(body);
            if declared.is_none() {
                // `fun f() = expr` has the type of its expression.
                if let Some(value) = value.filter(|v| v.depth() <= MAX_VALUE_DEPTH) {
                    if !value.is_unknown() {
                        self.out.symbols[index].facts.declared_type = Some(value);
                    }
                }
            }
        }
        self.pop_scope();
        self.defs.pop();
    }

    /// Walk a body; the value of an expression body.
    fn function_body(&mut self, body: Node) -> Option<TypeExpr> {
        let mut value = None;
        for child in self.named(body) {
            if child.kind() == "block" {
                self.block(child);
            } else {
                value = Some(self.expr(child));
            }
        }
        value
    }

    /// A `val` or `var`: a property of a class or file, or a local.
    fn property(&mut self, node: Node) {
        let local = self.in_body();
        let mut receiver = None;
        let mut declarations = Vec::new();
        let mut initializer = None;
        let mut delegate = None;
        let mut accessors = Vec::new();
        for child in self.named(node) {
            match child.kind() {
                "variable_declaration" => declarations.push(child),
                "multi_variable_declaration" => {
                    declarations.extend(
                        self.named(child)
                            .into_iter()
                            .filter(|c| c.kind() == "variable_declaration"),
                    );
                    declarations.insert(0, child);
                }
                "property_delegate" => delegate = self.named(child).into_iter().next(),
                "getter" | "setter" => accessors.push(child),
                "modifiers" | "type_parameters" | "type_constraints" => {}
                kind if is_type_kind(kind) && declarations.is_empty() => {
                    receiver = Some(self.ty(child));
                }
                _ => initializer = Some(child),
            }
        }
        let destructured = declarations
            .first()
            .is_some_and(|d| d.kind() == "multi_variable_declaration");
        if destructured {
            declarations.remove(0);
        }
        if local || destructured {
            let written = match declarations.as_slice() {
                [only] if !destructured => self.variable(*only).1,
                _ => None,
            };
            let value = match (initializer, delegate) {
                (Some(init), _) => self.typed_value(init, written.as_ref()),
                (None, Some(delegate)) => self.delegate(delegate),
                (None, None) => TypeExpr::Unknown,
            };
            for (i, declaration) in declarations.iter().enumerate() {
                let (name, declared) = self.variable(*declaration);
                let ty = match declared {
                    Some(declared) => declared,
                    None if destructured => TypeExpr::TupleElem {
                        base: Box::new(value.clone()),
                        index: i,
                    },
                    None => value.clone(),
                };
                if let Some(name) = name {
                    self.bind_value(&name, ty);
                }
            }
            return;
        }
        let Some(declaration) = declarations.first().copied() else {
            return;
        };
        let (Some(name), declared) = self.variable(declaration) else {
            return;
        };
        let decorators = self.modifiers(node);
        let kind = if self.has_token(node, "var") {
            SymbolKind::Variable
        } else {
            SymbolKind::Constant
        };
        let facts = SymbolFacts {
            has_receiver: receiver.is_some(),
            owner: receiver,
            declared_type: declared.clone(),
            type_params: self.type_params(node),
            ..SymbolFacts::default()
        };
        let index = self.symbol(node, &name, kind, decorators, facts);
        self.defs.push(Def {
            index,
            kind: DefKind::Property,
        });
        let mut value = match (initializer, delegate) {
            (Some(init), _) => Some(self.typed_value(init, declared.as_ref())),
            (None, Some(delegate)) => Some(self.delegate(delegate)),
            (None, None) => None,
        };
        for accessor in accessors {
            self.scopes.push(Scope {
                function_root: true,
                ..Scope::default()
            });
            let mut accessor_type = None;
            for part in self.named(accessor) {
                match part.kind() {
                    "identifier" => {
                        // The setter's parameter has the property's type.
                        let ty = declared.clone().unwrap_or(TypeExpr::Unknown);
                        let parameter = self.text(part).to_string();
                        self.bind_value(&parameter, ty);
                    }
                    "function_body" => {
                        let body = self.function_body(part);
                        if accessor.kind() == "getter" {
                            accessor_type = accessor_type.or(body);
                        }
                    }
                    kind if is_type_kind(kind) && accessor.kind() == "getter" => {
                        accessor_type = Some(self.ty(part));
                    }
                    _ => {}
                }
            }
            self.pop_scope();
            if value.is_none() {
                value = accessor_type;
            }
        }
        self.defs.pop();
        if declared.is_none() {
            if let Some(value) = value.filter(|v| !v.is_unknown() && v.depth() <= MAX_VALUE_DEPTH) {
                self.out.symbols[index].facts.declared_type = Some(value);
            }
        }
    }

    /// Name and declared type of a `variable_declaration`.
    fn variable(&self, node: Node) -> (Option<String>, Option<TypeExpr>) {
        let mut name = None;
        let mut declared = None;
        for part in self.named(node) {
            if part.kind() == "identifier" && name.is_none() {
                name = Some(self.text(part).to_string());
            } else if is_type_kind(part.kind()) {
                declared = Some(self.ty(part));
            }
        }
        (name, declared)
    }

    /// The value a delegated property reads: for `by lazy { … }`, what the
    /// lambda returns.
    fn delegate(&mut self, node: Node) -> TypeExpr {
        let value = self.expr(node);
        if let TypeExpr::Call { name, receiver, .. } = &value {
            if name == "lazy" {
                if let Some(TypeExpr::Tuple(parts)) = receiver.as_deref() {
                    if let Some(TypeExpr::Tuple(args)) = parts.get(1) {
                        if let Some(TypeExpr::Named { args: result, .. }) = args.last() {
                            if let Some(result) = result.first() {
                                return result.clone();
                            }
                        }
                    }
                }
            }
        }
        TypeExpr::Unknown
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    /// Walk the statements of a block in a scope of their own; the value
    /// of the last one.
    fn block(&mut self, block: Node) -> TypeExpr {
        self.push_scope();
        let value = self.statements(block);
        self.pop_scope();
        value
    }

    fn statements(&mut self, parent: Node) -> TypeExpr {
        let mut value = TypeExpr::Unknown;
        for child in self.named(parent) {
            if matches!(child.kind(), "lambda_parameters" | "label") {
                continue;
            }
            value = self.statement_value(child);
        }
        value
    }

    fn statement(&mut self, node: Node) {
        self.statement_value(node);
    }

    fn statement_value(&mut self, node: Node) -> TypeExpr {
        match node.kind() {
            "class_declaration" | "object_declaration" | "companion_object" => {
                self.class(node);
                TypeExpr::Unknown
            }
            "function_declaration" => {
                self.function(node);
                TypeExpr::Unknown
            }
            "property_declaration" => {
                self.property(node);
                TypeExpr::Unknown
            }
            "type_alias" => {
                self.type_alias(node);
                TypeExpr::Unknown
            }
            "for_statement" => {
                self.for_loop(node);
                TypeExpr::Unknown
            }
            "while_statement" | "do_while_statement" => {
                for child in self.named(node) {
                    if child.kind() == "block" {
                        self.block(child);
                    } else if child.kind() != "label" {
                        self.statement(child);
                    }
                }
                TypeExpr::Unknown
            }
            "assignment" => {
                self.assignment(node);
                TypeExpr::Unknown
            }
            "block" => self.block(node),
            _ => self.expr(node),
        }
    }

    fn type_alias(&mut self, node: Node) {
        let Some(name) = node.child_by_field_name("type") else {
            return;
        };
        let name = self.text(name).to_string();
        let target = self
            .named(node)
            .into_iter()
            .rfind(|c| is_type_kind(c.kind()))
            .map(|c| self.ty(c));
        let facts = SymbolFacts {
            declared_type: target,
            type_params: self.type_params(node),
            ..SymbolFacts::default()
        };
        let decorators = self.modifiers(node);
        self.symbol(node, &name, SymbolKind::TypeAlias, decorators, facts);
    }

    fn for_loop(&mut self, node: Node) {
        let mut targets = Vec::new();
        let mut destructured = false;
        let mut iterated = None;
        let mut body = None;
        for child in self.named(node) {
            match child.kind() {
                "label" | "annotation" => {}
                "variable_declaration" if iterated.is_none() => targets.push(child),
                "multi_variable_declaration" if iterated.is_none() => {
                    destructured = true;
                    targets.extend(
                        self.named(child)
                            .into_iter()
                            .filter(|c| c.kind() == "variable_declaration"),
                    );
                }
                _ if iterated.is_none() => iterated = Some(child),
                _ => body = Some(child),
            }
        }
        let element = iterated
            .map(|i| TypeExpr::Inner(Box::new(self.expr(i))))
            .unwrap_or(TypeExpr::Unknown);
        self.push_scope();
        for (i, target) in targets.iter().enumerate() {
            let (name, declared) = self.variable(*target);
            let ty = match declared {
                Some(declared) => declared,
                None if destructured => TypeExpr::TupleElem {
                    base: Box::new(element.clone()),
                    index: i,
                },
                None => element.clone(),
            };
            if let Some(name) = name {
                self.bind_value(&name, ty);
            }
        }
        if let Some(body) = body {
            self.statement(body);
        }
        self.pop_scope();
    }

    fn assignment(&mut self, node: Node) {
        if let Some(right) = node.child_by_field_name("right") {
            self.expr(right);
        }
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        if left.kind() == "identifier" {
            // Assigning ends what an `is` check told about the variable.
            let name = self.text(left);
            let declared = match self.lookup(name).map(|b| &b.local) {
                Some(Local::Value(narrowed)) => {
                    let mut ty = narrowed;
                    let mut changed = false;
                    loop {
                        match ty {
                            TypeExpr::Bound(parts) if parts.len() == 2 => ty = &parts[1],
                            TypeExpr::Named { path, args }
                                if path[0] == NON_NULL && args.len() == 1 =>
                            {
                                ty = &args[0]
                            }
                            _ => break,
                        }
                        changed = true;
                    }
                    changed.then(|| ty.clone())
                }
                _ => None,
            };
            if let Some(declared) = declared {
                for scope in self.scopes[self.floor..].iter_mut().rev() {
                    if let Some(binding) = scope.names.get_mut(name) {
                        binding.local = Local::Value(declared);
                        break;
                    }
                }
            }
        } else {
            self.expr(left);
        }
    }

    // ------------------------------------------------------------------
    // Narrowing
    // ------------------------------------------------------------------

    /// What a condition tells about the types of names when it is true
    /// (`positive`) or false.
    fn narrowings(&self, condition: Node, positive: bool, out: &mut Vec<(String, TypeExpr)>) {
        match condition.kind() {
            "parenthesized_expression" => {
                if let Some(inner) = self.named(condition).into_iter().next() {
                    self.narrowings(inner, positive, out);
                }
            }
            "is_expression" => {
                let negated = self.has_token(condition, "!is");
                if negated == positive {
                    return;
                }
                let (Some(left), Some(right)) = (
                    condition.child_by_field_name("left"),
                    condition.child_by_field_name("right"),
                ) else {
                    return;
                };
                if let Some(name) = self.narrowable(left) {
                    out.push((name, self.ty(right)));
                }
            }
            "binary_expression" => {
                let operator = self.operator(condition);
                if (operator == "&&" && positive) || (operator == "||" && !positive) {
                    for side in ["left", "right"] {
                        if let Some(side) = condition.child_by_field_name(side) {
                            self.narrowings(side, positive, out);
                        }
                    }
                }
                // `x != null` where it holds, `x == null` where it does not.
                let not_null = matches!(operator, "!=" | "!==") && positive
                    || matches!(operator, "==" | "===") && !positive;
                if not_null {
                    let sides = (
                        condition.child_by_field_name("left"),
                        condition.child_by_field_name("right"),
                    );
                    if let (Some(left), Some(right)) = sides {
                        let is_null = |n: Node| n.kind() == "identifier" && self.text(n) == "null";
                        let checked = if is_null(right) {
                            self.narrowable(left)
                        } else if is_null(left) {
                            self.narrowable(right)
                        } else {
                            None
                        };
                        if let Some(name) = checked {
                            out.push((name, marker(NON_NULL)));
                        }
                    }
                }
            }
            "unary_expression" if self.operator(condition) == "!" => {
                if let Some(argument) = condition.child_by_field_name("argument") {
                    self.narrowings(argument, !positive, out);
                }
            }
            _ => {}
        }
    }

    /// The name an `is` check can narrow: a plain name or `this`.
    fn narrowable(&self, node: Node) -> Option<String> {
        match node.kind() {
            "identifier" => Some(self.text(node).to_string()),
            "this_expression" if self.text(node) == "this" => Some("this".to_string()),
            _ => None,
        }
    }

    fn apply_narrowings(&mut self, narrowings: Vec<(String, TypeExpr)>) {
        for (name, narrowed) in narrowings {
            let declared = if name == "this" {
                match self.lookup("this").map(|b| b.local.clone()) {
                    Some(Local::Value(ty)) => ty,
                    _ => marker(THIS),
                }
            } else {
                self.name_type(&name)
            };
            if matches!(&narrowed, TypeExpr::Named { path, .. } if path[0] == NON_NULL) {
                let checked = TypeExpr::Named {
                    path: vec![NON_NULL.to_string()],
                    args: vec![declared],
                };
                self.bind_value(&name, checked);
                continue;
            }
            let declared = match declared {
                // Narrowing twice keeps the declared type of the first.
                TypeExpr::Bound(mut parts) if parts.len() == 2 => parts.remove(1),
                other => other,
            };
            let this = (name == "this").then(|| narrowed.clone());
            self.bind_value(&name, TypeExpr::Bound(vec![narrowed, declared]));
            if let Some(narrowed) = this {
                // Bare names are looked up on the narrowed `this` first: it
                // is an implicit receiver, written like the lambdas are.
                let receiver = TypeExpr::Bound(vec![TypeExpr::Call {
                    form: CallForm::Free,
                    name: THIS.to_string(),
                    qualifier: vec![
                        String::new(),
                        format!("#d{}", self.defs.len()),
                        format!("#l{}", self.lambdas.len()),
                    ],
                    receiver: Some(Box::new(narrowed)),
                }]);
                self.lambdas.push(receiver);
                if let Some(scope) = self.scopes.last_mut() {
                    scope.narrowed_this += 1;
                }
            }
        }
    }

    /// Does control leave the enclosing block after this statement?
    fn jumps(&self, node: Node) -> bool {
        match node.kind() {
            "return_expression" | "throw_expression" => true,
            "identifier" => matches!(self.text(node), "break" | "continue"),
            "labeled_expression" => self.text(node).starts_with("break@"),
            "block" => self
                .named(node)
                .into_iter()
                .next_back()
                .is_some_and(|last| self.jumps(last)),
            _ => false,
        }
    }

    fn if_expression(&mut self, node: Node) -> TypeExpr {
        let condition = node.child_by_field_name("condition");
        if let Some(condition) = condition {
            self.expr(condition);
        }
        let mut then_branch = None;
        let mut else_branch = None;
        let mut seen_else = false;
        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        for child in children {
            if !child.is_named() {
                seen_else |= child.kind() == "else";
                continue;
            }
            if is_comment(child) || Some(child) == condition {
                continue;
            }
            if seen_else {
                else_branch = Some(child);
            } else {
                then_branch = Some(child);
            }
        }
        let mut when_true = Vec::new();
        let mut when_false = Vec::new();
        if let Some(condition) = condition {
            self.narrowings(condition, true, &mut when_true);
            self.narrowings(condition, false, &mut when_false);
        }
        let mut values = Vec::new();
        if let Some(branch) = then_branch {
            self.push_scope();
            self.apply_narrowings(when_true.clone());
            values.push(self.statement_value(branch));
            self.pop_scope();
        }
        if let Some(branch) = else_branch {
            self.push_scope();
            self.apply_narrowings(when_false.clone());
            values.push(self.statement_value(branch));
            self.pop_scope();
        }
        // `if (x !is T) return` leaves `x` a `T` in what follows.
        let then_jumps = then_branch.is_some_and(|b| self.jumps(b));
        let else_jumps = else_branch.is_some_and(|b| self.jumps(b));
        if then_jumps && !else_jumps {
            self.apply_narrowings(when_false);
        } else if else_jumps && !then_jumps && else_branch.is_some() {
            self.apply_narrowings(when_true);
        }
        if else_branch.is_none() {
            return TypeExpr::Unknown;
        }
        union_of(values)
    }

    fn when_expression(&mut self, node: Node) -> TypeExpr {
        let mut subject = None;
        self.push_scope();
        let mut values = Vec::new();
        for child in self.named(node) {
            match child.kind() {
                "when_subject" => {
                    let parts = self.named(child);
                    let value = parts.last().map(|v| (*v, self.expr(*v)));
                    let declared = parts.iter().find(|p| p.kind() == "variable_declaration");
                    match (declared, value) {
                        (Some(declaration), Some((_, ty))) => {
                            let (name, declared_type) = self.variable(*declaration);
                            if let Some(name) = name {
                                self.bind_value(&name, declared_type.unwrap_or(ty));
                                subject = Some(name);
                            }
                        }
                        (None, Some((node, _))) => subject = self.narrowable(node),
                        _ => {}
                    }
                }
                "when_entry" => {
                    let mut narrowed = Vec::new();
                    let mut conditions = 0;
                    let mut cursor = child.walk();
                    let condition_nodes: Vec<Node> = child
                        .children_by_field_name("condition", &mut cursor)
                        .collect();
                    for condition in &condition_nodes {
                        conditions += 1;
                        match condition.kind() {
                            "type_test" => {
                                if let (Some(name), false) =
                                    (&subject, self.has_token(*condition, "!is"))
                                {
                                    if let Some(ty) = self
                                        .named(*condition)
                                        .into_iter()
                                        .find(|c| is_type_kind(c.kind()))
                                    {
                                        narrowed.push((name.clone(), self.ty(ty)));
                                    }
                                }
                            }
                            "range_test" => {
                                for part in self.named(*condition) {
                                    self.expr(part);
                                }
                            }
                            _ => {
                                self.expr(*condition);
                                if subject.is_none() {
                                    self.narrowings(*condition, true, &mut narrowed);
                                }
                            }
                        }
                    }
                    if conditions != 1 {
                        // `is A, is B ->` says only that it is one of them.
                        narrowed.clear();
                    }
                    self.push_scope();
                    self.apply_narrowings(narrowed);
                    let body = self
                        .named(child)
                        .into_iter()
                        .rfind(|c| !condition_nodes.contains(c));
                    if let Some(body) = body {
                        values.push(self.statement_value(body));
                    }
                    self.pop_scope();
                }
                _ => {}
            }
        }
        self.pop_scope();
        union_of(values)
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn children(&mut self, node: Node) {
        for child in self.named(node) {
            self.statement(child);
        }
    }

    /// Walk an expression: emit the calls inside it and describe its type.
    fn expr(&mut self, node: Node) -> TypeExpr {
        if self.taken.contains(&node.id()) {
            return TypeExpr::Unknown;
        }
        // The grammar binds a prefix operator tighter than what follows:
        // `!a.b()` comes as `(!a).b()`. Read the calls first, then apply
        // the operator to their value.
        if matches!(
            node.kind(),
            "navigation_expression" | "call_expression" | "index_expression"
        ) {
            if let Some(prefix) = self.leading_prefix_operator(node) {
                let operator = self.operator(prefix);
                self.transparent.insert(prefix.id());
                let value = self.expr(node);
                self.transparent.remove(&prefix.id());
                return match operator {
                    "!" => kotlin_type("Boolean"),
                    _ => value,
                };
            }
        }
        match node.kind() {
            "unary_expression" if self.transparent.contains(&node.id()) => node
                .child_by_field_name("argument")
                .map(|a| self.expr(a))
                .unwrap_or(TypeExpr::Unknown),
            "identifier" => self.name_type(self.text(node)),
            "string_literal" | "multiline_string_literal" => {
                for part in self.named(node) {
                    if part.kind() == "interpolation" {
                        self.children(part);
                    }
                }
                kotlin_type("String")
            }
            "character_literal" => kotlin_type("Char"),
            "number_literal" => {
                let text = self.text(node);
                if text.ends_with(['u', 'U']) || text.ends_with("uL") || text.ends_with("UL") {
                    TypeExpr::Unknown
                } else if text.ends_with(['l', 'L']) {
                    kotlin_type("Long")
                } else {
                    marker(INT)
                }
            }
            "float_literal" => {
                if self.text(node).ends_with(['f', 'F']) {
                    kotlin_type("Float")
                } else {
                    kotlin_type("Double")
                }
            }
            "this_expression" => {
                let text = self.text(node);
                match text.strip_prefix("this@") {
                    Some(label) => TypeExpr::Item {
                        path: vec![THIS.to_string(), label.to_string()],
                    },
                    None => match self.lookup("this").map(|b| (b, &b.local)) {
                        Some((binding, Local::Value(ty))) => self.local_type(binding, ty),
                        _ => marker(THIS),
                    },
                }
            }
            "super_expression" => marker(SUPER),
            "parenthesized_expression" | "labeled_expression" | "annotated_expression" => {
                let mut value = TypeExpr::Unknown;
                for child in self.named(node) {
                    if !matches!(child.kind(), "label" | "annotation") {
                        value = self.statement_value(child);
                    }
                }
                value
            }
            "navigation_expression" => self.navigation(node),
            "callable_reference" => {
                // `Type::class` is a class object; `::f` a function value.
                if self.text(node).trim_end().ends_with("::class") {
                    let of = self
                        .named(node)
                        .into_iter()
                        .find(|c| is_type_kind(c.kind()))
                        .map(|c| self.ty(c))
                        .unwrap_or(TypeExpr::Unknown);
                    class_object(of)
                } else {
                    marker(LAMBDA)
                }
            }
            "call_expression" => {
                let parts = self.call_parts(node);
                self.call(parts)
            }
            "infix_expression" => self.infix(node),
            "index_expression" => {
                let children = self.named(node);
                let mut base = TypeExpr::Unknown;
                let mut indices = Vec::new();
                for (i, child) in children.iter().enumerate() {
                    let value = self.expr(*child);
                    if i == 0 {
                        base = value;
                    } else {
                        indices.push(value);
                    }
                }
                // `a[i]` is `a.get(i)`: a map gives a value that may be
                // missing, a list its element, a class what its `get` says.
                TypeExpr::Call {
                    form: CallForm::Method,
                    name: "get".to_string(),
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(TypeExpr::Tuple(vec![
                        base,
                        TypeExpr::Tuple(indices),
                        TypeExpr::Tuple(Vec::new()),
                    ]))),
                }
            }
            "as_expression" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.expr(left);
                }
                let target = node
                    .child_by_field_name("right")
                    .map(|t| self.ty(t))
                    .unwrap_or(TypeExpr::Unknown);
                if self.has_token(node, "as?") {
                    nullable(target)
                } else {
                    target
                }
            }
            "is_expression" | "in_expression" => {
                for child in self.named(node) {
                    if !is_type_kind(child.kind()) {
                        self.expr(child);
                    }
                }
                kotlin_type("Boolean")
            }
            "binary_expression" => self.binary(node),
            "unary_expression" => {
                let argument = node
                    .child_by_field_name("argument")
                    .map(|a| self.expr(a))
                    .unwrap_or(TypeExpr::Unknown);
                match self.operator(node) {
                    "!" => kotlin_type("Boolean"),
                    "!!" => non_null(argument),
                    _ => argument,
                }
            }
            "if_expression" => self.if_expression(node),
            "when_expression" => self.when_expression(node),
            "try_expression" => {
                let mut values = Vec::new();
                for child in self.named(node) {
                    match child.kind() {
                        "block" => values.push(self.block(child)),
                        "catch_block" => {
                            self.push_scope();
                            let parts = self.named(child);
                            let name = parts.iter().find(|p| p.kind() == "identifier");
                            let ty = parts.iter().find(|p| is_type_kind(p.kind()));
                            if let (Some(name), Some(ty)) = (name, ty) {
                                let ty = self.ty(*ty);
                                let name = self.text(*name).to_string();
                                self.bind_value(&name, ty);
                            }
                            if let Some(block) = parts.iter().find(|p| p.kind() == "block") {
                                values.push(self.block(*block));
                            }
                            self.pop_scope();
                        }
                        "finally_block" => self.children(child),
                        _ => {}
                    }
                }
                union_of(values)
            }
            "lambda_literal" | "annotated_lambda" => {
                self.lambda(node, None);
                marker(LAMBDA)
            }
            "anonymous_function" => {
                self.scopes.push(Scope {
                    function_root: false,
                    ..Scope::default()
                });
                for child in self.named(node) {
                    match child.kind() {
                        "function_value_parameters" => {
                            self.parameters(child);
                        }
                        "function_body" => {
                            self.function_body(child);
                        }
                        _ => {}
                    }
                }
                self.pop_scope();
                marker(LAMBDA)
            }
            "object_literal" => self.object_literal(node),
            "return_expression" | "throw_expression" => {
                for child in self.named(node) {
                    // `return@label` names a label, not a value.
                    if node.child_by_field_name("label") != Some(child) {
                        self.expr(child);
                    }
                }
                nothing()
            }
            "spread_expression" => {
                let inner = self
                    .named(node)
                    .into_iter()
                    .next()
                    .map(|c| self.expr(c))
                    .unwrap_or(TypeExpr::Unknown);
                TypeExpr::Deref(Box::new(inner))
            }
            "range_expression" | "collection_literal" => {
                self.children(node);
                TypeExpr::Unknown
            }
            "assignment" => {
                self.assignment(node);
                TypeExpr::Unknown
            }
            "class_declaration"
            | "object_declaration"
            | "function_declaration"
            | "property_declaration"
            | "type_alias"
            | "for_statement"
            | "while_statement"
            | "do_while_statement"
            | "block" => self.statement_value(node),
            _ => {
                self.children(node);
                TypeExpr::Unknown
            }
        }
    }

    fn navigation(&mut self, node: Node) -> TypeExpr {
        let children = self.named(node);
        let (Some(base), Some(name)) = (children.first(), children.last()) else {
            return TypeExpr::Unknown;
        };
        if children.len() < 2 {
            return TypeExpr::Unknown;
        }
        let name = self.text(*name);
        let operator = self.operator(node);
        if operator == "::" {
            // `Foo::class`, `x::class`, or a bound function reference.
            if name == "class" {
                let of = match self.expression_as_type(*base) {
                    Some(TypeExpr::Named { path, .. })
                        if path.len() == 1 && self.lookup(&path[0]).is_some() =>
                    {
                        self.expr(*base)
                    }
                    Some(named) => named,
                    None => self.expr(*base),
                };
                return class_object(of);
            }
            self.expr(*base);
            return marker(LAMBDA);
        }
        // `a?.b` reads `b` of an `a` that is not null, and may give null.
        let safe = operator == "?.";
        let base = self.expr(*base);
        let value = match base {
            TypeExpr::Item { mut path } if !path.first().is_some_and(|p| p == THIS) => {
                path.push(name.to_string());
                TypeExpr::Item { path }
            }
            base => TypeExpr::Field {
                base: Box::new(if safe { non_null(base) } else { base }),
                name: name.to_string(),
            },
        };
        if safe {
            nullable(value)
        } else {
            value
        }
    }

    fn binary(&mut self, node: Node) -> TypeExpr {
        if let Some(parts) = self.generic_call_read_as_comparison(node) {
            return self.call(parts);
        }
        let left = node.child_by_field_name("left");
        let right = node.child_by_field_name("right");
        let operator = self.operator(node);
        let left_type = left.map(|l| self.expr(l)).unwrap_or(TypeExpr::Unknown);
        let right_type = match (operator, left, right) {
            // The right side runs only when the left side held (or did not).
            ("&&" | "||", Some(left), Some(right)) => {
                let mut narrowed = Vec::new();
                self.narrowings(left, operator == "&&", &mut narrowed);
                self.push_scope();
                self.apply_narrowings(narrowed);
                let value = self.expr(right);
                self.pop_scope();
                value
            }
            (_, _, Some(right)) => self.expr(right),
            _ => TypeExpr::Unknown,
        };
        match operator {
            "&&" | "||" | "==" | "!=" | "===" | "!==" | "<" | ">" | "<=" | ">=" => {
                kotlin_type("Boolean")
            }
            "?:" => {
                let left_type = non_null(left_type);
                let right_is_null = matches!(&right_type, TypeExpr::Named { path, .. } if path.first().is_some_and(|p| p == NULL));
                if is_nothing(&right_type) || right_is_null {
                    left_type
                } else {
                    union_of(vec![left_type, right_type])
                }
            }
            "+" => match &left_type {
                TypeExpr::Named { path, .. }
                    if path.len() == 2 && path[0] == "kotlin" && path[1] == "String" =>
                {
                    left_type
                }
                _ => TypeExpr::Unknown,
            },
            _ => TypeExpr::Unknown,
        }
    }

    /// `f<T>(x)` and `f<T> { … }`, which the grammar reads as `(f < T) > (x)`.
    fn generic_call_read_as_comparison<'t>(&self, node: Node<'t>) -> Option<CallParts<'t>> {
        if self.operator(node) != ">" {
            return None;
        }
        let inner = node.child_by_field_name("left")?;
        let argument = node.child_by_field_name("right")?;
        if inner.kind() != "binary_expression" || self.operator(inner) != "<" {
            return None;
        }
        let before = inner.child_by_field_name("left")?;
        let type_arg = self.expression_as_type(inner.child_by_field_name("right")?)?;
        let callee = self.rightmost_operand(before)?;
        let mut parts = CallParts {
            callee,
            around: (callee != before).then_some(before),
            type_args: vec![type_arg],
            args: None,
            single_arg: None,
            lambda: None,
        };
        match argument.kind() {
            "parenthesized_expression" => {
                parts.single_arg = self.named(argument).into_iter().next();
                parts.single_arg?;
            }
            "lambda_literal" => parts.lambda = Some(argument),
            _ => return None,
        }
        Some(parts)
    }

    /// The prefix operator (`!`, `-`, `+`, `++`, `--`) that the grammar put
    /// at the innermost left of a chain of calls, selections and indexings.
    fn leading_prefix_operator<'t>(&self, node: Node<'t>) -> Option<Node<'t>> {
        let mut current = node;
        loop {
            match current.kind() {
                "navigation_expression" | "call_expression" | "index_expression" => {
                    current = self.named(current).into_iter().next()?;
                }
                "unary_expression" => {
                    let operator = current.child_by_field_name("operator")?;
                    let argument = current.child_by_field_name("argument")?;
                    let prefix = operator.start_byte() < argument.start_byte();
                    return (prefix && !self.transparent.contains(&current.id()))
                        .then_some(current);
                }
                _ => return None,
            }
        }
    }

    /// The text of a receiver, without a prefix operator that applies to
    /// the whole call.
    fn written(&self, receiver: Node) -> &'a str {
        let mut current = receiver;
        let mut start = receiver.start_byte();
        loop {
            match current.kind() {
                "navigation_expression" | "call_expression" | "index_expression" => {
                    match self.named(current).into_iter().next() {
                        Some(first) => current = first,
                        None => break,
                    }
                }
                "unary_expression" if self.transparent.contains(&current.id()) => {
                    if let Some(argument) = current.child_by_field_name("argument") {
                        start = argument.start_byte();
                    }
                    break;
                }
                "binary_expression" | "infix_expression" | "range_expression" | "in_expression" => {
                    if let Some(operand) = self.rightmost_operand(current) {
                        start = operand.start_byte();
                    }
                    break;
                }
                _ => break,
            }
        }
        self.src.get(start..receiver.end_byte()).unwrap_or_default()
    }

    fn call_parts<'t>(&self, node: Node<'t>) -> CallParts<'t> {
        let children = self.named(node);
        let callee = children.first().copied().unwrap_or(node);
        // `!f(x)`: the callee is `f`.
        let callee =
            if callee.kind() == "unary_expression" && self.transparent.contains(&callee.id()) {
                callee.child_by_field_name("argument").unwrap_or(callee)
            } else {
                callee
            };
        let mut parts = CallParts {
            callee,
            around: None,
            type_args: Vec::new(),
            args: None,
            single_arg: None,
            lambda: None,
        };
        for child in children.iter().skip(1) {
            match child.kind() {
                "type_arguments" => {
                    parts.type_args = self
                        .named(*child)
                        .into_iter()
                        .map(|projection| self.ty(projection))
                        .collect();
                }
                "value_arguments" => parts.args = Some(*child),
                "annotated_lambda" => parts.lambda = Some(*child),
                _ => {}
            }
        }
        // `f(a) { … }` is read as the call `f(a)` called with a lambda.
        if parts.args.is_none()
            && parts.lambda.is_some()
            && parts.callee.kind() == "call_expression"
        {
            let inner = self.call_parts(parts.callee);
            if inner.lambda.is_none() && inner.args.is_some() {
                return CallParts {
                    lambda: parts.lambda,
                    ..inner
                };
            }
        }
        parts
    }

    /// The operand an operator expression ends with, when it is a name or
    /// a selection: what a call written after the expression calls.
    fn rightmost_operand<'t>(&self, node: Node<'t>) -> Option<Node<'t>> {
        let mut current = node;
        loop {
            match current.kind() {
                "identifier" | "navigation_expression" => return Some(current),
                "binary_expression" => current = current.child_by_field_name("right")?,
                "infix_expression" | "range_expression" | "in_expression" => {
                    current = self.named(current).into_iter().next_back()?;
                }
                "unary_expression" => {
                    let operator = current.child_by_field_name("operator")?;
                    let argument = current.child_by_field_name("argument")?;
                    if operator.start_byte() > argument.start_byte() {
                        return None;
                    }
                    current = argument;
                }
                _ => return None,
            }
        }
    }

    fn call(&mut self, parts: CallParts) -> TypeExpr {
        let mut parts = parts;
        // `x + f<T>(y)` comes as a call of `x + f`: the call is of `f`.
        if matches!(
            parts.callee.kind(),
            "binary_expression" | "infix_expression" | "range_expression" | "in_expression"
        ) {
            if let Some(real) = self.rightmost_operand(parts.callee) {
                parts.around = Some(parts.callee);
                parts.callee = real;
            }
        }
        if let Some(around) = parts.around.take() {
            // What stands before the callee is read on its own.
            self.taken.insert(parts.callee.id());
            self.expr(around);
            self.taken.remove(&parts.callee.id());
        }
        let callee = parts.callee;
        match callee.kind() {
            "identifier" => {
                let name = self.text(callee).to_string();
                let receiver = match self.lookup(&name) {
                    Some(binding) => match &binding.local {
                        Local::Value(ty) => TypeExpr::Deref(Box::new(self.local_type(binding, ty))),
                        Local::Function => TypeExpr::Item {
                            path: vec![LOCAL_FN.to_string()],
                        },
                    },
                    None => TypeExpr::Unknown,
                };
                self.emit_call(
                    callee,
                    name.clone(),
                    name,
                    CallForm::Free,
                    None,
                    receiver,
                    parts,
                )
            }
            "navigation_expression" => {
                let children = self.named(callee);
                let operator = self.operator(callee);
                let (Some(base), Some(name_node)) = (children.first(), children.last()) else {
                    return TypeExpr::Unknown;
                };
                if children.len() < 2 || operator == "::" {
                    self.expr(callee);
                    self.walk_call_arguments(&parts);
                    return TypeExpr::Unknown;
                }
                // `a?.f()` calls `f` on an `a` that is not null, and may
                // give null.
                let safe = operator == "?.";
                let receiver = self.expr(*base);
                let receiver = if safe { non_null(receiver) } else { receiver };
                let name = self.text(*name_node).to_string();
                let written = compact(self.written(*base));
                let callee_name = if written.len() <= 60 {
                    format!("{written}{operator}{name}")
                } else {
                    name.clone()
                };
                let value = self.emit_call(
                    *name_node,
                    callee_name,
                    name,
                    CallForm::Method,
                    Some(truncate(self.written(*base), 120)),
                    receiver,
                    parts,
                );
                if safe {
                    nullable(value)
                } else {
                    value
                }
            }
            _ => {
                // A call of whatever an expression gives: `f()()`, `(a.b)()`.
                self.expr(callee);
                self.walk_call_arguments(&parts);
                TypeExpr::Unknown
            }
        }
    }

    fn infix(&mut self, node: Node) -> TypeExpr {
        let children = self.named(node);
        let [left, name_node, right] = children.as_slice() else {
            self.children(node);
            return TypeExpr::Unknown;
        };
        let receiver = self.expr(*left);
        let name = self.text(*name_node).to_string();
        let written = compact(self.text(*left));
        let callee_name = if written.len() <= 60 {
            format!("{written}.{name}")
        } else {
            name.clone()
        };
        let parts = CallParts {
            callee: *name_node,
            around: None,
            type_args: Vec::new(),
            args: None,
            single_arg: Some(*right),
            lambda: None,
        };
        self.emit_call(
            *name_node,
            callee_name,
            name,
            CallForm::Method,
            Some(truncate(self.text(*left), 120)),
            receiver,
            parts,
        )
    }

    fn walk_call_arguments(&mut self, parts: &CallParts) {
        if let Some(args) = parts.args {
            self.walk_arguments(args);
        }
        if let Some(single) = parts.single_arg {
            self.expr(single);
        }
        if let Some(lambda) = parts.lambda {
            self.lambda(lambda, None);
        }
    }

    /// Record one call and describe its value.
    #[allow(clippy::too_many_arguments)]
    fn emit_call(
        &mut self,
        name_node: Node,
        callee_name: String,
        name: String,
        form: CallForm,
        receiver_text: Option<String>,
        receiver: TypeExpr,
        parts: CallParts,
    ) -> TypeExpr {
        let before = self.out.calls.len();
        // Arguments first; lambdas are walked once the call is described.
        let mut args: Vec<TypeExpr> = Vec::new();
        let mut lambdas: Vec<(usize, Node, String)> = Vec::new();
        let mut argument_nodes: Vec<(Option<String>, Node)> = Vec::new();
        if let Some(list) = parts.args {
            for argument in self.named(list) {
                let pieces = self.named(argument);
                let Some(value) = pieces.last().copied() else {
                    continue;
                };
                let name = (pieces.len() > 1 && self.has_token(argument, "="))
                    .then(|| self.text(pieces[0]).to_string());
                argument_nodes.push((name, value));
            }
        }
        if let Some(single) = parts.single_arg {
            argument_nodes.push((None, single));
        }
        for (index, (argument_name, value)) in argument_nodes.into_iter().enumerate() {
            let is_lambda = matches!(value.kind(), "lambda_literal" | "annotated_lambda");
            let spread = self.has_token(value.parent().unwrap_or(value), "*");
            let mut ty = if is_lambda {
                let position = match &argument_name {
                    Some(name) => format!("={name}"),
                    None => index.to_string(),
                };
                lambdas.push((index, value, position));
                marker(LAMBDA)
            } else {
                self.expr(value)
            };
            if ty.depth() > MAX_VALUE_DEPTH {
                ty = TypeExpr::Unknown;
            }
            if spread && !matches!(ty, TypeExpr::Deref(_)) {
                ty = TypeExpr::Deref(Box::new(ty));
            }
            if let Some(argument_name) = argument_name {
                ty = TypeExpr::Field {
                    base: Box::new(ty),
                    name: format!("={argument_name}"),
                };
            }
            args.push(ty);
        }
        if let Some(lambda) = parts.lambda {
            lambdas.push((args.len(), lambda, TRAILING.to_string()));
            args.push(marker(TRAILING));
        }
        let receiver = if receiver.depth() > MAX_VALUE_DEPTH {
            TypeExpr::Unknown
        } else {
            receiver
        };
        let facts = |args: &[TypeExpr]| {
            vec![
                receiver.clone(),
                TypeExpr::Tuple(args.to_vec()),
                TypeExpr::Tuple(parts.type_args.clone()),
            ]
        };
        for (slot, lambda, position) in lambdas {
            let owner = TypeExpr::Bound(vec![TypeExpr::Call {
                form,
                name: name.clone(),
                qualifier: vec![
                    position,
                    format!("#d{}", self.defs.len()),
                    format!("#l{}", self.lambdas.len()),
                ],
                receiver: Some(Box::new(TypeExpr::Tuple(facts(&args)))),
            }]);
            let result = self.lambda(lambda, Some(owner));
            // The lambda's value: what `run { … }` and `lazy { … }` give.
            let result = if result.depth() > MAX_VALUE_DEPTH {
                TypeExpr::Unknown
            } else {
                result
            };
            let slot_type = match &mut args[slot] {
                TypeExpr::Field { base, .. } => base.as_mut(),
                other => other,
            };
            if let TypeExpr::Named { args: holder, .. } = slot_type {
                if !result.is_unknown() {
                    *holder = vec![result];
                }
            }
        }
        let mut row = facts(&args);
        row.push(TypeExpr::Tuple(
            self.lambdas.iter().rev().cloned().collect(),
        ));
        let row = TypeExpr::Tuple(row);
        let (line, col) = self.position(name_node.start_byte());
        let caller_index = self.defs.last().map(|d| d.index);
        let caller_name = caller_index
            .map(|i| self.out.symbols[i].qualified_name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        let call = ParsedCall {
            caller_name,
            callee_name,
            line,
            col: Some(col),
            form,
            qualifier: None,
            receiver: receiver_text,
            receiver_type: Some(if row.depth() > MAX_FACTS_DEPTH {
                TypeExpr::Unknown
            } else {
                row
            }),
            caller_index,
            module: Vec::new(),
            arg_count: Some(args.len() as u32),
        };
        // Keep rows in source order: the call before the calls in its
        // arguments.
        self.out
            .calls
            .insert(before.min(self.out.calls.len()), call);
        TypeExpr::Call {
            form,
            name,
            qualifier: Vec::new(),
            receiver: Some(Box::new(TypeExpr::Tuple(facts(&args)))),
        }
    }

    /// A value written where a type is declared. A lambda there has the
    /// parameters and the receiver that the declared function type names.
    fn typed_value(&mut self, node: Node, declared: Option<&TypeExpr>) -> TypeExpr {
        let function = declared
            .map(|ty| match ty {
                TypeExpr::Named { path, args } if path.len() == 1 && path[0] == NULLABLE => {
                    args.first().unwrap_or(ty)
                }
                other => other,
            })
            .filter(|ty| {
                matches!(ty, TypeExpr::Named { path, .. } if path.first().is_some_and(|p| p == FUNCTION))
            });
        let is_lambda = matches!(node.kind(), "lambda_literal" | "annotated_lambda");
        match function {
            Some(function) if is_lambda => {
                let owner = TypeExpr::Bound(vec![TypeExpr::Call {
                    form: CallForm::Free,
                    name: TYPED.to_string(),
                    qualifier: vec![
                        TYPED.to_string(),
                        format!("#d{}", self.defs.len()),
                        format!("#l{}", self.lambdas.len()),
                    ],
                    receiver: Some(Box::new(function.clone())),
                }]);
                self.lambda(node, Some(owner));
                marker(LAMBDA)
            }
            _ => self.expr(node),
        }
    }

    /// Walk a lambda. `owner` is the call it is passed to. Returns the
    /// type of its last expression.
    fn lambda(&mut self, node: Node, owner: Option<TypeExpr>) -> TypeExpr {
        let literal = if node.kind() == "annotated_lambda" {
            match self.child_of_kind(node, "lambda_literal") {
                Some(literal) => literal,
                None => return TypeExpr::Unknown,
            }
        } else {
            node
        };
        let pushed = owner.is_some();
        if let Some(owner) = &owner {
            self.lambdas.push(owner.clone());
        }
        self.push_scope();
        let parameter = |index: usize| match &owner {
            Some(owner) => TypeExpr::TupleElem {
                base: Box::new(owner.clone()),
                index,
            },
            None => TypeExpr::Unknown,
        };
        match self.child_of_kind(literal, "lambda_parameters") {
            Some(parameters) => {
                for (index, declaration) in self.named(parameters).into_iter().enumerate() {
                    match declaration.kind() {
                        "variable_declaration" => {
                            let (name, declared) = self.variable(declaration);
                            if let Some(name) = name {
                                self.bind_value(
                                    &name,
                                    declared.unwrap_or_else(|| parameter(index)),
                                );
                            }
                        }
                        "multi_variable_declaration" => {
                            for (part, inner) in self
                                .named(declaration)
                                .into_iter()
                                .filter(|c| c.kind() == "variable_declaration")
                                .enumerate()
                            {
                                let (name, declared) = self.variable(inner);
                                let ty = declared.unwrap_or_else(|| TypeExpr::TupleElem {
                                    base: Box::new(parameter(index)),
                                    index: part,
                                });
                                if let Some(name) = name {
                                    self.bind_value(&name, ty);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            None => self.bind_value("it", parameter(0)),
        }
        let value = self.statements(literal);
        self.pop_scope();
        if pushed {
            self.lambdas.pop();
        }
        value
    }

    /// `object : Base() { … }`: an unnamed class; its value is a `Base`.
    fn object_literal(&mut self, node: Node) -> TypeExpr {
        let decorators = vec!["object".to_string(), "anonymous".to_string()];
        let index = self.symbol(
            node,
            ANONYMOUS_OBJECT,
            SymbolKind::Class,
            decorators,
            SymbolFacts::default(),
        );
        // Arguments of the superclass constructor are evaluated outside.
        let parents = self.supertypes(node, index, ANONYMOUS_OBJECT);
        self.defs.push(Def {
            index,
            kind: DefKind::Type,
        });
        self.push_scope();
        if let Some(body) = self.child_of_kind(node, "class_body") {
            self.class_body(body, index, ANONYMOUS_OBJECT);
        }
        self.pop_scope();
        self.defs.pop();
        parents.into_iter().next().unwrap_or(TypeExpr::Unknown)
    }

    // ------------------------------------------------------------------
    // Text the grammar could not read
    // ------------------------------------------------------------------

    /// In a file with syntax errors, record what plain text still says: the
    /// names declared without a symbol, so that no call of them is taken
    /// for a library's, and the calls written without a row, with nothing
    /// to resolve them by.
    fn unread_text(&mut self, root: Node) {
        let _ = root;
        let tokens = tokens(self.src);
        let text = |token: &Token| self.src.get(token.start..token.end).unwrap_or_default();
        let is = |token: Option<&Token>, punct: u8| {
            token.is_some_and(|t| t.kind == TokenKind::Punct(punct))
        };
        // Names being declared, by where they are written.
        let mut declared: HashMap<usize, &str> = HashMap::new();
        for (k, token) in tokens.iter().enumerate() {
            if token.kind != TokenKind::Name {
                continue;
            }
            let after_colons = k >= 2 && is(tokens.get(k - 1), b':') && is(tokens.get(k - 2), b':');
            match text(token) {
                "fun" => {
                    // `fun <T> Receiver<T>.name(`: the name before the `(`.
                    let mut j = k + 1;
                    let mut depth = 0usize;
                    let mut name = None;
                    while let Some(next) = tokens.get(j) {
                        match next.kind {
                            TokenKind::Punct(b'<') => depth += 1,
                            TokenKind::Punct(b'>') => depth = depth.saturating_sub(1),
                            TokenKind::Punct(b'(') if depth == 0 => break,
                            TokenKind::Punct(b'.' | b'?' | b',' | b'*' | b':') => {}
                            TokenKind::Name if depth == 0 => name = Some(next),
                            TokenKind::Name => {}
                            TokenKind::Punct(_) => {
                                name = None;
                                break;
                            }
                        }
                        j += 1;
                    }
                    if let Some(name) = name {
                        declared.insert(name.start, text(name));
                    }
                }
                "class" | "interface" | "object" | "typealias" if !after_colons => {
                    if let Some(next) = tokens.get(k + 1) {
                        if next.kind == TokenKind::Name && !NOT_CALLED.contains(&text(next)) {
                            declared.insert(next.start, text(next));
                        }
                    }
                }
                _ => {}
            }
        }
        let symbols: HashSet<&str> = self.out.symbols.iter().map(|s| s.name.as_str()).collect();
        let mut unread: Vec<&str> = declared
            .values()
            .copied()
            .filter(|name| !symbols.contains(name))
            .collect();
        unread.sort_unstable();
        unread.dedup();
        let recorded: HashSet<(u32, u32)> = self
            .out
            .calls
            .iter()
            .filter_map(|c| c.col.map(|col| (c.line, col)))
            .collect();
        let mut found: Vec<ParsedCall> = Vec::new();
        for (k, token) in tokens.iter().enumerate() {
            if token.kind != TokenKind::Name || declared.contains_key(&token.start) {
                continue;
            }
            let name = text(token);
            if NOT_CALLED.contains(&name) || MODIFIER_WORDS.contains(&name) {
                continue;
            }
            let before = k.checked_sub(1).and_then(|i| tokens.get(i));
            let before_that = k.checked_sub(2).and_then(|i| tokens.get(i));
            // `@Annotation(…)` and `@get:Annotation(…)`.
            if is(before, b'@') || (is(before, b':') && k >= 3 && is(tokens.get(k - 3), b'@')) {
                continue;
            }
            // What follows the name, after type arguments if any.
            let mut j = k + 1;
            if is(tokens.get(j), b'<') {
                let mut depth = 0usize;
                while let Some(next) = tokens.get(j) {
                    match next.kind {
                        TokenKind::Punct(b'<') => depth += 1,
                        TokenKind::Punct(b'>') => depth -= 1,
                        TokenKind::Name | TokenKind::Punct(b'.' | b',' | b'?' | b'*') => {}
                        TokenKind::Punct(_) => break,
                    }
                    j += 1;
                    if depth == 0 || next.after_break {
                        break;
                    }
                }
                if depth != 0 {
                    continue;
                }
            }
            let Some(next) = tokens.get(j).filter(|t| !t.after_break) else {
                continue;
            };
            let called = match next.kind {
                TokenKind::Punct(b'(') => {
                    // `get()` and `set(value)` of a property are not calls.
                    !(matches!(name, "get" | "set") && !is(before, b'.'))
                }
                // `name { … }`, but not the body after `: Type`.
                TokenKind::Punct(b'{') => {
                    !is(before, b':')
                        && !(is(before, b'.')
                            && before_that.is_some_and(|t| t.kind == TokenKind::Name)
                            && k >= 3
                            && (is(tokens.get(k - 3), b':') || is(tokens.get(k - 3), b'.')))
                }
                _ => false,
            };
            if !called {
                continue;
            }
            let (line, col) = self.position(token.start);
            if recorded.contains(&(line, col)) {
                continue;
            }
            // An enum entry with arguments declares; it does not call.
            let declares = self
                .out
                .symbols
                .iter()
                .any(|s| s.line_start == line && s.name == name);
            if declares {
                continue;
            }
            let caller_index = self
                .out
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, s)| s.line_start <= line && line <= s.line_end)
                .min_by_key(|(_, s)| s.line_end - s.line_start)
                .map(|(index, _)| index);
            let caller_name = caller_index
                .map(|i| self.out.symbols[i].qualified_name.clone())
                .unwrap_or_else(|| "<module>".to_string());
            found.push(ParsedCall {
                caller_name,
                callee_name: name.to_string(),
                line,
                col: Some(col),
                form: if is(before, b'.') {
                    CallForm::Method
                } else {
                    CallForm::Free
                },
                qualifier: None,
                receiver: None,
                receiver_type: None,
                caller_index,
                module: Vec::new(),
                arg_count: None,
            });
        }
        for name in unread {
            self.out.bindings.push(ParsedBinding {
                module: Vec::new(),
                name: name.to_string(),
                target: vec![UNREAD.to_string()],
                kind: BindingKind::Child,
                is_public: false,
            });
        }
        self.out.calls.extend(found);
        self.out.calls.sort_by_key(|c| (c.line, c.col));
    }
}

/// Words that are followed by `(` or `{` without being called.
const NOT_CALLED: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "when",
    "do",
    "try",
    "catch",
    "finally",
    "return",
    "throw",
    "fun",
    "class",
    "interface",
    "object",
    "val",
    "var",
    "is",
    "in",
    "as",
    "super",
    "this",
    "constructor",
    "init",
    "typealias",
    "package",
    "import",
    "where",
    "by",
    "companion",
    "null",
    "true",
    "false",
    "break",
    "continue",
    "enum",
    "data",
    "annotation",
    "value",
    "inner",
    "operator",
    "const",
    "reified",
    "dynamic",
    "expect",
    "actual",
];

#[derive(Clone, Copy, PartialEq)]
enum TokenKind {
    Name,
    Punct(u8),
}

#[derive(Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    kind: TokenKind,
    /// A line break comes before it.
    after_break: bool,
}

/// Names and punctuation of Kotlin text, without comments, literals and
/// the text of strings; the code inside `${…}` is kept.
fn tokens(source: &str) -> Vec<Token> {
    let mut out = Vec::new();
    code_tokens(source.as_bytes(), 0, false, &mut out);
    out
}

/// Read code from `start`; stops after the `}` that closes a `${` when
/// `in_template`. Returns where it stopped.
fn code_tokens(bytes: &[u8], start: usize, in_template: bool, out: &mut Vec<Token>) -> usize {
    let mut i = start;
    let mut depth = 0usize;
    let mut after_break = false;
    while i < bytes.len() {
        let byte = bytes[i];
        match byte {
            b'\n' => {
                after_break = true;
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    after_break |= bytes[i] == b'\n';
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            b'"' => i = string_tokens(bytes, i, out),
            b'\'' => {
                // A character literal: `'a'`, `'\n'`, `'A'`.
                let close = (i + 2..(i + 9).min(bytes.len())).find(|&j| bytes[j] == b'\'');
                i = match close {
                    Some(close) if bytes[i + 1] != b'\\' && close != i + 2 => i + 1,
                    Some(close) => close + 1,
                    None => i + 1,
                };
            }
            b'`' => {
                let end = (i + 1..bytes.len())
                    .find(|&j| bytes[j] == b'`' || bytes[j] == b'\n')
                    .unwrap_or(bytes.len());
                let end = (end + 1).min(bytes.len());
                out.push(Token {
                    start: i,
                    end,
                    kind: TokenKind::Name,
                    after_break,
                });
                after_break = false;
                i = end;
            }
            _ if byte.is_ascii_digit() => {
                while i < bytes.len() && (is_name_byte(bytes[i]) || bytes[i] == b'.') {
                    // `1..2` is a range, not a number.
                    if bytes[i] == b'.' && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                        break;
                    }
                    i += 1;
                }
            }
            _ if is_name_byte(byte) => {
                let end = (i..bytes.len())
                    .find(|&j| !is_name_byte(bytes[j]))
                    .unwrap_or(bytes.len());
                out.push(Token {
                    start: i,
                    end,
                    kind: TokenKind::Name,
                    after_break,
                });
                after_break = false;
                i = end;
            }
            _ => {
                if byte == b'{' {
                    depth += 1;
                } else if byte == b'}' {
                    if depth == 0 && in_template {
                        return i + 1;
                    }
                    depth = depth.saturating_sub(1);
                }
                out.push(Token {
                    start: i,
                    end: i + 1,
                    kind: TokenKind::Punct(byte),
                    after_break,
                });
                after_break = false;
                i += 1;
            }
        }
    }
    i
}

/// Skip a string literal that opens at `start`, reading the code of its
/// `${…}` parts. Returns the index after it.
fn string_tokens(bytes: &[u8], start: usize, out: &mut Vec<Token>) -> usize {
    let raw = bytes[start..].starts_with(b"\"\"\"");
    let mut i = start + if raw { 3 } else { 1 };
    while i < bytes.len() {
        match bytes[i] {
            b'"' if raw => {
                if bytes[i..].starts_with(b"\"\"\"") {
                    i += 3;
                    // More quotes belong to the text.
                    while bytes.get(i) == Some(&b'"') {
                        i += 1;
                    }
                    return i;
                }
                i += 1;
            }
            b'"' => return i + 1,
            b'\n' if !raw => return i,
            b'\\' if !raw => i += 2,
            b'$' if bytes.get(i + 1) == Some(&b'{') => i = code_tokens(bytes, i + 2, true, out),
            _ => i += 1,
        }
    }
    i
}

/// `T::class`.
fn class_object(of: TypeExpr) -> TypeExpr {
    TypeExpr::Named {
        path: vec![
            "kotlin".to_string(),
            "reflect".to_string(),
            "KClass".to_string(),
        ],
        args: vec![of],
    }
}

/// `x!!`, the left side of `?:` and the receiver of `?.`: the value,
/// known not to be null.
fn non_null(ty: TypeExpr) -> TypeExpr {
    match ty {
        TypeExpr::Named { path, mut args } if path.len() == 1 && path[0] == NULLABLE => {
            args.pop().unwrap_or(TypeExpr::Unknown)
        }
        // A type written out says whether it may be null.
        written @ (TypeExpr::Named { .. } | TypeExpr::Unknown) => written,
        // What a name or a call gives is for the resolver to find.
        other => TypeExpr::Named {
            path: vec![NON_NULL.to_string()],
            args: vec![other],
        },
    }
}
