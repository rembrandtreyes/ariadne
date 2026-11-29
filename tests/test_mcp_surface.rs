//! The default MCP surface: four intent-level tools.
//!
//! Each test indexes a small repository and calls a tool the way a client
//! would, through the server's own dispatch.

use std::fs;

use ariadne::config::RepoConfig;
use ariadne::db::Database;
use ariadne::mcp::tools::AriadneService;
use ariadne::mcp::{AriadneServer, ToolProfile};
use ariadne::pipeline::run_full_pipeline;
use rmcp::model::{CallToolRequestParams, ContentBlock};
use serde_json::{json, Value};

/// A server over an index of `files`. The directory must outlive the
/// server: `explore` reads source from it.
fn server(files: &[(&str, &str)], profile: ToolProfile) -> (AriadneServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, content).unwrap();
    }
    let db = Database::open_in_memory().expect("in-memory db");
    run_full_pipeline(&db, dir.path(), &RepoConfig::default()).expect("pipeline");
    let service = AriadneService::with_root(db, dir.path());
    (AriadneServer::new(service, profile), dir)
}

fn run(
    server: &AriadneServer,
    tool: &str,
    arguments: Value,
) -> (rmcp::model::CallToolResult, Value) {
    let mut request = CallToolRequestParams::new(tool.to_string());
    request.arguments = arguments.as_object().cloned();
    let result = server.call(&request);
    let text = match result.content.first() {
        Some(ContentBlock::Text(text)) => text.text.clone(),
        other => panic!("expected text content, got {other:?}"),
    };
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (result, value)
}

/// Call a tool; return whether it failed and what it said.
fn call(server: &AriadneServer, tool: &str, arguments: Value) -> (bool, Value) {
    let (result, value) = run(server, tool, arguments);
    (result.is_error == Some(true), value)
}

/// Call a default tool that must succeed. Its structured content is the
/// same JSON its text carries.
fn ok(server: &AriadneServer, tool: &str, arguments: Value) -> Value {
    let (result, value) = run(server, tool, arguments);
    assert!(result.is_error != Some(true), "`{tool}` failed: {value}");
    assert_eq!(
        result.structured_content.as_ref(),
        Some(&value),
        "structured content must be the JSON the text carries"
    );
    value
}

/// The tests of an `impact` answer as `(distance, file::name …)`, one entry
/// per distance, nearest first.
fn tests_by_distance(reply: &Value) -> Vec<(u64, Vec<String>)> {
    reply["tests"]
        .as_array()
        .expect("tests")
        .iter()
        .map(|group| {
            (
                group["distance"].as_u64().expect("distance"),
                names(&group["tests"]),
            )
        })
        .collect()
}

/// `file::name` of every entry of a list, sorted.
fn names(list: &Value) -> Vec<String> {
    let mut out: Vec<String> = list
        .as_array()
        .unwrap_or_else(|| panic!("expected a list, got {list}"))
        .iter()
        .map(|e| {
            format!(
                "{}::{}",
                e["file"].as_str().unwrap(),
                e["name"].as_str().unwrap()
            )
        })
        .collect();
    out.sort();
    out
}

const TWO_TYPES: &[(&str, &str)] = &[
    (
        "src/lib.rs",
        "pub mod a;\npub mod b;\n\
         pub fn start() {\n    middle();\n}\n\
         pub fn middle() {\n    a::make().go();\n}\n\
         pub fn other() {\n    b::make().go();\n}\n\
         pub fn lonely() {}\n\
         #[cfg(test)]\nmod tests {\n\
         \x20   fn setup() {\n        super::middle();\n    }\n\
         \x20   #[test]\n    fn direct() {\n        super::a::make().go();\n    }\n\
         \x20   #[test]\n    fn through_middle() {\n        super::middle();\n    }\n\
         \x20   #[test]\n    fn through_setup() {\n        setup();\n    }\n\
         }\n",
    ),
    (
        "src/a.rs",
        "pub struct A;\nimpl A {\n    pub fn go(&self) {}\n}\npub fn make() -> A {\n    A\n}\n",
    ),
    (
        "src/b.rs",
        "pub struct B;\nimpl B {\n    pub fn go(&self) {}\n}\npub fn make() -> B {\n    B\n}\n",
    ),
];

// ---------------------------------------------------------------------------
// The surface itself
// ---------------------------------------------------------------------------

#[test]
fn default_surface_is_at_most_five_tools_in_four_kilobytes() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let tools = server.tools();
    let listed: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert_eq!(listed, ["impact", "trace", "explore", "audit"]);
    assert!(tools.len() <= 5);

    let wire = serde_json::to_string(&tools).unwrap();
    assert!(
        wire.len() <= 4000,
        "tool definitions are {} bytes on the wire; the budget is 4000 (4 KB under either reading)",
        wire.len()
    );
    for tool in &tools {
        let annotations = tool.annotations.as_ref().expect("annotations");
        assert_eq!(
            annotations.read_only_hint,
            Some(true),
            "{} is read-only",
            tool.name
        );
        assert!(
            tool.output_schema.is_some(),
            "{} declares its output",
            tool.name
        );
        assert!(
            tool.input_schema.contains_key("required"),
            "{} says which argument is required",
            tool.name
        );
    }
    let info = server.info();
    let instructions = info.instructions.expect("instructions");
    for tool in &listed {
        assert!(
            instructions.contains(&format!("`{tool}`")),
            "instructions name `{tool}`"
        );
    }
}

#[test]
fn legacy_profile_keeps_the_thirty_two_tools_and_the_default_does_not_serve_them() {
    let (legacy, _dir) = server(TWO_TYPES, ToolProfile::Legacy);
    assert_eq!(legacy.tools().len(), 32);
    let (failed, _) = call(&legacy, "get_dependents", json!({"symbol": "middle"}));
    assert!(!failed, "a legacy tool answers under the legacy profile");

    let (default, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let (failed, message) = call(&default, "get_dependents", json!({"symbol": "middle"}));
    assert!(failed);
    assert!(
        message.as_str().unwrap().contains("--tools legacy"),
        "the error says where the old tools went: {message}"
    );
}

// ---------------------------------------------------------------------------
// impact
// ---------------------------------------------------------------------------

#[test]
fn impact_keeps_same_named_methods_apart() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);

    // `go` is defined on A and on B: say so, do not pick.
    let reply = ok(&server, "impact", json!({"symbol": "go"}));
    assert_eq!(reply["ambiguous"], "go");
    assert_eq!(
        names(&reply["candidates"]),
        ["src/a.rs::go", "src/b.rs::go"]
    );
    assert!(reply.get("callers").is_none());

    // With the file, only the callers of that definition.
    let reply = ok(
        &server,
        "impact",
        json!({"symbol": "go", "file": "src/a.rs"}),
    );
    assert_eq!(reply["target"]["file"], "src/a.rs");
    assert_eq!(
        names(&reply["callers"]),
        ["src/lib.rs::direct", "src/lib.rs::middle"]
    );
    let reply = ok(
        &server,
        "impact",
        json!({"symbol": "go", "file": "src/b.rs"}),
    );
    assert_eq!(names(&reply["callers"]), ["src/lib.rs::other"]);

    // A qualifier does the same.
    let reply = ok(&server, "impact", json!({"symbol": "B::go"}));
    assert_eq!(names(&reply["callers"]), ["src/lib.rs::other"]);
}

#[test]
fn impact_depth_adds_callers_of_callers_and_names_the_tests() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let target = json!({"symbol": "go", "file": "src/a.rs"});
    let with = |depth: u32| {
        let mut args = target.clone();
        args["depth"] = json!(depth);
        ok(&server, "impact", args)
    };

    let one = with(1);
    assert_eq!(
        names(&one["callers"]),
        ["src/lib.rs::direct", "src/lib.rs::middle"]
    );
    assert_eq!(
        tests_by_distance(&one),
        [(1, vec!["src/lib.rs::direct".to_string()])]
    );
    for caller in one["callers"].as_array().unwrap() {
        assert_eq!(caller["distance"], 1);
        assert_eq!(caller["evidence"], "receiver_type", "{caller}");
        assert!(caller["call_line"].as_u64().is_some());
    }

    let two = with(2);
    assert_eq!(
        names(&two["callers"]),
        [
            "src/lib.rs::direct",
            "src/lib.rs::middle",
            "src/lib.rs::setup",
            "src/lib.rs::start",
            "src/lib.rs::through_middle",
        ]
    );
    // `setup` is test code but not a test; `through_setup` is three calls away.
    assert_eq!(
        tests_by_distance(&two),
        [
            (1, vec!["src/lib.rs::direct".to_string()]),
            (2, vec!["src/lib.rs::through_middle".to_string()]),
        ]
    );
    let start = two["callers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "start")
        .unwrap();
    assert_eq!(start["distance"], 2);
    assert_eq!(start["via"], "middle");
    assert_eq!(two["counts"]["callers"], 5);
    assert_eq!(two["counts"]["tests"], 2);

    let all = with(0);
    assert_eq!(all["depth"], "unlimited");
    // Asked without a limit, the answer still keeps the distances apart: a
    // question about tests within two calls can be read off it.
    assert_eq!(
        tests_by_distance(&all),
        [
            (1, vec!["src/lib.rs::direct".to_string()]),
            (2, vec!["src/lib.rs::through_middle".to_string()]),
            (3, vec!["src/lib.rs::through_setup".to_string()]),
        ]
    );
    assert_eq!(all["counts"]["tests"], 3);
    // An answer that reaches past direct callers says how to read distance;
    // one that lists direct callers only has nothing to explain.
    let reading = all["reading"]
        .as_str()
        .expect("a note on reading distances");
    assert!(reading.contains("`distance`"), "{reading}");
    assert!(two["reading"].as_str().is_some(), "{two}");
    assert!(one.get("reading").is_none(), "{one}");
    assert_eq!(all["counts"]["callers"], 6);
}

#[test]
fn impact_lists_calls_it_could_not_link_apart_from_callers() {
    let (server, _dir) = server(
        &[(
            "app.py",
            "class Engine:\n\
             \x20   def ignite(self):\n        pass\n\n\
             def typed(engine: Engine):\n    engine.ignite()\n\n\
             def untyped(thing):\n    thing.ignite()\n",
        )],
        ToolProfile::Default,
    );
    let reply = ok(&server, "impact", json!({"symbol": "ignite"}));
    assert_eq!(names(&reply["callers"]), ["app.py::typed"]);
    assert_eq!(names(&reply["possible_callers"]), ["app.py::untyped"]);
    assert_eq!(reply["counts"]["possible_callers"], 1);
    let note = reply["possible_callers_note"].as_str().unwrap();
    assert!(note.contains("defined once"), "{note}");
    // The call as written, so the agent can judge it without opening the file.
    assert_eq!(
        reply["possible_callers"][0]["call"], "thing.ignite(…)",
        "{reply}"
    );
}

#[test]
fn impact_keeps_tests_with_an_unlinked_call_apart_from_the_certain_ones() {
    let (server, _dir) = server(
        &[
            (
                "app.py",
                "class Engine:\n\
                 \x20   def ignite(self):\n        pass\n",
            ),
            (
                "tests/test_app.py",
                "from app import Engine\n\n\n\
                 def test_typed():\n    engine = Engine()\n    engine.ignite()\n\n\n\
                 def test_untyped(thing):\n    thing.ignite()\n",
            ),
        ],
        ToolProfile::Default,
    );
    let reply = ok(&server, "impact", json!({"symbol": "ignite"}));
    let groups = reply["tests"].as_array().expect("tests");
    assert_eq!(groups.len(), 2, "{reply}");
    assert_eq!(groups[0]["distance"], 1);
    assert_eq!(
        names(&groups[0]["tests"]),
        ["tests/test_app.py::test_typed"]
    );
    // The test whose call could not be linked is not passed off as certain,
    // and not left for the reader to dig out of `possible_callers` either.
    assert_eq!(groups[1]["possible"], true, "{reply}");
    assert!(groups[1].get("distance").is_none(), "{reply}");
    assert_eq!(
        names(&groups[1]["tests"]),
        ["tests/test_app.py::test_untyped"]
    );
    assert_eq!(groups[1]["tests"][0]["call"], "thing.ignite(…)");
    assert_eq!(
        reply["counts"]["tests"], 1,
        "only certain tests are counted"
    );
}

#[test]
fn impact_says_when_nothing_has_the_name() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let reply = ok(&server, "impact", json!({"symbol": "no_such_function"}));
    assert_eq!(reply["not_found"], "no_such_function");
    let (failed, _) = call(&server, "impact", json!({}));
    assert!(failed, "a missing `symbol` is an error");
}

// ---------------------------------------------------------------------------
// trace
// ---------------------------------------------------------------------------

#[test]
fn trace_gives_the_chain_of_calls_or_says_there_is_none() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let reply = ok(
        &server,
        "trace",
        json!({"from": "start", "to": "go", "to_file": "src/a.rs"}),
    );
    let path: Vec<&str> = reply["path"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["name"].as_str().unwrap())
        .collect();
    assert_eq!(path, ["start", "middle", "go"]);
    assert_eq!(reply["calls"], 2);

    let reply = ok(
        &server,
        "trace",
        json!({"from": "lonely", "to": "go", "to_file": "src/a.rs"}),
    );
    assert!(reply["path"].is_null());
    assert!(reply["note"].as_str().unwrap().contains("No chain"));

    // An ambiguous end is reported, not guessed.
    let reply = ok(&server, "trace", json!({"from": "start", "to": "go"}));
    assert_eq!(reply["ambiguous"], "go");
    assert!(reply["next"].as_str().unwrap().contains("to_file"));
}

#[test]
fn trace_follows_a_call_it_could_not_link_and_marks_it() {
    // `thing.ignite()` is on a value of unknown type: no linked chain leads
    // from `untyped` to `spark`. The only `ignite` in the repository does
    // reach it, so the chain is offered with that step marked.
    let (server, _dir) = server(
        &[(
            "app.py",
            "def spark():\n    pass\n\n\n\
             class Engine:\n\
             \x20   def ignite(self):\n        spark()\n\n\n\
             def typed(engine: Engine):\n    engine.ignite()\n\n\n\
             def untyped(thing):\n    thing.ignite()\n\n\n\
             def unrelated():\n    pass\n",
        )],
        ToolProfile::Default,
    );

    // Linked all the way: nothing is marked.
    let reply = ok(&server, "trace", json!({"from": "typed", "to": "spark"}));
    assert!(reply.get("unverified").is_none(), "{reply}");
    assert!(reply["path"][1].get("possible").is_none(), "{reply}");

    let reply = ok(&server, "trace", json!({"from": "untyped", "to": "spark"}));
    let steps = reply["path"]
        .as_array()
        .expect("a chain through the unlinked call");
    let path: Vec<&str> = steps.iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(path, ["untyped", "ignite", "spark"]);
    assert_eq!(reply["unverified"], 1, "{reply}");
    assert_eq!(steps[1]["possible"], true, "{reply}");
    assert_eq!(steps[1]["call"], "thing.ignite(…)", "{reply}");
    assert_eq!(steps[1]["call_line"], 15, "{reply}");
    assert!(steps[2].get("possible").is_none(), "{reply}");
    assert!(reply["note"].as_str().unwrap().contains("could not link"));

    // Still nothing when there is no chain of any kind.
    let reply = ok(
        &server,
        "trace",
        json!({"from": "unrelated", "to": "spark"}),
    );
    assert!(reply["path"].is_null(), "{reply}");
}

#[test]
fn trace_without_a_destination_lists_what_a_function_calls() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let reply = ok(&server, "trace", json!({"from": "start", "depth": 3}));
    assert_eq!(
        names(&reply["calls"]),
        ["src/a.rs::go", "src/a.rs::make", "src/lib.rs::middle"]
    );
    let middle = &reply["calls"].as_array().unwrap()[0];
    assert_eq!(middle["name"], "middle");
    assert_eq!(middle["distance"], 1);
}

// ---------------------------------------------------------------------------
// explore
// ---------------------------------------------------------------------------

#[test]
fn explore_returns_a_definition_with_its_source_and_neighbours() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let reply = ok(&server, "explore", json!({"query": "middle"}));
    assert_eq!(reply["definition"]["file"], "src/lib.rs");
    assert_eq!(reply["definition"]["kind"], "function");
    assert_eq!(reply["source"], "pub fn middle() {\n    a::make().go();\n}");
    assert_eq!(
        names(&reply["callers"]),
        [
            "src/lib.rs::setup",
            "src/lib.rs::start",
            "src/lib.rs::through_middle"
        ]
    );
    assert_eq!(names(&reply["calls"]), ["src/a.rs::go", "src/a.rs::make"]);
    assert_eq!(reply["counts"]["callers"], 3);
}

#[test]
fn explore_lists_candidates_files_and_name_matches() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);

    let reply = ok(&server, "explore", json!({"query": "make"}));
    assert_eq!(reply["ambiguous"], "make");
    assert_eq!(
        names(&reply["candidates"]),
        ["src/a.rs::make", "src/b.rs::make"]
    );
    let reply = ok(
        &server,
        "explore",
        json!({"query": "make", "file": "src/b.rs"}),
    );
    assert_eq!(reply["definition"]["file"], "src/b.rs");

    let reply = ok(&server, "explore", json!({"query": "src/a.rs"}));
    assert_eq!(reply["file"], "src/a.rs");
    let symbols: Vec<&str> = reply["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert!(
        symbols.contains(&"go") && symbols.contains(&"make"),
        "{symbols:?}"
    );

    let reply = ok(&server, "explore", json!({"query": "lone"}));
    let matches: Vec<&str> = reply["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(matches, ["lonely"]);
}

#[test]
fn explore_says_when_a_file_did_not_parse_cleanly() {
    let (server, _dir) = server(
        &[
            ("src/clean.py", "def fine():\n    return 1\n"),
            (
                "src/broken.py",
                "def before():\n    return 1\n\ndef broken(:\n    return (\n\ndef after():\n    return 2\n",
            ),
        ],
        ToolProfile::Default,
    );

    // The count is the per-file trust signal: symbols and calls of a file
    // with syntax errors may be missing from every other answer.
    let reply = ok(&server, "explore", json!({"query": "src/broken.py"}));
    assert!(
        reply["parse_error_count"].as_u64().unwrap_or(0) > 0,
        "a file with syntax errors must say so: {reply}"
    );
    assert!(
        reply["parse_error_note"].as_str().is_some(),
        "and say what that means: {reply}"
    );

    let reply = ok(&server, "explore", json!({"query": "src/clean.py"}));
    assert_eq!(reply["parse_error_count"], 0, "{reply}");
    assert!(reply.get("parse_error_note").is_none(), "{reply}");
}

#[test]
fn explore_cuts_long_source_and_says_so() {
    let body: String = (0..120)
        .map(|i| format!("    let _v{i} = {i};\n"))
        .collect();
    let source = format!("pub fn long_one() {{\n{body}}}\n");
    let (server, _dir) = server(&[("src/lib.rs", source.as_str())], ToolProfile::Default);
    let reply = ok(&server, "explore", json!({"query": "long_one"}));
    assert_eq!(reply["source"].as_str().unwrap().lines().count(), 80);
    let note = reply["source_truncated"].as_str().unwrap();
    assert!(note.contains("First 80 of 122 lines"), "{note}");
}

// ---------------------------------------------------------------------------
// audit
// ---------------------------------------------------------------------------

#[test]
fn audit_runs_one_named_check() {
    let (server, _dir) = server(TWO_TYPES, ToolProfile::Default);
    let health = ok(&server, "audit", json!({"check": "health"}));
    assert_eq!(health["check"], "health");
    assert!(health["result"]["grade"].as_str().is_some(), "{health}");

    for check in ["dead_code", "cycles", "hotspots", "rules"] {
        let reply = ok(&server, "audit", json!({"check": check}));
        assert_eq!(reply["check"], check);
        assert!(reply.get("result").is_some());
    }

    let (failed, message) = call(&server, "audit", json!({"check": "vibes"}));
    assert!(failed);
    assert!(message.as_str().unwrap().contains("dead_code"), "{message}");
}

#[test]
fn audit_cuts_lists_to_the_limit_and_says_so() {
    let functions: String = (0..12).map(|i| format!("fn unused_{i}() {{}}\n")).collect();
    let (server, _dir) = server(&[("src/lib.rs", functions.as_str())], ToolProfile::Default);
    let reply = ok(&server, "audit", json!({"check": "dead_code", "limit": 5}));
    let note = reply["truncated"].as_str().expect("a truncation note");
    assert!(note.contains("5 of 12"), "{note}");
}
