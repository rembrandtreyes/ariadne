use super::CallGraph;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

/// Result of analyzing the blast radius of changing a symbol.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BlastRadiusResult {
    /// Total number of symbols affected (direct + transitive).
    pub total_affected: usize,
    /// Direct dependents of the target symbol.
    pub direct_dependents: Vec<AffectedSymbol>,
    /// Transitive dependents (indirect callers).
    pub transitive_dependents: Vec<AffectedSymbol>,
    /// Affected files (unique file paths).
    pub affected_files: Vec<String>,
    /// Affected services (for cross-service analysis).
    pub affected_services: Vec<String>,
    /// Call sites that could reach the target but were not linked: the
    /// resolver left them `ambiguous` or `unknown` and listed the target
    /// among the candidates. They are not counted in `total_affected`.
    #[serde(default)]
    pub possible_dependents: Vec<PossibleDependent>,
}

/// A symbol affected by a change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffectedSymbol {
    pub id: i64,
    pub name: String,
    pub file_path: String,
    pub kind: String,
    pub depth: u32,
    /// `will` when the symbol calls the target directly through an
    /// evidence-backed link; `may` for indirect callers and for links made
    /// on a unique name alone.
    #[serde(default)]
    pub certainty: String,
    /// How the call into the target (or into the next symbol on the path)
    /// was resolved, and the line it is written on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// A call site that may reach the target; the resolver could not tell.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PossibleDependent {
    /// The symbol the call is written in.
    pub id: i64,
    pub name: String,
    pub file_path: String,
    pub line: u32,
    /// `ambiguous` or `unknown`.
    pub resolution: String,
    pub evidence: String,
}

/// Every transitive caller of `start_idx` within `max_depth` calls, with its
/// shortest-path distance from `start_idx`.
///
/// Breadth-first over reverse call edges, so a symbol is reported at the
/// fewest calls it takes to reach the start, and a caller at exactly
/// `max_depth` is reported but not expanded. The result is in visiting order:
/// depth ascending, and within a depth in `callers_of` order, which follows
/// the graph's edge order. The start itself is never included, even when it
/// calls itself.
pub fn callers_within(graph: &CallGraph, start_idx: usize, max_depth: u32) -> Vec<(usize, u32)> {
    let mut visited: HashSet<usize> = HashSet::from([start_idx]);
    let mut queue: VecDeque<(usize, u32)> = VecDeque::from([(start_idx, 0)]);
    let mut found = Vec::new();

    while let Some((node_idx, depth)) = queue.pop_front() {
        // Callers of a node at the limit would land past it.
        if depth >= max_depth {
            continue;
        }
        for caller_idx in graph.callers_of(node_idx) {
            if visited.insert(caller_idx) {
                found.push((caller_idx, depth + 1));
                queue.push_back((caller_idx, depth + 1));
            }
        }
    }

    found
}

/// Analyze the blast radius of changing a given symbol in the call graph.
///
/// Traverses the reverse call graph to find all symbols that directly
/// or transitively depend on the target symbol. Each dependent carries its
/// shortest-path depth, and no dependent is deeper than `max_depth`
/// (default 10). Dependents are listed by depth, then in call-graph edge
/// order.
pub fn analyze_blast_radius(
    graph: &CallGraph,
    target_id: u64,
    max_depth: Option<u32>,
    _cross_service: bool,
) -> BlastRadiusResult {
    let effective_max_depth = max_depth.unwrap_or(10);

    // Find the target node index
    let target_idx = match graph.find_node(target_id) {
        Some(idx) => idx,
        None => return BlastRadiusResult::default(),
    };

    let mut direct = Vec::new();
    let mut transitive = Vec::new();
    let mut file_set: HashSet<String> = HashSet::new();

    for (caller_idx, depth) in callers_within(graph, target_idx, effective_max_depth) {
        let Some(caller_node) = graph.get_symbol(caller_idx) else {
            continue;
        };
        let affected = AffectedSymbol {
            id: caller_node.id,
            name: caller_node.name.clone(),
            file_path: caller_node.file_path.clone(),
            kind: caller_node.kind.clone(),
            depth,
            certainty: if depth == 1 { "will" } else { "may" }.to_string(),
            resolution: None,
            evidence: None,
            line: None,
        };
        file_set.insert(caller_node.file_path.clone());

        if depth == 1 {
            direct.push(affected);
        } else {
            transitive.push(affected);
        }
    }

    let total_affected = direct.len() + transitive.len();
    // Sorted: set iteration order must never reach serialized output.
    let mut affected_files: Vec<String> = file_set.into_iter().collect();
    affected_files.sort_unstable();

    BlastRadiusResult {
        total_affected,
        direct_dependents: direct,
        transitive_dependents: transitive,
        affected_files,
        affected_services: Vec::new(),
        possible_dependents: Vec::new(),
    }
}

/// Add what the index knows about why each dependent is one.
///
/// Direct dependents get the resolution and evidence of their call into the
/// target; one linked on a unique name alone drops to `may`. Call sites the
/// resolver left unlinked with the target among their candidates are listed
/// as possible dependents.
pub fn annotate_with_evidence(
    db: &crate::db::Database,
    target_id: i64,
    result: &mut BlastRadiusResult,
) -> anyhow::Result<()> {
    let conn = db.conn();
    let mut edge = conn.prepare(
        "SELECT resolution, evidence, line FROM calls
         WHERE caller_symbol_id = ?1 AND callee_symbol_id = ?2
         ORDER BY confidence DESC, line ASC, id ASC LIMIT 1",
    )?;
    for dependent in &mut result.direct_dependents {
        let found: Option<(String, Option<String>, u32)> = edge
            .query_row(rusqlite::params![dependent.id, target_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .ok();
        if let Some((resolution, evidence, line)) = found {
            if resolution == "name_unique" {
                dependent.certainty = "may".to_string();
            }
            dependent.resolution = Some(resolution);
            dependent.evidence = evidence;
            dependent.line = Some(line);
        }
    }

    let mut possible = conn.prepare(
        "SELECT s.id, s.name, f.path, c.line, c.resolution, COALESCE(c.evidence, '')
         FROM calls c
         JOIN symbols s ON s.id = c.caller_symbol_id
         JOIN files f ON f.id = c.file_id
         WHERE c.callee_symbol_id IS NULL
           AND c.candidates IS NOT NULL
           AND c.resolution IN ('ambiguous', 'unknown')
           AND EXISTS (SELECT 1 FROM json_each(c.candidates) WHERE value = ?1)
         ORDER BY f.path, c.line, c.id",
    )?;
    result.possible_dependents = possible
        .query_map(rusqlite::params![target_id], |row| {
            Ok(PossibleDependent {
                id: row.get(0)?,
                name: row.get(1)?,
                file_path: row.get(2)?,
                line: row.get(3)?,
                resolution: row.get(4)?,
                evidence: row.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(())
}

/// Enhanced blast radius that includes cross-service impact via service topology.
///
/// After computing the local call-graph blast radius, queries the database
/// for service edges to determine which other services might be affected.
pub fn analyze_blast_radius_cross_service(
    graph: &CallGraph,
    db: &crate::db::Database,
    target_id: u64,
    max_depth: Option<u32>,
) -> BlastRadiusResult {
    let mut result = analyze_blast_radius(graph, target_id, max_depth, true);

    // Find the service of the target symbol
    let conn = db.conn();
    let target_service: Option<(i64, String)> = conn
        .query_row(
            "SELECT s2.id, s2.name FROM symbols s
             JOIN files f ON s.file_id = f.id
             JOIN services s2 ON f.service_id = s2.id
             WHERE s.id = ?1",
            rusqlite::params![target_id as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();

    let Some((service_id, service_name)) = target_service else {
        return result;
    };

    // Find all services that depend on this service (reverse service edges)
    let mut affected_services: Vec<String> = Vec::new();
    let mut visited_services: HashSet<i64> = HashSet::new();
    visited_services.insert(service_id);

    let mut service_frontier = vec![service_id];
    while let Some(svc_id) = service_frontier.pop() {
        if let Ok(mut stmt) = conn.prepare(
            "SELECT se.from_service_id, s.name
             FROM service_edges se
             JOIN services s ON se.from_service_id = s.id
             WHERE se.to_service_id = ?1",
        ) {
            if let Ok(deps) = stmt
                .query_map(rusqlite::params![svc_id], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            {
                for (dep_id, dep_name) in deps {
                    if visited_services.insert(dep_id) {
                        affected_services.push(dep_name);
                        service_frontier.push(dep_id);
                    }
                }
            }
        }
    }

    if !affected_services.is_empty() {
        // Prepend the origin service
        result.affected_services = std::iter::once(service_name)
            .chain(affected_services)
            .collect();
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{CallEdge, SymbolNode};
    use std::collections::BTreeMap;

    /// A graph of the named functions, ids from 1 in order; `calls` holds
    /// (caller, callee) pairs, added in order.
    fn graph(names: &[&str], calls: &[(&str, &str)]) -> CallGraph {
        let mut graph = CallGraph::new();
        for (i, name) in names.iter().enumerate() {
            graph.add_symbol(SymbolNode {
                id: i as i64 + 1,
                name: name.to_string(),
                qualified_name: format!("m::{name}"),
                kind: "function".to_string(),
                file_path: format!("src/{name}.rs"),
                is_dead: false,
                is_test: false,
            });
        }
        let id = |name: &str| names.iter().position(|n| *n == name).expect("named") as i64 + 1;
        for (caller, callee) in calls {
            graph.add_call(
                id(caller),
                id(callee),
                CallEdge {
                    confidence: 1.0,
                    resolution: "import".to_string(),
                    line: 1,
                },
            );
        }
        graph
    }

    fn all(result: &BlastRadiusResult) -> impl Iterator<Item = &AffectedSymbol> {
        result
            .direct_dependents
            .iter()
            .chain(&result.transitive_dependents)
    }

    fn depths(result: &BlastRadiusResult) -> BTreeMap<String, u32> {
        all(result).map(|s| (s.name.clone(), s.depth)).collect()
    }

    /// target ← b ← x and target ← c ← d ← x: x is two calls away, however
    /// the walk happens to meet it first. Both edge orders are checked so one
    /// of them sends a depth-first walk down the long side.
    #[test]
    fn diamond_reports_shortest_path_depths() {
        let names = ["target", "b", "c", "d", "x"];
        for direct in [
            [("b", "target"), ("c", "target")],
            [("c", "target"), ("b", "target")],
        ] {
            let mut calls = direct.to_vec();
            calls.extend([("d", "c"), ("x", "b"), ("x", "d")]);
            let result = analyze_blast_radius(&graph(&names, &calls), 1, None, false);

            let expected = BTreeMap::from([
                ("b".to_string(), 1),
                ("c".to_string(), 1),
                ("d".to_string(), 2),
                ("x".to_string(), 2),
            ]);
            assert_eq!(depths(&result), expected, "edges: {calls:?}");
            assert_eq!(result.total_affected, 4);
            let direct: Vec<&str> = result
                .direct_dependents
                .iter()
                .map(|s| s.name.as_str())
                .collect();
            assert_eq!(direct.len(), 2);
            assert!(direct.contains(&"b") && direct.contains(&"c"));
        }
    }

    /// x is two calls away through b, and four through c ← d ← e. Its caller
    /// y is three away, inside a limit of three, and must be found whichever
    /// path reaches x first.
    #[test]
    fn caller_behind_a_longer_path_is_found_within_the_limit() {
        let names = ["target", "b", "c", "d", "e", "x", "y"];
        for direct in [
            [("b", "target"), ("c", "target")],
            [("c", "target"), ("b", "target")],
        ] {
            let mut calls = direct.to_vec();
            calls.extend([("d", "c"), ("e", "d"), ("x", "e"), ("x", "b"), ("y", "x")]);
            let result = analyze_blast_radius(&graph(&names, &calls), 1, Some(3), false);

            let expected = BTreeMap::from([
                ("b".to_string(), 1),
                ("c".to_string(), 1),
                ("d".to_string(), 2),
                ("x".to_string(), 2),
                ("e".to_string(), 3),
                ("y".to_string(), 3),
            ]);
            assert_eq!(depths(&result), expected, "edges: {calls:?}");
        }
    }

    /// target ← n1 ← n2 ← … ← n8: a limit of four returns n1..n4 and nothing
    /// deeper.
    #[test]
    fn chain_longer_than_max_depth_stops_at_the_limit() {
        let names = ["target", "n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8"];
        let calls: Vec<(&str, &str)> = names.windows(2).map(|w| (w[1], w[0])).collect();
        let graph = graph(&names, &calls);

        let result = analyze_blast_radius(&graph, 1, Some(4), false);
        let got: Vec<(&str, u32)> = all(&result).map(|s| (s.name.as_str(), s.depth)).collect();
        assert_eq!(got, [("n1", 1), ("n2", 2), ("n3", 3), ("n4", 4)]);
        assert_eq!(result.total_affected, 4);
        assert_eq!(
            result.affected_files,
            ["src/n1.rs", "src/n2.rs", "src/n3.rs", "src/n4.rs"]
        );

        let direct_only = analyze_blast_radius(&graph, 1, Some(1), false);
        assert_eq!(
            depths(&direct_only),
            BTreeMap::from([("n1".to_string(), 1)])
        );
        assert!(direct_only.transitive_dependents.is_empty());

        assert_eq!(
            analyze_blast_radius(&graph, 1, Some(0), false).total_affected,
            0
        );

        // No limit given means ten; the chain is shorter, so all of it.
        let unlimited = analyze_blast_radius(&graph, 1, None, false);
        assert_eq!(unlimited.total_affected, 8);
        assert!(all(&unlimited).all(|s| s.depth <= 10));
    }

    /// The default limit of ten holds on a chain of fifteen.
    #[test]
    fn default_limit_is_ten() {
        let names: Vec<String> = std::iter::once("target".to_string())
            .chain((1..=15).map(|i| format!("n{i}")))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let calls: Vec<(&str, &str)> = names.windows(2).map(|w| (w[1], w[0])).collect();

        let result = analyze_blast_radius(&graph(&names, &calls), 1, None, false);
        assert_eq!(result.total_affected, 10);
        assert_eq!(all(&result).map(|s| s.depth).max(), Some(10));
    }

    /// Dependents come out by depth; direct callers `will` break, the rest
    /// `may`; the target is not its own dependent through a cycle.
    #[test]
    fn dependents_are_ordered_by_depth_and_cycles_terminate() {
        let names = ["target", "a", "b", "c"];
        let calls = [
            ("target", "target"),
            ("a", "target"),
            ("b", "a"),
            ("c", "b"),
            ("a", "c"),
            ("target", "c"),
        ];
        let result = analyze_blast_radius(&graph(&names, &calls), 1, None, false);

        let got: Vec<(&str, u32, &str)> = all(&result)
            .map(|s| (s.name.as_str(), s.depth, s.certainty.as_str()))
            .collect();
        assert_eq!(got, [("a", 1, "will"), ("b", 2, "may"), ("c", 3, "may")]);
    }

    #[test]
    fn callers_within_excludes_the_start() {
        let names = ["target", "a"];
        let graph = graph(&names, &[("target", "target"), ("a", "target")]);
        let start = graph.find_node(1).expect("target");
        let a = graph.find_node(2).expect("a");
        assert_eq!(callers_within(&graph, start, 5), [(a, 1)]);
    }
}
