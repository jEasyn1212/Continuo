//! A change set that relies on a link (docs/m1-interfaces.md §12.34): the writer looks at the
//! link and at the directory behind it before its first write, and when it recovers.
use super::*;
use continuo_core::v2::contract::DirLink;

/// `one/skills` is the directory, `two/skills` the link to it.
struct Shared {
    h: Home,
    dir: PathBuf,
    link: PathBuf,
    changes: Changeset,
}

impl Shared {
    fn new() -> Self {
        let h = Home::new();
        let (dir, link) = (h.root.join("one/skills"), h.root.join("two/skills"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir(h.root.join("two")).unwrap();
        fs::create_dir_all(h.root.join("other/skills")).unwrap();
        symlink(&dir, &link).unwrap();
        for name in ["first", "second"] {
            fs::write(dir.join(name), b"old").unwrap();
        }
        let write = |name: &str| change(dir.join(name), file("old"), file("new"));
        let mut changes = batch_of(vec![write("first"), write("second")]);
        changes.links = vec![DirLink::of(&link, &dir).unwrap()];
        Self {
            h,
            dir,
            link,
            changes,
        }
    }

    fn point(&self, to: &Path) {
        fs::remove_file(&self.link).unwrap();
        symlink(to, &self.link).unwrap();
    }

    /// Another directory where the one behind the link was, with the same files in it.
    fn replace_dir(&self) {
        let old = self.h.root.join("one/old");
        fs::rename(&self.dir, &old).unwrap();
        fs::create_dir(&self.dir).unwrap();
        for name in ["first", "second"] {
            fs::rename(old.join(name), self.dir.join(name)).unwrap();
        }
    }

    fn refused(&self) {
        let before = snapshot(&self.dir);
        let e = self
            .h
            .writer
            .apply(&self.h.lock, &self.changes)
            .unwrap_err();
        assert_eq!(e.code, "plan_changed");
        assert_eq!(snapshot(&self.dir), before);
        assert!(!self.h.journal().exists());
        assert!(self.h.writer.receipts().unwrap().is_empty());
    }
}

#[test]
fn a_link_that_leads_where_it_did_is_written_behind_and_left_alone() {
    let s = Shared::new();
    let text = fs::read_link(&s.link).unwrap();
    let receipt = s.h.apply(&s.changes);
    assert_eq!(fs::read(s.link.join("first")).unwrap(), b"new");
    s.h.rollback(&receipt.id).unwrap();
    assert_eq!(fs::read(s.link.join("first")).unwrap(), b"old");
    assert_eq!(fs::read_link(&s.link).unwrap(), text);
}

#[test]
fn nothing_is_written_once_the_link_or_its_directory_is_another_one() {
    let s = Shared::new();
    s.point(&s.h.root.join("other/skills"));
    s.refused();
    // The same place by another spelling is not what was confirmed either.
    s.point(Path::new("../one/skills"));
    s.refused();
    fs::remove_file(&s.link).unwrap();
    s.refused();
    fs::create_dir(&s.link).unwrap();
    s.refused();
    fs::remove_dir(&s.link).unwrap();
    symlink(&s.dir, &s.link).unwrap();
    s.replace_dir();
    s.refused();
}

#[test]
fn recovery_waits_while_the_link_leads_elsewhere() {
    let s = Shared::new();
    interrupt(&s.h, "node", "rename", 1)
        .apply(&s.h.lock, &s.changes)
        .unwrap_err();
    let halfway = snapshot(&s.dir);
    s.point(&s.h.root.join("other/skills"));
    let recover = || s.h.writer.recover(&s.h.lock).unwrap().action;
    assert_eq!(
        recover(),
        Recovery::Blocked {
            paths: vec![s.link.clone()]
        }
    );
    assert_eq!(snapshot(&s.dir), halfway);
    assert!(s.h.journal().exists());
    // Put back, it finishes what it started.
    s.point(&s.dir);
    assert_eq!(recover(), Recovery::RolledBack);
    for name in ["first", "second"] {
        assert_eq!(fs::read(s.dir.join(name)).unwrap(), b"old");
    }
}

#[test]
fn recovery_does_not_touch_a_directory_that_took_the_place_of_the_one_written_in() {
    let s = Shared::new();
    interrupt(&s.h, "node", "rename", 1)
        .apply(&s.h.lock, &s.changes)
        .unwrap_err();
    s.replace_dir();
    let there = snapshot(&s.dir);
    let report = s.h.writer.recover(&s.h.lock).unwrap();
    assert!(matches!(report.action, Recovery::Blocked { .. }));
    assert_eq!(snapshot(&s.dir), there);
    assert!(s.h.journal().exists());
}
