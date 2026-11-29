//! Calls the resolver left unlinked, as the tools present them.
//!
//! An unlinked call keeps the definitions it might reach. The tools never
//! count such a call as a caller; they show it, as written, for the agent
//! to judge.

use rusqlite::params;

use crate::db::Database;

/// A call with more possible targets than this says nothing useful.
pub(crate) const MAX_CANDIDATES: usize = 8;
const MAX_CALL_TEXT: usize = 100;

/// The call as written: `receiver.name(…)`. A long receiver keeps its end,
/// the part next to the call.
pub(crate) fn written(callee_name: &str, receiver: Option<&str>) -> String {
    let receiver = receiver.map(|r| r.split_whitespace().collect::<Vec<_>>().join(" "));
    let mut text = match receiver.as_deref().filter(|r| !r.is_empty()) {
        // Some parsers keep the receiver in the callee's name already.
        Some(receiver) if !callee_name.contains('.') => format!("{receiver}.{callee_name}"),
        _ => callee_name.to_string(),
    };
    let length = text.chars().count();
    if length > MAX_CALL_TEXT {
        let tail: String = text.chars().skip(length - MAX_CALL_TEXT).collect();
        text = format!("…{tail}");
    }
    format!("{text}(…)")
}

/// An unlinked call made by one function.
pub(crate) struct Unlinked {
    pub line: u32,
    /// The call as written.
    pub call: String,
    /// The definitions it might reach.
    pub candidates: Vec<i64>,
}

/// The unlinked calls `caller` makes that name few enough definitions.
pub(crate) fn made_by(db: &Database, caller: i64) -> anyhow::Result<Vec<Unlinked>> {
    let mut stmt = db.conn().prepare_cached(
        "SELECT line, callee_name, receiver, candidates FROM calls
         WHERE caller_symbol_id = ?1 AND callee_symbol_id IS NULL
           AND resolution IN ('ambiguous', 'unknown') AND candidates IS NOT NULL
         ORDER BY line, id",
    )?;
    let rows: Vec<(u32, String, Option<String>, String)> = stmt
        .query_map(params![caller], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(line, name, receiver, candidates)| {
            let candidates: Vec<i64> = serde_json::from_str(&candidates).ok()?;
            (!candidates.is_empty() && candidates.len() <= MAX_CANDIDATES).then(|| Unlinked {
                line,
                call: written(&name, receiver.as_deref()),
                candidates,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::written;

    #[test]
    fn a_call_is_shown_as_written() {
        assert_eq!(written("ignite", Some("thing")), "thing.ignite(…)");
        assert_eq!(written("thing.ignite", Some("thing")), "thing.ignite(…)");
        assert_eq!(written("ignite", None), "ignite(…)");
        assert_eq!(
            written("fallback", Some("MethodRouter::new()\n    .get(ok)")),
            "MethodRouter::new() .get(ok).fallback(…)"
        );
        let long = "x".repeat(300);
        let shown = written("go", Some(&long));
        assert!(
            shown.starts_with('…') && shown.ends_with(".go(…)"),
            "{shown}"
        );
        assert!(shown.chars().count() < 120, "{shown}");
    }
}
