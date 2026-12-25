//! Stored copies past their time (`writer/retain.rs`): only what a receipt lists and still
//! describes is removed, and the receipts themselves never are.
use super::*;
use continuo_core::v2::writer::Side;
use std::{
    collections::BTreeSet,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAY: u64 = 24 * 3600;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

impl Home {
    /// One apply per text to the same file; the receipts, oldest first.
    fn versions(&self, name: &str, texts: &[&str]) -> Vec<Receipt> {
        let path = self.root.join(name);
        let mut before = None;
        for text in texts {
            self.apply(&batch_of(vec![change(path.clone(), before, file(text))]));
            before = file(text);
        }
        self.writer.receipts().unwrap()
    }

    fn at(&self, name: &Option<String>) -> PathBuf {
        self.writer.dir().join(name.as_ref().unwrap())
    }

    /// Files of the writer with `part` in their name were written `days` ago.
    fn dated(&self, part: &str, days: u64) {
        let at = SystemTime::now() - Duration::from_secs(days * DAY);
        for path in self.names() {
            if path.file_name().unwrap().to_str().unwrap().contains(part) {
                fs::File::open(path).unwrap().set_modified(at).unwrap();
            }
        }
    }

    fn names(&self) -> BTreeSet<PathBuf> {
        snapshot(self.writer.dir()).into_keys().collect()
    }
}

fn both(receipts: &[Receipt]) -> Vec<(&Receipt, usize, Side)> {
    receipts
        .iter()
        .flat_map(|r| [(r, 0, Side::Before), (r, 0, Side::After)])
        .collect()
}

#[test]
fn a_receipt_is_aged_after_thirty_days_by_the_date_of_its_file() {
    let h = Home::new();
    let receipts = h.versions("note", &["one", "two"]);
    let ids =
        |n: usize| -> BTreeSet<String> { receipts[..n].iter().map(|r| r.id.clone()).collect() };
    let later = |days: u64| {
        let aged = h.writer.aged(now() + days * DAY).unwrap();
        let any = h.writer.any_aged(now() + days * DAY).unwrap();
        assert_eq!(any, !aged.is_empty(), "both have copies here");
        aged
    };
    assert_eq!((later(0), later(29), later(31)), (ids(0), ids(0), ids(2)));
    // A clock that went back is no reason to clear anything.
    assert!(h.writer.aged(0).unwrap().is_empty());
    // The date is the receipt file's: one that was restored or touched since counts as younger.
    h.dated("", 40);
    assert_eq!(later(0), ids(2));
    h.dated(&receipts[1].id, 0);
    assert_eq!(later(0), ids(1));
    // Nothing left to clear: the receipt is old, but there is nothing to look at.
    let gone = h
        .writer
        .discard(&h.lock, both(&receipts[..1]), usize::MAX)
        .unwrap();
    assert_eq!(gone, 1, "the first write replaced nothing");
    assert!(!h.writer.any_aged(now()).unwrap());
    assert_eq!(h.writer.receipts().unwrap(), receipts);
}

#[test]
fn only_listed_copies_that_match_their_receipt_are_removed() {
    let h = Home::new();
    let receipts = h.versions("note", &["one", "two", "three", "four", "five"]);
    let owned = h.writer.ownership().unwrap();
    let entry = |n: usize| &receipts[n].entries[0];
    let outside = h.root.join("outside");
    fs::write(&outside, b"mine").unwrap();
    // Redirected, edited, and sharing its bytes with another name.
    let redirected = h.at(&entry(1).backup);
    fs::remove_file(&redirected).unwrap();
    symlink(&outside, &redirected).unwrap();
    let edited = h.at(&entry(2).backup);
    fs::write(&edited, b"not what was stored").unwrap();
    let shared = h.at(&entry(3).backup);
    fs::hard_link(&shared, h.root.join("other name")).unwrap();
    // Nobody lists these: a transaction that was taken back leaves such a copy.
    let stray = h
        .writer
        .dir()
        .join(format!("backup-{}-0.json", Uuid::new_v4()));
    fs::write(&stray, b"{}").unwrap();
    let notes = h.writer.dir().join("notes.txt");
    fs::write(&notes, b"mine").unwrap();

    let before = h.names();
    let gone = h
        .writer
        .discard(&h.lock, both(&receipts[..4]), usize::MAX)
        .unwrap();
    let after = h.names();
    let removed: BTreeSet<PathBuf> = before.difference(&after).cloned().collect();
    let expected: BTreeSet<PathBuf> = (0..4).map(|n| h.at(&entry(n).baseline)).collect();
    assert_eq!((gone, removed), (4, expected));
    assert_eq!(fs::read(&outside).unwrap(), b"mine");
    assert_eq!(fs::read_link(&redirected).unwrap(), outside);
    assert_eq!(fs::read(&edited).unwrap(), b"not what was stored");
    assert!(shared.exists() && stray.exists() && notes.exists());

    // The record stays whole: who owns what, and the newest write can be taken back.
    assert_eq!(h.writer.receipts().unwrap(), receipts);
    assert_eq!(h.writer.ownership().unwrap(), owned);
    h.rollback(&receipts[4].id).unwrap();
    assert_eq!(fs::read(h.root.join("note")).unwrap(), b"four");
}

#[test]
fn a_cleared_write_is_refused_and_said_so() {
    let h = Home::new();
    let receipts = h.versions("note", &["one", "two"]);
    assert!(receipts.iter().all(|r| h.writer.restorable(r)));
    h.writer
        .discard(&h.lock, [(&receipts[1], 0, Side::Before)], usize::MAX)
        .unwrap();
    assert!(!h.writer.restorable(&receipts[1]));
    // Before its time nothing clears it: it was lost some other way.
    let lost = h.writer.rollback_plan(&receipts[1].id).unwrap_err();
    assert_eq!(lost.details.unwrap()["reason"], "backup_lost");
    h.dated("receipt-", 30);
    let e = h.writer.rollback_plan(&receipts[1].id).unwrap_err();
    assert_eq!(e.code, "not_found");
    assert!(e.message.contains("no longer stored"), "{e}");
    assert_eq!(fs::read(h.root.join("note")).unwrap(), b"two");
}

#[test]
fn removal_is_limited_and_can_stop_anywhere() {
    let h = Home::new();
    let receipts = h.versions("note", &["one", "two", "three", "four"]);
    let copies = both(&receipts[..3]);
    let start = h.names().len();
    assert_eq!(
        h.writer.discard(&h.lock, copies.clone(), 2).unwrap(),
        2,
        "at most the limit"
    );
    // Killed after the next one is gone: what is left is still a working state.
    let e = interrupt(&h, "discard", "remove", 1)
        .discard(&h.lock, copies.clone(), usize::MAX)
        .unwrap_err();
    assert_eq!(e.code, "io_error");
    assert_eq!(h.names().len(), start - 3);
    let restart = Writer::new(&h.paths);
    assert_eq!(restart.recover(&h.lock).unwrap().action, Recovery::None);
    assert_eq!(restart.receipts().unwrap(), receipts);
    assert_eq!(
        restart
            .discard(&h.lock, copies.clone(), usize::MAX)
            .unwrap(),
        2
    );
    assert_eq!(restart.discard(&h.lock, copies, usize::MAX).unwrap(), 0);
    h.rollback(&receipts[3].id).unwrap();
}

#[test]
fn nothing_is_removed_while_a_write_is_unfinished_or_under_another_lock() {
    let h = Home::new();
    let receipts = h.versions("note", &["one", "two"]);
    let other = Home::new();
    let e = h
        .writer
        .discard(&other.lock, both(&receipts), usize::MAX)
        .unwrap_err();
    assert_eq!(e.code, "internal_error");

    let next = batch_of(vec![change(
        h.root.join("note"),
        file("two"),
        file("three"),
    )]);
    interrupt(&h, "node", "temp", 1)
        .apply(&h.lock, &next)
        .unwrap_err();
    let before = h.names();
    let e = h
        .writer
        .discard(&h.lock, both(&receipts), usize::MAX)
        .unwrap_err();
    assert_eq!(e.code, "journal_pending");
    assert_eq!(h.names(), before);
    h.writer.recover(&h.lock).unwrap();
    let left = h.names().len();
    h.writer
        .discard(&h.lock, both(&receipts), usize::MAX)
        .unwrap();
    assert_eq!(left - h.names().len(), 3);
}

/// A write that got no receipt leaves files nothing lists. After 30 days they go, and nothing
/// else does: not while the journal may still need them, and never what a receipt lists, what
/// has another name or what is no plain file.
#[test]
fn files_of_writes_without_a_receipt_go_after_thirty_days() {
    let h = Home::new();
    let receipts = h.versions("note", &["one", "two"]);
    let next = batch_of(vec![change(
        h.root.join("note"),
        file("two"),
        file("three"),
    )]);
    let start = h.names();
    let since = || -> BTreeSet<PathBuf> { h.names().difference(&start).cloned().collect() };
    // Killed before the journal: the backup is there, and nothing knows of it.
    interrupt(&h, "journal", "temp", 1)
        .apply(&h.lock, &next)
        .unwrap_err();
    assert_eq!(h.writer.recover(&h.lock).unwrap().action, Recovery::None);
    let early = since();
    assert!(!early.is_empty());
    // Killed after it, and taken back.
    interrupt(&h, "node", "temp", 1)
        .apply(&h.lock, &next)
        .unwrap_err();
    h.dated("", 40);
    let all = h.names();
    let e = h.writer.discard_leftovers(&h.lock, now(), 9).unwrap_err();
    assert_eq!((e.code.as_str(), h.names()), ("journal_pending", all));
    h.writer.recover(&h.lock).unwrap();
    let both = since();
    assert!(!both.is_subset(&early));

    // Names that only look like them, and one that leads elsewhere.
    let (id, dir) = (Uuid::new_v4(), h.writer.dir().to_path_buf());
    let outside = h.root.join("outside");
    fs::write(&outside, b"mine").unwrap();
    symlink(&outside, dir.join(format!("backup-{id}-0.json"))).unwrap();
    for name in ["backup-mine-0.json", ".continuo-mine.tmp", "notes.txt"] {
        fs::write(dir.join(name), b"mine").unwrap();
    }
    let mine: BTreeSet<PathBuf> = since().difference(&both).cloned().collect();
    assert_eq!(mine.len(), 4);
    let clear = |limit| h.writer.discard_leftovers(&h.lock, now(), limit).unwrap();

    h.dated("", 29);
    assert!(!h.writer.any_aged(now()).unwrap());
    assert_eq!(clear(usize::MAX), 0);
    h.dated("", 30);
    assert!(h.writer.any_aged(now()).unwrap());
    assert_eq!(clear(1), 1);
    assert_eq!(clear(usize::MAX), both.len() - 1);
    assert_eq!(since(), mine);
    assert_eq!(fs::read(&outside).unwrap(), b"mine");
    assert_eq!(h.writer.receipts().unwrap(), receipts);
    h.rollback(&receipts[1].id).unwrap();
    assert_eq!(fs::read(h.root.join("note")).unwrap(), b"one");
}
