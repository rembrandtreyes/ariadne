//! Kotlin parser.
//!
//! Reads a file with the tree-sitter grammar and counts its syntax errors.
//! Symbols and calls are not extracted yet.

use crate::parse::types::{Language, ParseResult};
use crate::parse::LanguageParser;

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
        let tree = parser
            .parse(source, None)
            .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", file_path))?;
        let root = tree.root_node();
        crate::parse::ensure_walkable(root, file_path)?;
        Ok(ParseResult {
            syntax_error_count: crate::parse::count_syntax_errors(root),
            ..ParseResult::default()
        })
    }
}
