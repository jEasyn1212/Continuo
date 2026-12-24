//! What the agents on this machine read besides what Continuo writes for them: their own files may
//! be links to those of another agent, one entry at a time or a whole folder, or one file under two
//! names (docs/m1-interfaces.md, "跳过").
//!
//! [`Reads`] follows every place an agent reads to where it really is, with nothing but `lstat`,
//! `readlink` and directory listings: no file is opened. A place is known by what it is on the
//! disk, so another spelling of its path, or a second name of the same file, is the same place.
use crate::v2::contract::{paths::identity, Effect, EffectKind, FileChange, NodeState, PathScope};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    ffi::{OsStr, OsString},
    fs::{self, Metadata},
    path::{Component, Path, PathBuf},
};

/// As many links in a row as macOS follows before it gives up.
const HOPS: usize = 32;
/// Entries looked at for one agent. Beyond it nobody can say what else it reads.
const ENTRIES: usize = 50_000;

type Id = (u64, u64);

/// How an agent comes to read a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Under its own name for it.
    Direct,
    /// Through a link.
    Link,
    /// One file with two names.
    SameFile,
    /// It reads more than was looked at.
    Unsure,
}

/// One place an agent reads: `through` is what the agent calls it, `place` where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub through: PathBuf,
    pub place: PathBuf,
    pub how: How,
}

/// What the person was told: this agent reads `place` through `through`. Not asked again while
/// it stays like that.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Told {
    pub agent: String,
    pub through: PathBuf,
    pub place: PathBuf,
}

/// Everything an agent reads, by where it really is.
#[derive(Debug, Default)]
pub struct Reads {
    at: HashMap<Id, Seen>,
    /// Directories on the way to such a place: replacing one changes what is read, writing next
    /// to the place does not.
    above: HashMap<Id, Seen>,
    /// Places a link leads to where nothing is yet: the last directory that is there and the
    /// names below it.
    missing: Vec<(Id, Vec<String>, Seen)>,
    unsure: Option<PathBuf>,
}

/// An agent that reads here without being written to.
#[derive(Debug)]
pub struct Onlooker {
    pub agent: String,
    pub home: PathBuf,
    /// Continuo writes it now, at other places. That it reads along asks nothing by itself then,
    /// it is only said where something asks anyway. About any other the person is asked, once
    /// ([`Told`]).
    pub written: bool,
    scopes: Vec<PathScope>,
    reads: Reads,
}

/// Names on a disk that does not tell case apart are one name.
fn name(part: &OsStr) -> String {
    part.to_string_lossy().to_lowercase()
}

/// Whether the system set the link up (`/var`, `/tmp`): it is not one the person made.
#[cfg(unix)]
fn of_the_system(meta: &Metadata) -> bool {
    std::os::unix::fs::MetadataExt::uid(meta) == 0
}

#[cfg(not(unix))]
fn of_the_system(_: &Metadata) -> bool {
    false
}

#[cfg(unix)]
fn names_of_file(meta: &Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(meta)
}

#[cfg(not(unix))]
fn names_of_file(_: &Metadata) -> u64 {
    1
}

/// Whether the link on record at a path, which now leads to the second one, is one Continuo
/// keeps: what it leads to does not change under its reader. One somebody pointed elsewhere is not.
pub type Ours<'a> = &'a dyn Fn(&Path, &Path) -> bool;

/// `enter`: whether a place may be looked at.
struct Walk<'a> {
    enter: &'a dyn Fn(&Path) -> bool,
    ours: Ours<'a>,
    out: Reads,
    left: usize,
    listed: HashSet<Id>,
}

impl Walk<'_> {
    /// Follow `path` from the root, recording every link on the way and where it ends. The
    /// directory it ends at, if it is one, and how it got there; `how` it got to `path`.
    fn follow(&mut self, path: &Path, through: &Path, mut how: How) -> Option<(PathBuf, How)> {
        let parts = |p: &Path| -> Vec<OsString> {
            let kept = |c: Component| match c {
                Component::Normal(part) => Some(part.to_owned()),
                Component::ParentDir => Some("..".into()),
                _ => None,
            };
            p.components().filter_map(kept).collect()
        };
        let mut rest: VecDeque<OsString> = parts(path).into();
        let mut at = PathBuf::from("/");
        let mut hops = 0;
        while let Some(part) = rest.pop_front() {
            if part == ".." {
                at.pop();
                continue;
            }
            let next = at.join(&part);
            if !(self.enter)(&next) {
                return None;
            }
            let meta = match fs::symlink_metadata(&next) {
                Ok(meta) => meta,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let id = identity(&fs::metadata(&at).ok()?);
                    let below = std::iter::once(&part).chain(&rest);
                    let below: Vec<String> = below.map(|p| name(p)).collect();
                    let place = rest.iter().fold(next, |p, part| p.join(part));
                    let seen = self.seen(through, place, how);
                    self.out.missing.push((id, below, seen));
                    return None;
                }
                // What Continuo may not look at, the agent of the same person may not either.
                Err(_) => return None,
            };
            if meta.file_type().is_symlink() {
                if !of_the_system(&meta) {
                    let seen = self.seen(through, next.clone(), how);
                    self.out.at.entry(identity(&meta)).or_insert(seen);
                    how = How::Link;
                }
                hops += 1;
                let to = fs::read_link(&next).ok()?;
                // Also under the agent's own name for it: the folder it is in may have moved.
                let ours = (self.ours)(&next, &to) || next == path && (self.ours)(through, &to);
                if hops > HOPS || ours {
                    return None;
                }
                if to.is_absolute() {
                    at = PathBuf::from("/");
                }
                for part in parts(&to).into_iter().rev() {
                    rest.push_front(part);
                }
            } else {
                at = next;
            }
        }
        let meta = fs::symlink_metadata(&at).ok()?;
        self.found(&meta, &at, through, how);
        for dir in at.ancestors().skip(1) {
            let Ok(meta) = fs::metadata(dir) else {
                continue;
            };
            let seen = self.seen(through, at.clone(), how);
            self.out.above.entry(identity(&meta)).or_insert(seen);
        }
        meta.is_dir().then_some((at, how))
    }

    fn seen(&self, through: &Path, place: PathBuf, how: How) -> Seen {
        Seen {
            through: through.to_path_buf(),
            place,
            how,
        }
    }

    fn found(&mut self, meta: &Metadata, place: &Path, through: &Path, how: How) {
        let seen = self.seen(through, place.to_path_buf(), how);
        self.out.at.entry(identity(meta)).or_insert(seen);
    }

    /// Everything below the directory at `at`, which the agent calls `through`. Only what leads
    /// away from it is recorded: the rest is known by the directory.
    fn below(&mut self, at: &Path, through: &Path, scope: &PathScope, how: How) {
        let Ok(meta) = fs::metadata(at) else {
            return;
        };
        if !self.listed.insert(identity(&meta)) {
            return;
        }
        let Ok(entries) = fs::read_dir(at) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let (place, called) = (entry.path(), through.join(entry.file_name()));
            if scope.relative(&called).is_some() && !scope.allows(&called) {
                continue;
            }
            let Some(left) = self.left.checked_sub(1) else {
                self.out.unsure.get_or_insert(through.to_path_buf());
                return;
            };
            self.left = left;
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.file_type().is_symlink() {
                if let Some((to, how)) = self.follow(&place, &called, how) {
                    self.below(&to, &called, scope, how);
                }
            } else if meta.is_dir() {
                if (self.enter)(&place) {
                    self.below(&place, &called, scope, how);
                }
            } else if names_of_file(&meta) > 1 {
                self.found(&meta, &place, &called, how);
            }
        }
    }
}

impl Reads {
    pub fn of(
        scopes: &[PathScope],
        more: &[PathBuf],
        enter: &dyn Fn(&Path) -> bool,
        ours: Ours<'_>,
    ) -> Self {
        let mut walk = Walk {
            enter,
            ours,
            out: Self::default(),
            left: ENTRIES,
            listed: HashSet::new(),
        };
        for path in more {
            walk.follow(path, path, How::Direct);
        }
        let below = |scope: &PathScope, rel: &str| {
            let parts = rel.split('/').filter(|part| !part.is_empty());
            parts.fold(scope.root.clone(), |p, part| p.join(part))
        };
        for scope in scopes {
            for file in &scope.files {
                let path = below(scope, file);
                walk.follow(&path, &path, How::Direct);
            }
        }
        for scope in scopes {
            for tree in &scope.trees {
                let path = below(scope, tree);
                if let Some((at, how)) = walk.follow(&path, &path, How::Direct) {
                    walk.below(&at, &path, scope, how);
                }
            }
        }
        walk.out
    }

    /// How a write at `path` changes what is read, if it does.
    pub fn meets(&self, path: &Path) -> Option<Seen> {
        let mut beyond = Vec::new();
        for (n, dir) in path.ancestors().enumerate() {
            let meta = match n {
                0 => fs::symlink_metadata(dir),
                _ => fs::metadata(dir),
            };
            if let Ok(meta) = meta {
                let id = identity(&meta);
                let above = || self.above.get(&id).filter(|_| n == 0);
                if let Some(seen) = self.at.get(&id).or_else(above) {
                    let mut seen = seen.clone();
                    let one_of_two = meta.is_file() && names_of_file(&meta) > 1;
                    if n == 0 && one_of_two && seen.how == How::Direct && seen.through != path {
                        seen.how = How::SameFile;
                    }
                    return Some(seen);
                }
                let below: Vec<&String> = beyond.iter().rev().collect();
                let waits = |(at, names, _): &&(Id, Vec<String>, Seen)| {
                    *at == id && names.iter().zip(&below).all(|(a, b)| a == *b)
                };
                if n > 0 {
                    if let Some((_, _, seen)) = self.missing.iter().find(waits) {
                        return Some(seen.clone());
                    }
                }
            }
            beyond.push(name(dir.file_name()?));
        }
        None
    }
}

impl Onlooker {
    pub fn new(agent: &str, home: &Path, scopes: Vec<PathScope>, reads: Reads) -> Self {
        Self {
            agent: agent.to_owned(),
            home: home.to_path_buf(),
            written: false,
            scopes,
            reads,
        }
    }

    /// How a write at `path` for `writers` changes what this agent reads. Two places of one
    /// agent share what both declare, and that is no news.
    pub fn meets(&self, path: &Path, writers: &BTreeSet<&str>) -> Option<Seen> {
        let own = writers.contains(self.agent.as_str());
        if own && self.scopes.iter().any(|s| s.allows(path)) {
            return None;
        }
        let unsure = || {
            Some(Seen {
                through: self.reads.unsure.clone()?,
                place: self.reads.unsure.clone()?,
                how: How::Unsure,
            })
        };
        self.reads.meets(path).or_else(unsure)
    }

    /// Whether what the person was told of this agent is still so. One that is written now is asked
    /// about again once it is not any more.
    pub fn still(&self, told: &Told) -> bool {
        let same = |seen: &Seen| (&seen.through, &seen.place) == (&told.through, &told.place);
        let mut waiting = self.reads.missing.iter().map(|(_, _, seen)| seen);
        !self.written
            && self.agent == told.agent
            && (self.reads.at.values().any(same)
                || self.reads.above.values().any(same)
                || waiting.any(same)
                || self.reads.unsure.as_ref() == Some(&told.place))
    }

    pub fn told(&self, seen: Seen) -> Told {
        Told {
            agent: self.agent.clone(),
            through: seen.through,
            place: seen.place,
        }
    }
}

/// Who reads which of `files` of the library's folder at `root` straight from there, through a
/// link of its own: nothing that waits for the person stands between them and what the folder
/// holds. A directory stands for everything in it. One of whom that cannot be told is in the list
/// too ([`How::Unsure`]).
pub fn straight<'a, 'f>(
    onlookers: &'a [Onlooker],
    root: &Path,
    files: impl IntoIterator<Item = &'f str>,
) -> Vec<(&'f str, &'a Onlooker, Seen)> {
    let mut out = Vec::new();
    for file in files {
        let path = root.join(file);
        let all = onlookers.iter();
        out.extend(all.filter_map(|o| Some((file, o, o.meets(&path, &BTreeSet::new())?))));
    }
    out
}

/// What an agent that reads the library's folder straight has of a change there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ahead {
    /// The new content, already.
    Reads,
    /// Nothing any more: it is deleted there.
    Lost,
    /// The new content as soon as the folder moves on, which it cannot for now.
    Soon,
    /// Something else once this is confirmed: the folder waits for that.
    Then,
    /// What it had: confirming this does not move the folder.
    Stays,
    /// An edit nobody made yet.
    Edited,
}

/// Like [`effect`] for a place in the library's folder.
pub fn effect_straight(name: &str, seen: &Seen, ahead: Ahead) -> Effect {
    let (through, place) = (seen.through.display(), seen.place.display());
    let now = match ahead {
        Ahead::Reads => "它已经读到新内容，不等这里确认",
        Ahead::Lost => "那里已经删掉，它现在就读不到了，不等这里确认",
        Ahead::Soon => "那个文件夹一更新，它就读到新内容，不等这里确认",
        Ahead::Then => "那里的代码确认以后才会变，它读到的到时也一起变",
        Ahead::Stays => "那个文件夹这次不变，它读到的还是现在这一份",
        Ahead::Edited => "改了以后，文字它马上读到，代码确认以后它才读到",
    };
    let how = match seen.how {
        How::Unsure => {
            format!("说不准 {name} 是不是直接读着知识库文件夹：{through} 里的内容太多，没有看完")
        }
        _ => format!("{name} 直接读着知识库文件夹：它读的 {through} 经链接指到 {place}"),
    };
    Effect {
        kind: EffectKind::VisibilityExpansion,
        path: seen.place.to_str().map(str::to_owned),
        entry: None,
        detail: format!("{how}。{now}"),
    }
}

/// Whether writing `change` can alter what is read there: permissions of a directory do not.
pub fn alters(change: &FileChange) -> bool {
    let modes = matches!(
        (&change.before, &change.after),
        (
            Some(NodeState::DirMode { .. }),
            Some(NodeState::DirMode { .. })
        )
    );
    !change.is_noop() && !modes
}

/// `name` is what the person calls the agent.
pub fn effect(path: &Path, name: &str, seen: &Seen, entry: Option<String>) -> Effect {
    let through = seen.through.display();
    let how = match seen.how {
        How::Direct => format!("它读的 {through} 就在这里"),
        How::Link => format!("它读的 {through} 经链接指到这里"),
        How::SameFile => format!("它读的 {through} 和这里是同一个文件（硬链接）"),
        How::Unsure => format!("{through} 里的内容太多，没有看完，说不准它读不读这里"),
    };
    Effect {
        kind: EffectKind::VisibilityExpansion,
        path: path.to_str().map(str::to_owned),
        entry,
        detail: format!("会有更多落点读到这一处：{name}。{how}"),
    }
}

#[cfg(test)]
mod tests;
