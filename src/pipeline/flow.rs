//! Pipeline Phase 8: Execution Flow Tracing
//!
//! Reads: `symbols` (entry points), `calls` (resolved call graph)
//! Writes: `flows`, `flow_steps` (complete execution paths from entry points)
//!
//! Performs BFS traversal from each entry-point symbol through the resolved
//! call graph, recording ordered execution flow steps with depth tracking.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::db::Database;
use rusqlite::params;

/// Phase 8: Trace execution flows from entry points.
///
/// Follows the call graph from entry point symbols to build complete
/// execution flow paths through the codebase. The linked call graph is read
/// once and walked in memory: a walk per entry point that asked the
/// database for each function's callees grew with entry points times the
/// functions they reach, and a well-linked test suite made it the slowest
/// phase of indexing.
pub fn trace_flows(db: &Database) -> anyhow::Result<()> {
    let conn = db.conn();

    let entries: Vec<(i64, String)> = conn
        .prepare("SELECT id, name FROM symbols WHERE is_entry_point = 1 ORDER BY id")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    if entries.is_empty() {
        return Ok(());
    }

    // Each caller's distinct callees, in id order.
    let mut callees: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT caller_symbol_id, callee_symbol_id FROM calls
             WHERE caller_symbol_id IS NOT NULL AND callee_symbol_id IS NOT NULL
             ORDER BY caller_symbol_id, callee_symbol_id",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
        for row in rows {
            let (caller, callee) = row?;
            callees.entry(caller).or_default().push(callee);
        }
    }

    // One savepoint for every row written, inside a transaction or not.
    conn.execute_batch("SAVEPOINT trace_flows")?;
    let written = write_flows(db, &entries, &callees);
    match written {
        Ok(()) => conn.execute_batch("RELEASE trace_flows")?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO trace_flows; RELEASE trace_flows");
            return Err(e);
        }
    }
    Ok(())
}

fn write_flows(
    db: &Database,
    entries: &[(i64, String)],
    callees: &HashMap<i64, Vec<i64>>,
) -> anyhow::Result<()> {
    let conn = db.conn();
    let mut insert_flow =
        conn.prepare_cached("INSERT INTO flows (entry_symbol_id, name) VALUES (?1, ?2)")?;
    let mut insert_step = conn.prepare_cached(
        "INSERT INTO flow_steps (flow_id, symbol_id, step_order, depth) VALUES (?1, ?2, ?3, ?4)",
    )?;
    let no_callees: Vec<i64> = Vec::new();

    for (entry_id, entry_name) in entries {
        insert_flow.execute(params![entry_id, format!("flow:{}", entry_name)])?;
        let flow_id = conn.last_insert_rowid();

        // Breadth first from the entry point: each function once, at the
        // depth of its shortest call chain.
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        queue.push_back((*entry_id, 0i32));
        let mut step_order = 0i32;
        while let Some((sym_id, depth)) = queue.pop_front() {
            if !visited.insert(sym_id) {
                continue;
            }
            insert_step.execute(params![flow_id, sym_id, step_order, depth])?;
            step_order += 1;
            for &callee in callees.get(&sym_id).unwrap_or(&no_callees) {
                if !visited.contains(&callee) {
                    queue.push_back((callee, depth + 1));
                }
            }
        }
    }
    Ok(())
}
