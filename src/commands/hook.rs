//! `ariadne hook <event>`: what a coding agent's hooks run.
//!
//! A hook is run by the agent, not by a person: it must be quick, must not
//! fail the agent's session, and what it prints goes into the agent's
//! context. So every event exits 0, and says nothing when it has nothing
//! worth the tokens.

use std::path::Path;

/// The events this command answers to.
pub const EVENTS: &[&str] = &["session-start", "pre-edit"];

/// The most a pre-edit hook adds to the agent's context, in characters:
/// a few hundred tokens, whatever the edit touches.
pub const PRE_EDIT_BUDGET: usize = 1500;
/// Callers named per touched function before the rest are counted.
const CALLERS_LISTED: usize = 8;

/// One line on what the session has, for its opening context.
fn session_start(root: &Path) -> String {
    let tools = "Ariadne: this repository's call graph is served by the `ariadne` MCP tools \
                 (`impact`, `trace`, `explore`, `audit`). Ask them before Grep for who calls \
                 what, what a change breaks, and which tests reach a function.";
    let db_path = root.join(super::DB_FILENAME);
    if !db_path.exists() {
        return format!("{tools} The index is built on the first question.");
    }
    let counted = crate::db::Database::open(&db_path).ok().and_then(|db| {
        let symbols = crate::db::query::count_symbols(&db).ok()?;
        let files: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
            .ok()?;
        Some((symbols, files))
    });
    match counted {
        Some((symbols, files)) => format!(
            "{tools} Indexed: {symbols} symbols in {files} {}.",
            if files == 1 { "file" } else { "files" }
        ),
        None => tools.to_string(),
    }
}

/// A function of the edited file, as the index holds it.
struct Edited {
    id: i64,
    name: String,
    start: u32,
    end: u32,
}

/// The 1-based line ranges, inclusive, that hold `needle` in `text`.
fn lines_holding(text: &str, needle: &str, every: bool) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    if needle.is_empty() {
        return found;
    }
    let mut from = 0;
    while let Some(at) = text[from..].find(needle) {
        let begin = from + at;
        let first = text[..begin].matches('\n').count() as u32 + 1;
        let last = first + needle.trim_end_matches('\n').matches('\n').count() as u32;
        found.push((first, last));
        if !every {
            break;
        }
        from = begin + needle.len();
    }
    found
}

/// What to tell an agent before the edit described by `input`, the JSON a
/// PreToolUse hook receives: the callers of the functions the edit
/// touches. `None` when there is nothing worth the tokens, or nothing is
/// known: no index, a file outside it, input that is not an edit.
pub fn pre_edit(root: &Path, input: &str) -> Option<String> {
    let input: serde_json::Value = serde_json::from_str(input).ok()?;
    let tool = input.get("tool_input")?;
    let file = Path::new(tool.get("file_path")?.as_str()?);
    let db_path = root.join(super::DB_FILENAME);
    if !db_path.exists() {
        return None;
    }
    let db = crate::db::Database::open(&db_path).ok()?;
    let conn = db.conn();

    // The file as the index knows it.
    let canonical = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let relative = crate::pipeline::relative_path(&root, &canonical);
    let (file_id, path): (i64, String) = conn
        .query_row(
            "SELECT id, path FROM files WHERE absolute_path = ?1 OR path = ?2 LIMIT 1",
            rusqlite::params![crate::pipeline::absolute_key(&canonical), relative],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()?;

    // The lines the edit replaces. A whole-file write replaces them all.
    let text = std::fs::read_to_string(&canonical).unwrap_or_default();
    let mut lines: Vec<(u32, u32)> = Vec::new();
    let mut replaced = |edit: &serde_json::Value| {
        if let Some(old) = edit.get("old_string").and_then(|v| v.as_str()) {
            let every = edit.get("replace_all").and_then(|v| v.as_bool()) == Some(true);
            lines.extend(lines_holding(&text, old, every));
        }
    };
    replaced(tool);
    if let Some(edits) = tool.get("edits").and_then(|v| v.as_array()) {
        edits.iter().for_each(&mut replaced);
    }
    if tool.get("content").is_some() {
        lines.push((1, u32::MAX));
    }
    if lines.is_empty() {
        return None;
    }

    let mut stmt = conn
        .prepare_cached(
            "SELECT id, name, line_start, line_end FROM symbols
             WHERE file_id = ?1 AND kind IN ('function', 'method') AND name NOT LIKE '<%'
             ORDER BY line_start, id",
        )
        .ok()?;
    let touched: Vec<Edited> = stmt
        .query_map(rusqlite::params![file_id], |row| {
            Ok(Edited {
                id: row.get(0)?,
                name: row.get(1)?,
                start: row.get(2)?,
                end: row.get(3)?,
            })
        })
        .ok()?
        .filter_map(Result::ok)
        .filter(|f| {
            lines
                .iter()
                .any(|&(from, to)| from <= f.end && f.start <= to)
        })
        .collect();

    // Callers of each, the ones in other files first.
    let mut callers = conn
        .prepare_cached(
            "SELECT c.caller_symbol_id, s.name, f.path, MIN(c.line), COALESCE(s.decorators, '')
             FROM calls c
             JOIN symbols s ON s.id = c.caller_symbol_id
             JOIN files f ON f.id = s.file_id
             WHERE c.callee_symbol_id = ?1 AND c.caller_symbol_id != ?1
             GROUP BY c.caller_symbol_id
             ORDER BY f.id = ?2, f.path, MIN(c.line)",
        )
        .ok()?;
    let mut out = String::new();
    let fits =
        |out: &str, more: &str| out.chars().count() + more.chars().count() <= PRE_EDIT_BUDGET;
    // Room kept for the closing sentence.
    let closing = "If a name, the parameters or the result change, these callers have to follow.";
    let reserve = closing.chars().count() + 80;
    for function in &touched {
        let found: Vec<(String, String, u32, bool)> = callers
            .query_map(rusqlite::params![function.id, file_id], |row| {
                let decorators: String = row.get(4)?;
                Ok((
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, u32>(3)?,
                    decorators.contains("\"test_fn\""),
                ))
            })
            .ok()?
            .filter_map(Result::ok)
            .collect();
        if found.is_empty() {
            continue;
        }
        let head = format!(
            "{}`{}` ({}:{}) is called by {}:\n",
            if out.is_empty() {
                "Ariadne: this edit touches "
            } else {
                ""
            },
            function.name,
            path,
            function.start,
            if found.len() == 1 {
                "1 function".to_string()
            } else {
                format!("{} functions", found.len())
            },
        );
        if out.chars().count() + head.chars().count() + reserve > PRE_EDIT_BUDGET {
            out.push_str(
                "Other functions this edit touches have callers too: `impact` lists them.\n",
            );
            break;
        }
        out.push_str(&head);
        let mut listed = 0;
        for (name, file, line, test) in &found {
            let entry = format!(
                "- {name} ({file}:{line}){}\n",
                if *test { ", a test" } else { "" }
            );
            if listed >= CALLERS_LISTED
                || out.chars().count() + entry.chars().count() + reserve > PRE_EDIT_BUDGET
            {
                break;
            }
            out.push_str(&entry);
            listed += 1;
        }
        if listed < found.len() {
            out.push_str(&format!(
                "- and {} more: `impact` lists them all\n",
                found.len() - listed
            ));
        }
    }
    if out.is_empty() {
        return None;
    }
    if fits(&out, closing) {
        out.push_str(closing);
    }
    Some(out)
}

/// What the hook prints: the context, in the envelope a PreToolUse hook
/// answers with. It informs; whether the edit may happen is not its call.
pub fn pre_edit_output(root: &Path, input: &str) -> Option<String> {
    let context = pre_edit(root, input)?;
    Some(
        serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": context,
            }
        })
        .to_string(),
    )
}

pub fn cmd_hook(event: &str) -> anyhow::Result<()> {
    let root = crate::mcp::serve_root(None)?;
    // An event this version does not know says nothing and fails nothing.
    match event {
        "session-start" => println!("{}", session_start(&root)),
        "pre-edit" => {
            use std::io::Read;
            // What the agent sends is small; refuse to read without end.
            let mut input = String::new();
            let _ = std::io::stdin()
                .take(4 * 1024 * 1024)
                .read_to_string(&mut input);
            if let Some(output) = pre_edit_output(&root, &input) {
                println!("{output}");
            }
        }
        _ => {}
    }
    Ok(())
}
