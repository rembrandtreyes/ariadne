//! Pipeline phase: call resolution.
//!
//! Reads: `calls` (call-site facts), `symbols`, `imports`, `file_facts`
//! Writes: `calls` (`callee_symbol_id`, `resolution`, `evidence`,
//! `candidate_count`, `candidates`, `confidence`)
//!
//! The work is done by [`crate::resolve`]; this module is the pipeline's
//! entry point for it.

use crate::db::Database;

/// Resolve every call site to the definition it runs, where the evidence
/// singles one out. See [`crate::resolve`] for the policy.
pub fn resolve_calls(db: &Database) -> anyhow::Result<()> {
    crate::resolve::resolve_calls(db)
}
