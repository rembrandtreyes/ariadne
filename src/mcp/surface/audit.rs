//! `audit`: what the graph says about the repository's health.

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{json, Value};

use super::{arg_str, arg_u32, Reply};
use crate::mcp::tools::AriadneService;

const CHECKS: &str = "`health`, `dead_code`, `cycles`, `hotspots` or `rules`";

/// The JSON a single-purpose tool answered with.
fn payload(result: CallToolResult) -> Result<Value, String> {
    let text = result
        .content
        .iter()
        .find_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .unwrap_or_default();
    if result.is_error == Some(true) {
        return Err(text);
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// Shorten every list to `limit` entries and say what was left out.
fn cap(value: &mut Value, limit: usize, omitted: &mut Vec<String>, path: &str) {
    match value {
        Value::Array(items) => {
            if items.len() > limit {
                omitted.push(format!("{path}: {limit} of {}", items.len()));
                items.truncate(limit);
            }
            for item in items {
                cap(item, limit, omitted, path);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                let inner = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                cap(item, limit, omitted, &inner);
            }
        }
        _ => {}
    }
}

fn rules(service: &AriadneService) -> Result<Value, String> {
    let Some(root) = service.root() else {
        return Err(
            "Architecture rules need the repository root; this server was started without one."
                .into(),
        );
    };
    let config = crate::config::repo::load(root).map_err(|e| e.to_string())?;
    if config.rules.is_empty() {
        return Ok(json!({"rules": 0, "note": "No rules are defined in ariadne.toml."}));
    }
    let checked = service
        .with_db(|db| crate::analysis::arch_rules::check_rules(db, &config.rules))
        .and_then(|r| r)
        .map_err(|e| e.to_string())?;
    serde_json::to_value(checked).map_err(|e| e.to_string())
}

pub(crate) fn run(service: &AriadneService, args: &serde_json::Map<String, Value>) -> Reply {
    let Some(check) = arg_str(args, "check") else {
        return Reply::Error(format!("`check` is required: {CHECKS}."));
    };
    let limit = arg_u32(args, "limit").unwrap_or(25).clamp(1, 200) as usize;
    let result = match check {
        "health" => payload(service.tool_get_codebase_health()),
        "dead_code" => payload(service.tool_find_dead_code()),
        "cycles" => payload(service.tool_detect_cycles()),
        "hotspots" => payload(service.tool_get_complexity_hotspots()),
        "rules" => rules(service),
        other => return Reply::Error(format!("Unknown check `{other}`: use {CHECKS}.")),
    };
    match result {
        Ok(mut value) => {
            let mut omitted = Vec::new();
            cap(&mut value, limit, &mut omitted, "");
            let mut reply = json!({"check": check, "result": value});
            if !omitted.is_empty() {
                reply["truncated"] = json!(format!(
                    "Lists cut to `limit` ({limit}): {}. Raise `limit` (up to 200) for more.",
                    omitted.join("; ")
                ));
            }
            Reply::Json(reply)
        }
        Err(message) => Reply::Error(message),
    }
}
