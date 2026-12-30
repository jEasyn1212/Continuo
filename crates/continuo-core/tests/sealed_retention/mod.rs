//! The writer's stored copies with text of an encrypted entry (docs/m1-interfaces.md §12.46):
//! they go after 30 days, however few writes followed and although one of them could still be
//! rolled back. Only a takeover that was not given back, and what drift compares, keep them.
use super::*;
use crate::stored;
use continuo_core::v2::{contract::Receipt, writer::Writer};

const WRITER: &str = ".config/continuo/state/writer";
const DESK: &str = "sets/desk.toml";

impl Device {
    /// Everything the writer has stored was written `days` ago.
    fn age(&self, days: u64) {
        stored::age(self.svc.env().paths(), days);
    }
    /// Rounds without news until one clears nothing: each removes a limited number.
    fn cleared(&self) {
        let mut stored = BTreeSet::new();
        while stored != self.stored() {
            stored = self.stored();
            let _ = self.by(&Caller::background(Policy::FULL), "sync.run", json!({}));
        }
    }
    fn stored(&self) -> BTreeSet<String> {
        fs::read_dir(self.home.join(WRITER))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }
    fn receipts(&self) -> Vec<Receipt> {
        Writer::new(self.svc.env().paths()).receipts().unwrap()
    }
    fn copies_with(&self, text: &str) -> BTreeSet<String> {
        stored::with(self.svc.env().paths(), text)
    }
    fn compared(&self) -> BTreeSet<String> {
        stored::compared(self.svc.env().paths())
    }
    fn listed(&self) -> Vec<String> {
        let rows = self.ok("local.receipts", json!({}));
        let rows = rows["receipts"].as_array().unwrap();
        let ids = rows.iter().map(|r| r["id"].as_str().unwrap().to_owned());
        ids.collect()
    }
    fn receipt_of(&self, done: &Value) -> Receipt {
        let id = done["receipt"].as_str().unwrap();
        let found = self.receipts().into_iter().find(|r| r.id == id);
        found.unwrap()
    }
    /// The person's own instructions, without a word of the encrypted entries.
    fn own_words(&self) {
        for (path, agent) in NATIVES.iter().zip(AGENTS) {
            self.write(path, &format!("My own words for {agent}.\n"), 0o644);
        }
    }
}

/// One landing uses encrypted entries, the others plain text. What was written for the one goes
/// after a month, on a round nobody asked for; the others are untouched by it.
#[test]
fn encrypted_text_goes_after_a_month_and_plain_text_does_not() {
    let a = origin(SPLIT);
    a.own_words();
    let plain = a.receipt_of(&a.apply("codex"));
    a.apply("claude-code");
    // A round, and an apply on top that can be rolled back.
    let note = "notes/claude-code.md.age";
    let text = format!("Paper rules of claude-code, {MARK}.\nNew.\n");
    push(
        &a.remote(),
        &[(note, seal(&a.remote(), text.as_bytes()))],
        true,
    );
    a.timed();
    assert!(a.text(NATIVES[0]).contains("New."));
    let record = a.ok("sync.held", json!({}))["records"][0]["id"].clone();
    a.edit(&[(
        DESK,
        Some("always = [\"claude-code\"]\nskills = [\"paper\"]\n"),
    )]);
    let sealed = a.receipt_of(&a.apply("claude-code"));
    a.timed();
    let native = a.text(NATIVES[0]);
    let before = a.stored();
    let with = a.copies_with(MARK);
    assert!(with.len() > a.compared().intersection(&with).count() + 5);
    assert!(a.listed().contains(&sealed.id) && a.listed().contains(&plain.id));

    // A day short.
    a.age(29);
    a.timed();
    assert_eq!(a.stored(), before);

    a.age(30);
    a.timed();
    let kept = a.stored();
    assert_eq!(
        a.copies_with(MARK),
        a.compared().intersection(&with).cloned().collect(),
        "only what a hand edit is compared with"
    );
    // Far fewer than fifty writes in, nothing plain goes. Directories of encrypted packages
    // and notes do, with the files that were in them.
    let gone: BTreeSet<&String> = before.difference(&kept).collect();
    let held = a.home.join(".config/continuo/out/held");
    let ledger = continuo_core::v2::effective::ledger_path(a.svc.env().paths());
    for e in a.receipts().iter().flat_map(|r| &r.entries) {
        let copies = [&e.backup, &e.baseline].into_iter().flatten();
        for copy in copies.filter(|c| gone.contains(c) && !with.contains(*c)) {
            assert!(
                e.path.starts_with(&held) || e.path == ledger,
                "{copy}: {}",
                e.path.display()
            );
        }
    }
    a.private();

    // Not offered, not picked, and refused by name before anything is written.
    assert!(!a.listed().contains(&sealed.id));
    let picked = a.ok("local.rollback_preview", json!({"target": "claude-code"}));
    assert_ne!(picked["receipt"], sealed.id);
    for m in ["local.rollback_preview", "local.rollback"] {
        let e = a.call(m, json!({"receipt": sealed.id})).unwrap_err();
        assert_eq!(e.code, "not_found", "{m}: {e}");
        assert!(
            e.message.contains("备份已经到期，不能逐字节退回"),
            "{m}: {e}"
        );
    }
    assert_eq!(a.text(NATIVES[0]), native);

    // A hand edit is still compared, and restored.
    a.clean(&["claude-code"]);
    let edited = native.replace("New.", "Mine.");
    a.write(NATIVES[0], &edited, 0o600);
    let at = json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md"});
    let status = a.ok("local.status", json!({}));
    let rows = status["targets"].as_array().unwrap();
    let row = rows.iter().find(|r| r["target"] == "claude-code").unwrap();
    assert!(row["regions"].to_string().contains("\"edited\""), "{row}");
    let mut restore = at;
    restore["action"] = json!("restore");
    a.ok("local.reclaim", restore);
    assert_eq!(a.text(NATIVES[0]), native);
    // So is a round undone: it is rendered from the library, not from these copies.
    a.ok("sync.undo_apply", json!({"record": record}));
    assert!(!a.text(NATIVES[0]).contains("New."));

    // The plain landing: as it was before that apply.
    assert!(a.listed().contains(&plain.id));
    a.ok("local.rollback", json!({"receipt": plain.id}));
    assert_eq!(a.text(NATIVES[1]), "My own words for codex.\n");
}

/// A takeover keeps what giving it back needs, encrypted or not, for as long as it was not.
#[test]
fn a_takeover_keeps_its_encrypted_text_until_it_was_given_back() {
    let a = origin(SHARED);
    a.own_words();
    let original: Vec<String> = NATIVES.iter().map(|p| a.text(p)).collect();
    let preview = a.ok("local.takeover_preview", json!({}));
    let done = a.ok("local.takeover", json!({"plan": preview["plan"]}));
    let batch = json!({"batch": done["batch_id"]});
    let taken = a.receipts().pop().unwrap();
    let copies = |r: &Receipt| -> BTreeSet<String> {
        let names = r.entries.iter().flat_map(|e| [&e.backup, &e.baseline]);
        let names: BTreeSet<String> = names.flatten().cloned().collect();
        names.intersection(&a.stored()).cloned().collect()
    };
    let whole = copies(&taken);
    assert!(!whole.is_disjoint(&a.copies_with(MARK)));
    let note = "notes/claude-code.md.age";
    for line in ["One.", "Two.", "Three."] {
        let text = format!("Paper rules of claude-code, {MARK}.\n{line}\n");
        push(
            &a.remote(),
            &[(note, seal(&a.remote(), text.as_bytes()))],
            true,
        );
        a.timed();
        assert!(a.text(NATIVES[2]).contains(line));
    }
    let preview = a.ok("local.takeover_revert_preview", batch.clone());
    a.age(400);
    a.timed();
    assert_eq!(copies(&taken), whole);
    let old = a.copies_with("One.");
    assert!(old.is_subset(&a.compared()), "written over since: {old:?}");
    let again = a.ok("local.takeover_revert_preview", batch.clone());
    assert_eq!(again, preview);
    a.ok("local.takeover_revert", batch);
    for (path, text) in NATIVES.iter().zip(&original) {
        assert_eq!(&a.text(path), text);
    }

    // Given back: a month later there is none of it but the copies `out/held` still serves.
    let until = a.receipts().len();
    a.age(29);
    a.cleared();
    assert!(!whole.is_disjoint(&a.copies_with(MARK)));
    a.age(30);
    a.cleared();
    let left = a.copies_with(MARK);
    let held = a.home.join(".config/continuo/out/held");
    for e in a.receipts()[..until].iter().flat_map(|r| &r.entries) {
        let mut copies = [&e.backup, &e.baseline].into_iter().flatten();
        if copies.any(|c| left.contains(c)) {
            assert!(e.path.starts_with(&held), "{}", e.path.display());
        }
    }
}

/// An entry encrypted later: the plain file taken out of the library, and what was written for
/// the agents and the ledger before, count from then on. Nothing goes while Git cannot say
/// which entries those are.
#[test]
fn an_entry_encrypted_later_counts_from_then_on() {
    let a = Device::new();
    a.publish();
    a.natives(PLAIN);
    a.enroll();
    import(&a, false);
    a.own_words();
    a.edit(&[(
        "sets/common.toml",
        Some("always = [\"codex\", \"hermes\"]\n"),
    )]);
    a.apply("codex");
    a.edit(&[(
        "sets/common.toml",
        Some("always = [\"hermes\", \"codex\"]\n"),
    )]);
    let last = a.receipt_of(&a.apply("codex"));
    let words = "Paper rules of codex, paper lamp.";
    a.age(400);
    a.timed();
    let before = a.copies_with(words);
    assert!(a.listed().contains(&last.id) && before.len() >= 3);

    a.ok("library.encrypt", json!({"kind": "note", "id": "codex"}));
    // One that never was in a commit: its plain file is removed from the library.
    let (loose, only) = ("library/notes/loose.md", "Loose leaves, paper lamp.\n");
    a.write(loose, only, 0o644);
    a.ok("library.encrypt", json!({"kind": "note", "id": "loose"}));
    assert!(!a.home.join(loose).exists());
    assert_eq!(a.copies_with(only).len(), 1);
    a.timed();
    a.age(31);
    // Its history cannot be read: everything stays.
    let (dir, away) = (a.s.dir().to_path_buf(), a.home.join("away"));
    let stored = a.stored();
    fs::rename(&dir, &away).unwrap();
    assert!(a.call("sync.run", json!({})).is_err());
    fs::rename(&away, &dir).unwrap();
    assert_eq!(a.stored(), stored);

    a.timed();
    assert_eq!(a.copies_with(only), BTreeSet::new());
    let left = a.copies_with(words);
    assert!(left.is_subset(&a.compared()), "{left:?}");
    assert!(!left.is_empty(), "still installed");
    assert!(!a.listed().contains(&last.id));
}

/// Check the whole data directory, including orphaned texts.
#[test]
fn damaged_retention_plaintext_from_before_encryption_expires() {
    use continuo_core::v2::{
        contract::{Changeset, TxLock},
        effective::Ledger,
    };
    let a = Device::new();
    a.publish();
    a.natives(PLAIN);
    a.enroll();
    import(&a, false);
    a.own_words();
    a.edit(&[(
        "sets/common.toml",
        Some("always = [\"codex\", \"hermes\"]\n"),
    )]);
    a.apply("codex");
    a.timed();
    let words = "Paper rules of codex, paper lamp.";
    let paths = a.svc.env().paths();
    let before = stored::containing(paths, words);
    assert!(before.len() > 1);
    a.ok("library.encrypt", json!({"kind": "note", "id": "codex"}));
    a.timed();
    let note = "notes/codex.md.age";
    push(
        &a.remote(),
        &[(note, seal(&a.remote(), b"Another text altogether.\n"))],
        true,
    );
    a.timed();
    assert!(
        a.text(NATIVES[1]).contains("Another text"),
        "{}",
        a.text(NATIVES[1])
    );
    {
        let env = a.svc.env();
        let writer = Writer::new(paths);
        let lock = TxLock::acquire(env.guard(), paths).unwrap();
        let mut now = Ledger::load(paths, &writer).unwrap();
        for row in &mut now.ledger.records {
            row.at = 1;
        }
        let change = now.ledger.change(&lock, &now.node).unwrap();
        let changes = Changeset {
            changes: vec![change],
            ..Default::default()
        };
        writer.apply(&lock, &changes).unwrap();
    }
    a.age(29);
    a.cleared();
    assert!(!stored::containing(paths, words).is_empty());
    // An unrelated missing ledger cannot extend the lifetime of plaintext
    // from before encryption, even though those texts had ordinary names.
    let ledger = continuo_core::v2::effective::ledger_path(paths);
    let current = continuo_core::v2::contract::sha256_hex(&fs::read(&ledger).unwrap());
    let old = a
        .receipts()
        .into_iter()
        .flat_map(|r| r.entries)
        .filter(|e| e.path == ledger)
        .filter_map(|e| e.baseline)
        .filter_map(|name| fs::read(paths.writer_state().join(name)).ok())
        .map(|raw| {
            serde_json::from_slice::<Value>(&raw).unwrap()["data"]["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .find(|id| id != &current)
        .unwrap();
    fs::remove_file(paths.state().join("texts").join(old)).unwrap();
    a.age(31);
    a.cleared();
    let left = stored::containing(paths, words);
    assert_eq!(left, Default::default());
}
