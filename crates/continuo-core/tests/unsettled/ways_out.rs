//! Whatever became of the remote or of this machine's record meanwhile: what a refusal says is
//! possible, and after it everything can be saved again.
use super::*;

impl Desk {
    fn record(&self) -> PathBuf {
        (self.lab.home).join(".config/continuo/state/secrets/device.json")
    }

    fn save(&self, id: &str) -> Result<Value, Error> {
        let text = json!({"kind": "note", "id": id, "content": format!("{id}.\n")});
        self.person("library.write", text)
    }

    fn saved(&self, id: &str) -> String {
        let note = json!({"kind": "note", "id": id});
        let read = self.lab.ok("library.read", note);
        read["content"].as_str().unwrap().to_owned()
    }

    fn status(&self) -> Value {
        self.lab.ok("sync.status", json!({}))
    }

    /// What an earlier release left behind: it told the person to review the commit, let them
    /// save on it, and its record names no operation.
    fn stacked(&self, ids: &[&str]) {
        let read =
            || -> Value { serde_json::from_slice(&fs::read(self.record()).unwrap()).unwrap() };
        let write = |state: &Value| fs::write(self.record(), state.to_string()).unwrap();
        let mut state = read();
        let mut pending = state["pending"].take();
        write(&state);
        self.person("sync.repair", json!({"action": "review_main"}))
            .unwrap();
        for id in ids {
            self.save(id).unwrap();
        }
        pending.as_object_mut().unwrap().remove("operation");
        let mut state = read();
        state["pending"] = pending;
        write(&state);
    }

    /// Follow what the refusal says, once.
    fn repair(&self, case: &str, action: &str) -> Value {
        let error = self.save("refused").unwrap_err();
        let details = error.details.clone().unwrap_or_default();
        assert_eq!(details["next"], "sync.repair", "{case}: {error} {details}");
        assert_eq!(
            self.status()["repair"]["action"],
            details["action"],
            "{case}"
        );
        let ask = json!({"action": action});
        let background = Caller::background(Policy::FULL);
        let alone = self
            .lab
            .service(TURN)
            .call(&background, "sync.repair", ask.clone());
        assert_eq!(
            alone.unwrap_err().code,
            "needs_local_confirmation",
            "{case}"
        );
        grades::nobody_else(|caller| {
            let service = self.lab.service(TURN);
            service.call(caller, "sync.repair", ask.clone())
        });
        self.person("sync.repair", ask)
            .unwrap_or_else(|e| panic!("{case}: {e} {:?}", e.details))
    }

    /// A round of this device saw the commit on the remote, and stopped before it finished it.
    fn saw(&self, before: &str, child: &str) {
        let baseline = (self.lab.home).join(".config/continuo/state/git/remote.json");
        let text = fs::read_to_string(&baseline).unwrap();
        let seen = text.replace(before, child);
        assert_ne!(seen, text);
        fs::write(&baseline, seen).unwrap();
    }

    /// The record of what this device approved and drafted, without the open operation.
    fn kept(&self) -> Value {
        let mut state: Value = serde_json::from_slice(&fs::read(self.record()).unwrap()).unwrap();
        state["pending"].take();
        state
    }

    /// What the confirmation of a repair says before anybody agrees to it.
    fn asked(&self, action: &str) -> Vec<String> {
        #[derive(Default)]
        struct Reader(std::sync::Mutex<Vec<String>>);
        struct Shared(Arc<Reader>);
        impl LocalConfirmer for Shared {
            fn confirm(&self, request: &ConfirmationRequest) -> Decision {
                self.0 .0.lock().unwrap().extend(request.summary.clone());
                Decision::Decline
            }
        }
        let read = Arc::new(Reader::default());
        let person = Caller::cli_interactive(Policy::FULL, Box::new(Shared(read.clone())));
        let service = self.lab.service(TURN);
        let ask = service.call(&person, "sync.repair", json!({"action": action}));
        assert_eq!(ask.unwrap_err().code, "confirmation_declined");
        let said = read.0.lock().unwrap().clone();
        said
    }

    fn reachable(&self, text: &str) -> bool {
        let objects = git(&self.lab.remote.dir, &["rev-list", "--objects", "main"]);
        objects.lines().any(|line| line.ends_with(text))
    }
}

fn settled(error: &Error) -> &Value {
    let details = error.details.as_ref();
    details.map_or(&Value::Null, |details| &details["settled"])
}

/// Somebody forced it back further than the operation, or put an empty repository in its place.
/// The remote's history stays wrong and a sync says so, but the operation is over.
#[test]
fn a_remote_that_lost_more_than_the_operation_does_not_stop_saving() {
    let [encrypt, ..] = operations();
    for emptied in [false, true] {
        let desk = Desk::new();
        let lab = &desk.lab;
        let older = git(&lab.staging_dir(), &["rev-parse", "main^"]);
        let before = lab.head();
        let child = desk.cut(&encrypt, false);
        desk.online();
        lab.remote.set_main((!emptied).then_some(older.as_str()));
        let error = lab.background().unwrap_err();
        assert_eq!(error.code, "push_rejected", "{error}");
        assert_eq!(settled(&error)["publication"], "not_published");
        assert_eq!(lab.head(), before);
        assert_eq!(fs::read_to_string(desk.plain()).unwrap(), "Only mine.\n");
        desk.save("later").unwrap();
        assert_eq!(desk.status()["publication"], Value::Null);
        // Still wrong there, and nothing is made of it here.
        let again = lab.background().unwrap_err();
        assert_eq!(
            (again.code.as_str(), settled(&again)),
            ("push_rejected", &Value::Null)
        );
        assert_eq!(lab.remote.calls("receive"), "0");
        // Once it is put right everything goes on, and the operation can be done again.
        lab.remote.set_main(Some(&before));
        assert_eq!(desk.round()["pushed"], true);
        desk.person(encrypt.0, encrypt.1.clone()).unwrap();
        desk.finished(encrypt.0, &lab.head());
        assert_eq!(desk.saved("later"), "later.\n");
        assert_ne!(git(&lab.staging_dir(), &["rev-parse", "main"]), child);
    }
}

#[test]
fn an_empty_repository_in_place_of_the_old_one_does_not_stop_saving() {
    let desk = Desk::new();
    let [_, publish, ..] = operations();
    let before = desk.lab.head();
    desk.cut(&publish, false);
    desk.online();
    let new = desk.lab.remote.dir.with_file_name("new.git");
    fs::create_dir(&new).unwrap();
    git(
        &new,
        &["init", "--bare", "--template=", "--initial-branch=main"],
    );
    let url = format!("file://{}", new.display());
    desk.person("repo.remote", json!({"remote": url})).unwrap();
    let error = desk.lab.background().unwrap_err();
    assert_eq!(settled(&error)["publication"], "not_published", "{error}");
    assert_eq!(desk.lab.head(), before);
    desk.save("later").unwrap();
    let drafts = desk.lab.ok("secret.list", json!({}));
    assert_eq!(drafts["drafts"], json!(["paper"]));
}

/// Sync says which repository it needs, and both that it names let it go on.
#[test]
fn an_empty_repository_is_left_for_the_old_one_or_a_copy_of_it() {
    let desk = Desk::new();
    let lab = &desk.lab;
    let old = lab.remote.url();
    let [empty, copy] = ["empty.git", "copy.git"].map(|name| {
        let dir = lab.remote.dir.with_file_name(name);
        fs::create_dir(&dir).unwrap();
        git(
            &dir,
            &["init", "--bare", "--template=", "--initial-branch=main"],
        );
        dir
    });
    let approve = |to: &str| desk.person("repo.remote", json!({"remote": to})).unwrap();
    let pushed = |id: &str| {
        desk.save(id).unwrap();
        assert_eq!(lab.background().unwrap()["pushed"], true, "{id}");
    };
    let stuck = || {
        approve(&format!("file://{}", empty.display()));
        for _ in 0..2 {
            let error = lab.background().unwrap_err();
            let details = error.details.clone().unwrap();
            assert_eq!(details["reason"], "remote_empty", "{error}");
            assert_eq!(details["next"], "repo.remote");
        }
    };
    stuck();
    approve(&old);
    pushed("back");

    stuck();
    git(&lab.remote.dir, &["push", copy.to_str().unwrap(), "main"]);
    approve(&format!("file://{}", copy.display()));
    let details = lab.background().unwrap_err().details.unwrap();
    assert_eq!(details["next"], "device.confirm_recipient");
    let list = json!({"generation": details["generation"]});
    desk.person("device.confirm_recipient", list).unwrap();
    pushed("copied");
}

/// The machine of an earlier release whose person did what that release said.
#[test]
fn what_was_saved_on_top_of_it_stays_when_the_operation_is_given_up() {
    let [encrypt, _, (approve, second), _] = operations();
    for (case, operation, further) in [
        ("went on", encrypt.clone(), true),
        ("went back", encrypt, false),
        ("went on, devices", (approve, second), true),
    ] {
        let desk = Desk::new();
        let lab = &desk.lab;
        let older = git(&lab.staging_dir(), &["rev-parse", "main^"]);
        let before = lab.head();
        desk.cut(&operation, false);
        desk.stacked(&["later", "more"]);
        let stacked = lab.head();
        desk.online();
        let theirs = match further {
            true => lab.remote.publish("notes/theirs.md", "Theirs.\n"),
            false => {
                lab.remote.set_main(Some(&older));
                older
            }
        };
        for _ in 0..2 {
            let error = lab.background().unwrap_err();
            let details = error.details.unwrap();
            assert_eq!(details["reason"], "publication_unsettled", "{case}");
            assert_eq!(details["stop"], "built_on", "{case}");
            assert_eq!(lab.head(), stacked, "{case}: nothing is dropped by itself");
        }
        let done = grades::check("sync.repair give up", || desk.repair(case, "give_up"));
        assert_eq!(done["kept"], 2, "{case}: {done}");
        assert_eq!(done["certain"], true, "{case}");
        desk.save("after").unwrap();
        for id in ["later", "more", "after"] {
            assert_eq!(desk.saved(id), format!("{id}.\n"), "{case}");
        }
        assert_eq!(fs::read_to_string(desk.plain()).unwrap(), "Only mine.\n");
        assert!(!desk.trusted(), "{case}");
        // The old history is still here.
        let kept = format!("refs/continuo/quarantine/{stacked}");
        assert_eq!(git(&lab.staging_dir(), &["rev-parse", &kept]), stacked);
        assert_eq!(lab.remote.main(), theirs);
        if !further {
            assert_eq!(lab.background().unwrap_err().code, "push_rejected");
            lab.remote.set_main(Some(&before));
        }
        let done = desk.round();
        assert_eq!(done["pushed"], true, "{case}: {done}");
        assert_eq!(lab.remote.main(), lab.head());
        assert!(desk.reachable("notes/later.md") && !desk.reachable("mine.md.age"));
        if further {
            assert_eq!(lab.text("main", "notes/theirs.md"), "Theirs.");
        }
        desk.person(operation.0, operation.1.clone()).unwrap();
        desk.finished(operation.0, &lab.head());
    }
}

/// The same machine, and nobody touched the remote: nobody has to be asked.
#[test]
fn a_record_of_an_earlier_release_is_settled_with_what_was_saved_on_it() {
    let desk = Desk::new();
    let [encrypt, ..] = operations();
    let child = desk.cut(&encrypt, false);
    desk.stacked(&["later"]);
    desk.online();
    let done = desk.round();
    assert_eq!(done["settled"]["publication"], "published", "{done}");
    assert_eq!(done["settled"]["commit"], child);
    // The files here are another version than the one confirmed, so the plain one is theirs to
    // remove, and the round says so.
    assert_eq!(
        done["settled"]["error"]["code"], "external_change",
        "{done}"
    );
    fs::remove_file(desk.plain()).unwrap();
    desk.finished(encrypt.0, &child);
    desk.save("after").unwrap();
    assert!(desk.reachable("notes/later.md"));
}

#[test]
fn an_operation_nobody_knows_the_fate_of_can_be_given_up() {
    let [encrypt, publish, approve, _] = operations();
    for (operation, offline) in [(encrypt, true), (publish, false), (approve, true)] {
        let desk = Desk::new();
        let method = operation.0;
        let before = desk.lab.head();
        let child = desk.cut(&operation, false);
        if !offline {
            desk.online();
        }
        let done = desk.person("sync.repair", json!({"action": "give_up"}));
        let done = done.unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details));
        assert_eq!(done["given_up"], method, "{done}");
        assert_eq!(done["certain"], false, "a push may still arrive");
        assert_eq!(desk.lab.head(), before, "{method}");
        assert_eq!(desk.status()["publication"], Value::Null);
        // Also without the network.
        desk.save("later").unwrap();
        let twice = desk.person("sync.repair", json!({"action": "give_up"}));
        assert_eq!(twice.unwrap_err().code, "not_found", "{method}");
        desk.online();
        let done = desk.round();
        assert_eq!(done["settled"], Value::Null, "{method}: {done}");
        let has = git(&desk.lab.remote.dir, &["rev-list", "main"]);
        assert!(!has.contains(&child), "{method}: it is never sent again");
        desk.undone(method);
        desk.person(method, operation.1.clone()).unwrap();
        desk.finished(method, &desk.lab.head());
    }
}

/// It had arrived, and only the answer was lost.
#[test]
fn giving_up_what_already_arrived_says_so_and_what_to_do_instead() {
    let [_, _, approve, (revoke, second)] = operations();
    // The remote can be asked: it is not given up at all.
    let desk = Desk::new();
    let child = desk.cut(&approve, true);
    desk.online();
    let error = desk.person("sync.repair", json!({"action": "give_up"}));
    let error = error.unwrap_err();
    assert!(error.message.contains("另外移除这台设备"), "{error}");
    let details = error.details.unwrap();
    assert_eq!(details["reason"], "publication_arrived");
    assert_eq!(details["next"], "sync.run");
    desk.round();
    desk.finished(approve.0, &child);

    // It cannot: the next round tells.
    let desk = Desk::new();
    let child = desk.cut(&approve, true);
    desk.person("sync.repair", json!({"action": "give_up"}))
        .unwrap();
    desk.save("later").unwrap();
    assert!(!desk.trusted());
    desk.online();
    let error = desk.lab.background().unwrap_err();
    assert_eq!(settled(&error)["publication"], "published", "{error}");
    assert_eq!(settled(&error)["given_up"], true);
    let undo = settled(&error)["undo"].as_str().unwrap();
    assert!(undo.contains("另外移除这台设备"), "{undo}");
    assert_eq!(settled(&error)["commit"], child);
    // Like a change of any other device: who can read the secrets is confirmed first.
    let details = error.details.unwrap();
    assert_eq!(details["next"], "device.confirm_recipient", "{details}");
    desk.save("still").unwrap();
    desk.person("device.confirm_recipient", json!({"generation": 2}))
        .unwrap();
    desk.round();
    assert!(desk.trusted());
    desk.person(revoke, second).unwrap();
    desk.finished(revoke, &desk.lab.head());
    assert_eq!(desk.saved("later"), "later.\n");
}

/// What the operation would have used up here is still here, and does not get in the way.
#[test]
fn a_secret_that_arrived_after_it_was_given_up_keeps_its_draft() {
    let desk = Desk::new();
    let [_, publish, ..] = operations();
    let child = desk.cut(&publish, true);
    // Nobody finished it, so it is a draft and nothing else.
    let secrets = desk.lab.ok("secret.list", json!({}));
    assert_eq!(secrets["drafts"], json!(["paper"]));
    assert_eq!(secrets["published"], json!([]));
    desk.person("sync.repair", json!({"action": "give_up"}))
        .unwrap();
    desk.online();
    let done = desk.round();
    assert_eq!(done["settled"]["given_up"], true, "{done}");
    assert_eq!(desk.lab.head(), child);
    desk.save("later").unwrap();
    desk.round();
    let secrets = desk.lab.ok("secret.list", json!({}));
    assert_eq!(secrets["drafts"], json!(["paper"]));
    assert_eq!(secrets["published"], json!(["paper"]));
    // Publishing it once more is a new version.
    desk.person("secret.set", json!({"id": "paper"})).unwrap();
    desk.person(publish.0, publish.1).unwrap();
    desk.finished(publish.0, &child);
}

/// The plain file was never saved, and the encrypted one arrives beside it: that is told like
/// for every such file, and putting it elsewhere is all it takes.
#[test]
fn an_encryption_that_arrived_after_it_was_given_up_names_the_plain_file() {
    let desk = Desk::new();
    let [encrypt, ..] = operations();
    let child = desk.cut(&encrypt, true);
    desk.person("sync.repair", json!({"action": "give_up"}))
        .unwrap();
    desk.online();
    let error = desk.lab.background().unwrap_err();
    assert_eq!(settled(&error)["given_up"], true, "{error}");
    let details = error.details.unwrap();
    assert_eq!(details["drafts"], json!(["notes/mine"]), "{details}");
    desk.save("later").unwrap();
    assert_eq!(fs::read_to_string(desk.plain()).unwrap(), "Only mine.\n");
    fs::rename(desk.plain(), desk.lab.home.join("mine.md")).unwrap();
    desk.round();
    desk.finished(encrypt.0, &child);
    assert_eq!(desk.saved("later"), "later.\n");
}

/// A new recovery passphrase, and removing a secret.
#[test]
fn the_other_operations_can_be_given_up_as_well() {
    let desk = Desk::new();
    let [_, publish, ..] = operations();
    desk.person(publish.0, publish.1).unwrap();
    for (operation, arrives) in [
        (("secret.forget", json!({"id": "paper"})), false),
        (("recovery.create", json!({})), false),
        (("recovery.create", json!({})), true),
        (("secret.forget", json!({"id": "paper"})), true),
    ] {
        let method = operation.0;
        let before = desk.lab.head();
        desk.cut(&operation, arrives);
        desk.person("sync.repair", json!({"action": "give_up"}))
            .unwrap();
        assert_eq!(desk.lab.head(), before, "{method}");
        desk.online();
        if let Err(error) = desk.lab.background() {
            let details = error.details.clone().unwrap_or_default();
            assert!(arrives, "{method}: {error} {details}");
            assert_eq!(details["next"], "device.confirm_recipient", "{method}");
            let generation = json!({"generation": details["generation"]});
            desk.person("device.confirm_recipient", generation).unwrap();
        }
        desk.save(&format!("after-{arrives}-{}", method.replace('.', "-")))
            .unwrap();
        desk.round();
        assert_eq!(desk.lab.remote.main(), desk.lab.head(), "{method}");
        let published = &desk.lab.ok("secret.list", json!({}))["published"];
        let gone = arrives && method == "secret.forget";
        assert_eq!(published == &json!([]), gone, "{method}: {published}");
    }
}

/// Stopped between giving it up and moving `main`: the next round goes on, also offline.
#[test]
fn giving_up_that_stopped_halfway_is_finished_by_the_next_round() {
    let desk = Desk::new();
    let [encrypt, ..] = operations();
    let before = desk.lab.head();
    let child = desk.cut(&encrypt, false);
    desk.person("sync.repair", json!({"action": "give_up"}))
        .unwrap();
    let staging = desk.lab.staging_dir();
    git(&staging, &["update-ref", "refs/heads/main", &child]);
    let error = desk.save("later").unwrap_err();
    assert_eq!(error.details.unwrap()["next"], "sync.run");
    assert_eq!(desk.lab.background().unwrap_err().code, "git_failed");
    assert_eq!(desk.lab.head(), before);
    desk.save("later").unwrap();
    desk.online();
    desk.round();
    desk.undone(encrypt.0);
}

/// This device saw it on the remote, and stopped before it finished it here. Then somebody took
/// the remote back to where it was before: that is not undone behind their back.
#[test]
fn an_operation_somebody_took_back_is_not_sent_again_by_itself() {
    let [encrypt, _, approve, _] = operations();
    for (operation, again) in [(encrypt, true), (approve, false)] {
        let desk = Desk::new();
        let (lab, method) = (&desk.lab, operation.0);
        let before = lab.head();
        let child = desk.cut(&operation, true);
        desk.online();
        desk.saw(&before, &child);
        lab.remote.set_main(Some(&before));
        for _ in 0..2 {
            let details = lab.background().unwrap_err().details.unwrap();
            assert_eq!(details["stop"], "taken_back", "{method}: {details}");
        }
        assert_eq!(lab.remote.calls("receive"), "0", "{method}");
        if again {
            let done = grades::check("sync.repair publish again", || {
                desk.repair(method, "publish_again")
            });
            assert_eq!(done["settled"]["publication"], "published", "{done}");
            assert_eq!(lab.remote.main(), child);
            desk.finished(method, &child);
        } else {
            let done = grades::check("sync.repair give up taken back", || {
                desk.repair(method, "give_up")
            });
            assert_eq!(done["certain"], true, "{done}");
            desk.undone(method);
        }
        desk.save("later").unwrap();
        assert_eq!(desk.round()["pushed"], true, "{method}");
    }
}

/// What the message says is enough to go on: the damaged file is kept, and the person confirms
/// again who can read the secrets.
#[test]
fn a_damaged_record_names_its_file_and_can_be_made_anew() {
    let desk = Desk::new();
    let [encrypt, _, (approve, second), _] = operations();
    // This device approved another one, which only the record knew.
    desk.person(approve, second).unwrap();
    let before = desk.lab.head();
    desk.cut(&encrypt, false);
    fs::write(desk.record(), "{broken").unwrap();
    desk.online();
    let file = "~/.config/continuo/state/secrets/device.json";
    for (method, params) in [
        ("sync.run", json!({})),
        ("secret.list", json!({})),
        ("device.setup", json!({"backend": "file"})),
        ("library.encrypt", encrypt.1.clone()),
        ("sync.repair", json!({"action": "review_main"})),
    ] {
        let error = desk.person(method, params).unwrap_err();
        assert!(error.message.contains(file), "{method}: {error}");
        assert_eq!(error.details.unwrap()["file"], file, "{method}");
    }
    let done = grades::check("sync.repair rebuild record", || {
        desk.repair("damaged", "rebuild_record")
    });
    let copy = desk
        .record()
        .with_file_name(done["damaged_copy"].as_str().unwrap());
    assert_eq!(fs::read_to_string(copy).unwrap(), "{broken");
    // The encryption nobody can tell the fate of went back, as if it was given up.
    assert_eq!(desk.lab.head(), before);
    assert_eq!(fs::read_to_string(desk.plain()).unwrap(), "Only mine.\n");
    let twice = desk.person("sync.repair", json!({"action": "rebuild_record"}));
    assert_eq!(twice.unwrap_err().code, "not_found");

    let details = desk.lab.background().unwrap_err().details.unwrap();
    assert_eq!(details["next"], "device.confirm_recipient", "{details}");
    let generation = json!({"generation": details["generation"]});
    desk.person("device.confirm_recipient", generation).unwrap();
    desk.save("later").unwrap();
    desk.round();
    desk.person(encrypt.0, encrypt.1.clone()).unwrap();
    desk.finished(encrypt.0, &desk.lab.head());
    assert!(desk.trusted());
}

/// Seen on the remote once, and not there any more: nothing is finished here, whatever the
/// remote has instead.
fn not_there_any_more(theirs: bool) {
    for operation in operations() {
        let desk = Desk::new();
        let (lab, method) = (&desk.lab, operation.0);
        if method == "device.revoke" {
            let [_, _, (approve, second), _] = operations();
            desk.person(approve, second).unwrap();
        }
        let older = git(&lab.staging_dir(), &["rev-parse", "main^"]);
        let (before, kept) = (lab.head(), desk.kept());
        let child = desk.cut(&operation, true);
        desk.online();
        desk.saw(&before, &child);
        lab.remote.set_main(Some(&before));
        match theirs {
            true => drop(lab.remote.publish("notes/theirs.md", "Theirs.\n")),
            false => lab.remote.set_main(Some(&older)),
        }
        for _ in 0..2 {
            let error = lab.background().unwrap_err();
            assert_eq!(settled(&error), &Value::Null, "{method}: {error}");
            let details = error.details.unwrap();
            assert_eq!(details["stop"], "replaced", "{method}: {details}");
            assert_eq!(desk.kept(), kept, "{method}: nothing was recorded early");
            assert_eq!(fs::read_to_string(desk.plain()).unwrap(), "Only mine.\n");
            assert_eq!(desk.status()["publication"]["operation"], method);
            assert_eq!(lab.head(), child, "{method}");
        }
        // It arrived once, which says nothing about now: without the remote nobody decides.
        lab.remote.flag("offline");
        for action in ["give_up", "publish_again"] {
            let e = desk.person("sync.repair", json!({"action": action}));
            let e = e.unwrap_err();
            assert!(e.message.contains("看不出它还在不在"), "{e}");
            assert_eq!(e.details.unwrap()["reason"], "publication_unasked");
        }
        desk.online();
        // Pushing the same again would take away what is there now.
        let again = desk.person("sync.repair", json!({"action": "publish_again"}));
        let again = again.unwrap_err();
        assert!(again.message.contains("私有仓库又变了"), "{again}");
        assert_eq!(again.details.unwrap()["action"], "give_up");
        let still = desk
            .asked("give_up")
            .iter()
            .any(|l| l == "设备「second-desk」仍然受信任，还能解开密钥和加密内容");
        assert_eq!(still, method == "device.revoke");

        let done = grades::check("sync.repair give up taken back", || {
            desk.repair(method, "give_up")
        });
        assert_eq!(done["certain"], true, "{done}");
        assert_eq!(
            (lab.head(), desk.kept()),
            (before.clone(), kept),
            "{method}"
        );
        assert_eq!(lab.remote.calls("receive"), "0", "{method}");
        desk.save("later").unwrap();
        if !theirs {
            // The remote lost more than this, which a sync says until it is put right.
            assert_eq!(lab.background().unwrap_err().code, "push_rejected");
            lab.remote.set_main(Some(&before));
        }
        assert_eq!(desk.round()["pushed"], true, "{method}");
        desk.undone(method);
        desk.person(method, operation.1.clone())
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details));
        desk.finished(method, &lab.head());
        assert_eq!(desk.saved("later"), "later.\n");
    }
}

#[test]
fn what_the_remote_lost_by_going_further_back_is_not_finished_here() {
    not_there_any_more(false);
}

#[test]
fn what_the_remote_replaced_with_something_else_is_not_finished_here() {
    not_there_any_more(true);
}

/// The remote was put right: the operation counts, and is only finished.
#[test]
fn what_comes_back_to_the_remote_is_finished() {
    let desk = Desk::new();
    let [encrypt, ..] = operations();
    let older = git(&desk.lab.staging_dir(), &["rev-parse", "main^"]);
    let before = desk.lab.head();
    let child = desk.cut(&encrypt, true);
    desk.online();
    desk.saw(&before, &child);
    desk.lab.remote.set_main(Some(&older));
    desk.lab.background().unwrap_err();
    desk.lab.remote.set_main(Some(&child));
    let done = desk.round();
    assert_eq!(done["settled"]["publication"], "published", "{done}");
    desk.finished(encrypt.0, &child);
}

/// The push was answered, and right after it the remote has it no more or cannot be asked. The
/// plain original goes only when the remote says that it has the encrypted one.
#[test]
fn the_original_stays_until_the_remote_was_asked_again() {
    let [encrypt, ..] = operations();
    for back in [true, false] {
        let desk = Desk::new();
        let lab = &desk.lab;
        let before = lab.head();
        let gate = lab.remote.stop("after", "receive", 1);
        let error = thread::scope(|s| {
            let call = s.spawn(|| desk.person(encrypt.0, encrypt.1.clone()));
            gate.reached();
            match back {
                true => lab.remote.set_main(Some(&before)),
                false => drop(lab.remote.flag("offline")),
            }
            drop(gate);
            call.join().unwrap().unwrap_err()
        });
        let details = error.details.clone().unwrap_or_default();
        let child = lab.head();
        assert_ne!(child, before);
        assert_eq!(fs::read_to_string(desk.plain()).unwrap(), "Only mine.\n");
        assert_eq!(desk.status()["publication"]["operation"], encrypt.0);
        if back {
            assert_eq!(details["stop"], "taken_back", "{error}");
            desk.repair("taken back", "publish_again");
        } else {
            assert_eq!(details["publication"], "unknown", "{error}");
            assert_eq!(details["reason"], "publication_unfinished", "{error}");
            assert!(error.message.contains("收尾前"), "{error}");
            desk.online();
            assert_eq!(desk.round()["settled"]["publication"], "published");
        }
        desk.finished(encrypt.0, &child);
    }
}
