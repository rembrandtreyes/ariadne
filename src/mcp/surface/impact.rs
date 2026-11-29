//! `impact`: who calls a function, and what a change to it reaches.

use std::collections::{HashMap, HashSet, VecDeque};

use rusqlite::params;
use serde_json::{json, Value};

use super::target::{self, Def, Target};
use super::{arg_str, arg_u32, unlinked, Reply};
use crate::db::Database;
use crate::graph::CallGraph;
use crate::mcp::tools::AriadneService;

/// Callers listed in full; past this the answer says how many were left out.
const MAX_CALLERS: usize = 400;
const MAX_POSSIBLE: usize = 100;
/// "No limit" still stops somewhere: no real call chain is this long.
const MAX_DEPTH: u32 = 64;

/// One function that reaches the target.
struct Reached {
    id: i64,
    distance: u32,
    /// The function it calls on the way to the target.
    via: i64,
}

/// Breadth-first over callers: nearest first, each function once.
fn upstream(graph: &CallGraph, target: i64, depth: u32) -> Vec<Reached> {
    let Some(start) = graph.find_node(target as u64) else {
        return Vec::new();
    };
    let mut seen: HashSet<usize> = HashSet::from([start]);
    let mut queue: VecDeque<(usize, u32)> = VecDeque::from([(start, 0)]);
    let mut out = Vec::new();
    while let Some((node, distance)) = queue.pop_front() {
        if distance >= depth {
            continue;
        }
        let Some(via) = graph.get_symbol(node).map(|s| s.id) else {
            continue;
        };
        let mut callers = graph.callers_of(node);
        callers.sort_unstable();
        for caller in callers {
            if !seen.insert(caller) {
                continue;
            }
            if let Some(symbol) = graph.get_symbol(caller) {
                out.push(Reached {
                    id: symbol.id,
                    distance: distance + 1,
                    via,
                });
                queue.push_back((caller, distance + 1));
            }
        }
    }
    out
}

/// Calls by the target's name that the resolver left unlinked, with the
/// target among the definitions they might reach.
fn possible_callers(
    db: &Database,
    target: &Def,
    linked: &HashSet<i64>,
) -> anyhow::Result<Vec<Value>> {
    let mut stmt = db.conn().prepare_cached(
        "SELECT c.caller_symbol_id, c.line, c.resolution, c.callee_name, c.receiver
         FROM calls c
         WHERE c.callee_symbol_id IS NULL
           AND c.resolution IN ('ambiguous', 'unknown')
           AND c.candidates LIKE '%' || ?1 || '%'
           AND EXISTS (SELECT 1 FROM json_each(c.candidates) WHERE value = ?1)
         ORDER BY c.file_id, c.line, c.id",
    )?;
    type Row = (i64, u32, String, String, Option<String>);
    let rows: Vec<Row> = stmt
        .query_map(params![target.id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (caller, line, resolution, name, receiver) in rows {
        if caller == target.id || linked.contains(&caller) || !seen.insert(caller) {
            continue;
        }
        let Some(def) = target::by_id(db, caller)? else {
            continue;
        };
        let mut entry = def.brief();
        entry["call_line"] = json!(line);
        entry["call"] = json!(unlinked::written(&name, receiver.as_deref()));
        entry["why"] = json!(match resolution.as_str() {
            "ambiguous" => "several definitions fit this call",
            _ => "the receiver's type is not known",
        });
        if def.test {
            entry["test"] = json!(true);
        }
        out.push(entry);
    }
    Ok(out)
}

fn answer(db: &Database, graph: &CallGraph, target: &Def, depth: u32) -> anyhow::Result<Value> {
    let reached = upstream(graph, target.id, depth);
    let direct: HashSet<i64> = reached
        .iter()
        .filter(|r| r.distance == 1)
        .map(|r| r.id)
        .collect();

    let mut edge = db.conn().prepare_cached(
        "SELECT resolution, line FROM calls
         WHERE caller_symbol_id = ?1 AND callee_symbol_id = ?2
         ORDER BY line, id LIMIT 1",
    )?;
    // Nearest first, then by where the caller is defined: the order does
    // not depend on the ids an index run happened to hand out.
    let mut found = Vec::with_capacity(reached.len());
    for r in &reached {
        if let Some(def) = target::by_id(db, r.id)? {
            found.push((r, def));
        }
    }
    found.sort_by(|(a, x), (b, y)| {
        (a.distance, &x.file, x.line, x.id).cmp(&(b.distance, &y.file, y.line, y.id))
    });

    let mut names: HashMap<i64, String> = HashMap::from([(target.id, target.name.clone())]);
    names.extend(found.iter().map(|(_, def)| (def.id, def.name.clone())));
    let mut callers = Vec::new();
    let mut tests = Vec::new();
    let mut by_distance: HashMap<u32, usize> = HashMap::new();
    for (r, def) in &found {
        *by_distance.entry(r.distance).or_default() += 1;
        if def.test {
            tests.push((r.distance, json!({"file": def.file, "name": def.name})));
        }
        if callers.len() >= MAX_CALLERS {
            continue;
        }
        let mut entry = def.brief();
        entry["distance"] = json!(r.distance);
        if def.test {
            entry["test"] = json!(true);
        }
        if r.distance == 1 {
            let found: Option<(String, u32)> = edge
                .query_row(params![r.id, target.id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .ok();
            if let Some((resolution, line)) = found {
                entry["call_line"] = json!(line);
                entry["evidence"] = json!(resolution);
            }
        } else if let Some(via) = names.get(&r.via) {
            entry["via"] = json!(via);
        }
        callers.push(entry);
    }

    let mut possible = possible_callers(db, target, &direct)?;
    let possible_total = possible.len();
    // Tests among them: shown with the tests, marked, so that a question
    // about tests does not have to be pieced together from two lists.
    let possible_tests: Vec<Value> = possible
        .iter()
        .filter(|entry| entry["test"] == json!(true))
        .map(|entry| json!({"file": entry["file"], "name": entry["name"], "call": entry["call"]}))
        .collect();
    possible.truncate(MAX_POSSIBLE);

    // Tests by distance: which tests call the target, which call a caller
    // of it, and so on, kept apart whatever depth was asked for.
    let test_count = tests.len();
    let mut tests_by_distance: Vec<Value> = Vec::new();
    for (distance, test) in tests {
        match tests_by_distance.last_mut() {
            Some(group) if group["distance"] == json!(distance) => {
                if let Some(listed) = group["tests"].as_array_mut() {
                    listed.push(test);
                }
            }
            _ => tests_by_distance.push(json!({"distance": distance, "tests": [test]})),
        }
    }
    if !possible_tests.is_empty() {
        tests_by_distance.push(json!({"possible": true, "tests": possible_tests}));
    }
    let mut distances: Vec<(u32, usize)> = by_distance.into_iter().collect();
    distances.sort_unstable();
    let mut reply = json!({
        "target": target.full(),
        "depth": if depth >= MAX_DEPTH { json!("unlimited") } else { json!(depth) },
        "callers": callers,
        "tests": tests_by_distance,
        "counts": {
            "callers": reached.len(),
            "by_distance": distances.iter().map(|(d, n)| json!({"distance": d, "functions": n})).collect::<Vec<_>>(),
            "tests": test_count,
            "possible_callers": possible_total,
        },
    });
    if depth > 1 {
        reply["reading"] = json!(
            "`distance` counts the calls between a function and the target: 1 calls it, 2 calls \
             a function that calls it, 3 and above are further back. Keep the distances the \
             question is about and leave out the rest."
        );
    }
    if reached.len() > MAX_CALLERS {
        reply["truncated"] = json!(format!(
            "{} of {} callers listed, nearest first. `tests` is complete.",
            MAX_CALLERS,
            reached.len()
        ));
    }
    if possible_total > 0 {
        let definitions = target::definitions_named(db, &target.name)?;
        reply["possible_callers"] = json!(possible);
        reply["possible_callers_note"] = json!(if definitions <= 1 {
            format!(
                "Not counted above. These functions call something named `{}` on a value whose type \
                 the index could not determine. `{}` is defined once in this repository, so they \
                 call this definition unless a library outside it defines the same name.",
                target.name, target.name
            )
        } else {
            format!(
                "Not counted above. These functions call something named `{}` on a value whose type \
                 the index could not determine; {} definitions carry that name, so each may call \
                 another one. `call` shows the call as written; read `call_line` when that does \
                 not settle it.",
                target.name, definitions
            )
        });
        if possible_total > MAX_POSSIBLE {
            reply["possible_callers_omitted"] = json!(possible_total - MAX_POSSIBLE);
        }
    }
    Ok(reply)
}

pub(crate) fn run(service: &AriadneService, args: &serde_json::Map<String, Value>) -> Reply {
    let Some(symbol) = arg_str(args, "symbol") else {
        return Reply::Error("`symbol` is required: the name of a function or method.".into());
    };
    let depth = match arg_u32(args, "depth") {
        None => 1,
        Some(0) => MAX_DEPTH,
        Some(n) => n.min(MAX_DEPTH),
    };
    let file = arg_str(args, "file");
    let line = arg_u32(args, "line");

    let resolved = service.with_db(|db| -> anyhow::Result<Result<Def, Value>> {
        Ok(match target::resolve(db, symbol, file, line)? {
            Target::One(def) => Ok(def),
            Target::Many(found) => Err(target::candidates(db, symbol, &found)?),
            Target::None => Err(json!({
                "not_found": symbol,
                "next": "No definition has this name. `explore` searches names by fragment.",
            })),
        })
    });
    let target = match resolved {
        Ok(Ok(Ok(def))) => def,
        Ok(Ok(Err(reply))) => return Reply::Json(reply),
        Ok(Err(e)) | Err(e) => return Reply::Error(e.to_string()),
    };

    let result = service
        .with_cached_graph(|graph| service.with_db(|db| answer(db, graph, &target, depth))?);
    match result {
        Ok(value) => Reply::Json(value),
        Err(e) => Reply::Error(e.to_string()),
    }
}
