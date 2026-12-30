//! A replaceable directory of immutable receipts. Only the original receipts supply
//! fragments, modes and digests. Never use a path from this file to open a receipt.
use super::{Receipt, Result, TxLock, Writer};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const NAME: &str = "directory.json";

#[derive(Default, Serialize, Deserialize)]
struct Directory {
    files: Vec<(String, Stamp)>,
    paths: BTreeMap<PathBuf, History>,
    by_changeset: BTreeMap<String, Vec<usize>>,
    rounds: BTreeMap<String, Vec<usize>>,
    batches: BTreeMap<String, Vec<usize>>,
    switches: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct History {
    // Last is the current owner. A receipt that only changes ownership needs
    // its predecessors too (directory mode and detached fragments).
    entries: Vec<usize>,
    detached: bool,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Stamp(u64, u64, i64, i64);

#[cfg(unix)]
fn stamp(path: &Path) -> Result<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(path)?;
    Ok(Stamp(m.ino(), m.len(), m.ctime(), m.ctime_nsec()))
}
#[cfg(not(unix))]
fn stamp(_: &Path) -> Result<Stamp> {
    Ok(Stamp(0, 0, 0, 0))
}

impl Directory {
    fn include(&mut self, name: String, stamp: Stamp, r: &Receipt) {
        let at = self.files.len();
        self.files.push((name, stamp));
        self.by_changeset
            .entry(r.changeset.clone())
            .or_default()
            .push(at);
        for e in &r.entries {
            let h = self.paths.entry(e.path.clone()).or_default();
            h.entries.push(at);
            h.detached |=
                !e.written || r.reverts.is_some() || e.fragments.iter().any(|f| f.sha256.is_none());
        }
    }

    fn rounds(&mut self, w: &Writer, lock: &TxLock) -> Result<()> {
        self.rounds.clear();
        self.batches.clear();
        let state = crate::v2::takeover::store::load_state(lock.paths())?;
        for batch in state.batches {
            if let Some(id) = batch.receipt_id {
                if let Some(at) = self
                    .files
                    .iter()
                    .position(|(name, _)| super::state::receipt_id(name) == Some(&id))
                {
                    self.batches.insert(batch.batch_id, vec![at]);
                }
            }
        }
        for r in w.switch_receipts()? {
            let s = r.switch;
            let Some(entries) = self.by_changeset.get(&s.changeset) else {
                continue;
            };
            let written = entries.iter().copied().filter(|&n| n >= s.receipts_before);
            self.rounds.insert(s.id, written.clone().collect());
            if let Some(id) = s.record {
                self.rounds.insert(id, written.collect());
            }
        }
        Ok(())
    }

    fn current(&self, only: Option<&Path>) -> BTreeSet<usize> {
        let mut need = BTreeSet::new();
        for (path, h) in &self.paths {
            if only.is_some_and(|p| p != path) {
                continue;
            }
            if h.detached && only.is_none() {
                need.extend(h.entries.iter().copied());
            } else if let Some(last) = h.entries.last() {
                need.insert(*last);
            }
        }
        need
    }
}

impl Writer {
    /// The committing operation refreshes the cache under the lock. Status can
    /// rebuild it under the same lock. Previews and unlocked reads leave it alone.
    pub(crate) fn current_receipts(
        &self,
        lock: Option<&TxLock>,
        only: Option<&Path>,
    ) -> Result<Vec<Receipt>> {
        if let Some(lock) = lock {
            self.check_lock(lock)?;
        }
        let files = self.receipt_files()?;
        if files.is_empty() {
            return Ok(vec![]);
        }
        let cache = self.load::<Directory>(NAME).ok().flatten();
        if cache.is_none() && lock.is_none() {
            return self.all_stored();
        }
        let mut cache = cache.unwrap_or_default();
        let valid = cache.files.len() <= files.len()
            && cache
                .files
                .iter()
                .zip(&files)
                .all(|((cached, was), (_, name))| {
                    cached == name && stamp(&self.dir.join(name)).is_ok_and(|now| &now == was)
                })
            && cache
                .paths
                .values()
                .all(|h| !h.entries.is_empty() && h.entries.iter().all(|i| *i < cache.files.len()));
        if !valid {
            cache = Directory::default();
        }
        let mut read = BTreeMap::new();
        let start = cache.files.len();
        for (at, (_, name)) in files.iter().enumerate().skip(start) {
            let was = stamp(&self.dir.join(name))?;
            let receipt = self.stored(name)?;
            cache.include(name.clone(), was, &receipt);
            read.insert(at, receipt);
        }
        let mut out = vec![];
        for at in cache.current(only) {
            let r = match read.remove(&at) {
                Some(r) => r,
                None => self.stored(&files[at].1)?,
            };
            if r.entries.iter().any(|e| {
                !cache
                    .paths
                    .get(&e.path)
                    .is_some_and(|h| h.entries.binary_search(&at).is_ok())
            }) {
                return self.all_stored();
            }
            out.push(r);
        }
        for (path, h) in &cache.paths {
            if only.is_some_and(|p| p != path) {
                continue;
            }
            let Some(at) = h.entries.last() else {
                return self.all_stored();
            };
            let name = &files[*at].1;
            if !out.iter().any(|r| {
                name.ends_with(&format!("-{}.json", r.id))
                    && r.entries.iter().any(|e| e.path == *path)
            }) {
                return self.all_stored();
            }
        }
        if let Some(lock) = lock {
            let mut switches: Vec<_> = super::nodes::names(&self.dir)?
                .into_iter()
                .filter_map(|n| n.into_string().ok())
                .filter(|s| s.starts_with("switch-receipt-"))
                .collect();
            switches.sort();
            if start != files.len() || cache.switches != switches {
                // Even a cache refresh waits for the receipt-backed ledger.
                crate::v2::effective::Ledger::load_among(lock.paths(), self, &out)?;
                cache.switches = switches;
                if cache.rounds(self, lock).is_ok() {
                    let _ = self.save_over("directory", NAME, &cache);
                }
            }
        }
        Ok(out)
    }
}
