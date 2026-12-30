//! G2 of `docs/acceptance-m1.md`: the same input through the App, the browser, the terminal and
//! MCP gives the same answers and the same files.
//!
//! Each way in gets the same HOME at the same path. The terminal and MCP are the real program;
//! the browser is what its bridge starts (`mcp --client web`; HTTP and the page are in
//! `apps/desktop/src/m1.real.test.tsx`); the App is what its two commands do with the service
//! (`api_call`, `api_confirm` in `src-tauri/src/main.rs`), without the window.
#![cfg(unix)]

#[path = "../../continuo-core/tests/m1/record.rs"]
#[allow(dead_code)]
mod record;

use continuo_core::v2::{
    contract::{
        catalog, owner::testing::approve, sha256_hex, Caller, Confirm, ConfirmationRequest,
        Decision, LegacyDirs, LocalConfirmer, LocalPaths, NodeState, Policy,
    },
    effective::held,
    service::{envelope, Service, ServiceEnv},
    writer::Writer,
};
use record::{changed, walk, Case, Tree};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

const LAYOUT: &str = r#"title = "Paper hall"

[skills]
install = "copy"

[[targets]]
id = "claude-code"
agent = "claude-code"
home = "~/.claude"
set = "work"

[[targets]]
id = "codex"
agent = "codex"
home = "~/.codex"

[[targets]]
id = "hermes"
agent = "hermes"
home = "~/.hermes"
"#;

const SCRIPT: &str = "#!/bin/sh\necho fold\n";

struct Lab {
    _tmp: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Lab {
    /// Three agents that read a library with two texts, one spare text and a skill.
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let lab = Self {
            home: root.join("home"),
            root,
            _tmp: tmp,
        };
        lab.put(".claude/CLAUDE.md", "# Paper rules\n\nKeep it short.\n");
        lab.put(".codex/AGENTS.md", "# Codex\n\nSmall diffs.\n");
        lab.put(".hermes/SOUL.md", "# Soul\n\nBe calm.\n");
        // Versions are read from what an installation leaves behind: no program is started.
        lab.put(
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
        lab.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        );
        lab.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
        lab.put(".continuo/sentinel.txt", "0.7 data\n");
        lab.cli("repo.init", &json!({"repo": "~/library", "device": "desk"}));
        for agent in ["claude-code", "codex", "hermes"] {
            let from =
                json!({"agent": agent, "root": format!("~/.{}", agent.trim_end_matches("-code"))});
            let mut from = from;
            let digest = lab.cli("import.preview", &from)["digest"].clone();
            from["preview"] = digest;
            lab.cli("import.commit", &from);
        }
        for (path, text) in [
            ("notes/guardrails.md", "Look before you fold.\n"),
            ("notes/catalog.md", "Number it, then shelve it.\n"),
            ("notes/spare.md", "Nowhere yet.\n"),
            (
                "skills/fold/SKILL.md",
                "---\nname: fold\ndescription: Fold a crane\n---\nFold once.\n",
            ),
            (
                "sets/common.toml",
                "title = \"Common\"\nalways = [\"guardrails\"]\nskills = [\"fold\"]\n",
            ),
            (
                "sets/work.toml",
                "title = \"Work\"\nalways = [\"catalog\"]\n",
            ),
            ("layouts/default.toml", LAYOUT),
        ] {
            lab.put(&format!("library/{path}"), text);
            lab.git("library", &["add", "--", path]);
        }
        lab.git("library", &["commit", "--quiet", "-m", "edit: reviewed"]);
        let head = lab.git("library", &["rev-parse", "HEAD"]);
        lab.git(
            ".config/continuo/staging",
            &["update-ref", "refs/heads/main", &head],
        );
        for target in ["claude-code", "codex", "hermes"] {
            let done = lab.terminal("local.apply", &json!({"target": target}));
            assert_eq!(done["ok"], true, "{done}");
        }
        lab
    }

    fn put(&self, path: &str, text: &str) {
        let path = self.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_ASKPASS", "/usr/bin/true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("CONTINUO_TEST_OWNER_AUTH", "pass")
            .current_dir(&self.root);
        command
    }

    fn git(&self, dir: &str, args: &[&str]) -> String {
        let settings = [
            "core.hooksPath=/dev/null",
            "core.autocrlf=false",
            "user.name=T",
            "user.email=t@example.invalid",
        ];
        let out = self
            .command("git")
            .current_dir(self.home.join(dir))
            .args(settings.iter().flat_map(|setting| ["-c", setting]))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn input(&self, params: &Value) -> PathBuf {
        let path = self.root.join("input.json");
        fs::write(&path, params.to_string()).unwrap();
        path
    }

    /// `continuo call` from a script: nobody there to confirm.
    fn script(&self, method: &str, params: &Value) -> Value {
        let out = self
            .command(env!("CARGO_BIN_EXE_continuo"))
            .args(["call", method, "--input"])
            .arg(self.input(params))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{method}: {out:?}"))
    }

    fn cli(&self, method: &str, params: &Value) -> Value {
        let answer = self.script(method, params);
        assert_eq!(answer["ok"], true, "{method}: {answer}");
        answer["data"].clone()
    }

    /// The same on a terminal of its own, where a person answers `y`.
    fn terminal(&self, method: &str, params: &Value) -> Value {
        const TERMINAL: &str = r#"
import os, pty, sys
out = os.dup(1)
pid, fd = pty.fork()
if pid == 0:
    os.dup2(out, 1)
    os.execv(sys.argv[1], sys.argv[1:])
os.write(fd, b"y\n")
while True:
    try: text = os.read(fd, 4096)
    except OSError: break
    if not text: break
os.waitpid(pid, 0)
"#;
        let out = self
            .command("python3")
            .args([
                "-c",
                TERMINAL,
                env!("CARGO_BIN_EXE_continuo"),
                "call",
                method,
                "--input",
            ])
            .arg(self.input(params))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{method}: {out:?}"))
    }

    fn app(&self, method: &str, params: &Value, person: Person) -> Value {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        let caller = Caller::app(Policy::FULL, Box::new(person));
        envelope(Service::new(env).call(&caller, method, params.clone()))
    }

    /// What the App shows before anybody agreed.
    fn shown(&self, method: &str, params: &Value) -> ConfirmationRequest {
        let person = Person::default();
        self.app(method, params, person.clone());
        let shown = person.shown.lock().unwrap().take();
        shown.expect("nothing was asked")
    }

    /// Every file of the agents, of the library and of the commit the library is at.
    fn files(&self) -> Tree {
        let mut tree = Tree::new();
        for place in [
            ".claude",
            ".claude.json",
            ".codex",
            ".agents",
            ".hermes",
            ".continuo",
        ] {
            walk(&self.home, &self.home.join(place), &mut tree);
        }
        for entry in fs::read_dir(self.home.join("library")).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() != ".git" {
                walk(&self.home, &entry.path(), &mut tree);
            }
        }
        let commit = self.git(
            ".config/continuo/staging",
            &["ls-tree", "-r", "--full-tree", "main"],
        );
        tree.insert("main".into(), record::Node::File(commit.into_bytes(), 0));
        tree
    }

    /// `files`, and everything Continuo keeps for itself.
    fn everything(&self) -> Tree {
        let mut tree = Tree::new();
        walk(&self.home, &self.home, &mut tree);
        // A refused call may make locks, and the copy a decision would serve from with the
        // writer's record of it. The copy is named by its content and read by nobody until then.
        tree.retain(|path, _| {
            let ours = |dir: &str| path.starts_with(&format!("~/.config/continuo/{dir}"));
            !path.ends_with(".lock") && !ours("out") && !ours("state/writer")
        });
        tree
    }

    fn assert_refused(&self, method: &str, before: &Tree) {
        let after = self.everything();
        let differences = changed(before, &after);
        if differences.is_empty() {
            return;
        }
        // Only sync.decide can stage this script ahead of the decision. Its
        // baseline now lives outside state/writer. Never ignore an existing file.
        assert_eq!(method, "sync.decide", "{differences:?}");
        let text = format!(
            "~/.config/continuo/state/texts/{}",
            sha256_hex(SCRIPT.as_bytes())
        );
        assert_eq!(differences, [text.as_str()]);
        assert!(!before.contains_key(&text));
        assert!(
            matches!(&after[&text], record::Node::File(bytes, 0o600) if bytes == SCRIPT.as_bytes())
        );

        let paths = LocalPaths::for_home(&self.home);
        let writer = Writer::new(&paths);
        let receipts = writer.receipts().unwrap();
        let held_script = receipts.iter().any(|r| {
            r.entries.iter().any(|e| {
                held::entry_of(&paths, &e.path).as_deref() == Some("skills/fold")
                    && e.path.ends_with("bin/fold.sh")
                    && matches!(writer.baseline(&r.id, &e.path).unwrap(),
                        Some(NodeState::File { content, .. }) if content == SCRIPT.as_bytes())
            })
        });
        assert!(held_script, "only the held copy may have a new baseline");
    }
}

/// The App's two confirmers: `Present` shows the request and declines, `Native` approves the
/// request the person was shown.
#[derive(Clone, Default)]
struct Person {
    expected: Option<String>,
    shown: Arc<Mutex<Option<ConfirmationRequest>>>,
}

impl LocalConfirmer for Person {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        *self.shown.lock().unwrap() = Some(request.clone());
        match &self.expected {
            None => Decision::Decline,
            Some(binding) if *binding == request.binding => approve(request),
            Some(_) => Decision::Stale,
        }
    }
}

/// `continuo mcp` with every permission a person can give it.
struct Session {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    id: u64,
}

impl Session {
    fn new(lab: &Lab, web: bool) -> Self {
        let client: &[&str] = if web { &["--client", "web"] } else { &[] };
        let mut child = lab
            .command(env!("CARGO_BIN_EXE_continuo"))
            .arg("mcp")
            .args(client)
            .args(["--allow-writes", "--allow-network", "--allow-admin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut session = Self {
            to: child.stdin.take().unwrap(),
            from: BufReader::new(child.stdout.take().unwrap()),
            child,
            id: 0,
        };
        session.request(
            "initialize",
            json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
        );
        writeln!(
            session.to,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        session
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let request = json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params});
        writeln!(self.to, "{request}").unwrap();
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.id, "{reply}");
        reply["result"].clone()
    }

    fn call(&mut self, method: &str, params: &Value) -> Value {
        let name = format!("continuo_{}", method.replace('.', "_"));
        let result = self.request("tools/call", json!({"name": name, "arguments": params}));
        result["structuredContent"].clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    App,
    Web,
    Terminal,
    Mcp,
}

/// One way in, and everything it answered.
struct Entry<'a> {
    way: Way,
    lab: &'a Lab,
    session: Option<Session>,
    answers: Vec<(String, Value)>,
}

impl Entry<'_> {
    fn answer(&mut self, method: &str, params: &Value) -> Value {
        match self.way {
            Way::App => self.lab.app(method, params, Person::default()),
            Way::Terminal => self.lab.script(method, params),
            Way::Web | Way::Mcp => self.session.as_mut().unwrap().call(method, params),
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let mut answer = self.answer(method, &params);
        assert!(!answer.is_null(), "{method} has no answer");
        // How long ago the oldest unpublished commit was: it depends on when one asks.
        if let Some(waited) = answer.pointer_mut("/data/backlog_seconds") {
            assert!(waited.is_u64(), "{waited}");
            *waited = json!("seconds");
        }
        self.answers.push((method.to_owned(), answer.clone()));
        answer["data"].clone()
    }

    /// Something a person at this machine has to confirm. In a terminal and in the App they do;
    /// the browser and MCP are told so and change nothing, and the person then does it in the
    /// App, the way the page says.
    fn confirm(&mut self, method: &str, params: Value) {
        let before = self.lab.everything();
        let answer = match self.way {
            Way::App => {
                // What `api_call` makes of the declined request. What always asks refuses the
                // others before it prepares anything, so they only learn which operation it is.
                let shown = self.lab.shown(method, &params).fields();
                let op = catalog().iter().find(|op| op.method == method).unwrap();
                let details = match op.confirm {
                    Confirm::Always => json!({"method": shown["method"]}),
                    _ => shown,
                };
                json!({"ok": false, "error": {
                    "code": "needs_local_confirmation", "details": details,
                }})
            }
            Way::Terminal | Way::Web | Way::Mcp => self.answer(method, &params),
        };
        assert_eq!(
            answer["error"]["code"], "needs_local_confirmation",
            "{answer}"
        );
        self.lab.assert_refused(method, &before);
        self.answers.push((
            format!("{method}: what is asked"),
            answer["error"]["details"].clone(),
        ));
        let done = match self.way {
            Way::Terminal => self.lab.terminal(method, &params),
            _ => {
                let person = Person {
                    expected: Some(self.lab.shown(method, &params).binding),
                    ..Person::default()
                };
                self.lab.app(method, &params, person)
            }
        };
        assert_eq!(done["ok"], true, "{method}: {done}");
        self.answers.push((format!("{method}: confirmed"), done));
    }
}

/// Commits, receipts and times differ from run to run once something was written. Each is
/// replaced by the place where this entry first saw it, so what refers to what still counts.
fn canonical(answers: &[(String, Value)]) -> Vec<(String, Value)> {
    fn volatile(word: &str) -> bool {
        let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
        matches!(word.len(), 40 | 64) && hex(word)
            || word.len() == 36 && hex(&word.replace('-', "")) && word.matches('-').count() == 4
            // The short code of a confirmation, from its binding.
            || word.len() == 9 && word.find('-') == Some(4) && hex(&word.replacen('-', "", 1))
    }
    fn visit(value: &mut Value, seen: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                let old = std::mem::take(map);
                for (key, mut value) in old {
                    let mut name = Value::String(key);
                    visit(&mut name, seen);
                    visit(&mut value, seen);
                    map.insert(name.as_str().unwrap().to_owned(), value);
                }
            }
            Value::Array(list) => list.iter_mut().for_each(|v| visit(v, seen)),
            Value::Number(n) if n.as_u64().is_some_and(|n| n > 1_700_000_000) => {
                *value = json!("a time")
            }
            Value::String(text) => {
                let parts: Vec<&str> = text
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .filter(|word| volatile(word))
                    .collect();
                let mut new = text.clone();
                for word in parts {
                    let at = seen.iter().position(|s| s == word).unwrap_or_else(|| {
                        seen.push(word.to_owned());
                        seen.len() - 1
                    });
                    new = new.replace(word, &format!("#{at}"));
                }
                *text = new;
            }
            _ => {}
        }
    }
    let mut seen = Vec::new();
    answers
        .iter()
        .cloned()
        .map(|(step, mut answer)| {
            visit(&mut answer, &mut seen);
            (step, answer)
        })
        .collect()
}

/// What a person does on an ordinary day, and what goes wrong on it.
fn day(entry: &mut Entry) -> usize {
    let note = json!({"kind": "note", "id": "guardrails"});
    for method in [
        "system.describe",
        "adapter.list",
        "library.list",
        "layout.list",
        "local.status",
        "local.receipts",
        "sync.status",
        "sync.held",
        "secret.list",
    ] {
        entry.call(method, json!({}));
    }
    entry.call("local.plan", json!({"target": "codex"}));
    let read = entry.call("library.read", note.clone());
    entry.call("library.read", json!({"kind": "note", "id": "nowhere"}));
    entry.call("library.read", json!({"kind": "note"}));
    let mut edit = note.clone();
    edit["content"] = json!("Look twice before you fold.\n");
    edit["expected"] = read["version"].clone();
    let mut preview = edit.clone();
    preview["action"] = json!("write");
    entry.call("library.preview", preview);
    // Up to here nothing was written: the answers have to be equal to the last byte.
    let untouched = entry.answers.len();

    entry.call("library.write", edit.clone());
    // The version is an old one now.
    entry.call("library.write", edit);
    for target in ["claude-code", "codex", "hermes"] {
        entry.call("local.apply", json!({"target": target}));
    }
    // A script: the library takes it when the person says so, and each agent waits for them.
    let skill = entry.call("library.read", json!({"kind": "skill", "id": "fold"}));
    entry.confirm(
        "library.write",
        json!({"kind": "skill", "id": "fold", "path": "bin/fold.sh", "executable": true,
            "content": SCRIPT, "expected": skill["version"]}),
    );
    let held = entry.call("sync.held", json!({}));
    for held in held["held"].as_array().unwrap() {
        entry.confirm(
            "sync.decide",
            json!({"item": held["item"], "decision": "accept"}),
        );
    }
    for (method, id, more) in [
        (
            "library.rename_id",
            "catalog",
            json!({"new_id": "shelving"}),
        ),
        ("library.delete", "spare", json!({})),
    ] {
        let mut params = json!({"kind": "note", "id": id});
        let version = entry.call("library.read", params.clone())["version"].clone();
        params["expected"] = version;
        let more = more.as_object().unwrap().clone();
        params.as_object_mut().unwrap().extend(more);
        entry.confirm(method, params);
    }
    for method in [
        "library.list",
        "local.status",
        "local.receipts",
        "sync.status",
    ] {
        entry.call(method, json!({}));
    }
    untouched
}

#[test]
fn every_way_in_gives_the_same_answers_and_the_same_files() {
    let mut case = Case::new("G2");
    let lab = Lab::new();
    let base = lab.root.join("base");
    fs::rename(&lab.home, &base).unwrap();
    let run = |way: Way| {
        let _ = fs::remove_dir_all(&lab.home);
        let copied = Command::new("cp")
            .arg("-Rp")
            .args([&base, &lab.home])
            .status();
        assert!(copied.unwrap().success());
        let mut entry = Entry {
            way,
            lab: &lab,
            session: matches!(way, Way::Web | Way::Mcp)
                .then(|| Session::new(&lab, way == Way::Web)),
            answers: Vec::new(),
        };
        let untouched = day(&mut entry);
        (entry.answers, untouched, lab.files())
    };
    let (told, untouched, files) = run(Way::Terminal);
    let expected = canonical(&told);
    for (name, way) in [("App", Way::App), ("Web", Way::Web), ("MCP", Way::Mcp)] {
        let (answers, _, found) = run(way);
        let equal = |(step, _): &(String, Value)| step.clone();
        assert_eq!(
            answers.iter().map(equal).collect::<Vec<_>>(),
            told.iter().map(equal).collect::<Vec<_>>()
        );
        for n in 0..untouched {
            case.fact(
                &format!("{name}: {}", told[n].0),
                told[n].1.clone(),
                answers[n].1.clone(),
            );
        }
        for (n, (step, answer)) in canonical(&answers).into_iter().enumerate().skip(untouched) {
            case.fact(&format!("{name}: {step}"), expected[n].1.clone(), answer);
        }
        case.tree(&format!("{name}: every file"), &files, &found);
    }
    assert!(Path::new(&lab.home).join(".continuo/sentinel.txt").exists());
}
