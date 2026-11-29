//! C and C++ parser.
//!
//! Reads a file with the tree-sitter grammar and counts its syntax errors.
//! Symbols and calls are not extracted yet.

use crate::parse::types::{Language, ParseResult};
use crate::parse::LanguageParser;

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
        let mut parser = tree_sitter::Parser::new();
        if self.language == Language::Cpp {
            parser.set_language(&tree_sitter_cpp::LANGUAGE.into())?;
        } else {
            parser.set_language(&tree_sitter_c::LANGUAGE.into())?;
        }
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
