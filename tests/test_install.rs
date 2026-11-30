//! `ariadne install` and `uninstall`: what they write, and what they leave.
//!
//! Each test gives the installer a project directory and a home directory
//! of its own, so nothing outside the test is read or touched.

use std::fs;
use std::path::Path;

use ariadne::commands::install::{self, Agent, Env};
use serde_json::{json, Value};
use tempfile::TempDir;

struct Dirs {
    project: TempDir,
    home: TempDir,
}

impl Dirs {
    fn new() -> Self {
        Self {
            project: tempfile::tempdir().expect("project dir"),
            home: tempfile::tempdir().expect("home dir"),
        }
    }

    fn env(&self) -> Env {
        Env {
            project: self.project.path().to_path_buf(),
            home: self.home.path().to_path_buf(),
            command: "ariadne".to_string(),
            on_path: Vec::new(),
        }
    }
}

const ALL: [Agent; 3] = [Agent::Claude, Agent::Cursor, Agent::Codex];

fn install(dirs: &Dirs, agents: &[Agent]) {
    let changes = install::plan_install(&dirs.env(), agents).expect("plan");
    install::apply(&changes).expect("apply");
}

fn uninstall(dirs: &Dirs, agents: &[Agent]) {
    let changes = install::plan_uninstall(&dirs.env(), agents).expect("plan");
    install::apply(&changes).expect("apply");
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&read(path)).expect("valid JSON")
}

/// Every regular file under `root`, relative, sorted.
fn files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn install_writes_each_agents_configuration_and_instructions() {
    let dirs = Dirs::new();
    install(&dirs, &ALL);

    let server = json!({"command": "ariadne", "args": ["serve"]});
    let claude = read_json(&dirs.project.path().join(".mcp.json"));
    assert_eq!(claude["mcpServers"]["ariadne"], server);
    let cursor = read_json(&dirs.project.path().join(".cursor/mcp.json"));
    assert_eq!(cursor["mcpServers"]["ariadne"], server);

    let codex = read(&dirs.home.path().join(".codex/config.toml"));
    let parsed: toml::Value = toml::from_str(&codex).expect("valid TOML");
    assert_eq!(
        parsed["mcp_servers"]["ariadne"]["command"].as_str(),
        Some("ariadne")
    );
    assert_eq!(
        parsed["mcp_servers"]["ariadne"]["args"][0].as_str(),
        Some("serve")
    );

    // Claude Code reads CLAUDE.md; Cursor and Codex read AGENTS.md.
    for name in ["CLAUDE.md", "AGENTS.md"] {
        let text = read(&dirs.project.path().join(name));
        assert!(text.contains("<!-- ariadne:start -->"), "{name}: {text}");
        assert!(text.contains("<!-- ariadne:end -->"), "{name}: {text}");
        for tool in ["impact", "trace", "explore", "audit"] {
            assert!(text.contains(&format!("`{tool}`")), "{name} names `{tool}`");
        }
    }
}

#[test]
fn install_for_one_agent_touches_nothing_of_the_others() {
    let dirs = Dirs::new();
    install(&dirs, &[Agent::Claude]);
    assert_eq!(files(dirs.project.path()), [".mcp.json", "CLAUDE.md"]);
    assert!(files(dirs.home.path()).is_empty());

    // With the hook, its settings file too, and still nothing elsewhere.
    let dirs = Dirs::new();
    install_with_hook(&dirs, &[Agent::Claude]);
    assert_eq!(
        files(dirs.project.path()),
        [".claude/settings.json", ".mcp.json", "CLAUDE.md"]
    );
    assert!(files(dirs.home.path()).is_empty());
}

fn install_with_hook(dirs: &Dirs, agents: &[Agent]) {
    let changes = install::plan_install_with(&dirs.env(), agents, true).expect("plan");
    install::apply(&changes).expect("apply");
}

/// The hook costs tokens and was not shown to help (bench/agent/README.md,
/// "The edit track"), so a plain install leaves it out.
#[test]
fn install_adds_no_hook_unless_asked() {
    let dirs = Dirs::new();
    let changes = install::plan_install(&dirs.env(), &ALL).expect("plan");
    assert!(
        changes.iter().all(|c| !c.path.ends_with("settings.json")),
        "a plain install writes no hook: {:?}",
        changes.iter().map(|c| &c.path).collect::<Vec<_>>()
    );
    assert!(changes.iter().any(|c| c.path.ends_with(".mcp.json")));
    assert!(changes.iter().any(|c| c.path.ends_with("CLAUDE.md")));
}

#[test]
fn install_with_the_hook_adds_it_for_claude_code_and_keeps_other_settings() {
    let dirs = Dirs::new();
    let settings = dirs.project.path().join(".claude/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(
        &settings,
        r#"{"permissions": {"allow": ["Bash(ls)"]},
            "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo hi"}]}]}}"#,
    )
    .unwrap();

    install_with_hook(&dirs, &[Agent::Claude]);
    let written = read_json(&settings);
    assert_eq!(written["permissions"]["allow"][0], "Bash(ls)");
    let groups = written["hooks"]["PreToolUse"].as_array().expect("groups");
    assert_eq!(
        groups.len(),
        2,
        "the hook that was there, and ours: {written}"
    );
    assert_eq!(groups[0]["hooks"][0]["command"], "echo hi");
    assert_eq!(groups[1]["matcher"], "Edit|Write|MultiEdit");
    assert_eq!(groups[1]["hooks"][0]["type"], "command");
    assert_eq!(groups[1]["hooks"][0]["command"], "ariadne hook pre-edit");
    assert!(groups[1]["hooks"][0]["timeout"].as_u64().is_some());

    // Again: nothing to do, and no second copy of the hook.
    assert!(
        install::plan_install_with(&dirs.env(), &[Agent::Claude], true)
            .unwrap()
            .is_empty()
    );
    // A plain install over it leaves it where it is.
    assert!(install::plan_install(&dirs.env(), &[Agent::Claude])
        .unwrap()
        .is_empty());

    uninstall(&dirs, &[Agent::Claude]);
    let left = read_json(&settings);
    assert_eq!(left["permissions"]["allow"][0], "Bash(ls)");
    let groups = left["hooks"]["PreToolUse"].as_array().expect("groups");
    assert_eq!(groups.len(), 1, "only ours is gone: {left}");
    assert_eq!(groups[0]["hooks"][0]["command"], "echo hi");
}

#[test]
fn install_without_the_hook_leaves_claude_code_settings_alone() {
    let dirs = Dirs::new();
    let changes = install::plan_install_with(&dirs.env(), &[Agent::Claude], false).expect("plan");
    assert!(
        changes.iter().all(|c| !c.path.ends_with("settings.json")),
        "no hook was asked for"
    );
    // The server entry and the instructions are still set up.
    assert!(changes.iter().any(|c| c.path.ends_with(".mcp.json")));
    assert!(changes.iter().any(|c| c.path.ends_with("CLAUDE.md")));
}

#[test]
fn installing_twice_changes_nothing_the_second_time() {
    let dirs = Dirs::new();
    install(&dirs, &ALL);
    let again = install::plan_install(&dirs.env(), &ALL).expect("plan");
    assert!(
        again.is_empty(),
        "nothing left to do: {:?}",
        again.iter().map(|c| &c.path).collect::<Vec<_>>()
    );
}

#[test]
fn install_keeps_what_is_already_in_the_files() {
    let dirs = Dirs::new();
    let project = dirs.project.path();
    fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers": {"other": {"command": "other-server"}}, "note": "kept"}"#,
    )
    .unwrap();
    fs::write(project.join("CLAUDE.md"), "# Project\n\nHouse rules.\n").unwrap();
    fs::create_dir_all(dirs.home.path().join(".codex")).unwrap();
    fs::write(
        dirs.home.path().join(".codex/config.toml"),
        "model = \"some-model\"\n\n[mcp_servers.other]\ncommand = \"other-server\"\n",
    )
    .unwrap();

    install(&dirs, &ALL);

    let claude = read_json(&project.join(".mcp.json"));
    assert_eq!(claude["mcpServers"]["other"]["command"], "other-server");
    assert_eq!(claude["note"], "kept");
    assert_eq!(claude["mcpServers"]["ariadne"]["command"], "ariadne");

    let text = read(&project.join("CLAUDE.md"));
    assert!(text.starts_with("# Project\n\nHouse rules.\n"), "{text}");
    assert!(text.contains("<!-- ariadne:start -->"));

    let codex: toml::Value =
        toml::from_str(&read(&dirs.home.path().join(".codex/config.toml"))).expect("valid TOML");
    assert_eq!(codex["model"].as_str(), Some("some-model"));
    assert_eq!(
        codex["mcp_servers"]["other"]["command"].as_str(),
        Some("other-server")
    );
    assert_eq!(
        codex["mcp_servers"]["ariadne"]["command"].as_str(),
        Some("ariadne")
    );
}

#[test]
fn install_refuses_a_configuration_file_it_cannot_read() {
    let dirs = Dirs::new();
    let broken = dirs.project.path().join(".mcp.json");
    fs::write(&broken, "{ this is not JSON").unwrap();

    let planned = install::plan_install(&dirs.env(), &[Agent::Claude]);
    let error = planned.expect_err("an unreadable file is an error");
    assert!(error.to_string().contains(".mcp.json"), "{error}");
    // Nothing was written: the broken file is as it was, and nothing is new.
    assert_eq!(read(&broken), "{ this is not JSON");
    assert_eq!(files(dirs.project.path()), [".mcp.json"]);
}

#[test]
fn a_plan_says_what_it_would_do_and_writes_nothing() {
    let dirs = Dirs::new();
    let changes = install::plan_install(&dirs.env(), &ALL).expect("plan");
    assert!(files(dirs.project.path()).is_empty());
    assert!(files(dirs.home.path()).is_empty());

    let described = install::describe(&changes);
    for path in [".mcp.json", "CLAUDE.md", "AGENTS.md", "config.toml"] {
        assert!(
            described.contains(path),
            "{path} missing from:\n{described}"
        );
    }
    assert!(described.contains("create"), "{described}");
}

#[test]
fn uninstall_removes_what_install_added_and_nothing_else() {
    let dirs = Dirs::new();
    let project = dirs.project.path();
    let claude_md = "# Project\n\nHouse rules.\n";
    let codex_toml = "model = \"some-model\"\n\n[mcp_servers.other]\ncommand = \"other-server\"\n";
    fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers": {"other": {"command": "other-server"}}}"#,
    )
    .unwrap();
    fs::write(project.join("CLAUDE.md"), claude_md).unwrap();
    fs::create_dir_all(dirs.home.path().join(".codex")).unwrap();
    fs::write(dirs.home.path().join(".codex/config.toml"), codex_toml).unwrap();

    install(&dirs, &ALL);
    uninstall(&dirs, &ALL);

    // Text files are back to the byte.
    assert_eq!(read(&project.join("CLAUDE.md")), claude_md);
    assert_eq!(
        read(&dirs.home.path().join(".codex/config.toml")),
        codex_toml
    );
    // The other server is still configured; ours is gone.
    let claude = read_json(&project.join(".mcp.json"));
    assert_eq!(
        claude,
        json!({"mcpServers": {"other": {"command": "other-server"}}})
    );
    // Files that only held our entries are removed.
    assert!(!project.join(".cursor/mcp.json").exists());
    assert!(!project.join("AGENTS.md").exists());
}

#[test]
fn uninstall_after_a_plain_install_leaves_no_file_behind() {
    let dirs = Dirs::new();
    install(&dirs, &ALL);
    uninstall(&dirs, &ALL);
    assert!(
        files(dirs.project.path()).is_empty(),
        "{:?}",
        files(dirs.project.path())
    );
    assert!(
        files(dirs.home.path()).is_empty(),
        "{:?}",
        files(dirs.home.path())
    );
}

#[test]
fn agents_are_found_by_their_directory_or_their_command() {
    let dirs = Dirs::new();
    let mut env = dirs.env();
    assert!(install::detect(&env).is_empty());

    fs::create_dir_all(dirs.home.path().join(".cursor")).unwrap();
    assert_eq!(install::detect(&env), [Agent::Cursor]);

    env.on_path = vec!["claude".to_string(), "codex".to_string()];
    assert_eq!(
        install::detect(&env),
        [Agent::Claude, Agent::Cursor, Agent::Codex]
    );
}
