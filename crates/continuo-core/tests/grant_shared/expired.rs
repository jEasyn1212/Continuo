//! What the writer stored of a file a secret was released in (docs/m1-interfaces.md §12.46): it
//! goes after 30 days, however few writes followed and although one of them could still be
//! rolled back. What a hand edit is compared with stays, and so does everything else.
use super::{
    by_hand::lose_copies,
    known::{at, draft_as, publish, renew},
    new_value::Kept,
    taken_back::{row, says, solo, solo_on, steps},
    *,
};
use crate::stored;
use continuo_core::v2::{
    contract::{catalog, Changeset, Confirm, TxLock},
    effective::Ledger,
    git::control::Git,
    secrets::grants::Traces,
    writer::Writer,
};

const NOTES: &str = ".claude/CLAUDE.md";
const TARGET: &str = "codex/work";
const NEW: &str = "third-made-up-value";

impl Desk {
    /// Copies with the released value. The takeover keeps the files as the person had them, with
    /// a value of their own in two of them, for as long as it can be given back.
    fn with_value(&self) -> BTreeSet<String> {
        let paths = self.d.svc.env().paths();
        let mut with = stored::with(paths, PRIVATE);
        let batches = Writer::new(paths).receipts().unwrap().into_iter();
        let taken = batches
            .flat_map(|r| r.entries)
            .filter(|e| e.path.ends_with(CONFIG) || e.path.ends_with(ACCOUNT))
            .filter_map(|e| e.backup)
            .find(|name| with.contains(name))
            .unwrap();
        let id = taken.rsplit_once('-').unwrap().0.to_owned();
        let all = with.len();
        with.retain(|name| !name.starts_with(&id));
        assert_eq!(all - with.len(), 2, "what the takeover replaced");
        with
    }

    fn compared(&self) -> BTreeSet<String> {
        stored::compared(self.d.svc.env().paths())
    }

    fn stored(&self) -> BTreeSet<String> {
        let all = fs::read_dir(self.d.svc.env().paths().writer_state()).unwrap();
        all.map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    /// Everything so far was written `days` ago, and rounds without news look at it until one
    /// clears nothing.
    fn after(&self, days: u64) {
        stored::age(self.d.svc.env().paths(), days);
        let mut stored = BTreeSet::new();
        while stored != self.stored() {
            stored = self.stored();
            self.d.timed().unwrap();
        }
    }

    /// An apply that writes `press`'s file and not `press`: a connection without a secret that
    /// only `codex/work` has, so nobody else has to agree. `args` are not those of `fold`, which
    /// has a secret for the same program. Its receipt.
    fn beside(&self, args: &str) -> String {
        self.beside_in(TARGET, args)
    }

    fn beside_in(&self, target: &str, args: &str) -> String {
        let read = |path: &str| -> toml_edit::DocumentMut {
            let text = fs::read_to_string(self.d.root().join(path)).unwrap();
            text.parse().unwrap()
        };
        let mut doc = read("mcp/fold.toml");
        doc.remove("env");
        doc["args"] = toml_edit::value(toml_edit::Array::from_iter([args]));
        self.d.reviewed("mcp/tally.toml", &doc.to_string());
        let mut set = read("sets/solo.toml");
        let all = set
            .entry("mcp")
            .or_insert(toml_edit::value(toml_edit::Array::new()));
        let all = all.as_array_mut().unwrap();
        if all.iter().all(|v| v.as_str() != Some("tally")) {
            all.push("tally");
            self.d.reviewed("sets/solo.toml", &set.to_string());
        }
        let done = self.ok("local.apply", json!({ "target": target }));
        assert!(self.text(CONFIG).contains(args));
        done["receipt"].as_str().unwrap().to_owned()
    }

    fn listed(&self) -> Vec<String> {
        let rows = self.ok("local.receipts", json!({}));
        let rows = rows["receipts"].as_array().unwrap().iter();
        rows.map(|r| r["id"].as_str().unwrap().to_owned()).collect()
    }

    /// Refused by name, before anything is written: the backup is gone.
    fn expired(&self, receipt: &str) -> String {
        let before = self.files();
        let mut said = String::new();
        for method in ["local.rollback_preview", "local.rollback"] {
            let e = self
                .call(method, json!({ "receipt": receipt }))
                .unwrap_err();
            assert_eq!(e.code, "not_found", "{method}: {e}");
            let why = e.details.unwrap();
            assert_eq!(why["reason"], "backup_expired", "{why}");
            assert_eq!(why["receipt"], receipt, "{why}");
            said = e.message;
        }
        assert_eq!(self.files(), before);
        said
    }
}

#[test]
fn a_released_value_goes_after_a_month_and_until_it_is_taken_back() {
    let desk = solo();
    // A file no secret is in, written before and never since.
    let notes = desk.text(NOTES);
    let path = fs::read_dir(desk.d.root().join("notes")).unwrap();
    let mut path = path.map(|e| e.unwrap().path());
    let path = path
        .find(|p| {
            fs::read_to_string(p)
                .unwrap()
                .contains("Label every folder.")
        })
        .unwrap();
    let name = format!("notes/{}", path.file_name().unwrap().to_str().unwrap());
    desk.d.reviewed(&name, "Label every folder twice.\n");
    let plain = desk.ok("local.apply", json!({ "target": "claude-code-work" }));
    let plain = plain["receipt"].as_str().unwrap().to_owned();
    assert_ne!(desk.text(NOTES), notes);
    desk.d.timed().unwrap();

    // The connection comes before the release: a change of a set ends every release.
    desk.beside("--third");
    // A release needs what is published.
    desk.d.timed().unwrap();
    let release = desk.release(TARGET, "press")["receipt"].clone();
    let apply = desk.beside("--odd");
    let last = desk.beside("--both");
    desk.d.timed().unwrap();
    for receipt in [&last, &plain] {
        let seen = desk.call("local.rollback_preview", json!({ "receipt": receipt }));
        assert!(desk.listed().contains(receipt), "{seen:?}");
    }
    let before = desk.stored();
    let with = desk.with_value();
    assert!(with.len() > 4, "{with:?}");

    // A day short.
    desk.after(29);
    assert_eq!(desk.stored(), before);

    desk.after(30);
    let now: BTreeSet<_> = with.intersection(&desk.compared()).cloned().collect();
    assert_eq!(now.len(), 1);
    assert_eq!(desk.with_value(), now, "only what an edit is compared with");
    // Nothing without the value went with it: far fewer than fifty writes in, all of it stays.
    let gone: BTreeSet<_> = before.difference(&desk.stored()).cloned().collect();
    assert_eq!(gone, with.difference(&now).cloned().collect());

    let listed = desk.listed();
    assert!(!listed.contains(&last), "{listed:?}");
    for receipt in [&apply, &last] {
        let said = desk.expired(receipt);
        for word in [
            "备份已经到期，不能逐字节退回",
            "30 天",
            "secret.revoke",
            "local.apply",
        ] {
            assert!(said.contains(word), "{word}: {said}");
        }
    }
    // The value is still in use, and an edit of the file still told from it.
    assert!(desk.has("press").contains(TARGET));
    for target in CODEX {
        desk.ok("local.apply", json!({ "target": target }));
    }
    let status = desk.ok("local.status", json!({}));
    let rows = status["targets"].as_array().unwrap().iter();
    let rows = rows.filter(|r| CODEX.contains(&r["target"].as_str().unwrap()));
    for region in rows.flat_map(|r| r["regions"].as_array().unwrap()) {
        assert_eq!(region["status"], "clean", "{region:#}");
    }
    // The other file goes back byte for byte.
    assert!(listed.contains(&plain));
    desk.ok("local.rollback", json!({ "receipt": plain }));
    assert_eq!(desk.text(NOTES), notes);

    // What it was before the release has no value in it. The file was written since, so that
    // is refused for the file, not for the backup.
    let e = desk
        .call("local.rollback", json!({ "receipt": release }))
        .unwrap_err();
    assert_eq!(e.code, "external_change", "{e}");

    // Taken back: the write that did it replaced the value, those after it nothing of the kind.
    let revoke = json!({"target": TARGET, "id": desk.press});
    let done = desk.ok("secret.revoke", revoke);
    let notice = done["notice"].as_str().unwrap();
    assert!(notice.contains("满 30 天清掉"), "{notice}");
    let plain = desk.beside("--third");
    let was = desk.text(CONFIG).replace("--third", "--both");
    assert!(!desk.with_value().is_empty());
    let before = desk.stored();
    desk.after(400);
    assert_eq!(desk.with_value(), BTreeSet::new());
    let gone: BTreeSet<_> = before.difference(&desk.stored()).cloned().collect();
    let revoked = Writer::new(desk.d.svc.env().paths())
        .receipt(done["receipt"].as_str().unwrap())
        .unwrap()
        .unwrap();
    let mut entries = revoked.entries.iter();
    let entry = entries.find(|e| e.path.ends_with(CONFIG)).unwrap();
    assert!(gone.contains(entry.backup.as_ref().unwrap()), "{gone:?}");
    assert!(gone.iter().all(|name| !name.contains(&plain)), "{gone:?}");
    desk.ok("local.rollback", json!({ "receipt": plain }));
    assert_eq!(desk.text(CONFIG), was);
}

/// The copies of a month ago are gone, and nothing is kept to know a value by: the library says
/// what it is and was. A connection with another name, a value that was replaced since, and a
/// new one written by hand are found all the same, and nobody new reads the file.
#[test]
fn what_a_person_changed_is_found_without_the_old_copies() {
    let desk = solo();
    desk.beside("--third");
    // A release needs what is published.
    desk.d.timed().unwrap();
    desk.release(TARGET, "press");
    desk.beside("--odd");
    desk.beside("--both");
    // A new value needs what is published as well.
    desk.d.timed().unwrap();
    // The home, with the remote in it.
    let start = Kept::of(&desk);
    renew(&desk, "press", NEW);
    let since = Kept::of(&desk);
    let rename = |text: String| text.replace("mcp_servers.press", "mcp_servers.mine");
    let address = |text: String| text.replace("press.paper", "press2.paper");
    for (case, from, there, edit) in [
        (
            "renamed",
            &start,
            PRIVATE,
            &rename as &dyn Fn(String) -> String,
        ),
        ("replaced", &since, PRIVATE, &address),
        ("by hand", &since, NEW, &|text| text.replace(PRIVATE, NEW)),
    ] {
        println!("{case}");
        from.back(&desk);
        desk.after(30);
        let left = desk.with_value();
        assert!(left.is_subset(&desk.compared()), "{case}: {left:?}");
        let edited = edit(desk.text(CONFIG));
        assert_eq!(edited.matches(there).count(), 1, "{case}: {edited}");
        fs::write(desk.d.home.join(CONFIG), &edited).unwrap();
        desk.spare();
        // With the copy an edit is compared with, and without any.
        for all in [false, true] {
            if all {
                assert!(lose_copies(&desk.d.home) > 0);
            }
            let line = at(&edited, there);
            let (state, said) = row(&desk, TARGET, "press");
            assert_ne!(state, "pending", "{case} {all}: {said}");
            says(&said, &["「press」", &line]);
            let e = desk
                .call("local.apply", json!({ "target": "codex/spare" }))
                .expect_err(case);
            assert_eq!(e.code, "blocked", "{case} {all}: {e}");
            says(&e.message, &["codex/spare", &line]);
        }
        // Without it, it is known to be gone.
        let clean = edited.replace(there, "mine");
        fs::write(desk.d.home.join(CONFIG), &clean).unwrap();
        assert_eq!(row(&desk, TARGET, "press").0, "pending", "{case}");
        desk.ok("local.apply", json!({ "target": "codex/spare" }));
        assert_eq!(desk.text(CONFIG), clean, "{case}");
    }
}

/// Somebody gave the connection another name, and the library's was put back beside it: no
/// record says where the value is, so no copy of this file since the release is older than a
/// month. Nor is one once no landing has the connection: the record names what was released, and
/// the value counts as there until it is gone.
#[test]
fn a_value_that_may_be_somewhere_else_in_the_file_counts_as_there() {
    let desk = solo();
    desk.release(TARGET, "press");
    let path = desk.d.home.join(CONFIG);
    let mine = desk
        .text(CONFIG)
        .replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(&path, &mine).unwrap();
    desk.ok(
        "local.reclaim",
        json!({"target": TARGET, "path": path, "locator": "/mcp_servers/press",
            "action": "restore"}),
    );
    let text = desk.text(CONFIG);
    assert!(text.contains("mcp_servers.press") && text.contains(PRIVATE));
    desk.beside("--odd");
    desk.beside("--both");
    let clear = |desk: &Desk| {
        let known = desk.with_value();
        desk.after(30);
        let left = desk.with_value();
        assert!(left.len() < known.len(), "{left:?}");
        assert!(left.is_subset(&desk.compared()), "{left:?}");
    };
    clear(&desk);
    let line = at(&desk.text(CONFIG), PRIVATE);
    let (state, said) = row(&desk, TARGET, "press");
    println!("{state}: {said}");
    assert_ne!(state, "pending");
    says(&said, &["「press」", &line]);

    desk.d.reviewed("sets/solo.toml", "title = \"Solo\"\n");
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.beside("--odd");
    assert!(desk.text(CONFIG).contains(PRIVATE));
    clear(&desk);
    let said = steps(&desk, TARGET);
    println!("{said}");
    says(&said, &["「press」", &line]);
    desk.spare();
    let comes = || desk.call("local.apply", json!({ "target": "codex/spare" }));
    let e = comes().unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    says(&e.message, &["codex/spare", &line]);
    let clean = desk.text(CONFIG).replace(PRIVATE, "mine");
    fs::write(&path, &clean).unwrap();
    comes().unwrap();
    assert_eq!(desk.text(CONFIG), clean);
}

const SECOND: &str = "press-second";

/// `press` was released, a copy of its value stands elsewhere in the file, and the library has
/// given the connection another secret since.
fn switched() -> Desk {
    let desk = solo();
    desk.beside("--third");
    // A release needs what is published.
    desk.d.timed().unwrap();
    desk.release(TARGET, "press");
    let path = desk.d.home.join(CONFIG);
    let mine = desk
        .text(CONFIG)
        .replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(&path, &mine).unwrap();
    desk.ok(
        "local.reclaim",
        json!({"target": TARGET, "path": path, "locator": "/mcp_servers/press",
            "action": "restore"}),
    );
    let was = format!("${{secret:{}}}", desk.press);
    let new = SECOND;
    draft_as(&desk, new, NEW);
    publish(&desk);
    let press = fs::read_to_string(desk.d.root().join("mcp/press.toml")).unwrap();
    assert!(press.contains(&was), "{press}");
    let press = press.replace(&was, &format!("${{secret:{new}}}"));
    desk.d.reviewed("mcp/press.toml", &press);
    desk.d.timed().unwrap();
    desk.accept_all();
    desk
}

/// The library gave the connection another secret since, and the person kept the old value
/// somewhere else in the file. What was released is looked for all the same, by its name alone:
/// before and after the new secret is released, and also once the library has no version of the
/// old one that says what it was.
#[test]
fn a_released_secret_the_connection_has_no_more_is_looked_for() {
    let desk = switched();
    let (path, new) = (desk.d.home.join(CONFIG), SECOND);
    desk.beside("--odd");
    desk.beside("--both");
    desk.d.timed().unwrap();
    let start = Kept::of(&desk);
    for released in [false, true] {
        println!("released: {released}");
        start.back(&desk);
        if released {
            let params = json!({"target": TARGET, "id": new});
            desk.ok("secret.grant", params);
            desk.beside("--odd");
            desk.beside("--both");
        }
        desk.after(30);
        let left = desk.with_value();
        assert!(left.is_subset(&desk.compared()), "{left:?}");
        desk.spare();
        assert!(lose_copies(&desk.d.home) > 0);
        let text = desk.text(CONFIG);
        let line = at(&text, PRIVATE);
        let comes = || desk.call("local.apply", json!({ "target": "codex/spare" }));
        let revoke = || {
            let params = json!({"target": TARGET, "id": new, "entry": "press"});
            desk.call("secret.revoke", params)
        };
        let (state, said) = row(&desk, TARGET, "press");
        println!("{state}: {said}");
        // The connection itself is as it was released: what stands beside it is said to those
        // who come.
        assert_eq!(state == "granted", released, "{state}");
        assert_ne!(state, "pending");
        says(&said, &["config.toml", &line]);
        let e = comes().expect_err("reads the old value");
        assert_eq!(e.code, "blocked", "{e}");
        says(&e.message, &["codex/spare", &line]);
        let e = revoke().expect_err("the old value is still there");
        says(&e.message, &[&line]);
        assert!(desk.text(CONFIG).contains(PRIVATE));
        assert!(comes().is_err(), "the refusal keeps what is on record");

        // Nobody can open what it was: it is not called gone, although nothing is found.
        let clean = text.replace(PRIVATE, "mine");
        fs::write(&path, &clean).unwrap();
        let cut = Kept::of(&desk);
        unnamed(&desk);
        let (state, said) = row(&desk, TARGET, "press");
        if !released {
            assert_ne!(state, "pending");
            says(&said, &["「press」", "本机查不了"]);
        }
        let e = comes().expect_err("nobody can say that it is gone");
        assert_eq!(e.code, "blocked", "{e}");
        says(&e.message, &["codex/spare", "本机"]);
        cut.back(&desk);

        // With its name and value it is known to be gone.
        if released {
            assert_eq!(row(&desk, TARGET, "press").0, "granted");
            revoke().unwrap();
        } else {
            assert_eq!(row(&desk, TARGET, "press").0, "pending");
        }
        comes().unwrap();
        assert!(!desk.text(CONFIG).contains(PRIVATE));
    }
}

/// The effective ledger with another record of what was released.
fn rewrite(desk: &Desk, change: impl Fn(&mut Option<Traces>)) {
    let env = desk.d.svc.env();
    let paths = env.paths();
    let lock = TxLock::acquire(env.guard(), paths).unwrap();
    let writer = Writer::new(paths);
    let mut now = Ledger::load(paths, &writer).unwrap();
    change(&mut now.ledger.released_secrets);
    let changes = Changeset {
        changes: vec![now.ledger.change(&lock, &now.node).unwrap()],
        reverts: None,
        links: vec![],
    };
    writer.apply(&lock, &changes).unwrap();
}

/// The record names a secret the library never had, as after its history was written anew.
fn unnamed(desk: &Desk) {
    rewrite(desk, |all| {
        for trace in all.iter_mut().flat_map(|all| all.iter_mut()) {
            assert!(trace.secrets.remove(&desk.press), "{trace:?}");
            trace.secrets.insert("no-such-secret".into());
        }
    });
}

/// Every secret on record, whatever file it is in.
fn traced(desk: &Desk) -> BTreeSet<String> {
    let paths = desk.d.svc.env().paths();
    let now = Ledger::load(paths, &Writer::new(paths)).unwrap().ledger;
    let all = now.released_secrets.expect("there is a record");
    all.into_iter().flat_map(|t| t.secrets).collect()
}

/// The copies that say what the person had before the release are gone, and one that is there
/// yet says what was released: a setting of their own with the same value is not taken for the
/// released one. The person is told where it is, and nothing is written.
#[test]
fn a_setting_from_before_a_release_is_never_changed_without_the_copy_that_shows_it() {
    let desk = solo();
    desk.beside("--third");
    desk.d.timed().unwrap();
    // Two of them: what is before the second has a released value, so it goes after a month.
    desk.release(TARGET, "fold");
    let path = desk.d.home.join(CONFIG);
    let own = format!(
        "{}\n[mcp_servers.own]\nurl = \"https://own.paper.invalid\"\n\n[mcp_servers.own.http_headers]\nX-Token = \"{PRIVATE}\"\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();
    desk.release(TARGET, "press");
    desk.beside("--odd");
    desk.beside("--both");
    desk.after(30);
    let was = format!("Authorization = \"Bearer {PRIVATE}\"");
    let text = desk.text(CONFIG);
    assert!(text.contains(&was), "{text}");
    let edited = text.replace(&was, "Authorization = \"Bearer mine\"");
    fs::write(&path, &edited).unwrap();
    let line = at(&edited, "X-Token");
    let params = json!({"target": TARGET, "id": desk.press});
    let e = desk.call("secret.revoke", params).unwrap_err();
    says(&e.message, &[&line, "分不清是不是你原来就有的"]);
    assert_eq!(desk.text(CONFIG), edited);
}

/// The connection goes to another landing that reads the same file, and gets its new secret
/// there: what was released to the first one is looked for all the same, before the second
/// release and after it, whether the first landing stays or not.
#[test]
fn a_released_secret_is_looked_for_when_its_connection_goes_to_another_landing() {
    for gone in [false, true] {
        println!("gone: {gone}");
        let desk = switched();
        desk.layout(|text| {
            let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
            let targets = doc["targets"].as_array_of_tables_mut().unwrap();
            let mut all = targets.iter_mut();
            let codex = all.find(|t| t["id"].as_str() == Some("codex")).unwrap();
            let profiles = codex["native_profiles"].as_table_like_mut().unwrap();
            let common = profiles.get("personal").unwrap().clone();
            profiles.insert("personal", toml_edit::value("solo"));
            profiles.insert("work", common);
            if gone {
                profiles.remove("work");
            }
            drop(all);
            doc.to_string()
        });
        desk.accept_all();
        let user = "codex/personal";
        let line = at(&desk.text(CONFIG), PRIVATE);
        let comes = || desk.call("local.apply", json!({ "target": "codex/spare" }));
        let waits = |when: &str| {
            let kept = Kept::of(&desk);
            desk.spare();
            for all in [false, true] {
                if all {
                    assert!(lose_copies(&desk.d.home) > 0);
                }
                let e = comes().expect_err(when);
                assert_eq!(e.code, "blocked", "{when} {all}: {e}");
                says(&e.message, &["codex/spare", &line]);
                assert!(traced(&desk).contains(&desk.press), "{when}");
            }
            kept.back(&desk);
        };
        waits("before the new one is released");
        desk.ok("secret.grant", json!({"target": user, "id": SECOND}));
        waits("after that");
        desk.beside_in(user, "--odd");
        desk.beside_in(user, "--both");
        desk.d.timed().unwrap();
        desk.after(30);
        waits("a month later");

        let line = at(&desk.text(CONFIG), PRIVATE);
        says(&row(&desk, user, "press").1, &[&line]);
        let params = json!({"target": user, "id": SECOND, "entry": "press"});
        let e = desk.call("secret.revoke", params.clone()).unwrap_err();
        says(&e.message, &[&line]);
        assert!(traced(&desk).contains(&desk.press));
        // Gone from the file, it goes from the record with the next round.
        let clean = desk.text(CONFIG).replace(PRIVATE, "mine");
        fs::write(desk.d.home.join(CONFIG), clean).unwrap();
        desk.ok("secret.revoke", params);
        assert_eq!(traced(&desk), BTreeSet::new());
        desk.spare();
        comes().unwrap();
    }
}

/// The directory gets another name, and the layout follows: what was released into the file is
/// looked for under the new one.
#[test]
fn a_released_secret_is_looked_for_when_its_directory_has_another_name() {
    for month in [false, true] {
        println!("a month later: {month}");
        let desk = switched();
        if month {
            desk.after(30);
            assert!(lose_copies(&desk.d.home) > 0);
        }
        let [old, new] = [".codex", ".codex-new"].map(|dir| desk.d.home.join(dir));
        fs::rename(&old, &new).unwrap();
        desk.layout(|text| text.replace("\"~/.codex\"", "\"~/.codex-new\""));
        let file = new.join("config.toml");
        let text = fs::read_to_string(&file).unwrap();
        let line = at(&text, PRIVATE);
        let held = desk.ok("sync.held", json!({}))["held"].clone();
        let item = held.as_array().unwrap().iter().find(|h| {
            let target = h["key"]["target"].as_str().unwrap();
            target.starts_with("codex")
        });
        let accept = json!({"item": item.unwrap()["item"], "decision": "accept"});
        let e = desk.call("sync.decide", accept).unwrap_err();
        println!("{}: {}", e.code, e.message);
        says(&e.message, &[".codex-new/config.toml", &line]);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);

        fs::write(&file, text.replace(PRIVATE, "mine")).unwrap();
        desk.d.timed().unwrap();
        desk.accept_all();
        assert!(!fs::read_to_string(&file).unwrap().contains(PRIVATE));
        // It stays on record until the person says so, by the new name of the directory.
        assert_eq!(traced(&desk), BTreeSet::from([desk.press.clone()]));
        desk.asked();
        let params = json!({"target": TARGET, "id": desk.press, "entry": "press"});
        desk.ok("secret.revoke", params);
        let asked = desk.asked().pop().unwrap().summary.join("\n");
        println!("{asked}");
        says(&asked, &[".codex-new/config.toml", &desk.press]);
        assert_eq!(traced(&desk), BTreeSet::new());
    }
}

/// Two connections with secrets of their own in one file: taking one back leaves the other on
/// record, and says nothing about it.
#[test]
fn of_two_secrets_in_one_file_the_one_taken_back_alone_is_forgotten() {
    let desk = solo();
    renew(&desk, "press", NEW);
    desk.release(TARGET, "press");
    desk.release(TARGET, "fold");
    let both = BTreeSet::from([desk.press.clone(), desk.fold.clone()]);
    assert_eq!(traced(&desk), both);
    desk.after(30);
    assert!(lose_copies(&desk.d.home) > 0);
    desk.asked();
    desk.ok("secret.revoke", json!({"target": TARGET, "id": desk.press}));
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    assert!(!asked.contains("说不准"), "{asked}");
    assert_eq!(traced(&desk), BTreeSet::from([desk.fold.clone()]));
    assert!(!desk.text(CONFIG).contains(NEW));
    assert!(desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(row(&desk, TARGET, "press").0, "pending");
    assert_eq!(row(&desk, TARGET, "fold").0, "granted");
    // Whoever comes was not confirmed to read the other one: it goes first.
    desk.spare();
    desk.ok("local.apply", json!({ "target": "codex/spare" }));
    assert!(!desk.text(CONFIG).contains(PRIVATE));
}

/// A ledger from before this record says nothing about the file: a person looks once.
#[test]
fn a_release_older_than_the_record_is_settled_by_looking_once() {
    let desk = solo();
    desk.release(TARGET, "press");
    let params = json!({"target": TARGET, "id": desk.press});
    rewrite(&desk, |all| *all = None);
    desk.spare();
    let comes = || desk.call("local.apply", json!({ "target": "codex/spare" }));
    let e = comes().unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    says(&e.message, &["codex/spare", "config.toml", "secret.revoke"]);
    let said = row(&desk, TARGET, "press").1;
    says(&said, &["config.toml", "确认没有", "secret.revoke"]);
    desk.asked();
    desk.ok("secret.revoke", params);
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    says(&asked, &["请自己打开这个文件看一遍"]);
    assert_eq!(traced(&desk), BTreeSet::new());
    comes().unwrap();
    // From now on there is a record.
    desk.release(TARGET, "press");
    assert_eq!(traced(&desk), BTreeSet::from([desk.press.clone()]));
}

/// The person had the same value in a setting of their own before the release. Taken back, the
/// secret is off the record and the setting stays; the value is no plain text for that. Nobody
/// is shown it, the library has it encrypted or not at all, and the copies made while it was
/// released go after a month.
#[test]
fn a_value_that_is_off_the_record_is_no_plain_text() {
    let desk = solo();
    desk.beside("--third");
    desk.d.timed().unwrap();
    let path = desk.d.home.join(CONFIG);
    let own = format!(
        "{}\n[mcp_servers.kept]\nurl = \"https://kept.paper.invalid\"\n\n[mcp_servers.kept.http_headers]\nX-Token = \"{PRIVATE}\"\n",
        desk.text(CONFIG)
    );
    fs::write(&path, &own).unwrap();
    assert_eq!(desk.with_value(), BTreeSet::new());
    desk.release(TARGET, "press");
    desk.beside("--odd");
    desk.beside("--both");
    desk.d.timed().unwrap();
    // The library has another value for it by now.
    renew(&desk, "press", NEW);
    // The value stands there, whoever wrote it: only a person takes it off the record.
    assert_eq!(traced(&desk), BTreeSet::from([desk.press.clone()]));
    desk.ok(
        "secret.revoke",
        json!({"target": TARGET, "id": desk.press, "entry": "press"}),
    );
    assert_eq!(traced(&desk), BTreeSet::new());
    let text = desk.text(CONFIG);
    assert_eq!(text.matches(PRIVATE).count(), 1, "{text}");
    // Only what was released has it like this. A copy with nothing but the setting is an ordinary
    // one, as it was before the release.
    let released = || {
        let paths = desk.d.svc.env().paths();
        &stored::with(paths, &format!("Bearer {PRIVATE}")) & &desk.with_value()
    };
    let during = released();
    assert!(during.len() > 2, "{during:?}");

    // `call` looks at every answer and every confirmation. The setting was edited as well.
    fs::write(&path, text.replace("X-Token", "X-Other-Token")).unwrap();
    let codex = json!([{"agent": "codex", "root": "~/.codex"}]);
    for op in catalog().iter().filter(|op| op.confirm == Confirm::Never) {
        let params = match op.method {
            "library.read" => json!({"kind": "mcp", "id": "press"}),
            "import.batch_preview" => json!({ "sources": codex }),
            method if method.starts_with("local.") => json!({ "target": TARGET }),
            _ => json!({}),
        };
        let _ = desk.call(op.method, params);
    }
    desk.beside("--odd");
    desk.d.timed().unwrap();

    // It comes into the library like any setting of theirs: as a secret.
    let mut params = json!({ "sources": codex });
    let found = desk.ok("import.batch_preview", params.clone());
    let mut rows = found["items"].as_array().unwrap().iter();
    let kept = rows.find(|r| r["id"] == "kept").unwrap();
    let key = kept["secrets"][0]["key"].as_str().unwrap();
    params["choices"] = json!({ kept["key"].as_str().unwrap(): {
        "id": "kept", "set": "solo", "encrypt": false, "secrets": { key: "encrypted" }}});
    let preview = desk.ok("import.batch_preview", params.clone());
    params["preview"] = preview["digest"].clone();
    let done = desk.ok("import.batch_commit", params);
    assert_eq!(done["published"], true, "{done}");
    let entry = fs::read_to_string(desk.d.root().join("mcp/kept.toml")).unwrap();
    assert!(entry.contains("${secret:"), "{entry}");
    // Every object, reachable or not.
    let args = ["cat-file", "--batch-all-objects", "--batch"];
    let all = Git::default().run(&desk.d.root(), &args, None).unwrap();
    let has = |part: &str| all.windows(part.len()).any(|w| w == part.as_bytes());
    assert!(has("kept.paper.invalid") && !has(PRIVATE));

    desk.after(30);
    assert_eq!(released(), BTreeSet::new());
}

/// `press` takes another secret now, which is released; the one from before stands elsewhere.
fn second() -> Desk {
    let desk = switched();
    desk.ok("secret.grant", json!({"target": TARGET, "id": SECOND}));
    assert_eq!(traced(&desk), both(&desk));
    desk
}

fn both(desk: &Desk) -> BTreeSet<String> {
    BTreeSet::from([desk.press.clone(), SECOND.into()])
}

/// A month later, without the copies, somebody new comes to read the file.
fn comes_late(desk: &Desk) -> Result<Value> {
    desk.after(30);
    lose_copies(&desk.d.home);
    desk.spare();
    desk.call("local.apply", json!({ "target": "codex/spare" }))
}

/// The way out: the person deletes the old value, takes the release back, and nothing is left on
/// record for the file.
fn settled(desk: &Desk, file: &str) {
    let path = desk.d.home.join(file);
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace(PRIVATE, "mine")).unwrap();
    assert_eq!(traced(desk), both(desk), "a person's edit settles nothing");
    let params = json!({"target": TARGET, "id": SECOND, "entry": "press"});
    desk.ok("secret.revoke", params);
    desk.ok("local.apply", json!({ "target": "codex/spare" }));
}

/// A second takeover is given back, and another file stays as it is: what was released into the
/// file that is put back stays on record.
#[test]
fn a_takeover_given_back_keeps_what_was_released_before_it() {
    for keep in [false, true] {
        let desk = second();
        desk.release("claude-code-work", "fold");
        let again = desk.ok("local.takeover_preview", json!({}));
        let done = desk.ok("local.takeover", json!({"plan": again["plan"]}));
        let mut params = json!({"batch": done["batch_id"]});
        if keep {
            let account = desk.d.home.join(ACCOUNT);
            let text = desk.text(ACCOUNT).replace("\"paper\"", "\"card\"");
            fs::write(&account, text).unwrap();
            params["keep"] = json!([account]);
        }
        let shown = desk.ok("local.takeover_revert_preview", params.clone());
        params["plan"] = shown["plan"].clone();
        if shown["plan"].is_null() {
            params.as_object_mut().unwrap().remove("plan");
        }
        desk.ok("local.takeover_revert", params);
        assert!(traced(&desk).is_superset(&both(&desk)), "keep: {keep}");
        desk.d.timed().unwrap();
        let e = comes_late(&desk).expect_err("reads the old value");
        assert_eq!(e.code, "blocked", "{e}");
        let line = at(&desk.text(CONFIG), PRIVATE);
        says(&e.message, &["codex/spare", &line]);
    }
}

/// The first takeover is given back. What it goes back to knows of no release, and the person's
/// own file has the same value: what was released since stays on record until the next takeover
/// writes it away.
#[test]
fn a_first_takeover_given_back_keeps_what_was_released_since() {
    let desk = Desk::new();
    assert_eq!(traced(&desk), BTreeSet::new());
    desk.release(TARGET, "press");
    let known = BTreeSet::from([desk.press.clone()]);
    assert_eq!(traced(&desk), known);
    desk.ok("local.takeover_revert", json!({"batch": desk.batch}));
    assert!(desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(traced(&desk), known);
    let again = desk.ok("local.takeover_preview", json!({}));
    desk.ok("local.takeover", json!({"plan": again["plan"]}));
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(traced(&desk), BTreeSet::new());
}

/// The person had the value in their own file before the takeover, and has it again now that the
/// takeover is given back. Nobody but them can say so: they are asked, nothing is taken out of
/// the file, and once they said it nobody asks again.
#[test]
fn what_a_takeover_given_back_leaves_is_the_persons_to_tell() {
    let desk = Desk::new();
    desk.release(TARGET, "fold");
    desk.release("claude-code-work", "press");
    desk.ok("local.takeover_revert", json!({"batch": desk.batch}));
    for (file, more) in [(CONFIG, "\n[tui]\ntheme = \"dark\"\n"), (ACCOUNT, "\n")] {
        let text = desk.text(file);
        assert!(text.contains(PRIVATE));
        fs::write(desk.d.home.join(file), text + more).unwrap();
    }
    desk.d.timed().unwrap();
    let released = BTreeSet::from([desk.press.clone(), desk.fold.clone()]);
    assert_eq!(traced(&desk), released);

    // What was copied elsewhere since is a released value like any other, and goes first.
    let mine = desk.text(CONFIG);
    let text = mine.clone() + "\n[notes]\ncopy = \"" + PRIVATE + "\"\n";
    fs::write(desk.d.home.join(CONFIG), &text).unwrap();
    let copy = format!("第 {} 行还有允许使用的密钥", text.lines().count());
    says(&row(&desk, "codex", "fold").1, &[&copy, "先处理别的几行"]);
    let revoke = json!({"target": "codex", "id": desk.fold, "entry": "fold"});
    let e = desk
        .call("secret.revoke", revoke)
        .expect_err("a copy is left");
    assert_eq!(e.code, "blocked", "{e}");
    assert_eq!(desk.text(CONFIG), text);
    fs::write(desk.d.home.join(CONFIG), &mine).unwrap();

    asked_whose(&desk, "codex", "fold", CONFIG);
    assert_eq!(traced(&desk), BTreeSet::from([desk.press.clone()]));
    asked_whose(&desk, "claude-code-work", "press", ACCOUNT);
    assert_eq!(traced(&desk), BTreeSet::new());
    desk.d.timed().unwrap();
    assert_eq!(told(&desk), "");
}

/// `entry` in `file` may be the person's own. They say it is: the file stays, and nothing is
/// said about it any more.
fn asked_whose(desk: &Desk, target: &str, entry: &str, file: &str) {
    let text = desk.text(file);
    let line = at(&text, PRIVATE);
    let whose = [line.as_str(), "可能是你自己原来写的", "不用删", "不改文件"];
    let (status, said) = row(desk, target, entry);
    assert_eq!(status, "unknown");
    says(&said, &whose);
    says(&said, &[&format!("target 填 {target}，entry 填 {entry}")]);
    assert!(!said.contains("只去掉密钥"), "{said}");
    desk.asked();
    let params = json!({"target": target, "id": desk.secret(entry), "entry": entry});
    let done = desk.ok("secret.revoke", params);
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    says(
        &asked,
        &[&line, "确认是你自己的，就只取消许可记录，不改文件"],
    );
    says(&done["notice"].to_string(), &[&line, "没有动"]);
    assert_eq!(desk.text(file), text);
    assert_eq!(row(desk, target, entry), ("pending".into(), String::new()));
}

/// What `secret.list` leaves to the person, and every use that is not simply waiting.
fn told(desk: &Desk) -> String {
    let list = desk.ok("secret.list", json!({}));
    let mut all = Vec::new();
    for row in list["uses"].as_array().unwrap() {
        let said = row["manual_steps"].to_string();
        let waits = row["status"] == "pending" || row["status"] == "recorded";
        if !waits || said != "[]" {
            all.push(format!("{} {} {said}", row["target"], row["entry"]));
        }
    }
    all.join("\n")
}

/// `press` for `codex/work` and no other connection. `config` is what the person had in the file.
fn only_press(config: Option<&str>) -> Desk {
    let desk = solo_on(Desk::with(config));
    let set = "sets/common.toml";
    let text = fs::read_to_string(desk.d.root().join(set)).unwrap();
    let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
    let all = doc["mcp"].as_array_mut().unwrap();
    all.retain(|v| v.as_str() != Some("fold"));
    if doc.to_string() != text {
        desk.d.reviewed(set, &doc.to_string());
        desk.d.timed().unwrap();
        desk.accept_all();
    }
    desk
}

/// What Continuo writes may be, byte for byte, what the person had: released again after it was
/// taken back, the value is a released one like any other. Only when the takeover is given back
/// are they asked whether it is theirs.
#[test]
fn the_same_bytes_again_are_not_yet_the_persons_own() {
    let desk = only_press(None);
    desk.release("codex/work", "press");
    let mine = desk.text(CONFIG);
    assert!(mine.contains(PRIVATE));
    for back in [false, true] {
        let desk = only_press(Some(&mine));
        let revoke = json!({"target": "codex/work", "id": desk.press});
        assert!(!desk.text(CONFIG).contains(PRIVATE));
        desk.release("codex/work", "press");
        desk.ok("secret.revoke", revoke.clone());
        assert!(!desk.text(CONFIG).contains(PRIVATE));
        desk.release("codex/work", "press");
        assert_eq!(desk.text(CONFIG), mine);
        let edit = |text: String| fs::write(desk.d.home.join(CONFIG), text).unwrap();
        if back {
            desk.ok("local.takeover_revert", json!({"batch": desk.batch}));
            edit(desk.text(CONFIG) + "\n[tui]\ntheme = \"dark\"\n");
            asked_whose(&desk, "codex/work", "press", CONFIG);
            assert_eq!(told(&desk), "");
            continue;
        }

        let text = mine.replace("press.paper.invalid/mcp", "press.paper.invalid/mcp2");
        assert_ne!(text, mine);
        edit(text.clone());
        refused(&desk);
        desk.ok("secret.revoke", revoke);
        assert!(!desk.text(CONFIG).contains(PRIVATE));
    }
}

/// The value counts as released: it is on the list, and somebody new does not come to read it.
fn refused(desk: &Desk) {
    let line = at(&desk.text(CONFIG), PRIVATE);
    let (status, said) = row(desk, "codex/work", "press");
    assert_eq!(status, "unknown");
    says(&said, &["config.toml", &line]);
    desk.spare();
    let e = desk.call("local.apply", json!({"target": "codex/spare"}));
    let e = e.expect_err("reads what was released to others");
    assert_eq!(e.code, "blocked", "{e}");
    says(&e.message, &["codex/spare", &line]);
}

/// The address of the connection moves in the library, and a second takeover writes it.
fn taken_over_again(desk: &Desk) -> Value {
    let path = "mcp/press.toml";
    let text = fs::read_to_string(desk.d.root().join(path)).unwrap();
    let moved = text.replace("press.paper.invalid", "moved.paper.invalid");
    assert_ne!(moved, text);
    desk.d.reviewed(path, &moved);
    let again = desk.ok("local.takeover_preview", json!({}));
    assert_eq!(again["ready"], true, "{:#}", again["blockers"]);
    desk.ok("local.takeover", json!({"plan": again["plan"]}))["batch_id"].clone()
}

/// What a second takeover puts back when it is given back is not what the person had: the first
/// one still has the file, or the released value stayed in it (`kept`). Nobody calls it theirs
/// without asking, however much it looks like it.
#[test]
fn a_second_takeover_given_back_makes_nothing_the_persons_own() {
    let first = only_press(None);
    first.release("codex/work", "press");
    let mine = first.text(CONFIG);
    let edited = mine.replace("press.paper.invalid/mcp", "press.paper.invalid/mcp2");
    assert_ne!(edited, mine);
    for (kept, both) in [(false, false), (false, true), (true, false)] {
        let desk = only_press(Some(&mine));
        let file = desk.d.home.join(CONFIG);
        desk.release("codex/work", "press");
        assert_eq!(desk.text(CONFIG), mine);
        if kept {
            fs::write(&file, mine.clone() + "\n[tui]\ntheme = \"dark\"\n").unwrap();
            let mut params = json!({"batch": desk.batch, "keep": [file]});
            let shown = desk.ok("local.takeover_revert_preview", params.clone());
            params["plan"] = shown["plan"].clone();
            if shown["plan"].is_null() {
                params.as_object_mut().unwrap().remove("plan");
            }
            desk.ok("local.takeover_revert", params);
            fs::write(&file, &mine).unwrap();
        }
        let batch = taken_over_again(&desk);
        assert_ne!(desk.text(CONFIG), mine);
        desk.ok("local.takeover_revert", json!({ "batch": batch }));
        assert_eq!(desk.text(CONFIG), mine);
        if both {
            desk.ok("local.takeover_revert", json!({"batch": desk.batch}));
            // The address that moved is published: before that nobody tells what waits.
            desk.d.timed().unwrap();
            assert_eq!(desk.text(CONFIG), mine);
            asked_whose(&desk, "codex/work", "press", CONFIG);
            assert_eq!(told(&desk), "");
            continue;
        }
        fs::write(&file, &edited).unwrap();
        refused(&desk);
        let revoke = json!({"target": "codex/work", "id": desk.press, "entry": "press"});
        if kept {
            // It is none of theirs, so they do as they are told.
            let said = row(&desk, "codex/work", "press").1;
            says(&said, &["可能是你自己原来写的", "不是你的，先打开"]);
            fs::write(&file, edited.replace(PRIVATE, "mine")).unwrap();
        }
        desk.ok("secret.revoke", revoke);
        assert!(!desk.text(CONFIG).contains(PRIVATE));
        assert_eq!(traced(&desk), BTreeSet::new());
    }
}

/// The file is away for a round, or another one without the value is in its place, and it comes
/// back as it was.
#[test]
fn a_file_that_was_away_for_a_while_is_as_it_was() {
    for clean in [false, true] {
        let desk = second();
        let (path, text) = (desk.d.home.join(CONFIG), desk.text(CONFIG));
        let away = desk.d.home.join(".codex/away");
        fs::rename(&path, &away).unwrap();
        if clean {
            fs::write(&path, text.replace(PRIVATE, "mine")).unwrap();
        }
        let _ = desk.d.timed();
        assert_eq!(traced(&desk), both(&desk), "clean: {clean}");
        fs::rename(&away, &path).unwrap();
        desk.d.timed().unwrap();
        let e = comes_late(&desk).expect_err("reads the old value");
        assert_eq!(e.code, "blocked", "{e}");
        says(&e.message, &["codex/spare", &at(&text, PRIVATE)]);
        settled(&desk, CONFIG);
        assert_eq!(traced(&desk), BTreeSet::new());
    }
}

/// A file that is gone for good: the person says so once.
#[test]
fn a_file_that_is_gone_is_settled_by_the_person() {
    for all in [false, true] {
        let desk = second();
        let path = desk.d.home.join(CONFIG);
        match all {
            true => fs::remove_dir_all(path.parent().unwrap()).unwrap(),
            false => fs::remove_file(&path).unwrap(),
        }
        let _ = desk.d.timed();
        assert_eq!(traced(&desk), both(&desk), "the directory: {all}");
        if all {
            let (_, said) = row(&desk, TARGET, "press");
            says(&said, &["目录现在不在", "secret.revoke"]);
        }
        desk.asked();
        let params = json!({"target": TARGET, "id": SECOND, "entry": "press"});
        desk.ok("secret.revoke", params);
        let asked = desk.asked().pop().unwrap().summary.join("\n");
        println!("{asked}");
        says(&asked, &["config.toml", &desk.press, "确认"]);
        assert_eq!(traced(&desk), BTreeSet::new());
        assert!(!path.exists());
    }
}

/// The directory got another name and the agent made a new one with the old: the record is about
/// the one it was written into, however clean the other is, and the person is told which.
#[test]
fn a_directory_made_anew_does_not_stand_for_the_one_it_was_written_into() {
    let desk = second();
    let (old, new) = (desk.d.home.join(".codex"), desk.d.home.join(".codex-new"));
    fs::rename(&old, &new).unwrap();
    fs::create_dir(&old).unwrap();
    fs::write(old.join("config.toml"), "model = \"paper\"\n").unwrap();
    for _ in 0..2 {
        let _ = desk.d.timed();
        assert_eq!(traced(&desk), both(&desk));
    }
    desk.after(30);
    lose_copies(&desk.d.home);
    desk.layout(|text| text.replace("\"~/.codex\"", "\"~/.codex-new\""));
    desk.d
        .put(".codex-new/spare.config.toml", "model = \"foil\"\n", 0o644);
    desk.layout(|text| profile(text, "spare", true));
    let file = ".codex-new/config.toml";
    let line = |part: &str| {
        let text = desk.text(file);
        text.lines().position(|l| l.contains(part)).unwrap() + 1
    };
    let mut lines = [line(PRIVATE), line(NEW)];
    lines.sort();
    let lines = format!("第 {}、{} 行", lines[0], lines[1]);
    let comes = || desk.call("local.apply", json!({ "target": "codex/spare" }));
    let revoke = || {
        let params = json!({"target": TARGET, "id": SECOND, "entry": "press"});
        desk.call("secret.revoke", params)
    };
    says(&comes().unwrap_err().message, &["codex/spare", &lines]);
    let e = revoke().expect_err("both are still there");
    println!("{e}");
    says(&e.message, &[".codex-new/config.toml", &lines]);
    assert_eq!(traced(&desk), both(&desk));
    assert!(comes().is_err());

    let start = Kept::of(&desk);
    for gone in [false, true] {
        start.back(&desk);
        let text = desk.text(file);
        let clean = text.replace(PRIVATE, "mine").replace(NEW, "mine");
        match gone {
            // Where it went nobody can find.
            true => {
                fs::create_dir(desk.d.home.join("away")).unwrap();
                fs::rename(&new, desk.d.home.join("away/codex")).unwrap();
            }
            false => fs::write(desk.d.home.join(file), clean).unwrap(),
        }
        desk.asked();
        revoke().unwrap();
        let asked = desk.asked().pop().unwrap().summary.join("\n");
        println!("{asked}");
        says(&asked, &["原来的", &desk.press, SECOND]);
        match gone {
            // It is there, only not where anybody looked: that is what is said.
            true => says(&asked, &["别的地方没有找", "先去那里把旧密钥删掉"]),
            false => says(&asked, &[".codex-new/config.toml"]),
        }
        assert_eq!(traced(&desk), BTreeSet::new());
        if !gone {
            comes().unwrap();
        }
    }
}

#[test]
fn revoked_text_leaves_no_plaintext_in_the_entire_data_directory() {
    let desk = solo();
    renew(&desk, "press", NEW);
    desk.release(TARGET, "press");
    desk.ok("secret.revoke", json!({"target": TARGET, "id": desk.press}));
    let paths = desk.d.svc.env().paths();
    desk.after(29);
    let files = stored::containing(paths, NEW);
    assert!(!files.is_empty());
    for file in files {
        assert_eq!(file.parent(), Some(paths.state().join("texts").as_path()));
        assert!(
            file.file_name().unwrap().to_str().unwrap().contains('.'),
            "{file:?}"
        );
    }
    assert!(!format!(
        "{:?}",
        desk.asked().iter().map(|a| &a.summary).collect::<Vec<_>>()
    )
    .contains(NEW));
    desk.after(30);
    assert_eq!(stored::containing(paths, NEW), BTreeSet::new());
}

mod damaged_retention {
    //! A single damaged record must not keep unrelated credentials on disk.
    use super::*;
    use serde_json::Value;
    use std::path::PathBuf;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Harm {
        None,
        LostOldLedger,
        ChangedOldLedger,
        LostLandingOfOldLedger,
        LostVersionOfRecord,
        LostCurrentLanding,
    }

    fn json_of(path: &std::path::Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn names(v: &Value) -> BTreeSet<String> {
        let all = v["landings"].as_object().unwrap().values();
        all.map(|v| v.as_str().unwrap().to_owned()).collect()
    }

    /// The text to harm: never one with the released value, never what is in use now unless said.
    fn victim(desk: &Desk, harm: Harm) -> Option<PathBuf> {
        let paths = desk.d.svc.env().paths();
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        let now = json_of(&ledger);
        let texts = paths.state().join("texts");
        let current = continuo_core::v2::contract::sha256_hex(&fs::read(&ledger).unwrap());
        let mut old: Vec<String> = Vec::new();
        for e in Writer::new(paths)
            .receipts()
            .unwrap()
            .into_iter()
            .flat_map(|r| r.entries)
        {
            if e.path != ledger {
                continue;
            }
            for name in [e.backup, e.baseline].into_iter().flatten() {
                let id = json_of(&paths.writer_state().join(name))["data"]["text"].clone();
                let id = id.as_str().unwrap().to_owned();
                if id != current && !old.contains(&id) {
                    old.push(id);
                }
            }
        }
        // Not the first one: the takeover needs that.
        let mid = old[old.len() / 2].clone();
        let id = match harm {
            Harm::None => return None,
            Harm::LostOldLedger | Harm::ChangedOldLedger => mid,
            Harm::LostLandingOfOldLedger => {
                let used = names(&now);
                let mut all = old
                    .iter()
                    .rev()
                    .flat_map(|id| names(&json_of(&texts.join(id))));
                all.find(|id| !used.contains(id)).unwrap()
            }
            Harm::LostVersionOfRecord => {
                let used = names(&now);
                let mut all = (now["records"].as_array().unwrap().iter())
                    .flat_map(|r| r["changes"].as_array().unwrap())
                    .filter_map(|c| c["to"].as_str().or(c["from"].as_str()));
                all.find(|id| !used.contains(*id)).unwrap().to_owned()
            }
            Harm::LostCurrentLanding => {
                now["landings"]["claude-code-work"].as_str().unwrap().into()
            }
        };
        Some(texts.join(id))
    }

    fn run(harm: Harm) {
        let desk = solo();
        renew(&desk, "press", NEW);
        desk.release(TARGET, "press");
        desk.ok("secret.revoke", json!({"target": TARGET, "id": desk.press}));
        let paths = desk.d.svc.env().paths();
        assert!(!stored::containing(paths, NEW).is_empty());
        if let Some(file) = victim(&desk, harm) {
            assert!(!fs::read_to_string(&file).unwrap().contains(NEW));
            match harm {
                Harm::ChangedOldLedger => fs::write(&file, b"changed").unwrap(),
                _ => fs::remove_file(&file).unwrap(),
            }
        }
        desk.after(30);
        assert!(
            stored::containing(paths, NEW).is_empty(),
            "{harm:?} at 30 days"
        );
        let status = desk.ok("sync.status", json!({}));
        if harm != Harm::None {
            assert!(
                status["cleanup"]
                    .as_str()
                    .is_some_and(|s| s.contains("清理")),
                "{harm:?}"
            );
        }
        assert!(!status.to_string().contains(NEW));
        stored::applies(paths, &desk.d.home, 60);
        desk.after(400);
        assert!(
            stored::containing(paths, NEW).is_empty(),
            "{harm:?} at 400 days"
        );
    }

    #[test]
    fn nothing_harmed() {
        run(Harm::None);
    }
    #[test]
    fn an_old_ledger_lost() {
        run(Harm::LostOldLedger);
    }
    #[test]
    fn an_old_ledger_changed() {
        run(Harm::ChangedOldLedger);
    }
    #[test]
    fn a_landing_of_an_old_ledger_lost() {
        run(Harm::LostLandingOfOldLedger);
    }
    #[test]
    fn a_version_of_a_record_lost() {
        run(Harm::LostVersionOfRecord);
    }
    #[test]
    fn a_current_landing_lost() {
        run(Harm::LostCurrentLanding);
    }

    /// What `secret.list` says to do takes the value out of the file, whatever became of the
    /// stored text of the landing.
    fn taken_back(harm: &str) {
        let desk = solo();
        desk.release(TARGET, "press");
        let paths = desk.d.svc.env().paths();
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        assert!(desk.text(CONFIG).contains(PRIVATE));
        let id = json_of(&ledger)["landings"][TARGET]
            .as_str()
            .unwrap()
            .to_owned();
        let file = paths.state().join("texts").join(id);
        match harm {
            "changed" => fs::write(&file, b"changed").unwrap(),
            "lost" => fs::remove_file(&file).unwrap(),
            _ => {}
        }
        if harm != "nothing" {
            let list = desk.ok("secret.list", json!({}));
            assert!(!list.to_string().contains("已经没有配置用它"));
            assert!(!list.to_string().contains("想连这一条一起拿掉"));
            assert!(list.to_string().contains("secret.revoke"));
            assert!(!list.to_string().contains(PRIVATE));
        }
        let mut params = json!({"target": TARGET, "id": desk.press});
        if harm != "lost" {
            params["entry"] = json!("press");
        }
        desk.ok("secret.revoke", params);
        assert!(!desk.text(CONFIG).contains(PRIVATE), "{harm}");
        assert!(!json_of(&ledger)["released"].to_string().contains("press"));
        assert!(!traced(&desk).contains(&desk.press));
        if harm == "lost" {
            assert!(!file.exists());
        } else if harm == "changed" {
            assert_eq!(fs::read(&file).unwrap(), b"changed");
        }
    }
    #[test]
    fn a_release_is_taken_back() {
        taken_back("nothing");
    }
    #[test]
    fn a_release_is_taken_back_where_the_landing_is_lost() {
        taken_back("lost");
    }
    #[test]
    fn a_release_is_taken_back_where_the_landing_was_changed() {
        taken_back("changed");
    }

    /// The landing cannot be read for a while: what was released to it stays on record.
    #[test]
    fn a_release_outlives_a_landing_that_could_not_be_read() {
        let desk = solo();
        desk.release(TARGET, "press");
        let paths = desk.d.svc.env().paths();
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        let on_record = || {
            let now = json_of(&ledger);
            (now["released"].clone(), now["released_secrets"].clone())
        };
        let was = on_record();
        let text = desk.text(CONFIG);
        let id = json_of(&ledger)["landings"][TARGET]
            .as_str()
            .unwrap()
            .to_owned();
        let file = paths.state().join("texts").join(id);
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, b"changed").unwrap();
        desk.d.timed().unwrap();
        assert_eq!(on_record(), was);
        assert_eq!(desk.text(CONFIG), text);
        fs::write(&file, bytes).unwrap();
        desk.d.timed().unwrap();
        assert_eq!(on_record(), was);
        assert_eq!(row(&desk, TARGET, "press").0, "granted");
        assert_eq!(desk.text(CONFIG), text);
    }
}

mod damaged_manifest {
    use super::*;
    use serde_json::Value;
    use std::path::{Path, PathBuf};

    fn json_of(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn texts(desk: &Desk) -> PathBuf {
        desk.d.svc.env().paths().state().join("texts")
    }

    fn released() -> Desk {
        let desk = solo();
        renew(&desk, "press", NEW);
        desk.release(TARGET, "press");
        desk
    }

    fn cleanup(desk: &Desk) -> String {
        desk.ok("sync.status", json!({}))["cleanup"].to_string()
    }

    /// One of the lists of what a write replaced is broken: `words` is what is in it then.
    fn manifest(words: Option<&str>) {
        let desk = released();
        desk.ok("secret.revoke", json!({"target": TARGET, "id": desk.press}));
        let paths = desk.d.svc.env().paths();
        assert!(!stored::containing(paths, NEW).is_empty());
        // Of an agent's file without the value, and not what is compared now.
        let now = desk.compared();
        let with = stored::with(paths, NEW);
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        let mut all = Writer::new(paths)
            .receipts()
            .unwrap()
            .into_iter()
            .flat_map(|r| r.entries);
        let name = all
            .find_map(|e| {
                let name = e.backup.filter(|_| e.path != ledger)?;
                (!with.contains(&name) && !now.contains(&name)).then_some(name)
            })
            .unwrap();
        let file = paths.writer_state().join(&name);
        if let Some(words) = words {
            fs::write(&file, words).unwrap();
        }
        desk.after(30);
        if words.is_some() {
            assert!(cleanup(&desk).contains(&name), "{}", cleanup(&desk));
        }
        let month = stored::containing(paths, NEW).len();
        stored::applies(paths, &desk.d.home, 60);
        desk.after(400);
        // This fixture's first backup belongs to a takeover still in force.
        // A separate test ages out a damaged ordinary backup.
        let year = stored::containing(paths, NEW).len();
        assert_eq!((month, year), (0, 0));
    }
    #[test]
    fn a_manifest_whole() {
        manifest(None);
    }
    #[test]
    fn a_manifest_cut_short() {
        manifest(Some("{\"digest\":\"12"));
    }

    /// The stored copy of a file with the value is damaged, put right from the file, and what was
    /// damaged is set aside: with the value in it.
    #[test]
    fn a_damaged_copy_with_the_value_goes_as_well() {
        let desk = released();
        let paths = desk.d.svc.env().paths();
        let writer = Writer::new(paths);
        let path = desk.d.home.join(CONFIG);
        let entry = writer
            .receipts()
            .unwrap()
            .into_iter()
            .rev()
            .flat_map(|r| r.entries)
            .find(|e| e.path == path)
            .unwrap();
        let id = json_of(&paths.writer_state().join(entry.baseline.unwrap()))["data"]["text"]
            .as_str()
            .unwrap()
            .to_owned();
        let file = texts(&desk).join(&id);
        let was = fs::read_to_string(&file).unwrap();
        assert!(was.contains(NEW));
        fs::write(&file, format!("{was}\n# spoiled\n")).unwrap();
        desk.d.timed().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), was, "put right");
        let aside = || -> Vec<PathBuf> {
            let all = stored::containing(paths, "# spoiled");
            all.into_iter().collect()
        };
        assert_eq!(aside().len(), 1);
        desk.ok("secret.revoke", json!({"target": TARGET, "id": desk.press}));
        desk.after(29);
        assert_eq!(aside().len(), 1);
        desk.after(30);
        assert_eq!(stored::containing(paths, NEW), BTreeSet::new());
    }

    /// The copy of a file several landings read is damaged while the file is not what it was:
    /// `edit` is what changed there (the agent's own words, or what the landings share).
    fn shared_place(edit: Option<(&str, &str)>, harm: bool, accept: bool) {
        let desk = Desk::new();
        desk.release_all();
        let paths = desk.d.svc.env().paths();
        let path = desk.d.home.join(CONFIG);
        let last = || {
            Writer::new(paths)
                .receipts()
                .unwrap()
                .into_iter()
                .rev()
                .flat_map(|r| r.entries)
                .find(|e| e.path == path)
                .unwrap()
        };
        let text = desk.text(CONFIG);
        if let Some((was, now)) = edit {
            assert!(text.contains(was), "{text}");
            fs::write(&path, text.replacen(was, now, 1)).unwrap();
        }
        let edited = desk.text(CONFIG);
        if harm {
            let id = json_of(&paths.writer_state().join(last().baseline.unwrap()))["data"]["text"]
                .as_str()
                .unwrap()
                .to_owned();
            fs::write(texts(&desk).join(id), "spoiled").unwrap();
        }
        for round in 1..=2 {
            desk.d.timed().unwrap();
            assert_eq!(
                desk.ok("sync.held", json!({}))["held"],
                json!([]),
                "round {round}"
            );
            if accept && round == 1 {
                for item in [
                    "codex:mcp:press",
                    "codex/personal:mcp:press",
                    "codex/work:mcp:press",
                    "codex:always:note-0",
                ] {
                    assert!(desk
                        .call("sync.decide", json!({"item": item, "decision": "accept"}))
                        .is_err());
                }
            }
            assert!(desk.text(CONFIG) == edited);
            assert!(desk.text(".codex/AGENTS.md").contains("blue swatches"));
        }
    }
    const OWN: (&str, &str) = ("persistence = \"none\"", "persistence = \"all\"");
    const THEIRS: (&str, &str) = ("args = [\"--even\"]", "args = [\"by-hand\"]");
    #[test]
    fn a_shared_place_edited_by_hand() {
        shared_place(Some(THEIRS), false, false);
    }
    #[test]
    fn a_shared_place_with_a_damaged_copy() {
        shared_place(None, true, false);
    }
    #[test]
    fn a_shared_place_the_agent_wrote_to_with_a_damaged_copy() {
        shared_place(Some(OWN), true, false);
    }
    #[test]
    fn a_shared_place_edited_by_hand_with_a_damaged_copy() {
        shared_place(Some(THEIRS), true, false);
    }
    #[test]
    fn a_shared_place_with_a_damaged_copy_and_what_it_asks_accepted() {
        shared_place(Some(OWN), true, true);
    }

    /// Everything can still be given back while the record of one landing cannot be read.
    fn given_back(harm: bool) {
        let desk = Desk::new();
        desk.release_all();
        let paths = desk.d.svc.env().paths();
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        if harm {
            let id = json_of(&ledger)["landings"]["claude-code-work"]
                .as_str()
                .unwrap()
                .to_owned();
            fs::remove_file(texts(&desk).join(id)).unwrap();
            desk.d.timed().unwrap();
        }
        let batch = json!({"batch": desk.batch});
        desk.call("local.takeover_revert_preview", batch.clone())
            .unwrap();
        let done = desk.call("local.takeover_revert", batch);
        done.unwrap();
        assert!(desk.found() == desk.original);
    }
    #[test]
    fn a_takeover_is_given_back() {
        given_back(false);
    }
    #[test]
    fn a_takeover_is_given_back_with_a_damaged_record() {
        given_back(true);
    }

    #[test]
    fn shared_edit_with_a_missing_reader_explains_manual_recovery() {
        let desk = Desk::new();
        let file = ".codex/AGENTS.md";
        let path = desk.d.home.join(file);
        let before = desk.text(file);
        let mine = before.replacen("Use the blue swatches.", "Words only I have.", 1);
        assert_ne!(before, mine);
        fs::write(&path, &mine).unwrap();
        let paths = desk.d.svc.env().paths();
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        let id = "codex/personal";
        fs::remove_file(texts(&desk).join(json_of(&ledger)["landings"][id].as_str().unwrap()))
            .unwrap();
        desk.d.timed().unwrap();
        let e = desk.call("local.apply", json!({"target":id})).unwrap_err();
        assert!(
            e.message.contains("先另存手改内容") && e.message.contains(id),
            "{e}"
        );
        assert_eq!(e.details.unwrap()["reason"], "shared_record_missing");
        assert_eq!(desk.text(file), mine);
        fs::write(path, &before).unwrap();
        desk.ok("local.apply", json!({"target":id}));
        desk.d.timed().unwrap();
        assert_eq!(desk.ok("local.status", json!({}))["unavailable"], json!([]));
    }

    #[test]
    fn abandoning_a_departed_profile_preserves_released_secrets() {
        let desk = released();
        let paths = desk.d.svc.env().paths();
        let ledger = continuo_core::v2::effective::ledger_path(paths);
        let id = json_of(&ledger)["landings"][TARGET]
            .as_str()
            .unwrap()
            .to_owned();
        let before = desk.text(CONFIG);
        let traces = json_of(&ledger)["released_secrets"].clone();
        assert!(traced(&desk).contains(&desk.press));
        fs::remove_file(texts(&desk).join(id)).unwrap();
        desk.layout(|text| profile(text, "work", false));
        let args = json!({"target":TARGET,"action":"abandon"});
        desk.ok("local.apply", args);
        assert_eq!(desk.text(CONFIG), before);
        assert_eq!(json_of(&ledger)["released_secrets"], traces);
        desk.d.timed().unwrap();
        assert!(traced(&desk).contains(&desk.press));
        assert!(desk.text(CONFIG).contains(NEW));
        desk.ok(
            "secret.revoke",
            json!({"target":TARGET,"entry":"press","id":desk.press}),
        );
        assert!(!desk.text(CONFIG).contains(NEW));
        assert!(!traced(&desk).contains(&desk.press));
    }
}
