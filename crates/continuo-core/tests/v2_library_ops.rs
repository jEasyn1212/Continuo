//! `library.*` and `adapter.list` (docs/m1-interfaces.md §12.14): the Library page reads every
//! entry from `main`, previews what an edit does to this machine, and commits it bound to that
//! preview; the C4 round then applies plain text and freezes the rest.
//!
//! Every test uses a temporary HOME with a fictional Claude Code configuration and a 0.7
//! sentinel that must stay untouched.
#![cfg(unix)]

mod codex_landings;
mod grades;
mod layout_vars;
mod writings;
use continuo_core::{
    v2::{
        contract::{Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy},
        service::{Service, ServiceEnv},
    },
    Error,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

const ORIGINAL: &[u8] = b"# Paper rules\n\nWrite the test first.\n";
const RULES: &str = "claude-code-instructions";
const FOLD: &str = "---\nname: fold\ndescription: Folds paper along a line.\n---\n\nFold once.\n";
const PRESS: &str = "transport = \"http\"\nurl = \"https://press.paper.invalid/mcp\"\n";

#[derive(Default)]
struct Approve(Mutex<Vec<ConfirmationRequest>>);

struct Shared(Arc<Approve>);

impl LocalConfirmer for Shared {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.0 .0.lock().unwrap().push(request.clone());
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

struct Lab {
    _tmp: TempDir,
    home: PathBuf,
    service: Service,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.autocrlf=false",
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.invalid",
        ])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Every file under `root` with its bytes, except `skip`.
fn snapshot(root: &Path, skip: &[&str]) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(root).unwrap().to_owned();
            if skip.iter().any(|s| rel.starts_with(s)) {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file() {
                out.push((rel, fs::read(path).unwrap()));
            }
        }
    }
    out.sort();
    out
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
        fs::write(home.join(".claude/CLAUDE.md"), ORIGINAL).unwrap();
        fs::create_dir_all(home.join(".continuo")).unwrap();
        fs::write(home.join(".continuo/sentinel.txt"), b"0.7 data\n").unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        Self {
            _tmp: tmp,
            home,
            service: Service::new(env),
        }
    }

    /// A machine that imported its Claude Code instructions and applied them once.
    fn live() -> Self {
        let lab = Self::imported();
        lab.apply();
        lab
    }

    /// The same machine right after the import: nothing was written to a native file yet.
    fn imported() -> Self {
        let lab = Self::new();
        lab.ok(
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk"}),
        );
        let source = json!({"agent": "claude-code", "root": "~/.claude"});
        let preview = lab.ok("import.preview", source.clone());
        let mut commit = source;
        commit["preview"] = preview["digest"].clone();
        done(grades::check("import.commit", || {
            lab.confirmed("import.commit", commit)
        }));
        lab
    }

    fn apply(&self) {
        let plan = self.ok("local.plan", json!({}));
        let (result, _) = self.confirmed("local.apply", json!({"plan": plan["binding"]}));
        result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    }

    fn batch(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.service
            .call(&Caller::cli_batch(Policy::FULL), method, params)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.batch(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn fail(&self, method: &str, params: Value, code: &str) -> Error {
        let e = self.batch(method, params).unwrap_err();
        assert_eq!(e.code, code, "{method}: {e} {:?}", e.details);
        e
    }

    fn confirmed(
        &self,
        method: &str,
        params: Value,
    ) -> (Result<Value, Error>, Vec<ConfirmationRequest>) {
        grades::nobody_else(|caller| self.service.call(caller, method, params.clone()));
        let approve = Arc::new(Approve::default());
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Shared(approve.clone())));
        let result = self.service.call(&caller, method, params);
        let shown = approve.0.lock().unwrap().clone();
        (result, shown)
    }

    fn library(&self) -> PathBuf {
        self.home.join("library")
    }

    fn staging(&self) -> PathBuf {
        self.home.join(".config/continuo/staging")
    }

    fn head(&self) -> String {
        git(&self.staging(), &["rev-parse", "main"])
    }

    fn at_main(&self, path: &str) -> String {
        git(&self.staging(), &["show", &format!("main:{path}")])
    }

    fn claude_md(&self) -> String {
        fs::read_to_string(self.home.join(".claude/CLAUDE.md")).unwrap()
    }

    /// Reviewed files in one commit, as a later sync would land them (`true` = executable). The
    /// checkout goes along, unless this machine keeps it behind.
    fn reviewed(&self, files: &[(&str, &[u8], bool)]) -> String {
        let library = self.library();
        if git(&library, &["rev-parse", "HEAD"]) != self.head() {
            return self.landed(files);
        }
        self.committed(&library, files)
    }

    /// The same commit as another device sends it: the checkout is left to the next round.
    fn landed(&self, files: &[(&str, &[u8], bool)]) -> String {
        let desk = self._tmp.path().join("desk");
        let at = desk.to_str().unwrap();
        let staging = self.staging();
        git(
            &staging,
            &["worktree", "add", "--quiet", "--detach", at, "main"],
        );
        let head = self.committed(&desk, files);
        git(&staging, &["worktree", "remove", "--force", at]);
        // As receiving it does: the round is to go on from there.
        git(&staging, &["update-ref", "refs/continuo/reviewed", &head]);
        head
    }

    fn committed(&self, checkout: &Path, files: &[(&str, &[u8], bool)]) -> String {
        use std::os::unix::fs::PermissionsExt;
        for (path, bytes, executable) in files {
            let file = checkout.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, bytes).unwrap();
            let mode = if *executable { 0o755 } else { 0o644 };
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
        }
        let mut add = vec!["add", "--"];
        add.extend(files.iter().map(|(path, ..)| *path));
        git(checkout, &add);
        git(checkout, &["commit", "--quiet", "-m", "edit: reviewed"]);
        let head = git(checkout, &["rev-parse", "HEAD"]);
        git(&self.staging(), &["update-ref", "refs/heads/main", &head]);
        head
    }

    fn read(&self, kind: &str, id: &str) -> Value {
        self.ok("library.read", json!({"kind": kind, "id": id}))
    }

    /// Previews an edit and returns the call that carries it out, bound to that preview.
    fn previewed(&self, action: &str, mut params: Value) -> (Value, Value) {
        params["action"] = json!(action);
        let preview = self.ok("library.preview", params.clone());
        let edit = params.as_object_mut().unwrap();
        edit.remove("action");
        edit.insert("plan".into(), preview["plan"].clone());
        if !preview["version"].is_null() {
            edit.insert("expected".into(), preview["version"].clone());
        }
        (preview, params)
    }

    /// Accepts the only frozen entry and returns its apply record.
    fn accept(&self) -> Value {
        let held = self.ok("sync.held", json!({}))["held"].clone();
        assert_eq!(held.as_array().unwrap().len(), 1, "{held}");
        let decision = json!({"item": held[0]["item"], "decision": "accept"});
        done(self.confirmed("sync.decide", decision))["record"].clone()
    }

    fn sentinel_intact(&self) {
        assert_eq!(
            fs::read(self.home.join(".continuo/sentinel.txt")).unwrap(),
            b"0.7 data\n"
        );
    }
}

/// The result of a call that was confirmed on this machine.
fn done((result, _): (Result<Value, Error>, Vec<ConfirmationRequest>)) -> Value {
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details))
}

fn entry<'a>(list: &'a Value, kind: &str, id: &str) -> &'a Value {
    list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == kind && e["id"] == id)
        .unwrap_or_else(|| panic!("no {kind} {id} in {list}"))
}

fn sample(path: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/format-v1/sample-repo")
            .join(path),
    )
    .unwrap()
}

#[test]
fn the_list_has_every_entry_with_where_it_is_used() {
    let lab = Lab::live();
    let common = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let common = format!("{common}skills = [\"fold\"]\n");
    lab.reviewed(&[
        ("notes/unused.md", b"---\ntitle: Spare sheet\ndescription: Kept for later.\n---\nNothing uses this.\n", false),
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        ("skills.d/fold.toml", b"requires = [\"swatches\"]\n", false),
        ("vendor/swatches/lock.toml", &sample("vendor/swatches/lock.toml"), false),
        ("vendor/swatches/default/SKILL.md", &sample("vendor/swatches/default/SKILL.md"), false),
        ("vendor/swatches/default/references/pairs.md", &sample("vendor/swatches/default/references/pairs.md"), false),
        ("mcp/press.toml", format!("description = \"Print queue\"\n{PRESS}").as_bytes(), false),
        ("sets/work.toml", b"title = \"Work desk\"\nmcp = [\"press\"]\nmanual = [\"unused\"]\n", false),
        ("sets/common.toml", common.as_bytes(), false),
        ("layouts/travel.toml", b"title = \"Travel\"\n\n[[targets]]\nid = \"trip\"\nagent = \"claude-code\"\nhome = \"~/trip\"\nset = \"work\"\n", false),
    ]);
    let before = snapshot(&lab.home, &[]);
    let list = lab.ok("library.list", json!({}));
    assert_eq!(list["head"], lab.head().as_str());

    let note = entry(&list, "note", "unused");
    assert_eq!(note["title"], "Spare sheet");
    assert_eq!(note["description"], "Kept for later.");
    assert_eq!(note["sets"], json!([{"id": "work", "use": "manual"}]));
    assert_eq!(note["layouts"], json!(["travel"]));
    let rules = entry(&list, "note", RULES);
    assert_eq!(rules["sets"], json!([{"id": "common", "use": "always"}]));
    assert_eq!(
        rules["layouts"],
        json!(["default", "travel"]),
        "the common set reaches every layout"
    );
    let fold = entry(&list, "skill", "fold");
    assert_eq!(
        (&fold["title"], &fold["vendor"]),
        (&json!("fold"), &json!(false))
    );
    // Installed with `fold`, although no set names it.
    let vendor = entry(&list, "skill", "swatches");
    assert_eq!(vendor["vendor"], true);
    assert_eq!(vendor["encrypted"], false);
    assert_eq!(vendor["sets"], json!([]));
    assert_eq!(vendor["required_by"], json!(["fold"]));
    assert_eq!(vendor["layouts"], json!(["default", "travel"]));
    let mcp = entry(&list, "mcp", "press");
    assert_eq!(mcp["title"], "press");
    assert_eq!(mcp["description"], "Print queue");
    assert_eq!(entry(&list, "set", "work")["title"], "Work desk");
    assert_eq!(entry(&list, "set", "common")["common"], true);
    assert_eq!(entry(&list, "layout", "travel")["title"], "Travel");

    let only = lab.ok("library.list", json!({"kind": "skill"}));
    assert_eq!(only["entries"].as_array().unwrap().len(), 2, "{only}");

    // One entry, with what a page needs to edit it.
    let read = lab.read("note", "unused");
    assert_eq!(read["version"], note["version"]);
    assert!(read["content"]
        .as_str()
        .unwrap()
        .contains("Nothing uses this."));
    assert_eq!(read["fields"]["title"], "Spare sheet");
    assert_eq!(read["path"], "notes/unused.md");
    let set = lab.read("set", "work");
    assert_eq!(set["fields"]["mcp"], json!(["press"]), "{set}");
    let skill = lab.read("skill", "swatches");
    assert_eq!(skill["path"], "vendor/swatches/default/SKILL.md");
    assert_eq!(skill["files"].as_array().unwrap().len(), 2, "{skill}");
    let file = lab.ok(
        "library.read",
        json!({"kind": "skill", "id": "swatches", "path": "default/references/pairs.md"}),
    );
    assert_eq!(
        file["content"].as_str().unwrap().as_bytes(),
        sample("vendor/swatches/default/references/pairs.md")
    );
    lab.fail(
        "library.read",
        json!({"kind": "skill", "id": "swatches", "path": "../lock.toml"}),
        "not_found",
    );
    // Every file of a third-party skill is the locked one.
    for (action, mut edit) in [
        (
            "write",
            json!({"path": "default/SKILL.md", "content": FOLD}),
        ),
        ("write", json!({"path": "default/run.sh", "content": "x\n"})),
        (
            "write",
            json!({"from": "default/references/pairs.md", "path": "x.md", "content": "x\n"}),
        ),
        ("delete", json!({"path": "default/references/pairs.md"})),
    ] {
        edit["kind"] = json!("skill");
        edit["id"] = json!("swatches");
        edit["expected"] = skill["version"].clone();
        lab.fail(&format!("library.{action}"), edit.clone(), "blocked");
        edit["action"] = json!(action);
        lab.fail("library.preview", edit, "blocked");
    }
    lab.fail(
        "library.read",
        json!({"kind": "note", "id": "nowhere"}),
        "not_found",
    );

    // Reading is what the default MCP policy allows; the preview shows native files, so it is
    // not.
    let mcp = Caller::mcp(Policy::READ_ONLY);
    lab.service.call(&mcp, "library.list", json!({})).unwrap();
    let e = lab
        .service
        .call(
            &mcp,
            "library.preview",
            json!({"action": "delete", "kind": "note", "id": "unused"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "permission_denied");
    assert_eq!(snapshot(&lab.home, &[]), before, "reads write nothing");
}

#[test]
fn plain_text_is_previewed_written_applied_and_undone() {
    let lab = Lab::live();
    let read = lab.read("note", RULES);
    let old = read["content"].as_str().unwrap().to_owned();
    let new = format!("{old}Fold before you cut.\n");
    let native = lab.claude_md();
    let files = snapshot(&lab.home, &[]);
    let edit = json!({"kind": "note", "id": RULES, "content": new});
    let (preview, write) = lab.previewed("write", edit.clone());
    assert_eq!(snapshot(&lab.home, &[]), files, "a preview writes nothing");

    assert_eq!(preview["tier"], "auto", "{preview}");
    assert_eq!(preview["effects"], json!([]));
    assert_eq!(preview["assurance"], Value::Null);
    assert_eq!(preview["version"], read["version"]);
    assert_eq!(preview["sets"], json!([{"id": "common", "use": "always"}]));
    assert_eq!(preview["layouts"], json!(["default"]));
    let change = &preview["changes"][0];
    assert_eq!(change["path"], format!("notes/{RULES}.md"));
    assert_eq!(change["change"], "modify");
    assert!(change["diff"]
        .as_str()
        .unwrap()
        .contains("+Fold before you cut."));
    let target = &preview["targets"][0];
    assert_eq!(target["target"], "claude-code");
    assert_eq!(target["title"], "Claude Code");
    assert_eq!(target["class"], "auto", "{target}");
    assert_eq!(
        target["items"],
        json!([format!("claude-code:always:{RULES}")])
    );
    let budget = &target["budget"];
    assert_eq!(
        budget["after"]["resident_chars"].as_u64().unwrap(),
        budget["before"]["resident_chars"].as_u64().unwrap() + 21,
        "{budget}"
    );
    let file = &target["files"][0];
    assert!(file["path"]
        .as_str()
        .unwrap()
        .ends_with("/.claude/CLAUDE.md"));
    assert!(file["diff"]
        .as_str()
        .unwrap()
        .contains("+Fold before you cut."));

    // An existing entry is never replaced blindly, by anyone.
    lab.fail("library.write", edit, "already_exists");
    // Low risk: a caller that cannot confirm may write it, and the round applies it.
    let mcp = Caller::mcp(Policy::FULL);
    let written = lab
        .service
        .call(&mcp, "library.write", write.clone())
        .unwrap();
    assert_eq!(written["commit"], lab.head().as_str(), "{written}");
    assert_eq!(written["written"], true);
    assert_eq!(written["version"], preview["next_version"]);
    assert_eq!(
        written["apply"]["applied"].as_array().unwrap().len(),
        1,
        "{written}"
    );
    assert_eq!(written["apply"]["held"], json!([]));
    assert_eq!(lab.read("note", RULES)["content"], new.as_str());
    assert!(lab.claude_md().contains("Fold before you cut."));
    assert_eq!(
        git(&lab.library(), &["rev-parse", "HEAD"]),
        lab.head(),
        "the active worktree follows"
    );
    lab.ok("layout.list", json!({}));

    // The same call again: the entry and the plan moved on.
    lab.fail("library.write", write, "plan_changed");
    // Writing what is already there commits nothing.
    let head = lab.head();
    let version = lab.read("note", RULES)["version"].clone();
    let same = lab.ok(
        "library.write",
        json!({"kind": "note", "id": RULES, "content": new, "expected": version}),
    );
    assert_eq!(
        (&same["written"], &same["apply"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(lab.head(), head);

    // It is an ordinary apply record of this machine.
    let record = lab.ok("sync.held", json!({}))["records"][0]["id"].clone();
    done(grades::check("sync.undo_apply text", || {
        lab.confirmed("sync.undo_apply", json!({"record": record}))
    }));
    assert_eq!(lab.claude_md(), native);
    lab.sentinel_intact();
}

#[test]
fn a_change_made_elsewhere_since_the_preview_refuses_the_write() {
    let lab = Lab::live();
    let content = "# Paper rules\n\nMine.\n";
    let (_, write) = lab.previewed(
        "write",
        json!({"kind": "note", "id": RULES, "content": content}),
    );
    let theirs = b"# Paper rules\n\nTheirs.\n";
    let head = lab.reviewed(&[(&format!("notes/{RULES}.md"), theirs, false)]);
    let e = lab.fail("library.write", write.clone(), "plan_changed");
    assert!(e.message.contains("read it again"), "{e}");
    // The entry is the same but the library moved: the previewed impact no longer holds.
    let (_, stale) = lab.previewed(
        "write",
        json!({"kind": "note", "id": RULES, "content": content}),
    );
    let head2 = lab.reviewed(&[("notes/other.md", b"Another sheet.\n", false)]);
    assert_ne!(head, head2);
    let e = lab.fail("library.write", stale.clone(), "plan_changed");
    assert!(e.message.contains("preview it again"), "{e}");
    assert_eq!(lab.head(), head2, "nothing was committed");
    // Without a plan only the entry itself counts.
    let mut plain = stale;
    plain.as_object_mut().unwrap().remove("plan");
    lab.ok("library.write", plain);
    assert_eq!(
        lab.at_main(&format!("notes/{RULES}.md")),
        content.trim_end()
    );

    // An unreviewed edit in the active worktree is never overwritten.
    let file = lab.library().join(format!("notes/{RULES}.md"));
    fs::write(&file, b"# Paper rules\n\nBy hand.\n").unwrap();
    let head = lab.head();
    let version = lab.read("note", RULES)["version"].clone();
    lab.fail(
        "library.write",
        json!({"kind": "note", "id": RULES, "content": "x\n", "expected": version}),
        "external_change",
    );
    assert_eq!(lab.head(), head);
    assert_eq!(fs::read(&file).unwrap(), b"# Paper rules\n\nBy hand.\n");
}

#[test]
fn high_risk_edits_are_graded_and_never_approved_by_mcp() {
    let lab = Lab::live();
    let attempts = [
        (
            "write",
            json!({"kind": "mcp", "id": "press", "content": PRESS}),
        ),
        (
            "write",
            json!({"kind": "note", "id": "run", "content": "Run !`make check` first.\n"}),
        ),
        ("delete", json!({"kind": "note", "id": RULES})),
        (
            "rename_id",
            json!({"kind": "note", "id": RULES, "new_id": "paper-rules"}),
        ),
    ];
    let head = lab.head();
    for (action, params) in attempts {
        let (preview, edit) = lab.previewed(action, params);
        assert_eq!(preview["tier"], "confirm", "{preview}");
        for caller in [
            Caller::mcp(Policy::FULL),
            Caller::background(Policy::FULL),
            Caller::cli_batch(Policy::FULL),
        ] {
            let e = lab
                .service
                .call(&caller, &format!("library.{action}"), edit.clone())
                .unwrap_err();
            assert_eq!(e.code, "needs_local_confirmation", "{action}");
        }
    }
    assert_eq!(lab.head(), head, "nothing was committed");
    lab.sentinel_intact();
}

#[test]
fn connections_and_scripts_need_the_owner_and_wait_on_this_machine() {
    let lab = Lab::live();
    // A connection, wherever it is used.
    let (preview, write) = lab.previewed(
        "write",
        json!({"kind": "mcp", "id": "press", "content": PRESS}),
    );
    assert_eq!(preview["assurance"], "owner");
    assert_eq!(preview["targets"], json!([]), "no set names it yet");
    done(grades::check("library.write mcp", || {
        lab.confirmed("library.write", write)
    }));
    // Giving it to the common set reaches this machine: the effect is the connection's.
    let set = lab.read("set", "common");
    let content = format!("{}mcp = [\"press\"]\n", set["content"].as_str().unwrap());
    let native = fs::read(lab.home.join(".claude.json")).ok();
    let (preview, write) = lab.previewed(
        "write",
        json!({"kind": "set", "id": "common", "content": content}),
    );
    let target = &preview["targets"][0];
    assert_eq!(target["class"], "confirm", "{preview}");
    assert_eq!(target["items"], json!(["claude-code:mcp:press"]));
    assert!(target["files"][0]["path"]
        .as_str()
        .unwrap()
        .ends_with("/.claude.json"));
    let out = done(grades::check("library.write mcp", || {
        lab.confirmed("library.write", write)
    }));
    // Committed, but frozen on this machine until it is decided.
    let frozen = |out: &Value| {
        let held = out["apply"]["held"].as_array().unwrap();
        assert_eq!(held.len(), 1, "{out}");
        assert_eq!(held[0]["item"], "claude-code:mcp:press", "{out}");
        held[0]["new"].clone()
    };
    assert_eq!(frozen(&out), true);
    assert_eq!(fs::read(lab.home.join(".claude.json")).ok(), native);
    // The library stays readable and writable meanwhile. The next edit reports the frozen
    // entry too, as one that was already waiting.
    lab.ok("library.list", json!({}));
    let spare = lab.ok(
        "library.write",
        json!({"kind": "note", "id": "spare", "content": "A spare sheet.\n"}),
    );
    assert_eq!(frozen(&spare), false);
    lab.accept();
    let native = fs::read_to_string(lab.home.join(".claude.json")).unwrap();
    assert!(native.contains("press.paper.invalid"), "{native}");
    // Undoing a changed connection puts another destination back: the owner decides.
    let version = lab.read("mcp", "press")["version"].clone();
    let moved = PRESS.replace("press.paper", "other.paper");
    done(grades::check("library.write mcp", || {
        lab.confirmed(
            "library.write",
            json!({"kind": "mcp", "id": "press", "content": moved, "expected": version}),
        )
    }));
    let record = lab.accept();
    done(grades::check("sync.undo_apply mcp", || {
        lab.confirmed("sync.undo_apply", json!({"record": record}))
    }));
    let json = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    assert_eq!(
        json(&fs::read_to_string(lab.home.join(".claude.json")).unwrap()),
        json(&native)
    );

    // A script in a skill nobody uses is still code in the library.
    lab.ok(
        "library.write",
        json!({"kind": "skill", "id": "fold", "content": FOLD}),
    );
    let version = lab.read("skill", "fold")["version"].clone();
    done(grades::check("library.write script", || {
        lab.confirmed(
            "library.write",
            json!({
                "kind": "skill", "id": "fold", "path": "bin/run.sh", "executable": true,
                "content": "#!/bin/sh\necho fold\n", "expected": version,
            }),
        )
    }));
    let fold = lab.read("skill", "fold");
    let script = &fold["files"][1];
    assert_eq!(
        (&script["path"], &script["executable"]),
        (&json!("bin/run.sh"), &json!(true))
    );
    lab.sentinel_intact();
}

#[test]
fn deleting_and_renaming_follow_every_reference() {
    let lab = Lab::live();
    lab.reviewed(&[
        ("notes/spare.md", b"Spare.\n", false),
        ("sets/work.toml", format!("always = [\"spare\", \"{RULES}\"]\n").as_bytes(), false),
        ("layouts/travel.toml", b"[[targets]]\nid = \"trip\"\nagent = \"claude-code\"\nhome = \"~/trip\"\nset = \"work\"\n", false),
    ]);
    lab.apply();

    let (preview, rename) = lab.previewed(
        "rename_id",
        json!({"kind": "note", "id": RULES, "new_id": "paper-rules"}),
    );
    assert_eq!(preview["layouts"], json!(["default", "travel"]));
    let paths: Vec<&str> = preview["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    for path in ["sets/common.toml", "sets/work.toml", "notes/paper-rules.md"] {
        assert!(paths.contains(&path), "{paths:?}");
    }
    let (result, shown) = grades::check("library.rename_id", || {
        lab.confirmed("library.rename_id", rename)
    });
    let renamed = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(renamed["id"], "paper-rules");
    let summary = shown[0].summary.join("\n");
    assert!(
        summary.contains("这些组合在用它，会一起改：common、work"),
        "{summary}"
    );
    assert!(summary.contains("受影响的落点：claude-code"), "{summary}");
    assert!(lab.at_main("sets/work.toml").contains("paper-rules"));
    lab.fail(
        "library.read",
        json!({"kind": "note", "id": RULES}),
        "not_found",
    );
    // The old ID is never used again.
    lab.fail(
        "library.write",
        json!({"kind": "note", "id": RULES, "content": "Back.\n"}),
        "already_exists",
    );

    let (preview, delete) = lab.previewed("delete", json!({"kind": "note", "id": "spare"}));
    assert_eq!(preview["next_version"], Value::Null);
    assert_eq!(preview["sets"], json!([{"id": "work", "use": "always"}]));
    assert_eq!(
        preview["targets"],
        json!([]),
        "this machine does not follow travel"
    );
    done(grades::check("library.delete", || {
        lab.confirmed("library.delete", delete)
    }));
    assert!(!lab.at_main("sets/work.toml").contains("spare"));
    assert!(lab.at_main("deleted/notes/spare.toml").contains("previous"));

    // What the library or this machine still needs is refused with the reason.
    let set = |id: &str| lab.read("set", id)["version"].clone();
    lab.fail(
        "library.delete",
        json!({"kind": "set", "id": "common", "expected": set("common")}),
        "blocked",
    );
    lab.fail(
        "library.delete",
        json!({"kind": "set", "id": "work", "expected": set("work")}),
        "blocked",
    );
    let layout = lab.read("layout", "default")["version"].clone();
    let e = lab.fail(
        "library.delete",
        json!({"kind": "layout", "id": "default", "expected": layout}),
        "blocked",
    );
    assert_eq!(e.details.unwrap()["layout"], "default");
    let travel = lab.read("layout", "travel")["version"].clone();
    let (result, _) = lab.confirmed(
        "library.delete",
        json!({"kind": "layout", "id": "travel", "expected": travel}),
    );
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
}

#[test]
fn a_layout_edit_shows_new_targets_and_asks() {
    let lab = Lab::live();
    fs::create_dir_all(lab.home.join("trip")).unwrap();
    fs::write(lab.home.join("trip/CLAUDE.md"), b"# Trip\n").unwrap();
    lab.reviewed(&[("sets/work.toml", b"title = \"Work desk\"\n", false)]);
    lab.apply();
    let read = lab.read("layout", "default");
    let content = format!(
        "{}\n[[targets]]\nid = \"trip\"\nagent = \"claude-code\"\nhome = \"~/trip\"\nset = \"work\"\n",
        read["content"].as_str().unwrap()
    );
    let (preview, write) = lab.previewed(
        "write",
        json!({"kind": "layout", "id": "default", "content": content}),
    );
    let target = preview["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["target"] == "trip")
        .unwrap_or_else(|| panic!("{preview}"));
    assert_eq!(target["title"], "Claude Code · Work desk");
    assert_eq!(target["reasons"], json!([{"reason": "not_started"}]));
    assert_eq!(target["budget"]["before"], Value::Null);
    let out = done(grades::check("library.write layout", || {
        lab.confirmed("library.write", write)
    }));
    assert!(out["apply"]["error"].is_null(), "{out}");
    assert_eq!(out["apply"]["not_started"], json!(["trip"]));
    // A title alone changes no binding.
    let read = lab.read("layout", "default");
    let titled = format!(
        "title = \"Paper desk\"\n{}",
        read["content"].as_str().unwrap()
    );
    let (preview, _) = lab.previewed(
        "write",
        json!({"kind": "layout", "id": "default", "content": titled}),
    );
    assert_eq!(preview["effects"], json!([]), "{preview}");
}

/// The first edit of anything also brings live what the library got meanwhile. The preview says
/// so, with the file that is written, and nothing else is.
#[test]
fn the_preview_names_what_the_round_takes_along() {
    let lab = Lab::live();
    let common = format!("always = [\"{RULES}\", \"tools\"]\nmcp = [\"press\"]\n");
    lab.reviewed(&[
        ("notes/tools.md", b"Oil the press.\n", false),
        ("mcp/press.toml", PRESS.as_bytes(), false),
        ("sets/common.toml", common.as_bytes(), false),
    ]);
    let (preview, edit) = lab.previewed(
        "write",
        json!({"kind": "note", "id": "crease", "content": "Sharp creases.\n"}),
    );
    let target = &preview["targets"][0];
    assert_eq!(target["items"], json!([]), "{preview}");
    let also = |item: &str| {
        target["also"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["item"] == item)
            .unwrap_or_else(|| panic!("no {item} in {target}"))["class"]
            .clone()
    };
    assert_eq!(also("claude-code:always:tools"), "auto");
    assert_eq!(also("claude-code:mcp:press"), "confirm");
    let files = target["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "a connection waits: {files:?}");
    assert!(files[0]["path"].as_str().unwrap().ends_with("CLAUDE.md"));

    let written = lab.ok("library.write", edit);
    assert_eq!(written["apply"]["applied"][0]["id"], "tools", "{written}");
    let shown: String = files[0]["diff"]
        .as_str()
        .unwrap()
        .lines()
        .skip(3)
        .filter(|l| !l.starts_with('-'))
        .map(|l| format!("{}\n", &l[1..]))
        .collect();
    let file = lab.claude_md();
    assert!(
        file.ends_with(&shown),
        "the preview showed {shown}, the file has {file}"
    );
    let held = lab.ok("sync.held", json!({}))["held"].clone();
    assert_eq!(held[0]["item"], "claude-code:mcp:press", "{held}");
    assert!(!lab.home.join(".claude.json").exists());

    // Settled now: the next preview has nothing to add.
    let (preview, _) = lab.previewed(
        "write",
        json!({"kind": "note", "id": "sheet", "content": "Plain sheet.\n"}),
    );
    assert_eq!(preview["targets"], json!([]), "{preview}");
    lab.sentinel_intact();
}

#[test]
fn a_hand_edited_target_is_reported_and_left_alone() {
    let lab = Lab::live();
    let file = lab.home.join(".claude/CLAUDE.md");
    let edited = lab
        .claude_md()
        .replace("Write the test first.", "Write it by hand.");
    fs::write(&file, &edited).unwrap();
    let read = lab.read("note", RULES);
    let content = format!("{}More.\n", read["content"].as_str().unwrap());
    let (preview, write) = lab.previewed(
        "write",
        json!({"kind": "note", "id": RULES, "content": content}),
    );
    let target = &preview["targets"][0];
    assert_eq!(target["class"], "ask", "{target}");
    assert_eq!(target["error"]["code"], "external_change", "{target}");
    let out = lab.ok("library.write", write);
    assert_eq!(out["apply"]["held"].as_array().unwrap().len(), 1, "{out}");
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
}

/// What a form needs to mark the field: which one, in words, and never what was typed there.
#[test]
fn a_refused_connection_names_the_field_and_not_its_value() {
    let lab = Lab::live();
    let head = lab.head();
    let refused = |content: &str| {
        let p = json!({"action": "write", "kind": "mcp", "id": "kite", "content": content});
        let e = lab.fail("library.preview", p, "invalid_format_v1");
        let shown = format!("{e} {:?}", e.details);
        assert!(!shown.contains("quokka"), "{shown}");
        let details = e.details.expect(&e.message);
        assert_eq!(details["path"], "mcp/kite.toml");
        (details, e.message)
    };
    let http = "transport = \"http\"\nurl = \"https://kite.paper.invalid/mcp\"\n";
    let stdio = "transport = \"stdio\"\ncommand = \"kite\"\n";
    for (content, field) in [
        ("transport = \"quokka\"\n".to_owned(), "transport"),
        ("transport = \"http\"\nurl = \"quokka\"\n".into(), "url"),
        (format!("{http}command = \"quokka\"\n"), "command"),
        ("transport = \"stdio\"\ncommand = \" \"\n".into(), "command"),
        (format!("{stdio}args = [\"${{secret:quokka}}\"]\n"), "args"),
        (
            format!("{http}[headers]\nAuthorization = \"Bearer quokka\"\n"),
            "headers.Authorization",
        ),
        (
            format!("{stdio}[env]\nKITE_TOKEN = \"${{secret:quokka}}\"\n"),
            "env.KITE_TOKEN",
        ),
        (format!("{stdio}[env]\n\"a quokka TOKEN\" = \"x\"\n"), "env"),
    ] {
        let (details, message) = refused(&content);
        assert_eq!(details["field"], field, "{message}");
        assert!(message.contains(field), "{message}");
    }
    let (details, _) = refused(&format!("{stdio}quokka = 1\n"));
    assert_eq!(details["field"], Value::Null, "a name nobody knows");
    let (details, _) = refused(&format!("{stdio}args = [quokka]\n"));
    assert_eq!(details["line"], 3);
    assert_eq!(lab.head(), head);
}

#[test]
fn invalid_edits_are_refused_before_anything_is_written() {
    let lab = Lab::live();
    lab.ok(
        "library.write",
        json!({"kind": "skill", "id": "fold", "content": FOLD}),
    );
    let head = lab.head();
    let version = lab.read("skill", "fold")["version"].clone();
    let secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    for (params, code) in [
        (
            json!({"kind": "set", "id": "work", "content": "always = [\"nowhere\"]\n"}),
            "invalid_format_v1",
        ),
        (
            json!({"kind": "set", "id": "work", "content": "sometimes = []\n"}),
            "invalid_format_v1",
        ),
        (
            json!({"kind": "note", "id": "leak", "content": format!("token {secret}\n")}),
            "scan_rejected",
        ),
        (
            json!({"kind": "note", "id": "home", "content": format!("see {}\n", lab.home.display())}),
            "scan_rejected",
        ),
        (
            json!({"kind": "note", "id": "a", "content": "x\n", "path": "b.md"}),
            "invalid_params",
        ),
        (
            json!({"kind": "skill", "id": "fold", "content": "x\n", "path": "../../notes/a.md", "expected": version}),
            "out_of_scope",
        ),
        (
            json!({"kind": "skill", "id": "fold", "content": "x\n", "path": ".git/config", "expected": version}),
            "out_of_scope",
        ),
        (
            json!({"kind": "note", "id": "gone", "content": "x\n", "expected": version}),
            "plan_changed",
        ),
    ] {
        let e = lab.fail("library.write", params, code);
        let said = format!("{e} {:?}", e.details);
        assert!(!said.contains(secret), "{said}");
    }
    assert_eq!(lab.head(), head);
}

#[test]
fn adapters_are_listed_with_versions_and_landing_titles() {
    let lab = Lab::new();
    // Without a library: what this machine can translate, and nothing is written.
    let before = snapshot(&lab.home, &[]);
    let list = lab.ok("adapter.list", json!({}));
    assert_eq!(list["layout"], Value::Null);
    let names: Vec<&str> = list["adapters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Claude Code", "Codex", "Hermes"]);
    assert_eq!(snapshot(&lab.home, &[]), before);

    let lab = Lab::live();
    for root in ["desk", "trip"] {
        fs::create_dir_all(lab.home.join(root)).unwrap();
        fs::write(lab.home.join(root).join("CLAUDE.md"), b"# Desk\n").unwrap();
    }
    lab.reviewed(&[
        ("sets/work.toml", b"title = \"Work desk\"\n", false),
        ("sets/personal.toml", b"", false),
        ("adapters/pressroom.toml", b"id = \"pressroom\"\nname = \"Pressroom\"\napi = 1\n", false),
        ("layouts/default.toml", b"[[targets]]\nid = \"desk\"\nagent = \"claude-code\"\nhome = \"~/desk\"\nset = \"work\"\n\n[[targets]]\nid = \"trip\"\nagent = \"claude-code\"\nhome = \"~/trip\"\nset = \"personal\"\n\n[[targets]]\nid = \"cx\"\nagent = \"codex\"\nhome = \"${var:press}/cx\"\n\n[[targets]]\nid = \"stand\"\nagent = \"pressroom\"\nhome = \"~/stand\"\n", false),
    ]);
    let list = lab.ok("adapter.list", json!({}));
    assert_eq!(list["layout"], "default");
    let adapter = |id: &str| {
        list["adapters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap_or_else(|| panic!("{list}"))
    };
    let claude = adapter("claude-code");
    assert_eq!(claude["source"], "builtin");
    assert!(claude["supported_versions"].is_string(), "{claude}");
    let titles: Vec<&Value> = claude["landings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| &l["title"])
        .collect();
    assert_eq!(
        titles,
        ["Claude Code · Work desk", "Claude Code · personal"]
    );
    assert_eq!(claude["instances"].as_array().unwrap().len(), 3, "{claude}");
    assert_eq!(claude["instances"][0]["support"], "supported", "{claude}");
    // A landing that cannot be set up here yet is listed with the reason.
    let codex = adapter("codex");
    assert_eq!(codex["landings"][0]["title"], "Codex");
    // Another agent's directory is not an installation of this one.
    assert_eq!(codex["instances"], json!([]), "{codex}");
    assert_eq!(adapter("hermes")["instances"], json!([]));
    assert_eq!(
        codex["landings"][0]["status"]["state"], "pending",
        "{codex}"
    );
    // An adapter the library carries is named, never trusted.
    let carried = adapter("pressroom");
    assert_eq!(
        (&carried["source"], &carried["trusted"]),
        (&json!("library"), &json!(false))
    );
    assert_eq!(carried["landings"][0]["title"], "Pressroom");
}

/// Who gets an entry is read next to its sets and written as the set's fields.
#[test]
fn a_set_shows_and_changes_which_agents_get_an_entry() {
    let lab = Lab::live();
    let listed = |lab: &Lab| entry(&lab.ok("library.list", json!({})), "note", RULES).clone();
    assert!(listed(&lab)["sets"][0].get("only").is_none());
    let write = |fields: &Value| {
        let (preview, params) = lab.previewed(
            "write",
            json!({"kind": "set", "id": "common", "fields": fields}),
        );
        (preview, params)
    };
    let mut fields = lab.read("set", "common")["fields"].clone();

    // Kept from every agent but one this machine does not have: this machine loses it.
    fields["only"] = json!({"notes": {RULES: ["codex"]}});
    let (preview, params) = write(&fields);
    assert_eq!(
        preview["targets"][0]["target"], "claude-code",
        "{preview:#}"
    );
    assert_ne!(preview["tier"], "auto", "leaving an agent is a removal");
    let result = done(lab.confirmed("library.write", params));
    assert_eq!(result["written"], true);
    let row = listed(&lab);
    assert_eq!(row["sets"][0]["only"], json!(["codex"]));
    assert_eq!(
        row["layouts"],
        json!([]),
        "no target of this layout takes it"
    );
    assert_eq!(
        lab.read("set", "common")["fields"]["only"]["notes"][RULES],
        json!(["codex"])
    );

    // Out of the set, its limit goes with it; a limit on something unused is refused.
    let mut gone = lab.read("set", "common")["fields"].clone();
    gone["always"] = json!([]);
    let (preview, _) = write(&gone);
    assert!(!preview["changes"][0]["diff"].to_string().contains("+[only"));
    let mut wrong = fields.clone();
    wrong["only"]["skills"] = json!({"fold": ["codex"]});
    lab.fail(
        "library.preview",
        json!({"action": "write", "kind": "set", "id": "common", "fields": wrong}),
        "invalid_format_v1",
    );
    for bad in [
        json!({"kind": "set", "id": "common", "action": "write"}),
        json!({"kind": "set", "id": "common", "action": "write", "fields": {"unknown": 1}}),
        json!({"kind": "note", "id": RULES, "action": "write", "fields": {"title": "x"}}),
        json!({"kind": "set", "id": "common", "action": "write", "content": "", "fields": {}}),
    ] {
        lab.fail("library.preview", bad, "invalid_params");
    }

    // Wider again: judged by the landings it newly reaches, like any other set edit.
    fields["only"] = json!({});
    let (preview, params) = write(&fields);
    assert_eq!(
        preview["targets"][0]["target"], "claude-code",
        "{preview:#}"
    );
    done(lab.confirmed("library.write", params));
    assert!(listed(&lab)["sets"][0].get("only").is_none());
    assert!(!lab.at_main("sets/common.toml").contains("only"));
}
