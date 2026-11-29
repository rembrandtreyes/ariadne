//! The default tool surface: four intent-level tools.
//!
//! Each answers a whole question in one call, names files and lines so the
//! agent need not go and look, says what it left out, and returns the
//! candidates when a name fits several definitions.

mod audit;
mod explore;
mod impact;
mod target;
mod trace;
mod unlinked;

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations,
};
use serde_json::{json, Value};

use super::server::tool_error;
use super::tools::AriadneService;

/// What the server tells a client about itself.
pub(crate) const INSTRUCTIONS: &str =
    "Ariadne is a call graph of this repository, resolved by type: \
     a call is linked to the one definition it reaches, so same-named functions on other types \
     are kept apart. Ask it before searching text when the question is about structure:\n\
     - who calls a function, what a change to it breaks, which tests reach it: `impact`\n\
     - how one function reaches another, or what a function calls: `trace`\n\
     - where something is defined, with its source: `explore`\n\
     - dead code, call cycles, hotspots, architecture rules: `audit`\n\
     Answers name the file and line of every function. `possible_callers` lists calls the index \
     could not link; check those against the source. An answer with a `stale` block mentions \
     files that changed after they were indexed: read those files directly. Use text search for \
     strings and comments.";

/// What a tool hands back before it becomes a protocol result.
pub(crate) enum Reply {
    Json(Value),
    Error(String),
}

pub(crate) fn arg_str<'a>(args: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A non-negative integer, also accepted as a numeric string.
pub(crate) fn arg_u32(args: &serde_json::Map<String, Value>, key: &str) -> Option<u32> {
    let value = args.get(key)?;
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
        .map(|n| n.min(u32::MAX as u64) as u32)
}

fn object(value: Value) -> Arc<JsonObject> {
    match value {
        Value::Object(map) => Arc::new(map),
        _ => Arc::new(JsonObject::new()),
    }
}

fn tool(name: &'static str, description: &'static str, input: Value, output: &[&str]) -> Tool {
    // Any answer can carry `stale`: the files it mentions that changed
    // after they were indexed.
    let properties: serde_json::Map<String, Value> = output
        .iter()
        .chain(&["stale"])
        .map(|key| ((*key).to_string(), json!({})))
        .collect();
    let mut tool = Tool::new(name, description, object(input))
        .with_raw_output_schema(object(json!({"type": "object", "properties": properties})));
    tool.annotations = Some(
        ToolAnnotations::new()
            .read_only(true)
            .idempotent(true)
            .open_world(false),
    );
    tool
}

/// The default tools, in the order a client lists them.
pub(crate) fn tools() -> Vec<Tool> {
    let text = |description: &str| json!({"type": "string", "description": description});
    let number = |description: &str| json!({"type": "integer", "description": description});
    vec![
        tool(
            "impact",
            "Who calls a function, and what changing it reaches. Use this instead of text search \
             for: callers of X, what breaks if X changes, which tests to run. Calls are resolved \
             by type, so other definitions with the same name are not mixed in. Returns `callers` \
             (file, name, line, `distance` in calls from the target) and `tests`, the test \
             functions among them. `possible_callers` are calls the index could not link.",
            json!({
                "type": "object",
                "properties": {
                    "symbol": text("Function or method name, e.g. `parse` or `Parser::parse`"),
                    "file": text("File that defines it, when the name is defined more than once"),
                    "line": number("Line of that definition"),
                    "depth": number("1 direct callers (default), 2 adds their callers, 0 every function that can reach it"),
                },
                "required": ["symbol"],
            }),
            &["target", "callers", "tests", "counts", "possible_callers", "candidates"],
        ),
        tool(
            "trace",
            "How one function reaches another. With `to`: the shortest chain of calls from `from` \
             to `to`. A step marked `possible` is a call the index could not link; the rest are \
             certain. Without `to`: what `from` calls, `depth` levels down. Use this instead of \
             reading files to follow a call path.",
            json!({
                "type": "object",
                "properties": {
                    "from": text("Function the chain starts at"),
                    "to": text("Function the chain should reach"),
                    "from_file": text("File defining `from`, when its name is ambiguous"),
                    "to_file": text("File defining `to`, when its name is ambiguous"),
                    "depth": number("Levels of calls to list without `to` (default 2)"),
                },
                "required": ["from"],
            }),
            &["from", "to", "path", "calls", "unverified", "candidates"],
        ),
        tool(
            "explore",
            "Find a definition or a file and read it. A symbol name returns the definition with \
             its source, callers and calls. A file path returns that file's symbols. Anything \
             else searches symbol names. A name defined several times returns `candidates`.",
            json!({
                "type": "object",
                "properties": {
                    "query": text("Symbol name, file path, or part of a name"),
                    "file": text("File that defines the symbol, to pick one definition"),
                    "line": number("Line of that definition"),
                },
                "required": ["query"],
            }),
            &[
                "definition",
                "source",
                "callers",
                "calls",
                "file",
                "symbols",
                "parse_error_count",
                "matches",
                "candidates",
            ],
        ),
        tool(
            "audit",
            "Repository health from the call graph, one check per call: `health` (grade and \
             summary), `dead_code` (functions nothing calls), `cycles` (call cycles), `hotspots` \
             (most complex and most depended-on functions), `rules` (architecture rule violations).",
            json!({
                "type": "object",
                "properties": {
                    "check": {"type": "string", "enum": ["health", "dead_code", "cycles", "hotspots", "rules"]},
                    "limit": number("Entries per list (default 25)"),
                },
                "required": ["check"],
            }),
            &["check", "result"],
        ),
    ]
}

/// Run one of the default tools.
pub(crate) fn call(service: &AriadneService, request: &CallToolRequestParams) -> CallToolResult {
    let empty = JsonObject::new();
    let args = request.arguments.as_ref().unwrap_or(&empty);
    let reply = match request.name.as_ref() {
        "impact" => impact::run(service, args),
        "trace" => trace::run(service, args),
        "explore" => explore::run(service, args),
        "audit" => audit::run(service, args),
        other => {
            return tool_error(format!(
                "Unknown tool `{other}`. This server has `impact`, `trace`, `explore` and `audit`; \
                 the 32 earlier tools need `ariadne serve --tools legacy`."
            ))
        }
    };
    match reply {
        Reply::Json(mut value) => {
            service.flag_stale(&mut value);
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
            let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
            result.structured_content = Some(value);
            result
        }
        Reply::Error(message) => tool_error(message),
    }
}
