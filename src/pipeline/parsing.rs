use crate::analysis::scope::{symbol_scope, Scope};
use crate::db::write;
use crate::db::Database;
use crate::parse;
use crate::parse::types::ParseResult;
use rayon::prelude::*;
use std::path::Path;

use super::discovery::DiscoveryResult;

/// Mark every symbol in a test file as a test, in every language.
///
/// Only some parsers mark tests themselves (Rust's `#[test]` and `mod tests`),
/// so for the rest the file's repo-relative path decides: `tests/`, `spec/`,
/// `__tests__/`, `test_*.py`, `*_test.go`, `*.spec.ts`, `MyApp.Tests/` and so
/// on (see [`crate::analysis::scope`]). Everything that answers "which tests
/// cover this?" reads the resulting `symbols.is_test`: affected tests, the
/// edit plan, diff impact and dead-code seeding. Fixtures are sample input,
/// not tests, and stay unmarked.
fn mark_test_file_symbols(rel_path: &str, result: &mut ParseResult) {
    if symbol_scope(rel_path, false) != Scope::Test {
        return;
    }
    for sym in &mut result.symbols {
        if !sym.decorators.iter().any(|d| d == "test") {
            sym.decorators.push("test".to_string());
        }
    }
}

/// Line count of a file's content: the number of `\n`, plus one when the
/// content is non-empty and does not end in `\n`.
pub fn count_lines(source: &str) -> i64 {
    let newlines = source.bytes().filter(|&b| b == b'\n').count() as i64;
    if !source.is_empty() && !source.ends_with('\n') {
        newlines + 1
    } else {
        newlines
    }
}

/// Ingest one parsed file: symbols, imports, parse-error count, line count,
/// and calls.
///
/// Shared by the full pipeline and watch-mode incremental reindex so the two
/// ingestion paths cannot drift — test-file marking, caller mapping, and
/// error reporting happen exactly once, here. Returns soft per-item errors;
/// the caller decides whether to log or aggregate them.
pub fn ingest_parse_result(
    db: &Database,
    file_id: i64,
    path: &Path,
    line_count: i64,
    result: &mut ParseResult,
) -> anyhow::Result<Vec<String>> {
    let abs_path = path.to_string_lossy();
    let mut errors = Vec::new();

    // The repo-relative path, not the absolute one: a checkout that happens to
    // live under a `tests/` directory must not turn every file into a test.
    match crate::db::query::file_path_by_id(db, file_id) {
        Ok(rel_path) => mark_test_file_symbols(&rel_path, result),
        Err(e) => errors.push(format!("Path lookup for {}: {}", abs_path, e)),
    }

    if let Err(e) = write::set_file_line_count(db, file_id, line_count) {
        errors.push(format!("Line-count update for {}: {}", abs_path, e));
    }

    if let Err(e) = write::insert_symbols_batch(db, file_id, &result.symbols) {
        errors.push(format!("Symbol insert error for {}: {}", abs_path, e));
    }

    if let Err(e) = write::insert_imports_batch(db, file_id, &result.imports) {
        errors.push(format!("Import insert error for {}: {}", abs_path, e));
    }

    if let Err(e) = write::set_file_parse_error_count(db, file_id, result.syntax_error_count) {
        errors.push(format!("Parse-error-count update for {}: {}", abs_path, e));
    }

    // Insert calls: look up caller symbol IDs by name within this file
    if !result.calls.is_empty() {
        let mut name_to_id = std::collections::HashMap::new();
        match crate::db::query::get_file_symbols(db, file_id) {
            Ok(syms) => {
                for s in &syms {
                    name_to_id.insert(s.name.clone(), s.id);
                    name_to_id.insert(s.qualified_name.clone(), s.id);
                }
            }
            Err(e) => {
                // Without the map every call in this file would be dropped
                // on the floor — say so instead of silently degrading.
                errors.push(format!(
                    "Caller-symbol lookup error for {}: {}",
                    abs_path, e
                ));
            }
        }

        match db.conn().prepare(&format!(
            "INSERT INTO calls (caller_symbol_id, callee_name, file_id, line, confidence, resolution)
             VALUES (?1, ?2, ?3, ?4, 0.5, '{}')",
            crate::db::RESOLUTION_UNRESOLVED,
        )) {
            Ok(mut stmt) => {
                for call in &result.calls {
                    if let Some(&cid) = name_to_id.get(&call.caller_name) {
                        if let Err(e) =
                            stmt.execute(rusqlite::params![cid, call.callee_name, file_id, call.line])
                        {
                            errors.push(format!("Call insert error for {}: {}", abs_path, e));
                        }
                    }
                }
            }
            Err(e) => {
                errors.push(format!("Call statement prepare error for {}: {}", abs_path, e));
            }
        }
    }

    Ok(errors)
}

/// Phase 2: Parse all discovered files in parallel using rayon.
///
/// Reads each file, runs the appropriate language parser, and stores
/// the extracted symbols, imports, and calls in the database.
pub fn parse_all(db: &Database, discovery: &DiscoveryResult) -> anyhow::Result<()> {
    // Collect parse results in parallel
    let results: Vec<_> = discovery
        .files
        .par_iter()
        .filter_map(|file| {
            let source = match std::fs::read_to_string(&file.path) {
                Ok(s) => s,
                Err(e) => {
                    // Unreadable or non-UTF8 files must not vanish silently —
                    // a missing file quietly degrades every downstream answer.
                    tracing::warn!(path = %file.path.display(), error = %e, "Unreadable file; skipped");
                    return None;
                }
            };
            let parser = parse::get_parser(file.language);
            let file_path = file.path.to_string_lossy().to_string();
            match parser.parse_file(&source, &file_path) {
                Ok(result) => Some((file.path.clone(), count_lines(&source), result)),
                Err(e) => {
                    // I/O-level parser failure (tree-sitter is error-tolerant, so
                    // syntax problems come back Ok with a syntax_error_count).
                    // Skip the file but say so — a silent drop leaves the graph
                    // missing a file with no tell.
                    tracing::warn!(path = %file_path, error = %e, "Parser failed; file skipped");
                    None
                }
            }
        })
        .collect();

    // Insert results sequentially (SQLite is single-writer)
    let mut errors = Vec::<String>::new();

    for (path, line_count, mut result) in results {
        let abs_path = path.to_string_lossy().to_string();

        // Look up file_id by absolute_path
        let file_id: Option<i64> = db
            .conn()
            .query_row(
                "SELECT id FROM files WHERE absolute_path = ?1",
                rusqlite::params![abs_path],
                |row| row.get(0),
            )
            .ok();

        let file_id = match file_id {
            Some(id) => id,
            None => {
                errors.push(format!("No file record for: {}", abs_path));
                continue;
            }
        };

        errors.extend(ingest_parse_result(
            db,
            file_id,
            &path,
            line_count,
            &mut result,
        )?);
    }

    if !errors.is_empty() {
        tracing::warn!(count = errors.len(), "Parse phase encountered errors");
        for err in &errors {
            tracing::warn!(error = %err, "Parse error");
        }
    }

    Ok(())
}
