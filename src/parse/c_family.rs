//! C and C++ parser.
//!
//! One walker reads both grammars: the C++ grammar extends the C grammar,
//! and the two share the node kinds read here. It records
//!
//! - definitions and declarations: functions, methods (in the class or out
//!   of line), constructors, destructors, operators, classes, structs,
//!   unions, enums, namespaces, type aliases and macros;
//! - what declarations say about types: fields, file-level variables,
//!   return and parameter types, base classes, `#include`s and
//!   `using`-directives;
//! - every call written with a name, with the type of its receiver as far
//!   as the declarations in scope tell it.
//!
//! Nothing is preprocessed. A macro that stands where the grammar allows no
//! name (`class EXPORT Name`, `int n GUARDED_BY(mu);`) is blanked before the
//! file is read (see [`without_attribute_macros`]); both branches of an
//! `#if` are read, except `#if 0`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use tree_sitter::{Node, Parser, Tree};

use crate::parse::types::{
    BindingKind, CallForm, FieldKind, HeritageKind, Language, ParseResult, ParsedBinding,
    ParsedCall, ParsedField, ParsedHeritage, ParsedImport, ParsedSymbol, SymbolFacts, SymbolKind,
    TypeExpr,
};
use crate::parse::LanguageParser;

/// Path segment of an anonymous namespace in `SymbolFacts::module`.
pub const ANONYMOUS_NAMESPACE: &str = "{anonymous}";

/// Decorator of a function declared without a body: a prototype, or a
/// member function declared in its class and defined elsewhere.
pub const DECLARATION: &str = "declaration";
/// Decorator of `virtual … = 0;`.
pub const PURE_VIRTUAL: &str = "pure_virtual";
/// Decorator of a `#define`.
pub const MACRO: &str = "macro";
/// Decorator of a `#define` with a parameter list.
pub const FUNCTION_LIKE: &str = "function_like";
/// Decorator of a `static` function or member.
pub const STATIC: &str = "static";
/// Decorator of a function that takes any number of further arguments.
pub const VARIADIC: &str = "variadic";
/// Decorator prefix: how many trailing parameters have a default value.
pub const DEFAULTS: &str = "defaults:";
/// Decorator of a function defined inside a class as its friend.
pub const FRIEND: &str = "friend";
/// Decorator of a function whose head a macro wrote: `TEST(a, b) { … }`.
/// It has no return type and is no constructor, so what it defines, and in
/// which class, cannot be read.
pub const MACRO_DEFINED: &str = "macro_defined";
/// Decorator prefix: a macro written among the specifiers of a function
/// (`local int f()`, `int EXPORTED f()`). What the macro expands to says
/// whether the function is `static`.
pub const SPECIFIER: &str = "specifier:";

/// First segment of the target of a binding that records a name passed to
/// a macro at file level (`DEFINE_METHOD(type, name) { … }`): the macro,
/// whose name is the second segment, may define a function of that name.
pub const MACRO_ARGUMENT: &str = "#macro";

/// First segment of the target of a binding that records one branch of a
/// preprocessor conditional. The binding's name is its lines
/// (`"12-40"`, from the directive that opens the branch to the one that
/// ends it); the other segments are the tests that hold in the branch, as
/// written (`defined(X)`, `!defined(X)`). An include guard is none.
pub const CONDITIONAL: &str = "#if";

/// First segment of the target of a binding that records an `#include`
/// written in one branch of a conditional whose other branches include
/// something else. The binding's name is what is included; the other
/// segments are the includes of the other branches, all as written with
/// their brackets or quotes, then an empty segment, then the test of the
/// branch the include stands in (for `#else`, the contrary of each test
/// before it).
pub const ALTERNATIVE: &str = "#unless";

/// `TypeExpr::Named` path of a pointer or array; the one argument is what
/// it points to.
pub const POINTER: &str = "*";
/// `TypeExpr::Named` path of a function pointer, lambda or other value that
/// is called without naming a function.
pub const CALLABLE: &str = "#fn";
/// `TypeExpr::Named` path of the class a member function belongs to.
pub const SELF_TYPE: &str = "Self";

/// A pointer to (or array of) `to`.
pub fn pointer(to: TypeExpr) -> TypeExpr {
    TypeExpr::Named {
        path: vec![POINTER.to_string()],
        args: vec![to],
    }
}

/// A function pointer, lambda or other callable value.
pub fn callable() -> TypeExpr {
    TypeExpr::named(CALLABLE)
}

/// How deep a locally inferred type description may nest.
const MAX_TYPE_DEPTH: usize = 12;
/// How deep the description of an argument's type may nest.
const MAX_ARGUMENT_DEPTH: usize = 6;

/// What a call site says about types, as stored in `ParsedCall::receiver_type`:
/// the receiver's type alone when no argument's type can be read, otherwise
/// a tuple of the receiver (an empty tuple when the call has none) and the
/// type of each argument, `Unknown` where it cannot be read.
fn call_site(receiver: Option<TypeExpr>, arguments: Vec<TypeExpr>) -> Option<TypeExpr> {
    let receiver = receiver.filter(|t| t.depth() <= MAX_TYPE_DEPTH);
    let arguments: Vec<TypeExpr> = arguments
        .into_iter()
        .map(|a| {
            if a.depth() > MAX_ARGUMENT_DEPTH {
                TypeExpr::Unknown
            } else {
                a
            }
        })
        .collect();
    if arguments.iter().all(TypeExpr::is_unknown) {
        return receiver;
    }
    let mut parts = vec![receiver.unwrap_or(TypeExpr::Tuple(Vec::new()))];
    parts.extend(arguments);
    Some(TypeExpr::Tuple(parts))
}

/// The receiver's type and the argument types of a stored call site: the
/// inverse of what the parser writes to `ParsedCall::receiver_type`.
pub fn call_site_parts(stored: Option<&TypeExpr>) -> (Option<&TypeExpr>, &[TypeExpr]) {
    match stored {
        Some(TypeExpr::Tuple(parts)) => match parts.split_first() {
            Some((TypeExpr::Tuple(none), arguments)) if none.is_empty() => (None, arguments),
            Some((receiver, arguments)) => (Some(receiver), arguments),
            None => (None, &[]),
        },
        other => (other, &[]),
    }
}

/// One parser for both: the C++ grammar extends the C grammar, and the two
/// share the node kinds this module reads.
pub struct CFamilyParser {
    language: Language,
}

impl CFamilyParser {
    pub fn c() -> Self {
        Self {
            language: Language::C,
        }
    }

    pub fn cpp() -> Self {
        Self {
            language: Language::Cpp,
        }
    }
}

impl LanguageParser for CFamilyParser {
    fn language(&self) -> Language {
        self.language
    }

    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult> {
        let cpp = self.language == Language::Cpp;
        let mut parser = Parser::new();
        if cpp {
            parser.set_language(&tree_sitter_cpp::LANGUAGE.into())?;
        } else {
            parser.set_language(&tree_sitter_c::LANGUAGE.into())?;
        }
        let Prepared {
            text,
            tree,
            specifiers,
            mut passed,
            branches,
            unless,
        } = without_attribute_macros(&mut parser, source, file_path)?;
        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        let mut walker = Walker {
            src: &text,
            cpp,
            out: ParseResult {
                syntax_error_count: crate::parse::count_syntax_errors(root),
                syntax_error_line: crate::parse::first_syntax_error_line(root),
                ..ParseResult::default()
            },
            defs: Vec::new(),
            scopes: Vec::new(),
            type_params: Vec::new(),
            template_head: None,
            specifiers,
        };
        walker.visit(root);
        let mut out = walker.out;
        for found in macro_invocations(root, &text).names {
            if !passed.contains(&found) {
                passed.push(found);
            }
        }
        let note = |name: String, marker: &str, rest: Vec<String>| ParsedBinding {
            module: Vec::new(),
            name,
            target: std::iter::once(marker.to_string()).chain(rest).collect(),
            kind: BindingKind::Item,
            is_public: false,
        };
        for (macro_name, name) in passed {
            out.bindings
                .push(note(name, MACRO_ARGUMENT, vec![macro_name]));
        }
        for (first, last, tests) in branches {
            out.bindings
                .push(note(format!("{first}-{last}"), CONDITIONAL, tests));
        }
        for (path, others) in unless {
            out.bindings.push(note(path, ALTERNATIVE, others));
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Macros that stand in for attributes
// ---------------------------------------------------------------------------

/// The text the parser reads for a file: the source with the macros and
/// preprocessor lines blanked that would make the grammar read it as
/// something else. Same length, same lines. For looking at what was done
/// to a file that parses badly.
pub fn text_as_read(source: &str, language: Language) -> anyhow::Result<String> {
    let mut parser = Parser::new();
    if language == Language::Cpp {
        parser.set_language(&tree_sitter_cpp::LANGUAGE.into())?;
    } else {
        parser.set_language(&tree_sitter_c::LANGUAGE.into())?;
    }
    let prepared = without_attribute_macros(&mut parser, source, "source")?;
    Ok(prepared.text.into_owned())
}

fn parse_text(parser: &mut Parser, text: &str, file_path: &str) -> anyhow::Result<Tree> {
    parser
        .parse(text, None)
        .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))
}

/// Parse `source` after blanking the macros that stand where the language
/// allows no name. Returns the text that was parsed (same length, same
/// lines) and its tree.
///
/// Without a preprocessor an export or annotation macro is one name too
/// many, and the grammar reads the declaration around it as something else:
///
/// - `class EXPORT Name {`: two names after the class keyword. The first is
///   blanked.
/// - `int n GUARDED_BY(mu);`, `void f() REQUIRES(mu);`: a second declarator
///   after a complete one. `MACRO(args)` is blanked.
/// - `EXPORT int f();`, `int CALLCONV f();`: three names where a type and a
///   name are expected. The one written as macros are, without a lowercase
///   letter, is blanked, and returned as a specifier of the declaration
///   that follows it.
///
/// A rewrite is kept only when the file then parses with fewer errors (no
/// more, for the first rule).
fn without_attribute_macros<'s>(
    parser: &mut Parser,
    source: &'s str,
    file_path: &str,
) -> anyhow::Result<Prepared<'s>> {
    let mut specifiers = Vec::new();
    let mut text = Cow::Borrowed(source);
    let mut tree = parse_text(parser, source, file_path)?;
    let mut errors = crate::parse::count_syntax_errors(tree.root_node());
    let surplus = conditionals(source);
    let line_of = line_numbers(source);
    let branches = surplus
        .branches
        .iter()
        .map(|(span, tests)| (line_of(span.start), line_of(span.end), tests.clone()))
        .collect();
    let unless = surplus.unless.clone();

    // A file that does not parse cleanly is read once more without its
    // preprocessor conditionals: every branch as plain text. That is kept
    // when it leaves fewer syntax errors, or braces closer to balanced.
    if errors > 0 && !surplus.is_empty() {
        let candidate = surplus.removed_from(source);
        let reparsed = parse_text(parser, &candidate, file_path)?;
        let remaining = crate::parse::count_syntax_errors(reparsed.root_node());
        let balance = conditionals(&candidate).balance;
        if remaining < errors || balance.abs() < surplus.balance.abs() {
            text = Cow::Owned(candidate);
            tree = reparsed;
            errors = remaining;
        }
    }

    let ranges = class_key_macros(&text);
    if !ranges.is_empty() {
        let candidate = blank(&text, &ranges);
        let reparsed = parse_text(parser, &candidate, file_path)?;
        let remaining = crate::parse::count_syntax_errors(reparsed.root_node());
        if remaining <= errors {
            text = Cow::Owned(candidate);
            tree = reparsed;
            errors = remaining;
        }
    }

    // Macro invocations that stand alone between declarations.
    let invocations = macro_invocations(tree.root_node(), &text);
    let passed = invocations.names;
    if !invocations.alone.is_empty() {
        let candidate = blank(&text, &invocations.alone);
        let reparsed = parse_text(parser, &candidate, file_path)?;
        let remaining = crate::parse::count_syntax_errors(reparsed.root_node());
        if remaining <= errors {
            text = Cow::Owned(candidate);
            tree = reparsed;
            errors = remaining;
        }
    }

    // Macros written around the return type or after the parameters.
    if !invocations.beside.is_empty() {
        let candidate = blank(&text, &invocations.beside);
        let reparsed = parse_text(parser, &candidate, file_path)?;
        let remaining = crate::parse::count_syntax_errors(reparsed.root_node());
        if remaining <= errors {
            text = Cow::Owned(candidate);
            tree = reparsed;
            errors = remaining;
        }
    }

    // Macros among the specifiers, then the parentheses around declared
    // names, then the macros that only show without those.
    for pass in 0..2 {
        for _ in 0..4 {
            if crate::parse::ensure_walkable(tree.root_node(), file_path).is_err() {
                break;
            }
            let mut found = Vec::new();
            misplaced_macros(tree.root_node(), &text, None, 0, &mut found);
            if found.is_empty() {
                break;
            }
            let ranges: Vec<Range<usize>> = found.iter().map(|m| m.range.clone()).collect();
            let candidate = blank(&text, &ranges);
            let reparsed = parse_text(parser, &candidate, file_path)?;
            let remaining = crate::parse::count_syntax_errors(reparsed.root_node());
            // A shape the language does not have is no syntax error to the
            // grammar: removing it need not lower the count.
            let impossible = found.iter().any(|m| m.impossible);
            if remaining > errors || (remaining == errors && !impossible) {
                break;
            }
            for misplaced in found.into_iter().filter(|m| m.specifier) {
                let name = text
                    .get(misplaced.range.clone())
                    .unwrap_or_default()
                    .to_string();
                specifiers.push((misplaced.range, name));
            }
            text = Cow::Owned(candidate);
            tree = reparsed;
            errors = remaining;
        }
        if pass > 0 {
            break;
        }
        // `Number (version) (State *L);`: parentheses around the name keep
        // a macro of that name from expanding, and make the grammar read a
        // call of a call. Without them it is the same declaration.
        let wrapped = macro_invocations(tree.root_node(), &text).wrapped;
        if wrapped.is_empty() {
            break;
        }
        let candidate = blank(&text, &wrapped);
        let reparsed = parse_text(parser, &candidate, file_path)?;
        let remaining = crate::parse::count_syntax_errors(reparsed.root_node());
        if remaining > errors {
            break;
        }
        text = Cow::Owned(candidate);
        tree = reparsed;
        errors = remaining;
    }
    specifiers.sort_by_key(|(range, _)| range.start);
    Ok(Prepared {
        text,
        tree,
        specifiers,
        passed,
        branches,
        unless,
    })
}

/// The 1-based line of a byte offset of `source`.
fn line_numbers(source: &str) -> impl Fn(usize) -> u32 {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    move |offset: usize| starts.partition_point(|&start| start <= offset) as u32
}

/// A file as it is read: see [`without_attribute_macros`].
struct Prepared<'s> {
    /// The source with what was taken out replaced by spaces.
    text: Cow<'s, str>,
    tree: Tree,
    /// The macros taken out from among the specifiers of a declaration.
    specifiers: Vec<(Range<usize>, String)>,
    /// `(macro, name)` for the names passed to macros where declarations
    /// stand, before any of those macros was taken out.
    passed: Vec<(String, String)>,
    /// The branches of the preprocessor conditionals: first line, last
    /// line, and the tests that hold there.
    branches: Vec<(u32, u32, Vec<String>)>,
    /// See [`ALTERNATIVE`].
    unless: Vec<(String, Vec<String>)>,
}

/// A macro found where the grammar allows no name.
struct Misplaced {
    range: Range<usize>,
    /// It stands among the specifiers of a declaration (`EXPORT int f()`),
    /// not after its declarator (`int n GUARDED_BY(mu)`).
    specifier: bool,
    /// With it the declaration reads as something the language does not
    /// have, such as a function that returns a function.
    impossible: bool,
}

/// `text` with the given byte ranges replaced by spaces; line breaks stay.
fn blank(text: &str, ranges: &[Range<usize>]) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for range in ranges {
        for byte in &mut bytes[range.start.min(text.len())..range.end.min(text.len())] {
            if *byte != b'\n' && *byte != b'\r' {
                *byte = b' ';
            }
        }
    }
    // Whole characters are replaced by ASCII spaces, so this cannot fail;
    // fall back to the original text rather than panic if it somehow does.
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_string())
}

/// A name with no lowercase letter, as macros are conventionally written.
fn macro_like(name: &str) -> bool {
    name.len() >= 2
        && name.bytes().any(|b| b.is_ascii_uppercase())
        && !name.bytes().any(|b| b.is_ascii_lowercase())
}

#[derive(Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
    word: bool,
}

/// Words and punctuation of a source file, without comments, literals and
/// preprocessor lines.
fn tokens(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line_start = true;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line_start = true;
            i += 1;
        } else if b.is_ascii_whitespace() {
            i += 1;
        } else if line_start && b == b'#' {
            // A directive runs to the end of its line, continued by `\`.
            while i < bytes.len() && bytes[i] != b'\n' {
                if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                i += 1;
            }
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if b == b'"' || b == b'\'' {
            line_start = false;
            i += 1;
            while i < bytes.len() && bytes[i] != b && bytes[i] != b'\n' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
        } else if b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80 {
            line_start = false;
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] >= 0x80
                    // A digit separator: `1'000`.
                    || (bytes[i] == b'\''
                        && bytes[start].is_ascii_digit()
                        && bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric)))
            {
                i += 1;
            }
            out.push(Token {
                start,
                end: i,
                word: !bytes[start].is_ascii_digit(),
            });
        } else {
            line_start = false;
            let end = if bytes[i..].starts_with(b"::") {
                i + 2
            } else {
                i + 1
            };
            out.push(Token {
                start: i,
                end,
                word: false,
            });
            i = end;
        }
    }
    out
}

/// One branch of `#if … #elif … #else … #endif`.
#[derive(Default)]
struct Branch {
    /// `#if 0`: never compiled.
    never: bool,
    /// Where its text begins and ends.
    span: Range<usize>,
    /// `}` that close a block opened before the branch.
    closes: Vec<usize>,
    /// `{` that are still open where the branch ends.
    opens: Vec<usize>,
    /// Where the directive that opens it begins.
    from: usize,
    /// The tests that hold in it: its own, and for `#elif` and `#else`
    /// the contrary of those before it.
    tests: Vec<String>,
    /// What it includes, as written, with brackets or quotes.
    includes: Vec<String>,
}

/// A preprocessor conditional: its directive lines and its branches.
#[derive(Default)]
struct Conditional {
    directives: Vec<Range<usize>>,
    branches: Vec<Branch>,
    /// The tests of the branches so far.
    tested: Vec<String>,
    /// `#ifndef NAME` with nothing after it yet: the name.
    guards: Option<String>,
    /// `#ifndef NAME` followed by `#define NAME`: an include guard.
    guard: bool,
}

/// A test of `#if`, `#ifdef` and the like, written one way: `#ifdef X`,
/// `#if defined X` and `#if defined(X)` are the same test.
fn condition_key(word: &str, condition: &str) -> String {
    let name: String = condition
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    match word {
        "ifdef" | "elifdef" => return format!("defined({name})"),
        "ifndef" | "elifndef" => return format!("!defined({name})"),
        _ => {}
    }
    let mut out = String::new();
    let mut rest = condition;
    while let Some(at) = rest.find("defined") {
        let (before, after) = rest.split_at(at);
        out.push_str(before);
        out.push_str("defined");
        let after = &after["defined".len()..];
        let bare = after.trim_start();
        let word_ends = before
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        let name: String = bare
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if word_ends && !name.is_empty() && bare.len() < after.len() {
            out.push_str(&format!("({name})"));
            rest = &bare[name.len()..];
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The contrary of a test, written so that the contrary of `!defined(X)`
/// is `defined(X)`.
fn contrary(test: &str) -> String {
    let simple = |test: &str| {
        test.strip_prefix("defined(")
            .and_then(|rest| rest.strip_suffix(')'))
            .unwrap_or(test)
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_')
    };
    match test.strip_prefix('!') {
        Some(rest) if simple(rest) => rest.to_string(),
        _ if simple(test) => format!("!{test}"),
        _ => format!("!({test})"),
    }
}

/// What to take out of a file to read it without its preprocessor
/// conditionals: see [`conditionals`].
#[derive(Default)]
struct Surplus {
    /// Directive lines and branches that are never compiled.
    blank: Vec<Range<usize>>,
    /// `{` of branches that are alternatives to the one kept.
    opens: Vec<usize>,
    /// Opening minus closing braces of the whole file.
    balance: i64,
    /// The branches of the conditionals, an include guard apart: where
    /// each begins and ends, and the tests that hold in it.
    branches: Vec<(Range<usize>, Vec<String>)>,
    /// Includes written in a branch whose sister branches include
    /// something else: the include, and what the others include.
    unless: Vec<(String, Vec<String>)>,
}

impl Surplus {
    fn is_empty(&self) -> bool {
        self.blank.is_empty() && self.opens.is_empty()
    }

    /// The text without it. A surplus `{` becomes `;`, so that the
    /// statement it began (`if (slow(a)) {`) still ends.
    fn removed_from(&self, text: &str) -> String {
        let mut bytes = blank(text, &self.blank).into_bytes();
        for &at in &self.opens {
            if let Some(byte) = bytes.get_mut(at) {
                *byte = b';';
            }
        }
        String::from_utf8(bytes).unwrap_or_else(|_| text.to_string())
    }
}

/// The preprocessor conditionals of a file, as what has to go so that it
/// reads as plain text.
///
/// The compiler reads one branch of `#if … #else … #endif`. The grammar
/// reads them one after the other, as the content of one node, and that
/// fails where the branches do not stand on their own:
///
/// ```c
/// #if defined(FAST)
///   if (quick(a)) {
/// #else
///   if (slow(a)) {
/// #endif
///     …
///   }
/// ```
///
/// Two blocks are opened and one is closed, so the rest of the file ends
/// up inside the function; a block that begins inside the conditional and
/// ends outside it has no place in the tree either, nor has a conditional
/// in the middle of an expression or an initialiser.
///
/// Without the directive lines every branch is plain text, read one after
/// the other. Where the branches open or close blocks on their own, the
/// braces of the first branch that can be compiled stand and the other
/// branches lose theirs but keep their statements. A branch under `#if 0`
/// goes altogether.
fn conditionals(source: &str) -> Surplus {
    let mut surplus = Surplus::default();
    let bytes = source.as_bytes();
    let mut open: Vec<Conditional> = Vec::new();
    let mut i = 0;
    let mut line_start = true;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line_start = true;
            i += 1;
        } else if b.is_ascii_whitespace() {
            i += 1;
        } else if line_start && b == b'#' {
            let hash = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                i += 1;
            }
            let directive = source.get(hash + 1..i).unwrap_or_default().trim_start();
            let word: String = directive
                .chars()
                .take_while(|c| c.is_ascii_alphabetic())
                .collect();
            let condition = directive[word.len()..]
                .split("//")
                .next()
                .and_then(|rest| rest.split("/*").next())
                .unwrap_or_default()
                .trim();
            let branch = |never: bool, tests: Vec<String>| Branch {
                never,
                span: i..i,
                from: hash,
                tests,
                ..Branch::default()
            };
            // `#ifndef NAME` and then `#define NAME` is an include guard.
            if let Some(enclosing) = open.last_mut() {
                let guarded = enclosing.guards.take();
                let defined: String = condition
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                enclosing.guard |= word == "define" && guarded == Some(defined);
            }
            match word.as_str() {
                "if" | "ifdef" | "ifndef" => {
                    let test = condition_key(&word, condition);
                    let name = test
                        .strip_prefix("!defined(")
                        .map(|n| n.trim_end_matches(')'));
                    open.push(Conditional {
                        directives: std::iter::once(hash..i).collect(),
                        branches: vec![branch(
                            word == "if" && condition == "0",
                            vec![test.clone()],
                        )],
                        guards: name.filter(|_| word == "ifndef").map(str::to_string),
                        tested: vec![test],
                        guard: false,
                    })
                }
                "elif" | "else" | "elifdef" | "elifndef" => {
                    if let Some(conditional) = open.last_mut() {
                        if let Some(previous) = conditional.branches.last_mut() {
                            previous.span.end = hash;
                        }
                        let mut tests: Vec<String> =
                            conditional.tested.iter().map(|t| contrary(t)).collect();
                        if word != "else" {
                            let test = condition_key(&word, condition);
                            tests.push(test.clone());
                            conditional.tested.push(test);
                        }
                        conditional.directives.push(hash..i);
                        conditional.branches.push(branch(false, tests));
                    }
                }
                "endif" => {
                    if let Some(mut conditional) = open.pop() {
                        if let Some(previous) = conditional.branches.last_mut() {
                            previous.span.end = hash;
                        }
                        conditional.directives.push(hash..i);
                        let mut included: Vec<String> = Vec::new();
                        for (nth, branch) in conditional.branches.iter().enumerate() {
                            if !conditional.guard {
                                surplus
                                    .branches
                                    .push((branch.from..branch.span.end, branch.tests.clone()));
                            }
                            let others: Vec<String> = conditional
                                .branches
                                .iter()
                                .enumerate()
                                .filter(|(other, _)| *other != nth)
                                .flat_map(|(_, b)| b.includes.iter().cloned())
                                .collect();
                            for include in &branch.includes {
                                let mut others: Vec<String> =
                                    others.iter().filter(|o| *o != include).cloned().collect();
                                others.dedup();
                                if !others.is_empty() && !conditional.guard {
                                    let own = match conditional.tested.get(nth) {
                                        Some(test) => vec![test.clone()],
                                        None => branch.tests.clone(),
                                    };
                                    others.push(String::new());
                                    others.extend(own);
                                    surplus.unless.push((include.clone(), others));
                                }
                            }
                            included.extend(branch.includes.iter().cloned());
                        }
                        let mut parent = open.last_mut().and_then(|c| c.branches.last_mut());
                        if let (Some(parent), false) = (parent.as_mut(), conditional.guard) {
                            parent.includes.extend(included);
                        }
                        settle(conditional, parent, &mut surplus);
                    }
                }
                "include" => {
                    let written: String = match condition.chars().next() {
                        Some('<') => condition
                            .split_inclusive('>')
                            .next()
                            .unwrap_or_default()
                            .into(),
                        Some('"') => {
                            let inner = condition[1..].split('"').next().unwrap_or_default();
                            format!("\"{inner}\"")
                        }
                        _ => String::new(),
                    };
                    let branch = open.last_mut().and_then(|c| c.branches.last_mut());
                    if let (Some(branch), false) = (branch, written.is_empty()) {
                        branch.includes.push(written);
                    }
                }
                _ => {}
            }
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            while i < bytes.len() && !bytes[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if b == b'"' || b == b'\'' {
            line_start = false;
            // A digit separator (`1'000`) is no character literal.
            let separator = b == b'\'' && i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            i += 1;
            if !separator {
                while i < bytes.len() && bytes[i] != b && bytes[i] != b'\n' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(bytes.len());
            }
        } else {
            line_start = false;
            surplus.balance += i64::from(b == b'{') - i64::from(b == b'}');
            if let Some(branch) = open.last_mut().and_then(|c| c.branches.last_mut()) {
                if b == b'{' {
                    branch.opens.push(i);
                } else if b == b'}' && branch.opens.pop().is_none() {
                    branch.closes.push(i);
                }
            }
            i += 1;
        }
    }
    surplus.blank.sort_by_key(|range| range.start);
    surplus
}

/// At `#endif`: the directive lines go. Where a branch opens or closes a
/// block on its own, the braces of the conditional are those of the first
/// branch that can be compiled, which the enclosing branch inherits.
fn settle(conditional: Conditional, parent: Option<&mut Branch>, surplus: &mut Surplus) {
    surplus.blank.extend(conditional.directives);
    let kept = conditional.branches.iter().position(|b| !b.never);
    let mut inherited = None;
    for (index, branch) in conditional.branches.into_iter().enumerate() {
        if branch.never {
            surplus.blank.push(branch.span);
        } else if Some(index) == kept {
            inherited = Some(branch);
        } else {
            surplus
                .blank
                .extend(branch.closes.iter().map(|&at| at..at + 1));
            surplus.opens.extend(branch.opens);
        }
    }
    let (Some(parent), Some(kept)) = (parent, inherited) else {
        return;
    };
    for close in kept.closes {
        if parent.opens.pop().is_none() {
            parent.closes.push(close);
        }
    }
    parent.opens.extend(kept.opens);
}

/// `class EXPORT Name {`: the language allows one name after `class`,
/// `struct` or `union` (and `final` after it), so the first of two is a
/// macro. Returns the ranges of such macros, with their arguments.
fn class_key_macros(source: &str) -> Vec<Range<usize>> {
    if !["class", "struct", "union"]
        .iter()
        .any(|key| source.contains(key))
    {
        return Vec::new();
    }
    let tokens = tokens(source);
    let text = |t: &Token| &source[t.start..t.end];
    let mut out = Vec::new();
    for (i, key) in tokens.iter().enumerate() {
        if !key.word || !matches!(text(key), "class" | "struct" | "union") {
            continue;
        }
        let Some(first) = tokens.get(i + 1).filter(|t| t.word) else {
            continue;
        };
        let mut next = i + 2;
        let mut end = first.end;
        if tokens.get(next).is_some_and(|t| text(t) == "(") {
            let mut depth = 0usize;
            while let Some(t) = tokens.get(next) {
                match text(t) {
                    "(" => depth += 1,
                    ")" => depth -= 1,
                    _ => {}
                }
                next += 1;
                if depth == 0 {
                    end = t.end;
                    break;
                }
            }
        }
        let Some(second) = tokens.get(next).filter(|t| t.word) else {
            continue;
        };
        if matches!(text(second), "final" | "const" | "volatile") {
            continue;
        }
        let after = tokens.get(next + 1).map(text).unwrap_or_default();
        // `struct stat info;` declares a variable; `class EXPORT Name;`
        // differs from it only in how the first name is written.
        let opens =
            matches!(after, "{" | ":" | "final") || (after == ";" && macro_like(text(first)));
        if opens {
            out.push(first.start..end);
        }
    }
    out
}

fn ends_without_semicolon(node: Node) -> bool {
    node.child_count()
        .checked_sub(1)
        .and_then(|last| node.child(last))
        .is_some_and(|last| last.is_missing())
}

/// The function declarator of a declaration when an ERROR node stands right
/// before it, with the last node of that error.
fn declarator_after_error(node: Node) -> Option<(Node, Node)> {
    let mut cursor = node.walk();
    for child in node.children_by_field_name("declarator", &mut cursor) {
        let mut current = child;
        for _ in 0..16 {
            match current.kind() {
                "function_declarator" => {
                    let before = current.prev_sibling().filter(|p| p.is_error())?;
                    let stranded = before
                        .named_child_count()
                        .checked_sub(1)
                        .and_then(|last| before.named_child(last))?;
                    return Some((current, stranded));
                }
                "pointer_declarator" | "init_declarator" | "array_declarator" => {
                    match current.child_by_field_name("declarator") {
                        Some(inner) => current = inner,
                        None => break,
                    }
                }
                "reference_declarator" => match last_named_child(current) {
                    Some(inner) => current = inner,
                    None => break,
                },
                _ => break,
            }
        }
    }
    None
}

/// `A B (name) (params)` read as a function `B` that takes `name` and
/// returns a function: the declarator of a function declarator is a
/// function declarator. Returns the inner one.
fn function_returning_function(declarator: Node) -> Option<Node> {
    let mut current = declarator;
    for _ in 0..16 {
        match current.kind() {
            "function_declarator" => {
                return current
                    .child_by_field_name("declarator")
                    .filter(|inner| inner.kind() == "function_declarator");
            }
            "pointer_declarator" | "init_declarator" => {
                current = current.child_by_field_name("declarator")?;
            }
            "reference_declarator" => current = last_named_child(current)?,
            _ => return None,
        }
    }
    None
}

fn returns_function(node: Node) -> bool {
    let mut cursor = node.walk();
    let found = node
        .children_by_field_name("declarator", &mut cursor)
        .any(|d| function_returning_function(d).is_some());
    found
}

/// `MACRO type *name(params)`: the type stands alone in an error after
/// what was read as the type.
fn type_in_error(node: Node) -> bool {
    let Some(type_node) = node.child_by_field_name("type") else {
        return false;
    };
    let mut cursor = node.walk();
    let found = node.children(&mut cursor).any(|c| {
        c.is_error() && c.start_byte() >= type_node.end_byte() && c.named_child_count() == 1
    });
    found
}

/// The name of a function declarator and the range of `name(params)`, when
/// the name is a plain one.
fn plainly_named(declarator: Node) -> Option<(Node, Range<usize>)> {
    let name = declarator.child_by_field_name("declarator")?;
    let parameters = declarator.child_by_field_name("parameters")?;
    matches!(name.kind(), "identifier" | "field_identifier")
        .then(|| (name, name.start_byte()..parameters.end_byte()))
}

/// What the grammar read as the name of a function declarator when an error
/// stands between it and the parameters: in `A B name(params)` it reads `B`
/// as the name and strands the name.
fn misread_name(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    for child in node.children_by_field_name("declarator", &mut cursor) {
        let mut current = child;
        for _ in 0..16 {
            match current.kind() {
                "function_declarator" => {
                    let parameters = current.child_by_field_name("parameters");
                    let mut inner = current.walk();
                    let found = current
                        .children(&mut inner)
                        .take_while(|c| Some(*c) != parameters)
                        .any(|c| c.is_error());
                    return current.child_by_field_name("declarator").filter(|_| found);
                }
                "pointer_declarator" | "init_declarator" => {
                    match current.child_by_field_name("declarator") {
                        Some(inner) => current = inner,
                        None => break,
                    }
                }
                "reference_declarator" => match last_named_child(current) {
                    Some(inner) => current = inner,
                    None => break,
                },
                _ => break,
            }
        }
    }
    None
}

/// The scope and the name of a function declarator read as `scope::name`
/// where no `::` is written: the grammar supplies it when two names stand
/// in a row.
fn scope_without_colons(node: Node) -> Option<(Node, Node)> {
    let mut cursor = node.walk();
    for child in node.children_by_field_name("declarator", &mut cursor) {
        let mut current = child;
        for _ in 0..16 {
            match current.kind() {
                "function_declarator" | "pointer_declarator" | "init_declarator" => {
                    match current.child_by_field_name("declarator") {
                        Some(inner) => current = inner,
                        None => break,
                    }
                }
                "reference_declarator" => match last_named_child(current) {
                    Some(inner) => current = inner,
                    None => break,
                },
                "qualified_identifier" => {
                    let mut inner = current.walk();
                    let missing = current
                        .children(&mut inner)
                        .any(|c| c.is_missing() && c.kind() == "::");
                    let scope = current.child_by_field_name("scope");
                    let name = current.child_by_field_name("name");
                    return match (missing, scope, name) {
                        (true, Some(scope), Some(name)) => Some((scope, name)),
                        _ => None,
                    };
                }
                _ => break,
            }
        }
    }
    None
}

fn last_named_child(node: Node) -> Option<Node> {
    node.named_child_count()
        .checked_sub(1)
        .and_then(|last| node.named_child(last))
}

/// Collect the macros that stand where a declaration of a namespace or
/// class body allows no name: see [`without_attribute_macros`].
fn misplaced_macros(
    scope: Node,
    text: &str,
    class_name: Option<&str>,
    depth: usize,
    out: &mut Vec<Misplaced>,
) {
    if depth > 64 {
        return;
    }
    let node_text = |n: Node| n.utf8_text(text.as_bytes()).unwrap_or_default();
    let plain = |n: Node| {
        matches!(
            n.kind(),
            "identifier" | "field_identifier" | "type_identifier"
        )
    };
    let mut cursor = scope.walk();
    let children: Vec<Node> = scope.named_children(&mut cursor).collect();
    let mut previous: Option<Node> = None;
    for child in children {
        match child.kind() {
            "comment" => continue,
            "translation_unit"
            | "namespace_definition"
            | "linkage_specification"
            | "declaration_list"
            | "field_declaration_list"
            | "template_declaration"
            | "friend_declaration"
            | "preproc_if"
            | "preproc_ifdef"
            | "preproc_else"
            | "preproc_elif"
            | "preproc_elifdef" => misplaced_macros(child, text, class_name, depth + 1, out),
            "class_specifier" | "struct_specifier" | "union_specifier" => {
                if let Some(body) = child.child_by_field_name("body") {
                    let name = child.child_by_field_name("name").map(node_text);
                    misplaced_macros(body, text, name, depth + 1, out);
                }
            }
            "declaration" | "field_declaration" | "function_definition" => {
                if let Some(body) = child
                    .child_by_field_name("type")
                    .and_then(|t| t.child_by_field_name("body"))
                    .filter(|b| b.kind() == "field_declaration_list")
                {
                    let name = child
                        .child_by_field_name("type")
                        .and_then(|t| t.child_by_field_name("name"))
                        .map(node_text);
                    misplaced_macros(body, text, name, depth + 1, out);
                }
                let specifier = |node: Node| Misplaced {
                    range: node.byte_range(),
                    specifier: true,
                    impossible: false,
                };
                let annotation = |range: Range<usize>| Misplaced {
                    range,
                    specifier: false,
                    impossible: false,
                };
                // A type written as macros are: `MACRO type name(params)`.
                let leading = child
                    .child_by_field_name("type")
                    .filter(|t| t.kind() == "type_identifier" && macro_like(node_text(*t)));
                if let Some((scope, name)) = scope_without_colons(child) {
                    // Three names, read as `type scope::name` with the
                    // `::` missing. Before `*` or `&` the second is the
                    // type and the first a macro; otherwise the one that
                    // is no type, or is written as macros are, is.
                    let first = child
                        .child_by_field_name("type")
                        .filter(|t| t.kind() == "type_identifier");
                    let pointed = name.kind().ends_with("_declarator");
                    let second = macro_like(node_text(scope));
                    match first {
                        None => out.push(specifier(scope)),
                        Some(first) if pointed && !second => out.push(specifier(first)),
                        Some(first) if macro_like(node_text(first)) && !second => {
                            out.push(specifier(first))
                        }
                        Some(first) if second && !macro_like(node_text(first)) => {
                            out.push(specifier(scope))
                        }
                        Some(_) => {}
                    }
                } else if let Some(macro_type) = leading.filter(|_| returns_function(child)) {
                    // `MACRO type (name) (params)`, read as a function
                    // `type` that returns a function.
                    out.push(Misplaced {
                        impossible: true,
                        ..specifier(macro_type)
                    });
                } else if let Some((declarator, stranded)) = declarator_after_error(child) {
                    // Three names where the language allows two; the grammar
                    // strands the second in an error. `T name MACRO(args)`,
                    // `MACRO T name(params)` and `T MACRO name(params)` have
                    // this shape. A second declarator settles it; otherwise
                    // the name written as macros are is the macro.
                    let second = plainly_named(declarator);
                    if matches!(stranded.kind(), "function_declarator" | "init_declarator") {
                        if let Some((_, range)) = second {
                            out.push(annotation(range));
                        }
                    } else if let Some(macro_type) = leading {
                        out.push(specifier(macro_type));
                    } else if plain(stranded) {
                        match second {
                            Some((name, range)) if macro_like(node_text(name)) => {
                                out.push(annotation(range))
                            }
                            _ if macro_like(node_text(stranded)) => out.push(specifier(stranded)),
                            _ => {}
                        }
                    }
                } else if let Some(misread) = misread_name(child) {
                    // `A B name(params)` read with `B` as the name.
                    if let Some(macro_type) = leading {
                        out.push(specifier(macro_type));
                    } else if plain(misread) && macro_like(node_text(misread)) {
                        out.push(specifier(misread));
                    }
                } else if let Some(macro_type) =
                    leading.filter(|_| ends_without_semicolon(child) || type_in_error(child))
                {
                    // `MACRO A B name(params)` read as two declarations,
                    // `MACRO A` and `B name(params)`.
                    out.push(specifier(macro_type));
                } else if child.child_by_field_name("type").is_none() {
                    // `T name(params) MACRO(args) {…}`: the declaration ends
                    // without `;` and the macro starts a function of its own.
                    let cut_short = previous.is_some_and(|p| {
                        matches!(p.kind(), "declaration" | "field_declaration")
                            && ends_without_semicolon(p)
                    });
                    let own = child
                        .child_by_field_name("declarator")
                        .filter(|d| d.kind() == "function_declarator")
                        .and_then(plainly_named);
                    if let (true, Some((name, range))) = (cut_short, own) {
                        if Some(node_text(name)) != class_name {
                            out.push(annotation(range));
                        }
                    }
                }
            }
            _ => {}
        }
        previous = Some(child);
    }
}

// ---------------------------------------------------------------------------
// Names passed to macros
// ---------------------------------------------------------------------------

/// What a token is to [`macro_invocations`].
#[derive(Clone, Copy, PartialEq)]
enum Tok {
    Name,
    Open,
    Close,
    Comma,
    /// `;`, or a function body: a declaration ends.
    End,
    /// `{` of a namespace or class body; the token's word is the class.
    Scope,
    /// Any other `{`.
    Brace,
    Unbrace,
    Colon,
    /// `public`, `private`, `protected`.
    Access,
    /// `static`, `inline` and the like: they may stand before anything.
    Specifier,
    /// A word only a type or a declaration starts with: `int`, `struct`.
    Type,
    Other,
}

struct Piece<'t> {
    kind: Tok,
    word: &'t str,
    range: Range<usize>,
}

/// The tokens of a file outside function bodies, initialisers, comments
/// and preprocessor lines.
fn declaration_tokens<'t>(root: Node<'t>, text: &'t str) -> Vec<Piece<'t>> {
    let mut out = Vec::new();
    let mut above: Vec<Node> = Vec::new();
    let mut cursor = root.walk();
    'walk: loop {
        let node = cursor.node();
        let parent = above.last().map(|n| n.kind()).unwrap_or_default();
        let mut word = node.utf8_text(text.as_bytes()).unwrap_or_default();
        let tested = parent.starts_with("preproc_")
            && matches!(cursor.field_name(), Some("condition" | "name"));
        let mut enter = false;
        let kind = match node.kind() {
            _ if node.is_missing() || tested => None,
            "comment"
            | "preproc_def"
            | "preproc_function_def"
            | "preproc_call"
            | "preproc_include" => None,
            "compound_statement" => Some(Tok::End),
            "enumerator_list"
            | "initializer_list"
            | "field_initializer_list"
            | "string_literal"
            | "raw_string_literal"
            | "char_literal"
            | "concatenated_string" => Some(Tok::Other),
            _ if node.child_count() > 0 => {
                enter = true;
                None
            }
            // Where the grammar expects an expression it reads these as
            // names; they are the words of a type wherever they stand.
            _ if matches!(
                word,
                "void"
                    | "int"
                    | "char"
                    | "short"
                    | "long"
                    | "float"
                    | "double"
                    | "unsigned"
                    | "signed"
                    | "bool"
                    | "_Bool"
            ) =>
            {
                Some(Tok::Type)
            }
            "identifier" | "type_identifier" | "field_identifier" | "namespace_identifier" => {
                Some(Tok::Name)
            }
            "(" => Some(Tok::Open),
            ")" => Some(Tok::Close),
            "," => Some(Tok::Comma),
            ";" => Some(Tok::End),
            "{" if parent == "declaration_list" => {
                word = "";
                Some(Tok::Scope)
            }
            "{" if parent == "field_declaration_list" => {
                // The name of the class whose body opens here.
                word = above
                    .len()
                    .checked_sub(2)
                    .and_then(|at| above[at].child_by_field_name("name"))
                    .map(|name| match name.kind() {
                        "template_type" => name.child_by_field_name("name").unwrap_or(name),
                        _ => name,
                    })
                    .and_then(|name| name.utf8_text(text.as_bytes()).ok())
                    .unwrap_or_default();
                Some(Tok::Scope)
            }
            "{" => Some(Tok::Brace),
            "}" => Some(Tok::Unbrace),
            ":" => Some(Tok::Colon),
            "public" | "private" | "protected" => Some(Tok::Access),
            "static" | "extern" | "inline" | "const" | "constexpr" | "virtual" | "explicit"
            | "friend" | "volatile" | "__inline" | "__inline__" | "__extension__" => {
                Some(Tok::Specifier)
            }
            "primitive_type" | "struct" | "union" | "enum" | "class" | "typedef" | "template"
            | "namespace" | "using" | "unsigned" | "signed" | "long" | "short" | "auto"
            | "typename" => Some(Tok::Type),
            kind if kind.starts_with('#') || word.trim().is_empty() => None,
            _ => Some(Tok::Other),
        };
        if let Some(kind) = kind {
            out.push(Piece {
                kind,
                word,
                range: node.byte_range(),
            });
        }
        if enter && cursor.goto_first_child() {
            above.push(node);
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
            above.pop();
        }
    }
    out
}

/// The index of the token that closes what opens at `open`, or the end.
fn closing(tokens: &[Piece], open: usize, opens: &[Tok], closes: Tok) -> usize {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        if opens.contains(&token.kind) {
            depth += 1;
        } else if token.kind == closes {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return at;
            }
        }
    }
    tokens.len()
}

/// Whether a declaration that states its own type starts at `at`, so that
/// a macro invocation before it is no part of it. Further invocations in
/// between are decided by what follows them: in `TYPE_OF(a) name(b);` the
/// first one is the type of the declaration.
fn declaration_starts(tokens: &[Piece], mut at: usize) -> bool {
    loop {
        let kind = |at: usize| tokens.get(at).map(|token| token.kind);
        match kind(at) {
            None | Some(Tok::Unbrace | Tok::Access | Tok::Specifier | Tok::Type) => return true,
            Some(Tok::Name) => match kind(at + 1) {
                Some(Tok::Open) => at = closing(tokens, at + 1, &[Tok::Open], Tok::Close) + 1,
                Some(Tok::Name | Tok::Type | Tok::Specifier) => return true,
                Some(Tok::Other) => {
                    let follows = tokens.get(at + 1).map(|token| token.word);
                    return matches!(follows, Some("*" | "&" | "&&" | "::" | "<"));
                }
                _ => return false,
            },
            _ => return false,
        }
    }
}

/// The macro invocations found where declarations stand.
#[derive(Default)]
struct Invocations {
    /// `(macro, name)` for every bare name passed to one.
    names: Vec<(String, String)>,
    /// Those that stand alone, without `;`, before the next declaration.
    alone: Vec<Range<usize>>,
    /// The parentheses of `(name)` in `type (name) (parameters)`.
    wrapped: Vec<Range<usize>>,
    /// What stands for no part of a declaration the grammar knows: the
    /// arguments of a macro written where the return type is
    /// (`EXTERN(int) name(parameters)`), and a macro with its arguments
    /// after the parameters (`int name(parameters) FORMAT(2, 3);`).
    beside: Vec<Range<usize>>,
}

/// Whether the tokens are a type as an argument of a macro states one:
/// built-in words, one name, or `struct` and a name, with `const` and the
/// like anywhere and `*` after. `int16_t a` is a parameter, not a type.
fn type_written(written: &[Piece]) -> bool {
    let mut rest = written
        .iter()
        .filter(|t| t.kind != Tok::Specifier)
        .peekable();
    let (mut words, mut tagged, mut named) = (0, false, false);
    while let Some(piece) = rest.peek() {
        match piece.kind {
            Tok::Type if !named => {
                tagged = matches!(piece.word, "struct" | "union" | "enum" | "class");
            }
            Tok::Name if !named && (words == 0 || tagged) => named = true,
            _ => break,
        }
        words += 1;
        rest.next();
    }
    words > 0 && rest.all(|t| t.kind == Tok::Other && t.word == "*")
}

/// `MACRO(type) name(parameters)`, with `*`, `&` or `const` before the
/// name: the macro stands for the return type. `open` is its `(`. Returns
/// the range of `(type)` and of what follows the parameters, and the
/// index of the last token read.
fn around_type(tokens: &[Piece], open: usize) -> Option<(Vec<Range<usize>>, usize)> {
    let kind = |at: usize| tokens.get(at).map(|token| token.kind);
    let starred = |t: &Piece| t.kind == Tok::Other && matches!(t.word, "*" | "&");
    let close = closing(tokens, open, &[Tok::Open], Tok::Close);
    let a_type = type_written(tokens.get(open + 1..close)?);
    let mut name = close + 1;
    while tokens
        .get(name)
        .is_some_and(|t| t.kind == Tok::Specifier || starred(t))
    {
        name += 1;
    }
    if !a_type || kind(name) != Some(Tok::Name) || kind(name + 1) != Some(Tok::Open) {
        return None;
    }
    let parameters = closing(tokens, name + 1, &[Tok::Open], Tok::Close);
    if !parameters_declared(tokens.get(name + 2..parameters)?) {
        return None;
    }
    let around = tokens[open].range.start..tokens.get(close)?.range.end;
    let (annotations, last) = after_parameters(tokens, parameters);
    Some((std::iter::once(around).chain(annotations).collect(), last))
}

/// The macros with arguments that follow a parameter list closed at
/// `close`, up to the `;` or the body: `… FORMAT(2, 3) NONNULL(1);`.
/// Returns their ranges and the index of the last token read.
fn after_parameters(tokens: &[Piece], mut close: usize) -> (Vec<Range<usize>>, usize) {
    let kind = |at: usize| tokens.get(at).map(|token| token.kind);
    let mut found = Vec::new();
    while kind(close + 1) == Some(Tok::Name) && kind(close + 2) == Some(Tok::Open) {
        let end = closing(tokens, close + 2, &[Tok::Open], Tok::Close);
        let (Some(first), Some(last)) = (tokens.get(close + 1), tokens.get(end)) else {
            break;
        };
        found.push(first.range.start..last.range.end);
        close = end;
    }
    if kind(close + 1) == Some(Tok::End) {
        (found, close)
    } else {
        (Vec::new(), close)
    }
}

/// Whether the tokens between a pair of parentheses are parameters as a
/// declaration writes them, not arguments: nothing, a word only a type
/// starts with, or two names with at most `*` and `&` between them.
fn parameters_declared(inside: &[Piece]) -> bool {
    let mut previous: Option<&Piece> = None;
    let mut since_name = false;
    for piece in inside {
        match piece.kind {
            Tok::Type => return true,
            Tok::Name if since_name => return true,
            Tok::Name => since_name = true,
            Tok::Other if matches!(piece.word, "*" | "&" | "&&") && previous.is_some() => {}
            Tok::Specifier => {}
            _ => since_name = false,
        }
        previous = Some(piece);
    }
    inside.is_empty()
}

/// `( name ) ( parameters )` at `open`: the two parentheses around the
/// name, when what follows them declares parameters.
fn wrapped_name(tokens: &[Piece], open: usize) -> Option<[Range<usize>; 2]> {
    let kind = |at: usize| tokens.get(at).map(|token| token.kind);
    if kind(open + 1) != Some(Tok::Name)
        || kind(open + 2) != Some(Tok::Close)
        || kind(open + 3) != Some(Tok::Open)
    {
        return None;
    }
    let close = closing(tokens, open + 3, &[Tok::Open], Tok::Close);
    let inside = tokens.get(open + 4..close)?;
    parameters_declared(inside)
        .then(|| [tokens[open].range.clone(), tokens[open + 2].range.clone()])
}

/// The macro invocations that stand where a declaration starts, outside
/// every function body.
///
/// `DEFINE_STACK(entry)` and `DEFINE_METHOD(type, name) { … }` may define
/// functions named by what they are given, or after it. Those definitions
/// are in the expansion, which is not read. The grammar has no place for
/// such lines and reads them as whatever is nearest, so they are looked for
/// in the tokens of the file: a name followed by `(` where a declaration of
/// a namespace or class body starts. A constructor is written like that too
/// and is told apart by the name of its class.
///
/// An invocation written without `;` before a declaration that states its
/// own type is read by the grammar as the start of that declaration, which
/// then loses its name. Such invocations are reported to be taken out.
fn macro_invocations(root: Node, text: &str) -> Invocations {
    let tokens = declaration_tokens(root, text);
    let mut found = Invocations::default();
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    let mut classes: Vec<&str> = Vec::new();
    let mut at_start = true;
    // After `=` an initialiser is written: expressions, not declarators.
    let mut value = false;
    // The parameters of a declarator that has its type before it have
    // just been closed.
    let mut declared = false;
    let mut at = 0;
    while at < tokens.len() {
        let token = &tokens[at];
        let next = tokens.get(at + 1).map(|token| token.kind);
        let before = at.checked_sub(1).map(|at| &tokens[at]);
        let typed = before.is_some_and(|b| {
            matches!(b.kind, Tok::Name | Tok::Type | Tok::Specifier)
                || (b.kind == Tok::Other && matches!(b.word, "*" | "&"))
        });
        match token.kind {
            // `type (name) (parameters)`, the type being the token before
            // or, in `Number (version) (State *L)`, this one.
            Tok::Open if typed && !value && wrapped_name(&tokens, at).is_some() => {
                found
                    .wrapped
                    .extend(wrapped_name(&tokens, at).into_iter().flatten());
                at = closing(&tokens, at + 3, &[Tok::Open], Tok::Close);
                at_start = true;
            }
            Tok::Name
                if at_start
                    && next == Some(Tok::Open)
                    && wrapped_name(&tokens, at + 1).is_some() =>
            {
                at_start = false;
            }
            Tok::Scope => {
                classes.push(token.word);
                at_start = true;
            }
            Tok::Brace => {
                at = closing(&tokens, at, &[Tok::Brace, Tok::Scope], Tok::Unbrace);
                at_start = true;
            }
            Tok::Unbrace => {
                classes.pop();
                at_start = true;
            }
            Tok::End => {
                at_start = true;
                value = false;
            }
            Tok::Specifier => {}
            Tok::Other if token.word == "=" => {
                value = true;
                at_start = false;
            }
            Tok::Access if next == Some(Tok::Colon) => {
                at += 1;
                at_start = true;
            }
            Tok::Name if at_start && next == Some(Tok::Open) => {
                let close = closing(&tokens, at + 1, &[Tok::Open], Tok::Close);
                let constructor = classes.last().is_some_and(|class| *class == token.word);
                let inside = tokens.get(at + 2..close).unwrap_or_default();
                let mut depth = 0usize;
                let arguments = inside.split(|inner| {
                    match inner.kind {
                        Tok::Open => depth += 1,
                        Tok::Close => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    inner.kind == Tok::Comma && depth == 0
                });
                for argument in arguments {
                    if let [only] = argument {
                        let name = only.word;
                        if only.kind == Tok::Name && !constructor && seen.insert((token.word, name))
                        {
                            found.names.push((token.word.to_string(), name.to_string()));
                        }
                    }
                }
                let closed = tokens.get(close).map(|last| last.range.end);
                let ends = tokens.get(close + 1).map(|t| t.kind) == Some(Tok::End);
                if let (false, Some(end)) = (constructor, closed) {
                    if declared && ends && (inside.is_empty() || !parameters_declared(inside)) {
                        // `int name(parameters) FORMAT(2, 3);`
                        found.beside.push(token.range.start..end);
                    } else if let Some((ranges, last)) = around_type(&tokens, at + 1) {
                        found.beside.extend(ranges);
                        at = last + 1;
                        at_start = true;
                        continue;
                    } else if declaration_starts(&tokens, close + 1) {
                        found.alone.push(token.range.start..end);
                    }
                }
                at = close;
                at_start = true;
            }
            Tok::Open => {
                let named = before.is_some_and(|b| b.kind == Tok::Name) && !value;
                // `BEGIN_DECL EXTERN(int) name(parameters);`: what looks
                // like a name and its parameters is a macro and a type.
                if let Some((ranges, last)) = around_type(&tokens, at).filter(|_| named) {
                    found.beside.extend(ranges);
                    at = last + 1;
                    at_start = true;
                    continue;
                }
                at = closing(&tokens, at, &[Tok::Open], Tok::Close);
                at_start = true;
                declared = named;
                at += 1;
                continue;
            }
            _ => at_start = false,
        }
        declared = false;
        at += 1;
    }
    found
}

// ---------------------------------------------------------------------------
// The walker
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum DefKind {
    Namespace,
    Class,
    Function,
}

/// One enclosing namespace, class or function.
struct Def {
    kind: DefKind,
    /// Index into `ParseResult::symbols`; none for an anonymous namespace.
    index: Option<usize>,
    /// A namespace's name, or a class's path from its namespace
    /// (`["Table", "Rep"]`).
    path: Vec<String>,
}

/// The name a declarator gives a function, and what stands around it.
struct Head<'t> {
    name: String,
    /// `Class::` or `ns::` written before the name.
    qualifier: Vec<String>,
    parameters: Option<Node<'t>>,
    /// Pointer declarators around the function declarator: they belong to
    /// the return type.
    pointers: usize,
    /// The node the grammar read as the name when the real name was
    /// stranded behind it (`MACRO type name(…)`): it is the return type.
    misread_type: Option<Node<'t>>,
    /// `operator T()`: the type converted to.
    conversion: Option<TypeExpr>,
    /// The function returns a function pointer.
    returns_callable: bool,
    /// `auto f() -> T`: the type written after the parameters.
    trailing: Option<Node<'t>>,
}

/// The type a declaration states, and the name written beside it that is
/// not its type (`local int f()`).
#[derive(Default)]
struct Base {
    ty: Option<TypeExpr>,
    specifier: Option<String>,
}

struct Params<'t> {
    types: Vec<TypeExpr>,
    bindings: Vec<(String, TypeExpr)>,
    defaults: Vec<Node<'t>>,
    variadic: bool,
}

#[derive(Default, Clone, Copy)]
struct Specifiers {
    is_static: bool,
    is_extern: bool,
    is_virtual: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Body {
    /// `{ … }`, `= default` or `= delete`: defined here.
    Defined,
    /// `= 0`.
    Pure,
    /// Declared here, defined elsewhere or nowhere.
    Declared,
}

struct Walker<'a> {
    src: &'a str,
    cpp: bool,
    out: ParseResult,
    /// Enclosing namespaces, classes and functions, innermost last.
    defs: Vec<Def>,
    /// Variables of the enclosing function, one map per block.
    scopes: Vec<HashMap<String, TypeExpr>>,
    /// Template parameter names in scope, one list per `template<…>`.
    type_params: Vec<Vec<String>>,
    /// Parameters of the `template<…>` whose declaration is being read,
    /// until that declaration takes them.
    template_head: Option<Vec<String>>,
    /// Macros blanked among the specifiers of a declaration, by position.
    specifiers: Vec<(Range<usize>, String)>,
}

fn line_of(node: Node) -> u32 {
    node.start_position().row as u32 + 1
}

fn end_line_of(node: Node) -> u32 {
    node.end_position().row as u32 + 1
}

fn compact(text: &str, max: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max {
        collapsed
    } else {
        let cut: String = collapsed.chars().take(max).collect();
        format!("{cut}…")
    }
}

/// `Class::name(…) { … }`: a definition written with a qualified name.
fn is_qualified(definition: Node) -> bool {
    let mut current = definition.child_by_field_name("declarator");
    for _ in 0..8 {
        let Some(declarator) = current else {
            return false;
        };
        if declarator.kind() == "qualified_identifier" {
            return true;
        }
        current = declarator.child_by_field_name("declarator");
    }
    false
}

fn is_record(kind: &str) -> bool {
    matches!(
        kind,
        "class_specifier" | "struct_specifier" | "union_specifier" | "enum_specifier"
    )
}

impl<'a> Walker<'a> {
    fn text(&self, node: Node) -> &'a str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // Where we are
    // ------------------------------------------------------------------

    fn namespace_path(&self) -> Vec<String> {
        self.defs
            .iter()
            .filter(|d| d.kind == DefKind::Namespace)
            .flat_map(|d| d.path.iter().cloned())
            .collect()
    }

    /// Path of the class whose body is being read, if the innermost
    /// definition is a class.
    fn class_path(&self) -> Vec<String> {
        match self.defs.last() {
            Some(def) if def.kind == DefKind::Class => def.path.clone(),
            _ => Vec::new(),
        }
    }

    fn enclosing_class(&self) -> Option<usize> {
        match self.defs.last() {
            Some(def) if def.kind == DefKind::Class => def.index,
            _ => None,
        }
    }

    /// True inside a function body, where a declaration is a local variable.
    fn in_body(&self) -> bool {
        matches!(self.defs.last(), Some(def) if def.kind == DefKind::Function)
    }

    /// The definition a call written here belongs to.
    fn caller(&self) -> Option<usize> {
        self.defs
            .iter()
            .rev()
            .find(|d| d.kind != DefKind::Namespace)
            .and_then(|d| d.index)
    }

    /// Internal linkage: inside an anonymous namespace or a function.
    fn internal(&self) -> bool {
        self.defs.iter().any(|d| {
            d.kind == DefKind::Function
                || (d.kind == DefKind::Namespace && d.path.iter().any(|p| p == ANONYMOUS_NAMESPACE))
        })
    }

    fn is_type_param(&self, name: &str) -> bool {
        self.type_params
            .iter()
            .any(|list| list.iter().any(|p| p == name))
    }

    fn take_type_params(&mut self) -> Vec<(String, Vec<TypeExpr>)> {
        self.template_head
            .take()
            .unwrap_or_default()
            .into_iter()
            .map(|name| (name, Vec::new()))
            .collect()
    }

    /// `ns::Class::name`, without anonymous namespaces.
    fn qualified(&self, scope: &[String], name: &str) -> (String, Option<String>) {
        let mut parts: Vec<&str> = self
            .defs
            .iter()
            .filter(|d| d.kind == DefKind::Namespace)
            .flat_map(|d| d.path.iter())
            .map(String::as_str)
            .filter(|p| *p != ANONYMOUS_NAMESPACE)
            .collect();
        parts.extend(scope.iter().map(String::as_str));
        let parent = (!parts.is_empty()).then(|| parts.join("::"));
        parts.push(name);
        (parts.join("::"), parent)
    }

    // ------------------------------------------------------------------
    // Dispatch
    // ------------------------------------------------------------------

    fn visit_children(&mut self, node: Node) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            self.visit(child);
        }
    }

    fn scoped_children(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        self.visit_children(node);
        self.scopes.pop();
    }

    fn visit(&mut self, node: Node) {
        match node.kind() {
            "comment" | "access_specifier" | "preproc_call" | "string_literal"
            | "raw_string_literal" | "char_literal" | "number_literal" => {}
            "translation_unit"
            | "declaration_list"
            | "field_declaration_list"
            | "linkage_specification" => self.visit_children(node),
            "preproc_include" => self.include(node),
            "preproc_def" | "preproc_function_def" => self.macro_definition(node),
            "preproc_if" | "preproc_ifdef" | "preproc_else" | "preproc_elif"
            | "preproc_elifdef" => self.conditional(node),
            "namespace_definition" => self.namespace(node),
            "namespace_alias_definition" => self.namespace_alias(node),
            "using_declaration" => self.using(node),
            "alias_declaration" => self.alias(node, node),
            "type_definition" => self.typedef(node, node),
            "template_declaration" => self.template(node),
            "friend_declaration" => self.friend(node),
            kind if is_record(kind) => {
                self.record(node, node, None);
            }
            "function_definition" => {
                if !self.in_body() {
                    self.function(node, node, false);
                } else if node.child_by_field_name("body").is_some()
                    && (node.child_by_field_name("type").is_some() || is_qualified(node))
                    && node
                        .child_by_field_name("declarator")
                        .is_some_and(|d| self.function_head(d).is_some())
                {
                    self.function_inside_function(node);
                } else {
                    // Not a definition: a macro followed by a block. What
                    // was read as its declarator is the macro's argument.
                    if let Some(declarator) = node.child_by_field_name("declarator") {
                        self.call_read_as_declarator(declarator);
                    }
                    self.visit_children(node);
                }
            }
            "declaration" | "field_declaration" => {
                if self.in_body() {
                    self.local_declaration(node);
                } else {
                    self.declaration(node, node);
                }
            }
            "compound_statement" | "for_statement" | "if_statement" | "while_statement"
            | "switch_statement" | "do_statement" | "try_statement" => self.scoped_children(node),
            "for_range_loop" => self.range_for(node),
            "catch_clause" => self.catch(node),
            _ => {
                self.expr(node);
            }
        }
    }

    // ------------------------------------------------------------------
    // Preprocessor
    // ------------------------------------------------------------------

    fn include(&mut self, node: Node) {
        let Some(path) = node.child_by_field_name("path") else {
            return;
        };
        let (module_path, is_external) = match path.kind() {
            "string_literal" => (self.text(path).trim_matches('"').to_string(), false),
            "system_lib_string" => (
                self.text(path)
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_string(),
                true,
            ),
            // `#include MACRO`: which file is not written here.
            _ => return,
        };
        if module_path.is_empty() {
            return;
        }
        self.out.imports.push(ParsedImport {
            imported_name: "*".to_string(),
            module_path,
            line: line_of(node),
            is_external,
            original_name: None,
            kind: crate::parse::types::ImportKind::Named,
        });
    }

    fn macro_definition(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let name = self.text(name_node).to_string();
        let parameters = node.child_by_field_name("parameters");
        let mut decorators = vec![MACRO.to_string()];
        let mut signature = format!("#define {name}");
        if let Some(parameters) = parameters {
            decorators.push(FUNCTION_LIKE.to_string());
            signature.push_str(&compact(self.text(parameters), 120));
        }
        // `#define local static`: a function declared `local` is static.
        let expands_to_static = node.child_by_field_name("value").is_some_and(|value| {
            self.text(value)
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == "static")
        });
        if expands_to_static {
            decorators.push(STATIC.to_string());
        }
        // The node ends after the line break that ends the directive.
        let end = node.end_position();
        let line_end = if end.column == 0 && end.row > node.start_position().row {
            end.row as u32
        } else {
            end.row as u32 + 1
        };
        self.out.symbols.push(ParsedSymbol {
            name: name.clone(),
            qualified_name: name,
            kind: SymbolKind::Constant,
            line_start: line_of(node),
            line_end,
            is_exported: true,
            signature,
            decorators,
            parent_name: None,
            parent_index: None,
            facts: SymbolFacts::default(),
        });
    }

    /// `#if … #else … #endif`: every branch is read, because which one is
    /// compiled depends on the build. `#if 0` never is.
    fn conditional(&mut self, node: Node) {
        let condition = node.child_by_field_name("condition");
        let name = node.child_by_field_name("name");
        let never = condition.is_some_and(|c| self.text(c).trim() == "0");
        let mut cursor = node.walk();
        let mut children = Vec::new();
        if cursor.goto_first_child() {
            loop {
                children.push((cursor.field_name(), cursor.node()));
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        for (field, child) in children {
            if !child.is_named() || Some(child) == condition || Some(child) == name {
                continue;
            }
            if never && field != Some("alternative") {
                continue;
            }
            self.visit(child);
        }
    }

    // ------------------------------------------------------------------
    // Namespaces, aliases, templates
    // ------------------------------------------------------------------

    fn namespace(&mut self, node: Node) {
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        let segments: Vec<String> = match node.child_by_field_name("name") {
            Some(name) if name.kind() == "nested_namespace_specifier" => {
                let mut cursor = name.walk();
                name.named_children(&mut cursor)
                    .map(|n| self.text(n).to_string())
                    .collect()
            }
            Some(name) => vec![self.text(name).to_string()],
            None => vec![ANONYMOUS_NAMESPACE.to_string()],
        };
        let anonymous = segments.iter().any(|s| s == ANONYMOUS_NAMESPACE);
        let index = if anonymous {
            None
        } else {
            let name = segments.last().cloned().unwrap_or_default();
            let (qualified_name, parent_name) =
                self.qualified(&segments[..segments.len() - 1], &name);
            self.out.symbols.push(ParsedSymbol {
                name: name.clone(),
                qualified_name,
                kind: SymbolKind::Module,
                line_start: line_of(node),
                line_end: end_line_of(node),
                is_exported: !self.internal(),
                signature: format!("namespace {}", segments.join("::")),
                decorators: Vec::new(),
                parent_name,
                parent_index: None,
                facts: SymbolFacts {
                    module: self.namespace_path(),
                    ..SymbolFacts::default()
                },
            });
            Some(self.out.symbols.len() - 1)
        };
        self.defs.push(Def {
            kind: DefKind::Namespace,
            index,
            path: segments,
        });
        self.visit(body);
        self.defs.pop();
    }

    fn namespace_alias(&mut self, node: Node) {
        let Some(name) = node.child_by_field_name("name") else {
            return;
        };
        let Some(target) = last_named_child(node).filter(|t| *t != name) else {
            return;
        };
        let target = self.path_segments(target);
        if target.is_empty() {
            return;
        }
        self.out.bindings.push(ParsedBinding {
            module: self.namespace_path(),
            name: self.text(name).to_string(),
            target,
            kind: BindingKind::Module,
            is_public: false,
        });
    }

    /// `using namespace a::b;` and `using a::name;`.
    fn using(&mut self, node: Node) {
        if self.enclosing_class().is_some() {
            // `using Base::member;` changes no call this parser can tell apart.
            return;
        }
        let mut cursor = node.walk();
        let is_namespace = node.children(&mut cursor).any(|c| c.kind() == "namespace");
        let Some(target) = last_named_child(node) else {
            return;
        };
        let target = self.path_segments(target);
        let Some(last) = target.last().cloned() else {
            return;
        };
        self.out.bindings.push(ParsedBinding {
            module: self.namespace_path(),
            name: if is_namespace { String::new() } else { last },
            target,
            kind: if is_namespace {
                BindingKind::Glob
            } else {
                BindingKind::Item
            },
            is_public: false,
        });
    }

    /// `a::b::c` as segments, template arguments dropped.
    fn path_segments(&self, node: Node) -> Vec<String> {
        match node.kind() {
            "qualified_identifier" => {
                let mut out = Vec::new();
                let mut current = node;
                loop {
                    if let Some(scope) = current.child_by_field_name("scope") {
                        out.extend(self.path_segments(scope));
                    }
                    match current.child_by_field_name("name") {
                        Some(name) if name.kind() == "qualified_identifier" => current = name,
                        Some(name) => {
                            out.extend(self.path_segments(name));
                            return out;
                        }
                        None => return out,
                    }
                }
            }
            "nested_namespace_specifier" => {
                let mut cursor = node.walk();
                node.named_children(&mut cursor)
                    .flat_map(|n| self.path_segments(n))
                    .collect()
            }
            "template_type" | "template_function" | "template_method" => node
                .child_by_field_name("name")
                .map(|n| self.path_segments(n))
                .unwrap_or_default(),
            "destructor_name" => vec![self.destructor(node)],
            "dependent_name" | "dependent_type" => last_named_child(node)
                .map(|n| self.path_segments(n))
                .unwrap_or_default(),
            _ => vec![self.text(node).to_string()],
        }
    }

    fn destructor(&self, node: Node) -> String {
        let name = last_named_child(node)
            .map(|n| self.text(n))
            .unwrap_or_default();
        format!("~{name}")
    }

    fn template(&mut self, node: Node) {
        let mut names = Vec::new();
        if let Some(parameters) = node.child_by_field_name("parameters") {
            let mut cursor = parameters.walk();
            for parameter in parameters.named_children(&mut cursor) {
                let name = match parameter.kind() {
                    "type_parameter_declaration" | "variadic_type_parameter_declaration" => {
                        last_named_child(parameter)
                    }
                    "optional_type_parameter_declaration" => parameter.child_by_field_name("name"),
                    "template_template_parameter_declaration" => last_named_child(parameter)
                        .and_then(|inner| match inner.kind() {
                            "type_parameter_declaration" => last_named_child(inner),
                            _ => Some(inner),
                        }),
                    _ => None,
                };
                if let Some(name) = name.filter(|n| n.kind() == "type_identifier") {
                    names.push(self.text(name).to_string());
                }
            }
        }
        let mut cursor = node.walk();
        let inner = node
            .named_children(&mut cursor)
            .filter(|c| {
                !matches!(
                    c.kind(),
                    "template_parameter_list" | "requires_clause" | "comment"
                )
            })
            .last();
        self.type_params.push(names.clone());
        self.template_head = Some(names);
        if let Some(inner) = inner {
            match inner.kind() {
                "function_definition" if !self.in_body() => self.function(inner, node, false),
                "declaration" | "field_declaration" if !self.in_body() => {
                    self.declaration(inner, node)
                }
                "alias_declaration" => self.alias(inner, node),
                kind if is_record(kind) => {
                    self.record(inner, node, None);
                }
                _ => self.visit(inner),
            }
        }
        self.template_head = None;
        self.type_params.pop();
    }

    fn friend(&mut self, node: Node) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            // A friend defined in the class is a function of the namespace
            // around it. A friend only declared adds nothing.
            if child.kind() == "function_definition" {
                self.function(child, node, true);
            }
        }
    }

    fn alias(&mut self, node: Node, outer: Node) {
        let (Some(name), Some(target)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("type"),
        ) else {
            return;
        };
        let ty = self.type_expr(target);
        let name = self.text(name).to_string();
        self.alias_symbol(name, ty, outer, node);
    }

    fn alias_symbol(&mut self, name: String, ty: TypeExpr, outer: Node, node: Node) {
        let scope = self.class_path();
        let (qualified_name, parent_name) = self.qualified(&scope, &name);
        let type_params = self.take_type_params();
        self.out.symbols.push(ParsedSymbol {
            name,
            qualified_name,
            kind: SymbolKind::TypeAlias,
            line_start: line_of(outer),
            line_end: end_line_of(node),
            is_exported: !self.internal(),
            signature: compact(self.text(node), 200),
            decorators: Vec::new(),
            parent_name,
            parent_index: self.caller(),
            facts: SymbolFacts {
                module: self.namespace_path(),
                declared_type: Some(ty),
                type_params,
                ..SymbolFacts::default()
            },
        });
    }

    /// `typedef T name;`, with the struct, union or enum `T` may define.
    fn typedef(&mut self, node: Node, outer: Node) {
        let Some(type_node) = node.child_by_field_name("type") else {
            return;
        };
        let mut cursor = node.walk();
        let declarators: Vec<Node> = node
            .children_by_field_name("declarator", &mut cursor)
            .collect();
        // `typedef struct { … } Name;` defines a struct known by the alias.
        let hint = declarators
            .iter()
            .find(|d| d.kind() == "type_identifier")
            .map(|d| self.text(*d).to_string());
        let anonymous = is_record(type_node.kind())
            && type_node.child_by_field_name("name").is_none()
            && type_node.child_by_field_name("body").is_some();
        if is_record(type_node.kind()) {
            self.record(type_node, outer, hint.as_deref());
        }
        let base = match (&hint, anonymous) {
            (Some(hint), true) => TypeExpr::named(hint),
            _ => self.type_expr(type_node),
        };
        for declarator in declarators {
            let (name, ty) = self.declared(declarator, base.clone());
            let Some(name) = name else { continue };
            let name = self.text(name).to_string();
            // `typedef struct S S;` names the tag itself.
            if ty == TypeExpr::named(&name) {
                continue;
            }
            self.alias_symbol(name, ty, outer, node);
        }
    }

    // ------------------------------------------------------------------
    // Classes
    // ------------------------------------------------------------------

    /// A class, struct, union or enum with a body. `hint` names an
    /// anonymous one (`typedef struct { … } Name;`).
    fn record(&mut self, node: Node, outer: Node, hint: Option<&str>) -> Option<usize> {
        let body = node.child_by_field_name("body")?;
        let (name, qualifier) = match node.child_by_field_name("name") {
            Some(name) => {
                let (name, qualifier, _) = self.declared_name(name)?;
                (name, qualifier)
            }
            None => (hint?.to_string(), Vec::new()),
        };
        let mut path = if qualifier.is_empty() {
            self.class_path()
        } else {
            qualifier.clone()
        };
        let (qualified_name, parent_name) = self.qualified(&path, &name);
        path.push(name.clone());
        let is_enum = node.kind() == "enum_specifier";
        let type_params = self.take_type_params();
        let keyword = node.kind().trim_end_matches("_specifier");
        let index = self.out.symbols.len();
        self.out.symbols.push(ParsedSymbol {
            name: name.clone(),
            qualified_name,
            kind: if is_enum {
                SymbolKind::Enum
            } else {
                SymbolKind::Class
            },
            line_start: line_of(outer).min(line_of(node)),
            line_end: end_line_of(node),
            is_exported: !self.internal(),
            signature: format!("{keyword} {name}"),
            decorators: Vec::new(),
            parent_name,
            parent_index: self.caller(),
            facts: SymbolFacts {
                module: self.namespace_path(),
                owner: (!qualifier.is_empty()).then(|| TypeExpr::Named {
                    path: qualifier,
                    args: Vec::new(),
                }),
                type_params,
                ..SymbolFacts::default()
            },
        });
        if is_enum {
            // `kSmall = Small()`: a value may be computed by a call.
            let mut cursor = body.walk();
            let values: Vec<Node> = body
                .named_children(&mut cursor)
                .filter_map(|e| e.child_by_field_name("value"))
                .collect();
            for value in values {
                self.expr(value);
            }
            return Some(index);
        }

        let mut cursor = node.walk();
        let clauses: Vec<Node> = node
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "base_class_clause")
            .collect();
        for clause in clauses {
            let mut cursor = clause.walk();
            let bases: Vec<Node> = clause.named_children(&mut cursor).collect();
            for base in bases {
                if matches!(
                    base.kind(),
                    "access_specifier" | "virtual" | "attribute_declaration"
                ) {
                    continue;
                }
                let parent = self.type_expr(base);
                if parent.is_unknown() {
                    continue;
                }
                self.out.heritage.push(ParsedHeritage {
                    module: self.namespace_path(),
                    child: TypeExpr::Named {
                        path: path.clone(),
                        args: Vec::new(),
                    },
                    child_index: Some(index),
                    parent,
                    kind: HeritageKind::Extends,
                    type_params: Vec::new(),
                    assoc_types: Vec::new(),
                });
            }
        }

        self.defs.push(Def {
            kind: DefKind::Class,
            index: Some(index),
            path,
        });
        let scopes = std::mem::take(&mut self.scopes);
        self.visit(body);
        self.scopes = scopes;
        self.defs.pop();
        Some(index)
    }

    // ------------------------------------------------------------------
    // Functions
    // ------------------------------------------------------------------

    /// Name, qualifier and name node of what a declarator declares.
    fn declared_name<'t>(&self, node: Node<'t>) -> Option<(String, Vec<String>, Node<'t>)> {
        match node.kind() {
            "identifier" | "field_identifier" | "type_identifier" | "namespace_identifier" => {
                Some((self.text(node).to_string(), Vec::new(), node))
            }
            "destructor_name" => Some((self.destructor(node), Vec::new(), node)),
            "operator_name" => Some((self.text(node).trim().to_string(), Vec::new(), node)),
            "template_function" | "template_method" | "template_type" => {
                self.declared_name(node.child_by_field_name("name")?)
            }
            "dependent_name" | "dependent_field_identifier" => {
                self.declared_name(last_named_child(node)?)
            }
            "qualified_identifier" => {
                let mut qualifier = Vec::new();
                let mut current = node;
                loop {
                    if let Some(scope) = current.child_by_field_name("scope") {
                        qualifier.extend(self.path_segments(scope));
                    }
                    let name = current.child_by_field_name("name")?;
                    if name.kind() == "qualified_identifier" {
                        current = name;
                        continue;
                    }
                    let (name, _, at) = self.declared_name(name)?;
                    return Some((name, qualifier, at));
                }
            }
            _ => None,
        }
    }

    /// `operator T()`: named as written up to the parameter list.
    fn conversion_head<'t>(&self, node: Node<'t>, pointers: usize) -> Option<Head<'t>> {
        let mut parameters = None;
        let mut current = node.child_by_field_name("declarator");
        while let Some(declarator) = current {
            if let Some(found) = declarator.child_by_field_name("parameters") {
                parameters = Some(found);
                break;
            }
            current = declarator.child_by_field_name("declarator");
        }
        let parameters = parameters?;
        let name = self
            .src
            .get(node.start_byte()..parameters.start_byte())?
            .trim()
            .to_string();
        let target = node
            .child_by_field_name("type")
            .map(|t| self.type_expr(t))
            .unwrap_or(TypeExpr::Unknown);
        let trailing = None;
        Some(Head {
            name,
            qualifier: Vec::new(),
            parameters: Some(parameters),
            pointers,
            misread_type: None,
            conversion: Some(target),
            returns_callable: false,
            trailing,
        })
    }

    /// What function a declarator declares, if it declares one. A pointer
    /// to a function (`int (*name)(int)`) is a variable.
    fn function_head<'t>(&self, declarator: Node<'t>) -> Option<Head<'t>> {
        let mut node = declarator;
        let mut pointers = 0;
        for _ in 0..32 {
            match node.kind() {
                "pointer_declarator" => {
                    pointers += 1;
                    node = node.child_by_field_name("declarator")?;
                }
                "reference_declarator" | "attributed_declarator" => {
                    node = last_named_child(node)?;
                }
                "function_declarator" => break,
                "operator_cast" => return self.conversion_head(node, pointers),
                _ => return None,
            }
        }
        if node.kind() != "function_declarator" {
            return None;
        }
        let parameters = node.child_by_field_name("parameters");
        let inner = node.child_by_field_name("declarator")?;
        let mut cursor = node.walk();
        let trailing = node
            .named_children(&mut cursor)
            .find(|c| c.kind() == "trailing_return_type")
            .and_then(last_named_child);

        // `MACRO type name(…)`: the grammar reads `type` as the name and
        // leaves the name in an error before the parameters.
        let mut cursor = node.walk();
        let stranded = node
            .children(&mut cursor)
            .take_while(|c| Some(*c) != parameters)
            .filter(|c| c.is_error())
            .filter_map(last_named_child)
            .filter(|n| {
                matches!(
                    n.kind(),
                    "identifier" | "field_identifier" | "type_identifier"
                )
            })
            .last();
        if let Some(name) = stranded {
            return Some(Head {
                name: self.text(name).to_string(),
                qualifier: Vec::new(),
                parameters,
                pointers,
                misread_type: Some(inner),
                conversion: None,
                returns_callable: false,
                trailing,
            });
        }

        // `A B (name) (params)` read as a function `B` returning a function:
        // `name` is the one "parameter" of the inner declarator.
        if inner.kind() == "function_declarator" {
            let list = inner.child_by_field_name("parameters")?;
            let mut cursor = list.walk();
            let mut items = list.named_children(&mut cursor);
            let (only, none) = (items.next()?, items.next());
            let name = only
                .child_by_field_name("type")
                .filter(|t| t.kind() == "type_identifier")
                .filter(|_| none.is_none() && only.child_by_field_name("declarator").is_none())?;
            return Some(Head {
                name: self.text(name).to_string(),
                qualifier: Vec::new(),
                parameters,
                pointers,
                misread_type: inner.child_by_field_name("declarator"),
                conversion: None,
                returns_callable: false,
                trailing,
            });
        }
        let named = match inner.kind() {
            "parenthesized_declarator" => {
                let mut cursor = inner.walk();
                let content = inner
                    .named_children(&mut cursor)
                    .find(|c| !c.is_error() && c.kind() != "comment")?;
                match content.kind() {
                    // `int (name)(int)`: parentheses keep a macro of the
                    // same name from expanding.
                    "identifier" | "field_identifier" | "qualified_identifier" => content,
                    // `int (*name(int))(int)` returns a function pointer;
                    // `int (*name)(int)` is one.
                    _ => {
                        let mut head = self.function_head(content)?;
                        head.returns_callable = true;
                        head.pointers = 0;
                        return Some(head);
                    }
                }
            }
            "operator_cast" => return self.conversion_head(inner, pointers),
            _ => inner,
        };
        let (name, qualifier, _) = self.declared_name(named)?;
        Some(Head {
            name,
            qualifier,
            parameters,
            pointers,
            misread_type: None,
            conversion: None,
            returns_callable: false,
            trailing,
        })
    }

    fn parameters<'t>(&self, list: Option<Node<'t>>) -> Params<'t> {
        let mut params = Params {
            types: Vec::new(),
            bindings: Vec::new(),
            defaults: Vec::new(),
            variadic: false,
        };
        let Some(list) = list else {
            return params;
        };
        let mut cursor = list.walk();
        let children: Vec<Node> = list.children(&mut cursor).collect();
        let declared = children
            .iter()
            .filter(|c| c.kind().ends_with("parameter_declaration"))
            .count();
        for child in children {
            match child.kind() {
                "parameter_declaration" | "optional_parameter_declaration" => {
                    let base = child
                        .child_by_field_name("type")
                        .map(|t| self.type_expr(t))
                        .unwrap_or(TypeExpr::Unknown);
                    let declarator = child.child_by_field_name("declarator");
                    // `f(void)` takes nothing.
                    if declarator.is_none() && declared == 1 && base == TypeExpr::named("void") {
                        continue;
                    }
                    let (name, ty) = match declarator {
                        Some(declarator) => self.declared(declarator, base),
                        None => (None, base),
                    };
                    if let Some(name) = name {
                        params
                            .bindings
                            .push((self.text(name).to_string(), ty.clone()));
                    }
                    params.types.push(ty);
                    if let Some(value) = child.child_by_field_name("default_value") {
                        params.defaults.push(value);
                    }
                }
                "variadic_parameter_declaration" | "variadic_parameter" | "..." => {
                    params.variadic = true;
                }
                _ => {}
            }
        }
        params
    }

    fn specifiers(&self, node: Node) -> Specifiers {
        let mut out = Specifiers::default();
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            match child.kind() {
                "storage_class_specifier" => match self.text(child) {
                    "static" => out.is_static = true,
                    "extern" => out.is_extern = true,
                    _ => {}
                },
                "virtual" => out.is_virtual = true,
                _ => {}
            }
        }
        out
    }

    /// The type a declaration states before its declarators. When another
    /// name stands beside it (`local int f();`) the grammar reads that name
    /// as the type and leaves the type in an error, or reads the type as
    /// the function's name.
    fn declared_base(&self, node: Node, head: Option<&Head>) -> Base {
        let Some(type_node) = node.child_by_field_name("type") else {
            return Base::default();
        };
        // `local unsigned f()`: only `int`, `char` and the like can follow
        // `unsigned`, so the name read as its type is a specifier.
        if let Some(inner) = type_node
            .child_by_field_name("type")
            .filter(|t| type_node.kind() == "sized_type_specifier" && t.kind() == "type_identifier")
        {
            let specifier = self.text(inner);
            let rest: Vec<&str> = self
                .text(type_node)
                .split_whitespace()
                .filter(|word| *word != specifier)
                .collect();
            return Base {
                ty: Some(TypeExpr::named(&rest.join(" "))),
                specifier: Some(specifier.to_string()),
            };
        }
        let named = type_node.kind() == "type_identifier";
        if let Some(misread) = head.and_then(|h| h.misread_type) {
            // `A B name(…)` read with `B` as the name: `A` is a specifier
            // when it is a plain name, and the type when it is `int`.
            return if named {
                Base {
                    ty: Some(self.type_expr(misread)),
                    specifier: Some(self.text(type_node).to_string()),
                }
            } else {
                Base {
                    ty: Some(self.type_expr(type_node)),
                    specifier: Some(self.text(misread).to_string()),
                }
            };
        }
        let mut cursor = node.walk();
        let displaced = node
            .children(&mut cursor)
            .filter(|c| c.is_error() && c.start_byte() >= type_node.end_byte())
            .find_map(|error| {
                (error.named_child_count() == 1)
                    .then(|| error.named_child(0))
                    .flatten()
                    .filter(|n| {
                        matches!(
                            n.kind(),
                            "identifier" | "type_identifier" | "primitive_type"
                        )
                    })
            });
        match displaced {
            Some(real) if named => Base {
                ty: Some(TypeExpr::named(self.text(real))),
                specifier: Some(self.text(type_node).to_string()),
            },
            Some(extra) => Base {
                ty: Some(self.type_expr(type_node)),
                specifier: Some(self.text(extra).to_string()),
            },
            None => Base {
                ty: Some(self.type_expr(type_node)),
                specifier: None,
            },
        }
    }

    /// Macros blanked among the specifiers of the declaration at `node`:
    /// inside it, or before it with nothing between.
    fn blanked_specifiers(&self, outer: Node, node: Node) -> Vec<String> {
        let start = outer.start_byte().min(node.start_byte());
        let end = node
            .child_by_field_name("declarator")
            .map(|d| d.end_byte())
            .unwrap_or(node.end_byte());
        self.specifiers
            .iter()
            .filter(|(range, _)| {
                (range.start >= start && range.start < end)
                    || (range.end <= start
                        && self
                            .src
                            .get(range.end..start)
                            .is_some_and(|between| between.trim().is_empty()))
            })
            .map(|(_, name)| name.clone())
            .collect()
    }

    /// Record a function, method, constructor, destructor or operator.
    #[allow(clippy::too_many_arguments)]
    fn function_symbol(
        &mut self,
        node: Node,
        outer: Node,
        head: &Head,
        specifiers: Specifiers,
        body: Body,
        friend: bool,
        params: &Params,
    ) -> usize {
        let class = self.enclosing_class().filter(|_| !friend);
        let member = class.is_some() || !head.qualifier.is_empty();
        let scope = if !head.qualifier.is_empty() {
            head.qualifier.clone()
        } else if friend {
            Vec::new()
        } else {
            self.class_path()
        };
        let (qualified_name, parent_name) = self.qualified(&scope, &head.name);

        let base = self.declared_base(node, Some(head));
        let declared_type = match &head.conversion {
            Some(target) => Some(target.clone()),
            None if head.returns_callable => Some(callable()),
            None => match head.trailing {
                Some(written) => Some(self.type_expr(written)),
                None => base.ty.map(|mut ty| {
                    for _ in 0..head.pointers {
                        ty = pointer(ty);
                    }
                    ty
                }),
            },
        };

        let mut decorators = Vec::new();
        match body {
            Body::Defined => {}
            Body::Pure => decorators.push(PURE_VIRTUAL.to_string()),
            Body::Declared => decorators.push(DECLARATION.to_string()),
        }
        if specifiers.is_static {
            decorators.push(STATIC.to_string());
        }
        if specifiers.is_virtual {
            decorators.push("virtual".to_string());
        }
        if friend {
            decorators.push(FRIEND.to_string());
        }
        if !params.defaults.is_empty() {
            decorators.push(format!("{DEFAULTS}{}", params.defaults.len()));
        }
        if params.variadic {
            decorators.push(VARIADIC.to_string());
        }
        if self.written_by_macro(node, head) {
            decorators.push(MACRO_DEFINED.to_string());
        }
        for specifier in self
            .blanked_specifiers(outer, node)
            .into_iter()
            .chain(base.specifier)
        {
            decorators.push(format!("{SPECIFIER}{specifier}"));
        }

        let end = node.child_by_field_name("body").map(|b| b.start_byte());
        let signature = self
            .src
            .get(node.start_byte()..end.unwrap_or(node.end_byte()))
            .unwrap_or_default();
        let internal = self.internal() || (specifiers.is_static && !member);
        let type_params = self.take_type_params();
        self.out.symbols.push(ParsedSymbol {
            name: head.name.clone(),
            qualified_name,
            kind: if member {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            },
            line_start: line_of(outer).min(line_of(node)),
            line_end: end_line_of(node),
            is_exported: !internal,
            signature: compact(signature.trim_end_matches(';'), 200),
            decorators,
            parent_name,
            parent_index: class,
            facts: SymbolFacts {
                module: self.namespace_path(),
                owner: (!head.qualifier.is_empty()).then(|| TypeExpr::Named {
                    path: head.qualifier.clone(),
                    args: Vec::new(),
                }),
                declared_type,
                type_params,
                has_receiver: member && !specifiers.is_static,
                params: params.types.clone(),
                ..SymbolFacts::default()
            },
        });
        self.out.symbols.len() - 1
    }

    /// A function without a return type that is no constructor, destructor
    /// or conversion: `TEST(a, b) { … }`. A macro wrote its head.
    fn written_by_macro(&self, node: Node, head: &Head) -> bool {
        if node.child_by_field_name("type").is_some()
            || head.conversion.is_some()
            || !head.qualifier.is_empty()
            || head.name.starts_with('~')
            || head.name.starts_with("operator")
        {
            return false;
        }
        let class = match self.defs.last() {
            Some(def) if def.kind == DefKind::Class => def.path.last(),
            _ => None,
        };
        class != Some(&head.name)
    }

    /// `type name(params) { … }` read inside the body of a function. The
    /// languages have no function inside a function: a block of the
    /// enclosing one was left open (a macro closes it, or a preprocessor
    /// conditional this parser could not balance), and this is the next
    /// definition of the file. The enclosing function ends before it.
    fn function_inside_function(&mut self, node: Node) {
        let start = line_of(node);
        let inner = self
            .defs
            .iter()
            .rposition(|d| d.kind != DefKind::Function)
            .map_or(0, |at| at + 1);
        let enclosing = self.defs.split_off(inner);
        for def in &enclosing {
            if let Some(symbol) = def.index.and_then(|i| self.out.symbols.get_mut(i)) {
                if symbol.line_end >= start {
                    symbol.line_end = start.saturating_sub(1).max(symbol.line_start);
                }
            }
        }
        let scopes = std::mem::take(&mut self.scopes);
        self.function(node, node, false);
        self.scopes = scopes;
        self.defs.extend(enclosing);
    }

    /// A function with a body, or with `= default` or `= delete`.
    fn function(&mut self, node: Node, outer: Node, friend: bool) {
        let head = node
            .child_by_field_name("declarator")
            .and_then(|d| self.function_head(d));
        let Some(head) = head else {
            // Not a function this parser can name; its calls are still read.
            self.template_head = None;
            self.visit_children(node);
            return;
        };
        let params = self.parameters(head.parameters);
        let specifiers = self.specifiers(node);
        let index = self.function_symbol(
            node,
            outer,
            &head,
            specifiers,
            Body::Defined,
            friend,
            &params,
        );

        let scopes = std::mem::take(&mut self.scopes);
        self.scopes.push(params.bindings.iter().cloned().collect());
        self.defs.push(Def {
            kind: DefKind::Function,
            index: Some(index),
            path: Vec::new(),
        });
        for value in &params.defaults {
            self.expr(*value);
        }
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        for child in children {
            match child.kind() {
                "field_initializer_list" => self.initializers(child),
                "compound_statement" | "try_statement" => self.visit(child),
                _ => {}
            }
        }
        self.defs.pop();
        self.scopes = scopes;
    }

    /// `: Base(args), member_(args)`. Both are written like a constructor
    /// call; which one names a class is for the resolver to say.
    fn initializers(&mut self, list: Node) {
        let mut cursor = list.walk();
        let items: Vec<Node> = list
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "field_initializer")
            .collect();
        for item in items {
            let Some(name_node) = item.named_child(0) else {
                continue;
            };
            let arguments = item.named_child(1);
            let slot = self.out.calls.len();
            let passed = self.arguments(arguments);
            let Some((name, qualifier, at)) = self.declared_name(name_node) else {
                continue;
            };
            if arguments.is_some_and(|a| a.kind() == "argument_list") {
                let qualifier = (!qualifier.is_empty()).then(|| qualifier.join("::"));
                self.emit(slot, at, name, CallForm::New, qualifier, None, None, passed);
            }
        }
    }

    // ------------------------------------------------------------------
    // Declarations
    // ------------------------------------------------------------------

    /// The name a declarator introduces and the type it gives `base`.
    fn declared<'t>(&self, declarator: Node<'t>, base: TypeExpr) -> (Option<Node<'t>>, TypeExpr) {
        match declarator.kind() {
            "identifier" | "field_identifier" | "type_identifier" => (Some(declarator), base),
            "pointer_declarator"
            | "abstract_pointer_declarator"
            | "array_declarator"
            | "abstract_array_declarator" => match declarator.child_by_field_name("declarator") {
                Some(inner) => self.declared(inner, pointer(base)),
                None => (None, pointer(base)),
            },
            "function_declarator" | "abstract_function_declarator" => {
                match declarator.child_by_field_name("declarator") {
                    Some(inner) => (self.declared(inner, callable()).0, callable()),
                    None => (None, callable()),
                }
            }
            "init_declarator" => match declarator.child_by_field_name("declarator") {
                Some(inner) => self.declared(inner, base),
                None => (None, base),
            },
            "reference_declarator"
            | "abstract_reference_declarator"
            | "parenthesized_declarator"
            | "abstract_parenthesized_declarator"
            | "attributed_declarator"
            | "variadic_declarator" => {
                let mut cursor = declarator.walk();
                let inner = declarator
                    .named_children(&mut cursor)
                    .filter(|c| !c.is_error() && !matches!(c.kind(), "type_qualifier" | "comment"))
                    .last();
                match inner {
                    Some(inner) => self.declared(inner, base),
                    None => (None, base),
                }
            }
            _ => (None, base),
        }
    }

    /// The type an expression of types names: `const std::vector<Foo*>&`.
    fn type_expr(&self, node: Node) -> TypeExpr {
        match node.kind() {
            "primitive_type" | "sized_type_specifier" => {
                TypeExpr::named(&compact(self.text(node), 40))
            }
            "type_identifier" | "identifier" | "namespace_identifier" | "field_identifier" => {
                let name = self.text(node);
                if self.is_type_param(name) {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::named(name)
                }
            }
            "template_type" => {
                let name = node
                    .child_by_field_name("name")
                    .map(|n| self.text(n))
                    .unwrap_or_default();
                if name.is_empty() || self.is_type_param(name) {
                    return TypeExpr::Unknown;
                }
                TypeExpr::Named {
                    path: vec![name.to_string()],
                    args: self.template_arguments(node),
                }
            }
            "qualified_identifier" => {
                let path = self.path_segments(node);
                if path.is_empty() || self.is_type_param(&path[0]) {
                    return TypeExpr::Unknown;
                }
                // The arguments of the last template on the path:
                // `std::vector<Node*>::iterator` is known by them.
                let mut args = Vec::new();
                let mut last = node;
                loop {
                    for part in [last.child_by_field_name("scope"), Some(last)] {
                        let own = part
                            .filter(|p| p.kind() != "qualified_identifier")
                            .map(|p| self.template_arguments(p))
                            .unwrap_or_default();
                        if !own.is_empty() {
                            args = own;
                        }
                    }
                    match last.child_by_field_name("name") {
                        Some(name) if last.kind() == "qualified_identifier" => last = name,
                        _ => break,
                    }
                }
                TypeExpr::Named { path, args }
            }
            kind if is_record(kind) => match node.child_by_field_name("name") {
                Some(name) => self.type_expr(name),
                None => TypeExpr::Unknown,
            },
            "dependent_type" => last_named_child(node)
                .map(|n| self.type_expr(n))
                .unwrap_or(TypeExpr::Unknown),
            "type_descriptor" => {
                let base = node
                    .child_by_field_name("type")
                    .map(|t| self.type_expr(t))
                    .unwrap_or(TypeExpr::Unknown);
                match node.child_by_field_name("declarator") {
                    Some(declarator) => self.declared(declarator, base).1,
                    None => base,
                }
            }
            _ => TypeExpr::Unknown,
        }
    }

    fn template_arguments(&self, node: Node) -> Vec<TypeExpr> {
        let Some(arguments) = node.child_by_field_name("arguments") else {
            return Vec::new();
        };
        let mut cursor = arguments.walk();
        arguments
            .named_children(&mut cursor)
            .filter(|c| c.kind() != "comment")
            .map(|c| self.type_expr(c))
            .collect()
    }

    /// A declaration at namespace or class level: prototypes, member
    /// function declarations, variables and fields.
    fn declaration(&mut self, node: Node, outer: Node) {
        let type_node = node.child_by_field_name("type");
        if let Some(record) = type_node.filter(|t| is_record(t.kind())) {
            self.record(record, outer, None);
        }
        let specifiers = self.specifiers(node);
        let default_value = node.child_by_field_name("default_value");
        let is_zero = |walker: &Self, value: Option<Node>| {
            value.is_some_and(|v| walker.text(v).trim() == "0")
        };
        let mut cursor = node.walk();
        let declarators: Vec<Node> = node
            .children_by_field_name("declarator", &mut cursor)
            .collect();
        let mut declares_function = false;
        for declarator in declarators {
            let (inner, value) = match declarator.kind() {
                "init_declarator" => (
                    declarator.child_by_field_name("declarator"),
                    declarator.child_by_field_name("value"),
                ),
                _ => (Some(declarator), None),
            };
            let Some(inner) = inner else { continue };
            if let Some(head) = self.function_head(inner) {
                declares_function = true;
                if self.written_by_macro(node, &head) && !specifiers.is_extern {
                    // `DISALLOW_COPY(Name);` declares nothing by that name.
                    continue;
                }
                let params = self.parameters(head.parameters);
                // `Registry registry(Create(1));` is read as a function
                // declaration with a parameter of the type `Create`.
                if let Some(list) = head
                    .parameters
                    .filter(|_| self.cpp && !specifiers.is_extern)
                {
                    self.arguments_read_as_parameters(list);
                }
                let written = value.map(|v| self.text(v).trim());
                let body = if is_zero(self, default_value) || is_zero(self, value) {
                    Body::Pure
                } else if matches!(written, Some("default" | "delete")) {
                    Body::Defined
                } else {
                    Body::Declared
                };
                self.function_symbol(node, outer, &head, specifiers, body, false, &params);
                for value in &params.defaults {
                    self.expr(*value);
                }
                continue;
            }
            let base = self
                .declared_base(node, None)
                .ty
                .unwrap_or(TypeExpr::Unknown);
            self.sizes(inner);
            let (name, ty) = self.declared(inner, base);
            if let Some(name) = name {
                let name = self.text(name).to_string();
                self.out.fields.push(ParsedField {
                    module: self.namespace_path(),
                    owner: self.class_path(),
                    owner_index: self.enclosing_class(),
                    name,
                    ty,
                    kind: FieldKind::Field,
                });
            }
            if let Some(value) = value {
                self.initializer(value);
            }
        }
        self.template_head = None;
        if let Some(value) = default_value.filter(|_| !declares_function) {
            self.initializer(value);
        }
    }

    fn initializer(&mut self, value: Node) {
        match value.kind() {
            "argument_list" | "initializer_list" => self.visit_children(value),
            _ => {
                self.expr(value);
            }
        }
    }

    fn bind(&mut self, name: &str, ty: TypeExpr) {
        if let Some(scope) = self.scopes.last_mut() {
            let ty = if ty.depth() > MAX_TYPE_DEPTH {
                TypeExpr::Unknown
            } else {
                ty
            };
            scope.insert(name.to_string(), ty);
        }
    }

    fn lookup(&self, name: &str) -> Option<&TypeExpr> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    /// A declaration inside a function body: local variables.
    fn local_declaration(&mut self, node: Node) {
        let type_node = node.child_by_field_name("type");
        if let Some(record) = type_node.filter(|t| is_record(t.kind())) {
            self.record(record, node, None);
        }
        let inferred = type_node.is_some_and(|t| {
            matches!(t.kind(), "placeholder_type_specifier" | "decltype" | "auto")
        });
        let base = type_node
            .map(|t| self.type_expr(t))
            .unwrap_or(TypeExpr::Unknown);
        let specifiers = self.specifiers(node);
        // `if (Edge* e = node->in_edge())`: the declaration of a condition
        // has its value beside its declarator.
        let condition_value = node.child_by_field_name("value").map(|v| self.expr(v));
        let mut cursor = node.walk();
        let declarators: Vec<Node> = node
            .children_by_field_name("declarator", &mut cursor)
            .collect();
        for declarator in declarators {
            match declarator.kind() {
                "init_declarator" => {
                    let value = declarator.child_by_field_name("value");
                    let value_type = match value {
                        Some(v) if matches!(v.kind(), "argument_list" | "initializer_list") => {
                            self.visit_children(v);
                            TypeExpr::Unknown
                        }
                        Some(v) => self.expr(v),
                        None => TypeExpr::Unknown,
                    };
                    let Some(inner) = declarator.child_by_field_name("declarator") else {
                        continue;
                    };
                    if inner.kind() == "structured_binding_declarator" {
                        self.bind_all(inner);
                        continue;
                    }
                    self.sizes(inner);
                    let (name, declared) = self.declared(inner, base.clone());
                    if let Some(name) = name {
                        let ty = if inferred { value_type } else { declared };
                        self.bind(self.text(name), ty);
                    }
                }
                "function_declarator" => {
                    // In C this is a prototype. In C++ it is one after
                    // `extern` or `void`, with no parameters, or with a
                    // parameter of a built-in type, which no expression
                    // is. Otherwise C++ reads `Slice key(GetKey(x));` this
                    // way: a variable with constructor arguments.
                    let parameters = declarator.child_by_field_name("parameters");
                    let declares = parameters.is_none_or(|list| {
                        let mut cursor = list.walk();
                        let items: Vec<Node> = list.named_children(&mut cursor).collect();
                        items.is_empty()
                            || items.iter().any(|item| {
                                item.child_by_field_name("type").is_some_and(|t| {
                                    matches!(t.kind(), "primitive_type" | "sized_type_specifier")
                                })
                            })
                    });
                    let prototype = !self.cpp
                        || specifiers.is_extern
                        || base == TypeExpr::named("void")
                        || declares;
                    let name = declarator
                        .child_by_field_name("declarator")
                        .filter(|n| n.kind() == "identifier");
                    match name {
                        Some(name) if !prototype => {
                            self.bind(self.text(name), base.clone());
                            if let Some(parameters) = declarator.child_by_field_name("parameters") {
                                self.arguments_read_as_parameters(parameters);
                            }
                        }
                        Some(_) => {}
                        None => {
                            let (name, ty) = self.declared(declarator, base.clone());
                            if let Some(name) = name {
                                self.bind(self.text(name), ty);
                            }
                        }
                    }
                }
                "structured_binding_declarator" => self.bind_all(declarator),
                _ => {
                    self.sizes(declarator);
                    let (name, ty) = self.declared(declarator, base.clone());
                    if let Some(name) = name {
                        let ty = match &condition_value {
                            Some(value) if inferred => value.clone(),
                            _ => ty,
                        };
                        self.bind(self.text(name), ty);
                    }
                }
            }
        }
    }

    /// `char buffer[Size()]`: the calls written in array sizes.
    fn sizes(&mut self, declarator: Node) {
        let mut current = Some(declarator);
        for _ in 0..32 {
            let Some(node) = current else { break };
            if !matches!(
                node.kind(),
                "array_declarator" | "pointer_declarator" | "init_declarator"
            ) {
                break;
            }
            if let Some(size) = node
                .child_by_field_name("size")
                .filter(|_| node.kind() == "array_declarator")
            {
                self.expr(size);
            }
            current = node.child_by_field_name("declarator");
        }
    }

    fn bind_all(&mut self, declarator: Node) {
        let mut cursor = declarator.walk();
        let names: Vec<Node> = declarator
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "identifier")
            .collect();
        for name in names {
            self.bind(self.text(name), TypeExpr::Unknown);
        }
    }

    /// `MACRO (Next(x)) { … }` is read as a definition whose declarator is
    /// `(Next(x))`: a function declarator there is the call `Next(x)`.
    fn call_read_as_declarator(&mut self, declarator: Node) {
        let mut current = Some(declarator);
        for _ in 0..8 {
            let Some(node) = current else { return };
            match node.kind() {
                "function_declarator" => {
                    let name = node
                        .child_by_field_name("declarator")
                        .filter(|n| n.kind() == "identifier");
                    let parameters = node.child_by_field_name("parameters");
                    if let (Some(name), Some(parameters)) = (name, parameters) {
                        let slot = self.out.calls.len();
                        let mut cursor = parameters.walk();
                        let count = parameters
                            .named_children(&mut cursor)
                            .filter(|c| c.kind() != "comment")
                            .count() as u32;
                        self.arguments_read_as_parameters(parameters);
                        let text = self.text(name).to_string();
                        let held = self.lookup(&text).cloned();
                        self.emit(
                            slot,
                            name,
                            text,
                            CallForm::Free,
                            None,
                            None,
                            held,
                            (count, Vec::new()),
                        );
                    }
                    return;
                }
                "parenthesized_declarator" => current = last_named_child(node),
                "pointer_declarator" => current = node.child_by_field_name("declarator"),
                _ => return,
            }
        }
    }

    /// `Slice key(GetKey(x));` is read as a function declaration whose
    /// parameter has the type `GetKey` and the declarator `(x)`. That
    /// parameter is the call `GetKey(x)`.
    fn arguments_read_as_parameters(&mut self, parameters: Node) {
        let mut cursor = parameters.walk();
        let items: Vec<Node> = parameters
            .named_children(&mut cursor)
            .filter(|c| c.kind() == "parameter_declaration")
            .collect();
        for item in items {
            let (Some(name), Some(declarator)) = (
                item.child_by_field_name("type"),
                item.child_by_field_name("declarator"),
            ) else {
                continue;
            };
            if name.kind() != "type_identifier"
                || declarator.kind() != "abstract_function_declarator"
            {
                continue;
            }
            let Some(inner) = declarator.child_by_field_name("parameters") else {
                continue;
            };
            let slot = self.out.calls.len();
            let mut cursor = inner.walk();
            let count = inner
                .named_children(&mut cursor)
                .filter(|c| c.kind() != "comment")
                .count() as u32;
            self.arguments_read_as_parameters(inner);
            let text = self.text(name).to_string();
            let held = self.lookup(&text).cloned();
            self.emit(
                slot,
                name,
                text,
                CallForm::Free,
                None,
                None,
                held,
                (count, Vec::new()),
            );
        }
    }

    fn range_for(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        let over = node
            .child_by_field_name("right")
            .map(|r| self.expr(r))
            .unwrap_or(TypeExpr::Unknown);
        let type_node = node.child_by_field_name("type");
        let inferred = type_node.is_some_and(|t| {
            matches!(t.kind(), "placeholder_type_specifier" | "decltype" | "auto")
        });
        let base = type_node
            .map(|t| self.type_expr(t))
            .unwrap_or(TypeExpr::Unknown);
        if let Some(declarator) = node.child_by_field_name("declarator") {
            if declarator.kind() == "structured_binding_declarator" {
                self.bind_all(declarator);
            } else {
                let (name, declared) = self.declared(declarator, base);
                if let Some(name) = name {
                    // `for (auto x : range)` binds `*range.begin()`.
                    let ty = if inferred {
                        TypeExpr::Deref(Box::new(TypeExpr::Call {
                            form: CallForm::Method,
                            name: "begin".to_string(),
                            qualifier: Vec::new(),
                            receiver: Some(Box::new(over)),
                        }))
                    } else {
                        declared
                    };
                    self.bind(self.text(name), ty);
                }
            }
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.scopes.pop();
    }

    fn catch(&mut self, node: Node) {
        self.scopes.push(HashMap::new());
        let params = self.parameters(node.child_by_field_name("parameters"));
        for (name, ty) in params.bindings {
            self.bind(&name, ty);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.scopes.pop();
    }

    // ------------------------------------------------------------------
    // Expressions and calls
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        slot: usize,
        name_node: Node,
        callee_name: String,
        form: CallForm,
        qualifier: Option<String>,
        receiver: Option<&str>,
        receiver_type: Option<TypeExpr>,
        arguments: (u32, Vec<TypeExpr>),
    ) {
        let position = name_node.start_position();
        let caller_index = self.caller();
        let caller_name = caller_index
            .map(|i| self.out.symbols[i].qualified_name.clone())
            .unwrap_or_else(|| "<module>".to_string());
        let call = ParsedCall {
            caller_name,
            callee_name,
            line: position.row as u32 + 1,
            col: Some(position.column as u32),
            form,
            qualifier,
            receiver: receiver.map(|r| compact(r, 120)),
            receiver_type: call_site(receiver_type, arguments.1),
            caller_index,
            module: self.namespace_path(),
            arg_count: Some(arguments.0),
        };
        // Calls are kept in the order their names are written: a call comes
        // before the calls in its arguments.
        let slot = slot.min(self.out.calls.len());
        self.out.calls.insert(slot, call);
    }

    /// Read the arguments of a call; returns how many there are and the
    /// type of each, as far as it can be read.
    fn arguments(&mut self, arguments: Option<Node>) -> (u32, Vec<TypeExpr>) {
        let Some(arguments) = arguments else {
            return (0, Vec::new());
        };
        let mut cursor = arguments.walk();
        let items: Vec<Node> = arguments
            .named_children(&mut cursor)
            .filter(|c| c.kind() != "comment")
            .collect();
        let mut types = Vec::with_capacity(items.len());
        for item in &items {
            types.push(match item.kind() {
                "compound_statement" => {
                    self.visit(*item);
                    TypeExpr::Unknown
                }
                _ => self.expr(*item),
            });
        }
        (items.len() as u32, types)
    }

    fn is_arrow(&self, node: Node) -> bool {
        let mut cursor = node.walk();
        let found = node.children(&mut cursor).any(|c| c.kind() == "->");
        found
    }

    /// Walk an expression: record the calls in it and describe its type.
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
            "this" => pointer(TypeExpr::named(SELF_TYPE)),
            "qualified_identifier" => {
                let path = self.path_segments(node);
                if path.is_empty() {
                    TypeExpr::Unknown
                } else {
                    TypeExpr::Item { path }
                }
            }
            "parenthesized_expression" => {
                let mut cursor = node.walk();
                let inner: Vec<Node> = node
                    .named_children(&mut cursor)
                    .filter(|c| c.kind() != "comment")
                    .collect();
                match inner.as_slice() {
                    [only] => self.expr(*only),
                    _ => {
                        self.visit_children(node);
                        TypeExpr::Unknown
                    }
                }
            }
            "call_expression" => self.call(node),
            "field_expression" => {
                let base = node
                    .child_by_field_name("argument")
                    .map(|a| self.expr(a))
                    .unwrap_or(TypeExpr::Unknown);
                let base = if self.is_arrow(node) {
                    TypeExpr::Deref(Box::new(base))
                } else {
                    base
                };
                match node
                    .child_by_field_name("field")
                    .filter(|f| f.kind() == "field_identifier")
                {
                    Some(field) => TypeExpr::Field {
                        base: Box::new(base),
                        name: self.text(field).to_string(),
                    },
                    None => TypeExpr::Unknown,
                }
            }
            "pointer_expression" => {
                let inner = node
                    .child_by_field_name("argument")
                    .map(|a| self.expr(a))
                    .unwrap_or(TypeExpr::Unknown);
                if node.child(0).is_some_and(|op| op.kind() == "&") {
                    pointer(inner)
                } else {
                    TypeExpr::Deref(Box::new(inner))
                }
            }
            "subscript_expression" => {
                let mut base = TypeExpr::Unknown;
                let mut cursor = node.walk();
                let mut children = Vec::new();
                if cursor.goto_first_child() {
                    loop {
                        children.push((cursor.field_name(), cursor.node()));
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                }
                for (field, child) in children {
                    if !child.is_named() {
                        continue;
                    }
                    if field == Some("argument") {
                        base = self.expr(child);
                    } else {
                        self.visit(child);
                    }
                }
                TypeExpr::Inner(Box::new(base))
            }
            "new_expression" => self.new_expression(node),
            "cast_expression" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| self.type_expr(t))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(value) = node.child_by_field_name("value") {
                    self.expr(value);
                }
                ty
            }
            "compound_literal_expression" => {
                let ty = node
                    .child_by_field_name("type")
                    .map(|t| self.type_expr(t))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(value) = node.child_by_field_name("value") {
                    self.visit_children(value);
                }
                ty
            }
            "conditional_expression" => {
                if let Some(condition) = node.child_by_field_name("condition") {
                    self.expr(condition);
                }
                let first = node
                    .child_by_field_name("consequence")
                    .map(|c| self.expr(c))
                    .unwrap_or(TypeExpr::Unknown);
                let second = node
                    .child_by_field_name("alternative")
                    .map(|a| self.expr(a))
                    .unwrap_or(TypeExpr::Unknown);
                if first.is_unknown() {
                    second
                } else {
                    first
                }
            }
            "assignment_expression" => {
                let left = node
                    .child_by_field_name("left")
                    .map(|l| self.expr(l))
                    .unwrap_or(TypeExpr::Unknown);
                if let Some(right) = node.child_by_field_name("right") {
                    self.visit(right);
                }
                left
            }
            "comma_expression" => {
                if let Some(left) = node.child_by_field_name("left") {
                    self.expr(left);
                }
                node.child_by_field_name("right")
                    .map(|r| self.expr(r))
                    .unwrap_or(TypeExpr::Unknown)
            }
            "lambda_expression" => {
                self.lambda(node);
                callable()
            }
            "number_literal" => TypeExpr::named("int"),
            "char_literal" => TypeExpr::named("char"),
            "true" | "false" => TypeExpr::named("bool"),
            "string_literal" | "raw_string_literal" | "concatenated_string" => {
                pointer(TypeExpr::named("char"))
            }
            "field_identifier" | "type_identifier" | "primitive_type" | "null" | "nullptr"
            | "type_descriptor" | "comment" => TypeExpr::Unknown,
            _ => {
                self.visit_children(node);
                TypeExpr::Unknown
            }
        }
    }

    fn lambda(&mut self, node: Node) {
        if let Some(captures) = node.child_by_field_name("captures") {
            self.visit_children(captures);
        }
        self.scopes.push(HashMap::new());
        let parameters = node
            .child_by_field_name("declarator")
            .and_then(|d| d.child_by_field_name("parameters"));
        let params = self.parameters(parameters);
        for (name, ty) in params.bindings {
            self.bind(&name, ty);
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.scopes.pop();
    }

    /// `new ns::Foo(args)`: a constructor call written at the class name.
    fn new_expression(&mut self, node: Node) -> TypeExpr {
        if let Some(placement) = node.child_by_field_name("placement") {
            self.visit_children(placement);
        }
        let Some(type_node) = node.child_by_field_name("type") else {
            self.visit_children(node);
            return TypeExpr::Unknown;
        };
        let ty = self.type_expr(type_node);
        let array = node.child_by_field_name("declarator");
        if let Some(array) = array {
            self.visit_children(array);
        }
        let arguments = node.child_by_field_name("arguments");
        let slot = self.out.calls.len();
        let passed = self.arguments(arguments);
        // `new T*[n]` makes pointers, not a `T`. The grammar ends the
        // expression before the `*`.
        let pointers = self
            .src
            .get(node.end_byte()..)
            .is_some_and(|rest| rest.trim_start().starts_with('*'));
        if pointers {
            return pointer(pointer(ty));
        }
        if array.is_none() {
            if let Some((name, qualifier, at)) = self.declared_name(type_node) {
                if !self.is_type_param(&name)
                    && !qualifier.first().is_some_and(|q| self.is_type_param(q))
                {
                    let qualifier = (!qualifier.is_empty()).then(|| qualifier.join("::"));
                    self.emit(slot, at, name, CallForm::New, qualifier, None, None, passed);
                }
            }
        }
        pointer(ty)
    }

    fn call(&mut self, node: Node) -> TypeExpr {
        let arguments = node.child_by_field_name("arguments");
        let Some(mut function) = node.child_by_field_name("function") else {
            self.visit_children(node);
            return TypeExpr::Unknown;
        };
        // `(name)(args)`: parentheses around the name change nothing.
        while function.kind() == "parenthesized_expression" {
            let mut cursor = function.walk();
            let inner: Vec<Node> = function
                .named_children(&mut cursor)
                .filter(|c| c.kind() != "comment")
                .collect();
            match inner.as_slice() {
                [only]
                    if matches!(
                        only.kind(),
                        "identifier"
                            | "qualified_identifier"
                            | "field_expression"
                            | "template_function"
                            | "parenthesized_expression"
                    ) =>
                {
                    function = *only
                }
                _ => break,
            }
        }
        match function.kind() {
            "identifier" => {
                let name = self.text(function).to_string();
                let held = self.lookup(&name).cloned();
                let slot = self.out.calls.len();
                let passed = self.arguments(arguments);
                self.emit(
                    slot,
                    function,
                    name.clone(),
                    CallForm::Free,
                    None,
                    None,
                    held.clone(),
                    passed,
                );
                match held {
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
            "template_function" => {
                let Some(name_node) = function.child_by_field_name("name") else {
                    self.arguments(arguments);
                    return TypeExpr::Unknown;
                };
                let name = self.text(name_node).to_string();
                let first = self.template_arguments(function).into_iter().next();
                if matches!(
                    name.as_str(),
                    "static_cast" | "dynamic_cast" | "reinterpret_cast" | "const_cast"
                ) {
                    // A cast is no call; its value has the type it names.
                    self.arguments(arguments);
                    return first.unwrap_or(TypeExpr::Unknown);
                }
                let slot = self.out.calls.len();
                let passed = self.arguments(arguments);
                self.emit(
                    slot,
                    name_node,
                    name.clone(),
                    CallForm::Free,
                    None,
                    None,
                    None,
                    passed,
                );
                made_by(&name, first).unwrap_or(TypeExpr::Call {
                    form: CallForm::Free,
                    name,
                    qualifier: Vec::new(),
                    receiver: None,
                })
            }
            "qualified_identifier" => {
                let Some((name, qualifier, at)) = self.declared_name(function) else {
                    self.arguments(arguments);
                    return TypeExpr::Unknown;
                };
                let global = function.child_by_field_name("scope").is_none();
                let mut last = function;
                while let Some(inner) = last
                    .child_by_field_name("name")
                    .filter(|_| last.kind() == "qualified_identifier")
                {
                    last = inner;
                }
                let first = self.template_arguments(last).into_iter().next();
                let slot = self.out.calls.len();
                let passed = self.arguments(arguments);
                let written = if global {
                    format!("::{}", qualifier.join("::"))
                } else {
                    qualifier.join("::")
                };
                self.emit(
                    slot,
                    at,
                    name.clone(),
                    CallForm::Path,
                    Some(written),
                    None,
                    None,
                    passed,
                );
                let made = (qualifier.len() == 1 && qualifier[0] == "std")
                    .then(|| made_by(&name, first))
                    .flatten();
                made.unwrap_or(TypeExpr::Call {
                    form: CallForm::Path,
                    name,
                    qualifier,
                    receiver: None,
                })
            }
            "field_expression" => {
                let (Some(argument), Some(field)) = (
                    function.child_by_field_name("argument"),
                    function.child_by_field_name("field"),
                ) else {
                    self.visit_children(function);
                    self.arguments(arguments);
                    return TypeExpr::Unknown;
                };
                let receiver = self.expr(argument);
                let receiver = if self.is_arrow(function) {
                    TypeExpr::Deref(Box::new(receiver))
                } else {
                    receiver
                };
                let Some((name, qualifier, at)) = self.declared_name(field) else {
                    self.arguments(arguments);
                    return TypeExpr::Unknown;
                };
                let slot = self.out.calls.len();
                let passed = self.arguments(arguments);
                // `p->Base::f()` names the class whose `f` is meant.
                let qualifier = (!qualifier.is_empty()).then(|| qualifier.join("::"));
                self.emit(
                    slot,
                    at,
                    name.clone(),
                    CallForm::Method,
                    qualifier,
                    Some(self.text(argument)),
                    Some(receiver.clone()),
                    passed,
                );
                TypeExpr::Call {
                    form: CallForm::Method,
                    name,
                    qualifier: Vec::new(),
                    receiver: Some(Box::new(receiver)),
                }
            }
            // `int(x)`: a conversion.
            "primitive_type" | "sized_type_specifier" => {
                self.arguments(arguments);
                self.type_expr(function)
            }
            // `(*fp)(x)`, `table[i](x)`, `f()(x)`: no name is called.
            _ => {
                self.expr(function);
                self.arguments(arguments);
                TypeExpr::Unknown
            }
        }
    }
}

/// `make_unique<T>(…)` and `make_shared<T>(…)` say what they make.
fn made_by(name: &str, of: Option<TypeExpr>) -> Option<TypeExpr> {
    let smart = match name {
        "make_unique" => "unique_ptr",
        "make_shared" => "shared_ptr",
        _ => return None,
    };
    Some(TypeExpr::Named {
        path: vec!["std".to_string(), smart.to_string()],
        args: vec![of?],
    })
}
