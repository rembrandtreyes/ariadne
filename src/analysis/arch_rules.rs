use crate::config::{ArchRule, RuleSeverity};
use crate::db::Database;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct RuleViolation {
    pub rule_name: String,
    pub from_file: String,
    pub to_file: String,
    pub from_symbol: Option<String>,
    pub to_symbol: Option<String>,
    pub line: Option<u32>,
    pub severity: String,
}

#[derive(Debug, Serialize)]
pub struct RuleCheckResult {
    pub violations: Vec<RuleViolation>,
    pub rules_passed: usize,
    pub rules_failed: usize,
    pub has_errors: bool,
}

pub fn check_rules(db: &Database, rules: &[ArchRule]) -> anyhow::Result<RuleCheckResult> {
    let mut violations = Vec::new();
    let mut passed = 0;
    let conn = db.conn();

    for rule in rules {
        let rule_violations = check_single_rule(conn, rule)?;
        if rule_violations.is_empty() {
            passed += 1;
        } else {
            violations.extend(rule_violations);
        }
    }

    let failed = rules.len() - passed;
    let has_errors = violations.iter().any(|v| v.severity == "error");

    Ok(RuleCheckResult {
        violations,
        rules_passed: passed,
        rules_failed: failed,
        has_errors,
    })
}

/// Is this a rule against files importing each other in a ring?
fn is_no_circular(rule: &ArchRule) -> bool {
    matches!(
        rule.rule_type.as_deref(),
        Some("no-circular" | "no_circular")
    )
}

/// For each import in `edges` (as indexes into the imports), whether it
/// lies on a ring: its target can get back to its source.
fn on_a_ring(edges: &[(String, String)]) -> Vec<bool> {
    use std::collections::{HashMap, HashSet};
    let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
    for (from, to) in edges {
        next.entry(from.as_str()).or_default().push(to.as_str());
    }
    let reaches = |start: &str, goal: &str| -> bool {
        let mut seen: HashSet<&str> = HashSet::from([start]);
        let mut stack = vec![start];
        while let Some(file) = stack.pop() {
            if file == goal {
                return true;
            }
            for &following in next.get(file).map(Vec::as_slice).unwrap_or(&[]) {
                if seen.insert(following) {
                    stack.push(following);
                }
            }
        }
        false
    };
    edges
        .iter()
        .map(|(from, to)| from != to && reaches(to, from))
        .collect()
}

fn check_single_rule(
    conn: &rusqlite::Connection,
    rule: &ArchRule,
) -> anyhow::Result<Vec<RuleViolation>> {
    let violations = imports_between(conn, rule)?;
    if !is_no_circular(rule) {
        return Ok(violations);
    }
    // Only the imports that close a ring among the rule's files count.
    let edges: Vec<(String, String)> = violations
        .iter()
        .map(|v| (v.from_file.clone(), v.to_file.clone()))
        .collect();
    let ringed = on_a_ring(&edges);
    Ok(violations
        .into_iter()
        .zip(ringed)
        .filter(|(_, ringed)| *ringed)
        .map(|(violation, _)| violation)
        .collect())
}

/// Every import from a file matching the rule's `from` to one matching
/// its `to`.
fn imports_between(
    conn: &rusqlite::Connection,
    rule: &ArchRule,
) -> anyhow::Result<Vec<RuleViolation>> {
    let mut stmt = conn.prepare(
        "SELECT f1.path, f2.path, i.imported_name, i.line
         FROM imports i
         JOIN files f1 ON i.file_id = f1.id
         JOIN files f2 ON i.resolved_file_id = f2.id
         WHERE f1.path GLOB ?1 AND f2.path GLOB ?2",
    )?;

    let violations: Vec<RuleViolation> = stmt
        .query_map(rusqlite::params![rule.from, rule.to], |row| {
            Ok(RuleViolation {
                rule_name: rule.name.clone(),
                from_file: row.get(0)?,
                to_file: row.get(1)?,
                from_symbol: None,
                to_symbol: row.get::<_, Option<String>>(2)?,
                line: row.get(3)?,
                severity: match rule.severity {
                    RuleSeverity::Error => "error".to_string(),
                    RuleSeverity::Warning => "warning".to_string(),
                },
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(violations)
}
