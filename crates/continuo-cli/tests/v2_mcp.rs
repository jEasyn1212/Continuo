//! D1 · `continuo mcp`: the v2 MCP server over stdio.
//!
//! Every run uses a temporary HOME with a fictional Claude Code configuration and a 0.7
//! sentinel that must stay untouched. Asserted here: stdout carries only JSON-RPC, MCP is
//! read-only unless each capability is allowed, nothing reachable through MCP can confirm,
//! frames over 1 MiB are refused without ending the session, and a cancelled call stops
//! (also while blocked in Git) and is never answered.
#![cfg(unix)]

use serde_json::{json, Value};
use std::{
    ffi::CString,
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{channel, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(30);

struct Lab {
    tmp: TempDir,
    home: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        // What npm leaves: the version without starting a program.
        let package = home.join(".local/lib/node_modules/@anthropic-ai/claude-code");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        )
        .unwrap();
        fs::write(
            home.join(".claude/CLAUDE.md"),
            b"# Paper rules\n\nKeep it short.\n",
        )
        .unwrap();
        fs::create_dir_all(home.join(".continuo")).unwrap();
        fs::write(home.join(".continuo/sentinel.txt"), b"0.7 data\n").unwrap();
        Self { tmp, home }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_continuo"));
        cmd.env_clear()
            .env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_ASKPASS", "/usr/bin/true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(self.tmp.path())
            .args(args);
        cmd
    }

    fn cli(&self, args: &[&str]) -> Value {
        let out = self.command(args).stdin(Stdio::null()).output().unwrap();
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["ok"], true, "{args:?}: {envelope}");
        envelope["data"].clone()
    }

    /// A library with the Claude Code instructions imported, through the batch CLI.
    fn imported(&self) {
        self.cli(&["init", "--repo", "~/library", "--device", "paper-desk"]);
        let import = ["import", "--agent", "claude-code", "--root", "~/.claude"];
        let digest = self.cli(&[&import[..], &["--preview"]].concat())["digest"]
            .as_str()
            .unwrap()
            .to_owned();
        self.cli(&[&import[..], &["--digest", &digest]].concat());
    }

    fn staging(&self) -> PathBuf {
        self.home.join(".config/continuo/staging")
    }

    fn sentinel_intact(&self) {
        assert_eq!(
            fs::read(self.home.join(".continuo/sentinel.txt")).unwrap(),
            b"0.7 data\n"
        );
    }

    fn mcp(&self, flags: &[&str]) -> Session {
        let mut child = self
            .command(&[&["mcp"][..], flags].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        Session {
            child,
            stdin,
            lines: rx,
            seen: Vec::new(),
        }
    }
}

struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    /// Every stdout line so far, each checked to be one JSON-RPC 2.0 message.
    seen: Vec<Value>,
}

impl Session {
    fn send(&mut self, message: &Value) {
        self.raw(format!("{message}\n").as_bytes());
    }

    fn raw(&mut self, bytes: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    fn next(&mut self, timeout: Duration) -> Option<Value> {
        match self.lines.recv_timeout(timeout) {
            Ok(line) => {
                let message: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|_| panic!("stdout carries a non-JSON line: {line}"));
                assert_eq!(message["jsonrpc"], "2.0", "{message}");
                self.seen.push(message.clone());
                Some(message)
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    /// The response to request `id`; other messages are kept in `seen`.
    fn response(&mut self, id: Value) -> Value {
        let deadline = Instant::now() + WAIT;
        if let Some(found) = self.seen.iter().find(|m| m["id"] == id) {
            return found.clone();
        }
        while Instant::now() < deadline {
            if let Some(message) = self.next(deadline - Instant::now()) {
                if message["id"] == id {
                    return message;
                }
            }
        }
        panic!("no response to {id}");
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.response(json!(id))
    }

    fn initialize(&mut self) {
        let init = self.request(
            1,
            "initialize",
            json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    }

    fn tool(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        self.request(
            id,
            "tools/call",
            json!({"name": name, "arguments": arguments}),
        )
    }

    fn tools(&mut self, id: u64) -> Vec<String> {
        self.request(id, "tools/list", json!({}))["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Close stdin and wait for the server to exit; returns what it wrote to stderr.
    fn finish(mut self) -> String {
        drop(self.stdin.take());
        let deadline = Instant::now() + WAIT;
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the MCP server did not exit");
            thread::sleep(Duration::from_millis(20));
        }
        while self.next(Duration::from_millis(200)).is_some() {}
        let mut stderr = String::new();
        use std::io::Read;
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        stderr
    }
}

fn mkfifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: mkfifo only creates the named node.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "mkfifo");
}

#[test]
fn mcp_is_read_only_by_default_and_never_confirms() {
    let lab = Lab::new();
    let mut session = lab.mcp(&[]);
    // Nothing but initialize and ping before the handshake completes.
    let early = session.request(9, "tools/list", json!({}));
    assert_eq!(early["error"]["code"], -32002);
    session.initialize();
    let tools = session.tools(2);
    assert!(tools.contains(&"continuo_system_describe".to_owned()));
    assert!(tools.contains(&"continuo_layout_list".to_owned()));
    for hidden in [
        "continuo_local_apply",
        "continuo_local_status",
        "continuo_sync_run",
    ] {
        assert!(
            !tools.contains(&hidden.to_owned()),
            "{hidden} without opt-in"
        );
    }
    let denied = session.tool(3, "continuo_local_apply", json!({}));
    assert_eq!(denied["error"]["code"], -32602);
    let version = session.tool(4, "continuo_system_version", json!({}));
    assert_eq!(version["result"]["isError"], false);
    assert_eq!(
        version["result"]["structuredContent"]["data"]["api_version"],
        "2"
    );
    let stderr = session.finish();
    assert!(!stderr.contains("panicked"), "{stderr}");

    // Every capability allowed: still nothing can be approved from MCP.
    let mut session = lab.mcp(&["--allow-writes", "--allow-network", "--allow-admin"]);
    session.initialize();
    let tools = session.tools(2);
    assert!(tools.contains(&"continuo_secret_grant".to_owned()));
    for (id, name, arguments) in [
        (
            3,
            "continuo_secret_grant",
            json!({"id": "paper", "target": "claude-code"}),
        ),
        (
            4,
            "continuo_local_reclaim",
            json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": "reclaim"}),
        ),
        (5, "continuo_recovery_create", json!({})),
    ] {
        let reply = session.tool(id, name, arguments);
        assert_eq!(reply["result"]["isError"], true, "{name}");
        assert_eq!(
            reply["result"]["structuredContent"]["error"]["code"], "needs_local_confirmation",
            "{name}: {reply}"
        );
    }
    let smuggled = session.tool(
        6,
        "continuo_local_apply",
        json!({"plan": "0".repeat(64), "confirmed": true}),
    );
    assert_eq!(
        smuggled["result"]["structuredContent"]["error"]["code"],
        "invalid_params"
    );
    session.finish();
    assert!(!lab.home.join(".config").exists(), "nothing was created");
    lab.sentinel_intact();
}

#[test]
fn oversized_frames_and_bad_json_do_not_end_the_session() {
    let lab = Lab::new();
    let mut session = lab.mcp(&[]);
    session.initialize();
    let mut big =
        b"{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"ping\",\"params\":{\"pad\":\"".to_vec();
    big.extend(std::iter::repeat_n(b'x', 1024 * 1024 + 16));
    big.extend_from_slice(b"\"}}\n");
    session.raw(&big);
    let refused = session.next(WAIT).unwrap();
    assert_eq!(refused["error"]["code"], -32700);
    assert_eq!(refused["id"], Value::Null);
    session.raw(b"{not json\n");
    assert_eq!(session.next(WAIT).unwrap()["error"]["code"], -32700);
    assert_eq!(session.request(6, "ping", json!({}))["result"], json!({}));
    session.finish();
}

#[test]
fn a_cancelled_call_stops_inside_git_and_gets_no_response() {
    let lab = Lab::new();
    lab.imported();
    // Any Git process that resolves `main` now blocks on the FIFO until it is stopped.
    let main = lab.staging().join("refs/heads/main");
    assert!(main.is_file(), "the staging ref is a loose file");
    let saved = fs::read(&main).unwrap();
    fs::remove_file(&main).unwrap();
    mkfifo(&main);

    let mut session = lab.mcp(&["--allow-admin"]);
    session.initialize();
    session.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "continuo_local_plan", "arguments": {}}}));
    // The worker is blocked in Git; the reader still answers.
    thread::sleep(Duration::from_millis(400));
    assert_eq!(session.request(8, "ping", json!({}))["result"], json!({}));
    let started = Instant::now();
    session.send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 7, "reason": "test"}}));
    let stderr = session.finish();
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the blocked call ended because it was cancelled"
    );
    assert!(!stderr.contains("panicked"), "{stderr}");
    fs::remove_file(&main).unwrap();
    fs::write(&main, saved).unwrap();

    // A cancelled request is never answered; a finished one is unaffected by a late cancel.
    let mut session = lab.mcp(&["--allow-admin"]);
    session.initialize();
    let plan = session.tool(9, "continuo_local_plan", json!({}));
    assert_eq!(plan["result"]["isError"], false, "{plan}");
    session.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 9}}),
    );
    assert_eq!(session.request(10, "ping", json!({}))["result"], json!({}));
    let seen = session.seen.clone();
    session.finish();
    assert_eq!(seen.iter().filter(|m| m["id"] == 9).count(), 1);
    lab.sentinel_intact();
}

#[test]
fn a_cancelled_request_is_not_answered() {
    let lab = Lab::new();
    lab.imported();
    let main = lab.staging().join("refs/heads/main");
    let saved = fs::read(&main).unwrap();
    fs::remove_file(&main).unwrap();
    mkfifo(&main);
    let mut session = lab.mcp(&["--allow-admin"]);
    session.initialize();
    session.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "continuo_local_plan", "arguments": {}}}));
    thread::sleep(Duration::from_millis(400));
    session.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 7}}),
    );
    assert_eq!(session.request(8, "ping", json!({}))["result"], json!({}));
    let seen_before_exit = {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            session.next(Duration::from_millis(100));
        }
        session.seen.clone()
    };
    session.finish();
    assert!(
        !seen_before_exit.iter().any(|m| m["id"] == 7),
        "cancelled request 7 was answered: {seen_before_exit:?}"
    );
    fs::remove_file(&main).unwrap();
    fs::write(&main, saved).unwrap();
}
