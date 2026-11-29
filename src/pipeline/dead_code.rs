use crate::config::RepoConfig;
use crate::db::Database;
use anyhow::Context;
use rusqlite::params;
use std::collections::{HashMap, HashSet};

/// Phase 7: Multi-pass reachability analysis to detect dead code.
///
/// Marks symbols as dead if they are:
/// 1. Not entry points (hardcoded names + user-configured entry_points)
/// 2. Not called by any other symbol
/// 3. Not exported
/// 4. Not tests
pub fn detect_dead_code(db: &Database, config: &RepoConfig) -> anyhow::Result<()> {
    let conn = db.conn();

    // Reset all dead flags
    conn.execute("UPDATE symbols SET is_dead = 0", [])
        .context("Failed to reset dead flags")?;

    // Mark entry points (main functions, handlers, etc.)
    conn.execute(
        "UPDATE symbols SET is_entry_point = 1 WHERE name IN ('main', 'Main', 'run', 'start', 'init')",
        [],
    )?;

    // Mark common web framework handler patterns as entry points.
    // These are registered via router macros (.route(), .get(), etc.) which
    // don't create call edges but ARE reachable at runtime.
    conn.execute(
        "UPDATE symbols SET is_entry_point = 1 WHERE name LIKE '%_handler'
         OR name LIKE 'handle_%' OR name LIKE '%Handler'",
        [],
    )?;

    // Mark JS/TS class constructors as entry points (called via `new`)
    conn.execute(
        "UPDATE symbols SET is_entry_point = 1 WHERE name = 'constructor'",
        [],
    )?;

    // Mark synthetic <module> symbols as entry points. These are inserted by
    // the JS/TS parsers to anchor module-level call edges (calls made at file
    // scope with caller_name = "<module>"). They must be reachable so the BFS
    // follows the call edges they own into actual callees.
    conn.execute(
        "UPDATE symbols SET is_entry_point = 1 WHERE name = '<module>'",
        [],
    )?;

    // Mark class methods as entry points — they're called via instance
    // references (obj.method()) which static analysis can't trace without
    // type inference. A method belongs to a class when its qualified name
    // starts with that class's name and a dot, compared without regard to
    // ASCII case. Done in memory: as a correlated `LIKE` subquery this was
    // quadratic and took most of the index time on a few thousand files.
    let class_names: HashSet<String> = conn
        .prepare("SELECT DISTINCT lower(name) FROM symbols WHERE kind = 'class'")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    if !class_names.is_empty() {
        let methods: Vec<(i64, String)> = conn
            .prepare(
                "SELECT id, qualified_name FROM symbols
                 WHERE kind = 'method' AND is_entry_point = 0",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut mark = conn.prepare("UPDATE symbols SET is_entry_point = 1 WHERE id = ?1")?;
        for (id, qualified_name) in methods {
            let lowered = qualified_name.to_ascii_lowercase();
            let in_class = lowered
                .match_indices('.')
                .any(|(dot, _)| class_names.contains(&lowered[..dot]));
            if in_class {
                mark.execute(params![id])?;
            }
        }
    }

    // Mark user-configured entry points from ariadne.toml
    if let Some(entry_points) = &config.entry_points {
        let mut stmt = conn
            .prepare("UPDATE symbols SET is_entry_point = 1 WHERE name = ?1 OR qualified_name = ?1")
            .context("Failed to prepare entry_points statement")?;
        for ep in entry_points {
            stmt.execute(params![ep])
                .with_context(|| format!("Failed to mark entry point '{ep}'"))?;
        }
    }

    // Collect all reachable symbol IDs via BFS from entry points and exported symbols
    let mut reachable = HashSet::new();

    // Seed: entry points, exported symbols, test symbols, and trait impl methods.
    // Trait implementations (e.g. Display::fmt, From::from, Default::default) are
    // satisfied through the trait's dispatch contract — they are always "reachable"
    // even when no direct call site appears in the codebase.
    let mut seed_stmt = conn.prepare(
        "SELECT id FROM symbols WHERE is_entry_point = 1 OR is_exported = 1 OR is_test = 1
         OR decorators LIKE '%trait_impl%'",
    )?;
    let seeds: Vec<i64> = seed_stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;

    // Linked call edges, loaded once.
    let mut callees_of: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut edge_stmt = conn.prepare(
            "SELECT DISTINCT caller_symbol_id, callee_symbol_id FROM calls
             WHERE callee_symbol_id IS NOT NULL",
        )?;
        let edges = edge_stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)))?;
        for edge in edges {
            let (caller, callee) = edge?;
            callees_of.entry(caller).or_default().push(callee);
        }
    }

    let mut queue: Vec<i64> = seeds;
    while let Some(sym_id) = queue.pop() {
        if !reachable.insert(sym_id) {
            continue;
        }
        if let Some(callees) = callees_of.get(&sym_id) {
            queue.extend(callees.iter().filter(|c| !reachable.contains(c)));
        }
    }

    // Mark unreachable functions and methods as dead
    let mut all_funcs_stmt = conn
        .prepare("SELECT id FROM symbols WHERE kind IN ('function', 'method') AND is_test = 0")?;
    let all_funcs: Vec<i64> = all_funcs_stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;

    let mut mark_dead = conn.prepare("UPDATE symbols SET is_dead = 1 WHERE id = ?1")?;
    for func_id in all_funcs {
        if !reachable.contains(&func_id) {
            mark_dead.execute(params![func_id])?;
        }
    }

    Ok(())
}
