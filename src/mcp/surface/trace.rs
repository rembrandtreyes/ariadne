//! `trace`: a chain of calls between two functions, or what one calls.

use std::collections::{HashSet, VecDeque};

use serde_json::{json, Value};

use super::target::{self, Def, Target};
use super::{arg_str, arg_u32, Reply};
use crate::db::Database;
use crate::graph::CallGraph;
use crate::mcp::tools::AriadneService;

const MAX_CALLEES: usize = 300;
const MAX_DEPTH: u32 = 8;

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

fn path(db: &Database, graph: &CallGraph, from: &Def, to: &Def) -> anyhow::Result<Value> {
    let Some(ids) = crate::graph::traversal::find_shortest_path(graph, from.id, to.id) else {
        return Ok(json!({
            "from": from.full(),
            "to": to.full(),
            "path": null,
            "note": "No chain of linked calls leads from the first function to the second. \
                     Calls whose target the index could not determine are not followed; \
                     `impact` on the second function lists them as possible callers.",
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
