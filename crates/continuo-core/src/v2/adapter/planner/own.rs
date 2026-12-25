//! What an agent has of its own at a place a landing renders: a skill directory, a file, a
//! region between Continuo's markers or a connection that is there while this machine has no
//! record of having written it (docs/m1-interfaces.md §12.40).
//!
//! Such a place is the agent's. No round writes it, also when it holds the very same content;
//! only that place waits, and everything else of the landing goes on. When the person says the
//! library's version goes there, [`claim`] has the planner take what is there for something this
//! machine may replace: it is backed up whole like everything else that is written.
use super::{
    stuck::{self, Stuck},
    PhysicalPaths,
};
use crate::{
    v2::{
        adapter::{
            host::MaterializeView,
            transforms::{self, swap},
        },
        contract::{
            Changeset, Code, Effect, EffectKind, EntryKind, FileChange, FileOp, Fragment,
            FragmentSource, NodeState, Ownership, PlanOp, Receipt, ResolvedSkill, SkillInstall,
        },
        effects::Reason,
        takeover::agent_name,
        writer::Writer,
    },
    Error, Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// A physical path and, inside a shared file, the region.
pub type Place = super::beside::Place;

/// A place that is not this machine's to write.
#[derive(Debug, Clone)]
pub struct Own {
    pub place: Place,
    /// Entries the landing would write there.
    pub sources: Vec<FragmentSource>,
    /// Digest of what is there; `None` when nothing is.
    sha256: Option<String>,
    /// It was the library's until the person gave it back.
    pub returned: bool,
    /// A package goes there: its directory is replaced with everything in it.
    package: bool,
    /// Nothing can replace it as it is, whoever agrees.
    stuck: Option<Stuck>,
    /// The agent whose place it is, as the person knows it.
    agent: String,
}

/// Places a revert took from this machine, and that nothing here wrote since.
pub fn returned(receipts: &[Receipt]) -> BTreeSet<Place> {
    let mut held: BTreeMap<&Path, BTreeSet<Option<&str>>> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for r in receipts {
        for e in &r.entries {
            let now: BTreeSet<_> = (e.fragments.iter())
                .filter(|f| f.sha256.is_some())
                .map(|f| f.locator.as_deref())
                .collect();
            let place = |at: &Option<&str>| (e.path.clone(), at.map(str::to_owned));
            let before = held.insert(&e.path, now.clone()).unwrap_or_default();
            if r.reverts.is_some() {
                out.extend(before.difference(&now).map(place));
            }
            for at in &now {
                out.remove(&place(at));
            }
        }
    }
    out
}

fn recorded(owned: &Ownership, (path, at): &Place) -> bool {
    let mut fragments = owned.get(path).into_iter().flatten();
    fragments.any(|f| &f.locator == at && f.sha256.is_some())
}

/// The places of `ops` that hold something without a record here, or that `kept` names.
/// `skills` are the packages of the same landing: a file of one that was installed as a copy
/// may be the agent's own too. `agent` is whose landing it is. A place that cannot be looked at
/// is one that waits, too: it stops nothing else.
pub fn find(
    agent: &str,
    ops: &[PlanOp],
    skills: &[ResolvedSkill],
    owned: &Ownership,
    returned: &BTreeSet<Place>,
    kept: impl Fn(&FragmentSource) -> bool,
    view: &MaterializeView<'_>,
) -> Result<Vec<Own>> {
    let paths = PhysicalPaths::from_fs();
    let agent = agent_name(agent);
    let mut out = Vec::new();
    for PlanOp { op, sources } in ops {
        if matches!(
            op,
            FileOp::Remove { .. } | FileOp::MarkedBlock { body: None, .. }
        ) {
            continue;
        }
        let path = paths.resolve(op.path())?;
        let op = super::with_path(op.clone(), path.clone());
        let place = (path.clone(), op.locator());
        if recorded(owned, &place) {
            // Behind a link of its own that becomes a folder now is only what it leads to.
            let files = match view.node(&path) {
                Ok(Some(node)) if node.is_dir() => files(&op, sources, skills),
                // What of ours cannot be looked at is for whoever compares it with the record.
                _ => BTreeSet::new(),
            };
            for file in &files {
                let place = (path.join(file), None);
                if recorded(owned, &place) {
                    continue;
                }
                let folder = stuck::holds(&files, file);
                let (sha256, stuck) = match view.node(&place.0) {
                    Ok(None) => continue,
                    Ok(Some(node)) => {
                        let stuck = match node.is_dir() {
                            true if !folder => Some(Stuck::Folder(place.0.clone())),
                            false if folder && matches!(node, NodeState::Symlink { .. }) => {
                                Some(Stuck::LinkedFolder(place.0.clone()))
                            }
                            _ => stuck::returns(&place.0, folder.then_some(&NOTHING), view),
                        };
                        (Some(node.sha256()), stuck)
                    }
                    Err(e) => (None, Some(stuck::unread(&place.0, &e))),
                };
                out.push(Own {
                    returned: returned.contains(&place),
                    place,
                    sources: sources.clone(),
                    sha256,
                    package: false,
                    stuck,
                    agent: agent.clone(),
                });
            }
            continue;
        }
        let package = matches!(op, FileOp::Symlink { .. } | FileOp::Dir { .. });
        let (sha256, stuck) = match stuck::look(&op, view) {
            Ok(Some(sha256)) if place.1.is_none() => {
                let files = matches!(op, FileOp::Dir { .. }).then(|| files(&op, sources, skills));
                let stuck = stuck::returns(&path, files.as_ref(), view);
                (Some(sha256), stuck)
            }
            Ok(sha256) => (sha256, None),
            Err(stuck) => (None, Some(stuck)),
        };
        let returned = returned.contains(&place);
        if sha256.is_some() || stuck.is_some() || returned || sources.iter().any(&kept) {
            out.push(Own {
                place,
                sources: sources.clone(),
                sha256,
                returned,
                package,
                stuck,
                agent: agent.clone(),
            });
        }
    }
    Ok(out)
}

static NOTHING: BTreeSet<PathBuf> = BTreeSet::new();

/// The files, and the folders they are in, `op` installs below its path.
fn files(op: &FileOp, sources: &[FragmentSource], skills: &[ResolvedSkill]) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    if !matches!(op, FileOp::Dir { .. }) {
        return out;
    }
    let of = |s: &&ResolvedSkill| {
        let mut here = sources.iter();
        s.install == SkillInstall::Copy
            && here.any(|src| src.kind == EntryKind::Skill && src.id == s.id)
    };
    for file in skills.iter().filter(of).flat_map(|s| &s.files) {
        let path = Path::new(&file.path);
        out.extend(path.ancestors().map(Path::to_path_buf));
    }
    out.remove(Path::new(""));
    out
}

impl Own {
    /// For the person: what is there, whose it is and why nothing was written.
    pub fn words(&self) -> String {
        let (path, at) = &self.place;
        if let Some(stuck) = &self.stuck {
            return stuck.words(&self.agent, path);
        }
        let path = path.display();
        let what = match at {
            Some(at) if at.starts_with("<!--") => {
                format!("{path} 里有一段带 Continuo 标记的内容")
            }
            Some(at) => format!("{path} 里已经有「{at}」这一条"),
            None => format!("{path} 已经有内容"),
        };
        match (self.returned, &self.sha256) {
            (true, _) => format!("{}已退回给 agent 自己管，没有动它", self.short()),
            (false, None) => format!("{}由 agent 自己管，没有动它", self.short()),
            (false, Some(_)) => {
                format!("{what}，这台电脑没有写过它的记录，算 agent 自己的，没有动它")
            }
        }
    }

    fn short(&self) -> String {
        match &self.place {
            (path, Some(at)) if !at.starts_with("<!--") => {
                format!("{} 里的「{at}」", path.display())
            }
            (path, Some(_)) => format!("{} 里 Continuo 写的那一段", path.display()),
            (path, None) => format!("{} ", path.display()),
        }
    }

    pub fn reason(&self) -> Reason {
        Reason::Own {
            path: self.place.0.clone(),
            locator: self.place.1.clone(),
            returned: self.returned,
            stuck: self.stuck.is_some(),
        }
    }

    /// Nothing can replace it before the person changed what is there.
    pub fn is_stuck(&self) -> bool {
        self.stuck.is_some()
    }

    /// Why the entry `id` waits, for the list of what does.
    pub fn effect(&self, id: &str) -> Effect {
        Effect {
            kind: EffectKind::Takeover,
            path: self.place.0.to_str().map(str::to_owned),
            entry: Some(id.to_owned()),
            detail: self.words(),
        }
    }

    pub fn refusal(&self) -> Error {
        if let Some(stuck) = &self.stuck {
            return stuck.refusal(&self.agent, &self.place.0);
        }
        Code::Blocked
            .err(self.words())
            .details(serde_json::json!({ "path": self.place.0, "locator": self.place.1 }))
    }

    /// What the person agrees to: this goes, the library's version comes.
    pub fn goes(&self) -> Option<String> {
        self.sha256.as_ref()?;
        Some(format!(
            "把{}换成知识库那份。现在的内容不是这台电脑上的 Continuo 写的，会先备份，可以撤回",
            self.short()
        ))
    }
}

/// Have `owned` say that what is at `own` is this machine's to replace. The person agreed.
pub fn claim(owned: &mut Ownership, own: &Own, view: &MaterializeView<'_>) -> Result<()> {
    if own.stuck.is_some() {
        return Err(own.refusal());
    }
    let (path, at) = &own.place;
    let Some(sha256) = &own.sha256 else {
        return Ok(());
    };
    let mut mark = |path: &Path, locator: &Option<String>, sha256: String| {
        let fragments = owned.entry(path.to_path_buf()).or_default();
        fragments.retain(|f| &f.locator != locator);
        fragments.push(Fragment {
            locator: locator.clone(),
            sources: own.sources.clone(),
            readers: Vec::new(),
            sha256: Some(sha256),
            mode: None,
        });
    };
    mark(path, at, sha256.clone());
    if own.package {
        for (path, node) in below(view, path)? {
            mark(&path, &None, node.sha256());
        }
    }
    Ok(())
}

/// Everything in the directory `dir`, whoever put it there. What cannot be read or backed up is
/// refused: nothing of it would come back.
fn below(view: &MaterializeView<'_>, dir: &Path) -> Result<Vec<(PathBuf, NodeState)>> {
    let mut out = Vec::new();
    if !view.node(dir)?.is_some_and(|node| node.is_dir()) {
        return Ok(out);
    }
    for name in view.list(dir)? {
        let path = dir.join(name);
        let node = view.node(&path).ok().flatten().ok_or_else(|| {
            Code::Blocked
                .err(format!(
                    "{} 读不了，没法先备份，所以没有换。先把它移走，再决定一次",
                    path.display()
                ))
                .details(serde_json::json!({ "path": path }))
        })?;
        if node.is_dir() {
            out.extend(below(view, &path)?);
        }
        out.push((path, node));
    }
    Ok(out)
}

/// A copy that comes into a directory of the agent's replaces all of it: what the library's
/// version does not have goes too, or the skill would be a mixture of both.
pub fn clear(changes: &mut Changeset, own: &[Own], view: &MaterializeView<'_>) -> Result<()> {
    let mut gone = Vec::new();
    for own in own.iter().filter(|own| own.package) {
        let dir = &own.place.0;
        let Some(change) = changes.changes.iter().find(|c| &c.path == dir) else {
            continue;
        };
        if change.swaps_kind() || !change.after.as_ref().is_some_and(NodeState::is_dir) {
            continue;
        }
        for (path, node) in below(view, dir)? {
            if changes.changes.iter().all(|c| c.path != path) {
                gone.push(swap::gone(path, node, Vec::new()));
            }
        }
    }
    changes.changes.extend(gone);
    Ok(())
}

/// Leave out of `ops` what writes at `place`, and the package it is in.
pub fn without(ops: &mut Vec<PlanOp>, place: &Place, paths: &PhysicalPaths) -> Result<()> {
    let mut hits = Vec::with_capacity(ops.len());
    for PlanOp { op, .. } in ops.iter() {
        let path = paths.resolve(op.path())?;
        let whole = matches!(op, FileOp::Dir { .. });
        hits.push(
            (path == place.0 && op.locator() == place.1) || whole && place.0.starts_with(&path),
        );
    }
    let mut hits = hits.into_iter();
    ops.retain(|_| !hits.next().unwrap_or(false));
    Ok(())
}

/// Leave out of `ops` and `skills` just `place`: a file of a copied package goes back to the
/// agent, the rest of the package is still written.
pub fn spare(
    ops: &mut Vec<PlanOp>,
    skills: &mut [ResolvedSkill],
    place: &Place,
    paths: &PhysicalPaths,
) -> Result<()> {
    let mut inside = false;
    for PlanOp { op, sources } in ops.iter() {
        let path = paths.resolve(op.path())?;
        if !matches!(op, FileOp::Dir { .. }) || path == place.0 || !place.0.starts_with(&path) {
            continue;
        }
        inside = true;
        for skill in skills.iter_mut() {
            let mut here = sources.iter();
            if here.any(|src| src.kind == EntryKind::Skill && src.id == skill.id) {
                skill.files.retain(|f| path.join(&f.path) != place.0);
            }
        }
    }
    match inside {
        true => Ok(()),
        false => without(ops, place, paths),
    }
}

/// The receipt that first wrote `place` over something of the agent's own, the latest one if
/// that happened more than once.
fn over<'r>(receipts: &'r [Receipt], (path, at): &Place) -> Option<&'r Receipt> {
    let (mut ours, mut found) = (false, None);
    for r in receipts {
        let Some(entry) = r.entries.iter().find(|e| &e.path == path) else {
            continue;
        };
        let mut fragments = entry.fragments.iter();
        let now = fragments.any(|f| &f.locator == at && f.sha256.is_some());
        if now && !ours {
            found = entry.before.is_some().then_some(r);
        }
        ours = now;
    }
    found
}

/// What was at `path` before `from`, which recorded it. When that wrote nothing there, it is what
/// `from` found: its own copy, or else what a later write backed up or what is there now (`now`),
/// if that is still the same. A hand edit that was thrown away since is backed up like the rest
/// and is not it. With `op`, only its region has to be the same.
fn before(
    receipts: &[Receipt],
    from: &Receipt,
    path: &Path,
    op: Option<&FileOp>,
    now: Option<NodeState>,
    writer: &Writer,
) -> Result<Option<NodeState>> {
    let entry = |r: &Receipt| r.entries.iter().find(|e| e.path == path).cloned();
    let lost = || {
        Code::NotFound
            .err(format!(
                "没有找到 {} 接受以前的内容：以后的备份和现在的内容都和当时的记录对不上，没有撤回，文件没有动",
                path.display()
            ))
            .details(serde_json::json!({ "path": path }))
    };
    let found = entry(from).ok_or_else(lost)?;
    if found.written {
        return writer.backed_up(&from.id, path);
    }
    if let Ok(Some(node)) = writer.baseline(&from.id, path) {
        return Ok(Some(node));
    }
    let since = receipts.iter().skip_while(|r| r.id != from.id).skip(1);
    let wrote = since.filter(|r| entry(r).is_some_and(|e| e.written));
    let backups = wrote.filter_map(|r| writer.backed_up(&r.id, path).ok());
    let all: Vec<_> = backups.chain([now]).collect();
    let same = |node: &&Option<NodeState>| node.as_ref().map(NodeState::sha256) == found.before;
    if let Some(node) = all.iter().find(same) {
        return Ok(node.clone());
    }
    let op = op.ok_or_else(lost)?;
    let mut regions = found.fragments.iter();
    let region = regions.find(|f| f.locator == op.locator());
    let sha256 = region.and_then(|f| f.sha256.clone()).ok_or_else(lost)?;
    let same = |node: &Option<NodeState>| {
        let there = transforms::fragment_sha256(op, node.as_ref());
        there.is_ok_and(|there| there.as_ref() == Some(&sha256))
    };
    all.into_iter().find(same).ok_or_else(lost)
}

/// Give `places` back to the agent: what stood there before the person had the library's version
/// written over it, from the backup of that write. What was edited since is not touched, so
/// nothing is given back then.
pub fn put_back(
    changes: &mut Changeset,
    places: &[(Place, FileOp)],
    owned: &Ownership,
    view: &MaterializeView<'_>,
    writer: &Writer,
) -> Result<()> {
    if places.is_empty() {
        return Ok(());
    }
    let receipts = writer.receipts()?;
    for (place, op) in places {
        let (path, at) = place;
        let from = over(&receipts, place).ok_or_else(|| {
            Code::NotFound.err(format!(
                "没有找到 {} 被换掉之前的备份，没有撤回",
                path.display()
            ))
        })?;
        let edited = |path: &Path| {
            Code::ExternalChange
                .err(format!(
                    "{} 在写入以后又被改过，没有撤回。先处理这处手改，再撤回一次",
                    path.display()
                ))
                .details(serde_json::json!({ "path": path, "next": transforms::BY_RECLAIM }))
        };
        let released = |path: &Path, at: &Option<String>| {
            let mut all = owned.get(path).cloned().unwrap_or_default();
            all.retain(|f| &f.locator != at);
            all.push(Fragment {
                locator: at.clone(),
                sources: Vec::new(),
                readers: Vec::new(),
                sha256: None,
                mode: None,
            });
            all
        };
        if at.is_some() {
            let now = view.current(op)?;
            let old = before(&receipts, from, path, Some(op), now, writer)?;
            let op = region(op, old.as_ref())?;
            let at_place = |c: &&mut FileChange| &c.path == path;
            let index = match changes.changes.iter_mut().position(|c| at_place(&c)) {
                Some(index) => index,
                None => {
                    let now = view.current(&op)?;
                    changes.changes.push(FileChange {
                        path: path.clone(),
                        before: now.clone(),
                        after: now,
                        fragments: owned.get(path).cloned().unwrap_or_default(),
                    });
                    changes.changes.len() - 1
                }
            };
            let change = &mut changes.changes[index];
            let now = transforms::fragment_sha256(&op, change.before.as_ref())?;
            let recorded = owned.get(path).into_iter().flatten();
            let mut recorded = recorded.filter(|f| &f.locator == at);
            if !recorded.any(|f| f.sha256 == now) {
                return Err(edited(path));
            }
            // The file is as that write left it and holds nothing else of the library's: all of
            // it goes back, with the layout and the comments the agent had in the region.
            let wrote = from.entries.iter().find(|e| &e.path == path);
            let wrote = wrote.and_then(|e| e.after.clone());
            let mut others = (owned.get(path).into_iter().flatten()).chain(&change.fragments);
            let whole = change.before.as_ref().map(NodeState::sha256) == wrote
                && !others.any(|f| &f.locator != at && f.sha256.is_some());
            change.after = match whole {
                true => old,
                false => view.apply(&op, change.after.as_ref())?,
            };
            change.fragments.retain(|f| &f.locator != at);
            let of_this = |f: &Fragment| &f.locator == at;
            (change.fragments).extend(released(path, at).into_iter().filter(of_this));
            continue;
        }
        let mut now = BTreeMap::new();
        if let Some(node) = view.node(path)? {
            now.extend(below(view, path)?);
            now.insert(path.clone(), node);
        }
        for (path, node) in &now {
            if !swap::untouched(owned, path, node) && !swap::litter(path, node) {
                return Err(edited(path));
            }
        }
        let mut then = BTreeMap::new();
        for entry in &from.entries {
            if entry.path.starts_with(path) && entry.before.is_some() {
                let there = now.get(&entry.path).cloned();
                let old = before(&receipts, from, &entry.path, None, there, writer)?;
                then.insert(entry.path.clone(), old);
            }
        }
        changes.changes.retain(|c| !c.path.starts_with(path));
        let all: BTreeSet<_> = now.keys().chain(then.keys()).cloned().collect();
        for path in all {
            let before = now.remove(&path);
            let mut after = then.remove(&path).flatten();
            // The writer checks a swap by the permissions the directory has.
            if let (Some(NodeState::Symlink { .. }), Some(NodeState::Dir)) = (&before, &after) {
                after = Some(NodeState::DirMode { mode: 0o755 });
            }
            changes.changes.push(FileChange {
                fragments: released(&path, &None),
                path,
                before,
                after,
            });
        }
    }
    Ok(())
}

/// `op` with the region as it is in `node`.
fn region(op: &FileOp, node: Option<&NodeState>) -> Result<FileOp> {
    let text = match node {
        Some(NodeState::File { content, .. }) => std::str::from_utf8(content).ok(),
        _ => None,
    };
    let mut op = op.clone();
    match &mut op {
        FileOp::MarkedBlock {
            start, end, body, ..
        } => {
            *body = match text {
                Some(text) => transforms::marked::extract(text, start, end)?,
                None => None,
            }
        }
        FileOp::StructKey {
            format,
            pointer,
            value,
            ..
        } => {
            *value = match text {
                Some(text) => transforms::structured::extract(*format, text, pointer)?,
                None => None,
            }
        }
        _ => {}
    }
    Ok(op)
}
