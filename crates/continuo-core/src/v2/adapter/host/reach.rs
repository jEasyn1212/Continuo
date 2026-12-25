//! What keeps a landing from being read or written now, and what the person can do about it.
//!
//! A directory of an agent may be a link, a plain file, closed, read-only or not there at any
//! moment. The landing it belongs to then waits as a whole, and so does every other that has the same
//! directory; nobody else does. Nothing is remembered: the next round looks again.
use super::AdapterHost;
use crate::{
    v2::{
        adapter::planner::retire::{self, Unseen},
        contract::{
            error::Code, paths::link_on_the_way, view, Changeset, FileChange, Fragment, Instance,
            NodeState, Ownership, PathScope, PlanOp,
        },
        writer::refused_node,
    },
    Error, Result,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
    path::{Path, PathBuf},
};

const LINK: &str = "它是一个链接，不顺着它读写；换回原来的目录就能继续";
const NOT_A_DIRECTORY: &str = "这里应该是一个目录，现在是一个文件；换回原来的目录就能继续";
const AWAY: &str =
    "这个目录现在不在，里面的内容看不到（可能是外接盘没插上，或者被挪走了），记录都留着；把它放回来就自动继续，真的不用这个 agent 了，就把这个落点移出布局，再接受移除";
const FILE_AWAY: &str =
    "这个文件现在不在，里面的内容看不到（可能被挪走或者删掉了），记录都留着；把它放回来就能继续，真的不用这个 agent 了，就把这个落点移出布局，再接受移除";
const CLOSED: &str = "没有权限读这个目录；改回权限就能继续";
const READ_ONLY: &str = "这个目录现在不能写；改成可以写就能继续";
const LOCKED: &str = "它被锁定了，改不了；解除锁定就能继续";
pub(in crate::v2) const TWICE: &str =
    "这个文件在别处还有一个硬链接，只改这里，那边会停在旧内容，所以 Continuo 不改；把它另存一份，再放回原处，就能继续";
const STRANGE: &str =
    "这里不是普通的文件或目录，或者要经过一个链接才能到，Continuo 不写；换回原来的样子就能继续";

/// Per node a change set writes, the landings that read it.
pub(in crate::v2) type Readers = BTreeMap<PathBuf, BTreeSet<String>>;

/// Who reads what `changes` writes, before or after it.
pub(in crate::v2) fn readers(changes: &Changeset, owned: &Ownership) -> Readers {
    let of = |c: &FileChange| (c.path.clone(), read_by(c, owned));
    changes.effective().map(of).collect()
}

/// The landings that read `change`'s node, before or after it.
pub(in crate::v2) fn read_by(change: &FileChange, owned: &Ownership) -> BTreeSet<String> {
    let recorded = owned.get(&change.path).into_iter().flatten();
    let fragments = change.fragments.iter().chain(recorded);
    fragments.flat_map(|f| f.readers.iter().cloned()).collect()
}

/// The place that is in the way, and why, in the words of the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::v2) struct Obstacle {
    pub at: PathBuf,
    pub why: String,
}

impl Obstacle {
    fn new(at: &Path, why: &str) -> Self {
        Self {
            at: at.to_path_buf(),
            why: why.to_owned(),
        }
    }

    /// The writer could not read or write `at`, and nothing had warned of it.
    pub fn failed(at: &Path, e: &Error) -> Self {
        match Code::OutOfScope.is(e) {
            true if twice(at) => Self::new(at, TWICE),
            true => Self::new(at, STRANGE),
            false => {
                let why = format!("写到这里时失败了（{}）；处理好就能继续", e.message);
                Self::new(at, &why)
            }
        }
    }

    pub(super) fn is_link(&self) -> bool {
        self.why == LINK
    }

    /// Whether what is at `path` cannot be reached, or holds what cannot.
    pub fn hides(&self, path: &Path) -> bool {
        path.starts_with(&self.at) || self.at.starts_with(path)
    }
}

/// Whether this process may not do `how` with `path`. Only what the system says is a no.
#[cfg(unix)]
fn refuses(path: &Path, how: libc::c_int) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a live string that ends in NUL.
    let rc = unsafe { libc::access(path.as_ptr(), how) };
    let why = std::io::Error::last_os_error().raw_os_error();
    rc != 0 && matches!(why, Some(libc::EACCES | libc::EPERM | libc::EROFS))
}

#[cfg(unix)]
fn closed(dir: &Path) -> bool {
    refuses(dir, libc::R_OK | libc::X_OK)
}

#[cfg(unix)]
fn read_only(dir: &Path) -> bool {
    refuses(dir, libc::W_OK | libc::X_OK)
}

#[cfg(not(unix))]
fn closed(_: &Path) -> bool {
    false
}

#[cfg(not(unix))]
fn read_only(_: &Path) -> bool {
    false
}

/// Whether the Finder's "locked", or the same flag set by an administrator, is on `path`.
#[cfg(target_os = "macos")]
fn locked(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    const FLAGS: u32 = libc::UF_IMMUTABLE | libc::UF_APPEND | libc::SF_IMMUTABLE | libc::SF_APPEND;
    path.symlink_metadata()
        .is_ok_and(|meta| meta.st_flags() & FLAGS != 0)
}

#[cfg(not(target_os = "macos"))]
fn locked(_: &Path) -> bool {
    false
}

/// Whether what is at `path`, no directory, has another name somewhere.
#[cfg(unix)]
pub(in crate::v2) fn twice(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    path.symlink_metadata()
        .is_ok_and(|meta| !meta.is_dir() && meta.nlink() > 1)
}

#[cfg(not(unix))]
pub(in crate::v2) fn twice(_: &Path) -> bool {
    false
}

fn is_dir(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
}

/// The first thing on the way to the directory `dir`, or `dir` itself, that is no directory
/// this process can look into. What is not there yet is in nobody's way.
fn on_the_way(home: &Path, dir: &Path) -> Option<Obstacle> {
    if let Some(link) = link_on_the_way(home, dir) {
        return Some(Obstacle::new(&link, LINK));
    }
    let mut nodes: Vec<&Path> = dir.ancestors().take_while(|at| *at != home).collect();
    nodes.reverse();
    nodes.into_iter().find_map(|at| {
        // Links of the system are followed.
        let meta = at.metadata().ok()?;
        let why = match meta.is_dir() {
            false => NOT_A_DIRECTORY,
            true if closed(at) => CLOSED,
            true => return None,
        };
        Some(Obstacle::new(at, why))
    })
}

/// The directory whose absence hides what was on record at `path`.
pub(in crate::v2) fn away(owned: &Ownership, path: &Path) -> Option<Obstacle> {
    match retire::away(owned, path)? {
        Unseen::Folder(first) => Some(Obstacle::new(&first, AWAY)),
        _ => None,
    }
}

/// What keeps the node at `path`, or one that is to come there, from being written now.
pub(in crate::v2) fn stuck(path: &Path) -> Option<Obstacle> {
    if twice(path) {
        return Some(Obstacle::new(path, TWICE));
    }
    if locked(path) {
        return Some(Obstacle::new(path, LOCKED));
    }
    // What is missing on the way is made in the first directory there is.
    let dir = path.ancestors().skip(1).find(|at| is_dir(at))?;
    match (locked(dir), read_only(dir)) {
        (true, _) => Some(Obstacle::new(dir, LOCKED)),
        (_, true) => Some(Obstacle::new(dir, READ_ONLY)),
        _ => None,
    }
}

fn below(scope: &PathScope, rel: &str) -> PathBuf {
    let parts = rel.split('/').filter(|part| !part.is_empty());
    parts.fold(scope.root.clone(), |at, part| at.join(part))
}

impl AdapterHost {
    /// What keeps a configuration root from being looked at.
    pub(in crate::v2) fn root_obstacle(&self, root: &Path) -> Option<Obstacle> {
        on_the_way(&self.user_home, root)
    }

    /// That a configuration root something was written at is not there.
    pub(in crate::v2) fn root_away(&self, root: &Path) -> Option<Obstacle> {
        away(&Ownership::new(), &root.join("it"))
    }

    /// What is not there where something was written to the file `path`: the file, or a directory
    /// it is in. For who has to know what an agent runs once it is back; everywhere else a file
    /// that is gone from a directory that is there was taken away by hand.
    pub(in crate::v2) fn not_there(&self, owned: &Ownership, path: &Path) -> Option<Obstacle> {
        let e = path.symlink_metadata().err()?;
        let gone = || away(owned, path).unwrap_or_else(|| Obstacle::new(path, FILE_AWAY));
        (e.kind() == ErrorKind::NotFound).then(gone)
    }

    /// What keeps the directories of `scopes` from being looked at, by where it is.
    pub(in crate::v2) fn in_the_way(&self, scopes: &[PathScope]) -> BTreeMap<PathBuf, Obstacle> {
        let mut found = BTreeMap::new();
        for s in scopes {
            let files = s.files.iter().filter_map(|f| {
                let file = below(s, f);
                file.parent().map(Path::to_path_buf)
            });
            for dir in s.trees.iter().map(|t| below(s, t)).chain(files) {
                if let Some(o) = on_the_way(&self.user_home, &dir) {
                    found.insert(o.at.clone(), o);
                }
            }
        }
        found
    }

    /// What keeps landing `id` from being read at `instance` now: in the way of the directories
    /// it writes in, or a closed one below them where it has something on record or `ops` go: one
    /// that is itself where they go, without a record, is the agent's own. Also
    /// a directory that is not there with what was on record in it; one Continuo made itself, for
    /// a skill, is not meant. Something else in the place of a directory below is an edit, and
    /// judged as one.
    pub(in crate::v2) fn obstacles(
        &self,
        id: &str,
        instance: &Instance,
        owned: &Ownership,
        ops: &[PlanOp],
    ) -> Result<Vec<Obstacle>> {
        let scope = self.scope(instance)?;
        let mut found = self.in_the_way(&scope.write);
        let reads = |f: &Fragment| f.sha256.is_some() && f.readers.iter().any(|r| r == id);
        let its = owned.iter().filter(|(_, all)| all.iter().any(reads));
        let its = its.map(|(path, _)| path.as_path());
        let its = its.filter(|path| view::allowed(&scope.write, path));
        for path in its.clone() {
            let gone = |e: std::io::Error| e.kind() == ErrorKind::NotFound;
            if path.symlink_metadata().is_err_and(gone) && !found.values().any(|o| o.hides(path)) {
                let o = away(owned, path);
                found.extend(o.map(|o| (o.at.clone(), o)));
            }
        }
        let mut seen = BTreeSet::new();
        for path in its.chain(ops.iter().filter_map(|p| p.op.path().parent())) {
            if !view::allowed(&scope.write, path) {
                continue;
            }
            for dir in path.ancestors().take_while(|at| *at != self.user_home) {
                if seen.insert(dir) && is_dir(dir) && closed(dir) {
                    found.insert(dir.to_path_buf(), Obstacle::new(dir, CLOSED));
                }
            }
        }
        Ok(found.into_values().collect())
    }

    /// The nodes of `changes` that cannot be written now, as far as that can be told before. One
    /// with another name somewhere is refused although nothing is to be written there: the
    /// writer looks at every node of a change set, and reads no such file.
    pub(in crate::v2) fn unwritable<'a>(
        &self,
        changes: &'a Changeset,
    ) -> Vec<(&'a FileChange, Obstacle)> {
        let look = |c: &'a FileChange| {
            let mode = |n: &Option<NodeState>| matches!(n, Some(NodeState::DirMode { .. }));
            let o = match (c.is_noop(), mode(&c.before) && mode(&c.after)) {
                (true, _) => twice(&c.path).then(|| Obstacle::new(&c.path, TWICE)),
                // Only its permissions change, and those are its own.
                (_, true) => locked(&c.path).then(|| Obstacle::new(&c.path, LOCKED)),
                _ => stuck(&c.path),
            };
            Some((c, o?))
        };
        changes.changes.iter().filter_map(look).collect()
    }

    /// `~/…：why`.
    pub(in crate::v2) fn words(&self, o: &Obstacle) -> String {
        format!("{}：{}", self.shown(&o.at), o.why)
    }

    /// `e` with the place the system refused and one of its `readers`, when it was just one place.
    pub(in crate::v2) fn placed(&self, e: Error, readers: &Readers) -> Error {
        let Some(at) = refused_node(&e) else {
            return e;
        };
        let target = readers.get(&at).and_then(|all| all.first());
        let why = Obstacle::failed(&at, &e).why;
        let details = json!({ "target": target, "path": self.shown(&at), "reason": why });
        e.details(details)
    }

    /// Refuses to write landing `target` of `agent`, when that is known, because of `o`.
    pub(in crate::v2) fn barred(&self, target: &str, agent: &str, o: &Obstacle) -> Error {
        let place = self.words(o);
        let said = match agent {
            "" => format!("现在写不了，什么都没写。{place}"),
            _ => {
                let name = self.name(agent);
                format!("落点 {target}（{name}）现在停着，那里什么都没写。{place}")
            }
        };
        Code::Blocked
            .err(said)
            .details(json!({ "target": target, "path": self.shown(&o.at), "reason": o.why }))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::{adapter::host::HostView, contract::ReadOnlyView};
    use std::{fs, os::unix::fs::symlink, os::unix::fs::PermissionsExt};

    struct Home {
        dir: tempfile::TempDir,
        host: AdapterHost,
    }

    impl Home {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().canonicalize().unwrap();
            for sub in [".paper/skills/fold", ".shop/skills"] {
                fs::create_dir_all(home.join(sub)).unwrap();
            }
            for file in [".paper/RULES.md", ".shop/RULES.md"] {
                fs::write(home.join(file), "Fold.\n").unwrap();
            }
            Self {
                dir,
                host: AdapterHost::new(home),
            }
        }

        fn at(&self, path: &str) -> PathBuf {
            self.host.user_home.join(path)
        }

        fn mode(&self, path: &str, mode: u32) {
            fs::set_permissions(self.at(path), fs::Permissions::from_mode(mode)).unwrap();
        }

        fn scope(&self, root: &str) -> PathScope {
            PathScope {
                root: self.at(root),
                files: vec!["RULES.md".into()],
                trees: vec!["skills".into()],
                exclude: Vec::new(),
            }
        }

        /// What is in the way of `.paper`, as `(path, why)`.
        fn way(&self) -> Vec<(String, String)> {
            let found = self.host.in_the_way(&[self.scope(".paper")]);
            let words = |o: &Obstacle| (self.host.shown(&o.at), o.why.clone());
            found.values().map(words).collect()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // The directory goes only when it can be read.
            let _ = fs::set_permissions(self.at(".paper"), fs::Permissions::from_mode(0o700));
            let _ = self.dir.path();
        }
    }

    fn file(path: PathBuf, before: Option<&str>, after: Option<&str>) -> FileChange {
        let node = |text: &str| NodeState::File {
            content: text.as_bytes().to_vec(),
            mode: 0o600,
        };
        FileChange {
            path,
            before: before.map(node),
            after: after.map(node),
            fragments: Vec::new(),
        }
    }

    #[test]
    fn the_first_thing_in_the_way_is_named() {
        let home = Home::new();
        assert_eq!(home.way(), []);
        let one = |at: &str, why: &str| vec![(at.to_owned(), why.to_owned())];

        home.mode(".paper/skills", 0);
        assert_eq!(home.way(), one("~/.paper/skills", CLOSED));
        home.mode(".paper", 0);
        assert_eq!(home.way(), one("~/.paper", CLOSED));
        home.mode(".paper", 0o700);
        home.mode(".paper/skills", 0o700);

        fs::rename(home.at(".paper/skills"), home.at("away")).unwrap();
        assert_eq!(home.way(), [], "what is not there is in nobody's way");
        symlink(home.at("away"), home.at(".paper/skills")).unwrap();
        assert_eq!(home.way(), one("~/.paper/skills", LINK));
        fs::remove_file(home.at(".paper/skills")).unwrap();
        fs::write(home.at(".paper/skills"), "").unwrap();
        assert_eq!(home.way(), one("~/.paper/skills", NOT_A_DIRECTORY));
        assert_eq!(home.host.root_obstacle(&home.at(".paper")), None);
    }

    #[test]
    fn what_cannot_be_written_is_known_before() {
        let home = Home::new();
        let rules = home.at(".paper/RULES.md");
        let why = |change: FileChange| {
            let all = Changeset {
                changes: vec![change],
                ..Changeset::default()
            };
            let found = home.host.unwritable(&all).pop();
            found.map(|(_, o)| (home.host.shown(&o.at), o.why))
        };
        let no = |at: &str, why: &str| Some((at.to_owned(), why.to_owned()));
        let edit = || file(rules.clone(), Some("Fold.\n"), Some("Cut.\n"));
        let same = || file(rules.clone(), Some("Fold.\n"), Some("Fold.\n"));
        let new = || file(home.at(".paper/skills/fold/new/SKILL.md"), None, Some("x"));
        assert_eq!([why(edit()), why(same()), why(new())], [None, None, None]);

        home.mode(".paper", 0o500);
        assert_eq!(why(edit()), no("~/.paper", READ_ONLY));
        assert_eq!(why(same()), None);
        home.mode(".paper", 0o700);
        home.mode(".paper/skills/fold", 0o500);
        assert_eq!(why(new()), no("~/.paper/skills/fold", READ_ONLY));
        home.mode(".paper/skills/fold", 0o700);

        // The writer refuses such a file whatever happens to it.
        fs::hard_link(&rules, home.at("another")).unwrap();
        assert_eq!(why(edit()), no("~/.paper/RULES.md", TWICE));
        assert_eq!(why(same()), no("~/.paper/RULES.md", TWICE));
    }

    #[test]
    fn one_root_that_cannot_be_opened_does_not_close_the_others() {
        let home = Home::new();
        fs::rename(home.at(".paper"), home.at("away")).unwrap();
        fs::write(home.at(".paper"), "").unwrap();
        let scopes = [home.scope(".paper"), home.scope(".shop")];
        assert!(HostView::open(&scopes, &[]).is_err());
        let view = HostView::open_each(&scopes, &[]).unwrap();
        let read = |path: &str| view.read(&home.at(path));
        assert_eq!(read(".shop/RULES.md").unwrap().unwrap(), b"Fold.\n");
        assert!(read(".paper/RULES.md").is_err());
    }
}
