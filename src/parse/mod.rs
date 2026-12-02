pub mod c_family;
pub mod class_facts;
pub mod csharp;
pub mod ecma;
pub mod go;
pub mod java;
pub mod javascript;
pub mod kotlin;
pub mod php;
pub mod python;
pub mod ruby;
pub mod rust_lang;
pub mod swift;
pub mod types;
pub mod typescript;

use types::{Language, ParseResult};

/// Count ERROR and MISSING nodes in a parse tree.
///
/// tree-sitter is error-tolerant: syntax it cannot parse becomes ERROR/MISSING
/// nodes inside an `Ok` tree, and symbols/calls under those nodes are silently
/// absent from extraction. Parsers store this count on `ParseResult` so
/// downstream consumers can judge whether graph answers for a file are
/// trustworthy. Clean trees exit in O(1) via `has_error()`; only error-bearing
/// subtrees are walked (`has_error()` is true for every ancestor of an error).
pub fn count_syntax_errors(node: tree_sitter::Node) -> usize {
    // An explicit stack: error subtrees can be arbitrarily deep.
    let mut count = 0;
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        if !(node.has_error() || node.is_missing()) {
            continue;
        }
        count += usize::from(node.is_error() || node.is_missing());
        let mut cursor = node.walk();
        pending.extend(node.children(&mut cursor));
    }
    count
}

/// Does `rest`, the text after an `&`, start a character reference
/// (`amp;`, `#38;`, `#x26;`)?
pub fn starts_character_reference(rest: &str) -> bool {
    rest.find(';').is_some_and(|end| {
        let name = &rest[..end];
        !name.is_empty()
            && name.len() <= 32
            && (name.chars().all(|c| c.is_ascii_alphanumeric())
                || name.strip_prefix('#').is_some_and(|n| {
                    n.strip_prefix(['x', 'X'])
                        .map_or(n.chars().all(|c| c.is_ascii_digit()), |hex| {
                            hex.chars().all(|c| c.is_ascii_hexdigit())
                        })
                }))
    })
}

/// `text` with each `&` in JSX text that starts no character reference
/// (`<h3>Terms & Conditions</h3>`) written over with `+`, where it broke the
/// parse; `None` when none did. TypeScript and Babel read such an `&` as
/// text; tree-sitter's JavaScript and TypeScript grammars (0.23, the latest
/// releases) read every `&` in JSX text as the start of a character
/// reference, and the rest of the text becomes an ERROR. Offsets do not
/// move. `root` is the tree parsed from `text`.
pub fn rewrite_jsx_text_ampersands(root: tree_sitter::Node, text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut changed = false;
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        if !node.has_error() {
            continue;
        }
        if node.is_error() {
            let first_byte = |from: usize, to: usize| {
                (from..to)
                    .find(|&i| !bytes[i].is_ascii_whitespace())
                    .filter(|&i| bytes[i] == b'&')
            };
            // The TypeScript grammar stops at the `&` and keeps the element:
            // the rest of the text is an ERROR inside it.
            let in_jsx = node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "jsx_element" | "jsx_fragment"));
            let inside = in_jsx
                .then(|| first_byte(node.start_byte(), node.end_byte()))
                .flatten();
            // The JavaScript grammar gives up on the element: the ERROR holds
            // its opening tag, the text before the `&`, and the `&`.
            let after = node
                .named_child(node.named_child_count().saturating_sub(1))
                .filter(|last| last.kind() == "jsx_text")
                .and_then(|last| first_byte(last.end_byte(), node.end_byte()));
            for amp in [inside, after].into_iter().flatten() {
                // JSX text runs to the next tag or expression. Every bare `&`
                // in the run goes at once: the grammar reports only the first,
                // and the error count would not drop for one alone.
                let run_end = text[amp..].find(['<', '{']).map_or(text.len(), |k| amp + k);
                for (offset, _) in text[amp..run_end].match_indices('&') {
                    let at = amp + offset;
                    if !starts_character_reference(&text[at + 1..run_end]) {
                        out[at] = b'+';
                        changed = true;
                    }
                }
            }
        }
        let mut cursor = node.walk();
        pending.extend(node.children(&mut cursor));
    }
    // Only ASCII bytes were replaced, with ASCII: still UTF-8.
    changed.then(|| String::from_utf8(out).expect("ASCII replaced with ASCII"))
}

/// Parse `text` again with each breaking JSX-text `&` written over (see
/// [`rewrite_jsx_text_ampersands`]), as long as each pass leaves fewer
/// syntax errors. Returns the better tree, its error count and the text it
/// was parsed from, or `None` when no pass helped.
pub fn reparse_jsx_text_ampersands(
    parser: &mut tree_sitter::Parser,
    tree: &tree_sitter::Tree,
    text: &str,
    errors: usize,
) -> Option<(tree_sitter::Tree, usize, String)> {
    // One `&` per pass: the grammar reports the next one only once the one
    // before it reads.
    const MAX_PASSES: usize = 32;
    let mut best: Option<(tree_sitter::Tree, usize, String)> = None;
    for _ in 0..MAX_PASSES {
        let (current_tree, current_errors, current_text) = match &best {
            Some((t, e, s)) => (t, *e, s.as_str()),
            None => (tree, errors, text),
        };
        if current_errors == 0 {
            break;
        }
        let Some(candidate) = rewrite_jsx_text_ampersands(current_tree.root_node(), current_text)
        else {
            break;
        };
        let Some(retry) = parser.parse(&candidate, None) else {
            break;
        };
        let retry_errors = count_syntax_errors(retry.root_node());
        if retry_errors >= current_errors {
            break;
        }
        best = Some((retry, retry_errors, candidate));
    }
    best
}

/// Line (1-based) of the first ERROR or MISSING node in document order, or
/// `None` for a clean tree. Only error-bearing subtrees are entered.
pub fn first_syntax_error_line(node: tree_sitter::Node) -> Option<u32> {
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        if node.is_error() || node.is_missing() {
            return Some(node.start_position().row as u32 + 1);
        }
        if !node.has_error() {
            continue;
        }
        let mut cursor = node.walk();
        let children: Vec<tree_sitter::Node> = node.children(&mut cursor).collect();
        // Last pushed is first popped: keep document order.
        pending.extend(children.into_iter().rev());
    }
    None
}

/// Deepest syntax tree the parsers walk. Hand-written code stays under a
/// hundred levels; past this a file is a generated blob or a parser stress
/// test, and a recursive walk would overflow the stack.
pub const MAX_TREE_DEPTH: usize = 1_000;

/// Stack size for threads that walk syntax trees, sized so that
/// `MAX_TREE_DEPTH` levels fit in an unoptimised build with room to spare.
pub const WALK_STACK_BYTES: usize = 64 * 1024 * 1024;

/// Refuse a tree deeper than [`MAX_TREE_DEPTH`]. Checked without recursion.
pub fn ensure_walkable(root: tree_sitter::Node, file_path: &str) -> anyhow::Result<()> {
    let mut cursor = root.walk();
    let mut depth = 0usize;
    loop {
        if cursor.goto_first_child() {
            depth += 1;
            if depth > MAX_TREE_DEPTH {
                anyhow::bail!(
                    "{file_path}: syntax nests deeper than {MAX_TREE_DEPTH} levels; not indexed"
                );
            }
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return Ok(());
            }
            depth -= 1;
        }
    }
}

/// Run `work` on a thread whose stack fits the deepest tree the parsers
/// accept. For callers outside the indexing thread pool.
pub fn on_walk_stack<T: Send>(work: impl FnOnce() -> T + Send) -> anyhow::Result<T> {
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("ariadne-parse".to_string())
            .stack_size(WALK_STACK_BYTES)
            .spawn_scoped(scope, work)?;
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("parser thread panicked"))
    })
}

/// Trait that all language parsers must implement.
pub trait LanguageParser: Send + Sync {
    fn language(&self) -> Language;
    fn parse_file(&self, source: &str, file_path: &str) -> anyhow::Result<ParseResult>;
}

/// Get a parser for the given language.
pub fn get_parser(lang: Language) -> Box<dyn LanguageParser> {
    match lang {
        Language::Python => Box::new(python::PythonParser::new()),
        Language::JavaScript => Box::new(javascript::JavaScriptParser::new()),
        Language::TypeScript => Box::new(typescript::TypeScriptParser::new()),
        Language::Go => Box::new(go::GoParser::new()),
        Language::Java => Box::new(java::JavaParser::new()),
        Language::Rust => Box::new(rust_lang::RustParser::new()),
        Language::CSharp => Box::new(csharp::CSharpParser::new()),
        Language::Ruby => Box::new(ruby::RubyParser::new()),
        Language::Php => Box::new(php::PhpParser::new()),
        Language::C => Box::new(c_family::CFamilyParser::c()),
        Language::Cpp => Box::new(c_family::CFamilyParser::cpp()),
        Language::Kotlin => Box::new(kotlin::KotlinParser::new()),
        Language::Swift => Box::new(swift::SwiftParser::new()),
    }
}
