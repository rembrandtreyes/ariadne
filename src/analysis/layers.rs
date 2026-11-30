//! Module layering for the architecture map.
//!
//! Modules are layered by the cross-module call graph: strongly connected
//! components (Tarjan) are condensed, and a module's layer is the longest
//! path from its component down to a sink. Sinks are layer 0 ("Foundation");
//! the highest layer in use is "Entry points".

use std::collections::{BTreeMap, BTreeSet};

use petgraph::algo::tarjan_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use serde::{Deserialize, Serialize};

/// Edges with fewer calls than this are drawn but ignored for layering, so a
/// single stray call cannot invert the whole map.
pub const LAYER_EDGE_MIN_CALLS: u64 = 2;

/// How a module edge relates to the layering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    /// Both ends are in the same cycle.
    Cycle,
    /// From a higher layer to a lower one: the expected direction.
    Down,
    /// Same layer or upward: against the layering.
    Up,
}

/// Result of layering a module graph.
#[derive(Debug, Clone, Default)]
pub struct ModuleLayering {
    layer: BTreeMap<String, u32>,
    cycle_id: BTreeMap<String, u32>,
    /// Cycles (SCCs of size > 1), each sorted by name; `cycles[i]` has id `i + 1`.
    pub cycles: Vec<Vec<String>>,
}

impl ModuleLayering {
    /// Layer of `module`, if it was part of the layered graph.
    pub fn layer_of(&self, module: &str) -> Option<u32> {
        self.layer.get(module).copied()
    }

    /// Cycle id of `module`, if it sits in a cycle.
    pub fn cycle_of(&self, module: &str) -> Option<u32> {
        self.cycle_id.get(module).copied()
    }

    /// Highest layer index in use (0 for an empty graph).
    pub fn top_layer(&self) -> u32 {
        self.layer.values().copied().max().unwrap_or(0)
    }

    /// Every layer index in use, top to bottom (descending).
    pub fn layers_in_use(&self) -> Vec<u32> {
        let set: BTreeSet<u32> = self.layer.values().copied().collect();
        set.into_iter().rev().collect()
    }

    /// Classify an edge between two layered modules.
    pub fn edge_kind(&self, from: &str, to: &str) -> EdgeKind {
        if let (Some(a), Some(b)) = (self.cycle_of(from), self.cycle_of(to)) {
            if a == b {
                return EdgeKind::Cycle;
            }
        }
        match (self.layer_of(from), self.layer_of(to)) {
            (Some(a), Some(b)) if a > b => EdgeKind::Down,
            _ => EdgeKind::Up,
        }
    }
}

/// Display name of a layer: the top layer is "Entry points", layer 0 is
/// "Foundation" (also when it is the only layer), the rest are "Layer N".
pub fn layer_name(index: u32, top: u32) -> String {
    if index == 0 {
        "Foundation".to_string()
    } else if index == top {
        "Entry points".to_string()
    } else {
        format!("Layer {index}")
    }
}

/// Layer `modules` using the cross-module call counts in `edges`
/// (keyed by `(from, to)`). Only edges with at least
/// [`LAYER_EDGE_MIN_CALLS`] calls shape the layering. Modules that only
/// appear in `edges` are layered too.
pub fn compute_layers(
    modules: &[String],
    edges: &BTreeMap<(String, String), u64>,
) -> ModuleLayering {
    let mut names: BTreeSet<&str> = modules.iter().map(String::as_str).collect();
    for (from, to) in edges.keys() {
        names.insert(from);
        names.insert(to);
    }

    // Sorted insertion: node indices (and so Tarjan's output) are stable.
    let mut graph: DiGraph<&str, ()> = DiGraph::new();
    let mut index: BTreeMap<&str, NodeIndex> = BTreeMap::new();
    for name in &names {
        index.insert(name, graph.add_node(name));
    }
    for ((from, to), calls) in edges {
        if *calls < LAYER_EDGE_MIN_CALLS || from == to {
            continue;
        }
        if let (Some(&a), Some(&b)) = (index.get(from.as_str()), index.get(to.as_str())) {
            graph.add_edge(a, b, ());
        }
    }

    // Tarjan emits SCCs in reverse topological order: every component a
    // component points to is emitted (and so layered) before it.
    let sccs = tarjan_scc(&graph);
    let mut component_of = vec![0usize; graph.node_count()];
    for (ci, scc) in sccs.iter().enumerate() {
        for node in scc {
            component_of[node.index()] = ci;
        }
    }
    let mut component_layer = vec![0u32; sccs.len()];
    for (ci, scc) in sccs.iter().enumerate() {
        let mut layer = 0u32;
        for &node in scc {
            for succ in graph.neighbors(node) {
                let sc = component_of[succ.index()];
                if sc != ci {
                    layer = layer.max(component_layer[sc] + 1);
                }
            }
        }
        component_layer[ci] = layer;
    }

    let mut result = ModuleLayering::default();
    for (ci, scc) in sccs.iter().enumerate() {
        for &node in scc {
            result
                .layer
                .insert(graph[node].to_string(), component_layer[ci]);
        }
        if scc.len() > 1 {
            let mut members: Vec<String> = scc.iter().map(|&n| graph[n].to_string()).collect();
            members.sort();
            result.cycles.push(members);
        }
    }
    result.cycles.sort();
    for (i, members) in result.cycles.iter().enumerate() {
        for m in members {
            result.cycle_id.insert(m.clone(), i as u32 + 1);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(list: &[(&str, &str, u64)]) -> BTreeMap<(String, String), u64> {
        list.iter()
            .map(|(a, b, n)| ((a.to_string(), b.to_string()), *n))
            .collect()
    }

    #[test]
    fn chain_layers_down_to_foundation() {
        let mods: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let l = compute_layers(&mods, &edges(&[("a", "b", 3), ("b", "c", 2)]));
        assert_eq!(l.layer_of("c"), Some(0));
        assert_eq!(l.layer_of("b"), Some(1));
        assert_eq!(l.layer_of("a"), Some(2));
        assert_eq!(l.edge_kind("a", "b"), EdgeKind::Down);
        assert_eq!(l.edge_kind("c", "a"), EdgeKind::Up);
        assert_eq!(layer_name(2, 2), "Entry points");
        assert_eq!(layer_name(1, 2), "Layer 1");
        assert_eq!(layer_name(0, 0), "Foundation");
    }

    #[test]
    fn single_calls_do_not_shape_layers() {
        let mods: Vec<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
        let l = compute_layers(&mods, &edges(&[("a", "b", 1)]));
        assert_eq!(l.layer_of("a"), Some(0));
        assert_eq!(l.layer_of("b"), Some(0));
        assert_eq!(l.edge_kind("a", "b"), EdgeKind::Up);
    }
}
