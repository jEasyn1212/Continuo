//! `sync.run` does not hold the transaction lock while it talks to the remote: what others may
//! do meanwhile, what a round concludes afterwards, and what is left when it is interrupted.
//!
//! Real service, temporary HOMEs with a fictional Claude Code configuration, a local bare
//! remote. The remote's `upload-pack` and `receive-pack` are scripts that stop at a gate, so a
//! test acts exactly while a round is fetching or pushing; no test relies on how long
//! something takes.
#![cfg(unix)]

mod grades;
mod unsettled;

use age::secrecy::SecretString;
use continuo_core::{
    v2::{
        contract::{
            Caller, Cancel, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, LocalInput,
            Policy, Secret, TxLock,
        },
        git::{
            control::Git,
            publish::{Drafts, Staging},
        },
        service::{Service, ServiceEnv},
    },
    Error,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// Long enough for any turn on a loaded machine.
const TURN: Duration = Duration::from_secs(120);
const SHORT: Duration = Duration::from_millis(50);
const RULES: &str = "claude-code-instructions";

struct Yes;
impl LocalConfirmer for Yes {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        continuo_core::v2::contract::owner::testing::approve(request)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Yes))
    }
}
impl LocalInput for Yes {
    fn retype(&self, shown: &SecretString) -> continuo_core::Result<SecretString> {
        Ok(shown.clone())
    }
    fn passphrase(&self) -> continuo_core::Result<SecretString> {
        unreachable!("no test recovers a key")
    }
    fn value(&self, _: &str) -> continuo_core::Result<Secret> {
        unreachable!("no test sets a secret")
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Git::default().run(dir, args, None).unwrap();
    String::from_utf8(out).unwrap().trim().to_owned()
}

/// Wait for something another thread or process is about to do.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + TURN;
    while !done() {
        assert!(Instant::now() < end, "{what} did not happen");
        thread::sleep(Duration::from_millis(5));
    }
}

fn alive(pid: &str) -> bool {
    let mut kill = Command::new("kill");
    let sent = kill.args(["-0", pid]).stderr(Stdio::null()).status();
    sent.unwrap().success()
}

/// The remote side: a bare repository, its two scripts and their gates.
struct Remote {
    dir: PathBuf,
    gates: PathBuf,
}

impl Remote {
    fn new(root: &Path) -> Self {
        let dir = root.join("origin.git");
        fs::create_dir_all(&dir).unwrap();
        git(
            &dir,
            &["init", "--bare", "--template=", "--initial-branch=main"],
        );
        let gates = root.join("gates");
        fs::create_dir_all(gates.join("hooks")).unwrap();
        // `before-<side>-<n>` and `after-<side>-<n>` stop the n-th call since `reset`: the
        // script renames the gate to `at-...` and goes on once that is gone.
        for side in ["upload", "receive"] {
            script(
                &gates.join(side),
                &format!(
                    r#"#!/bin/sh
cd "{gates}" || exit 1
[ -e offline ] && exit 1
n=$(( $(cat {side}-calls 2>/dev/null || echo 0) + 1 ))
echo $n > {side}-calls
echo $$ > {side}-pid
gate() {{
  mv "$1-{side}-$n" "at-$1-{side}-$n" 2>/dev/null || return 0
  while [ -e "at-$1-{side}-$n" ]; do sleep 0.02; done
}}
gate before
[ -e refuse-{side} ] && exit 1
set -- git -c core.hooksPath="{gates}/hooks" {side}-pack "$@"
if [ -e "detached-{side}" ]; then
  # Like a real server: whoever pushed cannot end it, and it finishes what it has received.
  shift 3
  set -- perl -e 'use POSIX; POSIX::setsid(); exec @ARGV' git \
    -c core.hooksPath="{gates}/hooks" -c receive.keepAlive=0 "$@"
fi
"$@"
code=$?
gate after
exit $code
"#,
                    gates = gates.display(),
                ),
            );
        }
        // The answer to a push is lost after the remote took it.
        script(
            &gates.join("hooks/reference-transaction"),
            &format!(
                "#!/bin/sh\ncat >/dev/null\n[ \"$1\" = committed ] && [ -e \"{0}/lose-answer\" ] \
                 && rm \"{0}/lose-answer\" && kill -9 $PPID\nexit 0\n",
                gates.display()
            ),
        );
        // Stops once the remote's `main` was announced and the push has arrived in full.
        script(
            &gates.join("hooks/pre-receive"),
            &format!(
                "#!/bin/sh\ncat >/dev/null\ncd \"{}\"\nmv before-update at-before-update 2>/dev/null \
                 || exit 0\nwhile [ -e at-before-update ]; do sleep 0.02; done\n",
                gates.display()
            ),
        );
        Self { dir, gates }
    }

    fn url(&self) -> String {
        format!("file://{}", self.dir.display())
    }

    fn main(&self) -> String {
        git(&self.dir, &["rev-parse", "main"])
    }

    fn flag(&self, name: &str) -> PathBuf {
        let path = self.gates.join(name);
        fs::write(&path, "").unwrap();
        path
    }

    /// Stop the next call number `n` of this side, counted from now.
    fn stop(&self, gate: &str, side: &str, n: u32) -> Gate {
        fs::write(self.gates.join(format!("{side}-calls")), "0").unwrap();
        self.gate(&format!("{gate}-{side}-{n}"))
    }

    /// Stop the next push after the remote announced its `main`, right before it moves it.
    fn stop_update(&self) -> Gate {
        self.gate("before-update")
    }

    fn gate(&self, name: &str) -> Gate {
        self.flag(name);
        Gate {
            armed: self.gates.join(name),
            at: self.gates.join(format!("at-{name}")),
        }
    }

    fn calls(&self, side: &str) -> String {
        let calls = fs::read_to_string(self.gates.join(format!("{side}-calls"))).unwrap();
        calls.trim().to_owned()
    }

    /// The last script of this side still exists.
    fn running(&self, side: &str) -> bool {
        let pid = fs::read_to_string(self.gates.join(format!("{side}-pid"))).unwrap();
        alive(pid.trim())
    }

    fn set_main(&self, commit: Option<&str>) {
        match commit {
            Some(commit) => git(&self.dir, &["update-ref", "refs/heads/main", commit]),
            None => git(&self.dir, &["update-ref", "-d", "refs/heads/main"]),
        };
    }

    /// `None`: there is no `main`.
    fn tip(&self) -> Option<String> {
        let tip = git(
            &self.dir,
            &["for-each-ref", "refs/heads/main", "--format=%(objectname)"],
        );
        (!tip.is_empty()).then_some(tip)
    }

    /// Another repository with the same history, beside this one.
    fn copy(&self, name: &str) -> Self {
        let dir = self.dir.with_file_name(name);
        let copied = Command::new("cp")
            .arg("-R")
            .args([&self.dir, &dir])
            .status();
        assert!(copied.unwrap().success());
        Self {
            dir,
            gates: self.gates.clone(),
        }
    }

    /// `other` takes the place of this one; again puts everything back.
    fn swap(&self, other: &Self) {
        let aside = self.dir.with_file_name("aside.git");
        fs::rename(&self.dir, &aside).unwrap();
        fs::rename(&other.dir, &self.dir).unwrap();
        fs::rename(&aside, &other.dir).unwrap();
    }

    /// Another device publishes one file on top of whatever is there.
    fn publish(&self, path: &str, text: &str) -> String {
        let work = TempDir::new().unwrap();
        let index = work.path().join("index");
        let run = |args: &[&str], input: Option<&str>| {
            use std::io::Write;
            let mut child = Command::new("git")
                .current_dir(&self.dir)
                .env("GIT_INDEX_FILE", &index)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", work.path())
                .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(input.unwrap_or("").as_bytes()).unwrap();
            drop(stdin);
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        let parent = self.main();
        run(&["read-tree", &parent], None);
        let blob = run(&["hash-object", "-w", "--stdin"], Some(text));
        let entry = format!("100644,{blob},{path}");
        run(&["update-index", "--add", "--cacheinfo", &entry], None);
        let tree = run(&["write-tree"], None);
        let commit = run(
            &["commit-tree", &tree, "-p", &parent, "-m", "edit: other"],
            None,
        );
        run(&["update-ref", "refs/heads/main", &commit, &parent], None);
        commit
    }
}

/// Opens when dropped, so a failing test never leaves a script waiting.
struct Gate {
    armed: PathBuf,
    at: PathBuf,
}
impl Gate {
    fn reached(&self) {
        until("the gate", || self.at.exists());
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.armed);
        let _ = fs::remove_file(&self.at);
    }
}

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

struct Lab {
    remote: Remote,
    home: PathBuf,
    // Last, so the scripts are gone before their directory is.
    _tmp: TempDir,
}

impl Lab {
    /// A library with an empty approved remote and the gated transport.
    fn empty() -> Self {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        // What npm leaves: the version without starting a program.
        let package = home.join(".local/lib/node_modules/@anthropic-ai/claude-code");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        )
        .unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), "# Paper rules\n\nFold.\n").unwrap();
        let lab = Self {
            remote: Remote::new(&root),
            home,
            _tmp: tmp,
        };
        lab.ok(
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk", "remote": lab.remote.url()}),
        );
        lab.gated(&lab.remote);
        lab
    }

    fn gated(&self, remote: &Remote) {
        for (key, side) in [("uploadpack", "upload"), ("receivepack", "receive")] {
            git(
                &self.staging_dir(),
                &[
                    "config",
                    &format!("remote.{}.{key}", remote.url()),
                    remote.gates.join(side).to_str().unwrap(),
                ],
            );
        }
    }

    /// Imported, applied and published.
    fn live() -> Self {
        let lab = Self::empty();
        let mut source = json!({"agent": "claude-code", "root": "~/.claude"});
        source["preview"] = lab.ok("import.preview", source.clone())["digest"].clone();
        lab.ok("import.commit", source);
        let plan = lab.ok("local.plan", json!({}))["binding"].clone();
        lab.ok("local.apply", json!({"plan": plan}));
        lab.ok("sync.run", json!({}));
        assert_eq!(lab.remote.main(), lab.head());
        lab
    }

    fn service(&self, wait: Duration) -> Service {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        // The remote is held for as long as a test needs.
        Service::new(env.with_lock_wait(wait).with_network_limit(TURN * 6))
    }

    fn staging_dir(&self) -> PathBuf {
        self.home.join(".config/continuo/staging")
    }

    fn head(&self) -> String {
        git(&self.staging_dir(), &["rev-parse", "main"])
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.with(TURN, method, params)
    }

    fn with(&self, wait: Duration, method: &str, params: Value) -> Result<Value, Error> {
        let person = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
        self.service(wait).call(&person, method, params)
    }

    fn background(&self) -> Result<Value, Error> {
        let caller = Caller::background(Policy::FULL);
        self.service(TURN).call(&caller, "sync.run", json!({}))
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn note(&self, id: &str, text: &str) {
        let mut params = json!({"kind": "note", "id": id, "content": text});
        if let Ok(now) = self.call("library.read", json!({"kind": "note", "id": id})) {
            params["expected"] = now["version"].clone();
        }
        self.ok("library.write", params);
    }

    fn text(&self, commit: &str, path: &str) -> String {
        git(&self.staging_dir(), &["show", &format!("{commit}:{path}")])
    }

    fn native(&self) -> String {
        fs::read_to_string(self.home.join(".claude/CLAUDE.md")).unwrap()
    }

    /// The commit this machine last verified on the remote.
    fn baseline(&self) -> Value {
        self.ok("sync.status", json!({}))["remote"].clone()
    }

    fn lock(&self) -> TxLock {
        self.service(TURN).env().lock().unwrap()
    }

    /// The same machine in another process.
    fn process(&self, what: &str) -> Child {
        self.process_with(what, |_| {})
    }

    fn process_with(&self, what: &str, set: impl FnOnce(&mut Command)) -> Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "another_process", "--nocapture"])
            .env(CHILD, &self.home)
            .env("CONTINUO_TEST_CALL", what)
            .stdout(Stdio::null());
        set(&mut command);
        command.spawn().unwrap()
    }
}

const CHILD: &str = "CONTINUO_TEST_CHILD_HOME";

/// Not a test of its own: what `Lab::process` runs. The answer goes to `<home>/answer.json`.
#[test]
fn another_process() {
    let Some(home) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let service = Service::new(env.with_lock_wait(TURN));
    let person = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
    let call = std::env::var("CONTINUO_TEST_CALL").unwrap();
    let mut answers = Vec::new();
    for call in serde_json::from_str::<Vec<(String, Value)>>(&call).unwrap() {
        let (method, mut params) = call;
        if method == "local.apply" {
            params["plan"] =
                service.call(&person, "local.plan", json!({})).unwrap()["binding"].clone();
        }
        answers.push(match service.call(&person, &method, params) {
            Ok(value) => json!({"ok": value}),
            Err(e) => json!({"code": e.code, "message": e.message, "details": e.details}),
        });
    }
    fs::write(home.join("answer.json"), json!(answers).to_string()).unwrap();
}

/// Everything on the page works, and what was saved meanwhile is part of the round.
#[test]
fn a_slow_fetch_blocks_nobody_and_the_round_continues_from_the_new_head() {
    let lab = Lab::live();
    let theirs = lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let gate = lab.remote.stop("before", "upload", 1);
    let done = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        for (method, params) in [
            ("library.list", json!({})),
            ("library.read", json!({"kind": "note", "id": RULES})),
            (
                "library.write",
                json!({"kind": "note", "id": "mine", "content": "Mine.\n"}),
            ),
            ("local.plan", json!({})),
            ("local.status", json!({})),
            ("local.receipts", json!({})),
            ("sync.held", json!({})),
            ("adapter.list", json!({})),
            ("layout.list", json!({})),
            ("layout.vars", json!({})),
        ] {
            // A call that had to wait for the round would run out at once.
            lab.with(SHORT, method, params)
                .unwrap_or_else(|e| panic!("{method}: {e}"));
        }
        assert!(!round.is_finished());
        drop(gate);
        round.join().unwrap().unwrap()
    });
    let head = lab.head();
    assert_eq!(done["pushed"], true, "{done}");
    assert_eq!(done["unpushed"], 0, "{done}");
    assert_eq!(lab.remote.main(), head);
    assert_eq!(lab.text(&head, "notes/mine.md"), "Mine.");
    assert_eq!(lab.text(&head, "notes/arrival.md"), "Arrived.");
    assert_eq!(
        git(&lab.staging_dir(), &["rev-parse", "main^2"]),
        theirs,
        "one merge of what was saved and what arrived"
    );
}

/// For a moment `main` is ahead of the library's folder in every round. The layouts are not read
/// in the middle of that: they wait for it to end, instead of saying that something stopped.
#[test]
fn the_layouts_are_not_read_in_the_middle_of_a_write() {
    let lab = Lab::live();
    let staging = lab.staging_dir();
    let before = lab.head();
    let next = git(
        &staging,
        &["commit-tree", "main^{tree}", "-p", "main", "-m", "next"],
    );
    let lock = lab.lock();
    git(&staging, &["update-ref", "refs/heads/main", &next]);
    for method in ["layout.list", "layout.vars"] {
        let e = lab.with(SHORT, method, json!({})).expect_err(method);
        assert_eq!(e.code, "busy", "{method}: {e}");
    }
    git(&staging, &["update-ref", "refs/heads/main", &before]);
    drop(lock);
    for method in ["layout.list", "layout.vars"] {
        lab.ok(method, json!({}));
    }
}

/// The same while the commits themselves arrive: a waiting change is decided and applied.
#[test]
fn a_waiting_change_is_decided_and_applied_during_the_transfer() {
    let lab = Lab::live();
    lab.remote.publish(
        &format!("notes/{RULES}.md"),
        "# Paper rules\n\n@~/paper/extra.md\n",
    );
    lab.ok("sync.run", json!({}));
    let item = lab.ok("sync.held", json!({}))["held"][0]["item"].clone();
    assert!(item.is_string(), "a new import waits for a person");
    assert!(!lab.native().contains("extra.md"));
    let theirs = lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let gate = lab.remote.stop("before", "upload", 2);
    thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let decision = json!({"item": item, "decision": "accept"});
        lab.with(SHORT, "sync.decide", decision).unwrap();
        assert!(lab.native().contains("extra.md"));
        let plan = lab.with(SHORT, "local.plan", json!({})).unwrap()["binding"].clone();
        lab.with(SHORT, "local.apply", json!({"plan": plan}))
            .unwrap();
        assert!(!round.is_finished());
        drop(gate);
        round.join().unwrap().unwrap();
    });
    assert_eq!(
        (lab.head(), lab.baseline()),
        (theirs.clone(), json!(theirs))
    );
    assert!(lab.native().contains("extra.md"), "{}", lab.native());
}

#[test]
fn only_the_commit_that_was_checked_counts_as_pushed() {
    let lab = Lab::live();
    lab.note("first", "First.\n");
    let sent = lab.head();
    let gate = lab.remote.stop("before", "receive", 1);
    let done = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        lab.with(
            SHORT,
            "library.write",
            json!({"kind": "note", "id": "second", "content": "Second.\n"}),
        )
        .unwrap();
        drop(gate);
        round.join().unwrap().unwrap()
    });
    assert_eq!(lab.remote.main(), sent);
    assert_eq!(done["remote"], sent);
    assert_eq!(done["head"], lab.head());
    assert_eq!(done["sent"], 1, "{done}");
    assert_eq!(done["unpushed"], 1, "{done}");
    let status = lab.ok("sync.status", json!({}));
    assert_eq!(status["unpushed"], 1);
    assert_eq!(status["remote"], sent);
    let next = lab.ok("sync.run", json!({}));
    assert_eq!(
        (&next["pushed"], &next["unpushed"]),
        (&json!(true), &json!(0))
    );
    assert_eq!(lab.remote.main(), lab.head());
}

/// An operation of a version that does not know the round lock moved the baseline while an
/// older tip was being fetched. The remote did not go back, and no such alarm is raised.
#[test]
fn a_baseline_that_moved_meanwhile_starts_over_and_is_no_rollback() {
    let lab = Lab::live();
    let before = lab.head();
    let gate = lab.remote.stop("after", "upload", 1);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        lab.remote.publish("notes/arrival.md", "Arrived.\n");
        let service = lab.service(TURN);
        let staging = Staging::new(service.env().paths(), Git::default());
        staging
            .fetch_incoming(&lab.lock(), &Drafts::new(), &|_| Ok(()))
            .unwrap();
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "plan_changed", "{error}");
    assert_eq!(lab.head(), before);
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.head(), lab.remote.main());
}

#[test]
fn another_device_that_publishes_first_wins_and_is_merged_next() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    // While this round waits to push; and before it asks the remote for its main again.
    for (n, (gate, side, call)) in [("before", "receive", 1), ("before", "upload", 2)]
        .into_iter()
        .enumerate()
    {
        let gate = lab.remote.stop(gate, side, call);
        let (theirs, error) = thread::scope(|s| {
            let round = s.spawn(|| lab.call("sync.run", json!({})));
            gate.reached();
            let theirs = lab
                .remote
                .publish(&format!("notes/theirs-{n}.md"), "Theirs.\n");
            drop(gate);
            (theirs, round.join().unwrap().unwrap_err())
        });
        assert_eq!(error.code, "push_rejected", "{error}");
        assert_eq!(lab.remote.main(), theirs, "nothing was forced");
        assert!(lab.ok("sync.status", json!({}))["unpushed"].as_u64() > Some(0));
        lab.ok("sync.run", json!({}));
        assert_eq!(lab.remote.main(), lab.head());
        lab.text(&lab.head(), "notes/mine.md");
        lab.text(&lab.head(), &format!("notes/theirs-{n}.md"));
        lab.note(&format!("again-{n}"), "Again.\n");
    }
}

/// Killed after the fetch, after the merge, and after a push nobody recorded: the next round
/// goes on from there, without a second commit, a second push or an alarm.
#[test]
fn a_killed_round_is_continued_by_the_next_one() {
    let run = json!([["sync.run", {}]]).to_string();
    let commits = |lab: &Lab| git(&lab.staging_dir(), &["rev-list", "--count", "main"]);

    let lab = Lab::live();
    let theirs = lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let gate = lab.remote.stop("before", "upload", 1);
    let mut child = lab.process(&run);
    gate.reached();
    let (before, held) = (lab.head(), lab.lock());
    drop(gate);
    until("the fetch", || {
        let args = [
            "for-each-ref",
            "refs/continuo/fetched",
            "--format=%(objectname)",
        ];
        git(&lab.staging_dir(), &args) == theirs
    });
    child.kill().unwrap();
    child.wait().unwrap();
    drop(held);
    assert_eq!(lab.head(), before);
    let next = lab.ok("sync.run", json!({}));
    assert_eq!((lab.head(), &next["pushed"]), (theirs, &json!(false)));

    lab.note("mine", "Mine.\n");
    let theirs = lab.remote.publish("notes/second.md", "Second.\n");
    // Look, fetch and look again; the fourth call belongs to the push.
    let gate = lab.remote.stop("before", "upload", 4);
    let mut child = lab.process(&run);
    gate.reached();
    child.kill().unwrap();
    child.wait().unwrap();
    drop(gate);
    let merged = lab.head();
    assert_eq!(git(&lab.staging_dir(), &["rev-parse", "main^2"]), theirs);
    assert_eq!(lab.remote.main(), theirs);
    let next = lab.ok("sync.run", json!({}));
    assert_eq!(next["pushed"], true, "{next}");
    assert_eq!((lab.head(), lab.remote.main()), (merged.clone(), merged));

    lab.note("third", "Third.\n");
    let (sent, count) = (lab.head(), commits(&lab));
    let gate = lab.remote.stop("before", "receive", 1);
    let mut child = lab.process(&run);
    gate.reached();
    let held = lab.lock();
    drop(gate);
    until("the push", || lab.remote.main() == sent);
    child.kill().unwrap();
    child.wait().unwrap();
    drop(held);
    // Less than the truth, never more.
    assert_eq!(lab.ok("sync.status", json!({}))["unpushed"], 1);
    let next = lab.ok("sync.run", json!({}));
    assert_eq!(
        (&next["pushed"], &next["unpushed"]),
        (&json!(false), &json!(0))
    );
    assert_eq!((lab.head(), commits(&lab)), (sent, count));
    assert_eq!(lab.ok("sync.status", json!({}))["unpushed"], 0);
}

#[test]
fn a_push_without_an_answer_is_looked_up_never_repeated() {
    let lab = Lab::live();
    lab.note("first", "First.\n");
    let sent = lab.head();
    lab.remote.flag("lose-answer");
    fs::write(lab.remote.gates.join("receive-calls"), "0").unwrap();
    let done = lab.ok("sync.run", json!({}));
    assert_eq!(
        (&done["pushed"], &done["unpushed"]),
        (&json!(true), &json!(0))
    );
    assert_eq!(lab.remote.main(), sent);
    assert!(!lab.remote.gates.join("lose-answer").exists());

    lab.note("second", "Second.\n");
    let refuse = lab.remote.flag("refuse-receive");
    let error = lab.call("sync.run", json!({})).unwrap_err();
    assert_eq!(error.code, "git_failed", "{error}");
    // The connection ended without a word; that nothing is there yet proves nothing.
    assert_eq!(error.details.unwrap()["publication"], "unknown");
    let calls = fs::read_to_string(lab.remote.gates.join("receive-calls")).unwrap();
    assert_eq!(calls.trim(), "2", "one push per round");

    // The answer is lost and the remote is gone as well: nobody knows.
    let gate = lab.remote.stop("before", "receive", 1);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        lab.remote.flag("offline");
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "git_failed", "{error}");
    assert_eq!(error.details.unwrap()["publication"], "unknown");
    assert_eq!(lab.ok("sync.status", json!({}))["unpushed"], 1);
    fs::remove_file(refuse).unwrap();
    fs::remove_file(lab.remote.gates.join("offline")).unwrap();
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    assert_eq!(lab.remote.main(), lab.head());
}

#[test]
fn a_remote_that_went_back_vanished_or_was_replaced_is_still_refused() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    lab.ok("sync.run", json!({}));
    let head = lab.head();
    let dir = &lab.remote.dir;
    let refused = |code: &str| {
        let error = lab.call("sync.run", json!({})).unwrap_err();
        assert_eq!(error.code, code, "{error}");
        assert_eq!(lab.head(), head);
        assert_eq!(lab.ok("sync.status", json!({}))["remote"], head);
    };
    git(dir, &["update-ref", "refs/heads/main", "main~1"]);
    refused("push_rejected");
    git(dir, &["update-ref", "-d", "refs/heads/main"]);
    refused("push_rejected");
    let root = git(
        dir,
        &["commit-tree", &format!("{head}^{{tree}}"), "-m", "new root"],
    );
    git(dir, &["update-ref", "refs/heads/main", &root]);
    refused("push_rejected");
    git(dir, &["update-ref", "refs/heads/main", &head]);
    lab.ok("sync.run", json!({}));

    // Replaced between the last look at its main and the push: the identity is checked last.
    lab.note("second", "Second.\n");
    let gate = lab.remote.stop("after", "upload", 2);
    let copy = dir.with_extension("copy");
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let copied = Command::new("cp").arg("-R").arg(dir).arg(&copy).status();
        assert!(copied.unwrap().success());
        fs::rename(dir, dir.with_extension("old")).unwrap();
        fs::rename(&copy, dir).unwrap();
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "blocked", "{error}");
    assert_eq!(lab.remote.main(), head);
}

#[test]
fn one_round_at_a_time() {
    let lab = Lab::live();
    let cancel = Cancel::new();
    let caller = Caller::mcp(Policy::FULL).with_cancel(cancel.clone());
    let gate = lab.remote.stop("before", "upload", 1);
    thread::scope(|s| {
        let first = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        // The timer gives way at once, a person after a while; both are told why.
        for error in [
            lab.background().unwrap_err(),
            lab.with(SHORT, "sync.run", json!({})).unwrap_err(),
        ] {
            assert_eq!(error.code, "syncing", "{error}");
            assert!(error.message.contains("正在同步"), "{error}");
        }
        let second = s.spawn(|| lab.call("sync.run", json!({})));
        let waiting = s.spawn(|| lab.service(TURN).call(&caller, "sync.run", json!({})));
        thread::sleep(Duration::from_millis(200));
        cancel.cancel();
        assert_eq!(waiting.join().unwrap().unwrap_err().code, "cancelled");
        assert!(!second.is_finished());
        drop(gate);
        first.join().unwrap().unwrap();
        second.join().unwrap().unwrap();
    });
}

#[test]
fn a_fetch_can_be_cancelled_and_leaves_nothing_behind() {
    let lab = Lab::live();
    lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let before = lab.head();
    // While the remote is asked for its head, while that is fetched, and while it is asked again.
    for call in [1, 2, 3] {
        let gate = lab.remote.stop("before", "upload", call);
        let cancel = Cancel::new();
        let caller = Caller::mcp(Policy::FULL).with_cancel(cancel.clone());
        thread::scope(|s| {
            let round = s.spawn(|| lab.service(TURN).call(&caller, "sync.run", json!({})));
            gate.reached();
            cancel.cancel();
            assert_eq!(round.join().unwrap().unwrap_err().code, "cancelled");
        });
        assert_eq!(lab.head(), before);
    }
    lab.ok("sync.run", json!({}));
    lab.text(&lab.head(), "notes/arrival.md");
}

/// A remote that stops answering ends the round at its limit, and with it the wait of everyone
/// who needs the remote, whichever call it stopped at.
#[test]
fn a_remote_that_stops_answering_frees_the_round() {
    let lab = Lab::live();
    lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let before = lab.head();
    let limit = Duration::from_secs(10);
    for call in [1, 2, 3] {
        // Never opened before the round is over.
        let gate = lab.remote.stop("before", "upload", call);
        let start = Instant::now();
        let error = thread::scope(|s| {
            let round = s.spawn(|| {
                let env = ServiceEnv::new(lab.home.clone(), LegacyDirs::new(&lab.home, None));
                let service = Service::new(env.unwrap().with_network_limit(limit));
                let person = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
                service.call(&person, "sync.run", json!({})).unwrap_err()
            });
            gate.reached();
            round.join().unwrap()
        });
        assert_eq!(error.code, "git_failed", "{error}");
        assert!(start.elapsed() < TURN, "{:?}", start.elapsed());
        drop(lab.service(Duration::ZERO).env().round().unwrap());
        assert!(
            !lab.remote.running("upload"),
            "Git and its helpers are gone"
        );
        assert_eq!(lab.head(), before);
        drop(gate);
    }
    lab.ok("sync.run", json!({}));
    lab.text(&lab.head(), "notes/arrival.md");
}

/// A background round that finds another operation at work gives up instead of standing in line;
/// one that already pushed records it once the lock is free.
#[test]
fn a_background_round_never_queues_for_the_transaction_lock() {
    let lab = Lab::live();
    lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let before = lab.head();
    let gate = lab.remote.stop("before", "upload", 1);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.background());
        gate.reached();
        let held = lab.lock();
        drop(gate);
        let error = round.join().unwrap().unwrap_err();
        drop(held);
        error
    });
    assert_eq!(error.code, "busy", "{error}");
    assert_eq!(lab.head(), before);
    lab.background().unwrap();
    lab.text(&lab.head(), "notes/arrival.md");

    lab.note("mine", "Mine.\n");
    let gate = lab.remote.stop("before", "receive", 1);
    let done = thread::scope(|s| {
        let round = s.spawn(|| lab.background());
        gate.reached();
        let held = lab.lock();
        drop(gate);
        until("the push", || lab.remote.main() == lab.head());
        drop(held);
        round.join().unwrap().unwrap()
    });
    assert_eq!(
        (&done["pushed"], &done["recorded"]),
        (&json!(true), &json!(true))
    );
}

/// Somebody has the lock for longer than a call waits for it, right when the push arrives: the
/// round waits on, for without the record every secret would show as `unknown`.
#[test]
fn a_push_is_recorded_however_long_the_lock_was_taken() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let gate = lab.remote.stop("before", "receive", 1);
    // Long enough for the steps before the push, on a machine nobody else uses.
    let wait = Duration::from_secs(2);
    let done = thread::scope(|s| {
        let round = s.spawn(|| lab.with(wait, "sync.run", json!({})));
        gate.reached();
        let held = lab.lock();
        drop(gate);
        until("the push", || lab.remote.main() == lab.head());
        thread::sleep(wait * 3);
        assert!(!round.is_finished());
        drop(held);
        round.join().unwrap().unwrap()
    });
    assert_eq!(
        (&done["pushed"], &done["recorded"], &done["unpushed"]),
        (&json!(true), &json!(true), &json!(0))
    );
    assert_eq!(lab.baseline(), lab.head());
}

/// The lock did not come free at all: the push is still reported, and recorded next time.
#[test]
fn a_push_that_could_not_be_recorded_is_found_by_the_next_round() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let gate = lab.remote.stop("before", "receive", 1);
    let done = thread::scope(|s| {
        // Long enough for the steps before the push, on a machine nobody else uses.
        let wait = Duration::from_secs(2);
        let env = ServiceEnv::new(lab.home.clone(), LegacyDirs::new(&lab.home, None)).unwrap();
        let service = Service::new(env.with_lock_wait(wait).with_record_wait(wait));
        let round = s.spawn(move || {
            let person = Caller::cli_interactive(Policy::FULL, Box::new(Yes));
            service.call(&person, "sync.run", json!({}))
        });
        gate.reached();
        let held = lab.lock();
        drop(gate);
        let done = round.join().unwrap().unwrap();
        drop(held);
        done
    });
    assert_eq!(
        (&done["pushed"], &done["recorded"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(lab.ok("sync.status", json!({}))["unpushed"], 1);
    let next = lab.ok("sync.run", json!({}));
    assert_eq!(
        (&next["pushed"], &next["unpushed"]),
        (&json!(false), &json!(0))
    );
}

/// Changing the remote during a fetch waits for the round, and the next one goes to the new
/// place.
#[test]
fn changing_the_remote_waits_for_the_round() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let elsewhere = lab.home.with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let other = Remote::new(&elsewhere);
    let gate = lab.remote.stop("before", "upload", 1);
    let change = json!({"remote": other.url()});
    let refused = |wait| lab.with(wait, "repo.remote", change.clone());
    thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        assert_eq!(refused(SHORT).unwrap_err().code, "syncing");
        let change = s.spawn(|| refused(TURN));
        thread::sleep(Duration::from_millis(200));
        assert!(!change.is_finished());
        drop(gate);
        assert_eq!(round.join().unwrap().unwrap()["pushed"], true);
        change.join().unwrap().unwrap();
    });
    let first = lab.remote.main();
    assert_eq!(first, lab.head());
    lab.note("second", "Second.\n");
    lab.ok("sync.run", json!({}));
    assert_eq!(other.main(), lab.head());
    assert_eq!(lab.remote.main(), first);
}

/// Confirms once a sync round of somebody else has started, and notes what is asked after that.
struct Meanwhile {
    env: ServiceEnv,
    round: Mutex<Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>>,
    asked: Arc<AtomicBool>,
}
impl LocalConfirmer for Meanwhile {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        let env = self.env.clone();
        let (finish, wait) = mpsc::channel();
        let (started, held) = mpsc::channel();
        let round = thread::spawn(move || {
            let _round = env.round().unwrap();
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        held.recv().unwrap();
        *self.round.lock().unwrap() = Some((finish, round));
        Yes.confirm(request)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Asked(self.asked.clone())))
    }
}
struct Asked(Arc<AtomicBool>);
impl LocalInput for Asked {
    fn retype(&self, shown: &SecretString) -> continuo_core::Result<SecretString> {
        self.0.store(true, Ordering::SeqCst);
        Yes.retype(shown)
    }
    fn passphrase(&self) -> continuo_core::Result<SecretString> {
        Yes.passphrase()
    }
    fn value(&self, id: &str) -> continuo_core::Result<Secret> {
        Yes.value(id)
    }
}

/// Creating a recovery passphrase fetches before it asks for one. That fetch waits for a round
/// like the publication itself, so nobody writes down a passphrase that is then refused.
#[test]
fn a_recovery_passphrase_is_not_asked_for_beside_a_round() {
    let lab = Lab::live();
    lab.ok("device.setup", json!({"backend": "file"}));
    let asked = Arc::new(AtomicBool::new(false));
    let person = Arc::new(Meanwhile {
        env: lab.service(TURN).env().clone(),
        round: Mutex::new(None),
        asked: asked.clone(),
    });
    struct Shared(Arc<Meanwhile>);
    impl LocalConfirmer for Shared {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            self.0.confirm(request)
        }
        fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
            self.0.local_input()
        }
    }
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(Shared(person.clone())));
    let service = lab.service(Duration::from_secs(2));
    let refused = service
        .call(&caller, "recovery.create", json!({}))
        .unwrap_err();
    let (finish, round) = person.round.lock().unwrap().take().unwrap();
    drop(finish);
    round.join().unwrap();
    assert_eq!(refused.code, "syncing", "{refused}");
    assert!(!asked.load(Ordering::SeqCst), "asked for a passphrase");
    // Alone it goes through.
    lab.ok("recovery.create", json!({}));
}

/// The address leads somewhere else by the time a person confirmed it: what they were shown is
/// not what is there, so nothing is changed and nothing is sent.
#[test]
fn a_remote_that_changes_during_the_confirmation_is_not_taken() {
    struct Then<F: Fn() + Send + Sync>(F);
    impl<F: Fn() + Send + Sync> LocalConfirmer for Then<F> {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            (self.0)();
            Yes.confirm(request)
        }
    }
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let elsewhere = lab.home.with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let other = Remote::new(&elsewhere);
    let again = other.copy("again.git");
    let before = lab.baseline();
    let change = json!({"remote": other.url()});
    let (here, there) = (other.dir.clone(), again.dir.clone());
    let swap = move || {
        let aside = here.with_file_name("aside.git");
        fs::rename(&here, &aside).unwrap();
        fs::rename(&there, &here).unwrap();
        fs::rename(&aside, &there).unwrap();
    };
    let person = Caller::cli_interactive(Policy::FULL, Box::new(Then(swap)));
    let error = lab
        .service(TURN)
        .call(&person, "repo.remote", change.clone())
        .unwrap_err();
    assert_eq!(error.code, "confirmation_stale", "{error}");
    assert_eq!((other.tip(), again.tip()), (None, None));
    assert_eq!(lab.baseline(), before);
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.remote.main(), lab.head(), "still the old one");
}

/// Revoking a device during a fetch waits as well, and is planned on what the round merged.
#[test]
fn revoking_a_device_waits_for_the_round_and_builds_on_it() {
    let a = Lab::live();
    a.ok("device.setup", json!({"backend": "file"}));
    a.ok("recovery.create", json!({}));
    let b = {
        let home = a.home.with_file_name("second");
        fs::create_dir(&home).unwrap();
        ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap()
    };
    let b = Service::new(b);
    let call = |method: &str, params: Value| {
        let person = || Caller::cli_interactive(Policy::FULL, Box::new(Yes));
        b.call(&person(), method, params.clone())
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    };
    call(
        "repo.join",
        json!({"repo": "~/library", "device": "second-desk", "remote": a.remote.url()}),
    );
    call("device.setup", json!({"backend": "file"}));
    call("device.request", json!({}));
    a.ok("sync.run", json!({}));
    a.ok("device.approve", json!({"device": "second-desk"}));
    let listed = |commit: &str| {
        a.text(commit, "secrets/recipients.toml")
            .contains("second-desk")
    };
    assert!(listed(&a.head()));

    let theirs = a.remote.publish("notes/arrival.md", "Arrived.\n");
    let gate = a.remote.stop("before", "upload", 1);
    thread::scope(|s| {
        let round = s.spawn(|| a.call("sync.run", json!({})));
        gate.reached();
        let revoke = s.spawn(|| a.call("device.revoke", json!({"device": "second-desk"})));
        thread::sleep(Duration::from_millis(200));
        assert!(!revoke.is_finished());
        drop(gate);
        round.join().unwrap().unwrap();
        revoke.join().unwrap().unwrap();
    });
    let head = a.head();
    assert_eq!(a.remote.main(), head);
    assert_eq!(git(&a.staging_dir(), &["rev-parse", "main^"]), theirs);
    assert!(!listed(&head));
}

/// The first publication has no baseline: what is saved during it stays for the next round, and
/// a library that got there first is never overwritten or adopted.
#[test]
fn the_first_publication_goes_to_an_empty_remote_only() {
    let lab = Lab::empty();
    lab.note("first", "First.\n");
    let sent = lab.head();
    let gate = lab.remote.stop("before", "receive", 1);
    let done = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        lab.with(
            SHORT,
            "library.write",
            json!({"kind": "note", "id": "second", "content": "Second.\n"}),
        )
        .unwrap();
        drop(gate);
        round.join().unwrap().unwrap()
    });
    assert_eq!(
        (&done["pushed"], &done["unpushed"]),
        (&json!(true), &json!(1))
    );
    assert_eq!(lab.remote.main(), sent);

    let (lab, other) = (Lab::empty(), Lab::empty());
    other.ok("sync.run", json!({}));
    let theirs = other.remote.main();
    let gate = lab.remote.stop("before", "upload", 2);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let from = other.remote.dir.to_str().unwrap().to_owned();
        git(&lab.remote.dir, &["fetch", "-q", &from, "main:main"]);
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "push_rejected", "{error}");
    assert_eq!(lab.remote.main(), theirs);
    let error = lab.call("sync.run", json!({})).unwrap_err();
    assert_eq!(error.code, "push_rejected", "{error}");
    assert_eq!(lab.ok("sync.status", json!({}))["remote"], Value::Null);
}

/// Another process applies to the native files during the push. The record of this round adds
/// the new baseline and changes nothing else.
#[test]
fn recording_a_push_keeps_what_another_process_wrote_meanwhile() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let sent = lab.head();
    // Everything recorded on this machine except the baseline.
    let kept = || {
        let mut files = BTreeMap::new();
        let mut dirs = vec![lab.home.join(".config/continuo/state")];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.extend((!path.ends_with("state/git")).then_some(path));
                } else {
                    files.insert(path.clone(), fs::read(path).unwrap());
                }
            }
        }
        files
    };
    let gate = lab.remote.stop("before", "receive", 1);
    let record = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let before = kept();
        let now = lab.ok("library.read", json!({"kind": "note", "id": RULES}));
        let edit = json!({"kind": "note", "id": RULES, "content": "# Paper rules\n\nFold twice.\n",
            "expected": now["version"]});
        // Plain text is applied to the agent as soon as it is saved.
        let calls = json!([["library.write", edit]]).to_string();
        assert!(lab.process(&calls).wait().unwrap().success());
        let answer = fs::read_to_string(lab.home.join("answer.json")).unwrap();
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(
            answer[0]["ok"]["apply"]["applied"][0]["id"], RULES,
            "{answer}"
        );
        let written = kept();
        assert!(written != before, "the other process wrote its state");
        drop(gate);
        round.join().unwrap().unwrap();
        assert!(kept() == written);
        answer[0]["ok"]["apply"]["record"].clone()
    });
    assert_eq!(lab.ok("sync.status", json!({}))["remote"], sent);
    let native = fs::read_to_string(lab.home.join(".claude/CLAUDE.md")).unwrap();
    assert!(native.contains("Fold twice."), "{native}");
    let receipts = lab.ok("local.receipts", json!({}));
    assert_eq!(receipts["receipts"][0]["record"], record, "{receipts}");
}

/// A stopped merge stays the one that was listed while later rounds look at the same remote.
#[test]
fn a_listed_conflict_survives_later_rounds() {
    let lab = Lab::live();
    let path = format!("notes/{RULES}.md");
    lab.note(RULES, "# Paper rules\n\nFold mine.\n");
    lab.remote.publish(&path, "# Paper rules\n\nFold theirs.\n");
    assert_eq!(lab.call("sync.run", json!({})).unwrap_err().code, "blocked");
    let listed = || lab.ok("sync.held", json!({}))["conflicts"][0]["version"].clone();
    let version = listed();
    assert!(version.is_string(), "{version}");
    assert_eq!(lab.background().unwrap_err().code, "blocked");
    assert_eq!(listed(), version);
    lab.ok(
        "sync.resolve",
        json!({"entry": format!("notes/{RULES}"), "choice": "local", "version": version}),
    );
    assert_eq!(lab.remote.main(), lab.head());
    assert!(lab.text(&lab.head(), &path).contains("mine"));
}

/// Deciding a conflict publishes, so it waits for a round that is on the network, and is told so
/// when it cannot. Everything it is decided on is still there afterwards.
#[test]
fn a_conflict_is_not_decided_beside_a_round() {
    let lab = Lab::live();
    lab.note(RULES, "# Paper rules\n\nFold mine.\n");
    lab.remote.publish(&format!("notes/{RULES}.md"), THEIRS);
    assert_eq!(lab.call("sync.run", json!({})).unwrap_err().code, "blocked");
    let version = lab.ok("sync.held", json!({}))["conflicts"][0]["version"].clone();
    let choice = json!({"entry": format!("notes/{RULES}"), "choice": "local", "version": version});
    let (head, remote) = (lab.head(), lab.remote.main());
    let gate = lab.remote.stop("before", "upload", 1);
    thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let error = lab.with(SHORT, "sync.resolve", choice.clone()).unwrap_err();
        assert_eq!(error.code, "syncing", "{error}");
        lab.with(SHORT, "sync.held", json!({})).unwrap();
        assert_eq!((lab.head(), lab.remote.main()), (head, remote));
        let waiting = s.spawn(|| lab.call("sync.resolve", choice.clone()));
        thread::sleep(Duration::from_millis(200));
        assert!(!waiting.is_finished());
        drop(gate);
        assert_eq!(round.join().unwrap().unwrap_err().code, "blocked");
        waiting.join().unwrap().unwrap();
    });
    assert_eq!(lab.remote.main(), lab.head());
    let text = lab.text(&lab.head(), &format!("notes/{RULES}.md"));
    assert!(text.contains("mine"), "{text}");
}

/// A stand-in for `gh` in front of another process of this machine; nothing reaches the network.
struct FakeGh<'a> {
    lab: &'a Lab,
    bin: PathBuf,
}

impl<'a> FakeGh<'a> {
    /// The remote was approved by its GitHub ID.
    fn approved(lab: &'a Lab) -> Self {
        let bin = lab.home.with_file_name("bin");
        fs::create_dir(&bin).unwrap();
        script(
            &bin.join("gh"),
            &format!("#!/bin/sh\n. \"{}/answer\"\n", bin.display()),
        );
        let gh = Self { lab, bin };
        let url = "https://github.com/fictional-owner/fictional-repo.git";
        let approved = gh.run(
            "printf '42\\tprivate\\n'\n",
            json!([["repo.remote", {"remote": url}]]),
        );
        assert!(approved["ok"].is_object(), "{approved}");
        gh
    }

    /// Git finds the approved address in `remote` instead; nothing else about it changes.
    fn leads_to(&self, remote: &Remote) {
        let real = Command::new("sh").args(["-c", "command -v git"]).output();
        let real = String::from_utf8(real.unwrap().stdout).unwrap();
        // Refused by `check_transport` when Git itself is told to, so Git is not told.
        script(
            &self.bin.join("git"),
            &format!(
                r#"#!/bin/bash
args=()
for arg; do
  case " $* " in *" --get-url "*) ;; *) [[ $arg == https://* ]] && arg="{}";; esac
  args+=("$arg")
done
exec "{}" "${{args[@]}}"
"#,
                remote.url(),
                real.trim()
            ),
        );
    }

    fn start(&self, gh: &str, calls: Value) -> Child {
        fs::write(self.bin.join("answer"), gh).unwrap();
        let path = format!("{}:{}", self.bin.display(), std::env::var("PATH").unwrap());
        self.lab.process_with(&calls.to_string(), |c| {
            c.env("PATH", &path);
        })
    }

    fn run(&self, gh: &str, calls: Value) -> Value {
        assert!(self.start(gh, calls).wait().unwrap().success());
        self.answer()
    }

    fn answer(&self) -> Value {
        let answer = fs::read(self.lab.home.join("answer.json")).unwrap();
        serde_json::from_slice::<Value>(&answer).unwrap()[0].clone()
    }
}

/// A GitHub remote whose identity cannot be verified: nothing is fetched, and the reason says
/// what to do. The stand-in answers as the real `gh` does.
#[test]
fn an_unverified_github_repository_says_why() {
    let lab = Lab::live();
    let gh = FakeGh::approved(&lab);
    let (head, native) = (lab.head(), lab.native());
    // Longer than what is kept of either output.
    let long = "printf '%0200000d' 0; printf '%0200000d' 0 >&2";
    for (answer, code, reason) in [
        (
            "echo 'error connecting to api.github.com' >&2; exit 1".to_owned(),
            "git_failed",
            "remote_unreachable",
        ),
        (
            "echo 'gh: Server Error (HTTP 502)' >&2; exit 1".into(),
            "git_failed",
            "remote_unreachable",
        ),
        ("exit 4".into(), "blocked", "github_login"),
        (
            format!("printf 'gh: Bad credentials (HTTP 401)\\nTry again\\n' >&2; {long}; exit 1"),
            "blocked",
            "github_login",
        ),
        (
            "echo 'gh: Not Found (HTTP 404)' >&2; exit 1".into(),
            "blocked",
            "repository_not_visible",
        ),
        (format!("{long}; exit 0"), "git_failed", "remote_unverified"),
    ] {
        let given = gh.run(&answer, json!([["sync.run", {}]]));
        assert_eq!(given["code"], code, "{answer:.90}: {given}");
        assert_eq!(given["details"]["reason"], reason, "{answer:.90}: {given}");
        let given = given.to_string();
        assert!(!given.contains("credentials"), "{given}");
    }
    for answer in ["printf '42\\tpublic\\n'\n", "printf '43\\tprivate\\n'\n"] {
        let given = gh.run(answer, json!([["sync.run", {}]]));
        assert_eq!(given["code"], "blocked", "{given}");
        assert!(given["details"]["reason"].is_null(), "{given}");
    }
    assert_eq!((lab.head(), lab.native()), (head, native));
}

/// An App opened from Finder has the system directories in PATH and nothing else. The real `gh`
/// is started where one is installed; its token is made up and its proxy leads nowhere, so it
/// asks neither a keychain nor GitHub.
#[test]
fn an_app_opened_from_finder_finds_gh() {
    const FINDER: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
    let lab = Lab::live();
    drop(FakeGh::approved(&lab));
    let gh = FINDER
        .split(':')
        .chain(["/opt/homebrew/bin", "/usr/local/bin"])
        .any(|dir| Path::new(dir).join("gh").exists());
    let done = lab
        .process_with(&json!([["sync.run", {}]]).to_string(), |c| {
            c.env("PATH", FINDER)
                .env("HOME", &lab.home)
                .env("XDG_CONFIG_HOME", lab.home.join(".config"))
                .env("GH_TOKEN", "fictional")
                .env("HTTPS_PROXY", "http://127.0.0.1:9")
                .env_remove("GH_CONFIG_DIR")
                .env_remove("NO_PROXY")
                .env_remove("no_proxy");
        })
        .wait();
    assert!(done.unwrap().success());
    let answer = fs::read(lab.home.join("answer.json")).unwrap();
    let given = &serde_json::from_slice::<Value>(&answer).unwrap()[0];
    let reason = if gh {
        "remote_unreachable"
    } else {
        "github_cli_missing"
    };
    assert_eq!(given["details"]["reason"], reason, "{given}");
}

/// The identity is asked for again right before the push. Whatever `gh` says about it then,
/// nothing is sent.
#[test]
fn a_github_repository_that_changed_before_the_push_gets_nothing() {
    let lab = Lab::live();
    let gh = FakeGh::approved(&lab);
    let elsewhere = lab.home.with_file_name("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let other = Remote::new(&elsewhere);
    lab.gated(&other);
    gh.leads_to(&other);
    let run = json!([["sync.run", {}]]);
    let ours = "printf '42\\tprivate\\n'\n";
    let first = gh.run(ours, run.clone());
    assert_eq!(first["ok"]["pushed"], true, "{first}");
    let before = other.main();
    assert_eq!(before, lab.head());
    lab.note("mine", "Mine.\n");
    let count = gh.bin.join("count");
    for (later, code, reason) in [
        ("exit 4", "blocked", json!("github_login")),
        (
            "echo 'gh: Server Error (HTTP 502)' >&2; exit 1",
            "git_failed",
            json!("remote_unreachable"),
        ),
        ("printf '42\\tpublic\\n'", "blocked", Value::Null),
        ("printf '43\\tprivate\\n'", "blocked", Value::Null),
    ] {
        let _ = fs::remove_file(&count);
        fs::write(other.gates.join("receive-calls"), "0").unwrap();
        let answer = format!(
            "echo x >> '{0}'\n[ $(wc -l < '{0}') -gt 1 ] && {{ {later}; exit; }}\n{ours}",
            count.display()
        );
        let given = gh.run(&answer, run.clone());
        assert_eq!(given["code"], code, "{later}: {given}");
        assert_eq!(given["details"]["reason"], reason, "{later}: {given}");
        assert_eq!(given["details"]["publication"], "not_published", "{given}");
        assert_eq!(fs::read_to_string(&count).unwrap(), "x\nx\n", "{later}");
        assert_eq!(
            (other.calls("receive").as_str(), other.main()),
            ("0", before.clone())
        );
    }
    let done = gh.run(ours, run);
    assert_eq!(done["ok"]["pushed"], true, "{done}");
    assert_eq!(other.main(), lab.head());
}

/// `gh` is over at once and leaves a process that keeps its output open: the limit of ten
/// seconds holds for reading as well, and the round is free after it.
#[test]
fn what_gh_leaves_behind_cannot_hold_the_round() {
    let lab = Lab::live();
    let gh = FakeGh::approved(&lab);
    let pid = gh.bin.join("pid");
    let start = Instant::now();
    let given = gh.run(
        &format!("sleep 600 &\necho $! > \"{}\"\nexit 0\n", pid.display()),
        json!([["sync.run", {}]]),
    );
    let took = start.elapsed();
    assert_eq!(given["details"]["reason"], "remote_unreachable", "{given}");
    assert!(took < TURN, "{took:?}");
    drop(lab.service(Duration::ZERO).env().round().unwrap());
    let pid = fs::read_to_string(pid).unwrap();
    until("the end of what was left", || !alive(pid.trim()));
}

/// What another device changed; plain text that a round applies on its own.
const THEIRS: &str = "# Paper rules\n\nFold theirs.\n";

/// Run a round that stops at `gate`, change the remote there, and let it go on. Nothing of what
/// was fetched may reach this machine.
fn discarded(lab: &Lab, gate: Gate, change: impl FnOnce()) -> Error {
    let before = (lab.head(), lab.native(), lab.baseline());
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        change();
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!((lab.head(), lab.native(), lab.baseline()), before);
    error
}

/// The repository at the approved address is another one by the time its commits arrive.
#[test]
fn a_remote_replaced_during_the_fetch_brings_nothing_in() {
    let lab = Lab::live();
    let other = lab.remote.copy("other.git");
    other.publish(&format!("notes/{RULES}.md"), THEIRS);
    // Before it is asked for its main.
    let gate = lab.remote.stop("before", "upload", 1);
    let error = discarded(&lab, gate, || lab.remote.swap(&other));
    assert_eq!(error.code, "blocked", "{error}");
    lab.remote.swap(&other);
    // Between that and the transfer: the replacement has the same commit and more.
    lab.remote.publish("notes/arrival.md", "Arrived.\n");
    let other = lab.remote.copy("again.git");
    let gate = lab.remote.stop("after", "upload", 1);
    let error = discarded(&lab, gate, || lab.remote.swap(&other));
    assert_eq!(error.code, "blocked", "{error}");
    lab.remote.swap(&other);
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.head(), lab.remote.main());
}

/// `main` is deleted, reset or moved on after its commits were handed out.
#[test]
fn a_main_that_moved_during_the_fetch_is_not_applied() {
    let lab = Lab::live();
    let before = lab.head();
    let theirs = lab.remote.publish(&format!("notes/{RULES}.md"), THEIRS);
    for (to, code) in [
        (None, "push_rejected"),
        (Some(before.as_str()), "plan_changed"),
    ] {
        let gate = lab.remote.stop("after", "upload", 2);
        let error = discarded(&lab, gate, || lab.remote.set_main(to));
        assert_eq!(error.code, code, "{error}");
        lab.remote.set_main(Some(&theirs));
        let fetched = ["for-each-ref", "refs/continuo/fetched"];
        assert_eq!(git(&lab.staging_dir(), &fetched), "", "it was dropped");
    }
    // Another device published once more, for example that this one was revoked.
    let gate = lab.remote.stop("after", "upload", 2);
    let error = discarded(&lab, gate, || {
        lab.remote.publish("notes/arrival.md", "Arrived.\n");
    });
    assert_eq!(error.code, "plan_changed", "{error}");
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.head(), lab.remote.main());
    assert!(lab.native().contains("Fold theirs."), "{}", lab.native());
}

/// What was verified before a long wait for the transaction lock is verified again after it.
#[test]
fn a_long_wait_for_the_lock_asks_the_remote_again() {
    let lab = Lab::live();
    lab.remote.publish(&format!("notes/{RULES}.md"), THEIRS);
    let (head, native) = (lab.head(), lab.native());
    // The last question before the lock.
    let gate = lab.remote.stop("after", "upload", 3);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let held = lab.lock();
        drop(gate);
        // The round only gets in line once Git has ended; the rest is well over the limit.
        thread::sleep(Duration::from_secs(8));
        lab.remote.set_main(None);
        drop(held);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "push_rejected", "{error}");
    assert_eq!((lab.head(), lab.native()), (head.clone(), native));
    assert_eq!(lab.baseline(), head);
}

/// Others keep this machine busy after every one of the three looks at the remote: the round
/// gives up with nothing changed, and the next one starts over.
#[test]
fn a_round_that_never_gets_its_turn_gives_up() {
    let lab = Lab::live();
    let theirs = lab.remote.publish(&format!("notes/{RULES}.md"), THEIRS);
    let before = (lab.head(), lab.native(), lab.baseline());
    let mut gate = lab.remote.stop("after", "upload", 3);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        for look in 4..=6 {
            gate.reached();
            let held = lab.lock();
            gate = lab.remote.gate(&format!("after-upload-{look}"));
            // As above: well over the limit once the round is in line.
            thread::sleep(Duration::from_secs(8));
            drop(held);
        }
        gate.reached();
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "busy", "{error}");
    assert_eq!(lab.remote.calls("upload"), "6");
    assert_eq!((lab.head(), lab.native(), lab.baseline()), before);
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.head(), theirs);
    assert!(lab.native().contains("Fold theirs."), "{}", lab.native());
}

/// The push itself compares the old `main`: whatever happened to it since the last question,
/// it is not created again, fast-forwarded or overwritten.
#[test]
fn a_push_never_moves_another_main_than_the_one_it_was_checked_against() {
    let lab = Lab::live();
    lab.note("earlier", "Earlier.\n");
    lab.ok("sync.run", json!({}));
    let base = lab.head();
    lab.note("mine", "Mine.\n");
    let parent = git(&lab.remote.dir, &["rev-parse", "main~1"]);
    let tree = format!("{base}^{{tree}}");
    let root = git(&lab.remote.dir, &["commit-tree", &tree, "-m", "new root"]);
    let fork = lab.remote.publish("notes/theirs.md", "Theirs.\n");
    lab.remote.set_main(Some(&base));
    // Before the remote announces its main to the push, and after it did.
    for late in [false, true] {
        for to in [None, Some(&parent), Some(&root), Some(&fork)] {
            let gate = match late {
                false => lab.remote.stop("before", "receive", 1),
                true => lab.remote.stop_update(),
            };
            let error = thread::scope(|s| {
                let round = s.spawn(|| lab.call("sync.run", json!({})));
                gate.reached();
                lab.remote.set_main(to.map(String::as_str));
                drop(gate);
                round.join().unwrap()
            });
            let error = error.expect_err(&format!("late {late}, {to:?}"));
            assert_eq!(error.code, "push_rejected", "{error}");
            assert_eq!(lab.remote.tip().as_ref(), to);
            assert_eq!(lab.baseline(), base);
            lab.remote.set_main(Some(&base));
        }
    }
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    assert_eq!(lab.remote.main(), lab.head());
}

/// The first publication creates `main`; even an ancestor that appeared there meanwhile was put
/// there by somebody else.
#[test]
fn a_first_push_only_creates_main() {
    let lab = Lab::empty();
    lab.note("first", "First.\n");
    let earlier = lab.head();
    lab.note("second", "Second.\n");
    for late in [false, true] {
        let gate = match late {
            false => lab.remote.stop("before", "receive", 1),
            true => lab.remote.stop_update(),
        };
        let from = lab.staging_dir();
        let error = thread::scope(|s| {
            let round = s.spawn(|| lab.call("sync.run", json!({})));
            gate.reached();
            let there = format!("{earlier}:refs/heads/main");
            git(
                &lab.remote.dir,
                &["fetch", "-q", from.to_str().unwrap(), &there],
            );
            drop(gate);
            round.join().unwrap().unwrap_err()
        });
        assert_eq!(error.code, "push_rejected", "{error}");
        assert_eq!(lab.remote.main(), earlier);
        lab.remote.set_main(None);
    }
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.remote.main(), lab.head());
}

/// A branch or tag may be named like the ID of a commit. Git would push what it points to.
#[test]
fn a_ref_named_like_the_commit_does_not_change_what_is_sent() {
    for kind in ["heads", "tags"] {
        let lab = Lab::live();
        lab.note("first", "First.\n");
        let sent = lab.head();
        let gate = lab.remote.stop("before", "upload", 2);
        let done = thread::scope(|s| {
            let round = s.spawn(|| lab.call("sync.run", json!({})));
            gate.reached();
            lab.note("second", "Second.\n");
            let name = format!("refs/{kind}/{sent}");
            git(&lab.staging_dir(), &["update-ref", &name, "main"]);
            drop(gate);
            round.join().unwrap().unwrap()
        });
        assert_eq!(lab.remote.main(), sent, "{kind}");
        assert_eq!(done["remote"], sent);
        assert_eq!(done["unpushed"], 1, "{done}");
    }
}

/// This machine's Git settings may send a push somewhere else than the address that was
/// approved. Nothing is sent anywhere then, also when the setting appears during the round.
#[test]
fn settings_that_lead_away_from_the_approved_address_are_refused() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let before = lab.remote.main();
    let other = lab.remote.copy("other.git");
    let url = lab.remote.url();
    let named = |key: &str| format!("remote.{url}.{key}");
    let set = |key: &str, values: &[&str]| {
        for value in values {
            git(&lab.staging_dir(), &["config", "--add", key, value]);
        }
    };
    let clear = |key: &str| git(&lab.staging_dir(), &["config", "--unset-all", key]);
    let refused = |error: Error| {
        assert_eq!(error.code, "blocked", "{error}");
        assert_eq!(error.details.unwrap()["reason"], "git_settings");
        assert_eq!(
            (lab.remote.main(), other.main()),
            (before.clone(), before.clone())
        );
        assert_eq!(lab.baseline(), before);
    };
    let elsewhere = other.url();
    for (key, values) in [
        (named("pushurl"), vec![elsewhere.as_str()]),
        (named("pushurl"), vec![url.as_str(), elsewhere.as_str()]),
        (named("pushurl"), vec![url.as_str(), url.as_str()]),
        (named("url"), vec![elsewhere.as_str()]),
        (named("vcs"), vec!["paper"]),
        (named("proxy"), vec!["http://127.0.0.1:9"]),
        (format!("url.{elsewhere}.insteadOf"), vec![url.as_str()]),
        (format!("url.{elsewhere}.pushInsteadOf"), vec![url.as_str()]),
        ("core.sshCommand".into(), vec!["/usr/bin/false"]),
        ("http.proxy".into(), vec!["http://127.0.0.1:9"]),
    ] {
        set(&key, &values);
        refused(lab.call("sync.run", json!({})).unwrap_err());
        clear(&key);
    }
    // After the last question to the remote, before the push.
    let key = named("pushurl");
    let gate = lab.remote.stop("after", "upload", 2);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        set(&key, &[&elsewhere]);
        drop(gate);
        round.join().unwrap().unwrap_err()
    });
    refused(error);
    // The approved address, said once more, changes nothing.
    clear(&key);
    set(&key, &[&url]);
    assert_eq!(lab.ok("sync.run", json!({}))["pushed"], true);
    assert_eq!(lab.remote.main(), lab.head());
}

/// The service is killed while Git is still pushing. Nobody else talks to the remote before
/// that push is over, and then it is looked up instead of repeated.
#[test]
fn a_push_that_outlives_its_service_keeps_the_round() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let sent = lab.head();
    let gate = lab.remote.stop("before", "receive", 1);
    let mut child = lab.process(&json!([["sync.run", {}]]).to_string());
    gate.reached();
    child.kill().unwrap();
    child.wait().unwrap();
    let round = || lab.service(SHORT).env().round().map(drop);
    assert_eq!(round().expect_err("the push goes on").code, "syncing");
    // Only that one: everything on this machine goes on.
    drop(lab.service(SHORT).env().lock().unwrap());
    lab.with(SHORT, "library.list", json!({})).unwrap();
    drop(gate);
    let next = lab.ok("sync.run", json!({}));
    assert_eq!(lab.remote.main(), sent);
    assert_eq!(
        (&next["pushed"], &next["unpushed"]),
        (&json!(false), &json!(0)),
        "{next}"
    );
    assert_eq!(lab.remote.calls("receive"), "1");
    assert_eq!(lab.baseline(), sent);
    round().unwrap();
}

/// The same for an operation that holds both locks while it pushes: the transaction lock goes
/// with the service.
#[test]
fn a_push_that_outlives_its_service_never_keeps_the_transaction_lock() {
    let lab = Lab::live();
    let path = format!("notes/{RULES}.md");
    lab.note(RULES, "# Paper rules\n\nFold mine.\n");
    lab.remote.publish(&path, THEIRS);
    assert_eq!(lab.call("sync.run", json!({})).unwrap_err().code, "blocked");
    let version = lab.ok("sync.held", json!({}))["conflicts"][0]["version"].clone();
    let choice = json!({"entry": format!("notes/{RULES}"), "choice": "local", "version": version});
    let gate = lab.remote.stop("before", "receive", 1);
    let mut child = lab.process(&json!([["sync.resolve", choice]]).to_string());
    gate.reached();
    child.kill().unwrap();
    child.wait().unwrap();
    drop(lab.service(SHORT).env().lock().unwrap());
    let error = lab.service(SHORT).env().round().map(drop);
    assert_eq!(error.expect_err("the push goes on").code, "syncing");
    drop(gate);
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.remote.main(), lab.head());
    assert!(lab.text(&lab.head(), &path).contains("mine"));
}

/// Two processes, not two threads: the second waits for the first, and is told what it did.
#[test]
fn rounds_of_two_processes_take_turns() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    let run = json!([["sync.run", {}]]).to_string();
    let gate = lab.remote.stop("before", "receive", 1);
    let mut first = lab.process(&run);
    gate.reached();
    let round = lab.service(SHORT).env().round().map(drop);
    assert_eq!(round.unwrap_err().code, "syncing");
    let mut second = lab.process(&run);
    thread::sleep(Duration::from_millis(500));
    assert!(second.try_wait().unwrap().is_none());
    drop(gate);
    assert!(first.wait().unwrap().success());
    assert!(second.wait().unwrap().success());
    assert_eq!(lab.remote.calls("receive"), "1");
    assert_eq!(lab.remote.main(), lab.head());
    assert_eq!(lab.ok("sync.status", json!({}))["unpushed"], 0);
}

/// Cancelled before the push started: what was merged stays, nothing is sent. Cancelled during
/// it: Git is ended and the remote is asked what became of it.
#[test]
fn a_cancelled_round_never_starts_a_push() {
    let lab = Lab::live();
    lab.remote.publish("notes/arrival.md", "Arrived.\n");
    lab.note("mine", "Mine.\n");
    let cancelled = |gate: Gate| {
        let cancel = Cancel::new();
        let caller = Caller::mcp(Policy::FULL).with_cancel(cancel.clone());
        thread::scope(|s| {
            let round = s.spawn(|| lab.service(TURN).call(&caller, "sync.run", json!({})));
            gate.reached();
            cancel.cancel();
            until("the end of the round", || round.is_finished());
            let ended = round.join().unwrap();
            drop(gate);
            ended
        })
    };
    let before = lab.remote.main();
    // Look, fetch, look again; the fourth question belongs to the push.
    fs::write(lab.remote.gates.join("receive-calls"), "0").unwrap();
    let error = cancelled(lab.remote.stop("before", "upload", 4)).unwrap_err();
    assert_eq!(error.code, "cancelled", "{error}");
    let details = error.details.unwrap();
    assert_eq!(details["publication"], "not_published", "{details}");
    assert_eq!(details["received"], true, "{details}");
    assert_eq!(lab.remote.calls("receive"), "0");
    assert_eq!(lab.remote.main(), before);
    lab.text(&lab.head(), "notes/arrival.md");
    assert_eq!(lab.baseline(), before);

    let error = cancelled(lab.remote.stop("before", "receive", 1)).unwrap_err();
    assert_eq!(error.code, "cancelled", "{error}");
    let details = error.details.unwrap();
    assert_eq!(details["publication"], "unknown", "{details}");
    assert_eq!(lab.remote.main(), before);

    // It had arrived already.
    let done = cancelled(lab.remote.stop("after", "receive", 1)).unwrap();
    assert_eq!(
        (&done["pushed"], &done["recorded"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(lab.remote.main(), lab.head());
    assert_eq!(lab.baseline(), lab.head());
}

/// The remote has received everything and takes a while to move its `main`; this side gave up
/// meanwhile. Looking at once finds the old value, which proves nothing.
#[test]
fn a_push_that_arrives_late_is_never_called_not_sent() {
    let lab = Lab::live();
    lab.remote.flag("detached-receive");
    for code in ["cancelled", "git_failed"] {
        lab.note("mine", &format!("Mine, {code}.\n"));
        let (before, sent) = (lab.remote.main(), lab.head());
        let cancel = Cancel::new();
        let caller = Caller::mcp(Policy::FULL).with_cancel(cancel.clone());
        let env = ServiceEnv::new(lab.home.clone(), LegacyDirs::new(&lab.home, None)).unwrap();
        let service = Service::new(env.with_network_limit(match code {
            "cancelled" => TURN * 6,
            _ => Duration::from_secs(20),
        }));
        let gate = lab.remote.stop_update();
        let error = thread::scope(|s| {
            let round = s.spawn(|| service.call(&caller, "sync.run", json!({})));
            gate.reached();
            if code == "cancelled" {
                cancel.cancel();
            }
            round.join().unwrap().unwrap_err()
        });
        assert_eq!(error.code, code, "{error}");
        assert!(error.message.contains("还不能确定有没有推上去"), "{error}");
        assert_eq!(error.details.unwrap()["publication"], "unknown");
        assert_eq!(lab.remote.main(), before);
        fs::write(lab.remote.gates.join("receive-calls"), "0").unwrap();
        drop(gate);
        until("the server", || lab.remote.main() == sent);
        let next = lab.ok("sync.run", json!({}));
        assert_eq!(
            (&next["pushed"], &next["unpushed"]),
            (&json!(false), &json!(0)),
            "{next}"
        );
        assert_eq!(lab.remote.calls("receive"), "0", "never pushed again");
        assert_eq!((lab.head(), lab.baseline()), (sent.clone(), json!(sent)));
    }
}

/// The push arrived, and then this machine could not write that down. The failure says both.
#[test]
fn a_push_that_cannot_be_recorded_is_still_reported() {
    let lab = Lab::live();
    lab.note("mine", "Mine.\n");
    lab.note("more", "More.\n");
    let sent = lab.head();
    let record = lab.home.join(".config/continuo/state/git/remote.json");
    let aside = record.with_extension("aside");
    let gate = lab.remote.stop("before", "receive", 1);
    let error = thread::scope(|s| {
        let round = s.spawn(|| lab.call("sync.run", json!({})));
        gate.reached();
        let held = lab.lock();
        fs::rename(&record, &aside).unwrap();
        drop(gate);
        until("the push", || lab.remote.main() == sent);
        drop(held);
        round.join().unwrap().unwrap_err()
    });
    assert_eq!(error.code, "blocked", "{error}");
    let details = error.details.unwrap();
    assert_eq!(details["publication"], "published", "{details}");
    assert_eq!(details["remote"], sent, "{details}");
    assert_eq!(details["sent"], 2, "{details}");
    assert_eq!(details["recorded"], false, "{details}");
    fs::rename(&aside, &record).unwrap();
    let next = lab.ok("sync.run", json!({}));
    assert_eq!(
        (&next["pushed"], &next["sent"], &next["unpushed"]),
        (&json!(false), &json!(0), &json!(0)),
        "{next}"
    );
}
