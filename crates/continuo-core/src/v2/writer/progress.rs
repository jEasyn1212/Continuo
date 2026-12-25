//! How far the pending transaction got, next to its journal. What a node holds cannot tell one
//! this transaction never came to from one it wrote and somebody put back or changed since.
//!
//! The first line names the journal and the start of the system. Then there is a line for each
//! node, once it was seen to be as planned and before anything is done to it, and in recovery
//! one for each node that is left to whoever changed it. These lines are not synced one by one:
//! they outlive the process and not a power failure. After another start of the system nothing
//! in them counts.
use super::{nodes, Journal, NodeState, Result, Writer};
use crate::v2::contract::boot;
use std::{collections::BTreeSet, fs, path::PathBuf};

/// What one line says about a node.
pub(super) const BEGAN: &str = "began";
pub(super) const LEFT: &str = "left";

/// `None` when it is not known.
pub(super) struct Progress(Option<[BTreeSet<usize>; 2]>);

impl Progress {
    /// Whether this transaction certainly never wrote node `index`.
    pub fn untouched(&self, index: usize) -> bool {
        let Some([began, left]) = &self.0 else {
            return false;
        };
        left.contains(&index) || !began.contains(&index)
    }

    pub fn known(&self) -> bool {
        self.0.is_some()
    }
}

/// `None` where the system does not say when it started.
fn header(j: &Journal) -> Option<String> {
    let boot = boot().ok().filter(|boot| !boot.is_empty())?;
    Some(format!("{} {boot}", j.receipt.id))
}

impl Writer {
    fn progress_file(&self) -> PathBuf {
        self.dir.join("progress")
    }

    /// Before the journal is there.
    pub(super) fn start_progress(&self, j: &Journal) -> Result<()> {
        let first = header(j).unwrap_or_default();
        nodes::append(&self.progress_file(), true, &format!("{first}\n"))
    }

    pub(super) fn note(&self, what: &str, index: usize) -> Result<()> {
        nodes::append(&self.progress_file(), false, &format!("{what} {index}\n"))
    }

    pub(super) fn progress(&self, j: &Journal) -> Result<Progress> {
        let Some(NodeState::File { content, .. }) = nodes::read(&self.progress_file())? else {
            return Ok(Progress(None));
        };
        let text = String::from_utf8_lossy(&content);
        let known = || {
            let (first, rest) = text.split_once('\n')?;
            if first != header(j)? {
                return None;
            }
            let mut sets = [BTreeSet::new(), BTreeSet::new()];
            for line in rest.lines() {
                let (what, index) = line.split_once(' ')?;
                let which = [BEGAN, LEFT].iter().position(|w| *w == what)?;
                sets[which].insert(index.parse().ok()?);
            }
            Some(sets)
        };
        Ok(Progress(known()))
    }

    /// After the journal is gone. One that stays says nothing about the next transaction.
    pub(super) fn end_progress(&self) {
        let _ = fs::remove_file(self.progress_file());
    }
}
