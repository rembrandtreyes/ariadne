//! `ariadne hook <event>`: what a coding agent's hooks run.
//!
//! A hook is run by the agent, not by a person: it must be quick, must not
//! fail the agent's session, and what it prints goes into the agent's
//! context. So every event exits 0, and says nothing when it has nothing
//! worth the tokens.

use std::path::Path;

/// The events this command answers to.
pub const EVENTS: &[&str] = &["session-start"];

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

pub fn cmd_hook(event: &str) -> anyhow::Result<()> {
    let root = crate::mcp::serve_root(None)?;
    // An event this version does not know says nothing and fails nothing.
    if event == "session-start" {
        println!("{}", session_start(&root));
    }
    Ok(())
}
