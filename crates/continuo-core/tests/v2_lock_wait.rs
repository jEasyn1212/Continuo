//! The one local transaction lock between calls: reads that need it wait for each other and for
//! a write instead of answering `busy`, see the library before or after a write and never a mix,
//! and a write that waited is judged again on what it finds.
//!
//! Every test uses a temporary HOME with a fictional Claude Code configuration. Waits are set
//! per test: a minute where the call must get its turn, milliseconds where it must not.
#![cfg(unix)]

use continuo_core::{
    v2::{
        contract::{
            Caller, Cancel, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy,
        },
        service::{Service, ServiceEnv},
    },
    Error,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Barrier,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// Long enough for every read in line on a busy machine.
const TURN: Duration = Duration::from_secs(240);
/// For an answer that does not wait its turn: far less than [`TURN`], which is how long it would
/// take otherwise.
const SOON: Duration = Duration::from_secs(30);
/// For the calls that all start together: the last one's turn takes all of them.
const LINE: Duration = Duration::from_secs(2400);
const SHORT: Duration = Duration::from_millis(50);
const RULES: &str = "claude-code-instructions";

/// Reads that need the transaction lock and succeed on a machine nobody edited by hand.
fn answered_reads() -> Vec<(&'static str, Value)> {
    vec![
        ("library.list", json!({})),
        ("library.read", json!({"kind": "note", "id": RULES})),
        (
            "library.preview",
            json!({"action": "write", "kind": "note", "id": "fold", "content": "Fold.\n"}),
        ),
        ("adapter.list", json!({})),
        ("sync.held", json!({})),
        // What leaves with the old layout comes from the receipts.
        ("layout.preview_switch", json!({"layout": "default"})),
        ("compose.preview", json!({})),
        ("layout.preview_vars", json!({"vars": {"desk": "~/desk"}})),
        ("local.plan", json!({})),
        ("local.status", json!({})),
        ("local.takeover_preview", json!({})),
    ]
}

/// Previews that answer by what they find: as everything was applied, and after a hand edit.
fn previews() -> Vec<(&'static str, Value, &'static str, &'static str)> {
    vec![
        ("local.rollback_preview", json!({}), "ok", "external_change"),
        (
            "local.reclaim_preview",
            json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": "reclaim"}),
            "blocked",
            "ok",
        ),
        // Nothing was interrupted: an empty answer, under the lock.
        ("local.recover_preview", json!({}), "ok", "ok"),
        // No takeover happened here: found under the lock, like everything else.
        (
            "local.takeover_revert_preview",
            json!({"batch": "00000000-0000-0000-0000-000000000000"}),
            "not_found",
            "not_found",
        ),
    ]
}

/// Every read that needs the transaction lock.
fn locked_reads() -> Vec<(&'static str, Value)> {
    let previews = previews()
        .into_iter()
        .map(|(method, params, ..)| (method, params));
    answered_reads().into_iter().chain(previews).collect()
}

struct Yes;
impl LocalConfirmer for Yes {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

/// Approves after running a step, as a person who takes a while.
struct After<F: Fn() + Send + Sync>(F);
impl<F: Fn() + Send + Sync> LocalConfirmer for After<F> {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        (self.0)();
        Yes.confirm(request)
    }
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

struct Lab {
    _tmp: TempDir,
    home: PathBuf,
}

impl Lab {
    /// A machine that imported its Claude Code instructions, not applied yet.
    fn imported() -> Self {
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
        fs::write(home.join(".claude/CLAUDE.md"), note(0)).unwrap();
        let lab = Self { _tmp: tmp, home };
        let service = lab.service(TURN);
        ok(
            &service,
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk"}),
        );
        let mut source = json!({"agent": "claude-code", "root": "~/.claude"});
        let preview = ok(&service, "import.preview", source.clone());
        source["preview"] = preview["digest"].clone();
        ok(&service, "import.commit", source);
        lab
    }

    fn live() -> Self {
        let lab = Self::imported();
        let service = lab.service(TURN);
        let plan = ok(&service, "local.plan", json!({}))["binding"].clone();
        service
            .call(&person(Yes), "local.apply", json!({"plan": plan}))
            .unwrap();
        lab
    }

    /// The service of this machine, waiting at most `wait` for the lock.
    fn service(&self, wait: Duration) -> Service {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        Service::new(env.with_lock_wait(wait))
    }

    /// A reviewed library change by another operation of this machine.
    fn reviewed(&self, text: &str) {
        let library = self.home.join("library");
        fs::write(library.join(format!("notes/{RULES}.md")), text).unwrap();
        git(&library, &["commit", "--quiet", "-a", "-m", "edit: other"]);
        let head = git(&library, &["rev-parse", "HEAD"]);
        git(
            &self.home.join(".config/continuo/staging"),
            &["update-ref", "refs/heads/main", &head],
        );
    }
}

fn note(n: usize) -> String {
    format!("# Paper rules\n\nFold {n} sheets.\n")
}

fn person(confirmer: impl LocalConfirmer + 'static) -> Caller {
    Caller::cli_interactive(Policy::FULL, Box::new(confirmer))
}

fn call(service: &Service, method: &str, params: Value) -> Result<Value, Error> {
    service.call(&Caller::cli_batch(Policy::FULL), method, params)
}

fn ok(service: &Service, method: &str, params: Value) -> Value {
    call(service, method, params).unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
}

/// Holds the lock on another thread until dropped.
struct Holder(Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>);
impl Holder {
    fn new(lab: &Lab) -> Self {
        let service = lab.service(TURN);
        let (release, wait) = mpsc::channel();
        let (ready, held) = mpsc::channel();
        let thread = thread::spawn(move || {
            let _lock = service.env().lock().unwrap();
            ready.send(()).unwrap();
            let _ = wait.recv();
        });
        held.recv().unwrap();
        Self(Some((release, thread)))
    }
}
impl Drop for Holder {
    fn drop(&mut self) {
        if let Some((release, thread)) = self.0.take() {
            drop(release);
            thread.join().unwrap();
        }
    }
}

/// Every call twice at the same time; each has to answer `ok` or its error code.
fn all_at_once(service: &Service, reads: &[(&str, Value, &str)]) {
    let start = Barrier::new(reads.len() * 2);
    thread::scope(|s| {
        for (method, params, expected) in reads.iter().chain(reads) {
            let start = &start;
            s.spawn(move || {
                start.wait();
                let answer = match call(service, method, params.clone()) {
                    Ok(_) => "ok".to_owned(),
                    Err(e) => e.code,
                };
                assert_eq!(&answer, expected, "{method}");
            });
        }
    });
}

#[test]
fn reads_at_the_same_time_all_succeed() {
    let lab = Lab::live();
    let reads: Vec<_> = answered_reads()
        .into_iter()
        .map(|(method, params)| (method, params, "ok"))
        .collect();
    all_at_once(&lab.service(LINE), &reads);
}

/// The lock changes none of these answers: beside each other they are what each is alone.
#[test]
fn previews_at_the_same_time_answer_by_what_they_find() {
    let lab = Lab::live();
    let service = lab.service(LINE);
    for edited in [false, true] {
        if edited {
            let native = lab.home.join(".claude/CLAUDE.md");
            let text = fs::read_to_string(&native).unwrap();
            fs::write(&native, text.replace("Fold", "Cut")).unwrap();
        }
        // A hand edit is never planned over; everything else is still read.
        let reads = answered_reads().into_iter().map(|(method, params)| {
            let blocked = edited && method == "local.plan";
            (
                method,
                params,
                if blocked { "external_change" } else { "ok" },
            )
        });
        let previews = previews()
            .into_iter()
            .map(|(method, params, clean, by_hand)| {
                (method, params, if edited { by_hand } else { clean })
            });
        all_at_once(&service, &reads.chain(previews).collect::<Vec<_>>());
    }
}

#[test]
fn a_read_beside_a_write_sees_before_or_after_never_a_mix() {
    let lab = Lab::live();
    let service = lab.service(TURN);
    let done = AtomicBool::new(false);
    let all: Vec<String> = (0..=2).map(note).collect();
    thread::scope(|s| {
        for method in [
            "library.read",
            "local.status",
            "local.plan",
            "local.receipts",
        ] {
            let (service, done, all) = (&service, &done, &all);
            s.spawn(move || {
                let mut rounds = 0;
                while !done.load(Ordering::SeqCst) || rounds == 0 {
                    rounds += 1;
                    match method {
                        "library.read" => {
                            let v = ok(service, method, json!({"kind": "note", "id": RULES}));
                            let text = v["content"].as_str().unwrap();
                            assert!(all.iter().any(|t| t == text), "{v}");
                        }
                        // Every write is applied to the native file in the same transaction, so
                        // the file and the library always agree.
                        "local.status" => {
                            let v = ok(service, method, json!({}));
                            assert_eq!(v["unavailable"], json!([]), "{v}");
                            let regions = v["targets"][0]["regions"].as_array().unwrap();
                            assert!(!regions.is_empty(), "{v}");
                            for region in regions {
                                assert_eq!(region["status"], "clean", "{v}");
                            }
                        }
                        // Read without the lock: a record without its receipt, or a file that is
                        // written already with a record that is not, would leave the write out.
                        "local.receipts" => {
                            let v = ok(service, method, json!({}));
                            assert_eq!(v["receipts"][0]["latest"], true, "{v}");
                        }
                        _ => {
                            let v = ok(service, method, json!({}));
                            for file in v["files"].as_array().unwrap() {
                                assert_eq!(file["change"], "unchanged", "{v}");
                            }
                        }
                    }
                }
            });
        }
        let writes = s.spawn(|| {
            for text in &all[1..] {
                let entry = json!({"kind": "note", "id": RULES});
                let version = ok(&service, "library.read", entry.clone())["version"].clone();
                let mut write = entry;
                write["content"] = json!(text);
                write["expected"] = version;
                let v = ok(&service, "library.write", write);
                assert_eq!(v["apply"]["held"], json!([]), "{v}");
            }
        });
        let written = writes.join();
        done.store(true, Ordering::SeqCst);
        written.unwrap();
    });
}

#[test]
fn a_write_that_waited_is_judged_on_what_it_finds() {
    let lab = Lab::live();
    let service = lab.service(TURN);
    let mut write = json!({"kind": "note", "id": RULES, "content": note(1)});
    write["expected"] = ok(
        &service,
        "library.read",
        json!({"kind": "note", "id": RULES}),
    )["version"]
        .clone();
    thread::scope(|s| {
        let other = Holder::new(&lab);
        let waiting = s.spawn(|| call(&service, "library.write", write.clone()));
        thread::sleep(Duration::from_millis(300));
        assert!(!waiting.is_finished(), "the write waits for the lock");
        lab.reviewed(&note(2));
        drop(other);
        assert_eq!(waiting.join().unwrap().unwrap_err().code, "plan_changed");
    });
    let kept = ok(
        &service,
        "library.read",
        json!({"kind": "note", "id": RULES}),
    );
    assert_eq!(kept["content"], note(2).as_str());
}

/// The person takes their time: others use the lock meanwhile, and what they changed is found.
#[test]
fn nothing_is_locked_while_a_person_decides_and_the_plan_is_checked_again() {
    let lab = Arc::new(Lab::live());
    let service = lab.service(TURN);
    let entry = json!({"kind": "note", "id": RULES});
    let mut delete = entry.clone();
    delete["expected"] = ok(&service, "library.read", entry.clone())["version"].clone();
    let asked = Arc::new(AtomicBool::new(false));
    let deciding = {
        let (lab, asked) = (lab.clone(), asked.clone());
        After(move || {
            // Refused at once if the call that is asking held the lock.
            drop(lab.service(Duration::ZERO).env().lock().unwrap());
            lab.reviewed(&note(3));
            asked.store(true, Ordering::SeqCst);
        })
    };
    let e = service
        .call(&person(deciding), "library.delete", delete)
        .unwrap_err();
    assert!(asked.load(Ordering::SeqCst), "the person was asked");
    assert_eq!(e.code, "plan_changed", "{e}");
    let kept = ok(&service, "library.read", entry);
    assert_eq!(kept["content"], note(3).as_str());
}

#[test]
fn only_locked_calls_run_out_and_only_after_their_limit() {
    let lab = Lab::live();
    let other = Holder::new(&lab);
    let service = lab.service(SHORT);
    let mut write = locked_reads();
    write.push((
        "library.write",
        json!({"kind": "note", "id": "fold", "content": "Fold.\n"}),
    ));
    for (method, params) in write {
        let started = Instant::now();
        let e = call(&service, method, params).unwrap_err();
        assert_eq!(e.code, "busy", "{method}");
        assert!(started.elapsed() >= SHORT, "{method}");
    }
    // These never need the lock; one that starts to must be registered as a locked read.
    for (method, params) in [
        ("system.version", json!({})),
        ("sync.status", json!({})),
        ("sync.check", json!({})),
        ("layout.list", json!({})),
        ("layout.vars", json!({})),
        ("local.receipts", json!({})),
        ("local.scan", json!({})),
        ("device.list", json!({})),
        ("secret.list", json!({})),
        (
            "import.preview",
            json!({"agent": "claude-code", "root": "~/.claude"}),
        ),
    ] {
        ok(&service, method, params);
    }
    drop(other);
    ok(&service, "sync.held", json!({}));
}

#[test]
fn waiting_ends_when_the_call_is_cancelled() {
    let lab = Lab::live();
    let _other = Holder::new(&lab);
    let service = lab.service(TURN);
    let cancel = Cancel::new();
    let cancelled = std::sync::OnceLock::new();
    thread::scope(|s| {
        for (method, params) in [
            ("sync.held", json!({})),
            (
                "library.write",
                json!({"kind": "note", "id": "fold", "content": "Fold.\n"}),
            ),
        ] {
            let caller = Caller::mcp(Policy::FULL).with_cancel(cancel.clone());
            let (service, cancelled) = (&service, &cancelled);
            s.spawn(move || {
                let e = service.call(&caller, method, params).unwrap_err();
                assert_eq!(e.code, "cancelled", "{method}");
                let since: &Instant = cancelled.get().expect("not before it was cancelled");
                assert!(since.elapsed() < SOON, "{method}");
            });
        }
        thread::sleep(Duration::from_millis(200));
        cancelled.set(Instant::now()).unwrap();
        cancel.cancel();
    });
}

/// Rounds a timer starts never pile up behind a long operation.
#[test]
fn a_background_round_does_not_wait() {
    let lab = Lab::live();
    let other = Holder::new(&lab);
    let service = lab.service(TURN);
    let background = Caller::background(Policy::FULL);
    let started = Instant::now();
    let e = service
        .call(&background, "sync.run", json!({}))
        .unwrap_err();
    assert_eq!(e.code, "busy");
    assert!(started.elapsed() < SOON);
    drop(other);
    service.call(&background, "sync.run", json!({})).unwrap();
}

/// A machine without a library: a read says so and creates nothing.
#[test]
fn a_locked_read_before_the_library_exists_leaves_no_state() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let service = Service::new(env);
    for (method, params) in locked_reads() {
        let result = call(&service, method, params);
        if method == "adapter.list" {
            // The adapters this build ships need no library.
            result.unwrap();
        } else {
            assert_eq!(result.unwrap_err().code, "not_found", "{method}");
        }
    }
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
}
