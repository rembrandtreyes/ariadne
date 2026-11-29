//! Turning what an agent names into one definition in the index.

use rusqlite::params;
use serde_json::{json, Value};

use crate::db::Database;

/// A definition, with what an answer needs to point at it.
#[derive(Debug, Clone)]
pub(crate) struct Def {
    pub id: i64,
    pub name: String,
    pub qualified: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub end: u32,
    /// A function the test runner invokes.
    pub test: bool,
}

impl Def {
    pub fn is_callable(&self) -> bool {
        matches!(self.kind.as_str(), "function" | "method")
    }

    /// The short form used in lists.
    pub fn brief(&self) -> Value {
        json!({"file": self.file, "name": self.name, "line": self.line})
    }

    /// The form used for the subject of an answer and for candidates.
    pub fn full(&self) -> Value {
        json!({
            "file": self.file,
            "name": self.name,
            "qualified_name": self.qualified,
            "kind": self.kind,
            "line": self.line,
        })
    }
}

/// What a name resolved to.
pub(crate) enum Target {
    One(Def),
    /// Several definitions fit; the caller lists them instead of guessing.
    Many(Vec<Def>),
    None,
}

const SELECT: &str = "SELECT s.id, s.name, s.qualified_name, s.kind, f.path, s.line_start, \
     s.line_end, COALESCE(s.decorators, '') \
     FROM symbols s JOIN files f ON f.id = s.file_id";

fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Def> {
    let decorators: String = row.get(7)?;
    Ok(Def {
        id: row.get(0)?,
        name: row.get(1)?,
        qualified: row.get(2)?,
        kind: row.get(3)?,
        file: row.get(4)?,
        line: row.get(5)?,
        end: row.get(6)?,
        test: decorators.contains("\"test_fn\""),
    })
}

/// The definition with this id.
pub(crate) fn by_id(db: &Database, id: i64) -> anyhow::Result<Option<Def>> {
    let mut stmt = db
        .conn()
        .prepare_cached(&format!("{SELECT} WHERE s.id = ?1"))?;
    let mut rows = stmt.query_map(params![id], read)?;
    Ok(rows.next().transpose()?)
}

/// `Type::name`, `Class.name` and `module:name` all end in the bare name.
fn last_segment(symbol: &str) -> &str {
    symbol.rsplit([':', '.', '#', '/']).next().unwrap_or(symbol)
}

fn normalised(qualified: &str) -> String {
    qualified.replace("::", ".").replace([':', '#', '/'], ".")
}

fn same_file(indexed: &str, hint: &str) -> bool {
    let hint = hint.trim_start_matches("./");
    indexed == hint
        || indexed.ends_with(&format!("/{hint}"))
        || hint.ends_with(&format!("/{indexed}"))
}

/// Resolve a symbol name, narrowed by an optional file and line.
///
/// A qualifier (`Router::route`) keeps the definitions whose qualified name
/// ends with it. When functions and other kinds share the name, functions
/// win: these tools are asked about calls. Hints that would leave nothing
/// are ignored, so a wrong hint yields candidates and not "not found".
pub(crate) fn resolve(
    db: &Database,
    symbol: &str,
    file: Option<&str>,
    line: Option<u32>,
) -> anyhow::Result<Target> {
    let symbol = symbol.trim().trim_end_matches("()");
    let name = last_segment(symbol);
    if name.is_empty() {
        return Ok(Target::None);
    }
    let mut stmt = db.conn().prepare_cached(&format!(
        "{SELECT} WHERE s.name = ?1 AND s.name NOT LIKE '<%' ORDER BY f.path, s.line_start, s.id"
    ))?;
    let mut found: Vec<Def> = stmt
        .query_map(params![name], read)?
        .collect::<Result<_, _>>()?;
    if found.is_empty() {
        return Ok(Target::None);
    }

    let narrow = |found: &mut Vec<Def>, keep: &dyn Fn(&Def) -> bool| {
        if found.iter().any(keep) {
            found.retain(|d| keep(d));
        }
    };
    if name != symbol {
        let wanted = normalised(symbol);
        narrow(&mut found, &|d| {
            let have = normalised(&d.qualified);
            have == wanted || have.ends_with(&format!(".{wanted}"))
        });
    }
    if let Some(file) = file.filter(|f| !f.is_empty()) {
        narrow(&mut found, &|d| same_file(&d.file, file));
    }
    if let Some(line) = line {
        narrow(&mut found, &|d| d.line <= line && line <= d.end);
    }
    narrow(&mut found, &|d| d.is_callable());

    Ok(if found.len() == 1 {
        Target::One(found.remove(0))
    } else {
        Target::Many(found)
    })
}

/// How many functions and methods carry this name.
pub(crate) fn definitions_named(db: &Database, name: &str) -> anyhow::Result<u32> {
    Ok(db.conn().query_row(
        "SELECT COUNT(*) FROM symbols WHERE name = ?1 AND kind IN ('function', 'method')",
        params![name],
        |row| row.get(0),
    )?)
}

/// The reply for a name that fits several definitions.
pub(crate) fn candidates(db: &Database, symbol: &str, found: &[Def]) -> anyhow::Result<Value> {
    const LISTED: usize = 20;
    let mut callers = db.conn().prepare_cached(
        "SELECT COUNT(DISTINCT caller_symbol_id) FROM calls WHERE callee_symbol_id = ?1",
    )?;
    let mut listed = Vec::new();
    for def in found.iter().take(LISTED) {
        let count: u32 = callers.query_row(params![def.id], |row| row.get(0))?;
        let mut entry = def.full();
        entry["callers"] = json!(count);
        listed.push(entry);
    }
    let mut reply = json!({
        "ambiguous": symbol,
        "candidates": listed,
        "next": "Call again with `file` (and `line` if one file defines it twice) of the definition you mean.",
    });
    if found.len() > LISTED {
        reply["candidates_omitted"] = json!(found.len() - LISTED);
    }
    Ok(reply)
}
