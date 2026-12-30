//! The effective ledger is written only as large as it can be read again.
use super::*;
use continuo_core::v2::{
    contract::{FileChange, NodeState},
    effective::{ledger_path, Loaded, Record, RecordKind},
};
use std::os::unix::fs::PermissionsExt;

const MOST: usize = 32 * 1024 * 1024;

fn bulky(id: &str, at: u64, bytes: usize) -> continuo_core::v2::effective::RecordIndex {
    let row: continuo_core::v2::effective::RecordIndex = Record {
        id: id.into(),
        kind: RecordKind::Confirmed,
        at,
        commit: Some("commit".into()),
        changes: vec![],
        files: vec![],
        undo: Some("x".repeat(bytes)),
        left: vec![],
        order: BTreeMap::new(),
        replaced: Vec::new(),
    }
    .into();
    // Enlarge an index-only field. This synthetic row is never opened for undo.
    serde_json::from_value(serde_json::to_value(row).unwrap()).unwrap()
}

/// Every file below `dir` with its bytes' digest.
fn files(dir: &Path) -> BTreeMap<PathBuf, String> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            found.extend(files(&path));
        } else if let Ok(bytes) = fs::read(&path) {
            found.insert(path, sha256_hex(&bytes));
        }
    }
    found
}

impl Ctx<'_> {
    fn ledger(&self) -> Loaded {
        Ledger::load(&self.d.paths, &self.writer).unwrap()
    }

    fn write(&self, change: FileChange) -> Result<()> {
        let changes = Changeset {
            changes: vec![change],
            ..Default::default()
        };
        self.writer.apply(&self.lock, &changes).map(|_| ())
    }

    /// Put the ledger there with `old` records that may go once they are 30 days old, up to
    /// `spare` bytes below what can be read.
    fn fill(&self, spare: usize) {
        let mut now = self.ledger();
        now.ledger.records.insert(0, bulky("bulk", NOW, 0));
        for n in 0..50 {
            let small = bulky(&format!("small-{n}"), NOW, 0);
            now.ledger.records.push(small);
        }
        let staged = now
            .ledger
            .stage(&self.d.paths, &now.node, &Default::default())
            .unwrap();
        let size = match &staged.change.after {
            Some(NodeState::File { content, .. }) => content.len(),
            _ => unreachable!(),
        };
        now.ledger.records[0] = bulky("bulk", NOW, MOST - spare - size);
        let change = now.ledger.change(&self.lock, &now.node).unwrap();
        self.write(change).unwrap();
    }
}

/// What is written can be read back, or nothing is written.
#[test]
fn a_ledger_that_could_not_be_read_again_is_not_written() {
    let d = Device::new();
    let ctx = Ctx::new(&d);
    let mut ledger = ctx.ledger().ledger;
    ledger.records.push(bulky("bulk", NOW, MOST));
    let before = files(d.paths.config_dir());
    let written = ledger
        .change(&ctx.lock, &None)
        .and_then(|change| ctx.write(change));
    match written {
        Ok(()) => assert_eq!(ctx.ledger().ledger, ledger),
        Err(e) => {
            assert!(Code::TooLarge.is(&e), "{e:?}");
            assert!(e.message.contains("生效账本会有 32.0 MB"), "{}", e.message);
            let details = e.details.unwrap();
            assert!(details["next"].as_str().unwrap().contains("满 30 天"));
            assert_eq!(files(d.paths.config_dir()), before);
        }
    }
    // Neither does the writer take one from somebody who did not ask.
    let change = FileChange {
        path: ledger_path(&d.paths),
        before: None,
        after: Some(NodeState::file_mode(
            serde_json::to_vec(&ledger).unwrap(),
            0o600,
        )),
        fragments: vec![],
    };
    assert!(Code::TooLarge.is(&ctx.write(change).unwrap_err()));
    assert_eq!(files(d.paths.config_dir()), before);
}

/// A round that does not fit any more changes nothing at all, and goes through once the oldest
/// records may go.
#[test]
fn a_round_over_the_limit_writes_nothing_until_old_records_go() {
    let a = initial();
    let b = joined(&a);
    let mut ctx = Ctx::new(&b);
    ctx.fill(200);
    let undoable = ctx.engine().records().unwrap();
    let undoable = undoable.iter().find(|r| !r.changes.is_empty()).unwrap();
    a.publish(&[("notes/rules.md", &RULES.replace("short", "brief"), false)]);
    let head = b.pull(&ctx.lock);
    let (home, worktree) = (files(&b.home), b.worktree());
    let refused = ctx.engine().round(&head, Some(NOW)).unwrap_err();
    assert!(Code::TooLarge.is(&refused), "{refused:?}");
    // Neither is one offered that could not be written.
    let undo = ctx.engine().prepare_undo(&undoable.id).unwrap_err();
    assert!(Code::TooLarge.is(&undo), "{undo:?}");
    assert_eq!(files(&b.home), home);
    assert_eq!(b.worktree(), worktree);
    assert!(b.claude_md().contains("Keep labels short."));

    ctx.now = NOW + 31 * 24 * 3600;
    let done = ctx.engine().round(&head, Some(NOW)).unwrap();
    assert_eq!(done.applied.len(), 1);
    assert!(b.claude_md().contains("Keep labels brief."));
    assert!(fs::metadata(ledger_path(&b.paths)).unwrap().len() < 1024 * 1024);
}

/// One that an earlier version wrote too large is ours all the same: it is read, it may get
/// smaller and not larger. One that is not ours is said not to be.
#[test]
fn a_ledger_that_is_too_large_already_is_read_and_may_get_smaller() {
    let d = Device::new();
    let ctx = Ctx::new(&d);
    let path = ledger_path(&d.paths);
    let mut ledger = ctx.ledger().ledger;
    ledger.records.push(bulky("bulk", NOW, MOST));
    // The writer takes it because it was there, no smaller, before.
    let mut earlier = serde_json::to_vec(&ledger).unwrap();
    let there = earlier.clone();
    earlier[MOST / 2] = b'y';
    fs::create_dir_all(d.paths.config_dir()).unwrap();
    fs::write(&path, &earlier).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let change = |before: &[u8], after: &[u8]| FileChange {
        path: path.clone(),
        before: Some(NodeState::file_mode(before, 0o600)),
        after: Some(NodeState::file_mode(after, 0o600)),
        fragments: vec![],
    };
    ctx.write(change(&earlier, &there)).unwrap();

    let loaded = ctx.ledger();
    assert_eq!(loaded.ledger, ledger);
    ledger.applied = Some("more".into());
    let more = ledger.change(&ctx.lock, &loaded.node).unwrap_err();
    assert!(Code::TooLarge.is(&more), "{more:?}");

    fs::write(&path, &earlier).unwrap();
    let foreign = Ledger::load(&d.paths, &ctx.writer).unwrap_err();
    assert!(Code::ExternalChange.is(&foreign), "{foreign:?}");
    fs::write(&path, &there).unwrap();

    ledger.records.clear();
    let less = Changeset {
        changes: vec![ledger.change(&ctx.lock, &loaded.node).unwrap()],
        ..Default::default()
    };
    let done = ctx.writer.apply(&ctx.lock, &less).unwrap().unwrap();
    assert_eq!(ctx.ledger().ledger, ledger);
    // The rest of that write did not work out: this goes back as well.
    let back = ctx.writer.rollback_plan(&done.id).unwrap();
    ctx.writer.apply(&ctx.lock, &back).unwrap();
    assert_eq!(ctx.ledger().ledger, loaded.ledger);
}
