//! Native drift is a read-only comparison. D1 supplies the complete set of reviewed
//! targets, calls prepare for an explicit choice, then obtains a local Confirmation.
//! Resolve again under the transaction lock before apply. C4 owns worktree advancement.
//! A successful source commit does not by itself approve a native deployment.
mod connection;
pub mod left;
mod reclaim;
mod skills;
#[cfg(all(test, unix))]
mod tests;

use super::{
    adapter::{
        host::{AdapterHost, AdapterStatus, HostView},
        manifest::on_demand_head,
        planner::retire::{by_hand, package, removal},
        transforms::{self, marked, swap::whole},
    },
    contract::{
        api::{FileSummary, KeptPackage},
        *,
    },
    diff::{Differ, Shown, SourceDiff},
    effective::{held::read_node, Item},
    effects::{note_effects, Slot},
    git::publish::Staging,
    secrets::sealed::{Confidential, Reach},
    sync::{graded, item_effects, joined},
    writer::{check_permissions, Writer},
};
use crate::Result;
pub(crate) use connection::digest as connection_digest;
use serde::Serialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Clean,
    Update,
    /// The library no longer renders this here: the next confirmed apply takes it away.
    Remove,
    /// The library no longer renders this here, and it stays: the person takes it away.
    Kept,
    Edited,
    Conflict,
    /// Both changes produced the same bytes. Only ownership may need updating.
    Converged,
    Deleted,
    PendingReview,
    Blocked,
}

fn compare(base: &Option<String>, current: &Option<String>, desired: &Option<String>) -> Status {
    if current == base {
        if desired == base {
            Status::Clean
        } else {
            Status::Update
        }
    } else if current.is_none() {
        Status::Deleted
    } else if current == desired {
        Status::Converged
    } else if desired == base {
        Status::Edited
    } else {
        Status::Conflict
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Reclaim,
    Restore,
    Unmanage,
}

/// A local address, never a repository path. A path by itself cannot select a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Region {
    pub target: String,
    pub path: PathBuf,
    pub locator: Option<String>,
}

/// Only digests and provenance cross the service boundary. In particular, never
/// serialize OwnedRegion.text or FileChange.before, even for failed comparisons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Review {
    pub region: Region,
    pub status: Status,
    pub base: Option<String>,
    pub current: Option<String>,
    pub desired: Option<String>,
    pub candidates: Vec<FragmentSource>,
    pub other_targets: Vec<String>,
    pub actions: Vec<Action>,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub review: Review,
    pub action: Action,
    pub binding: ConfirmationBinding,
    pub effects: Effects,
    pub summary: Vec<String>,
}

/// [`Preview`] with what it would write and what the hand edit was, as `v2::diff` shows them.
#[derive(Debug, Serialize)]
pub struct Shows {
    pub preview: Preview,
    pub native: Vec<FileSummary>,
    /// Library files a reclaim would commit.
    pub source: Vec<SourceDiff>,
    /// From what Continuo last wrote in this fragment to what is there now.
    pub edit: Shown,
}

#[derive(Debug, Serialize)]
pub struct Resolution {
    pub commit: Option<String>,
    pub receipt: Option<Receipt>,
}

/// Instances and targets come from the host and reviewed library, never request JSON.
/// Use the effective reader set, including other profiles sharing a physical resource.
pub struct Drift<'a> {
    pub host: &'a AdapterHost,
    pub writer: &'a Writer,
    pub staging: &'a Staging,
    pub targets: &'a [(Instance, ResolvedTarget)],
    pub lock: &'a TxLock,
    /// What was read of the receipts already, by somebody who only looks at several landings
    /// under this one lock. Whoever writes leaves it out: then each question reads them again.
    pub records: Option<&'a Records>,
}

/// Receipts needed to reconstruct current ownership and detachments.
pub struct Records {
    pub receipts: Vec<Receipt>,
    pub owned: Ownership,
    latest: BTreeMap<PathBuf, Receipt>,
}

impl Records {
    pub fn read(writer: &Writer, lock: &TxLock) -> Result<Self> {
        let receipts = writer.current_receipts(Some(lock), None)?;
        Ok(Self {
            owned: Writer::owned(receipts.iter().cloned()),
            latest: latest(receipts.iter().cloned()),
            receipts,
        })
    }
}

// Same order and path replacement semantics as Writer::ownership, including
// ownership-only and rollback receipts. Never resurrect an older fragment.
fn latest(receipts: impl IntoIterator<Item = Receipt>) -> BTreeMap<PathBuf, Receipt> {
    let mut latest = BTreeMap::new();
    for mut receipt in receipts {
        for entry in std::mem::take(&mut receipt.entries) {
            latest.insert(
                entry.path.clone(),
                Receipt {
                    entries: vec![entry],
                    ..receipt.clone()
                },
            );
        }
    }
    latest
}

// These internal values can contain unfiltered bytes. No Debug or Serialize.
struct Snapshot {
    review: Review,
    /// Why it is blocked, when the person can do something about it.
    obstacle: Option<crate::Error>,
    change: Option<FileChange>,
    effects: Effects,
    /// What the library's text of a copied skill file does ([`skills::written`]).
    written: Effects,
    candidate: Option<Candidate>,
    reclaim_warning: Option<String>,
}

enum Candidate {
    Note(reclaim::Edit),
    Connection(connection::Edit),
    Copy(RepoFileChange),
    Converged,
}

struct Prepared {
    preview: Preview,
    native: Changeset,
    source: Option<RepoChangeset>,
}

/// Of everything a landing renders, what writing `op` does: the effects of its entries, at its
/// place. A directory is made without what it holds.
fn effects_at(rendered: Effects, op: &PlanOp) -> Effects {
    let at = op.op.path();
    let alone = matches!(op.op, FileOp::Dir { .. });
    Effects(
        rendered
            .0
            .into_iter()
            .filter(|e| {
                let here = e.path.as_deref().is_none_or(|p| {
                    let p = Path::new(p);
                    at.starts_with(p) || !alone && p.starts_with(at)
                });
                let its = match &e.entry {
                    Some(id) => op.sources.iter().any(|s| &s.id == id),
                    None => e.path.is_some() || e.kind == EffectKind::Unknown,
                };
                here && its
            })
            .collect(),
    )
}

/// Of everything a landing renders, what the entry `id` does. An effect nobody can judge stays.
fn effects_of(rendered: Effects, id: &str) -> Effects {
    let its = |e: &Effect| match &e.entry {
        Some(entry) => entry == id,
        None => e.kind == EffectKind::Unknown,
    };
    Effects(rendered.0.into_iter().filter(its).collect())
}

/// What a person took out of Continuo's hands on this machine, with its last record.
pub(crate) fn unmanaged(receipts: &[Receipt]) -> BTreeMap<(PathBuf, Option<String>), Fragment> {
    let mut detached = BTreeMap::new();
    let mut previous: BTreeMap<&PathBuf, &[Fragment]> = BTreeMap::new();
    for receipt in receipts {
        // Giving a write back is not opting out: what it no longer owns was not owned before.
        let detaches = receipt.reverts.is_none();
        for entry in &receipt.entries {
            let now = &entry.fragments;
            if !entry.written && detaches {
                for old in previous.get(&entry.path).copied().unwrap_or_default() {
                    if old.sha256.is_some() && !now.iter().any(|f| f.locator == old.locator) {
                        detached.insert((entry.path.clone(), old.locator.clone()), old.clone());
                    }
                }
            }
            for f in now {
                detached.remove(&(entry.path.clone(), f.locator.clone()));
            }
            previous.insert(&entry.path, now);
        }
    }
    detached
}

fn stale() -> crate::Error {
    Code::PlanChanged.err("the managed fragment or its inputs changed; preview again")
}

impl Drift<'_> {
    fn target(&self, id: &str) -> Result<&(Instance, ResolvedTarget)> {
        let mut found = self.targets.iter().filter(|(_, t)| t.id == id);
        let pair = found
            .next()
            .ok_or_else(|| Code::NotFound.err("unknown target"))?;
        if found.next().is_some()
            || pair.0.agent != pair.1.agent
            || pair.0.native_profile != pair.1.native_profile
        {
            return Err(Code::Blocked.err("ambiguous target or mismatched instance"));
        }
        Ok(pair)
    }

    /// All receipts, oldest first.
    pub fn receipts(&self) -> Result<Cow<'_, [Receipt]>> {
        Ok(match self.records {
            Some(read) => Cow::Borrowed(&read.receipts[..]),
            None => Cow::Owned(self.writer.receipts()?),
        })
    }

    pub fn ownership(&self) -> Result<Cow<'_, Ownership>> {
        Ok(match self.records {
            Some(read) => Cow::Borrowed(&read.owned),
            None => Cow::Owned(self.writer.ownership()?),
        })
    }

    fn latest(&self) -> Result<Cow<'_, BTreeMap<PathBuf, Receipt>>> {
        Ok(match self.records {
            Some(read) => Cow::Borrowed(&read.latest),
            None => Cow::Owned(latest(self.writer.receipts()?)),
        })
    }

    /// D1 calls this before handing a freshly rendered plan to the planner.
    /// A zero-write removal of ownership is an explicit local opt-out. It survives
    /// even a missing native file, until rollback or a new approved takeover.
    pub fn exclude_unmanaged(&self, plan: &mut Plan, copies: &mut [ResolvedSkill]) -> Result<()> {
        let detached = unmanaged(&self.receipts()?);
        let detached: BTreeSet<_> = detached.into_keys().collect();
        // The planner expands copy directories after render, using its own
        // copy of the approved file list. Filter those child operations too.
        for op in &plan.ops {
            if let FileOp::Dir { path } = &op.op {
                for skill in copies.iter_mut().filter(|s| {
                    s.install == SkillInstall::Copy
                        && op
                            .sources
                            .iter()
                            .any(|src| src.kind == EntryKind::Skill && src.id == s.id)
                }) {
                    skill
                        .files
                        .retain(|file| !detached.contains(&(path.join(&file.path), None)));
                }
            }
        }
        plan.ops
            .retain(|p| !detached.contains(&(p.op.path().to_owned(), p.op.locator())));
        Ok(())
    }

    pub fn inspect(&self, target: &str) -> Result<Vec<Review>> {
        let (instance, _) = self.target(target)?;
        let latest = self.latest()?;
        let now = self.host.scope(instance).map(|s| s.write);
        let now = now.unwrap_or_default();
        let owned = || (latest.iter()).map(|(p, r)| (p, r.entries[0].fragments.as_slice()));
        let mut rows = Vec::new();
        for (path, receipt) in latest.iter() {
            for fragment in &receipt.entries[0].fragments {
                if fragment.sha256.is_none() || !fragment.readers.iter().any(|r| r == target) {
                    continue;
                }
                // The file is judged under the name it has now.
                if left::respelled(owned(), &now, path).is_some() {
                    continue;
                }
                let region = Region {
                    target: target.into(),
                    path: path.clone(),
                    locator: fragment.locator.clone(),
                };
                let row = self.snapshot(&region, &latest)?;
                rows.push(row.review);
            }
        }
        Ok(rows)
    }

    /// Skills `target` no longer has whose folder will stay as a whole, because something in it
    /// is not as Continuo wrote it. In `reviews` (one target's) the rest of these folders then
    /// stays too.
    pub fn kept_packages(&self, target: &str, reviews: &mut [Review]) -> Result<Vec<KeptPackage>> {
        let leaves = |r: &Review| {
            r.status == Status::Remove && r.region.locator.is_none() && r.current.is_some()
        };
        if !reviews.iter().any(leaves) {
            return Ok(Vec::new());
        }
        let (instance, _) = self.target(target)?;
        let scope = self.host.scope(instance)?;
        let view = HostView::open_each(&scope.write, &scope.fields)?;
        let owned = self.ownership()?;
        let mut out = Vec::new();
        for r in reviews.iter().filter(|r| leaves(r)) {
            let Some(f) = whole(&owned, &r.region.path) else {
                continue;
            };
            // Another landing that still has the skill keeps it anyway.
            if self.alone(&f.readers, &r.region) {
                let targets = f.readers.clone();
                let kept = package(&view.materializer(), &owned, &r.region.path, targets);
                // One that cannot be read says nothing about the others.
                out.extend(kept.unwrap_or_default());
            }
        }
        for r in reviews.iter_mut().filter(|r| leaves(r)) {
            if out.iter().any(|p| r.region.path.starts_with(&p.path)) {
                r.status = Status::Kept;
            }
        }
        Ok(out)
    }

    /// What the person has to change in the file before anything can be written to a blocked
    /// region.
    pub fn obstacle(&self, review: &Review) -> Result<Option<crate::Error>> {
        if review.status != Status::Blocked {
            return Ok(None);
        }
        Ok(self.snapshot(&review.region, &*self.latest()?)?.obstacle)
    }

    /// No other of `readers` renders this region any more.
    fn alone(&self, readers: &[String], region: &Region) -> bool {
        let mut others = readers.iter().filter(|id| *id != &region.target);
        others.all(|id| {
            self.target(id).is_ok_and(|(i, t)| {
                self.host.render(i, t).is_ok_and(|r| {
                    !r.plan.blocked()
                        && skills::operation(&r.plan, t, region, self.lock.guard())
                            .is_ok_and(|op| op.is_none())
                })
            })
        })
    }

    fn impacts(
        &self,
        region: &Region,
        candidates: &[FragmentSource],
        latest: &BTreeMap<PathBuf, Receipt>,
    ) -> Vec<String> {
        let mut readers = BTreeSet::new();
        for receipt in latest.values() {
            for f in &receipt.entries[0].fragments {
                if f.sha256.is_some()
                    && f.sources
                        .iter()
                        .any(|s| candidates.iter().any(|c| c.kind == s.kind && c.id == s.id))
                {
                    readers.extend(f.readers.iter().cloned());
                }
            }
        }
        for (_, t) in self.targets {
            if candidates.iter().any(|s| match s.kind {
                EntryKind::Note => {
                    t.always.iter().any(|n| n.id == s.id)
                        || t.on_demand.iter().any(|n| n.id == s.id)
                }
                EntryKind::Skill => t.skills.iter().any(|n| n.id == s.id),
                EntryKind::Mcp => t.mcp.iter().any(|n| n.id == s.id),
                _ => false,
            }) {
                readers.insert(t.id.clone());
            }
        }
        readers.remove(&region.target);
        readers.into_iter().collect()
    }

    fn snapshot(&self, region: &Region, latest: &BTreeMap<PathBuf, Receipt>) -> Result<Snapshot> {
        let mut receipt = latest.get(&region.path).ok_or_else(stale)?.clone();
        receipt.entries[0].fragments.retain(|f| {
            f.locator == region.locator && f.sha256.is_some() && f.readers.contains(&region.target)
        });
        let [fragment] = receipt.entries[0].fragments.as_slice() else {
            return Err(stale());
        };
        let mut snapshot = Snapshot {
            review: Review {
                region: region.clone(),
                status: Status::Blocked,
                base: fragment.sha256.clone(),
                current: None,
                desired: None,
                candidates: fragment.sources.clone(),
                other_targets: vec![],
                actions: vec![],
            },
            obstacle: None,
            change: None,
            effects: Effects::none(),
            written: Effects::none(),
            candidate: None,
            reclaim_warning: None,
        };
        // Fail closed per fragment. A malformed or credential-bearing file does
        // not hide other targets, and adapter errors never carry native text out.
        if let Err(e) = self.compare_region(&receipt, &mut snapshot) {
            snapshot.review.status = Status::Blocked;
            snapshot.review.actions.clear();
            snapshot.obstacle = Some(e).filter(transforms::in_their_hands);
        }
        snapshot.review.other_targets = self.impacts(region, &snapshot.review.candidates, latest);
        Ok(snapshot)
    }

    fn compare_region(&self, receipt: &Receipt, snapshot: &mut Snapshot) -> Result<()> {
        let row = &mut snapshot.review;
        let region = &row.region;
        let (instance, target) = self.target(&region.target)?;
        let AdapterStatus::Available(adapter) = self.host.resolve(&target.agent) else {
            return Err(stale());
        };
        self.lock.guard().verify_node(&region.path)?;
        let rendered = self.host.render(instance, target)?;
        let view = HostView::open_each(&rendered.scope.read, &rendered.scope.fields)?;
        if region.locator.is_some()
            && view
                .stat(&region.path)?
                .is_some_and(|s| s.kind != NodeKind::File)
        {
            return Err(stale());
        }
        let mut state = adapter.read_owned(&rendered.instance, &view, receipt)?;
        let [owned] = state.regions.as_mut_slice() else {
            return Err(stale());
        };
        if owned.path != region.path
            || owned.locator != region.locator
            || owned.recorded != row.base
        {
            return Err(stale());
        }
        row.current = owned.current.clone();
        let mut plan = rendered.plan;
        if plan.blocked() {
            return Err(stale());
        }
        let fragment = &receipt.entries[0].fragments[0];
        let op = skills::operation(&plan, target, region, self.lock.guard())?;
        let Some(op) = op else {
            return self.compare_retired(plan, &rendered.scope, receipt, snapshot, owned);
        };
        if skills::pending(&op, target, self.lock.guard()) {
            row.status = Status::PendingReview;
            return Ok(());
        }
        let original = std::mem::replace(&mut plan.ops, vec![op.clone()]);
        let write_view = HostView::open_each(&rendered.scope.write, &rendered.scope.fields)?;
        let mut changes =
            transforms::changeset(&plan, &rendered.scope.write, write_view.materializer())?;
        let mut change = changes.changes.pop().ok_or_else(stale)?;
        plan.ops = original;
        let actual = transforms::fragment_sha256(&op.op, change.before.as_ref())?;
        row.desired = change.fragments[0].sha256.clone();
        if actual.is_some()
            && actual == row.base
            && change
                .before
                .as_ref()
                .and_then(crate::v2::contract::NodeState::mode)
                == Some(0o600)
            && fragment.sources.iter().any(|s| s.kind == EntryKind::Mcp)
        {
            let live = crate::v2::effective::Ledger::load(self.lock.paths(), self.writer)?.ledger;
            if crate::v2::secrets::grants::installed(&live, &region.target, &op, &actual)? {
                row.current = actual.clone();
                row.desired = actual;
                row.status = Status::Clean;
                return Ok(());
            }
        }
        // Compare masked settings and screened variable names privately,
        // retaining the projection and credential checks.
        if actual != row.current
            && view.needs_private_comparison(&region.path, region.locator.as_deref())
        {
            self.compare_connection(&op.op, fragment, &rendered.scope, &change, owned)?;
            row.current = owned.current.clone();
        }
        // A filtered value can omit credentials or native-only fields. Never
        // replace such a subtree with a projection or write handles as plaintext.
        if actual != row.current {
            return Err(stale());
        }
        row.status = compare(&row.base, &row.current, &row.desired);
        if matches!(row.status, Status::Clean | Status::Update) {
            return Ok(());
        }
        change.fragments[0].readers.clone_from(&fragment.readers);
        snapshot.candidate = if row.status == Status::Converged {
            Some(Candidate::Converged)
        } else if let Some(edit) = reclaim::identify(fragment, &op, target, owned, &change) {
            row.candidates.retain(|s| s.id == edit.id);
            Some(Candidate::Note(edit))
        } else if let Some(edit) = connection::identify(
            fragment,
            &op,
            target,
            owned,
            &adapter,
            &rendered.instance,
            &mut snapshot.reclaim_warning,
        ) {
            Some(Candidate::Connection(edit))
        } else {
            skills::copy_change(&plan, fragment, target, &change).map(Candidate::Copy)
        };
        // An edit that no single source explains is never claimed for one of them; the whole
        // fragment can still be restored.
        if snapshot.candidate.is_some() {
            row.actions.push(Action::Reclaim);
        }
        // Do not let one reader choose a different desired value for a shared path.
        let agrees = fragment.readers.iter().all(|id| {
            id == &region.target
                || self.target(id).is_ok_and(|(i, t)| {
                    self.host.render(i, t).is_ok_and(|r| {
                        !r.plan.blocked()
                            && skills::operation(&r.plan, t, region, self.lock.guard())
                                .is_ok_and(|p| p.as_ref() == Some(&op))
                    })
                })
        });
        if !agrees {
            row.actions.clear();
            row.status = Status::Blocked;
            return Ok(());
        }
        if row.status != Status::Converged && row.desired.is_some() && rendered.secrets.is_empty() {
            row.actions.push(Action::Restore);
        }
        row.actions.push(Action::Unmanage);
        snapshot.change = Some(change);
        snapshot.effects = effects_at(plan.effects, &op);
        snapshot.written = skills::written(&plan.ops, &op)?;
        Ok(())
    }

    /// A recorded region the target no longer renders. Nothing here deletes it: the next apply
    /// does, when it still is what Continuo wrote. A region edited by hand waits for the
    /// person, who removes it (`Restore`: the library has nothing here) or keeps it as their
    /// own (`Unmanage`).
    fn compare_retired(
        &self,
        mut plan: Plan,
        scope: &InstanceScope,
        receipt: &Receipt,
        snapshot: &mut Snapshot,
        owned: &mut OwnedRegion,
    ) -> Result<()> {
        let row = &mut snapshot.review;
        let region = &row.region;
        if row.current.is_none() || row.current == row.base && region.locator.is_none() {
            row.status = Status::Remove;
            return Ok(());
        }
        let fragment = &receipt.entries[0].fragments[0];
        let op =
            removal(&region.path, region.locator.as_deref(), &scope.fields).ok_or_else(stale)?;
        plan.ops = vec![op.clone().into()];
        let view = HostView::open_each(&scope.write, &scope.fields)?;
        // What this file does not let go of alone can still be left to the person.
        let mut removes = true;
        let mut change = match transforms::changeset(&plan, &scope.write, view.materializer()) {
            Ok(mut changes) => changes.changes.pop().ok_or_else(stale)?,
            Err(e) if by_hand(&op, &e) => {
                removes = false;
                let now = view.materializer().current(&op)?;
                FileChange {
                    path: region.path.clone(),
                    before: now.clone(),
                    after: now,
                    fragments: vec![fragment.clone()],
                }
            }
            Err(e) => return Err(e),
        };
        if row.current != row.base && crate::v2::secrets::grants::server(fragment).is_some() {
            self.compare_connection(&op, fragment, scope, &change, owned)?;
            row.current = owned.current.clone();
        }
        if row.current == row.base {
            row.status = if removes {
                Status::Remove
            } else {
                Status::Kept
            };
            return Ok(());
        }
        row.status = Status::Edited;
        change.fragments[0].readers.clone_from(&fragment.readers);
        // Another landing that still renders it decides from its own side.
        if self.alone(&fragment.readers, region) {
            if removes {
                row.actions.push(Action::Restore);
            }
            row.actions.push(Action::Unmanage);
            snapshot.change = Some(change);
        }
        Ok(())
    }

    /// Service must require local confirmation even for plain text. A request's
    /// action selects the preview, it does not authorize the change.
    pub fn prepare(&self, review: &Review, action: Action) -> Result<Preview> {
        Ok(self.build(review, action)?.preview)
    }

    /// [`Self::prepare`] with its diffs, for a person to read before choosing.
    pub fn show(&self, review: &Review, action: Action, differ: &Differ) -> Result<Shows> {
        let Prepared {
            preview,
            native,
            source,
        } = self.build(review, action)?;
        let region = &preview.review.region;
        // The recorded digest of an edited fragment is the one before the edit; compared with
        // it, restoring a key would look like no change.
        let mut owned = self.writer.ownership()?;
        for f in owned.get_mut(&region.path).into_iter().flatten() {
            if f.locator == region.locator {
                f.sha256.clone_from(&preview.review.current);
            }
        }
        let mut changed = Vec::new();
        if let Some(repo) = &source {
            for c in &repo.changes {
                let before = match (&c.before, &repo.parent) {
                    (Some(_), Some(parent)) => self.staging.show(parent, &c.path)?,
                    _ => None,
                }
                .unwrap_or_default();
                let after = c.after.as_ref().map_or(&[][..], |b| &b.content);
                changed.push(differ.source(&preview.review.candidates, &c.path, &before, after));
            }
        }
        Ok(Shows {
            native: differ.files(&native, &owned),
            source: changed,
            edit: self.edit(&preview.review, differ)?,
            preview,
        })
    }

    /// What the hand edit of a fragment was, whatever can be done about it.
    pub fn edit(&self, review: &Review, differ: &Differ) -> Result<Shown> {
        let region = &review.region;
        let written = match self.latest()?.get(&region.path) {
            Some(receipt) => self.writer.baseline(&receipt.id, &region.path)?,
            None => None,
        };
        // Without a stored copy of a file that was written there is nothing to compare with.
        if written.is_none() && review.base.is_some() {
            return Ok(Shown::default());
        }
        // Every entry of the fragment: the edit may be attributed to one of them, but the text
        // around it belongs to the others.
        let from: Vec<_> = (self.writer.ownership()?.remove(&region.path).into_iter())
            .flatten()
            .filter(|f| f.locator == region.locator)
            .flat_map(|f| f.sources)
            .collect();
        self.lock.guard().verify_node(&region.path)?;
        Ok(differ.fragment(
            &from,
            &region.path,
            region.locator.as_deref(),
            written.as_ref(),
            read_node(&region.path)?.as_ref(),
        ))
    }

    /// Entries `change` makes this landing read again without showing whose text it is: the skill
    /// behind a link, a note behind the line that says when to read it or installed as a skill.
    fn led_to(&self, region: &Region, change: &FileChange) -> Result<Effects> {
        let (_, target) = self.target(&region.target)?;
        let mut effects = Effects::none();
        if change.is_noop() {
            return Ok(effects);
        }
        if let Some(NodeState::Symlink { target: to }) = &change.after {
            for skill in target.skills.iter().filter(|s| s.source == *to) {
                let root = format!("{}/", skill.root.trim_end_matches('/'));
                let mut read = |_, path: &str| {
                    let file = path.strip_prefix(&root).unwrap_or(path);
                    Ok(match read_node(&to.join(file))? {
                        Some(NodeState::File { content, .. }) => Some(content),
                        _ => None,
                    })
                };
                let item = Item::Skill(skill.clone());
                let found = item_effects(Slot::Skill, &skill.id, None, Some(&item), &mut read)?;
                effects.extend(found);
            }
        }
        let text = |node: &Option<NodeState>| match node {
            Some(NodeState::File { content, .. }) => String::from_utf8_lossy(content).into_owned(),
            _ => String::new(),
        };
        let (now, then) = (text(&change.before), text(&change.after));
        for note in &target.on_demand {
            let head = on_demand_head(&note.id, &note.when);
            if let (None, Some(body)) = (&region.locator, then.strip_prefix(&head)) {
                // The file of the note itself: named like everywhere else.
                let mine = now.strip_prefix(&head).unwrap_or(&now);
                effects.extend(note_effects(&note.id, Some(mine), Some(body)));
            }
            let at = note.path.to_string_lossy();
            if then.contains(at.as_ref()) && !now.contains(at.as_ref()) {
                let item = Item::OnDemand(note.clone());
                let mut none = |_, _: &str| Ok(None);
                let slot = Slot::OnDemand;
                effects.extend(item_effects(slot, &note.id, None, Some(&item), &mut none)?);
            }
        }
        Ok(effects)
    }

    fn build(&self, review: &Review, action: Action) -> Result<Prepared> {
        let latest = self.latest()?;
        let region = &review.region;
        let snapshot = self.snapshot(region, &latest)?;
        if &snapshot.review != review {
            return Err(stale());
        }
        if !review.actions.contains(&action) {
            if let (Action::Reclaim, Some(warning)) = (action, snapshot.reclaim_warning) {
                return Err(Code::Blocked.err(warning));
            }
            return Err(Code::Blocked.err("this action is unavailable for this fragment"));
        }
        let mut change = snapshot.change.ok_or_else(stale)?;
        let mut effects = Effects::none();
        let mut source = None;
        let owned = self.writer.ownership()?;
        let mut fragments = owned.get(&region.path).ok_or_else(stale)?.clone();
        let idx = fragments
            .iter()
            .position(|f| f.locator == region.locator)
            .ok_or_else(stale)?;
        let mut replacement = change.fragments.remove(0);
        match action {
            Action::Unmanage => {
                change.after.clone_from(&change.before);
                fragments.remove(idx);
                // Only the record goes: to call it a deletion would announce what never happens.
                effects.push(
                    EffectKind::LayoutChange,
                    Some(region.path.display().to_string()),
                    "Continuo 以后不写这一处，文件里现有的内容不动",
                );
            }
            Action::Restore => {
                effects = snapshot.effects;
                // The adapter knows what the text says, not what the file has of it already.
                // `graded` and `led_to` compare the two and name what comes back.
                let (_, target) = self.target(&region.target)?;
                let note = target.on_demand.iter().any(|n| n.path == region.path);
                if note || region.locator.as_deref() == Some(marked::START) {
                    let text = [EffectKind::DynamicCommand, EffectKind::ExternalReference];
                    let whole = |e: &Effect| e.entry.is_some() && text.contains(&e.kind);
                    effects.0.retain(|e| !whole(e));
                }
                effects.extend(snapshot.written);
                fragments[idx] = replacement;
            }
            Action::Reclaim => {
                change.after.clone_from(&change.before);
                // Keep the active baseline intact until C4 approves deployment.
                match snapshot.candidate.ok_or_else(stale)? {
                    Candidate::Note(edit) => {
                        let (repo, rendered) = self.reclaim(region, &edit, &change)?;
                        effects = rendered;
                        source = Some(repo);
                    }
                    Candidate::Connection(edit) => {
                        let (repo, rendered) = self.reclaim_connection(region, edit)?;
                        effects = rendered;
                        source = Some(repo);
                    }
                    Candidate::Copy(file) => {
                        effects = snapshot.effects;
                        source = Some(self.reclaim_copy(file, &snapshot.written, &mut effects)?);
                    }
                    Candidate::Converged => {
                        effects = snapshot.effects;
                        effects.extend(snapshot.written);
                        // Equal renderings need only an ownership receipt.
                        replacement.sha256.clone_from(&review.current);
                        fragments[idx] = replacement;
                    }
                }
            }
        }
        change.fragments = fragments;
        let mut native = Changeset {
            changes: vec![change],
            reverts: None,
            links: Vec::new(),
        };
        // A restored file is written like any other apply: private when it holds encrypted text.
        let confidential = Confidential::load(self.staging);
        let tightened = confidential.tighten(&mut native, &owned, Reach::Written);
        native.links = (self.host).links([&self.target(&region.target)?.0], &native)?;
        native.changes.iter().try_for_each(check_permissions)?;
        let mut rest = transforms::derive_effects(&native, &owned);
        if action != Action::Unmanage {
            rest.extend(transforms::fragment_effects(&native, &owned));
        }
        let effects = match action {
            // What the hand edit took out comes back.
            Action::Restore => {
                let entries = self.led_to(region, &native.changes[0])?;
                effects.extend(rest);
                graded(&native, &owned, entries, effects, &confidential)?
            }
            _ => {
                let mut effects = joined(effects, rest);
                confidential.screen(&mut effects);
                effects
            }
        };
        let mut scope = review.other_targets.clone();
        scope.push(region.target.clone());
        scope.push(region.path.display().to_string());
        let binding = ConfirmationBinding::new(
            "local.reclaim",
            scope,
            digest_json(&(review, self.staging.head()?, &owned))?,
            digest_json(&self.targets)?,
            digest_json(&(action, &native, &source, &effects))?,
        );
        let mut summary = vec![
            match action {
                Action::Reclaim => "把你在 agent 文件里手改的内容收回知识库",
                Action::Restore => "丢掉 agent 文件里手改的内容，写回知识库的版本",
                Action::Unmanage => "以后不再管 agent 文件里的这一处，现有内容留着",
            }
            .to_owned(),
            match region.locator.as_deref() {
                Some(at) => format!(
                    "落点 {}，{} 里的「{at}」",
                    region.target,
                    region.path.display()
                ),
                None => format!("落点 {}，整个 {}", region.target, region.path.display()),
            },
        ];
        if !review.candidates.is_empty() {
            let ids: Vec<&str> = review.candidates.iter().map(|s| s.id.as_str()).collect();
            summary.push(format!("内容来自知识库里的：{}", ids.join("、")));
        }
        if !review.other_targets.is_empty() {
            summary.push(format!(
                "同一处还有这些落点在用：{}",
                review.other_targets.join("、")
            ));
        }
        summary.extend(tightened);
        Ok(Prepared {
            preview: Preview {
                review: review.clone(),
                action,
                binding,
                effects,
                summary,
            },
            native,
            source,
        })
    }

    /// Recreate the exact approved operation. The service must re-resolve fresh
    /// reviewed targets under the lock; neither old snapshots nor paths grant access.
    ///
    /// `live` is the active worktree the targets were resolved from. A source commit on a
    /// recognized parent is recorded as reviewed with it (`Staging::commit_confirmed`), so
    /// the confirmed reclaim is not mistaken for an unrecognized staging tip.
    pub fn apply(
        &self,
        review: &Review,
        action: Action,
        confirmation: &Confirmation,
        live: Option<&Path>,
    ) -> Result<Resolution> {
        let prepared = self.build(review, action)?;
        if prepared.preview.effects.tier() == Tier::Pause
            || confirmation.binding() != prepared.preview.binding.digest()?
        {
            return Err(Code::ConfirmationStale.err("the confirmed drift resolution changed"));
        }
        // In the commit case this is a zero-write verification of the exact native
        // before state. Source and deployment are deliberately separate transactions.
        let receipt = self.writer.apply(self.lock, &prepared.native)?;
        let commit = prepared
            .source
            .as_ref()
            .map(|c| match live {
                Some(worktree) => self.staging.commit_confirmed(self.lock, c, worktree),
                None => self.staging.commit(self.lock, c),
            })
            .transpose()?;
        Ok(Resolution { receipt, commit })
    }
}
