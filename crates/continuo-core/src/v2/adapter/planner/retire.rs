//! What a target no longer renders leaves this machine in the same write (core-model 5.3,
//! `docs/sync.md` 删除).
//!
//! Adapters only say what they want; that something is missing from a plan is never a request
//! to delete it. The host decides, from three facts:
//! * the writer recorded the region for that target (anything else is not Continuo's);
//! * every landing that may read it was rendered, and none of them renders it any more. A
//!   landing that cannot be rendered now keeps what it was recorded as reading;
//! * the bytes still are what was recorded. A region edited by hand stays for the person, and
//!   the folder of a skill goes as a whole or not at all: one file in it that is not as
//!   Continuo wrote it keeps all of it.
//!
//! The callers add when a region may go at all: with an entry that moves (a round, a
//! decision), or with a plan the person confirms (`local.apply`).
use super::{super::host::MaterializeView, PhysicalPaths};
use crate::{
    v2::{
        adapter::transforms::{self, marked, swap},
        contract::{
            api::{KeptPackage, KeptReason},
            paths::link_on_the_way,
            view, Changeset, Code, EntryKind, FieldRule, FileChange, FileOp, Fragment, NodeState,
            Ownership, PathScope, Plan, Receipt, ResolvedSkill, SkillInstall,
        },
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Result as Io},
    path::{Path, PathBuf},
};

/// A managed region: a native path and, inside a shared file, its locator.
pub type Region = (PathBuf, Option<String>);

fn physical(path: &Path) -> PathBuf {
    PhysicalPaths::from_fs()
        .resolve(path)
        .unwrap_or_else(|_| path.to_path_buf())
}

/// Every region one landing's plan writes, by physical path.
#[derive(Debug, Default)]
pub struct Rendered {
    regions: BTreeMap<PathBuf, BTreeSet<Option<String>>>,
    links: BTreeSet<PathBuf>,
}

impl Rendered {
    /// `skills` are the target's own, before anything left files out of them: a copied package
    /// renders all of its files.
    pub fn new(plan: &Plan, skills: &[ResolvedSkill]) -> Result<Self> {
        let paths = PhysicalPaths::from_fs();
        let mut out = Self::default();
        for planned in &plan.ops {
            // Asking for a region to be gone is not using it.
            if matches!(
                planned.op,
                FileOp::Remove { .. }
                    | FileOp::MarkedBlock { body: None, .. }
                    | FileOp::StructKey { value: None, .. }
            ) {
                continue;
            }
            let path = paths.resolve(planned.op.path())?;
            match &planned.op {
                FileOp::Symlink { .. } => {
                    out.links.insert(path.clone());
                }
                FileOp::Dir { .. } => {
                    let files = super::find_copy_skill(&planned.sources, skills)
                        .filter(|s| s.install == SkillInstall::Copy)
                        .map(|s| s.files.as_slice())
                        .unwrap_or_default();
                    for file in files {
                        let file = Path::new(&file.path);
                        for part in file.ancestors().filter(|p| !p.as_os_str().is_empty()) {
                            out.regions.entry(path.join(part)).or_default().insert(None);
                        }
                    }
                }
                _ => {}
            }
            out.regions
                .entry(path)
                .or_default()
                .insert(planned.op.locator());
        }
        Ok(out)
    }

    /// Whether the plan writes this region, or another form of the node it is in: a whole file
    /// where a region was, a region where a whole file was, a link above it.
    fn has(&self, path: &Path, locator: &Option<String>) -> bool {
        self.regions
            .get(path)
            .is_some_and(|at| at.contains(locator) || at.contains(&None) || locator.is_none())
            || path.ancestors().skip(1).any(|p| self.links.contains(p))
    }
}

/// Who still uses a region, across the landings of this machine.
#[derive(Debug, Default)]
pub struct Users {
    rendered: BTreeMap<String, Rendered>,
    /// Landings that cannot be rendered now (adapter missing or version unknown).
    unknown: BTreeSet<String>,
    /// Every target the writer ever recorded as reading a region.
    readers: BTreeMap<Region, BTreeSet<String>>,
}

impl Users {
    pub fn new(receipts: &[Receipt]) -> Self {
        let mut readers: BTreeMap<Region, BTreeSet<String>> = BTreeMap::new();
        for entry in receipts.iter().flat_map(|r| &r.entries) {
            for f in &entry.fragments {
                readers
                    .entry((entry.path.clone(), f.locator.clone()))
                    .or_default()
                    .extend(f.readers.iter().cloned());
            }
        }
        Self {
            readers,
            ..Self::default()
        }
    }

    /// `plan` is `None` when the landing could not be rendered at all.
    pub fn add(&mut self, target: &str, plan: Option<&Plan>, skills: &[ResolvedSkill]) {
        let rendered = plan
            .filter(|p| !p.blocked())
            .and_then(|p| Rendered::new(p, skills).ok());
        match rendered {
            Some(rendered) => {
                self.rendered.insert(target.to_owned(), rendered);
            }
            None => {
                self.unknown.insert(target.to_owned());
            }
        }
    }

    /// `target` was rendered, and its plan does not write this region.
    pub fn dropped(&self, target: &str, path: &Path, locator: &Option<String>) -> bool {
        let path = physical(path);
        self.rendered
            .get(target)
            .is_some_and(|r| !r.has(&path, locator))
    }

    /// `target` was rendered, and its plan writes this region.
    pub fn renders(&self, target: &str, path: &Path, locator: &Option<String>) -> bool {
        let path = physical(path);
        self.rendered
            .get(target)
            .is_some_and(|r| r.has(&path, locator))
    }

    /// `target` is a landing of this machine.
    fn lands(&self, target: &str) -> bool {
        self.rendered.contains_key(target) || self.unknown.contains(target)
    }

    /// Landings that render this region now, or that may.
    pub fn of(&self, path: &Path, locator: &Option<String>) -> BTreeSet<String> {
        let real = physical(path);
        let recorded = self.readers.get(&(path.to_path_buf(), locator.clone()));
        let rendered = self
            .rendered
            .iter()
            .filter(|(_, r)| r.has(&real, locator))
            .map(|(id, _)| id);
        let unknown = self
            .unknown
            .iter()
            .filter(|id| recorded.is_some_and(|r| r.contains(*id)));
        rendered.chain(unknown).cloned().collect()
    }
}

/// What [`retire`] did, for the preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Retired {
    /// Regions that go away with this change set.
    pub removed: Vec<Region>,
    /// No longer rendered, but not what Continuo wrote: left as they are, still recorded.
    pub edited: Vec<Region>,
    /// Skills that stay as a whole, because something in their folder is not as Continuo
    /// wrote it.
    pub kept: Vec<KeptPackage>,
    /// Folders a skill in use no longer has, left behind because they hold files Continuo did
    /// not write.
    pub folders: Vec<PathBuf>,
    /// Keys the file does not let go without rewriting what is around them: the file stays as
    /// it is, and the person takes them out.
    pub by_hand: Vec<Region>,
    /// What cannot be seen now: nothing is known about it, so it stays with its record.
    pub unseen: Vec<(Region, Unseen)>,
}

/// Why a region cannot be seen now.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unseen {
    /// This is a symbolic link now, the region's own node or a folder on the way to it. What is
    /// behind it is the person's and is not looked at.
    Link(PathBuf),
    /// This folder is not here, and with it whatever it held: a disk may be away, or an agent
    /// is being installed again.
    Folder(PathBuf),
    /// This file is empty, or the part of it the region was in: a program may be writing it.
    Empty(PathBuf),
    /// This cannot be read, or makes no sense to who reads it.
    Unread(PathBuf),
}

impl Unseen {
    pub fn path(&self) -> &Path {
        match self {
            Self::Link(path) | Self::Folder(path) | Self::Empty(path) | Self::Unread(path) => path,
        }
    }

    /// The person may say that this is final and that Continuo lets go of what it recorded.
    pub fn final_if_asked(&self) -> bool {
        !matches!(self, Self::Unread(_))
    }

    /// Nothing is where the region was, so a landing that writes it again writes over nothing.
    pub fn free(&self) -> bool {
        matches!(self, Self::Folder(_) | Self::Empty(_))
    }

    /// What happened to this place, and why Continuo does nothing about it.
    pub fn why(&self) -> String {
        let path = self.path().display();
        match self {
            Self::Link(_) => format!(
                "{path} 现在是一个链接，指到别的地方。Continuo 不顺着链接看，链接和它指向的内容都不动，记录先留着"
            ),
            Self::Folder(_) => format!(
                "{path} 现在看不到：这个目录不在，可能是外接盘没接上，或者 agent 正在重装。记录先留着，等它回来再判断"
            ),
            Self::Empty(_) => format!(
                "{path} 现在是空的，或者放连接的那一段是空的，可能有程序正在写它。先不算已经移除，记录留着，等内容回来再判断"
            ),
            Self::Unread(_) => format!(
                "{path} 现在读不到，或者内容读不懂，没法判断里面还有没有 Continuo 写的内容。这次不动，记录留着"
            ),
        }
    }

    /// What makes it visible again.
    pub fn until(&self) -> &'static str {
        match self {
            Self::Link(_) => "把链接移走，再把原来的目录或文件放回来",
            Self::Folder(_) => "把这个目录放回来",
            Self::Empty(_) => "把文件里的内容补回来",
            Self::Unread(_) => "先让它能正常读取，再试一次",
        }
    }
}

impl Retired {
    pub fn extend(&mut self, more: Retired) {
        self.removed.extend(more.removed);
        self.edited.extend(more.edited);
        self.kept.extend(more.kept);
        self.folders.extend(more.folders);
        self.by_hand.extend(more.by_hand);
        self.unseen.extend(more.unseen);
    }

    /// What stays although nothing uses it, and what the person can do about it.
    pub fn stays(&self) -> Vec<String> {
        let by_hand = self.by_hand.iter().map(|(path, at)| {
            let at = at.as_deref().unwrap_or_default();
            format!(
                "{} 的写法没法只拿掉 {at} 而不改动旁边的内容，所以文件保持原样，这个连接还在。请打开文件手工删掉 {} 这一项",
                path.display(),
                key(at),
            )
        });
        let unseen: BTreeSet<&Unseen> = self.unseen.iter().map(|(_, why)| why).collect();
        let unseen = (unseen.into_iter()).map(|why| format!("{}。{}", why.why(), why.until()));
        let kept = self.kept.iter().map(stays_whole);
        kept.chain(by_hand).chain(unseen).collect()
    }

    /// The connections that go out of a file others are in too, one line each: the file alone
    /// does not say which.
    pub fn connections(&self) -> Vec<String> {
        let of = |(path, at): &Region| {
            let name = key(at.as_deref().filter(|at| at.starts_with('/'))?);
            Some(format!("从 {} 移除连接「{name}」", path.display()))
        };
        self.removed.iter().filter_map(of).collect()
    }

    /// Nobody can see this region, or what the folder it is in holds.
    pub fn hides(&self, (path, locator): &Region) -> bool {
        self.unseen.iter().any(|((at, of), _)| {
            (at, of) == (path, locator) || of.is_none() && path.starts_with(at)
        })
    }

    /// `path` is in a skill's folder that stays as it is.
    pub fn keeps(&self, path: &Path) -> bool {
        self.kept.iter().any(|p| path.starts_with(&p.path))
    }
}

fn stays_whole(package: &KeptPackage) -> String {
    let named = |reason: KeptReason| {
        let files = package.files.iter().filter(|f| f.reason == reason);
        files
            .map(|f| f.path.strip_prefix(&package.path).unwrap_or(&f.path))
            .map(|f| f.display().to_string())
            .collect::<Vec<_>>()
            .join("、")
    };
    let mut why = Vec::new();
    let foreign = named(KeptReason::Foreign);
    if !foreign.is_empty() {
        why.push(format!(
            "里面有不是 Continuo 写的 {foreign}，要一起移除就先把它们移走"
        ));
    }
    let edited = named(KeptReason::Edited);
    if !edited.is_empty() {
        why.push(format!(
            "里面的 {edited} 被手改过，先用 local.reclaim 决定怎么处理"
        ));
    }
    format!(
        "{} 整个留下，技能 {} 还在：{}",
        package.path.display(),
        package.entry,
        why.join("；")
    )
}

/// The skill's folder `path`, when something in it keeps it here. `path` is a directory
/// Continuo made, and not one inside another.
pub fn package(
    view: &MaterializeView<'_>,
    owned: &Ownership,
    path: &Path,
    targets: Vec<String>,
) -> Result<Option<KeptPackage>> {
    let inside = |p: &Path| p.parent().and_then(|p| swap::whole(owned, p)).is_some();
    let Some(record) = swap::whole(owned, path).filter(|_| !inside(path)) else {
        return Ok(None);
    };
    let Some(skill) = record.sources.iter().find(|s| s.kind == EntryKind::Skill) else {
        return Ok(None);
    };
    match view.node(path)? {
        Some(node) if node.is_dir() && swap::intact(owned, path, &node) => {}
        _ => return Ok(None),
    }
    let files = swap::strangers(view, path, owned)?;
    Ok((!files.is_empty()).then(|| KeptPackage {
        path: path.to_path_buf(),
        entry: skill.id.clone(),
        targets,
        files,
    }))
}

/// The name a structured locator ends with.
fn key(pointer: &str) -> String {
    let segments = transforms::structured::parse_pointer(pointer).unwrap_or_default();
    segments.last().cloned().unwrap_or_default()
}

/// `error` came from taking the key `op` names out of a file that was just read: the way the
/// file is written does not let go of that key alone.
pub fn by_hand(op: &FileOp, error: &crate::Error) -> bool {
    matches!(op, FileOp::StructKey { value: None, .. }) && Code::Blocked.is(error)
}

/// The record of a region Continuo gives up.
pub fn released(f: &Fragment) -> Fragment {
    Fragment {
        locator: f.locator.clone(),
        sources: Vec::new(),
        readers: f.readers.clone(),
        sha256: None,
        mode: None,
    }
}

/// The operation that takes a region away; `None` when its file format is not declared.
pub fn removal(path: &Path, locator: Option<&str>, fields: &[FieldRule]) -> Option<FileOp> {
    let path = path.to_path_buf();
    Some(match locator {
        None => FileOp::Remove { path },
        Some(at) if at.starts_with('/') => FileOp::StructKey {
            format: fields
                .iter()
                .find(|r| physical(&r.path) == physical(&path))?
                .format,
            path,
            pointer: at.to_owned(),
            value: None,
        },
        Some(start) => FileOp::MarkedBlock {
            path,
            start: start.to_owned(),
            end: marked::END.to_owned(),
            body: None,
        },
    })
}

/// Why nobody can say that what was on record at `path`, where nothing is now, is gone; `None`
/// when it is. Folders Continuo made itself may have gone with everything in them; the one they
/// were put into has to be here and readable.
pub fn away(owned: &Ownership, path: &Path) -> Option<Unseen> {
    let mut at = path;
    while let Some(folder) = at.parent() {
        match fs::read_dir(folder).and_then(|all| all.collect::<Io<Vec<_>>>()) {
            Ok(_) => return None,
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Some(Unseen::Unread(folder.to_path_buf()))
            }
            // The folder of a note on demand is on nobody's record.
            Err(_) if swap::whole(owned, folder).is_some() || at.ends_with("SKILL.md") => {
                at = folder;
            }
            Err(_) => {
                let missing = |p: &&Path| {
                    fs::symlink_metadata(p).is_err_and(|e| e.kind() == ErrorKind::NotFound)
                };
                let first = folder.ancestors().take_while(missing).last();
                return Some(Unseen::Folder(first.unwrap_or(folder).to_path_buf()));
            }
        }
    }
    Some(Unseen::Unread(path.to_path_buf()))
}

/// Take what nobody renders any more out of `changes`. `leaves` says whether a recorded reader
/// gives a region up now; the region goes when no landing stays on it or uses it, and
/// otherwise only loses the readers that leave. Regions of a rewritten file that this change
/// set does not mention keep their ownership record. `home` is the directory of the user.
///
/// What cannot be read stays with its record and stops nothing else ([`Retired::unseen`]).
pub fn retire<'a>(
    changes: &mut Changeset,
    owned: &Ownership,
    users: &Users,
    view: impl Into<MaterializeView<'a>>,
    write: &[PathScope],
    fields: &[FieldRule],
    home: &Path,
    leaves: impl Fn(&str, &Path, &Fragment) -> bool,
) -> Result<Retired> {
    let view = view.into();
    let mut out = Retired::default();
    let mut dirs: Vec<(PathBuf, Fragment)> = Vec::new();
    let mut around: Vec<(PathBuf, Fragment)> = Vec::new();
    let mut closed: Vec<PathBuf> = Vec::new();
    // Who stays on a region when some of its readers leave; `None` when none does.
    let using = |path: &Path, f: &Fragment| -> Option<BTreeSet<String>> {
        let (leaving, staying): (Vec<_>, Vec<_>) =
            f.readers.iter().cloned().partition(|r| leaves(r, path, f));
        if leaving.is_empty() {
            return None;
        }
        let mut using = users.of(path, &f.locator);
        using.extend(staying.into_iter().filter(|r| users.lands(r)));
        Some(using)
    };
    for path in owned.keys().filter(|p| view::allowed(write, p)) {
        let written = changes.changes.iter().any(|c| &c.path == path);
        let Some(f) = swap::whole(owned, path).filter(|_| !written) else {
            continue;
        };
        if using(path, f).is_some_and(|u| u.is_empty()) {
            let targets = f.readers.iter().filter(|r| leaves(r, path, f));
            let targets = targets.cloned().collect();
            match package(&view, owned, path, targets) {
                Ok(kept) => out.kept.extend(kept),
                // Something in it cannot be read: all of it stays.
                Err(_) => {
                    closed.push(path.clone());
                    let why = Unseen::Unread(path.clone());
                    out.unseen.push(((path.clone(), None), why));
                }
            }
        }
    }
    for (path, recorded) in owned {
        let at = changes.changes.iter().position(|c| &c.path == path);
        if at.is_some_and(|i| {
            let now = &changes.changes[i].fragments;
            now.iter().any(|f| f.locator.is_none())
        }) {
            continue;
        }
        let mut change = match at {
            Some(i) => changes.changes[i].clone(),
            None => FileChange {
                path: path.clone(),
                before: None,
                after: None,
                fragments: Vec::new(),
            },
        };
        let mut read = at.is_some();
        let mut touched = false;
        for f in recorded.iter().filter(|f| f.sha256.is_some()) {
            if change.fragments.iter().any(|c| c.locator == f.locator) {
                continue;
            }
            let Some(using) = using(path, f) else {
                change.fragments.push(f.clone());
                continue;
            };
            let op =
                removal(path, f.locator.as_deref(), fields).filter(|_| view::allowed(write, path));
            let Some(op) = op else {
                change.fragments.push(f.clone());
                continue;
            };
            if closed.iter().any(|folder| path.starts_with(folder)) {
                change.fragments.push(f.clone());
                continue;
            }
            let region = (path.clone(), f.locator.clone());
            // Nothing is read or removed through a link somebody put on the way.
            if let Some(link) = link_on_the_way(home, path).filter(|link| link != path) {
                out.unseen.push((region, Unseen::Link(link)));
                change.fragments.push(f.clone());
                continue;
            }
            let unread = || (region.clone(), Unseen::Unread(path.clone()));
            if !read {
                let Ok(now) = view.current(&op) else {
                    out.unseen.push(unread());
                    change.fragments.push(f.clone());
                    continue;
                };
                change.before = now;
                change.after.clone_from(&change.before);
                read = true;
            }
            if !using.is_empty() {
                let readers: Vec<String> = using.into_iter().collect();
                touched |= readers != f.readers;
                change.fragments.push(Fragment {
                    readers,
                    ..f.clone()
                });
                continue;
            }
            // It may have gone with the folder it was in: that one says nothing about it.
            let away = change.before.is_none().then(|| away(owned, path));
            if let Some(why) = away.flatten() {
                out.unseen.push((region, why));
                change.fragments.push(f.clone());
                continue;
            }
            let Ok(current) = transforms::fragment_sha256(&op, change.before.as_ref()) else {
                out.unseen.push(unread());
                change.fragments.push(f.clone());
                continue;
            };
            // A whole node is checked like one a swap replaces.
            let intact = match (&f.locator, &change.before) {
                (_, None) => true,
                (None, Some(node)) => swap::intact(owned, path, node),
                (Some(_), Some(_)) => current.is_none() || current == f.sha256,
            };
            if !intact {
                out.edited.push((path.clone(), f.locator.clone()));
                change.fragments.push(f.clone());
                continue;
            }
            if f.locator.is_none() && out.keeps(path) {
                change.fragments.push(f.clone());
                continue;
            }
            if change.before.as_ref().is_some_and(NodeState::is_dir) {
                if view.list(path).is_err() {
                    out.unseen.push(unread());
                    change.fragments.push(f.clone());
                    continue;
                }
                touched = true;
                dirs.push((path.clone(), released(f)));
                continue;
            }
            if current.is_some() {
                match view.apply(&op, change.after.as_ref()) {
                    Ok(after) => change.after = after,
                    Err(e) if by_hand(&op, &e) => {
                        out.by_hand.push(region);
                        change.fragments.push(f.clone());
                        continue;
                    }
                    Err(e) => return Err(e),
                }
                if let Some(folder) = note_folder(owned, path, f) {
                    around.push((folder.to_path_buf(), released(f)));
                }
                out.removed.push(region);
            }
            touched = true;
            change.fragments.push(released(f));
        }
        // In the order the record has: what stays the same is not a change of ownership.
        change.fragments.sort_by_key(|f| {
            recorded
                .iter()
                .position(|r| r.locator == f.locator)
                .unwrap_or(usize::MAX)
        });
        match at {
            Some(i) => changes.changes[i] = change,
            None if touched && !change.fragments.is_empty() => changes.changes.push(change),
            None => {}
        }
    }
    // A folder goes only when everything in it goes; what Finder left goes along. Children first.
    dirs.sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
    let litter = |changes: &Changeset, path: &Path| -> Result<_> {
        let children = view.list(path)?.into_iter().map(|name| path.join(name));
        Ok(swap::only_litter(
            children,
            |child| swap::removes(&changes.changes, child),
            |child| match view::allowed(write, child) {
                true => view.node(child),
                false => Ok(None),
            },
        ))
    };
    for (path, fragment) in dirs {
        let litter = litter(changes, &path)?;
        // With its permissions, so a rollback gives back the same folder.
        let before = view.node(&path)?;
        let after = if let Some(litter) = litter {
            for (path, node) in litter {
                let readers = fragment.readers.clone();
                changes.changes.push(swap::gone(path, node, readers));
            }
            out.removed.push((path.clone(), None));
            None
        } else {
            out.folders.push(path.clone());
            before.clone()
        };
        changes.changes.push(FileChange {
            path,
            before,
            after,
            fragments: vec![fragment],
        });
    }
    // What else is in the folder of a note is somebody's: it stays with it, and nothing is said.
    for (path, fragment) in around {
        let taken = changes.changes.iter().any(|c| c.path == path);
        if taken || !view::allowed(write, &path) {
            continue;
        }
        let Some(before) = view.node(&path).ok().flatten().filter(NodeState::is_dir) else {
            continue;
        };
        let Ok(Some(litter)) = litter(changes, &path) else {
            continue;
        };
        for (path, node) in litter {
            let readers = fragment.readers.clone();
            changes.changes.push(swap::gone(path, node, readers));
        }
        changes.changes.push(FileChange {
            path,
            before: Some(before),
            after: None,
            fragments: vec![fragment],
        });
    }
    Ok(out)
}

/// The folder made around `path` for a note on demand: it is on nobody's record, and there for
/// that one file.
fn note_folder<'p>(owned: &Ownership, path: &'p Path, f: &Fragment) -> Option<&'p Path> {
    let note = f.locator.is_none() && f.sources.iter().any(|s| s.kind == EntryKind::Note);
    let folder = path.parent()?;
    (note && path.ends_with("SKILL.md") && swap::whole(owned, folder).is_none()).then_some(folder)
}
