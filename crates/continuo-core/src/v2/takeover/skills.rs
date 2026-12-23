//! The skills a machine already has when it is taken over.
//!
//! What stands where a takeover installs a skill is usually what was imported, and the same
//! package may stand in another place the agent loads (a Hermes category, `~/.codex/skills`,
//! a directory of another name). Import keeps no record of its sources, but it stores every
//! file as it is, so the library's history says whether a directory is the import:
//!
//! * a directory that holds exactly what the library holds, or once held, for that skill may be
//!   replaced: each of its nodes is claimed, and the planner swaps it like one Continuo wrote;
//! * the same package elsewhere goes away in the same transaction, so that no agent loads two
//!   skills of one name;
//! * anything else is named file by file and stops the takeover.
//!
//! A link has no content of its own: it is replaced or removed, never followed for writing, and
//! what it points at stays. Every node is backed up with its bytes and permissions first.
use super::{
    plan::{blocker, Blocker, BlockerKind},
    verify::{is_link, read_node},
    Takeover,
};
use crate::{
    v2::{
        adapter::{
            host::HostView,
            planner::{PhysicalPaths, TargetPlan},
            transforms::swap,
        },
        contract::{
            view, Code, EntryKind, FileChange, FileOp, Fragment, NodeState, Ownership, PlanOp,
            RepoEntry, ResolvedSkill, ScopedView, SkillInstall, SkipReason,
        },
        effective::Landing,
    },
    Result,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// What a takeover may do about the skills it found.
#[derive(Default)]
pub(super) struct Found {
    /// Nodes that may be replaced where a skill is installed, by their digest now.
    pub claimed: BTreeMap<PathBuf, Fragment>,
    /// Nodes that go away: the same package elsewhere, and what an earlier version left in a
    /// directory a copy is installed into.
    pub removed: BTreeMap<PathBuf, FileChange>,
    pub blockers: Vec<Blocker>,
}

/// Files of a skill package by their path inside it.
type Package = BTreeMap<String, RepoEntry>;

/// One node of a directory on disk.
struct Seen {
    path: PathBuf,
    /// `None` for a node that can be neither compared nor backed up (a special file, a hard
    /// link, a file over the read limit).
    node: Option<NodeState>,
    /// What an agent reads there: the file, or the file a link leads to.
    entry: Option<RepoEntry>,
}

impl Seen {
    fn is_dir(&self) -> bool {
        self.node.as_ref().is_some_and(NodeState::is_dir)
    }

    fn litter(&self) -> bool {
        self.node
            .as_ref()
            .is_some_and(|n| swap::litter(&self.path, n))
    }
}

/// The skills of the approved commit, now and in its history.
struct Shelf<'a> {
    takeover: &'a Takeover<'a>,
    commit: &'a str,
    past: RefCell<BTreeMap<String, Vec<Package>>>,
}

/// `path` as the last component of a skill's directory names it.
fn leaf(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// `name` in the front matter of a `SKILL.md`: what an agent calls the skill.
fn declared_name(tree: &[Seen], dir: &Path) -> Option<String> {
    let skill = dir.join("SKILL.md");
    let seen = tree.iter().find(|seen| seen.path == skill)?;
    let Some(NodeState::File { content, .. }) = &seen.node else {
        return None;
    };
    let head = std::str::from_utf8(content)
        .ok()?
        .strip_prefix("---")?
        .split("\n---")
        .next()?;
    let fields: serde_json::Value = serde_yaml::from_str(head).ok()?;
    fields["name"].as_str().map(str::to_owned)
}

fn reader(readers: &mut Vec<String>, target: &str) {
    if !readers.iter().any(|r| r == target) {
        readers.push(target.to_owned());
    }
}

impl Found {
    fn block(&mut self, target: &str, path: PathBuf, detail: String) {
        // Several landings may load one directory.
        if self.blockers.iter().any(|b| b.path.as_ref() == Some(&path)) {
            return;
        }
        self.blockers.push(blocker(
            BlockerKind::HandEdit,
            Some(target),
            Some(path),
            detail,
        ));
    }

    fn claim(&mut self, target: &str, path: PathBuf, node: &NodeState) {
        let claim = self.claimed.entry(path).or_insert(Fragment {
            locator: None,
            sources: Vec::new(),
            readers: Vec::new(),
            sha256: Some(node.sha256()),
        });
        reader(&mut claim.readers, target);
    }

    fn remove(&mut self, target: &str, path: PathBuf, node: NodeState) {
        let gone = self.removed.entry(path.clone()).or_insert(FileChange {
            path,
            before: Some(node),
            after: None,
            fragments: vec![Fragment {
                locator: None,
                sources: Vec::new(),
                readers: Vec::new(),
                sha256: None,
            }],
        });
        reader(&mut gone.fragments[0].readers, target);
    }

    /// Every node of `tree` can be put back as it was. A directory its owner cannot write into
    /// could not be, and is named.
    fn restorable(&mut self, target: &str, tree: &[Seen]) -> bool {
        let closed: Vec<PathBuf> = tree
            .iter()
            .filter(|seen| {
                matches!(seen.node, Some(NodeState::DirMode { mode })
                    if mode & 0o700 != 0o700 || mode & 0o7000 != 0)
            })
            .map(|seen| seen.path.clone())
            .collect();
        for path in &closed {
            self.block(
                target,
                path.clone(),
                format!(
                    "{}：这个目录的权限不允许属主写入，或带特殊权限位，换掉后没法原样恢复，请先改权限",
                    path.display()
                ),
            );
        }
        closed.is_empty()
    }
}

impl Takeover<'_> {
    /// Compare every skill directory the agents load with the library. `plans` only gains the
    /// directory an on-demand note needs where a link stands now, and `resolver` keeps such a
    /// link from being followed.
    pub(super) fn find_skills(
        &self,
        plans: &mut [TargetPlan],
        landings: &BTreeMap<String, Landing>,
        resolver: &mut PhysicalPaths,
        owned: &Ownership,
        commit: &str,
    ) -> Result<Found> {
        let shelf = Shelf {
            takeover: self,
            commit,
            past: RefCell::default(),
        };
        let mut found = Found::default();
        let mut places = BTreeSet::new();
        for tp in plans.iter_mut() {
            let mut ops = Vec::with_capacity(tp.plan.ops.len());
            for planned in std::mem::take(&mut tp.plan.ops) {
                let source = planned.sources.first();
                match (&planned.op, source.map(|s| (s.kind, s.id.as_str()))) {
                    (
                        FileOp::Symlink { path, .. } | FileOp::Dir { path },
                        Some((EntryKind::Skill, id)),
                    ) => {
                        let place = resolver.resolve(path)?;
                        if let Some(skill) = tp.skills.iter().find(|s| s.id == id) {
                            shelf.replace(&mut found, &tp.target_id, &place, skill, owned)?;
                        }
                        places.insert(place);
                    }
                    (FileOp::WholeFile { path, .. }, Some((EntryKind::Note, _)))
                        if leaf(path) == "SKILL.md" =>
                    {
                        let dir = path.parent().unwrap_or(path);
                        let place = resolver.resolve(dir)?;
                        if is_link(&place) {
                            resolver.keep(place.clone());
                            let dir = FileOp::Dir {
                                path: dir.to_path_buf(),
                            };
                            ops.push(PlanOp::new(dir, planned.sources.clone()));
                        }
                        places.insert(place);
                    }
                    _ => {}
                }
                ops.push(planned);
            }
            tp.plan.ops = ops;
        }
        for tp in plans.iter() {
            if let Some(landing) = landings.get(&tp.target_id) {
                shelf.elsewhere(&mut found, tp, landing, resolver, &places, owned)?;
            }
        }
        Ok(found)
    }
}

impl Shelf<'_> {
    /// What stands at `place`, where `skill` is installed. A link or a single file is left to
    /// the planner; a directory must be the package.
    fn replace(
        &self,
        found: &mut Found,
        target: &str,
        place: &Path,
        skill: &ResolvedSkill,
        owned: &Ownership,
    ) -> Result<()> {
        let Some(node) = read_node(self.takeover.guard, place)? else {
            return Ok(());
        };
        if let Some(name) = spelled_otherwise(place)? {
            found.block(
                target,
                place.with_file_name(&name),
                format!(
                    "{}：目录名和技能 `{}` 只差大小写，退回时恢复不了原来的写法，请先改名",
                    place.with_file_name(name).display(),
                    skill.id
                ),
            );
            return Ok(());
        }
        if !node.is_dir() {
            return Ok(());
        }
        let tree = self.tree(place)?;
        let now = current(skill);
        // The skill has something at `path`.
        let kept = |seen: &Seen| {
            let rel = seen.path.strip_prefix(place).unwrap_or(&seen.path);
            now.keys().map(Path::new).any(|file| match seen.is_dir() {
                true => file.starts_with(rel),
                false => file == rel,
            })
        };
        if swap::owns(owned, place, &node) {
            // Installed by Continuo. A node it has no record of is its own only when it is what
            // the skill has there.
            for seen in tree.iter().filter(|seen| kept(seen)) {
                let Some(node) = &seen.node else { continue };
                let rel = seen.path.strip_prefix(place).ok().and_then(Path::to_str);
                let ours = seen.is_dir() || rel.and_then(|rel| now.get(rel)) == seen.entry.as_ref();
                if ours && !swap::owns(owned, &seen.path, node) {
                    found.claim(target, seen.path.clone(), node);
                }
            }
            return Ok(());
        }
        let wrong = self.differences(place, &tree, skill)?;
        for path in &wrong {
            found.block(
                target,
                path.clone(),
                format!(
                    "{}：和库里的技能 `{}` 对不上（多出、缺少、改过，或者读不了），不会替换 {}",
                    path.display(),
                    skill.id,
                    place.display()
                ),
            );
        }
        if !wrong.is_empty() || !found.restorable(target, &tree) {
            return Ok(());
        }
        for seen in tree.into_iter().filter(|seen| !seen.litter()) {
            // A copy goes into the directory: what the skill no longer has would stay there.
            let stays = skill.install == SkillInstall::Symlink || kept(&seen);
            let Some(node) = seen.node else { continue };
            match stays {
                true => found.claim(target, seen.path, &node),
                false => found.remove(target, seen.path, node),
            }
        }
        Ok(())
    }

    /// The other skill directories the agent of `tp` loads: the package of one of its skills
    /// goes, one that only shares the name is in the way, everything else is left alone.
    fn elsewhere(
        &self,
        found: &mut Found,
        tp: &TargetPlan,
        landing: &Landing,
        resolver: &PhysicalPaths,
        places: &BTreeSet<PathBuf>,
        owned: &Ownership,
    ) -> Result<()> {
        let Takeover {
            host,
            guard,
            worktree,
            paths,
            ..
        } = self.takeover;
        let target = tp.target_id.as_str();
        let scope = host.scope(&landing.instance)?;
        let imported = HostView::open(&scope.read, &scope.fields)
            .and_then(|view| host.import(&landing.instance, &view));
        let imported = match imported {
            Ok(imported) => imported.import,
            Err(e) => {
                found.blockers.push(blocker(
                    BlockerKind::BlockedPlan,
                    Some(target),
                    None,
                    format!("读不出落点 `{target}` 现有的技能：{}", e.message),
                ));
                return Ok(());
            }
        };
        let read = imported
            .items
            .iter()
            .filter(|i| i.kind == EntryKind::Skill)
            .map(|i| &i.source.path);
        // A link out of the agent's own directories is not read, but it is seen.
        let outside = imported
            .skipped
            .iter()
            .filter(|s| s.reason == SkipReason::OutOfScope)
            .map(|s| &s.path);
        let named = |name: &str| tp.skills.iter().find(|s| s.id == name);
        let imported_as = |names: &[&str]| {
            names.iter().any(|name| {
                named(name).is_some() || landing.target.on_demand.iter().any(|n| n.id == *name)
            })
        };
        for at in read.chain(outside) {
            let at = match leaf(at) {
                "SKILL.md" => at.parent().unwrap_or(at),
                _ => at,
            };
            let place = resolver.resolve(at)?;
            let recorded = owned
                .get(&place)
                .is_some_and(|f| f.iter().any(|f| f.sha256.is_some()));
            let installed = places
                .iter()
                .any(|p| place.starts_with(p) || same_node(p, &place));
            // `~/.claude/skills` itself may be a link to somebody else's directory.
            let ours = view::allowed(&scope.read, &place)
                && !place.starts_with(worktree)
                && !place.starts_with(paths.config_dir());
            if installed || recorded || !ours {
                continue;
            }
            match read_node(guard, &place)? {
                Some(NodeState::Symlink { target: to }) => {
                    let real = fs::canonicalize(&place)
                        .ok()
                        .filter(|real| view::allowed(&scope.read, real) && real.is_dir());
                    let same = match real {
                        Some(real) => self.package(tp, &real, &self.tree(&real)?)?,
                        None => false,
                    };
                    if same || imported_as(&[leaf(&place), leaf(&to)]) {
                        found.remove(target, place, NodeState::Symlink { target: to });
                    }
                }
                Some(node) if node.is_dir() => {
                    self.directory(found, tp, place, node, &imported_as)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// [`Self::elsewhere`] for a directory.
    fn directory(
        &self,
        found: &mut Found,
        tp: &TargetPlan,
        place: PathBuf,
        node: NodeState,
        imported_as: &dyn Fn(&[&str]) -> bool,
    ) -> Result<()> {
        let target = tp.target_id.as_str();
        let tree = self.tree(&place)?;
        if self.package(tp, &place, &tree)? {
            if found.restorable(target, &tree) {
                for seen in tree {
                    if let Some(node) = seen.node {
                        found.remove(target, seen.path, node);
                    }
                }
            }
            return Ok(());
        }
        let file = place.join("SKILL.md");
        if let Ok(to) = fs::read_link(&file) {
            // The text behind the link was imported as a note. Whatever else is here was not,
            // and stays.
            let stem = to.file_stem().and_then(|n| n.to_str()).unwrap_or("");
            let alone = tree.iter().filter(|seen| !seen.litter()).count() == 2;
            if imported_as(&[leaf(&place), stem]) && (!alone || found.restorable(target, &tree)) {
                found.remove(target, file, NodeState::Symlink { target: to });
                if alone {
                    for seen in tree.into_iter().filter(Seen::litter) {
                        if let Some(node) = seen.node {
                            found.remove(target, seen.path, node);
                        }
                    }
                    found.remove(target, place, node);
                }
            }
            return Ok(());
        }
        let name = declared_name(&tree, &place);
        let same_name = |id: &str| id == leaf(&place) || name.as_deref() == Some(id);
        if let Some(skill) = tp.skills.iter().find(|s| same_name(&s.id)) {
            for path in self.differences(&place, &tree, skill)? {
                found.block(
                    target,
                    path.clone(),
                    format!(
                        "{}：{} 和要安装的技能 `{}` 同名，但这个文件和库里的对不上（多出、缺少、改过，或者读不了）；请先处理其中一份",
                        path.display(),
                        place.display(),
                        skill.id
                    ),
                );
            }
        }
        Ok(())
    }

    /// `tree` is the package of one of the skills `tp` installs.
    fn package(&self, tp: &TargetPlan, dir: &Path, tree: &[Seen]) -> Result<bool> {
        for skill in &tp.skills {
            if self.differences(dir, tree, skill)?.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `dir` and everything below it, in path order. Links are not followed.
    fn tree(&self, dir: &Path) -> Result<Vec<Seen>> {
        let mut out = Vec::new();
        let mut open = vec![dir.to_path_buf()];
        while let Some(path) = open.pop() {
            let node = self.node(&path)?;
            if matches!(&node, Some(node) if node.is_dir()) {
                match fs::read_dir(&path) {
                    Ok(entries) => {
                        for entry in entries {
                            open.push(entry?.path());
                        }
                    }
                    // `restorable` names it by its permissions.
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
                    Err(e) => return Err(e.into()),
                }
            }
            let entry = match &node {
                Some(NodeState::Symlink { .. }) => match fs::canonicalize(&path) {
                    Ok(real) => self.node(&real)?,
                    Err(_) => None,
                },
                _ => None,
            };
            let entry = match entry.as_ref().or(node.as_ref()) {
                Some(file @ NodeState::File { content, .. }) => {
                    Some(RepoEntry::of(content, file.executable()))
                }
                _ => None,
            };
            out.push(Seen { path, node, entry });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn node(&self, path: &Path) -> Result<Option<NodeState>> {
        if !comparable(&fs::symlink_metadata(path)?) {
            return Ok(None);
        }
        match read_node(self.takeover.guard, path) {
            Err(e)
                if Code::OutOfScope.is(&e) || Code::LegacyPathRefused.is(&e) || Code::Io.is(&e) =>
            {
                Ok(None)
            }
            read => read,
        }
    }

    /// What keeps `tree` from being the package of `skill` as the library has it now, or had it
    /// at an earlier commit: the shortest such list, empty when it is one of them.
    fn differences(
        &self,
        dir: &Path,
        tree: &[Seen],
        skill: &ResolvedSkill,
    ) -> Result<Vec<PathBuf>> {
        let mut best = compare(dir, tree, &current(skill));
        if best.is_empty() {
            return Ok(best);
        }
        let mut past = self.past.borrow_mut();
        if !past.contains_key(&skill.root) {
            let versions = self.takeover.staging.past(self.commit, &skill.root)?;
            past.insert(skill.root.clone(), versions);
        }
        for package in &past[&skill.root] {
            let other = compare(dir, tree, package);
            if other.len() < best.len() {
                best = other;
            }
        }
        Ok(best)
    }
}

/// Files of `tree` that `package` does not have like this, and files only `package` has. What
/// Finder left is no difference.
fn compare(dir: &Path, tree: &[Seen], package: &Package) -> Vec<PathBuf> {
    let mut missing: BTreeSet<PathBuf> = package.keys().map(|rel| dir.join(rel)).collect();
    let mut out = Vec::new();
    for seen in tree.iter().filter(|seen| !seen.is_dir()) {
        missing.remove(&seen.path);
        if seen.litter() {
            continue;
        }
        let rel = seen.path.strip_prefix(dir).ok().and_then(Path::to_str);
        let expected = rel.and_then(|rel| package.get(rel));
        if expected.is_none() || expected != seen.entry.as_ref() {
            out.push(seen.path.clone());
        }
    }
    out.extend(missing);
    out.sort();
    out
}

fn current(skill: &ResolvedSkill) -> Package {
    skill
        .files
        .iter()
        .map(|f| {
            let entry = RepoEntry {
                sha256: f.sha256.clone(),
                executable: f.executable,
            };
            (f.path.clone(), entry)
        })
        .collect()
}

/// The name `place` has on disk, when the file system finds it under another spelling.
fn spelled_otherwise(place: &Path) -> Result<Option<std::ffi::OsString>> {
    let (Some(dir), Some(name)) = (place.parent(), place.file_name()) else {
        return Ok(None);
    };
    let mut other = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?.file_name();
        if entry == name {
            return Ok(None);
        }
        if entry.eq_ignore_ascii_case(name) {
            other = Some(entry);
        }
    }
    Ok(other)
}

/// Not a file over the read limit, nor one that has another name too: the writer replaces
/// neither.
#[cfg(unix)]
fn comparable(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    !meta.is_file() || (meta.nlink() == 1 && meta.len() <= ScopedView::DEFAULT_LIMIT)
}

/// Two spellings of one node on a file system that ignores case.
#[cfg(unix)]
fn same_node(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(not(unix))]
fn comparable(meta: &fs::Metadata) -> bool {
    !meta.is_file() || meta.len() <= ScopedView::DEFAULT_LIMIT
}

#[cfg(not(unix))]
fn same_node(a: &Path, b: &Path) -> bool {
    a == b
}
