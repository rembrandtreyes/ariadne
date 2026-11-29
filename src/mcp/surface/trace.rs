//! `trace`: a chain of calls between two functions, or what one calls.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

use serde_json::{json, Value};

use super::target::{self, Def, Target};
use super::{arg_str, arg_u32, unlinked, Reply};
use crate::db::Database;
use crate::graph::CallGraph;
use crate::mcp::tools::AriadneService;

const MAX_CALLEES: usize = 300;
const MAX_DEPTH: u32 = 8;
/// Unlinked calls a chain may go through: each is a guess to confirm.
const MAX_UNLINKED_HOPS: u32 = 2;
/// Functions looked at before the search for such a chain gives up.
const MAX_EXPANDED: usize = 20_000;

/// Resolve one end of a trace, or say why not.
fn end(
    db: &Database,
    role: &str,
    symbol: &str,
    file: Option<&str>,
    line: Option<u32>,
) -> anyhow::Result<Result<Def, Value>> {
    Ok(match target::resolve(db, symbol, file, line)? {
        Target::One(def) => Ok(def),
        Target::Many(found) => {
            let mut reply = target::candidates(db, symbol, &found)?;
            reply["next"] = json!(format!(
                "Call again with `{role}_file` (and `{role}_line`) of the definition you mean."
            ));
            Err(reply)
        }
        Target::None => Err(json!({
            "not_found": symbol,
            "next": "No definition has this name. `explore` searches names by fragment.",
        })),
    })
}

/// An unlinked call a chain goes through: its line and the call as written.
type UnlinkedCall = Option<(u32, String)>;

/// How a chain reached a function: the function before it and, when the
/// call between them is not linked, that call.
struct Reached {
    prev: i64,
    possible: UnlinkedCall,
}

/// The cheapest chain from `from` to `to` over linked calls and calls the
/// index could not link. A chain with fewer unlinked calls always wins;
/// among those, the one whose unlinked calls name fewer definitions, then
/// the shorter. `None` when the search, within its limits, finds none.
fn chain_through_unlinked(
    db: &Database,
    graph: &CallGraph,
    from: i64,
    to: i64,
) -> anyhow::Result<Option<Vec<(i64, UnlinkedCall)>>> {
    // (unlinked calls, definitions they name, length)
    type Cost = (u32, u32, u32);
    let mut best: HashMap<i64, Cost> = HashMap::from([(from, (0, 0, 0))]);
    let mut how: HashMap<i64, Reached> = HashMap::new();
    let mut queue: BinaryHeap<Reverse<(Cost, i64)>> =
        BinaryHeap::from([Reverse(((0, 0, 0), from))]);
    let mut expanded = 0usize;
    while let Some(Reverse((cost, id))) = queue.pop() {
        if id == to {
            let mut chain = Vec::new();
            let mut at = to;
            while let Some(step) = how.get(&at) {
                chain.push((at, step.possible.clone()));
                at = step.prev;
            }
            chain.push((from, None));
            chain.reverse();
            return Ok(Some(chain));
        }
        if best.get(&id).is_some_and(|known| *known < cost) {
            continue;
        }
        expanded += 1;
        if expanded > MAX_EXPANDED {
            return Ok(None);
        }
        let mut relax = |next: i64, next_cost: Cost, possible: UnlinkedCall| {
            if best.get(&next).is_none_or(|known| next_cost < *known) {
                best.insert(next, next_cost);
                how.insert(next, Reached { prev: id, possible });
                queue.push(Reverse((next_cost, next)));
            }
        };
        if let Some(node) = graph.find_node(id as u64) {
            let mut linked: Vec<i64> = graph
                .callees_of(node)
                .into_iter()
                .filter_map(|callee| graph.get_symbol(callee).map(|s| s.id))
                .collect();
            linked.sort_unstable();
            for next in linked {
                relax(next, (cost.0, cost.1, cost.2 + 1), None);
            }
        }
        if cost.0 < MAX_UNLINKED_HOPS {
            for call in unlinked::made_by(db, id)? {
                let named = call.candidates.len() as u32;
                for next in &call.candidates {
                    relax(
                        *next,
                        (cost.0 + 1, cost.1 + named, cost.2 + 1),
                        Some((call.line, call.call.clone())),
                    );
                }
            }
        }
    }
    Ok(None)
}

fn path(db: &Database, graph: &CallGraph, from: &Def, to: &Def) -> anyhow::Result<Value> {
    let Some(ids) = crate::graph::traversal::find_shortest_path(graph, from.id, to.id) else {
        // No linked chain: look for one through calls left unlinked, and
        // say which steps those are.
        let Some(chain) = chain_through_unlinked(db, graph, from.id, to.id)? else {
            return Ok(json!({
                "from": from.full(),
                "to": to.full(),
                "path": null,
                "note": "No chain of calls leads from the first function to the second, \
                         through linked calls or through calls the index could not link.",
            }));
        };
        let mut steps = Vec::new();
        let mut unverified = 0;
        for (id, possible) in &chain {
            let Some(def) = target::by_id(db, *id)? else {
                continue;
            };
            let mut step = def.brief();
            if let Some((line, call)) = possible {
                unverified += 1;
                step["possible"] = json!(true);
                step["call_line"] = json!(line);
                step["call"] = json!(call);
            }
            steps.push(step);
        }
        return Ok(json!({
            "from": from.full(),
            "to": to.full(),
            "path": steps,
            "calls": chain.len().saturating_sub(1),
            "unverified": unverified,
            "note": "No chain of linked calls exists. This one goes through calls the index \
                     could not link, because the receiver's type is unknown or several \
                     definitions fit. Each such step is marked `possible`: `call` is the call as \
                     written in the function before it, at `call_line`. Confirm those steps \
                     before relying on the chain.",
        }));
    };
    let mut steps = Vec::new();
    for id in &ids {
        if let Some(def) = target::by_id(db, *id)? {
            steps.push(def.brief());
        }
    }
    Ok(json!({
        "from": from.full(),
        "to": to.full(),
        "path": steps,
        "calls": ids.len().saturating_sub(1),
        "note": "The shortest chain; each function calls the next.",
    }))
}

/// What `from` calls, nearest first.
fn callees(db: &Database, graph: &CallGraph, from: &Def, depth: u32) -> anyhow::Result<Value> {
    let mut listed = Vec::new();
    let mut total = 0usize;
    if let Some(start) = graph.find_node(from.id as u64) {
        let mut seen: HashSet<usize> = HashSet::from([start]);
        let mut queue: VecDeque<(usize, u32)> = VecDeque::from([(start, 0)]);
        while let Some((node, distance)) = queue.pop_front() {
            if distance >= depth {
                continue;
            }
            let via = graph
                .get_symbol(node)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let mut next = graph.callees_of(node);
            next.sort_unstable();
            for callee in next {
                if !seen.insert(callee) {
                    continue;
                }
                let Some(symbol) = graph.get_symbol(callee) else {
                    continue;
                };
                total += 1;
                queue.push_back((callee, distance + 1));
                if listed.len() >= MAX_CALLEES {
                    continue;
                }
                if let Some(def) = target::by_id(db, symbol.id)? {
                    let mut entry = def.brief();
                    entry["distance"] = json!(distance + 1);
                    if distance > 0 {
                        entry["via"] = json!(via);
                    }
                    listed.push(entry);
                }
            }
        }
    }
    let mut reply = json!({
        "from": from.full(),
        "depth": depth,
        "calls": listed,
        "count": total,
    });
    if total > MAX_CALLEES {
        reply["truncated"] = json!(format!("{MAX_CALLEES} of {total} listed, nearest first."));
    }
    Ok(reply)
}

pub(crate) fn run(service: &AriadneService, args: &serde_json::Map<String, Value>) -> Reply {
    let Some(from) = arg_str(args, "from") else {
        return Reply::Error("`from` is required: the function a trace starts at.".into());
    };
    let to = arg_str(args, "to");
    let depth = arg_u32(args, "depth").unwrap_or(2).clamp(1, MAX_DEPTH);

    let ends = service.with_db(|db| -> anyhow::Result<Result<(Def, Option<Def>), Value>> {
        let from = match end(
            db,
            "from",
            from,
            arg_str(args, "from_file"),
            arg_u32(args, "from_line"),
        )? {
            Ok(def) => def,
            Err(reply) => return Ok(Err(reply)),
        };
        let to = match to {
            None => None,
            Some(symbol) => match end(
                db,
                "to",
                symbol,
                arg_str(args, "to_file"),
                arg_u32(args, "to_line"),
            )? {
                Ok(def) => Some(def),
                Err(reply) => return Ok(Err(reply)),
            },
        };
        Ok(Ok((from, to)))
    });
    let (from, to) = match ends {
        Ok(Ok(Ok(found))) => found,
        Ok(Ok(Err(reply))) => return Reply::Json(reply),
        Ok(Err(e)) | Err(e) => return Reply::Error(e.to_string()),
    };

    let result = service.with_cached_graph(|graph| {
        service.with_db(|db| match &to {
            Some(to) => path(db, graph, &from, to),
            None => callees(db, graph, &from, depth),
        })?
    });
    match result {
        Ok(value) => Reply::Json(value),
        Err(e) => Reply::Error(e.to_string()),
    }
}
