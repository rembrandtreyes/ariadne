//! Developer tool: print what a language parser extracts from a file, as JSON.
//!
//! Usage: cargo run --example dump_parse -- <file>

use ariadne::parse::types::Language;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: dump_parse <file>"))?;
    let ext = std::path::Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    let language = Language::from_extension(ext)
        .ok_or_else(|| anyhow::anyhow!("unsupported extension: {ext}"))?;
    let source = std::fs::read_to_string(&path)?;
    let result = ariadne::parse::get_parser(language).parse_file(&source, &path)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
