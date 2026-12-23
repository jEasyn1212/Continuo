//! Clearing the writer's stored copies when nothing needs them any more (`docs/sync.md`
//! 「写入、失败和撤回」, `docs/m1-interfaces.md` §12.29).
//!
//! A copy goes when it is 30 days old, 50 applies have followed it, and it is none of these:
//! * the backup of a write `local.rollback` can still undo, and the ledger copy that needs;
//! * what `local.takeover_revert` reads while its batch has not been given back;
//! * the copy a hand edit is compared with now.
//!
//! It runs after an operation that writes, after every sync round whatever came of it, and
//! after the first operation of an opened App. The operation is over by then: a failure, or
//! another holder of the lock, only means that the next one looks again.
use super::{
    effective_ops::{now, switch_owner},
    native_ops::candidates,
    state::RepoState,
    ServiceEnv,
};
use crate::{
    v2::{
        contract::{Caller, Origin, Receipt},
        effective::{self, KEEP_RECORDS},
        takeover::store,
        writer::{Side, Writer},
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// Copies removed after one operation; the rest waits for the next one.
const LIMIT: usize = 100;

/// Data directories an App of this process has already looked through.
static OPENED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Look for expired copies when `caller`'s operation, now over, is one that calls for it.
pub(super) fn after(env: &ServiceEnv, caller: &Caller, writes: bool) {
    let opened = || OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = env.paths().config_dir();
    let first = caller.origin() == Origin::App && !opened().contains(dir);
    if (writes || first) && clear(env, now(), LIMIT).is_ok() && first {
        opened().insert(dir.to_path_buf());
    }
}

/// Remove up to `limit` expired copies. Nothing is locked or read until one is old enough.
fn clear(env: &ServiceEnv, now: u64, limit: usize) -> Result<usize> {
    let paths = env.paths();
    let writer = Writer::new(paths);
    if !paths.writer_state().exists() || !writer.any_aged(now)? {
        return Ok(0);
    }
    let Some(library) = RepoState::load(env)? else {
        return Ok(0);
    };
    // Whoever holds the lock comes first.
    let lock = env.clone().with_lock_wait(Duration::ZERO).lock()?;
    let takeovers = store::load_state(paths)?;
    // A takeover or revert that stopped is finished by the next operation, with everything it
    // may need still there.
    if takeovers.pending.is_some() {
        return Ok(0);
    }
    let aged = writer.aged(now)?;
    let receipts = writer.receipts()?;
    let mut batches = Vec::new();
    for batch in takeovers.batches.iter().filter(|b| b.revertible()) {
        let at = |id: &String| receipts.iter().position(|r| &r.id == id);
        match batch.receipt_id.as_ref().and_then(at) {
            Some(at) => batches.push(at),
            None => return Ok(0),
        }
    }
    let switches = writer.switch_receipts()?;
    let ordinary: BTreeSet<&str> = candidates(&receipts, &library.repo, paths.config_dir())
        .filter(|r| switch_owner(&switches, &r.changeset).is_none() && writer.restorable(r))
        .map(|r| r.id.as_str())
        .collect();
    let history = History {
        receipts: &receipts,
        aged: &aged,
        library: &library.repo,
        config: paths.config_dir(),
        ledger: effective::ledger_path(paths),
    };
    writer.discard(&lock, history.unneeded(&ordinary, &batches), limit)
}

struct History<'a> {
    /// Oldest first.
    receipts: &'a [Receipt],
    aged: &'a BTreeSet<String>,
    library: &'a Path,
    config: &'a Path,
    ledger: PathBuf,
}

impl<'a> History<'a> {
    /// Past both limits. An apply is a receipt that wrote an agent's file. One that only moved
    /// Continuo's own records or the library on counts every receipt that followed it, or a
    /// machine whose agent files rarely change would keep every version of the effective ledger.
    fn expired(&self) -> Vec<bool> {
        let mut applies = 0;
        let mut out: Vec<bool> = (self.receipts.iter().rev().enumerate())
            .map(|(later, r)| {
                let own = !r.entries.iter().any(|e| {
                    e.written
                        && !e.path.starts_with(self.config)
                        && !e.path.starts_with(self.library)
                });
                let followed = if own { later } else { applies };
                applies += usize::from(!own);
                followed >= KEEP_RECORDS && self.aged.contains(&r.id)
            })
            .collect();
        out.reverse();
        out
    }

    /// Copies to remove, oldest first. `ordinary` are the receipts `local.rollback` would undo
    /// from their own copies, `batches` the receipts of takeovers that can still be given back.
    fn unneeded(
        &self,
        ordinary: &BTreeSet<&str>,
        batches: &[usize],
    ) -> Vec<(&'a Receipt, usize, Side)> {
        let expired = self.expired();
        // For each path, the newest receipt that lists it: its owner and what drift compares.
        let mut newest: BTreeMap<&Path, (usize, usize)> = BTreeMap::new();
        let mut ledgers: Vec<(usize, usize)> = Vec::new();
        for (at, r) in self.receipts.iter().enumerate() {
            for (index, e) in r.entries.iter().enumerate() {
                newest.insert(&e.path, (at, index));
                if e.written && e.path == self.ledger {
                    ledgers.push((at, index));
                }
            }
        }
        let entry = |(at, index): (usize, usize)| &self.receipts[at].entries[index];
        let mut whole: BTreeSet<usize> = batches.iter().copied().collect();
        let mut backups: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (at, r) in self.receipts.iter().enumerate() {
            // Its files are as it left them, whatever a later write that was undone did.
            let stands = || {
                r.entries
                    .iter()
                    .filter(|e| e.written && !e.path.starts_with(self.config))
                    .all(|e| entry(newest[e.path.as_path()]).after == e.after)
            };
            if ordinary.contains(r.id.as_str()) && (!expired[at] || stands()) {
                whole.insert(at);
                // What it did to the effective ledger is read from the next ledger write.
                if ledgers.iter().any(|l| l.0 == at) {
                    backups.extend(ledgers.iter().find(|l| l.0 > at));
                }
            }
        }
        for &taken in batches {
            // The revert puts back what each file was when Continuo first wrote it after the
            // takeover, and the ledger from any write that replaced the same one.
            let mut seen = BTreeSet::new();
            for (at, r) in self.receipts.iter().enumerate().skip(taken + 1) {
                for (index, e) in r.entries.iter().enumerate() {
                    if seen.insert(e.path.as_path()) {
                        backups.insert((at, index));
                    }
                }
            }
            if let Some(own) = ledgers.iter().find(|l| l.0 == taken) {
                let replaced = &entry(*own).before;
                backups.extend(ledgers.iter().filter(|l| &entry(**l).before == replaced));
            }
        }
        let mut out = Vec::new();
        for (at, r) in self.receipts.iter().enumerate() {
            if !expired[at] || whole.contains(&at) {
                continue;
            }
            for (index, e) in r.entries.iter().enumerate() {
                if e.backup.is_some() && !backups.contains(&(at, index)) {
                    out.push((r, index, Side::Before));
                }
                if e.baseline.is_some() && newest[e.path.as_path()] != (at, index) {
                    out.push((r, index, Side::After));
                }
            }
        }
        out
    }
}
