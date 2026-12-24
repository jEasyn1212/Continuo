//! A publication whose push got no answer: encrypting, publishing secrets, trusting and removing
//! a device. The next round asks the remote what became of it and finishes or withdraws it, by
//! itself and without asking the person again.
use super::*;

mod ways_out;

const VALUE: &str = "mock-paper-secret-for-rounds";

/// Types a secret as well.
struct Typing;
impl LocalConfirmer for Typing {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        Yes.confirm(request)
    }
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        Some(Arc::new(Typing))
    }
}
impl LocalInput for Typing {
    fn retype(&self, shown: &SecretString) -> continuo_core::Result<SecretString> {
        Ok(shown.clone())
    }
    fn passphrase(&self) -> continuo_core::Result<SecretString> {
        unreachable!("no test recovers a key")
    }
    fn value(&self, _: &str) -> continuo_core::Result<Secret> {
        Ok(Secret::new(VALUE.as_bytes().to_vec()))
    }
}

struct Desk {
    lab: Lab,
    second: Service,
}

/// The four publications, in an order in which each can follow the one before.
fn operations() -> [(&'static str, Value); 4] {
    [
        ("library.encrypt", json!({"kind": "note", "id": "mine"})),
        ("secret.publish", json!({})),
        ("device.approve", json!({"device": "second-desk"})),
        ("device.revoke", json!({"device": "second-desk"})),
    ]
}

impl Desk {
    /// A device with recipients, a note nobody saved yet, the draft of a secret, and the
    /// request of a second device.
    fn new() -> Self {
        let lab = Lab::live();
        lab.ok("device.setup", json!({"backend": "file"}));
        lab.ok("recovery.create", json!({}));
        let home = lab.home.with_file_name("second");
        fs::create_dir(&home).unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let desk = Self {
            second: Service::new(env.with_lock_wait(TURN)),
            lab,
        };
        let url = desk.lab.remote.url();
        desk.second(
            "repo.join",
            json!({"repo": "~/library", "device": "second-desk", "remote": url}),
        );
        desk.second("device.setup", json!({"backend": "file"}));
        desk.second("device.request", json!({}));
        desk.lab.ok("sync.run", json!({}));
        fs::write(desk.plain(), "Only mine.\n").unwrap();
        desk.person("secret.set", json!({"id": "paper"})).unwrap();
        desk
    }

    fn person(&self, method: &str, params: Value) -> Result<Value, Error> {
        let person = Caller::cli_interactive(Policy::FULL, Box::new(Typing));
        self.lab.service(TURN).call(&person, method, params)
    }

    fn second(&self, method: &str, params: Value) -> Value {
        let person = Caller::cli_interactive(Policy::FULL, Box::new(Typing));
        (self.second.call(&person, method, params))
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn plain(&self) -> PathBuf {
        self.lab.home.join("library/notes/mine.md")
    }

    /// The connection breaks during the push, before it arrived or right after, and the remote
    /// cannot be asked either. Returns the commit nobody knows the fate of.
    fn cut(&self, (method, params): &(&str, Value), arrives: bool) -> String {
        let remote = &self.lab.remote;
        let before = self.lab.head();
        let gate = remote.stop("before", "receive", 1);
        let error = thread::scope(|s| {
            let call = s.spawn(|| self.person(method, params.clone()));
            gate.reached();
            remote.flag("offline");
            remote.flag(["refuse-receive", "lose-answer"][usize::from(arrives)]);
            drop(gate);
            call.join().unwrap().unwrap_err()
        });
        assert_eq!(error.code, "git_failed", "{method}: {error}");
        assert_eq!(error.details.unwrap()["publication"], "unknown", "{method}");
        let child = self.lab.head();
        assert_ne!(child, before, "{method}");
        let there = if arrives { &child } else { &before };
        assert_eq!(&remote.main(), there, "{method}");
        self.stopped(method);
        child
    }

    /// Nothing is built on a commit that may have to go back, and what refuses says what helps.
    fn stopped(&self, method: &str) {
        let head = self.lab.head();
        let text = json!({"kind": "note", "id": "later", "content": "Later.\n"});
        for (refused, params) in [
            ("library.write", text),
            ("secret.set", json!({"id": "other"})),
            ("sync.repair", json!({"action": "review_main"})),
            ("sync.repair", json!({"action": "abandon"})),
            ("sync.rebuild", json!({})),
        ] {
            let error = self.person(refused, params).unwrap_err();
            let details = error.details.unwrap_or_default();
            assert_eq!(error.code, "blocked", "{refused}: {}", error.message);
            assert_eq!(details["reason"], "publication_unsettled", "{refused}");
            assert_eq!(details["operation"], method, "{refused}");
            assert_eq!(details["next"], "sync.run", "{refused}");
        }
        // The next sync is the way on, and giving it up is there for whoever does not want to.
        let status = self.lab.ok("sync.status", json!({}));
        assert_eq!(status["repair"], Value::Null);
        assert_eq!(status["publication"]["operation"], method);
        assert_eq!(status["publication"]["stop"], Value::Null);
        assert_eq!(self.lab.head(), head);
    }

    fn online(&self) {
        for flag in ["offline", "refuse-receive"] {
            let _ = fs::remove_file(self.lab.remote.gates.join(flag));
        }
        fs::write(self.lab.remote.gates.join("receive-calls"), "0").unwrap();
    }

    /// A round nobody watches, so nobody could be asked anything.
    fn round(&self) -> Value {
        (self.lab.background()).unwrap_or_else(|e| panic!("{e} {:?}", e.details))
    }

    /// The operation counts here as well: nothing is open, and what goes with it was done.
    fn finished(&self, method: &str, child: &str) {
        let lab = &self.lab;
        assert_eq!(lab.remote.main(), lab.head(), "{method}");
        let secrets = lab.ok("secret.list", json!({}));
        assert_eq!(secrets["paused"], false, "{method}");
        let base = git(&lab.staging_dir(), &["merge-base", child, "main"]);
        assert_eq!(base, child, "{method}");
        match method {
            "library.encrypt" => {
                assert!(!self.plain().exists());
                let args = ["show", "main:notes/mine.md.age"];
                let kept = Git::default().run(&lab.staging_dir(), &args, None);
                assert!(kept.unwrap().starts_with(b"age-encryption.org/"));
            }
            "secret.publish" => {
                assert_eq!(secrets["drafts"], json!([]));
                assert_eq!(secrets["published"], json!(["paper"]));
            }
            _ => assert_eq!(self.trusted(), method == "device.approve"),
        }
    }

    /// As before the operation, and whatever it needs is still here.
    fn undone(&self, method: &str) {
        let lab = &self.lab;
        assert_eq!(lab.remote.main(), lab.head(), "{method}");
        let secrets = lab.ok("secret.list", json!({}));
        assert_eq!(secrets["paused"], false, "{method}");
        match method {
            "library.encrypt" => {
                assert_eq!(fs::read_to_string(self.plain()).unwrap(), "Only mine.\n");
            }
            "secret.publish" => assert_eq!(secrets["drafts"], json!(["paper"])),
            _ => assert_eq!(self.trusted(), method == "device.revoke"),
        }
    }

    fn trusted(&self) -> bool {
        let devices = self.lab.ok("device.list", json!({}));
        devices["recipients"].to_string().contains("second-desk")
    }
}

#[test]
fn a_push_that_never_arrived_is_sent_again_as_it_was_confirmed() {
    let desk = Desk::new();
    for operation in operations() {
        let method = operation.0;
        let child = desk.cut(&operation, false);
        // Still offline: nothing is concluded from that.
        desk.lab.background().unwrap_err();
        assert_eq!(desk.lab.head(), child);
        // The remote answers, but does not take it: still open.
        fs::remove_file(desk.lab.remote.gates.join("offline")).unwrap();
        let error = desk.lab.background().unwrap_err();
        assert!(error.message.contains("推送权限"), "{error}");
        let details = error.details.unwrap();
        assert_eq!(details["publication"], "unknown", "{method}");
        assert_eq!(details["reason"], "push_permission", "{method}");
        assert_eq!(desk.lab.head(), child);
        desk.online();
        let done = desk.round();
        assert_eq!(done["settled"]["operation"], method);
        assert_eq!(done["settled"]["publication"], "published", "{done}");
        assert_eq!(done["settled"]["commit"], child);
        assert_eq!(desk.lab.remote.main(), child, "the very same commit");
        assert_eq!(desk.lab.remote.calls("receive"), "1", "{method}");
        desk.finished(method, &child);
    }
    desk.lab.note("later", "Later.\n");
    let next = desk.round();
    assert_eq!(
        (&next["settled"], &next["pushed"]),
        (&Value::Null, &json!(true))
    );
}

#[test]
fn a_push_that_arrived_unanswered_is_only_finished() {
    let desk = Desk::new();
    for (i, operation) in operations().into_iter().enumerate() {
        let method = operation.0;
        let child = desk.cut(&operation, true);
        // Another device may have built on it before this one hears of it.
        let theirs = (i % 2 == 1).then(|| {
            let path = format!("notes/theirs-{i}.md");
            desk.lab.remote.publish(&path, "Theirs.\n")
        });
        desk.online();
        let done = desk.round();
        assert_eq!(done["settled"]["publication"], "published", "{done}");
        assert_eq!(done["settled"]["commit"], child);
        assert_eq!(desk.lab.remote.calls("receive"), "0", "{method}");
        assert_eq!(desk.lab.head(), theirs.unwrap_or(child.clone()));
        desk.finished(method, &child);
    }
}

/// The agent's file that others could read is closed late as well, and the round says so.
#[test]
fn an_encryption_finished_later_says_which_files_it_closed() {
    let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
    let rules = json!({"kind": "note", "id": "claude-code-instructions"});
    for edited in [false, true] {
        let desk = Desk::new();
        let file = desk.lab.home.join(".claude/CLAUDE.md");
        assert_eq!(mode(&file), 0o644);
        desk.cut(&("library.encrypt", rules.clone()), true);
        assert_eq!(mode(&file), 0o644);
        if edited {
            fs::write(&file, "Something else.\n").unwrap();
        }
        desk.online();
        let settled = desk.round()["settled"].clone();
        assert_eq!(settled["publication"], "published", "{settled}");
        let (closed, left) = match edited {
            false => (json!([file]), json!([])),
            true => (json!([]), json!([{"path": file, "reason": "edited"}])),
        };
        assert_eq!(settled["tightened"], closed, "{settled}");
        assert_eq!(settled["not_tightened"], left, "{settled}");
        assert_eq!(mode(&file), if edited { 0o644 } else { 0o600 });
    }
}

#[test]
fn a_remote_that_went_on_without_it_is_merged_and_the_operation_withdrawn() {
    let desk = Desk::new();
    for (i, operation) in operations().into_iter().enumerate() {
        let (method, params) = &operation;
        let child = desk.cut(&operation, false);
        let theirs = (desk.lab.remote).publish(&format!("notes/theirs-{i}.md"), "Theirs.\n");
        desk.online();
        let done = desk.round();
        assert_eq!(done["settled"]["operation"], *method);
        assert_eq!(done["settled"]["publication"], "not_published", "{done}");
        assert_eq!(desk.lab.remote.calls("receive"), "0", "{method}");
        assert_eq!(desk.lab.head(), theirs);
        desk.undone(method);
        // Doing it again works like the first time.
        desk.person(method, params.clone())
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details));
        assert_ne!(desk.lab.head(), child);
        desk.finished(method, &desk.lab.head());
    }
}

#[test]
fn a_process_killed_during_the_push_leaves_nothing_stuck() {
    let desk = Desk::new();
    for (i, operation) in operations().into_iter().enumerate() {
        let method = operation.0;
        // Before anything was sent, and after the remote took it.
        let arrives = i % 2 == 1;
        let side = ["before", "after"][usize::from(arrives)];
        let before = desk.lab.head();
        let gate = desk.lab.remote.stop(side, "receive", 1);
        let mut process = desk.lab.process(&json!([operation]).to_string());
        gate.reached();
        process.kill().unwrap();
        process.wait().unwrap();
        let child = desk.lab.head();
        assert_ne!(child, before);
        let refuse = (!arrives).then(|| desk.lab.remote.flag("refuse-receive"));
        drop(gate);
        until("the end of the push", || {
            !desk.lab.remote.running("receive")
        });
        assert_eq!(desk.lab.remote.main() == child, arrives, "{method}");
        desk.stopped(method);
        if let Some(refuse) = refuse {
            fs::remove_file(refuse).unwrap();
        }
        // The round that settles it can be killed as well.
        let gate = desk.lab.remote.stop("before", "upload", 1);
        let mut process = desk.lab.process(&json!([["sync.run", {}]]).to_string());
        gate.reached();
        process.kill().unwrap();
        process.wait().unwrap();
        drop(gate);
        // What it had started still ends by itself.
        drop(desk.lab.service(TURN).env().round().unwrap());
        let done = desk.round();
        assert_eq!(done["settled"]["publication"], "published", "{done}");
        assert_eq!(desk.lab.remote.main(), child);
        desk.finished(method, &child);
    }
}

/// The record is written before the commit: a process that ended in between sent nothing.
#[test]
fn a_record_without_its_commit_is_dropped() {
    let desk = Desk::new();
    let operation = &operations()[1];
    let child = desk.cut(operation, false);
    let staging = desk.lab.staging_dir();
    git(&staging, &["update-ref", "refs/heads/main", "main^"]);
    desk.online();
    let done = desk.round();
    assert_eq!(done["settled"]["publication"], "not_published", "{done}");
    desk.undone(operation.0);
    assert_ne!(desk.lab.head(), child);
}

/// While the push was open another device changed who can read the secrets. What was made for
/// the old list never gets out, and the new list still has to be confirmed here.
#[test]
fn an_operation_for_an_old_recipient_list_is_never_sent() {
    let desk = Desk::new();
    let [_, publish, (approve, second), _] = operations();
    desk.person(approve, second).unwrap();
    // The second device joins for good, and makes a new recovery passphrase.
    let person = Caller::cli_interactive(Policy::FULL, Box::new(Typing));
    let asks = desk.second.call(&person, "sync.run", json!({}));
    let next = asks.unwrap_err().details.unwrap()["next"].clone();
    assert_eq!(next, "device.confirm_recipient");
    desk.second("device.confirm_recipient", json!({"generation": 2}));
    desk.second("sync.run", json!({}));

    let child = desk.cut(&publish, false);
    desk.second("recovery.create", json!({}));
    let theirs = desk.lab.remote.main();
    desk.online();
    let error = desk.lab.background().unwrap_err();
    let details = error.details.unwrap();
    assert_eq!(details["reason"], "recipient_confirmation", "{details}");
    assert_eq!(details["next"], "device.confirm_recipient");
    assert_eq!(details["settled"]["publication"], "not_published");
    assert_eq!(desk.lab.remote.calls("receive"), "0");
    assert_eq!(desk.lab.remote.main(), theirs);
    assert_ne!(desk.lab.head(), child);
    // Until then nothing is made for either list, and the draft waits.
    assert_eq!(
        desk.person(publish.0, json!({})).unwrap_err().code,
        "blocked"
    );
    desk.person("device.confirm_recipient", json!({"generation": 3}))
        .unwrap();
    assert_eq!(desk.round()["settled"], Value::Null);
    desk.undone(publish.0);
    desk.person(publish.0, publish.1).unwrap();
    desk.finished(publish.0, &desk.lab.head());
}

/// The old repository never comes back. What was confirmed for it is not sent to the one that
/// takes its place, and who can read the secrets there is confirmed first.
#[test]
fn another_remote_does_not_get_what_was_confirmed_for_the_old_one() {
    let desk = Desk::new();
    let [_, publish, ..] = operations();
    let copy = desk.lab.remote.copy("copy.git");
    let before = desk.lab.head();
    desk.cut(&publish, false);
    desk.online();
    desk.lab.ok("repo.remote", json!({"remote": copy.url()}));
    let error = desk.lab.background().unwrap_err();
    let details = error.details.unwrap();
    assert_eq!(details["settled"]["publication"], "not_published");
    assert_eq!(details["next"], "device.confirm_recipient", "{details}");
    assert_eq!((copy.main(), desk.lab.head()), (before.clone(), before));
    desk.person("device.confirm_recipient", json!({"generation": 1}))
        .unwrap();
    desk.round();
    desk.person(publish.0, publish.1).unwrap();
    assert_eq!(copy.main(), desk.lab.head());
}

/// Between the last look at the remote and the removal of the plain original nobody can keep the
/// remote from changing (§9). The commit is still on this machine then: sent to the remote
/// again, by hand and without force, everything goes on, and the text can be read.
#[test]
fn what_the_remote_lost_right_afterwards_is_still_here() {
    for others in [false, true] {
        let desk = Desk::new();
        let lab = &desk.lab;
        let before = lab.remote.main();
        let mine = json!({"kind": "note", "id": "mine"});
        desk.person("library.encrypt", mine).unwrap();
        let child = lab.head();
        assert!(!desk.plain().exists());
        git(&lab.remote.dir, &["update-ref", "refs/heads/main", &before]);
        if others {
            lab.remote.publish("notes/theirs.md", "Theirs.\n");
        }
        let error = lab.call("sync.run", json!({})).unwrap_err();
        assert_eq!(error.code, "push_rejected");
        assert_eq!(lab.head(), child);

        // As §9 says it. `git pull` would write the path of this machine into the message, and
        // the checks refuse that.
        let clone = lab.home.with_file_name("clone");
        let (url, own) = (lab.remote.url(), lab.staging_dir());
        git(&lab.home, &["clone", "-q", &url, clone.to_str().unwrap()]);
        git(&clone, &["fetch", "-q", own.to_str().unwrap(), "main"]);
        git(&clone, &["merge", "-q", "-m", "Take it in", "FETCH_HEAD"]);
        git(&clone, &["push", "-q", "origin", "HEAD:main"]);
        lab.ok("sync.run", json!({}));
        desk.finished("library.encrypt", &child);

        let set = json!({"kind": "set", "id": "common"});
        let read = lab.ok("library.read", set.clone());
        let mut using = set;
        using["expected"] = read["version"].clone();
        using["content"] = json!("always = [\"claude-code-instructions\", \"mine\"]\n");
        lab.ok("library.write", using);
        while let Some(held) = lab.ok("sync.held", json!({}))["held"].get(0) {
            let accept = json!({"item": held["item"], "decision": "accept"});
            lab.ok("sync.decide", accept);
        }
        assert!(lab.native().contains("Only mine."), "{}", lab.native());
    }
}
