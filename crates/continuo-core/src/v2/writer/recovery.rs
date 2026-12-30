//! What an interrupted transaction left on disk, and taking it back.
//!
//! Every node of the journal is judged by its bytes: as before the write, as after it, between
//! the two halves of a swap, or changed by somebody else. One this transaction certainly has not
//! written ([`super::progress`]) stays as somebody made it. [`Writer::recover`] finishes or undoes
//! the whole when nothing else was changed. When something was, the person decides, and then
//! [`Writer::recover_keeping`] takes back what this transaction wrote and leaves the rest.
use super::{
    execution_order, is_dir, managed, nodes, others,
    progress::LEFT,
    same,
    state::{receipt_name, temp_path, Journal},
    verify, Places, Step, Writer, INTERRUPTED,
};
use crate::{
    v2::contract::{
        Changeset, Code, FileChange, NodeState, PathGuard, Receipt, Recovery, RecoveryReport,
        TxLock,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// The journal compared with the disk.
struct Survey {
    places: Places,
    /// Changed by somebody else, or in a directory that was moved: not known to the journal.
    unknown: Vec<PathBuf>,
    /// Nothing at or below these can be put back.
    closed: BTreeSet<PathBuf>,
    /// Every known node is as after the write.
    complete: bool,
    /// What is at each node that has to go back.
    undo: BTreeMap<usize, Option<NodeState>>,
    /// What somebody else made of a node this transaction certainly has not written: it stays,
    /// and keeps no other node from going back.
    alone: Vec<usize>,
    /// Whether the record says how far the transaction got.
    recorded: bool,
    temps: Vec<(PathBuf, Left)>,
}

/// What an interrupted write left at the name of a temporary file.
enum Left {
    /// A node of the journal.
    Known(Option<NodeState>),
    /// Something nobody could open so far ([`nodes::unfinished`]), of at most this many bytes.
    Unfinished(usize),
}

/// How an interrupted transaction left one node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// Not written yet.
    Before,
    /// Written, or taken away for the node that was to come: recovery puts the earlier one back.
    Written,
    /// Changed by somebody else, or in something that was: recovery leaves it.
    Changed,
}

/// An interrupted transaction, read without changing anything.
#[derive(Debug, Clone, Default)]
pub struct Unfinished {
    /// ID of the receipt it would have left.
    pub id: String,
    /// The receipt it was taking back.
    pub reverts: Option<String>,
    /// The nodes it writes and those somebody changed, in plan order.
    pub nodes: Vec<(PathBuf, Found)>,
    /// Everything is written: recovery finishes it instead of taking it back.
    pub complete: bool,
    /// Changed by somebody else; recovery waits for the person unless this is empty.
    pub unknown: Vec<PathBuf>,
    /// Of `unknown`, the directories that are not the ones it was made in.
    pub moved: Vec<PathBuf>,
    /// What [`Writer::recover_keeping`] writes.
    pub back: Changeset,
    temps: BTreeSet<PathBuf>,
}

impl Unfinished {
    /// The files it has changed and not put back, or somebody else changed, and what it staged
    /// next to its nodes and did not take away.
    pub fn remains(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = (self.nodes.iter())
            .filter(|(_, found)| *found != Found::Before)
            .map(|(path, _)| path.clone())
            .collect();
        for path in self.unknown.iter().chain(&self.temps) {
            if !out.contains(path) {
                out.push(path.clone());
            }
        }
        out
    }

    /// What is at `path` once this was recovered; `None` when recovery does not write there.
    fn after(&self, path: &Path) -> Option<&Option<NodeState>> {
        let change = self.back.changes.iter().find(|c| c.path == path)?;
        Some(&change.after)
    }

    /// A node of `managed` as it will be once this was recovered, where `read` says what is on
    /// disk now.
    pub fn read(
        &self,
        managed: &BTreeSet<&Path>,
        path: &Path,
        read: impl FnOnce(&Path) -> Result<Option<NodeState>>,
    ) -> Result<Option<NodeState>> {
        if let Some(after) = self.after(path) {
            return Ok(after.clone());
        }
        let on_disk = |above: &Path| {
            std::fs::symlink_metadata(above)
                .ok()
                .map(|meta| meta.is_dir())
        };
        for above in path.ancestors().skip(1).filter(|p| managed.contains(p)) {
            // Below something that recovery puts there, nothing is on disk yet; below a link or
            // file that stays, nothing ever is.
            let there = match self.after(above) {
                Some(after) if is_dir(after) => on_disk(above) == Some(true),
                Some(_) => false,
                None => on_disk(above) != Some(false),
            };
            if !there {
                return Ok(None);
            }
        }
        read(path)
    }

    /// What directory `path` holds once this was recovered.
    pub fn children(&self, path: &Path) -> Result<BTreeSet<PathBuf>> {
        let mut out = BTreeSet::new();
        if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
            for entry in std::fs::read_dir(path)? {
                out.insert(entry?.path());
            }
        }
        out.retain(|child| !self.temps.contains(child));
        for change in &self.back.changes {
            if change.path.parent() == Some(path) {
                match change.after {
                    Some(_) => out.insert(change.path.clone()),
                    None => out.remove(&change.path),
                };
            }
        }
        Ok(out)
    }
}

impl Survey {
    /// Somebody else changed something the transaction is about.
    fn meddled(&self) -> bool {
        !self.unknown.is_empty() || !self.alone.is_empty()
    }

    /// Leave out what cannot be put back: below something somebody changed, and directories
    /// that hold something else by now, with everything in them.
    fn keep(&mut self, j: &Journal) -> Result<()> {
        loop {
            let closed = &self.closed;
            let stays = |path: &Path| closed.iter().any(|dir| path.starts_with(dir));
            self.undo.retain(|&i, _| !stays(&j.changes.changes[i].path));
            let held = self.occupied(j)?;
            if held.is_empty() {
                return Ok(());
            }
            self.closed.extend(held);
        }
    }

    /// Directories that have to go and hold something that does not. A new one that only
    /// somebody else's file is in, which stays, is left with it.
    fn occupied(&mut self, j: &Journal) -> Result<Vec<PathBuf>> {
        let path = |i: usize| j.changes.changes[i].path.as_path();
        let mut removing: BTreeSet<&Path> = (self.undo.keys())
            .filter(|&&i| j.changes.changes[i].before.is_none())
            .map(|&i| path(i))
            .collect();
        removing.extend(self.temps.iter().map(|(path, _)| path.as_path()));
        let mut held = Vec::new();
        // The deepest first: a directory that stays keeps the one it is in.
        for i in execution_order(&j.changes).into_iter().rev() {
            let c = &j.changes.changes[i];
            if !self.undo.get(&i).is_some_and(is_dir) || is_dir(&c.before) {
                continue;
            }
            let left = others(&c.path, &removing)?;
            if left.is_empty() {
                continue;
            }
            let stays = |left: &PathBuf| self.alone.iter().any(|&i| path(i) == left);
            if c.before.is_none() && left.iter().all(stays) {
                self.undo.remove(&i);
                removing.remove(c.path.as_path());
                self.alone.push(i);
            } else {
                held.push(c.path.clone());
            }
        }
        Ok(held)
    }
}

impl Writer {
    /// The one place that says what every recovery does with each node.
    fn survey(&self, guard: &PathGuard, j: &Journal) -> Result<Survey> {
        // Files under a directory that is not the one written in say nothing about it.
        let (places, displaced) = self.places(j)?;
        let mut unknown = displaced.clone();
        // Nor does what a landing read through a link that leads elsewhere by now.
        let away = j.changes.links.iter().filter(|l| !l.leads());
        unknown.extend(away.map(|l| l.link.clone()));
        let mut closed: BTreeSet<PathBuf> = displaced.iter().cloned().collect();
        let mut complete = true;
        let mut undo: BTreeMap<usize, Option<NodeState>> = BTreeMap::new();
        // What somebody else made of a node, and the nodes this transaction certainly did not
        // write: it never came to them, or the new one is still staged next to them.
        let mut theirs: BTreeMap<usize, Option<NodeState>> = BTreeMap::new();
        let progress = self.progress(j)?;
        let order = execution_order(&j.changes);
        let mut unwritten: BTreeSet<usize> = order.iter().copied().collect();
        unwritten.retain(|i| progress.untouched(*i));
        let mut alone: Vec<usize> = Vec::new();
        let mut temps = Vec::new();
        let managed = managed(&j.changes);
        for (i, c) in j.changes.changes.iter().enumerate() {
            if displaced.iter().any(|dir| c.path.starts_with(dir)) {
                continue;
            }
            // A link that appeared on the way freezes the batch like any unknown state.
            match self.validate_path(guard, &managed, &c.path) {
                Ok(()) => {}
                Err(e) if Code::OutOfScope.is(&e) => {
                    unknown.push(c.path.clone());
                    closed.insert(c.path.clone());
                    continue;
                }
                Err(e) => return Err(e),
            }
            match nodes::read_among(&managed, &c.path) {
                // Somebody else did the same.
                Ok(current) if unwritten.contains(&i) && same(&current, &c.after) => {
                    complete = false;
                    alone.push(i);
                }
                Ok(current) if same(&current, &c.after) => {
                    if !c.is_noop() {
                        undo.insert(i, current);
                    }
                }
                Ok(current) if same(&current, &c.before) => complete = false,
                // Between the two halves of a swap: the old node is gone, the new one not there.
                Ok(None) if c.swaps_kind() => {
                    complete = false;
                    undo.insert(i, None);
                }
                Ok(current) => {
                    complete = false;
                    theirs.insert(i, current);
                }
                Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                Err(_) => {
                    unknown.push(c.path.clone());
                    closed.insert(c.path.clone());
                }
            }
            if !c.is_noop() && !nodes::detached(&managed, &c.path) {
                let tmp = temp_path(j, i);
                if let Some(most) = size(&c.before).max(size(&c.after)) {
                    if nodes::unfinished(&tmp, most).unwrap_or(false) {
                        temps.push((tmp, Left::Unfinished(most)));
                        continue;
                    }
                }
                // One that cannot be read is as unknown as one with other bytes.
                match nodes::read(&tmp) {
                    Ok(None) => {}
                    Ok(node)
                        if same(&node, &c.before)
                            || same(&node, &c.after)
                            || partial(&node, &c.before)
                            || partial(&node, &c.after) =>
                    {
                        if same(&node, &c.after) {
                            unwritten.insert(i);
                        }
                        temps.push((tmp, Left::Known(node)))
                    }
                    _ => unknown.push(tmp),
                }
            }
        }
        for (i, current) in &theirs {
            let c = &j.changes.changes[*i];
            if left_alone(c, current, *i, &order, &undo, &unwritten) {
                alone.push(*i);
                // What was to come below stays away with it: nothing is below a file.
                if !is_dir(current) {
                    closed.insert(c.path.clone());
                }
                continue;
            }
            unknown.push(c.path.clone());
            // A directory with other permissions is still the one to write in.
            if !(is_dir(&c.before) && is_dir(current)) {
                closed.insert(c.path.clone());
            }
        }
        Ok(Survey {
            places,
            unknown,
            closed,
            complete,
            undo,
            alone,
            recorded: progress.known(),
            temps,
        })
    }

    /// The receipt of `j` is on disk: everything was written and read back, and only clearing
    /// the journal is missing. What a file holds now was put there afterwards.
    fn receipted(&self, j: &Journal) -> Result<bool> {
        let name = receipt_name(j.seq, &j.receipt.id);
        Ok(self.load::<Receipt>(&name)?.as_ref() == Some(&j.receipt))
    }

    /// Classify every node first. A single unknown state freezes the whole batch, unless it is in
    /// a file this transaction has certainly not written: that one stays as it is and the others
    /// go back. When some cannot, the rest still do, and the error (`journal_pending`) names them.
    pub fn recover(&self, lock: &TxLock) -> Result<RecoveryReport> {
        self.check_lock(lock)?;
        let Some(j) = self.journal()? else {
            return Ok(RecoveryReport {
                journal: None,
                action: Recovery::None,
                kept: Vec::new(),
            });
        };
        let mut survey = self.survey(lock.guard(), &j)?;
        if survey.meddled() && self.receipted(&j)? {
            self.verify_backups(lock, &j)?;
            self.finish(lock, &j, true)?;
            return Ok(RecoveryReport {
                journal: Some(j.receipt.id.clone()),
                action: Recovery::Completed {
                    receipt: j.receipt.id,
                },
                kept: Vec::new(),
            });
        }
        if !survey.complete {
            let held = survey.occupied(&j)?;
            survey.unknown.extend(held);
        }
        if !survey.unknown.is_empty() {
            return Ok(RecoveryReport {
                journal: Some(j.receipt.id),
                action: Recovery::Blocked {
                    paths: survey.unknown,
                },
                kept: Vec::new(),
            });
        }
        self.settle(lock, &j, survey)
    }

    /// Take back what the interrupted transaction wrote and leave everything somebody else
    /// changed, which is in `kept`. Only after the person said so: a node that is left holds
    /// neither the bytes before nor those after the write.
    pub fn recover_keeping(&self, lock: &TxLock) -> Result<RecoveryReport> {
        self.check_lock(lock)?;
        let Some(j) = self.journal()? else {
            return self.recover(lock);
        };
        let mut survey = self.survey(lock.guard(), &j)?;
        if survey.unknown.is_empty() || self.receipted(&j)? {
            let report = self.recover(lock)?;
            if !matches!(report.action, Recovery::Blocked { .. }) {
                return Ok(report);
            }
        }
        survey.complete = false;
        survey.keep(&j)?;
        self.settle(lock, &j, survey)
    }

    /// What an interrupted transaction left. Nothing is changed.
    pub fn unfinished(&self, guard: &PathGuard) -> Result<Option<Unfinished>> {
        let Some(j) = self.journal()? else {
            return Ok(None);
        };
        let mut survey = self.survey(guard, &j)?;
        let complete = match survey.meddled() {
            true => self.receipted(&j)?,
            false => survey.complete,
        };
        if !survey.complete {
            let held = survey.occupied(&j)?;
            survey.unknown.extend(held);
        }
        let mut out = Unfinished {
            id: j.receipt.id.clone(),
            reverts: j.receipt.reverts.clone(),
            complete,
            ..Unfinished::default()
        };
        if out.complete {
            let written = j.changes.effective();
            out.nodes = written.map(|c| (c.path.clone(), Found::Written)).collect();
            return Ok(Some(out));
        }
        out.unknown.clone_from(&survey.unknown);
        out.moved = self.places(&j)?.1;
        survey.keep(&j)?;
        let stays = left(&j, &survey);
        let nodes = j.changes.changes.iter().enumerate();
        let nodes = nodes.filter_map(|(i, c)| {
            let found = match survey.undo.contains_key(&i) {
                true => Found::Written,
                false if stays.contains(&c.path) => Found::Changed,
                false if c.is_noop() => return None,
                false => Found::Before,
            };
            Some((c.path.clone(), found))
        });
        out.nodes = nodes.collect();
        let back = survey.undo.iter().map(|(&i, current)| FileChange {
            path: j.changes.changes[i].path.clone(),
            before: current.clone(),
            after: j.changes.changes[i].before.clone(),
            fragments: Vec::new(),
        });
        out.back.changes = back.collect();
        out.temps = survey.temps.into_iter().map(|(path, _)| path).collect();
        Ok(Some(out))
    }

    /// The node at `path` before the interrupted transaction that has written it.
    pub(in crate::v2) fn before_interruption(
        &self,
        path: &Path,
    ) -> Result<Option<Option<NodeState>>> {
        let Some(j) = self.journal()? else {
            return Ok(None);
        };
        let change = j.changes.changes.into_iter().find(|c| c.path == path);
        let Some(change) = change else {
            return Ok(None);
        };
        Ok(same(&nodes::read(path)?, &change.after).then_some(change.before))
    }

    /// Finish the transaction, or undo what `survey` lists, and clear the journal.
    fn settle(&self, lock: &TxLock, j: &Journal, survey: Survey) -> Result<RecoveryReport> {
        let managed = managed(&j.changes);
        let kept = left(j, &survey);
        let Survey {
            places,
            closed,
            complete,
            undo,
            alone,
            recorded,
            temps,
            ..
        } = survey;
        self.checkpoint("recover", "verified")?;
        // Once what is staged is gone, the next recovery could not tell any more.
        for i in alone.iter().filter(|_| recorded) {
            self.note(LEFT, *i)?;
        }
        // One that cannot go back, or go away, does not keep the others from it.
        let mut stuck: Vec<(PathBuf, crate::Error)> = Vec::new();
        for (tmp, left) in temps {
            let step = Step {
                places: &places,
                begins: None,
            };
            let gone = match left {
                Left::Known(node) => self.replace("cleanup", &tmp, &node, &None, "", Some(step)),
                Left::Unfinished(most) => self.drop_unfinished(&tmp, most, &places),
            };
            match gone {
                Err(e) if e.message == INTERRUPTED => return Err(e),
                Err(e) => stuck.push((tmp, e)),
                Ok(()) => {}
            }
        }
        let action = if complete {
            if !stuck.is_empty() {
                return Err(not_back(&j.receipt.id, &stuck));
            }
            self.verify_backups(lock, j)?;
            Recovery::Completed {
                receipt: j.receipt.id.clone(),
            }
        } else {
            let mut recorded = self.saved_places(j)?;
            for i in execution_order(&j.changes).into_iter().rev() {
                let Some(current) = undo.get(&i) else {
                    continue;
                };
                let c = &j.changes.changes[i];
                // Directories go last. Once nothing of ours is left in one it made, that it is
                // missing says nothing any more.
                let empty = !stuck.iter().any(|(left, _)| left.starts_with(&c.path));
                let mut forgotten = Ok(());
                if let Some(recorded) = &mut recorded {
                    if empty && !is_dir(&c.before) && recorded.forget(&c.path) {
                        forgotten = self.save_places(j, recorded);
                    }
                }
                match forgotten.and_then(|()| self.write_node(j, i, Some(current), &places)) {
                    Err(e) if e.message == INTERRUPTED => return Err(e),
                    Err(e) => {
                        stuck.push((c.path.clone(), e));
                        // What is at the paths below a moved directory is not what was written.
                        if !self.places(j)?.1.iter().all(|dir| closed.contains(dir)) {
                            break;
                        }
                    }
                    Ok(()) => {}
                }
            }
            if !stuck.is_empty() {
                return Err(not_back(&j.receipt.id, &stuck));
            }
            Recovery::RolledBack
        };
        // A crash in either direction could have followed rename but preceded fsync.
        for c in j.changes.effective() {
            if !kept.contains(&c.path) && !nodes::detached(&managed, &c.path) {
                nodes::sync_parent(&c.path)?;
            }
        }
        verify(&j.changes, !complete, &kept)?;
        self.finish(lock, j, complete)?;
        Ok(RecoveryReport {
            journal: Some(j.receipt.id.clone()),
            action,
            kept,
        })
    }
}

/// The nodes and temporary files of `j` that recovery leaves as they are, and is not to find as
/// they were before the write.
fn left(j: &Journal, survey: &Survey) -> Vec<PathBuf> {
    let mut out = survey.unknown.clone();
    for (i, c) in j.changes.changes.iter().enumerate() {
        let closed = survey.closed.iter().any(|dir| c.path.starts_with(dir));
        if (closed || survey.alone.contains(&i)) && !out.contains(&c.path) {
            out.push(c.path.clone());
        }
    }
    out
}

/// How much a file is to hold; `None` for anything else.
fn size(node: &Option<NodeState>) -> Option<usize> {
    match node {
        Some(NodeState::File { content, .. }) => Some(content.len()),
        _ => None,
    }
}

/// Whether `content` is what a process that ended while it was writing `whole` leaves: a prefix of
/// it, and where the size was there before the bytes, zeros up to where it got.
pub(in crate::v2) fn begun(content: &[u8], whole: &[u8]) -> bool {
    let filled = content.iter().zip(whole).take_while(|(a, b)| a == b);
    content.len() <= whole.len() && content[filled.count()..].iter().all(|byte| *byte == 0)
}

/// A temporary file an earlier version was still filling when the process ended: created
/// private (at most 0600) or already at the final mode, and no more than [`begun`]. All of that is
/// known, so recovery may remove it; anything else stays and blocks. This version lets nobody
/// open such a file before it is whole ([`nodes::unfinished`]).
fn partial(temp: &Option<NodeState>, journaled: &Option<NodeState>) -> bool {
    match (temp, journaled) {
        (
            Some(NodeState::File { content, mode }),
            Some(NodeState::File {
                content: full,
                mode: target,
            }),
        ) => begun(content, full) && (mode == target || mode & !0o600 == 0),
        // Created private, not yet at the final permissions, and nothing is put in it.
        (Some(NodeState::DirMode { mode }), Some(NodeState::DirMode { .. })) => mode & !0o700 == 0,
        _ => false,
    }
}

/// Whether node `i`, which holds `current` and neither of its two states, can stay as it is while
/// the others go back: one that is `unwritten`, or that was to be removed as the last one so far,
/// whether or not it was. Any other node may have been written and changed since, so it cannot,
/// nor can a directory or what one took the place of.
fn left_alone(
    c: &FileChange,
    current: &Option<NodeState>,
    i: usize,
    order: &[usize],
    undo: &BTreeMap<usize, Option<NodeState>>,
    unwritten: &BTreeSet<usize>,
) -> bool {
    let Some(at) = order.iter().position(|o| *o == i) else {
        // It was not to be written at all.
        return is_dir(current) == is_dir(&c.before);
    };
    let last = || order.iter().rposition(|o| undo.contains_key(o));
    !c.swaps_kind()
        && !is_dir(current)
        && !is_dir(&c.before)
        && (unwritten.contains(&i) || c.after.is_none() && last().is_none_or(|w| w < at))
}

/// What could not be put back. The journal stays, so the next recovery tries again.
fn not_back(journal: &str, stuck: &[(PathBuf, crate::Error)]) -> crate::Error {
    let paths: Vec<_> = stuck.iter().map(|(path, _)| path).collect();
    let why: Vec<_> = stuck
        .iter()
        .map(|(path, e)| serde_json::json!({"path": path, "code": e.code, "reason": e.message}))
        .collect();
    Code::JournalPending
        .err("a write stopped halfway and some of its files could not be put back")
        .details(serde_json::json!({ "journal": journal, "paths": paths, "stuck": why }))
}
