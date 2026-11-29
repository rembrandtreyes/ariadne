use crate::db::write;
use crate::db::Database;
use crate::parse;
use crate::parse::types::ParseResult;
use rayon::prelude::*;
use std::path::Path;

use super::discovery::DiscoveryResult;

/// Detect integration test files (tests/test_*.rs) and mark all their
/// functions as test symbols so dead code analysis seeds them.
fn mark_test_file_symbols(path: &Path, result: &mut ParseResult) {
    let is_test_file = path
        .file_name()
        .and_then(|f| f.to_str())
        .is_some_and(|name| name.starts_with("test_") && name.ends_with(".rs"))
        && path.to_string_lossy().contains("/tests/");
    if is_test_file {
        for sym in &mut result.symbols {
            if !sym.decorators.contains(&"test".to_string()) {
                sym.decorators.push("test".to_string());
            }
        }
    }
}

/// Ingest one parsed file: symbols, imports, parse-error count, and calls.
///
/// Shared by the full pipeline and watch-mode incremental reindex so the two
/// ingestion paths cannot drift — test-file marking, caller mapping, and
/// error reporting happen exactly once, here. Returns soft per-item errors;
/// the caller decides whether to log or aggregate them.
pub fn ingest_parse_result(
    db: &Database,
    file_id: i64,
    path: &Path,
    result: &mut ParseResult,
) -> anyhow::Result<Vec<String>> {
    let abs_path = path.to_string_lossy();
    let mut errors = Vec::new();

    mark_test_file_symbols(path, result);

    let symbol_ids = match write::insert_symbols_batch(db, file_id, &result.symbols) {
        Ok(ids) => ids,
        Err(e) => {
            errors.push(format!("Symbol insert error for {}: {}", abs_path, e));
            Vec::new()
        }
    };

    if let Err(e) = write::insert_imports_batch(db, file_id, &result.imports) {
        errors.push(format!("Import insert error for {}: {}", abs_path, e));
    }

    if let Err(e) = write::set_file_parse_error_count(db, file_id, result.syntax_error_count) {
        errors.push(format!("Parse-error-count update for {}: {}", abs_path, e));
    }

    if let Err(e) = write::insert_file_facts(db, file_id, result) {
        errors.push(format!("File-facts insert error for {}: {}", abs_path, e));
    }

    if !result.calls.is_empty() {
        errors.extend(insert_calls(db, file_id, &abs_path, result, &symbol_ids));
    }

    Ok(errors)
}

/// The symbol a call belongs to.
///
/// Parsers that track scopes say so directly (`caller_index`). The others
/// give a name; several definitions in one file can share it (`new`), so
/// pick the innermost one whose lines contain the call. A call outside every
/// definition belongs to the file's module symbol.
fn caller_for(
    call: &crate::parse::types::ParsedCall,
    symbols: &[crate::parse::types::ParsedSymbol],
    symbol_ids: &[i64],
) -> Option<i64> {
    if let Some(index) = call.caller_index {
        return symbol_ids.get(index).copied();
    }
    let mut best: Option<(u32, usize)> = None;
    for (index, sym) in symbols.iter().enumerate() {
        let matches = sym.name == call.caller_name || sym.qualified_name == call.caller_name;
        if matches && sym.line_start <= call.line && call.line <= sym.line_end {
            let span = sym.line_end - sym.line_start;
            if best.is_none_or(|(s, _)| span < s) {
                best = Some((span, index));
            }
        }
    }
    if best.is_none() {
        // Fall back to any definition with that name, last one first, which
        // is what earlier indexes did.
        best = symbols
            .iter()
            .enumerate()
            .rev()
            .find(|(_, sym)| sym.name == call.caller_name || sym.qualified_name == call.caller_name)
            .map(|(index, _)| (0, index));
    }
    best.and_then(|(_, index)| symbol_ids.get(index).copied())
}

fn insert_calls(
    db: &Database,
    file_id: i64,
    abs_path: &str,
    result: &ParseResult,
    symbol_ids: &[i64],
) -> Vec<String> {
    let mut errors = Vec::new();
    let mut stmt = match db.conn().prepare(&format!(
        "INSERT INTO calls (caller_symbol_id, callee_name, file_id, line, confidence, resolution,
                            col, form, qualifier, receiver, receiver_type, module, arg_count)
         VALUES (?1, ?2, ?3, ?4, 0.0, '{}', ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        crate::db::RESOLUTION_UNRESOLVED,
    )) {
        Ok(stmt) => stmt,
        Err(e) => {
            errors.push(format!(
                "Call statement prepare error for {}: {}",
                abs_path, e
            ));
            return errors;
        }
    };

    let mut module_symbol: Option<i64> = None;
    for call in &result.calls {
        let caller = match caller_for(call, &result.symbols, symbol_ids) {
            Some(id) => id,
            None => match module_symbol {
                Some(id) => id,
                None => {
                    let last_line = result
                        .symbols
                        .iter()
                        .map(|s| s.line_end)
                        .chain(result.calls.iter().map(|c| c.line))
                        .max()
                        .unwrap_or(1);
                    match write::insert_symbol(
                        db,
                        file_id,
                        write::MODULE_SYMBOL,
                        write::MODULE_SYMBOL,
                        "module",
                        1,
                        last_line,
                        false,
                        false,
                        "",
                        "[]",
                        None,
                    ) {
                        Ok(id) => {
                            module_symbol = Some(id);
                            id
                        }
                        Err(e) => {
                            errors.push(format!(
                                "Module symbol insert error for {}: {}",
                                abs_path, e
                            ));
                            continue;
                        }
                    }
                }
            },
        };
        let receiver_type = call
            .receiver_type
            .as_ref()
            .and_then(|t| serde_json::to_string(t).ok());
        let module = (!call.module.is_empty()).then(|| call.module.join("::"));
        if let Err(e) = stmt.execute(rusqlite::params![
            caller,
            call.callee_name,
            file_id,
            call.line,
            call.col,
            call.form.as_str(),
            call.qualifier,
            call.receiver,
            receiver_type,
            module,
            call.arg_count,
        ]) {
            errors.push(format!("Call insert error for {}: {}", abs_path, e));
        }
    }
    errors
}

/// Phase 2: Parse all discovered files in parallel using rayon.
///
/// Reads each file, runs the appropriate language parser, and stores
/// the extracted symbols, imports, and calls in the database.
pub fn parse_all(db: &Database, discovery: &DiscoveryResult) -> anyhow::Result<()> {
    // Collect parse results in parallel, on threads whose stack fits the
    // deepest tree the parsers accept.
    let pool = rayon::ThreadPoolBuilder::new()
        .stack_size(parse::WALK_STACK_BYTES)
        .thread_name(|i| format!("ariadne-parse-{i}"))
        .build()?;
    let results: Vec<_> = pool.install(|| {
        discovery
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
                Ok(result) => Some((file.path.clone(), result)),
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
        .collect()
    });

    // Insert results sequentially (SQLite is single-writer)
    let mut errors = Vec::<String>::new();

    for (path, mut result) in results {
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

        errors.extend(ingest_parse_result(db, file_id, &path, &mut result)?);
    }

    if !errors.is_empty() {
        tracing::warn!(count = errors.len(), "Parse phase encountered errors");
        for err in &errors {
            tracing::warn!(error = %err, "Parse error");
        }
    }

    Ok(())
}
