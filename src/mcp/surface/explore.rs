//! `explore`: find a symbol or a file and read it in one call.

use rusqlite::params;
use serde_json::{json, Value};

use super::target::{self, Def, Target};
use super::{arg_str, arg_u32, Reply};
use crate::db::Database;
use crate::mcp::tools::AriadneService;

/// Lines of source returned with a definition.
const MAX_SOURCE_LINES: usize = 80;
const MAX_FILE_SYMBOLS: usize = 200;
const MAX_NEIGHBOURS: usize = 30;
const MAX_MATCHES: usize = 15;

/// The definition's own lines, read from the working tree.
fn source(db: &Database, def: &Def) -> Option<(String, bool)> {
    let path: String = db
        .conn()
        .query_row(
            "SELECT f.absolute_path FROM files f JOIN symbols s ON s.file_id = f.id WHERE s.id = ?1",
            params![def.id],
            |row| row.get(0),
        )
        .ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    let first = def.line.saturating_sub(1) as usize;
    let last = (def.end as usize).max(first + 1);
    let lines: Vec<&str> = text.lines().skip(first).take(last - first).collect();
    if lines.is_empty() {
        return None;
    }
    let cut = lines.len() > MAX_SOURCE_LINES;
    Some((lines[..lines.len().min(MAX_SOURCE_LINES)].join("\n"), cut))
}

/// Functions on the other end of this definition's linked calls.
fn neighbours(db: &Database, id: i64, callers: bool) -> anyhow::Result<(Vec<Value>, usize)> {
    let (near, far) = if callers {
        ("caller_symbol_id", "callee_symbol_id")
    } else {
        ("callee_symbol_id", "caller_symbol_id")
    };
    let mut stmt = db.conn().prepare_cached(&format!(
        "SELECT DISTINCT {near} FROM calls WHERE {far} = ?1 AND {near} IS NOT NULL AND {near} != ?1"
    ))?;
    let ids: Vec<i64> = stmt
        .query_map(params![id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut found = Vec::new();
    for other in &ids {
        if let Some(def) = target::by_id(db, *other)? {
            found.push(def);
        }
    }
    found.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
    let total = found.len();
    Ok((
        found.iter().take(MAX_NEIGHBOURS).map(Def::brief).collect(),
        total,
    ))
}

fn definition(db: &Database, def: &Def) -> anyhow::Result<Value> {
    let mut reply = json!({ "definition": def.full() });
    reply["definition"]["end_line"] = json!(def.end);
    if def.test {
        reply["definition"]["test"] = json!(true);
    }
    match source(db, def) {
        Some((text, cut)) => {
            reply["source"] = json!(text);
            if cut {
                reply["source_truncated"] = json!(format!(
                    "First {MAX_SOURCE_LINES} of {} lines. Read {} from line {} for the rest.",
                    def.end - def.line + 1,
                    def.file,
                    def.line as usize + MAX_SOURCE_LINES
                ));
            }
        }
        None => {
            reply["source_unavailable"] = json!("The file is not readable from the working tree.")
        }
    }
    let (callers, caller_count) = neighbours(db, def.id, true)?;
    let (callees, callee_count) = neighbours(db, def.id, false)?;
    reply["callers"] = json!(callers);
    reply["calls"] = json!(callees);
    reply["counts"] = json!({"callers": caller_count, "calls": callee_count});
    if caller_count > MAX_NEIGHBOURS || callee_count > MAX_NEIGHBOURS {
        reply["truncated"] = json!(format!(
            "At most {MAX_NEIGHBOURS} callers and calls listed. `impact` lists every caller."
        ));
    }
    Ok(reply)
}

/// A file named by its path or by the end of it.
fn file(db: &Database, query: &str) -> anyhow::Result<Option<Value>> {
    let query = query.trim_start_matches("./");
    let mut stmt = db.conn().prepare_cached(
        "SELECT id, path, language, parse_error_count FROM files
         WHERE path = ?1 OR path LIKE '%/' || ?1 ORDER BY path",
    )?;
    let found: Vec<(i64, String, String, u32)> = stmt
        .query_map(params![query], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    let (id, path, language, parse_errors) = match found.as_slice() {
        [] => return Ok(None),
        [one] => one.clone(),
        many => {
            return Ok(Some(json!({
                "ambiguous": query,
                "files": many.iter().take(20).map(|(_, p, _, _)| p).collect::<Vec<_>>(),
                "next": "Call again with the full path.",
            })))
        }
    };
    let mut symbols = db.conn().prepare_cached(
        "SELECT name, kind, line_start FROM symbols
         WHERE file_id = ?1 AND name NOT LIKE '<%' ORDER BY line_start, id",
    )?;
    let listed: Vec<Value> = symbols
        .query_map(params![id], |row| {
            Ok(json!({
                "name": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "line": row.get::<_, u32>(2)?,
            }))
        })?
        .collect::<Result<_, _>>()?;
    let total = listed.len();
    let mut reply = json!({
        "file": path,
        "language": language,
        "symbols": listed.into_iter().take(MAX_FILE_SYMBOLS).collect::<Vec<_>>(),
        "counts": {"symbols": total},
        "parse_error_count": parse_errors,
    });
    if parse_errors > 0 {
        reply["parse_error_note"] = json!(
            "The parser hit syntax errors in this file, so some of its symbols and calls \
             may be missing here and from other answers. Read the file itself."
        );
    }
    if total > MAX_FILE_SYMBOLS {
        reply["truncated"] = json!(format!(
            "{MAX_FILE_SYMBOLS} of {total} symbols listed, in file order."
        ));
    }
    Ok(Some(reply))
}

/// Functions and types whose name contains the query, shortest name first.
fn search(db: &Database, query: &str) -> anyhow::Result<Value> {
    let fragment = query.trim();
    let escaped = fragment
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let mut stmt = db.conn().prepare_cached(
        "SELECT s.id FROM symbols s
         WHERE s.name LIKE '%' || ?1 || '%' ESCAPE '\\' AND s.name NOT LIKE '<%'
           AND s.kind NOT IN ('variable', 'constant')
         ORDER BY (s.name LIKE ?1 || '%' ESCAPE '\\') DESC, length(s.name), s.name, s.id
         LIMIT ?2",
    )?;
    let ids: Vec<i64> = stmt
        .query_map(params![escaped, MAX_MATCHES as i64 + 1], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut matches = Vec::new();
    for id in ids.iter().take(MAX_MATCHES) {
        if let Some(def) = target::by_id(db, *id)? {
            matches.push(def.full());
        }
    }
    let mut reply = json!({
        "query": fragment,
        "matches": matches,
        "note": if ids.is_empty() {
            "No symbol name contains this. The index holds definitions, not arbitrary text: use text search for strings and comments."
        } else {
            "Names containing the query, shortest first. Call again with one name (and `file`) to read it."
        },
    });
    if ids.len() > MAX_MATCHES {
        reply["truncated"] = json!(format!(
            "First {MAX_MATCHES} matches. Narrow the query for the rest."
        ));
    }
    Ok(reply)
}

pub(crate) fn run(service: &AriadneService, args: &serde_json::Map<String, Value>) -> Reply {
    let Some(query) = arg_str(args, "query") else {
        return Reply::Error(
            "`query` is required: a symbol name, a file path, or a name fragment.".into(),
        );
    };
    let hint = arg_str(args, "file");
    let line = arg_u32(args, "line");
    let result = service.with_db(|db| -> anyhow::Result<Value> {
        if hint.is_none()
            && (query.contains('/')
                || query
                    .rsplit('.')
                    .next()
                    .is_some_and(|ext| ext.len() <= 4 && query.contains('.')))
        {
            if let Some(reply) = file(db, query)? {
                return Ok(reply);
            }
        }
        match target::resolve(db, query, hint, line)? {
            Target::One(def) => definition(db, &def),
            Target::Many(found) => target::candidates(db, query, &found),
            Target::None => search(db, query),
        }
    });
    match result {
        Ok(Ok(value)) => Reply::Json(value),
        Ok(Err(e)) | Err(e) => Reply::Error(e.to_string()),
    }
}
