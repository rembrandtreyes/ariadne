//! Developer tool: print the tree-sitter syntax tree of a source file.
//!
//! Usage: cargo run --example dump_tree -- <file>
//! The language is picked from the file extension.

use ariadne::parse::types::Language;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: dump_tree <file>"))?;
    let ext = std::path::Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    let language = Language::from_extension(ext)
        .ok_or_else(|| anyhow::anyhow!("unsupported extension: {ext}"))?;
    let grammar: tree_sitter::Language = match language {
        Language::Rust => tree_sitter_rust::LANGUAGE.into(),
        Language::Python => tree_sitter_python::LANGUAGE.into(),
        Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Language::TypeScript if ext == "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Language::Go => tree_sitter_go::LANGUAGE.into(),
        Language::Java => tree_sitter_java::LANGUAGE.into(),
        Language::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        Language::Ruby => tree_sitter_ruby::LANGUAGE.into(),
        Language::Php => tree_sitter_php::LANGUAGE_PHP.into(),
        Language::C => tree_sitter_c::LANGUAGE.into(),
        Language::Cpp => tree_sitter_cpp::LANGUAGE.into(),
        Language::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
        Language::Swift => tree_sitter_swift::LANGUAGE.into(),
    };
    let source = std::fs::read_to_string(&path)?;
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar)?;
    let tree = parser
        .parse(&source, None)
        .ok_or_else(|| anyhow::anyhow!("parse failed"))?;
    print_node(tree.root_node(), &source, 0, None);
    Ok(())
}

fn print_node(node: tree_sitter::Node, source: &str, depth: usize, field: Option<&str>) {
    let indent = "  ".repeat(depth);
    let label = field.map(|f| format!("{f}: ")).unwrap_or_default();
    if node.child_count() == 0 {
        let text = node.utf8_text(source.as_bytes()).unwrap_or_default();
        if node.is_named() {
            println!("{indent}{label}{} {:?}", node.kind(), text);
        }
        return;
    }
    println!("{indent}{label}{}", node.kind());
    let mut cursor = node.walk();
    for (i, child) in node.children(&mut cursor).enumerate() {
        print_node(
            child,
            source,
            depth + 1,
            node.field_name_for_child(i as u32),
        );
    }
}
