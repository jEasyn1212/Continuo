//! The writer's stored copies past their time (docs/m1-interfaces.md §12.20): what still has a
//! use stays whatever its age, what was cleared is offered nowhere, and who triggers it.
use super::*;
use continuo_core::v2::{
    contract::{digest_json, Code, Receipt, ReceiptEntry},
    writer::Writer,
};
use std::{
    collections::BTreeSet,
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant, SystemTime},
};

const CLAUDE: &str = "claude-code";

impl Lab {
    fn local(&self) -> LocalPaths {
        LocalPaths::for_home(&self.home.canonicalize().unwrap())
    }

    fn lock(&self) -> TxLock {
        let home = self.home.canonicalize().unwrap();
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        TxLock::acquire(&guard, &self.local()).unwrap()
    }

    fn receipt(&self, id: &str) -> Receipt {
        Writer::new(&self.local()).receipt(id).unwrap().unwrap()
    }

    /// The records of `count` more applies, to an agent file no landing owns.
    fn applies(&self, count: usize) {
        let _lock = self.lock();
        let dir = self.config().join("state/writer");
        let path = self.home.canonicalize().unwrap().join(".filler");
        let next = Writer::new(&self.local()).receipts().unwrap().len() + 1;
        for seq in next..next + count {
            let id = uuid::Uuid::new_v4().to_string();
            let digest = |n: usize| Some(format!("{n:064x}"));
            let data = Receipt {
                changeset: format!("{seq:064x}"),
                writes: 1,
                entries: vec![ReceiptEntry {
                    path: path.clone(),
                    before: digest(seq - 1),
                    after: digest(seq),
                    backup: None,
                    baseline: None,
                    written: true,
                    before_mode: None,
                    after_mode: None,
                    fragments: vec![],
                }],
                reverts: None,
                id: id.clone(),
            };
            let record = json!({"digest": digest_json(&data).unwrap(), "data": data});
            let file = dir.join(format!("receipt-{seq:020}-{id}.json"));
            fs::write(&file, record.to_string()).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    /// Everything written so far was written `days` ago.
    fn age(&self, days: u64) {
        let then = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
        for (path, _) in tree(&self.config().join("state/writer")) {
            fs::File::open(path).unwrap().set_modified(then).unwrap();
        }
    }

    fn stored(&self) -> BTreeSet<String> {
        tree(&self.config().join("state/writer"))
            .into_keys()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
            .collect()
    }

    fn has(&self, copy: &Option<String>) -> bool {
        self.stored().contains(copy.as_ref().unwrap())
    }

    /// Which copies receipt `id` still has: `(backups, baselines)`.
    fn copies_of(&self, id: &str) -> (usize, usize) {
        let stored = self.stored();
        let r = self.receipt(id);
        let count = |names: Vec<&String>| names.iter().filter(|n| stored.contains(**n)).count();
        (
            count(r.entries.iter().filter_map(|e| e.backup.as_ref()).collect()),
            count(
                r.entries
                    .iter()
                    .filter_map(|e| e.baseline.as_ref())
                    .collect(),
            ),
        )
    }

    fn apply_note(&self, line: &str) -> String {
        self.note(line);
        applied(self)["receipt"].as_str().unwrap().to_owned()
    }

    /// A round that brings nothing new.
    fn quiet_round(&self) {
        let before = self.claude_md();
        let ledger = self.ledger();
        self.ok("sync.run", json!({}));
        assert_eq!((self.claude_md(), self.ledger()), (before, ledger));
    }

    fn mine(&self) -> Value {
        self.look("local.receipts", json!({"target": CLAUDE}))
    }
}

/// Both limits have to be passed, and even then the last write to a file can be rolled back and
/// a hand edit compared with it.
#[test]
fn a_copy_goes_past_both_limits_and_only_when_nothing_needs_it() {
    let lab = Lab::new();
    lab.imported();
    let first = applied(&lab)["receipt"].as_str().unwrap().to_owned();
    let once = lab.claude_md();
    let second = lab.apply_note("Fold along the grain.\n");
    let twice = lab.claude_md();
    let all = lab.copies_of(&first);
    assert_eq!(all, (2, 2), "the file and the effective ledger");

    // The second apply and 48 more: one short of fifty, however old.
    lab.applies(48);
    lab.age(400);
    lab.quiet_round();
    assert_eq!(lab.copies_of(&first), all);
    // Fifty, but not a month.
    lab.applies(1);
    lab.age(29);
    let before = lab.stored();
    lab.quiet_round();
    assert_eq!(lab.stored(), before);

    lab.age(31);
    let receipts = Writer::new(&lab.local()).receipts().unwrap();
    let owned = Writer::new(&lab.local()).ownership().unwrap();
    let listed = lab.mine();
    assert_eq!(ids(&listed), [second.as_str()]);
    lab.quiet_round();
    assert_eq!(lab.copies_of(&first), (0, 0));
    assert_eq!(
        before.len() - lab.stored().len(),
        4,
        "only what the first apply kept"
    );
    // Every record is there, and says what it said.
    assert_eq!(Writer::new(&lab.local()).receipts().unwrap(), receipts);
    assert_eq!(Writer::new(&lab.local()).ownership().unwrap(), owned);
    assert_eq!(lab.mine(), listed);

    // The second is past both limits too, and still the last write to its file.
    lab.applies(1);
    lab.age(31);
    lab.quiet_round();
    assert_eq!(lab.copies_of(&second), all);
    assert_eq!(ids(&lab.mine()), [second.as_str()]);
    let edited = twice.replace("Fold along", "Fold across");
    fs::write(lab.home.join(".claude/CLAUDE.md"), &edited).unwrap();
    let shown = lab.look(
        "local.reclaim_preview",
        json!({"target": CLAUDE, "path": "~/.claude/CLAUDE.md"}),
    );
    assert!(
        diff(&shown["edit"]).contains("\n-Fold along the grain.\n"),
        "{shown}"
    );
    fs::write(lab.home.join(".claude/CLAUDE.md"), &twice).unwrap();
    lab.does("local.rollback", json!({"receipt": second}));
    assert_eq!(lab.claude_md(), once);

    // The file is as the first apply left it again, but that one can not be undone any more:
    // it is not offered, not picked, and refused by name before anything is written.
    assert_eq!(lab.mine(), json!({"receipts": []}));
    lab.refuses("local.rollback", json!({"target": CLAUDE}), "not_found");
    lab.fail(
        "local.rollback_preview",
        json!({"target": CLAUDE}),
        "not_found",
    );
    let e = lab.refuses("local.rollback", json!({"receipt": first}), "not_found");
    assert!(e.message.contains("no longer stored"), "{e}");
    assert_eq!(lab.claude_md(), once);
    lab.sentinel_intact();
}

/// Rounds after an apply only move the effective ledger on. Undoing the apply needs the first
/// of those versions; the others go.
#[test]
fn an_apply_followed_by_rounds_keeps_the_one_ledger_version_it_needs() {
    let lab = Lab::new();
    lab.imported();
    let first = applied(&lab)["receipt"].as_str().unwrap().to_owned();
    let written = lab.claude_md();
    let mut rounds = Vec::new();
    for n in 0..3 {
        // Waits for a decision: only the ledger changes.
        lab.note(&format!("Run !`make check{n}` first.\n"));
        lab.ok("sync.run", json!({}));
        assert_eq!(lab.claude_md(), written);
        let last = Writer::new(&lab.local()).receipts().unwrap().pop().unwrap();
        assert_eq!(last.writes, 1, "the ledger alone");
        rounds.push(last.id);
    }
    assert_eq!(rounds.iter().collect::<BTreeSet<_>>().len(), 3);
    let preview = lab.look("local.rollback_preview", json!({"receipt": first}));
    lab.applies(50);
    lab.age(31);
    lab.quiet_round();
    assert_eq!(lab.copies_of(&first).0, 2);
    assert_eq!(lab.copies_of(&rounds[0]), (1, 0));
    assert_eq!(lab.copies_of(&rounds[1]), (0, 0));
    assert_eq!(lab.copies_of(&rounds[2]), (0, 2), "both files as they are");
    assert_eq!(
        lab.look("local.rollback_preview", json!({"receipt": first})),
        preview
    );
    assert_eq!(ids(&lab.mine()), [first.as_str()]);
    lab.does("local.rollback", json!({"receipt": first}));
    assert_eq!(lab.claude_md().as_bytes(), ORIGINAL);
    lab.sentinel_intact();
}

/// A takeover can be given back for as long as it was not: the batch keeps its copies, and those
/// of the first write to anything else since. Given back, it is history like the rest.
#[test]
fn a_takeover_batch_stays_whole_until_it_was_given_back() {
    let lab = Lab::new();
    three_agents(&lab);
    // Not part of the takeover: nothing the library had then goes there.
    let account = lab.home.join(".claude.json");
    fs::write(&account, "{\"account\":\"paper\",\"theme\":\"dark\"}\n").unwrap();
    let files = || -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
        [".claude", ".codex", ".hermes"]
            .iter()
            .flat_map(|dir| tree(&lab.home.join(dir)))
            .filter(|(path, _)| !path.is_dir())
            .map(|(path, (mode, _, _, bytes))| (path, (mode, bytes)))
            .chain([(account.clone(), (0, fs::read(&account).unwrap()))])
            .collect()
    };
    let before = files();
    let batch = lab.take_over();
    let taken = lab.takeover_state().batch(&batch).unwrap().clone();
    let taken = taken.receipt_id.unwrap();
    let whole = lab.copies_of(&taken);
    assert!(whole.0 > 3 && whole.1 >= 3, "{whole:?}");
    let accept = || {
        lab.ok("sync.run", json!({}));
        while let Some(item) = lab.ok("sync.held", json!({}))["held"].get(0) {
            lab.does(
                "sync.decide",
                json!({"item": item["item"], "decision": "accept"}),
            );
        }
    };
    // Installed since, then changed twice: a copied skill, a connection, a note.
    lab.copies();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let set = format!("{set}skills = [\"fold\"]\nmcp = [\"paper\"]\n");
    let mcp = |n: usize| format!("transport = \"stdio\"\ncommand = \"paper-{n}\"\n");
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", FOLD_SKILL, false),
        ("mcp/paper.toml", mcp(0).as_bytes(), false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    accept();
    // Hermes, the last one in the layout, has it as a copy.
    let skill = lab.home.join(".hermes/skills/fold/SKILL.md");
    assert_eq!(fs::read(&skill).unwrap(), FOLD_SKILL);
    for (n, line) in ["Then unfold.\n", "Then rest.\n"].iter().enumerate() {
        let changed = [FOLD_SKILL, line.as_bytes()].concat();
        lab.reviewed_edit("skills/fold/SKILL.md", &changed);
        lab.reviewed_edit("mcp/paper.toml", mcp(n + 1).as_bytes());
        lab.note(line);
        accept();
        assert_eq!(fs::read(&skill).unwrap(), changed);
        assert!(lab.claude_md().contains(line));
        let account = fs::read_to_string(&account).unwrap();
        assert!(account.contains(&format!("paper-{}", n + 1)), "{account}");
    }
    lab.applies(50);
    let ask = json!({"batch": batch});
    let preview = lab.look("local.takeover_revert_preview", ask.clone());
    assert_eq!(preview["ready"], true, "{preview}");

    lab.age(400);
    // More than one round clears: the next goes on with the rest.
    let mut stored = lab.stored();
    loop {
        lab.quiet_round();
        let left = lab.stored();
        if left == stored {
            break;
        }
        stored = left;
    }
    assert_eq!(lab.copies_of(&taken), whole);
    let receipts = Writer::new(&lab.local()).receipts().unwrap();
    let since: Vec<_> = receipts.iter().skip_while(|r| r.id != taken).collect();
    let versions = |name: &str| -> Vec<bool> {
        let entries = since[1..].iter().flat_map(|r| &r.entries);
        let replaced = entries.filter(|e| e.backup.is_some() && e.path.ends_with(name));
        replaced.map(|e| lab.has(&e.backup)).collect()
    };
    // The account file as it was before Continuo first wrote it, and no version after that.
    // The skill was not there; the note is in the takeover's own backup.
    assert_eq!(versions("home/.claude.json"), [true, false, false]);
    assert_eq!(versions(".hermes/skills/fold/SKILL.md"), [false, false]);
    assert_eq!(versions(".claude/CLAUDE.md"), [false, false]);
    // The preview is the same, and what it writes is what was there.
    assert_eq!(
        lab.look("local.takeover_revert_preview", ask.clone()),
        preview
    );
    lab.does(
        "local.takeover_revert",
        json!({"batch": batch, "plan": preview["plan"]}),
    );
    assert_eq!(files(), before);

    lab.applies(50);
    lab.age(31);
    // The checkout went back with the takeover, and the lab's commits carry no review: this
    // round is refused, and clears all the same.
    let caller = Caller::cli_batch(Policy::FULL);
    let refused = lab.service.call(&caller, "sync.run", json!({}));
    assert!(Code::Blocked.is(&refused.unwrap_err()));
    assert_eq!(lab.copies_of(&taken), (0, 0));
    // The takeover's own backup is not part of this.
    let own = lab
        .config()
        .join("state/takeover")
        .join(&batch)
        .join("backup.json");
    assert!(own.is_file());
    lab.sentinel_intact();
}

/// Rounds look whatever came of them, an App once when it opens, a read never; and nobody waits
/// for the lock to do it.
#[test]
fn clearing_follows_writes_rounds_and_an_opened_app_and_waits_for_nobody() {
    let lab = Lab::new();
    lab.imported();
    let approve = std::sync::Arc::new(Approve::default());
    let app = Caller::app(Policy::FULL, Box::new(Shared(approve)));
    let expired = |line: &str| {
        let last = lab.apply_note(line);
        lab.apply_note("Again.\n");
        lab.applies(50);
        lab.age(31);
        last
    };
    let kept = |id: &str| lab.copies_of(id) != (0, 0);

    let one = expired("One.\n");
    for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
        lab.service.call(&caller, "sync.status", json!({})).unwrap();
        lab.service
            .call(&caller, "local.status", json!({}))
            .unwrap();
    }
    assert!(kept(&one), "a read clears nothing");
    {
        let _held = lab.lock();
        let start = Instant::now();
        lab.service.call(&app, "sync.status", json!({})).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5), "did not wait");
    }
    assert!(kept(&one), "another operation had the lock");
    // The next one tries again, and then an open App is no longer new.
    lab.service.call(&app, "sync.status", json!({})).unwrap();
    assert!(!kept(&one));
    let two = expired("Two.\n");
    lab.service.call(&app, "sync.status", json!({})).unwrap();
    assert!(kept(&two));

    // A scheduled round without news.
    let background = Caller::background(Policy::FULL);
    lab.service
        .call(&background, "sync.run", json!({}))
        .unwrap();
    assert!(!kept(&two));

    // An operation that came to nothing, by a caller that may write; not one that may not.
    let three = expired("Three.\n");
    let reader = Caller::mcp(Policy::READ_ONLY);
    let e = lab
        .service
        .call(&reader, "sync.run", json!({}))
        .unwrap_err();
    assert_eq!(e.code, "permission_denied");
    assert!(kept(&three));
    let stale = json!({"plan": "0".repeat(64)});
    lab.fail("local.apply", stale, "plan_changed");
    assert!(!kept(&three));
    lab.sentinel_intact();
}
