use ariadne::graph::blast_radius::analyze_blast_radius;
use ariadne::graph::{CallEdge, CallGraph, SymbolNode};

#[test]
fn test_empty_blast_radius() {
    let graph = CallGraph::new();
    let result = analyze_blast_radius(&graph, 1, None, false);
    assert_eq!(result.total_affected, 0);
}

#[test]
fn test_blast_radius_with_dependents() {
    let mut graph = CallGraph::new();

    graph.add_symbol(SymbolNode {
        id: 1,
        name: "target".to_string(),
        qualified_name: "mod::target".to_string(),
        kind: "function".to_string(),
        file_path: "src/lib.rs".to_string(),
        is_dead: false,
        is_test: false,
    });

    graph.add_symbol(SymbolNode {
        id: 2,
        name: "caller".to_string(),
        qualified_name: "mod::caller".to_string(),
        kind: "function".to_string(),
        file_path: "src/main.rs".to_string(),
        is_dead: false,
        is_test: false,
    });

    graph.add_call(
        2,
        1,
        CallEdge {
            confidence: 1.0,
            resolution: "import".to_string(),
            line: 10,
        },
    );

    let result = analyze_blast_radius(&graph, 1, None, false);
    assert_eq!(result.total_affected, 1);
}

/// affected_files must be sorted: HashSet iteration order must never reach output.
#[test]
fn test_blast_radius_affected_files_sorted_deterministic() {
    let mut graph = CallGraph::new();

    graph.add_symbol(SymbolNode {
        id: 1,
        name: "target".to_string(),
        qualified_name: "mod::target".to_string(),
        kind: "function".to_string(),
        file_path: "src/target.rs".to_string(),
        is_dead: false,
        is_test: false,
    });

    // 40 callers in 40 distinct files, inserted in reverse-alphabetical order
    for i in (0..40).rev() {
        graph.add_symbol(SymbolNode {
            id: 100 + i,
            name: format!("caller_{i:02}"),
            qualified_name: format!("mod::caller_{i:02}"),
            kind: "function".to_string(),
            file_path: format!("src/caller_{i:02}.rs"),
            is_dead: false,
            is_test: false,
        });
        graph.add_call(
            100 + i,
            1,
            CallEdge {
                confidence: 1.0,
                resolution: "import".to_string(),
                line: 10,
            },
        );
    }

    let result = analyze_blast_radius(&graph, 1, None, false);

    let expected: Vec<String> = (0..40).map(|i| format!("src/caller_{i:02}.rs")).collect();
    assert_eq!(
        result.affected_files, expected,
        "affected_files must be sorted lexicographically"
    );
}

/// A graph from `(caller, callee)` pairs, every symbol named `s<id>`.
fn graph_of(ids: &[i64], calls: &[(i64, i64)]) -> CallGraph {
    let mut graph = CallGraph::new();
    for &id in ids {
        graph.add_symbol(SymbolNode {
            id,
            name: format!("s{id}"),
            qualified_name: format!("mod::s{id}"),
            kind: "function".to_string(),
            file_path: format!("src/s{id}.rs"),
            is_dead: false,
            is_test: false,
        });
    }
    for &(from, to) in calls {
        graph.add_call(
            from,
            to,
            CallEdge {
                confidence: 1.0,
                resolution: "import".to_string(),
                line: 1,
            },
        );
    }
    graph
}

/// Each dependent's depth, by symbol id.
fn depths(graph: &CallGraph, target: u64, max_depth: Option<u32>) -> Vec<(i64, u32)> {
    let result = analyze_blast_radius(graph, target, max_depth, false);
    let mut out: Vec<(i64, u32)> = result
        .direct_dependents
        .iter()
        .chain(&result.transitive_dependents)
        .map(|s| (s.id, s.depth))
        .collect();
    out.sort_unstable();
    out
}

/// The shape `ariadne blast-radius plural` met in this repository: 4 calls
/// 2 directly, and also reaches 1 through 3 and 5. Its depth is 2 whichever
/// way the callers happen to be stored.
#[test]
fn a_dependent_is_reported_at_its_shortest_distance() {
    // 1 target; 2 and 3 call it; 4 calls 2; 5 calls 3; 4 calls 5.
    let calls = [(2, 1), (3, 1), (4, 2), (5, 3), (4, 5)];
    for order in [calls.to_vec(), calls.iter().rev().copied().collect()] {
        let graph = graph_of(&[1, 2, 3, 4, 5], &order);
        assert_eq!(
            depths(&graph, 1, None),
            vec![(2, 1), (3, 1), (4, 2), (5, 2)],
            "edges added in the order {order:?}"
        );
    }
}

/// `--depth 2` names what is at most two calls away, and nothing further.
#[test]
fn nothing_beyond_the_depth_asked_for_is_reported() {
    // A chain: 2 calls 1, 3 calls 2, 4 calls 3.
    let graph = graph_of(&[1, 2, 3, 4], &[(2, 1), (3, 2), (4, 3)]);
    assert_eq!(depths(&graph, 1, Some(2)), vec![(2, 1), (3, 2)]);
    assert_eq!(depths(&graph, 1, Some(1)), vec![(2, 1)]);
    assert_eq!(depths(&graph, 1, Some(0)), vec![]);
}

/// A dependent first met on a long path is still followed from its short
/// one. 6 is two calls away through 3, and four through 2, 4 and 5; 7 calls
/// 6, so it is three calls away and inside `--depth 3`.
#[test]
fn a_dependent_within_the_depth_is_not_lost_behind_a_longer_path() {
    let calls = [(2, 1), (3, 1), (4, 2), (5, 4), (6, 5), (6, 3), (7, 6)];
    for order in [calls.to_vec(), calls.iter().rev().copied().collect()] {
        let graph = graph_of(&[1, 2, 3, 4, 5, 6, 7], &order);
        assert_eq!(
            depths(&graph, 1, Some(3)),
            vec![(2, 1), (3, 1), (4, 2), (5, 3), (6, 2), (7, 3)],
            "edges added in the order {order:?}"
        );
    }
}
