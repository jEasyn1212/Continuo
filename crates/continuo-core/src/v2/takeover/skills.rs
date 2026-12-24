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
//! what it points at stays. It goes without a question only when what it leads to could be read
//! and is the library's. Reading ends where the person let Continuo read: the agents' own
//! directories, the folders named for an import and the library itself. A link to anywhere else
//! that stands under the name of a skill or note stops the takeover until the person chooses it;
//! one that merely leads to a folder of such a name stays. Every node is backed up with its
//! bytes and permissions first.
use super::{
    plan::{blocker, Blocker, BlockerKind, LinkBehind, LinkPreview},
    verify::{is_link, read_node},
    Takeover,
};
use crate::{
    v2::{
        adapter::{
            host::{twice, HostView, TWICE},
            planner::{PhysicalPaths, TargetPlan},
            transforms::swap,
        },
        contract::{
            sha256_hex, view, Code, EntryKind, FileChange, FileOp, Fragment, InstanceScope,
            NodeState, Ownership, PathScope, PlanOp, RepoEntry, ResolvedOnDemand, ResolvedSkill,
            ScopedView, SkillInstall, SkipReason,
        },
        effective::{held, Landing},
        library::head,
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
    /// Links that go because the person chose them: nobody could check what they lead to.
    pub replaced: BTreeMap<PathBuf, LinkPreview>,
    /// Links that stay although they lead to a folder or file with a name of the library.
    pub kept: BTreeMap<PathBuf, LinkPreview>,
    /// The person's choice, by path.
    chosen: BTreeSet<PathBuf>,
}

/// What a link leads to, compared with what the library has under its name.
#[derive(Clone, Copy, PartialEq)]
enum Behind {
    /// What the library has, or once had.
    Same,
    Different,
    /// Nobody let Continuo read there, or there is nothing to read.
    Unknown,
}

/// Files of a skill package by their path inside it.
type Package = BTreeMap<String, RepoEntry>;

/// One node of a directory on disk.
struct Seen {
    path: PathBuf,
    /// `None` for a node that can be neither compared nor backed up (a special file, a hard
    /// link, a file over the read limit).
    node: Option<NodeState>,
    /// What an agent reads there: the file, or the file a link leads to, when that may be read.
    entry: Option<RepoEntry>,
    /// A `SKILL.md` that lacks nothing but quotes around its description, with them: what the
    /// library has of it when the import put them there.
    quoted: Option<RepoEntry>,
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
    /// Everywhere the person let Continuo read, by the paths links resolve to.
    reach: Vec<PathScope>,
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

fn mention(links: &mut BTreeMap<PathBuf, LinkPreview>, target: &str, path: &Path, to: &Path) {
    let link = links
        .entry(path.to_path_buf())
        .or_insert_with(|| LinkPreview {
            path: path.to_path_buf(),
            targets: Vec::new(),
            original_target: Some(to.to_path_buf()),
            new_target: None,
        });
    reader(&mut link.targets, target);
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
        // Such a file is not compared at all: what helps is one of its own.
        let detail = match twice(&path) {
            true => format!("{}：{TWICE}", path.display()),
            false => detail,
        };
        self.blockers.push(blocker(
            BlockerKind::HandEdit,
            Some(target),
            Some(path),
            detail,
        ));
    }

    /// Whether the link `path` that has the name of the library's `id` may go: it leads to the
    /// library's own content, or the person chose it. Otherwise it stops the takeover.
    fn link(&mut self, target: &str, path: &Path, to: &Path, id: &str, behind: Behind) -> bool {
        let (behind, why) = match behind {
            Behind::Same => return true,
            Behind::Different => (LinkBehind::Different, "它指向的内容和库里的对不上"),
            Behind::Unknown => (
                LinkBehind::Unread,
                "它指向的地方没有批准读取，或者读不到，没法核对是不是同一份",
            ),
        };
        if self.chosen.contains(path) {
            mention(&mut self.replaced, target, path, to);
            return true;
        }
        if !self
            .blockers
            .iter()
            .any(|b| b.path.as_deref() == Some(path))
        {
            self.blockers.push(Blocker {
                link: Some(to.to_path_buf()),
                behind: Some(behind),
                ..blocker(
                    BlockerKind::UnverifiedLink,
                    Some(target),
                    Some(path.to_path_buf()),
                    format!(
                        "{}：这个软链和库里的 `{id}` 同名，指向 {}；{why}。可以选择移走它、用库里的，只移链接，它指向的东西不动",
                        path.display(),
                        to.display()
                    ),
                )
            });
        }
        false
    }

    /// [`Self::link`] for a link where nothing is installed. One whose own name says nothing
    /// stays; it is mentioned when `leads_to`, the name it leads to, is in the library.
    #[allow(clippy::too_many_arguments)]
    fn goes(
        &mut self,
        target: &str,
        path: &Path,
        to: &Path,
        name: &str,
        leads_to: &str,
        behind: Behind,
        named: &dyn Fn(&str) -> bool,
    ) -> bool {
        if behind == Behind::Same || named(name) {
            return self.link(target, path, to, name, behind);
        }
        if named(leads_to) {
            mention(&mut self.kept, target, path, to);
        }
        false
    }

    fn claim(&mut self, target: &str, path: PathBuf, node: &NodeState) {
        let claim = self.claimed.entry(path).or_insert(Fragment {
            locator: None,
            sources: Vec::new(),
            readers: Vec::new(),
            sha256: Some(node.sha256()),
            mode: None,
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
                mode: None,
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
        repo_id: &str,
    ) -> Result<Found> {
        let mut scopes = BTreeMap::new();
        for (target, landing) in landings {
            scopes.insert(target.as_str(), self.host.scope(&landing.instance)?);
        }
        let mut reach: Vec<PathScope> = scopes.values().flat_map(|s| s.read.clone()).collect();
        let mut folders = self.hooks.approved_sources(repo_id)?;
        folders.extend([self.worktree.to_path_buf(), held::root(self.paths)]);
        reach.extend(folders.into_iter().map(|folder| {
            let folder = fs::canonicalize(&folder).unwrap_or(folder);
            PathScope::new(folder).tree("")
        }));
        let shelf = Shelf {
            takeover: self,
            commit,
            reach,
            past: RefCell::default(),
        };
        let mut found = Found {
            chosen: self.hooks.replace_links(),
            ..Found::default()
        };
        let mut places = BTreeSet::new();
        for tp in plans.iter_mut() {
            let landing = landings.get(&tp.target_id);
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
                    (FileOp::WholeFile { path, .. }, Some((EntryKind::Note, id)))
                        if leaf(path) == "SKILL.md" =>
                    {
                        let dir = path.parent().unwrap_or(path);
                        let place = resolver.resolve(dir)?;
                        let whole = is_link(&place);
                        let link = match whole {
                            true => place.clone(),
                            false => place.join("SKILL.md"),
                        };
                        if let Some(note) = landing
                            .and_then(|l| l.target.on_demand.iter().find(|note| note.id == id))
                        {
                            shelf.note_link(&mut found, &tp.target_id, &link, note, owned)?;
                        }
                        if whole {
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
            if let (Some(landing), Some(scope)) = (
                landings.get(&tp.target_id),
                scopes.get(tp.target_id.as_str()),
            ) {
                shelf.elsewhere(&mut found, tp, landing, scope, resolver, &places, owned)?;
            }
        }
        // Another landing that loads the same directory may know the link.
        let Found { kept, removed, .. } = &mut found;
        kept.retain(|path, _| !removed.contains_key(path));
        Ok(found)
    }
}

impl Shelf<'_> {
    /// What stands at `place`, where `skill` is installed. A link or a directory must be the
    /// package; a single file is left to the planner.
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
        if let NodeState::Symlink { target: to } = &node {
            if !swap::owns(owned, place, &node) {
                let behind = self.behind(place, |real, tree| {
                    Ok(self.differences(real, tree, skill)?.is_empty())
                })?;
                found.link(target, place, to, &skill.id, behind);
            }
            return Ok(());
        }
        // The planner refuses a place outside the agent's own directories.
        if !node.is_dir() || !view::allowed(&self.reach, place) {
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
        let mut whole = true;
        for path in self.differences(place, &tree, skill)? {
            // Whatever a link in place of one of its files leads to, the person may let it go.
            let link = tree
                .iter()
                .find(|seen| seen.path == path && kept(seen))
                .and_then(|seen| match &seen.node {
                    Some(NodeState::Symlink { target }) if seen.entry.is_some() => {
                        Some((target, Behind::Different))
                    }
                    Some(NodeState::Symlink { target }) => Some((target, Behind::Unknown)),
                    _ => None,
                });
            whole &= match link {
                Some((to, behind)) => found.link(target, &path, to, &skill.id, behind),
                None => {
                    let detail = format!(
                        "{}：和库里的技能 `{}` 对不上（多出、缺少、改过，或者读不了），不会替换 {}",
                        path.display(),
                        skill.id,
                        place.display()
                    );
                    found.block(target, path, detail);
                    false
                }
            };
        }
        if !whole || !found.restorable(target, &tree) {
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

    /// The link `at` where the on-demand `note` is installed, if there is one.
    fn note_link(
        &self,
        found: &mut Found,
        target: &str,
        at: &Path,
        note: &ResolvedOnDemand,
        owned: &Ownership,
    ) -> Result<()> {
        let Ok(to) = fs::read_link(at) else {
            return Ok(());
        };
        if !swap::owns(owned, at, &NodeState::Symlink { target: to.clone() }) {
            let behind = self.behind(at, |real, tree| self.note(real, tree, note))?;
            found.link(target, at, &to, &note.id, behind);
        }
        Ok(())
    }

    /// The other skill directories the agent of `tp` loads: the package of one of its skills
    /// goes, one that only shares the name is in the way, everything else is left alone.
    #[allow(clippy::too_many_arguments)]
    fn elsewhere(
        &self,
        found: &mut Found,
        tp: &TargetPlan,
        landing: &Landing,
        scope: &InstanceScope,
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
        let named = |name: &str| {
            tp.skills.iter().any(|s| s.id == name)
                || landing.target.on_demand.iter().any(|n| n.id == name)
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
                    let behind = self.behind(&place, |real, tree| {
                        Ok(self.package(tp, real, tree)? || self.any_note(landing, real, tree)?)
                    })?;
                    if found.goes(target, &place, &to, leaf(&place), leaf(&to), behind, &named) {
                        found.remove(target, place, NodeState::Symlink { target: to });
                    }
                }
                Some(node) if node.is_dir() => {
                    self.directory(found, tp, landing, place, node, &named)?;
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
        landing: &Landing,
        place: PathBuf,
        node: NodeState,
        named: &dyn Fn(&str) -> bool,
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
            let behind = self.behind(&file, |real, tree| self.any_note(landing, real, tree))?;
            if found.goes(target, &file, &to, leaf(&place), stem, behind, named)
                && (!alone || found.restorable(target, &tree))
            {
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

    /// Where the link `at` finally leads, when that may be read.
    fn real(&self, at: &Path) -> Option<PathBuf> {
        fs::canonicalize(at)
            .ok()
            .filter(|real| view::allowed(&self.reach, real))
    }

    /// What the link `at` leads to, by `same`. It is read only where Continuo may read.
    fn behind(
        &self,
        at: &Path,
        same: impl FnOnce(&Path, &[Seen]) -> Result<bool>,
    ) -> Result<Behind> {
        let Some(real) = self.real(at) else {
            return Ok(Behind::Unknown);
        };
        // The history of a checkout is no part of the skill it holds.
        let tree = self.walk(&real, Some(&real.join(".git")))?;
        Ok(match same(&real, &tree)? {
            true => Behind::Same,
            false => Behind::Different,
        })
    }

    /// `tree` is nothing but the text of `note` as the library has it, or once had it: the file
    /// itself or a directory with only that `SKILL.md`.
    fn note(&self, at: &Path, tree: &[Seen], note: &ResolvedOnDemand) -> Result<bool> {
        let mut files = tree.iter().filter(|seen| !seen.is_dir());
        let (Some(file), None) = (files.next(), files.next()) else {
            return Ok(false);
        };
        let Some(entry) = &file.entry else {
            return Ok(false);
        };
        if file.path != at && file.path != at.join("SKILL.md") {
            return Ok(false);
        }
        if entry.sha256 == note.sha256 {
            return Ok(true);
        }
        let staging = self.takeover.staging;
        let past = staging.past_blobs(self.commit, &format!("notes/{}.md", note.id))?;
        let ids: Vec<&str> = past.iter().map(|(_, id)| id.as_str()).collect();
        let texts = staging.blobs(&ids, ScopedView::DEFAULT_LIMIT)?;
        Ok(texts.values().any(|text| sha256_hex(text) == entry.sha256))
    }

    /// [`Self::note`] for one of the on-demand notes of `landing`.
    fn any_note(&self, landing: &Landing, at: &Path, tree: &[Seen]) -> Result<bool> {
        for note in &landing.target.on_demand {
            if self.note(at, tree, note)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `dir` and everything below it, in path order. Links are not followed.
    fn tree(&self, dir: &Path) -> Result<Vec<Seen>> {
        self.walk(dir, None)
    }

    /// [`Self::tree`] without what is below `except`. What Continuo may not read is named, and
    /// neither read nor entered.
    fn walk(&self, dir: &Path, except: Option<&Path>) -> Result<Vec<Seen>> {
        let mut out = Vec::new();
        let mut open = vec![dir.to_path_buf()];
        while let Some(path) = open.pop() {
            if except == Some(path.as_path()) {
                continue;
            }
            if !view::allowed(&self.reach, &path) {
                out.push(Seen {
                    path,
                    node: None,
                    entry: None,
                    quoted: None,
                });
                continue;
            }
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
                Some(NodeState::Symlink { .. }) => match self.real(&path) {
                    Some(real) => self.node(&real)?,
                    None => None,
                },
                _ => None,
            };
            let mut quoted = None;
            let entry = match entry.as_ref().or(node.as_ref()) {
                Some(file @ NodeState::File { content, .. }) => {
                    let fixed = std::str::from_utf8(content)
                        .ok()
                        .filter(|_| leaf(&path) == "SKILL.md")
                        .and_then(head::quoted);
                    quoted = fixed.map(|f| RepoEntry::of(f.text.as_bytes(), file.executable()));
                    Some(RepoEntry::of(content, file.executable()))
                }
                _ => None,
            };
            out.push(Seen {
                path,
                node,
                entry,
                quoted,
            });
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
        let same = |entry: &Option<RepoEntry>| entry.is_some() && expected == entry.as_ref();
        if !same(&seen.entry) && !same(&seen.quoted) {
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
