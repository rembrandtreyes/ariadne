//! End-to-end tests: drive the built `ariadne` binary the way a user or an
//! agent does — index a fixture repository on disk, then talk to the MCP
//! server over stdio with newline-delimited JSON-RPC.
//!
//! Everything here goes through the process boundary. Nothing calls into the
//! library directly, so these tests catch faults that unit tests cannot see
//! (logging on the protocol stream, a missing index, exit codes).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tempfile::TempDir;

const REPLY_TIMEOUT: Duration = Duration::from_secs(60);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_ariadne")
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// Copy a fixture repository into a fresh temp dir, leaving index databases
/// behind so every test starts from source files only.
fn fixture_copy(name: &str) -> TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    copy_tree(&fixtures_dir().join(name), dir.path());
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create dir");
    for entry in fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(".ariadne.db") {
            continue;
        }
        let target = to.join(&name);
        if entry.file_type().expect("file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy fixture file");
        }
    }
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .current_dir(dir)
        .output()
        .expect("failed to run ariadne")
}

fn index(dir: &Path) {
    let out = run(dir, &["index", "."]);
    assert!(
        out.status.success(),
        "`ariadne index .` failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        dir.join(".ariadne.db").exists(),
        "index should write .ariadne.db"
    );
}

/// A live `ariadne serve` process speaking MCP over stdio.
struct McpServer {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: u64,
    /// Every line the server wrote to stdout, in order.
    transcript: Vec<String>,
}

impl McpServer {
    fn start(dir: &Path) -> Self {
        Self::start_with(dir, &[])
    }

    fn start_with(dir: &Path, args: &[&str]) -> Self {
        let mut command = Command::new(bin());
        command.arg("serve").args(args).current_dir(dir);
        Self::spawn(command)
    }

    /// Start a server from a command a configuration file names.
    fn spawn(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to spawn ariadne serve");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        Self {
            child,
            stdin,
            lines,
            next_id: 1,
            transcript: Vec::new(),
        }
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{message}").expect("write to server");
        stdin.flush().expect("flush");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let mut message = json!({"jsonrpc": "2.0", "id": id, "method": method});
        if !params.is_null() {
            message["params"] = params;
        }
        self.send(&message);
        loop {
            let line = self
                .lines
                .recv_timeout(REPLY_TIMEOUT)
                .unwrap_or_else(|_| panic!("no reply to `{method}` within {REPLY_TIMEOUT:?}"));
            self.transcript.push(line.clone());
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if reply.get("id").and_then(Value::as_u64) == Some(id) {
                assert!(
                    reply.get("error").is_none(),
                    "`{method}` returned an error: {reply}"
                );
                return reply["result"].clone();
            }
        }
    }

    fn initialize(&mut self) -> Value {
        let result = self.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "ariadne-e2e", "version": "0"}
            }),
        );
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        result
    }

    /// Close stdin, wait for the server to exit, and return every stdout line.
    fn finish(mut self) -> Vec<String> {
        drop(self.stdin.take());
        let _ = self.child.wait();
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            self.transcript.push(line);
        }
        std::mem::take(&mut self.transcript)
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn serve_writes_only_json_rpc_to_stdout() {
    // stdout is the protocol channel. A log line there breaks any client
    // that parses each line as a JSON-RPC message.
    let repo = fixture_copy("python_repo");
    index(repo.path());

    let mut server = McpServer::start(repo.path());
    server.initialize();
    server.request("tools/list", Value::Null);
    let transcript = server.finish();

    assert!(!transcript.is_empty(), "server should have replied");
    for line in &transcript {
        if line.trim().is_empty() {
            continue;
        }
        let parsed: Value = serde_json::from_str(line)
            .unwrap_or_else(|_| panic!("non-JSON line on the MCP stdout stream: {line:?}"));
        assert_eq!(
            parsed["jsonrpc"], "2.0",
            "every stdout line must be a JSON-RPC 2.0 message: {line}"
        );
    }
}

#[test]
fn index_then_list_tools_over_stdio() {
    let repo = fixture_copy("python_repo");
    index(repo.path());

    let mut server = McpServer::start(repo.path());
    let info = server.initialize();
    assert_eq!(info["serverInfo"]["name"], "ariadne");

    let listed = server.request("tools/list", Value::Null);
    let tools = listed["tools"].as_array().expect("tools array");
    assert!(!tools.is_empty(), "the server should list its tools");
    for tool in tools {
        assert!(tool["name"].is_string(), "tool without a name: {tool}");
        assert!(
            tool["inputSchema"].is_object(),
            "tool without an input schema: {tool}"
        );
    }
}

/// Write a throwaway repository to a temp dir.
fn repo(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    for (path, content) in files {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().expect("parent")).expect("create dir");
        fs::write(full, content).expect("write file");
    }
    dir
}

const STORE_REPO: &[(&str, &str)] = &[(
    "src/lib.rs",
    "pub struct Store;\n\
     impl Store {\n\
     \x20   pub fn get(&self) -> u32 { 1 }\n\
     }\n\
     pub fn direct(store: &Store) -> u32 { store.get() }\n\
     pub fn outer(store: &Store) -> u32 { direct(store) }\n\
     pub fn opaque(input: u32) -> u32 {\n\
     \x20   let unknown = undeclared(input);\n\
     \x20   unknown.get()\n\
     }\n",
)];

#[test]
fn blast_radius_cli_reports_evidence_and_possible_callers() {
    let repo = repo(STORE_REPO);
    index(repo.path());

    let out = run(repo.path(), &["blast-radius", "get", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("blast-radius --json is JSON");

    // A linked caller says why it was linked.
    let direct = report["direct_dependents"]
        .as_array()
        .expect("direct_dependents");
    assert_eq!(direct.len(), 1, "{report:#}");
    assert_eq!(direct[0]["name"], "direct");
    assert_eq!(direct[0]["resolution"], "receiver_type");
    assert_eq!(direct[0]["certainty"], "will");
    let evidence = direct[0]["evidence"].as_str().expect("evidence string");
    assert!(
        evidence.contains("Store"),
        "evidence should name the receiver type: {evidence}"
    );

    // A caller of a caller may break.
    let transitive = report["transitive_dependents"]
        .as_array()
        .expect("transitive");
    assert_eq!(transitive[0]["name"], "outer");
    assert_eq!(transitive[0]["certainty"], "may");

    // A call that could reach the symbol but was not linked is listed apart,
    // not silently dropped and not counted as a dependent.
    let possible = report["possible_dependents"]
        .as_array()
        .expect("possible_dependents");
    assert_eq!(possible.len(), 1, "{report:#}");
    assert_eq!(possible[0]["name"], "opaque");
    assert_eq!(possible[0]["resolution"], "unknown");
    assert_eq!(possible[0]["line"], 9);
}

#[test]
fn legacy_profile_serves_blast_radius_with_evidence_over_stdio() {
    let repo = repo(STORE_REPO);
    index(repo.path());

    let mut server = McpServer::start_with(repo.path(), &["--tools", "legacy"]);
    server.initialize();
    let listed = server.request("tools/list", Value::Null);
    assert_eq!(listed["tools"].as_array().expect("tools").len(), 32);
    let reply = server.request(
        "tools/call",
        json!({"name": "blast_radius", "arguments": {"symbol": "get"}}),
    );
    let text = reply["content"][0]["text"].as_str().expect("text content");
    let report: Value = serde_json::from_str(text).expect("tool output is JSON");
    assert_eq!(
        report["direct_dependents"][0]["resolution"],
        "receiver_type"
    );
    assert!(report["direct_dependents"][0]["evidence"].is_string());
    assert_eq!(report["possible_dependents"][0]["name"], "opaque");
}

#[test]
fn default_surface_is_at_most_five_tools_in_four_kilobytes_on_the_wire() {
    let repo = repo(STORE_REPO);
    index(repo.path());

    let mut server = McpServer::start(repo.path());
    let info = server.initialize();
    assert!(
        info["instructions"]
            .as_str()
            .is_some_and(|i| i.contains("`impact`")),
        "the server tells the client when to use its tools: {info}"
    );
    let listed = server.request("tools/list", Value::Null);
    let tools = listed["tools"].as_array().expect("tools array");
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["impact", "trace", "explore", "audit"]);
    assert!(tools.len() <= 5);
    let bytes = serde_json::to_string(&listed["tools"]).expect("json").len();
    assert!(
        bytes <= 4000,
        "tool definitions are {bytes} bytes on the wire; the budget is 4000 (4 KB under either reading)"
    );
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
        assert!(tool["outputSchema"].is_object(), "{tool}");
    }
}

/// One real call per default tool, over stdio, on a freshly indexed repo.
#[test]
fn every_default_tool_answers_over_stdio() {
    let repo = repo(STORE_REPO);
    index(repo.path());

    let mut server = McpServer::start(repo.path());
    server.initialize();
    let mut call = |name: &str, arguments: Value| -> Value {
        let reply = server.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert_ne!(reply["isError"], true, "`{name}` failed: {reply}");
        let text = reply["content"][0]["text"].as_str().expect("text content");
        let parsed: Value = serde_json::from_str(text).expect("tool output is JSON");
        assert_eq!(
            reply["structuredContent"], parsed,
            "`{name}` returns the same JSON as structured content"
        );
        parsed
    };

    let impact = call("impact", json!({"symbol": "get", "depth": 2}));
    assert_eq!(impact["target"]["name"], "get");
    let callers = impact["callers"].as_array().expect("callers");
    assert_eq!(callers[0]["name"], "direct");
    assert_eq!(callers[0]["evidence"], "receiver_type");
    assert_eq!(callers[1]["name"], "outer");
    assert_eq!(callers[1]["distance"], 2);
    assert_eq!(impact["possible_callers"][0]["name"], "opaque");

    let trace = call("trace", json!({"from": "outer", "to": "get"}));
    let path: Vec<&str> = trace["path"]
        .as_array()
        .expect("path")
        .iter()
        .map(|step| step["name"].as_str().unwrap())
        .collect();
    assert_eq!(path, ["outer", "direct", "get"]);

    let explore = call("explore", json!({"query": "direct"}));
    assert_eq!(explore["definition"]["file"], "src/lib.rs");
    assert!(explore["source"]
        .as_str()
        .expect("source")
        .contains("store.get()"));

    let audit = call("audit", json!({"check": "health"}));
    assert!(audit["result"]["grade"].is_string(), "{audit}");
}

/// A server started over an index older than the working tree catches up
/// by itself: an edited file and a new file are re-indexed, and answers say
/// which files are waiting until that is done.
#[test]
fn serve_catches_up_with_a_tree_that_changed_since_the_index() {
    let repo = repo(STORE_REPO);
    index(repo.path());

    // Edit one file and add another, after the index was built.
    let lib = repo.path().join("src/lib.rs");
    let mut source = fs::read_to_string(&lib).expect("read lib.rs");
    source.push_str("pub mod extra;\npub fn late(store: &Store) -> u32 { store.get() }\n");
    fs::write(&lib, source).expect("write lib.rs");
    fs::write(
        repo.path().join("src/extra.rs"),
        "pub fn extra(store: &crate::Store) -> u32 { crate::direct(store) }\n",
    )
    .expect("write extra.rs");
    // A modification time the index has not seen, however fast this ran.
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    fs::File::options()
        .write(true)
        .open(&lib)
        .expect("open lib.rs")
        .set_modified(later)
        .expect("set mtime");

    let mut server = McpServer::start(repo.path());
    server.initialize();
    let mut impact = |symbol: &str| -> Value {
        let reply = server.request(
            "tools/call",
            json!({"name": "impact", "arguments": {"symbol": symbol}}),
        );
        assert_ne!(reply["isError"], true, "`impact` failed: {reply}");
        serde_json::from_str(reply["content"][0]["text"].as_str().expect("text"))
            .expect("tool output is JSON")
    };
    let names = |reply: &Value| -> Vec<String> {
        reply["callers"]
            .as_array()
            .expect("callers")
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect()
    };

    // Until the catch-up is done every answer carries a `stale` block; an
    // answer without one must already hold the new callers.
    let deadline = std::time::Instant::now() + REPLY_TIMEOUT;
    let settled = loop {
        let reply = impact("get");
        match reply.get("stale") {
            None => break reply,
            Some(stale) => {
                assert!(
                    stale["pending"].as_u64().unwrap_or(0) > 0 || stale["files"].is_array(),
                    "a stale block names what is waiting: {reply}"
                );
                assert!(
                    std::time::Instant::now() < deadline,
                    "the index never caught up: {reply}"
                );
                thread::sleep(Duration::from_millis(100));
            }
        }
    };
    assert_eq!(names(&settled), ["direct", "late"], "{settled}");
    let direct = impact("direct");
    assert_eq!(names(&direct), ["extra", "outer"], "{direct}");
    assert!(direct.get("stale").is_none(), "{direct}");
}

/// Ask `impact` until the server has an index to answer from. While the
/// first index is being built it says so instead of answering from nothing.
fn impact_when_ready(server: &mut McpServer, symbol: &str) -> Value {
    let deadline = std::time::Instant::now() + REPLY_TIMEOUT;
    loop {
        let reply = server.request(
            "tools/call",
            json!({"name": "impact", "arguments": {"symbol": symbol}}),
        );
        assert_ne!(reply["isError"], true, "`impact` failed: {reply}");
        let answer: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().expect("text"))
                .expect("tool output is JSON");
        if answer.get("indexing").is_none() && answer.get("stale").is_none() {
            return answer;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the index was never ready: {answer}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

fn caller_names(answer: &Value) -> Vec<String> {
    answer["callers"]
        .as_array()
        .unwrap_or_else(|| panic!("no callers in {answer}"))
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect()
}

/// One command from a repository that was never indexed to an answer:
/// `serve` builds the index itself.
#[test]
fn serve_builds_the_index_when_there_is_none() {
    let repo = repo(STORE_REPO);
    assert!(!repo.path().join(".ariadne.db").exists());

    let mut server = McpServer::start(repo.path());
    server.initialize();
    let answer = impact_when_ready(&mut server, "get");
    assert_eq!(caller_names(&answer), ["direct"], "{answer}");
    assert!(
        repo.path().join(".ariadne.db").exists(),
        "serve should have written the index"
    );
}

/// `serve` watches the repository: an edit made while it runs shows up in
/// a later answer without anyone running `ariadne index`.
#[test]
fn serve_follows_an_edit_made_while_it_runs() {
    let repo = repo(STORE_REPO);
    let mut server = McpServer::start(repo.path());
    server.initialize();
    assert_eq!(
        caller_names(&impact_when_ready(&mut server, "get")),
        ["direct"]
    );

    let lib = repo.path().join("src/lib.rs");
    let mut source = fs::read_to_string(&lib).expect("read lib.rs");
    source.push_str("pub fn late(store: &Store) -> u32 { store.get() }\n");
    fs::write(&lib, source).expect("write lib.rs");

    let deadline = std::time::Instant::now() + REPLY_TIMEOUT;
    loop {
        let names = caller_names(&impact_when_ready(&mut server, "get"));
        if names == ["direct", "late"] {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the edit never reached the index: {names:?}"
        );
        thread::sleep(Duration::from_millis(200));
    }
}

/// `--no-watch` leaves the index to the catch-up at start and to answers
/// that meet a stale file; the server still starts and answers.
#[test]
fn serve_without_watching_still_answers() {
    let repo = repo(STORE_REPO);
    let mut server = McpServer::start_with(repo.path(), &["--no-watch"]);
    server.initialize();
    assert_eq!(
        caller_names(&impact_when_ready(&mut server, "get")),
        ["direct"]
    );
}

/// Run `ariadne` with a home directory of the test's own, so an installer
/// never reads or writes the real one.
fn run_at_home(dir: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .output()
        .expect("failed to run ariadne")
}

fn stdout_of(out: &Output) -> String {
    assert!(
        out.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// The pre-edit hook is written only when `--hook` asks for it.
#[test]
fn install_adds_the_hook_only_when_asked() {
    let repo = repo(STORE_REPO);
    let home = tempfile::tempdir().expect("home");
    let plain = stdout_of(&run_at_home(
        repo.path(),
        home.path(),
        &["install", "--dry-run", "--agent", "claude"],
    ));
    assert!(!plain.contains("settings.json"), "{plain}");
    assert!(plain.contains(".mcp.json"), "{plain}");
    let with = stdout_of(&run_at_home(
        repo.path(),
        home.path(),
        &["install", "--dry-run", "--agent", "claude", "--hook"],
    ));
    assert!(with.contains("settings.json"), "{with}");
    assert!(with.contains("ariadne hook pre-edit"), "{with}");
}

#[test]
fn install_dry_run_lists_the_files_and_writes_none() {
    let repo = repo(STORE_REPO);
    let home = tempfile::tempdir().expect("home");
    let out = run_at_home(
        repo.path(),
        home.path(),
        &[
            "install",
            "--dry-run",
            "--agent",
            "claude",
            "--agent",
            "cursor",
            "--agent",
            "codex",
        ],
    );
    let text = stdout_of(&out);
    assert!(text.contains("nothing is written"), "{text}");
    for file in [
        ".mcp.json",
        "CLAUDE.md",
        "AGENTS.md",
        "config.toml",
        ".ariadne.db",
    ] {
        assert!(
            text.contains(file),
            "`{file}` missing from the plan:\n{text}"
        );
    }
    let left: Vec<_> = fs::read_dir(repo.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(left, ["src"], "a dry run must leave the project as it was");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

/// The whole path a new user takes: one command in a repository that was
/// never indexed, then an agent that starts the server the way the
/// configuration file says and asks a structural question. No index step,
/// no file edited by hand.
#[test]
fn one_command_from_nothing_to_an_answer() {
    let repo = repo(STORE_REPO);
    let home = tempfile::tempdir().expect("home");

    let installed = stdout_of(&run_at_home(
        repo.path(),
        home.path(),
        &["install", "--agent", "claude"],
    ));
    assert!(installed.contains(".mcp.json"), "{installed}");

    // What Claude Code does with a project's `.mcp.json`.
    let config: Value = serde_json::from_str(
        &fs::read_to_string(repo.path().join(".mcp.json")).expect(".mcp.json written"),
    )
    .expect("valid JSON");
    let entry = &config["mcpServers"]["ariadne"];
    let mut command = Command::new(entry["command"].as_str().expect("command"));
    for arg in entry["args"].as_array().expect("args") {
        command.arg(arg.as_str().expect("string argument"));
    }
    // The client names the project; it need not start the server there.
    command
        .current_dir(home.path())
        .env("CLAUDE_PROJECT_DIR", repo.path());
    let mut server = McpServer::spawn(command);
    server.initialize();
    let answer = impact_when_ready(&mut server, "get");
    assert_eq!(caller_names(&answer), ["direct"], "{answer}");

    let instructions = fs::read_to_string(repo.path().join("CLAUDE.md")).expect("CLAUDE.md");
    assert!(instructions.contains("`impact`"), "{instructions}");
}

/// Without the index step the server builds the index itself, and
/// `uninstall` takes away what `install` wrote.
#[test]
fn install_without_index_then_uninstall() {
    let repo = repo(STORE_REPO);
    let home = tempfile::tempdir().expect("home");
    stdout_of(&run_at_home(
        repo.path(),
        home.path(),
        &["install", "--agent", "claude", "--no-index"],
    ));
    assert!(!repo.path().join(".ariadne.db").exists());

    let mut server = McpServer::start(repo.path());
    server.initialize();
    assert_eq!(
        caller_names(&impact_when_ready(&mut server, "get")),
        ["direct"]
    );
    drop(server);

    stdout_of(&run_at_home(repo.path(), home.path(), &["uninstall"]));
    assert!(!repo.path().join(".mcp.json").exists());
    assert!(!repo.path().join("CLAUDE.md").exists());
}

/// A hook is run by the agent: it prints one line of context, and never
/// fails the session, whatever state the repository is in.
#[test]
fn the_session_start_hook_says_what_the_session_has() {
    let repo = repo(STORE_REPO);
    let hook = |args: &[&str]| -> String {
        let out = Command::new(bin())
            .args(args)
            .current_dir(repo.path())
            .env_remove("CLAUDE_PROJECT_DIR")
            .output()
            .expect("failed to run ariadne");
        assert!(out.status.success(), "a hook must exit 0");
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    let before = hook(&["hook", "session-start"]);
    assert!(before.contains("`impact`"), "{before}");
    assert!(before.contains("built on the first question"), "{before}");
    assert_eq!(before.lines().count(), 1, "one line of context: {before}");
    assert!(
        !repo.path().join(".ariadne.db").exists(),
        "a hook does not build the index"
    );

    index(repo.path());
    let after = hook(&["hook", "session-start"]);
    assert!(after.contains("symbols in 1 file."), "{after}");

    // An event from a newer agent is not an error.
    assert_eq!(hook(&["hook", "some-future-event"]), "");
}

/// Commit everything in `dir` as the first commit of a new repository.
fn commit_all(dir: &Path) {
    let repo = git2::Repository::init(dir).expect("git init");
    let mut index = repo.index().expect("index");
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .expect("add");
    index.write().expect("write index");
    let tree = repo
        .find_tree(index.write_tree().expect("tree"))
        .expect("find tree");
    let who = git2::Signature::now("Test", "test@example.invalid").expect("signature");
    repo.commit(Some("HEAD"), &who, &who, "base", &tree, &[])
        .expect("commit");
}

/// `ariadne check --diff`: exit 0 and PASS for a harmless change, exit 1
/// and BLOCK for one that leaves a caller calling a function that is gone,
/// in each output format. Nothing is indexed beforehand.
#[test]
fn check_diff_gives_a_verdict_and_an_exit_code() {
    let repo = repo(&[
        ("lib.py", "def helper():\n    return 1\n"),
        (
            "app.py",
            "from lib import helper\n\n\ndef run():\n    return helper()\n",
        ),
    ]);
    commit_all(repo.path());

    // A change inside the function: PASS.
    fs::write(repo.path().join("lib.py"), "def helper():\n    return 2\n").expect("write");
    let out = run(
        repo.path(),
        &["check", "--diff", "HEAD", "--format", "json"],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("JSON report");
    assert_eq!(report["verdict"], "PASS");
    assert_eq!(report["touched"][0]["name"], "helper");
    assert_eq!(report["touched"][0]["callers_outside_change"], 1);

    // The function is removed and `app.py` still calls it: BLOCK.
    fs::write(repo.path().join("lib.py"), "def other():\n    return 2\n").expect("write");
    let out = run(
        repo.path(),
        &["check", "--diff", "HEAD", "--format", "json"],
    );
    assert_eq!(out.status.code(), Some(1), "BLOCK exits non-zero");
    let report: Value = serde_json::from_slice(&out.stdout).expect("JSON report");
    assert_eq!(report["verdict"], "BLOCK");
    assert_eq!(report["findings"][0]["rule"], "broken-callers");
    assert_eq!(report["findings"][0]["related"][0]["name"], "run");

    let out = run(repo.path(), &["check", "--format", "markdown"]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Ariadne check: BLOCK"), "{text}");
    assert!(text.contains("`helper`"), "{text}");

    let out = run(
        repo.path(),
        &["check", "--diff", "HEAD..HEAD", "--format", "sarif"],
    );
    assert_eq!(out.status.code(), Some(1));
    let sarif: Value = serde_json::from_slice(&out.stdout).expect("SARIF is JSON");
    assert_eq!(sarif["version"], "2.1.0");
    assert_eq!(sarif["runs"][0]["results"][0]["level"], "error");
}

/// WARN does not fail the command unless asked to.
#[test]
fn check_fails_on_warn_only_when_asked() {
    let repo = repo(&[
        ("lib.py", "def helper():\n    return 1\n"),
        (
            "app.py",
            "from lib import helper\n\n\ndef run():\n    return helper()\n",
        ),
    ]);
    commit_all(repo.path());
    fs::write(
        repo.path().join("lib.py"),
        "def helper(scale=1):\n    return scale\n",
    )
    .expect("write");

    let out = run(repo.path(), &["check", "--format", "json"]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("JSON report");
    assert_eq!(report["verdict"], "WARN", "{report}");
    assert_eq!(out.status.code(), Some(0));

    let out = run(
        repo.path(),
        &["check", "--fail-on", "warn", "--format", "json"],
    );
    assert_eq!(out.status.code(), Some(1));
}

/// The pre-edit hook, the way the agent runs it: the edit as JSON on stdin,
/// the project named in the environment, context for the model on stdout.
#[test]
fn the_pre_edit_hook_names_the_callers_of_what_an_edit_touches() {
    let repo = repo(STORE_REPO);
    index(repo.path());
    let hook = |input: &str| -> (Option<i32>, String) {
        let mut child = Command::new(bin())
            .args(["hook", "pre-edit"])
            // The agent need not run a hook in the project directory.
            .current_dir(std::env::temp_dir())
            .env("CLAUDE_PROJECT_DIR", repo.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to spawn ariadne");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write");
        let out = child.wait_with_output().expect("wait");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    };

    let edit = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "tool_input": {
            "file_path": repo.path().join("src/lib.rs"),
            "old_string": "pub fn get(&self) -> u32 { 1 }",
            "new_string": "pub fn get(&self, scale: u32) -> u32 { scale }",
        },
    });
    let (code, printed) = hook(&edit.to_string());
    assert_eq!(code, Some(0));
    let output: Value = serde_json::from_str(printed.trim()).expect("one JSON object");
    assert_eq!(output["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    let context = output["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("context for the model");
    assert!(context.contains("`get`"), "{context}");
    assert!(context.contains("direct (src/lib.rs:5)"), "{context}");

    // Nothing to say, or nothing it understands: silence, and still exit 0.
    assert_eq!(hook("not json"), (Some(0), String::new()));
    assert_eq!(hook(""), (Some(0), String::new()));
}

#[cfg(unix)]
#[test]
fn baseline_script_reports_edge_counts_for_the_built_binary() {
    // `bench/baseline.sh` builds the binary and calls this script; run the
    // script directly against the binary under test.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("python3")
        .arg(root.join("bench/baseline.py"))
        .args(["--binary", bin()])
        .arg("--target")
        .arg(fixtures_dir().join("rust_repo"))
        .args(["--runs", "1", "--calls", "2", "--repo-root"])
        .arg(&root)
        .output()
        .expect("python3 is needed for bench/baseline.py");
    assert!(
        out.status.success(),
        "bench/baseline.py failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("baseline output is JSON");
    assert!(report["call_sites"].as_u64().is_some_and(|n| n > 0));
    assert_eq!(
        report["tie_break_links"], 0,
        "no linked call may be chosen from several candidates"
    );
    assert!(report["mcp"]["tools"].as_u64().is_some_and(|n| n > 0));
    assert!(report["mcp"]["definition_bytes"]
        .as_u64()
        .is_some_and(|n| n > 0));
}

#[cfg(unix)]
#[test]
fn benchmark_scoring_checks_pass() {
    // The agent benchmark's report rests on its scoring, its statistics and
    // the readers that derive answer keys; they have their own checks.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("python3")
        .arg(root.join("bench/agent/test_harness.py"))
        .output()
        .expect("python3 is needed for bench/agent/test_harness.py");
    assert!(
        out.status.success(),
        "bench/agent/test_harness.py failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
