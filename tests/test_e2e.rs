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
        let mut child = Command::new(bin())
            .arg("serve")
            .current_dir(dir)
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
