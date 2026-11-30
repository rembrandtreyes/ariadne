//! The Claude Code plugin bundle in `plugin/` must stay in step with the
//! program: the server it starts, the tools its skill names, the hook
//! command it runs.

use std::fs;
use std::path::PathBuf;

use ariadne::commands::install::{self, Agent, Env};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn json(path: &str) -> Value {
    let text = fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path} is not valid JSON: {e}"))
}

#[test]
fn the_bundle_starts_the_server_the_way_install_does() {
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    let env = Env {
        project: project.path().to_path_buf(),
        home: home.path().to_path_buf(),
        command: "ariadne".to_string(),
        on_path: Vec::new(),
    };
    let changes = install::plan_install(&env, &[Agent::Claude]).expect("plan");
    let written = changes
        .iter()
        .find(|c| c.path.ends_with(".mcp.json"))
        .and_then(|c| c.after.as_deref())
        .expect("install writes .mcp.json");
    let installed: Value = serde_json::from_str(written).expect("valid JSON");
    assert_eq!(json("plugin/.mcp.json"), installed);
}

#[test]
fn the_manifest_and_the_marketplace_name_the_same_plugin() {
    let manifest = json("plugin/.claude-plugin/plugin.json");
    assert_eq!(manifest["name"], "ariadne");
    assert_eq!(
        manifest["version"],
        env!("CARGO_PKG_VERSION"),
        "the plugin's version follows the crate's"
    );

    let market = json(".claude-plugin/marketplace.json");
    let plugins = market["plugins"].as_array().expect("plugins");
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0]["name"], manifest["name"]);
    let source = plugins[0]["source"].as_str().expect("a relative source");
    assert!(
        root()
            .join(source)
            .join(".claude-plugin/plugin.json")
            .is_file(),
        "the marketplace points at a directory that holds the plugin: {source}"
    );
}

#[test]
fn the_skill_names_every_default_tool() {
    let skill = fs::read_to_string(root().join("plugin/skills/ariadne/SKILL.md")).expect("skill");
    assert!(skill.starts_with("---\n"), "a skill opens with frontmatter");
    assert!(skill.contains("\ndescription: "), "and says when to use it");

    let db = ariadne::db::Database::open_in_memory().expect("in-memory db");
    let service = ariadne::mcp::tools::AriadneService::new(db);
    let server = ariadne::mcp::AriadneServer::new(service, ariadne::mcp::ToolProfile::Default);
    for tool in server.tools() {
        assert!(
            skill.contains(&format!("`{}`", tool.name)),
            "the skill should say when to use `{}`",
            tool.name
        );
    }
}

/// The pre-edit hook costs tokens and was not shown to help, so the
/// plugin does not turn it on; `ariadne install --hook` does.
#[test]
fn the_bundle_adds_nothing_before_an_edit() {
    let hooks = json("plugin/hooks/hooks.json");
    assert!(
        hooks["hooks"].get("PreToolUse").is_none(),
        "the plugin runs no hook before an edit: {hooks}"
    );
}

#[test]
fn every_hook_runs_a_command_the_program_has() {
    let hooks = json("plugin/hooks/hooks.json");
    let events = hooks["hooks"]
        .as_object()
        .expect("an event map under `hooks`");
    let mut commands = Vec::new();
    for groups in events.values() {
        for group in groups.as_array().expect("a list of matcher groups") {
            for hook in group["hooks"].as_array().expect("a list of hooks") {
                assert_eq!(hook["type"], "command");
                commands.push(hook["command"].as_str().expect("command").to_string());
            }
        }
    }
    assert!(!commands.is_empty(), "the bundle ships at least one hook");
    for command in commands {
        let words: Vec<&str> = command.split_whitespace().collect();
        assert_eq!(&words[..2], ["ariadne", "hook"], "{command}");
        assert!(
            ariadne::commands::hook::EVENTS.contains(&words[2]),
            "`ariadne hook` has no event `{}`",
            words[2]
        );
    }
}
