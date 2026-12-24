//! What an interrupted transaction left on disk, and taking it back.
//!
//! Every node of the journal is judged by its bytes: as before the write, as after it, between
//! the two halves of a swap, or changed by somebody else. [`Writer::recover`] finishes or undoes
//! the whole when nothing was changed. When something was, the person decides, and then
//! [`Writer::recover_keeping`] takes back what this transaction wrote and leaves the rest.
use super::{
    execution_order, is_dir, managed, nodes, others, partial, same,
    state::{receipt_name, temp_path, Journal},
    verify, Places, Writer,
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
    temps: Vec<(PathBuf, Option<NodeState>)>,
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

    /// Directories that have to go and hold something that does not.
    fn occupied(&self, j: &Journal) -> Result<Vec<PathBuf>> {
        let mut removing = BTreeSet::new();
        for &i in self.undo.keys() {
            let c = &j.changes.changes[i];
            if c.before.is_none() {
                removing.insert(c.path.as_path());
            }
        }
        removing.extend(self.temps.iter().map(|(path, _)| path.as_path()));
        let mut held = Vec::new();
        for (&i, current) in &self.undo {
            let c = &j.changes.changes[i];
            if is_dir(current) && !is_dir(&c.before) && !others(&c.path, &removing)?.is_empty() {
                held.push(c.path.clone());
            }
        }
        Ok(held)
    }
}

impl Writer {
    /// The directories of an unfinished transaction, and those that are not where they were.
    fn places(&self, j: &Journal) -> (Places, Vec<PathBuf>) {
        j.places
            .as_ref()
            .map(|p| p.resume(&self.dir))
            .unwrap_or_default()
    }

    /// Directories an unfinished transaction wrote in that were moved or replaced since. What it
    /// wrote may be wherever they went, so it can be neither finished nor taken back.
    pub fn displaced(&self) -> Result<Vec<PathBuf>> {
        Ok(self.journal()?.map_or_else(Vec::new, |j| self.places(&j).1))
    }

    fn survey(&self, guard: &PathGuard, j: &Journal) -> Result<Survey> {
        // Files under a directory that is not the one written in say nothing about it.
        let (places, displaced) = self.places(j);
        let mut unknown = displaced.clone();
        // Nor does what a landing read through a link that leads elsewhere by now.
        let away = j.changes.links.iter().filter(|l| !l.leads());
        unknown.extend(away.map(|l| l.link.clone()));
        let mut closed: BTreeSet<PathBuf> = displaced.iter().cloned().collect();
        let mut complete = true;
        let mut undo: BTreeMap<usize, Option<NodeState>> = BTreeMap::new();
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
                Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                other => {
                    unknown.push(c.path.clone());
                    // A directory with other permissions is still the one to write in.
                    if !(is_dir(&c.before) && other.is_ok_and(|node| is_dir(&node))) {
                        closed.insert(c.path.clone());
                    }
                }
            }
            if !c.is_noop() && !nodes::detached(&managed, &c.path) {
                let tmp = temp_path(j, i);
                match nodes::read(&tmp) {
                    Ok(None) => {}
                    Ok(node)
                        if same(&node, &c.before)
                            || same(&node, &c.after)
                            || partial(&node, &c.before)
                            || partial(&node, &c.after) =>
                    {
                        temps.push((tmp, node))
                    }
                    Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                    _ => unknown.push(tmp),
                }
            }
        }
        Ok(Survey {
            places,
            unknown,
            closed,
            complete,
            undo,
            temps,
        })
    }

    /// The receipt of `j` is on disk: everything was written and read back, and only clearing
    /// the journal is missing. What a file holds now was put there afterwards.
    fn receipted(&self, j: &Journal) -> Result<bool> {
        let name = receipt_name(j.seq, &j.receipt.id);
        Ok(self.load::<Receipt>(&name)?.as_ref() == Some(&j.receipt))
    }

    /// Classify every node first. A single unknown state freezes the whole batch.
    pub fn recover(&self, lock: &TxLock) -> Result<RecoveryReport> {
        self.check_lock(lock)?;
        let Some(j) = self.journal()? else {
            return Ok(RecoveryReport {
                journal: None,
                action: Recovery::None,
            });
        };
        let mut survey = self.survey(lock.guard(), &j)?;
        if !survey.unknown.is_empty() && self.receipted(&j)? {
            self.verify_backups(&j)?;
            self.finish(&j, true)?;
            return Ok(RecoveryReport {
                journal: Some(j.receipt.id.clone()),
                action: Recovery::Completed {
                    receipt: j.receipt.id,
                },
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
            });
        }
        self.settle(&j, survey)
    }

    /// Take back what the interrupted transaction wrote and leave everything somebody else
    /// changed, which is returned. Only after the person said so: a node that is left holds
    /// neither the bytes before nor those after the write.
    pub fn recover_keeping(&self, lock: &TxLock) -> Result<(RecoveryReport, Vec<PathBuf>)> {
        self.check_lock(lock)?;
        let Some(j) = self.journal()? else {
            return Ok((self.recover(lock)?, Vec::new()));
        };
        let mut survey = self.survey(lock.guard(), &j)?;
        if survey.unknown.is_empty() || self.receipted(&j)? {
            let report = self.recover(lock)?;
            if !matches!(report.action, Recovery::Blocked { .. }) {
                return Ok((report, Vec::new()));
            }
        }
        survey.complete = false;
        survey.keep(&j)?;
        let kept = left(&j, &survey);
        Ok((self.settle(&j, survey)?, kept))
    }

    /// What an interrupted transaction left. Nothing is changed.
    pub fn unfinished(&self, guard: &PathGuard) -> Result<Option<Unfinished>> {
        let Some(j) = self.journal()? else {
            return Ok(None);
        };
        let mut survey = self.survey(guard, &j)?;
        if !survey.complete {
            let held = survey.occupied(&j)?;
            survey.unknown.extend(held);
        }
        let mut out = Unfinished {
            id: j.receipt.id.clone(),
            reverts: j.receipt.reverts.clone(),
            complete: self.receipted(&j)? || survey.complete && survey.unknown.is_empty(),
            ..Unfinished::default()
        };
        if out.complete {
            let written = j.changes.effective();
            out.nodes = written.map(|c| (c.path.clone(), Found::Written)).collect();
            return Ok(Some(out));
        }
        out.unknown.clone_from(&survey.unknown);
        out.moved = self.places(&j).1;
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
    fn settle(&self, j: &Journal, survey: Survey) -> Result<RecoveryReport> {
        let managed = managed(&j.changes);
        let kept = left(j, &survey);
        let Survey {
            places,
            complete,
            undo,
            temps,
            ..
        } = survey;
        self.checkpoint("recover", "verified")?;
        for (tmp, node) in temps {
            self.replace("cleanup", &tmp, &node, &None, "", Some(&places))?;
        }
        let action = if complete {
            self.verify_backups(j)?;
            Recovery::Completed {
                receipt: j.receipt.id.clone(),
            }
        } else {
            for i in execution_order(&j.changes).into_iter().rev() {
                if let Some(current) = undo.get(&i) {
                    self.write_node(j, i, Some(current), &places)?;
                }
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
        self.finish(j, complete)?;
        Ok(RecoveryReport {
            journal: Some(j.receipt.id.clone()),
            action,
        })
    }
}

/// The nodes and temporary files of `j` that recovery leaves as they are, and is not to find as
/// they were before the write.
fn left(j: &Journal, survey: &Survey) -> Vec<PathBuf> {
    let mut out = survey.unknown.clone();
    for c in &j.changes.changes {
        let closed = survey.closed.iter().any(|dir| c.path.starts_with(dir));
        if closed && !out.contains(&c.path) {
            out.push(c.path.clone());
        }
    }
    out
}
