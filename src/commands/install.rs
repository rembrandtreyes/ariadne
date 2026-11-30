//! `ariadne install` and `ariadne uninstall`: register the MCP server with
//! the coding agents on this machine, and say in the project's instruction
//! files when to use it.
//!
//! Everything is planned first as a list of file changes. A dry run prints
//! the plan; a real run applies it. Planning reads files and writes none.

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::{json, Value};

/// The name the server is registered under.
const SERVER: &str = "ariadne";
const MD_START: &str = "<!-- ariadne:start -->";
const MD_END: &str = "<!-- ariadne:end -->";
const TOML_START: &str = "# ariadne:start";
const TOML_END: &str = "# ariadne:end";

/// What an agent is told, between the markers, in its instruction file.
const INSTRUCTIONS: &str = "\
## Ariadne

This repository has an Ariadne call-graph index, served as the `ariadne` MCP tools.
Call them first, before Grep or Read, for questions about how code is connected:

- `impact`: who calls a function, what a change to it breaks, which tests reach it
- `trace`: how one function reaches another, or what a function calls
- `explore`: where a function, method or type is defined, with its source
- `audit`: dead code, call cycles, hotspots, architecture rules

One call returns the whole answer with file and line. Answers mark what is uncertain:
`possible_callers` are calls the index could not link, and a `stale` block names files
that changed after they were indexed. Keep text search for strings, comments and
configuration.";

/// A coding agent the installer knows how to configure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum Agent {
    /// Claude Code: `.mcp.json` and `CLAUDE.md` in the project, and with
    /// `--hook` the pre-edit hook in `.claude/settings.json`.
    Claude,
    /// Cursor: `.cursor/mcp.json` and `AGENTS.md` in the project.
    Cursor,
    /// Codex CLI: `~/.codex/config.toml`, and `AGENTS.md` in the project.
    Codex,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Cursor, Agent::Codex];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Cursor => "Cursor",
            Agent::Codex => "Codex CLI",
        }
    }

    /// The agent's command, and the directory it keeps in the home directory.
    fn traces(self) -> (&'static str, &'static str) {
        match self {
            Agent::Claude => ("claude", ".claude"),
            Agent::Cursor => ("cursor", ".cursor"),
            Agent::Codex => ("codex", ".codex"),
        }
    }
}

/// Where the installer works: nothing outside these is read or written.
#[derive(Debug, Clone)]
pub struct Env {
    /// The repository being set up.
    pub project: PathBuf,
    /// The user's home directory.
    pub home: PathBuf,
    /// The command an agent runs to start the server.
    pub command: String,
    /// Commands known to be on `PATH`, for finding agents.
    pub on_path: Vec<String>,
}

impl Env {
    /// The environment of this process, for the repository at `project`.
    pub fn of_this_process(project: &Path) -> anyhow::Result<Self> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .context("cannot find the home directory: neither HOME nor USERPROFILE is set")?;
        let on_path = Agent::ALL
            .iter()
            .map(|agent| agent.traces().0)
            .filter(|command| find_on_path(command).is_some())
            .map(str::to_string)
            .collect();
        Ok(Self {
            project: project.to_path_buf(),
            home,
            command: server_command(),
            on_path,
        })
    }
}

/// The file a command resolves to on `PATH`.
fn find_on_path(command: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|ext| format!("{command}.{ext}"))
            .collect()
    } else {
        vec![command.to_string()]
    };
    std::env::split_paths(&paths)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// A path as a person would write it. On Windows a canonical path comes
/// back in the verbatim form, prefixed with `\\?\`, which other programs
/// need not accept in a configuration file.
fn plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => rest.to_string(),
        _ => text.to_string(),
    }
}

/// How an agent should start the server: `ariadne` when that is this
/// program on `PATH`, else the full path of this program.
fn server_command() -> String {
    let this = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok());
    let on_path = find_on_path(SERVER).and_then(|p| p.canonicalize().ok());
    match (this, on_path) {
        (Some(this), Some(found)) if this == found => SERVER.to_string(),
        (Some(this), _) => plain(&this),
        (None, _) => SERVER.to_string(),
    }
}

/// The agents that have left a trace on this machine, in a fixed order.
pub fn detect(env: &Env) -> Vec<Agent> {
    Agent::ALL
        .into_iter()
        .filter(|agent| {
            let (command, directory) = agent.traces();
            env.on_path.iter().any(|c| c == command) || env.home.join(directory).is_dir()
        })
        .collect()
}

/// One file as it is and as it would be.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    /// `None`: the file is removed.
    pub after: Option<String>,
}

impl Change {
    fn verb(&self) -> &'static str {
        match (&self.before, &self.after) {
            (None, _) => "create",
            (Some(_), None) => "remove",
            (Some(_), Some(_)) => "update",
        }
    }
}

fn read(path: &Path) -> anyhow::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Record a change when `after` differs from what the file holds.
fn changed(path: PathBuf, before: Option<String>, after: Option<String>, out: &mut Vec<Change>) {
    if before != after {
        out.push(Change {
            path,
            before,
            after,
        });
    }
}

// ---------------------------------------------------------------------------
// JSON configuration: `{"mcpServers": {"ariadne": {...}}}`
// ---------------------------------------------------------------------------

fn parse_json(path: &Path, text: &str) -> anyhow::Result<serde_json::Map<String, Value>> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => anyhow::bail!("{} is not a JSON object; leaving it alone", path.display()),
        Err(e) => anyhow::bail!(
            "{} is not valid JSON ({e}); leaving it alone",
            path.display()
        ),
    }
}

fn to_text(map: serde_json::Map<String, Value>) -> String {
    let mut text = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
    text.push('\n');
    text
}

fn json_with_server(path: &Path, before: Option<&str>, command: &str) -> anyhow::Result<String> {
    let mut root = match before {
        Some(text) if !text.trim().is_empty() => parse_json(path, text)?,
        _ => serde_json::Map::new(),
    };
    let wanted = json!({"command": command, "args": ["serve"]});
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    let Value::Object(servers) = servers else {
        anyhow::bail!(
            "`mcpServers` in {} is not an object; leaving it alone",
            path.display()
        );
    };
    if servers.get(SERVER) == Some(&wanted) {
        // Already there: keep the file as its owner wrote it.
        if let Some(text) = before {
            return Ok(text.to_string());
        }
    }
    servers.insert(SERVER.to_string(), wanted);
    Ok(to_text(root))
}

/// The file without the server; `None` when nothing else is in it.
fn json_without_server(path: &Path, before: &str) -> anyhow::Result<Option<String>> {
    let mut root = parse_json(path, before)?;
    let Some(Value::Object(servers)) = root.get_mut("mcpServers") else {
        return Ok(Some(before.to_string()));
    };
    if servers.remove(SERVER).is_none() {
        return Ok(Some(before.to_string()));
    }
    if servers.is_empty() {
        root.remove("mcpServers");
    }
    Ok((!root.is_empty()).then(|| to_text(root)))
}

// ---------------------------------------------------------------------------
// Claude Code settings: the pre-edit hook
// ---------------------------------------------------------------------------

const HOOK_MATCHER: &str = "Edit|Write|MultiEdit";
const HOOK_ARGS: &str = "hook pre-edit";

/// The command line of the hook. A path with a space in it is quoted.
fn hook_command(command: &str) -> String {
    if command.contains(' ') {
        format!("\"{command}\" {HOOK_ARGS}")
    } else {
        format!("{command} {HOOK_ARGS}")
    }
}

/// Is this hook entry one an install wrote?
fn is_our_hook(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.ends_with(HOOK_ARGS) && c.to_lowercase().contains(SERVER))
}

/// The matcher groups of `PreToolUse` without the hooks an install wrote;
/// a group left with no hook goes too.
fn without_our_hooks(groups: &[Value]) -> Vec<Value> {
    groups
        .iter()
        .filter_map(|group| {
            let hooks = group.get("hooks").and_then(Value::as_array)?;
            let kept: Vec<Value> = hooks.iter().filter(|h| !is_our_hook(h)).cloned().collect();
            if kept.is_empty() {
                return None;
            }
            let mut group = group.clone();
            group["hooks"] = Value::Array(kept);
            Some(group)
        })
        .collect()
}

fn settings_with_hook(path: &Path, before: Option<&str>, command: &str) -> anyhow::Result<String> {
    let mut root = match before {
        Some(text) if !text.trim().is_empty() => parse_json(path, text)?,
        _ => serde_json::Map::new(),
    };
    let wanted = json!({
        "matcher": HOOK_MATCHER,
        "hooks": [{"type": "command", "command": hook_command(command), "timeout": 10}],
    });
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    let Value::Object(hooks) = hooks else {
        anyhow::bail!(
            "`hooks` in {} is not an object; leaving it alone",
            path.display()
        );
    };
    let groups = hooks
        .entry("PreToolUse")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Value::Array(groups) = groups else {
        anyhow::bail!(
            "`hooks.PreToolUse` in {} is not a list; leaving it alone",
            path.display()
        );
    };
    if groups.contains(&wanted) {
        if let Some(text) = before {
            return Ok(text.to_string());
        }
    }
    let mut kept = without_our_hooks(groups);
    kept.push(wanted);
    *groups = kept;
    Ok(to_text(root))
}

/// The settings without the hook; `None` when nothing else is in them.
fn settings_without_hook(path: &Path, before: &str) -> anyhow::Result<Option<String>> {
    let mut root = parse_json(path, before)?;
    let Some(Value::Object(hooks)) = root.get_mut("hooks") else {
        return Ok(Some(before.to_string()));
    };
    let Some(Value::Array(groups)) = hooks.get("PreToolUse") else {
        return Ok(Some(before.to_string()));
    };
    let kept = without_our_hooks(groups);
    if kept.len() == groups.len() && kept == *groups {
        return Ok(Some(before.to_string()));
    }
    if kept.is_empty() {
        hooks.remove("PreToolUse");
    } else {
        hooks.insert("PreToolUse".to_string(), Value::Array(kept));
    }
    if hooks.is_empty() {
        root.remove("hooks");
    }
    Ok((!root.is_empty()).then(|| to_text(root)))
}

// ---------------------------------------------------------------------------
// Marked blocks in text files
// ---------------------------------------------------------------------------

/// `text` with the marked block set to `body`, appended when there is none.
fn with_block(text: Option<&str>, start: &str, end: &str, body: &str) -> String {
    let block = format!("{start}\n{body}\n{end}\n");
    let Some(text) = text else {
        return block;
    };
    if let (Some(from), Some(to)) = (text.find(start), text.find(end)) {
        if from < to {
            let after = &text[to + end.len()..];
            let after = after.strip_prefix('\n').unwrap_or(after);
            return format!("{}{block}{after}", &text[..from]);
        }
    }
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&block);
    out
}

/// `text` without the marked block and the blank line that set it apart;
/// `None` when nothing else is left.
fn without_block(text: &str, start: &str, end: &str) -> Option<String> {
    let (Some(from), Some(to)) = (text.find(start), text.find(end)) else {
        return Some(text.to_string());
    };
    if from >= to {
        return Some(text.to_string());
    }
    let after = &text[to + end.len()..];
    let after = after.strip_prefix('\n').unwrap_or(after);
    let mut before = text[..from].to_string();
    // `with_block` put one blank line ahead of an appended block.
    if after.is_empty() && before.ends_with("\n\n") {
        before.pop();
    }
    let out = format!("{before}{after}");
    (!out.trim().is_empty()).then_some(out)
}

fn codex_block(command: &str) -> String {
    let quoted = toml::Value::String(command.to_string()).to_string();
    format!("[mcp_servers.{SERVER}]\ncommand = {quoted}\nargs = [\"serve\"]")
}

// ---------------------------------------------------------------------------
// Plans
// ---------------------------------------------------------------------------

fn json_config(env: &Env, agent: Agent) -> Option<PathBuf> {
    match agent {
        Agent::Claude => Some(env.project.join(".mcp.json")),
        Agent::Cursor => Some(env.project.join(".cursor").join("mcp.json")),
        Agent::Codex => None,
    }
}

fn codex_config(env: &Env) -> PathBuf {
    env.home.join(".codex").join("config.toml")
}

fn claude_settings(env: &Env) -> PathBuf {
    env.project.join(".claude").join("settings.json")
}

/// The instruction files the chosen agents read, each once.
fn instruction_files(env: &Env, agents: &[Agent]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for agent in agents {
        let name = match agent {
            Agent::Claude => "CLAUDE.md",
            Agent::Cursor | Agent::Codex => "AGENTS.md",
        };
        let path = env.project.join(name);
        if !files.contains(&path) {
            files.push(path);
        }
    }
    files
}

/// What `ariadne install` would write for these agents. The pre-edit hook
/// is left out: it costs tokens and was not shown to help
/// (`bench/agent/README.md`, "The edit track").
pub fn plan_install(env: &Env, agents: &[Agent]) -> anyhow::Result<Vec<Change>> {
    plan_install_with(env, agents, false)
}

/// What `ariadne install` would write for these agents, with or without
/// the pre-edit hook.
pub fn plan_install_with(env: &Env, agents: &[Agent], hook: bool) -> anyhow::Result<Vec<Change>> {
    let mut changes = Vec::new();
    for &agent in agents {
        if let Some(path) = json_config(env, agent) {
            let before = read(&path)?;
            let after = json_with_server(&path, before.as_deref(), &env.command)?;
            changed(path, before, Some(after), &mut changes);
        } else {
            let path = codex_config(env);
            let before = read(&path)?;
            let by_hand = before.as_deref().is_some_and(|text| {
                !text.contains(TOML_START) && text.contains(&format!("[mcp_servers.{SERVER}]"))
            });
            if !by_hand {
                let after = with_block(
                    before.as_deref(),
                    TOML_START,
                    TOML_END,
                    &codex_block(&env.command),
                );
                changed(path, before, Some(after), &mut changes);
            }
        }
    }
    if hook && agents.contains(&Agent::Claude) {
        // Before an edit, the callers of what it touches.
        let path = claude_settings(env);
        let before = read(&path)?;
        let after = settings_with_hook(&path, before.as_deref(), &env.command)?;
        changed(path, before, Some(after), &mut changes);
    }
    for path in instruction_files(env, agents) {
        let before = read(&path)?;
        let after = with_block(before.as_deref(), MD_START, MD_END, INSTRUCTIONS);
        changed(path, before, Some(after), &mut changes);
    }
    Ok(changes)
}

/// What `ariadne uninstall` would remove for these agents.
pub fn plan_uninstall(env: &Env, agents: &[Agent]) -> anyhow::Result<Vec<Change>> {
    let mut changes = Vec::new();
    for &agent in agents {
        if let Some(path) = json_config(env, agent) {
            if let Some(before) = read(&path)? {
                let after = json_without_server(&path, &before)?;
                changed(path, Some(before), after, &mut changes);
            }
        } else {
            let path = codex_config(env);
            if let Some(before) = read(&path)? {
                let after = without_block(&before, TOML_START, TOML_END);
                changed(path, Some(before), after, &mut changes);
            }
        }
    }
    if agents.contains(&Agent::Claude) {
        let path = claude_settings(env);
        if let Some(before) = read(&path)? {
            let after = settings_without_hook(&path, &before)?;
            changed(path, Some(before), after, &mut changes);
        }
    }
    for path in instruction_files(env, agents) {
        if let Some(before) = read(&path)? {
            let after = without_block(&before, MD_START, MD_END);
            changed(path, Some(before), after, &mut changes);
        }
    }
    Ok(changes)
}

/// Carry out a plan.
pub fn apply(changes: &[Change]) -> anyhow::Result<()> {
    for change in changes {
        match &change.after {
            Some(text) => {
                if let Some(parent) = change.path.parent() {
                    std::fs::create_dir_all(parent)
                        .with_context(|| format!("cannot create {}", parent.display()))?;
                }
                std::fs::write(&change.path, text)
                    .with_context(|| format!("cannot write {}", change.path.display()))?;
            }
            None => {
                std::fs::remove_file(&change.path)
                    .with_context(|| format!("cannot remove {}", change.path.display()))?;
                // An agent's own directory goes when this left it empty.
                // Never the project or the home directory.
                if let Some(parent) = change.path.parent() {
                    let own = parent.file_name().is_some_and(|name| {
                        name == ".cursor" || name == ".codex" || name == ".claude"
                    });
                    if own {
                        // Fails, harmlessly, when anything else is in it.
                        let _ = std::fs::remove_dir(parent);
                    }
                }
            }
        }
    }
    Ok(())
}

/// A plan as text: one line per file, then what each file would hold.
pub fn describe(changes: &[Change]) -> String {
    if changes.is_empty() {
        return "Nothing to change.\n".to_string();
    }
    let mut out = String::new();
    for change in changes {
        out.push_str(&format!("{:<7} {}\n", change.verb(), plain(&change.path)));
    }
    for change in changes {
        if let Some(after) = &change.after {
            out.push_str(&format!("\n--- {} ---\n{after}", plain(&change.path)));
            if !after.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn project_root(path: Option<&Path>) -> anyhow::Result<PathBuf> {
    let root = match path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir()?,
    };
    std::fs::canonicalize(&root).with_context(|| format!("no such directory: {}", root.display()))
}

/// The agents to act for: the ones named, else the ones found, else Claude
/// Code, whose files stay inside the project.
fn chosen(env: &Env, named: &[Agent]) -> (Vec<Agent>, Option<&'static str>) {
    if !named.is_empty() {
        let mut agents = named.to_vec();
        agents.sort();
        agents.dedup();
        return (agents, None);
    }
    let found = detect(env);
    if found.is_empty() {
        return (
            vec![Agent::Claude],
            Some(
                "No coding agent was found on this machine: writing the project files \
                 Claude Code reads. Name others with --agent.",
            ),
        );
    }
    (found, None)
}

fn names(agents: &[Agent]) -> String {
    agents
        .iter()
        .map(|a| a.name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// `ariadne install`.
pub fn cmd_install(
    path: Option<&Path>,
    named: &[Agent],
    dry_run: bool,
    no_index: bool,
    hook: bool,
) -> anyhow::Result<()> {
    let root = project_root(path)?;
    let env = Env::of_this_process(&root)?;
    let (agents, note) = chosen(&env, named);
    if let Some(note) = note {
        println!("{note}");
    }
    let changes = plan_install_with(&env, &agents, hook)?;
    if dry_run {
        println!("Dry run for {}: nothing is written.\n", names(&agents));
        print!("{}", describe(&changes));
        if !no_index && !root.join(super::DB_FILENAME).exists() {
            println!(
                "\nindex   {} (built by the install)",
                root.join(super::DB_FILENAME).display()
            );
        }
        return Ok(());
    }
    apply(&changes)?;
    println!("Set up for {}.", names(&agents));
    for change in &changes {
        println!("  {:<7} {}", change.verb(), change.path.display());
    }
    if changes.is_empty() {
        println!("  already in place");
    }
    if !no_index {
        let db_path = root.join(super::DB_FILENAME);
        let existed = db_path.exists();
        let db = crate::db::Database::open(&db_path)?;
        let symbols = if existed {
            let config = crate::config::repo::load(&root)?;
            crate::mcp::freshness::reconcile(&db, &root, &config)?;
            crate::db::query::count_symbols(&db).unwrap_or(0) as usize
        } else {
            super::index::build_index(&db, &root)?
        };
        println!("  index   {} ({symbols} symbols)", db_path.display());
    }
    println!(
        "\nStart your agent in {}. It starts `{} serve` itself; the index follows your edits.",
        root.display(),
        env.command
    );
    Ok(())
}

/// `ariadne uninstall`.
pub fn cmd_uninstall(path: Option<&Path>, named: &[Agent], dry_run: bool) -> anyhow::Result<()> {
    let root = project_root(path)?;
    let env = Env::of_this_process(&root)?;
    // With no agent named, undo everything an install could have written.
    let agents = if named.is_empty() {
        Agent::ALL.to_vec()
    } else {
        chosen(&env, named).0
    };
    let changes = plan_uninstall(&env, &agents)?;
    if dry_run {
        println!("Dry run: nothing is written.\n");
        print!("{}", describe(&changes));
        return Ok(());
    }
    apply(&changes)?;
    for change in &changes {
        println!("{:<7} {}", change.verb(), change.path.display());
    }
    if changes.is_empty() {
        println!("Nothing to remove.");
    }
    if root.join(super::DB_FILENAME).exists() {
        println!(
            "The index stays: delete {} to remove it.",
            root.join(super::DB_FILENAME).display()
        );
    }
    Ok(())
}
