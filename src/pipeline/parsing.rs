use crate::db::write;
use crate::db::Database;
use crate::parse;
use crate::parse::types::ParseResult;
use rayon::prelude::*;
use std::path::Path;

use super::discovery::DiscoveryResult;

/// Extensions of JavaScript and TypeScript sources.
const ECMA_EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Is this repository-relative path a JavaScript or TypeScript test file,
/// as vitest, jest and mocha find them: `*.test.*`, `*.spec.*`, or any
/// file under a `__tests__` directory?
pub fn is_ecma_test_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|f| f.to_str()).unwrap_or("");
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    if !ECMA_EXTENSIONS.contains(&extension) {
        return false;
    }
    let named_as_test = stem
        .split('.')
        .skip(1)
        .any(|part| part == "test" || part == "spec");
    let under_tests_dir = path.parent().is_some_and(|dir| {
        dir.components()
            .any(|c| c.as_os_str().to_str() == Some("__tests__"))
    });
    named_as_test || under_tests_dir
}

/// Mark test code by file convention.
///
/// `test` marks code that exists for tests (dead-code analysis seeds from
/// it). `test_fn` marks the functions a test runner invokes, which is what
/// "which tests should I run" has to list. Rust test functions are marked
/// by their attributes in the parser; here:
///
/// - Rust: every symbol of an integration test file (`tests/test_*.rs`)
///   is test code.
/// - Python: a test module is `test_*.py`, `*_test.py`, `tests.py`,
///   `conftest.py`, or anything under a `tests`/`test` directory. Its
///   functions are test code; those named `test…` are test functions.
/// - Go: `*_test.go` is test code; `Test…`, `Benchmark…`, `Fuzz…` and
///   `Example…` are test functions.
/// - JavaScript and TypeScript: a test file is `*.test.*`, `*.spec.*`, or
///   anything under `__tests__/`. Its functions are test code; the
///   functions passed to `it`, `test` and `describe` are test functions.
fn mark_test_file_symbols(path: &Path, result: &mut ParseResult) {
    use crate::parse::types::ParsedSymbol;
    let name = path.file_name().and_then(|f| f.to_str()).unwrap_or("");
    let in_test_dir = path.parent().is_some_and(|dir| {
        dir.components()
            .any(|c| matches!(c.as_os_str().to_str(), Some("tests" | "test")))
    });
    let runs_as_test: fn(&ParsedSymbol) -> bool = if name.ends_with(".rs") {
        if !(name.starts_with("test_") && in_test_dir) {
            return;
        }
        |_| false
    } else if name.ends_with(".py") {
        let test_module = name.starts_with("test_")
            || name.ends_with("_test.py")
            || name == "tests.py"
            || name == "conftest.py"
            || in_test_dir;
        if !test_module {
            return;
        }
        |symbol| symbol.name.starts_with("test")
    } else if name.ends_with("_test.go") {
        |symbol| {
            ["Test", "Benchmark", "Fuzz", "Example"]
                .iter()
                .any(|prefix| {
                    symbol
                        .name
                        .strip_prefix(prefix)
                        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_lowercase()))
                })
        }
    } else if is_ecma_test_file(path) {
        |symbol| {
            symbol
                .decorators
                .iter()
                .any(|d| d == crate::parse::ecma::TEST_CALLBACK)
        }
    } else {
        return;
    };
    for sym in &mut result.symbols {
        let callable = matches!(
            sym.kind,
            crate::parse::types::SymbolKind::Function | crate::parse::types::SymbolKind::Method
        );
        let invoked = callable && runs_as_test(sym);
        if !sym.decorators.iter().any(|d| d == "test") {
            sym.decorators.push("test".to_string());
        }
        if invoked && !sym.decorators.iter().any(|d| d == "test_fn") {
            sym.decorators.push("test_fn".to_string());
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

    // Conventions are about where a file sits in the repository, not where
    // the repository sits on disk.
    let relative: Option<String> = db
        .conn()
        .query_row(
            "SELECT path FROM files WHERE id = ?1",
            rusqlite::params![file_id],
            |row| row.get(0),
        )
        .ok();
    mark_test_file_symbols(relative.as_deref().map(Path::new).unwrap_or(path), result);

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

    if let Err(e) = write::set_file_parse_errors(
        db,
        file_id,
        result.syntax_error_count,
        result.syntax_error_line,
    ) {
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

/// Parse one file with the plugin that reads its extension; `None` when no
/// plugin does. A file that is not UTF-8 text is an error, like any other
/// the plugin reports.
pub fn parse_with_plugin(
    plugins: &crate::plugins::PluginParsers,
    path: &Path,
) -> anyhow::Result<Option<ParseResult>> {
    if plugins.language_for(path).is_none() {
        return Ok(None);
    }
    let source = std::fs::read_to_string(path)?;
    plugins.parse(path, &source).transpose()
}

/// Phase 2: Parse all discovered files in parallel using rayon.
///
/// Reads each file, runs the appropriate language parser, and stores
/// the extracted symbols, imports, and calls in the database.
pub fn parse_all(db: &Database, discovery: &DiscoveryResult, root: &Path) -> anyhow::Result<()> {
    // Collect parse results in parallel, on threads whose stack fits the
    // deepest tree the parsers accept.
    let pool = rayon::ThreadPoolBuilder::new()
        .stack_size(parse::WALK_STACK_BYTES)
        .thread_name(|i| format!("ariadne-parse-{i}"))
        .build()?;
    let mut results: Vec<_> = pool.install(|| {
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

    // Files a plugin reads. One at a time: each call starts the plugin anew.
    if !discovery.plugin_files.is_empty() {
        let plugins = crate::plugins::for_root(root);
        for file in &discovery.plugin_files {
            match parse_with_plugin(&plugins, &file.path) {
                Ok(Some(result)) => results.push((file.path.clone(), result)),
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(path = %file.path.display(), error = %format!("{e:#}"), "Plugin failed; file skipped");
                }
            }
        }
    }

    // Insert results sequentially (SQLite is single-writer)
    let mut errors = Vec::<String>::new();

    for (path, mut result) in results {
        let abs_path = super::absolute_key(&path);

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
