//! Recompute the live set under the transaction lock. The index of an apply
//! contains every version it names, so missing apply files never decide liveness.
use super::{
    ledger_path, records,
    store::{StoredLanding, WireLedger},
    texts::{self, TextId},
    Code, Confidential, LocalPaths, NodeState, Receipt, Result, TxLock, Writer, FORMAT,
};
use crate::v2::{contract::paths, writer::Side};
use std::{collections::BTreeSet, fs, io::ErrorKind, path::PathBuf};

#[derive(Default)]
struct Live {
    texts: BTreeSet<TextId>,
    records: BTreeSet<PathBuf>,
    expired: BTreeSet<String>,
    versions: BTreeSet<TextId>,
    landings: BTreeSet<TextId>,
}

/// An apply has the UUID of its sync round, or its takeover batch's
/// t<time>-<UUID>. Other JSON files in this directory do not belong to us.
fn apply_name(name: &str) -> bool {
    let id = match name.strip_prefix('t').and_then(|s| s.split_once('-')) {
        Some((at, id)) if at.parse::<u64>().is_ok_and(|n| n.to_string() == at) => id,
        _ => name,
    };
    uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id)
}

fn uncertain() -> crate::Error {
    Code::Io.err("不能核对本机保存的记录，暂不清理正文")
}

impl Live {
    fn ledger(
        &mut self,
        paths: &LocalPaths,
        node: &NodeState,
        now: u64,
        conf: &Confidential,
    ) -> Result<()> {
        let NodeState::File { content, .. } = node else {
            return Err(uncertain());
        };
        let wire: WireLedger = serde_json::from_slice(content).map_err(|_| uncertain())?;
        if wire.format != FORMAT {
            return Err(uncertain());
        }
        for id in wire.landings.into_values() {
            if !self.landings.insert(id.clone()) {
                continue;
            }
            let bytes = texts::read(paths, &id).map_err(|_| uncertain())?;
            let l: StoredLanding = serde_json::from_slice(&bytes).map_err(|_| uncertain())?;
            self.texts.insert(id);
            self.texts
                .extend(l.target.always.into_iter().map(|n| n.body));
            self.texts
                .extend(l.target.on_demand.into_iter().map(|n| n.body));
            self.texts
                .extend(l.target.skills.into_iter().map(|s| s.files));
            self.texts
                .extend(l.bound.into_values().flatten().map(|b| b.skill.files));
        }
        for row in wire.records {
            if row.due(now, conf) || self.expired.contains(&row.id) {
                self.expired.insert(row.id);
                continue;
            }
            self.records.insert(records::file(paths, &row.id)?);
            for id in row
                .changes
                .into_iter()
                .flat_map(|m| m.from.into_iter().chain(m.to))
            {
                if self.versions.insert(id.clone()) {
                    self.texts.extend(records::dependencies(paths, &id)?);
                    self.texts.insert(id);
                }
            }
        }
        Ok(())
    }

    fn remove_applies(&self, lock: &TxLock, writer: &Writer) -> Result<()> {
        let dir = lock.paths().state().join("applies");
        lock.guard().verify(&dir)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        paths::sweep(&dir, ".apply-");
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|s| s.strip_suffix(".json")) else {
                continue;
            };
            // Keep even a file of ours when the name is unexpected.
            if !apply_name(id)
                || !entry.file_type()?.is_file()
                || self.records.contains(&entry.path())
            {
                continue;
            }
            fs::remove_file(entry.path())?;
            writer.checkpoint("collect", "record")?;
        }
        fs::File::open(dir)?.sync_all()?;
        writer.checkpoint("collect", "sync")
    }
}

pub(crate) fn collect(
    lock: &TxLock,
    writer: &Writer,
    receipts: &[Receipt],
    current: Option<&NodeState>,
    now: u64,
    conf: &Confidential,
) -> Result<()> {
    writer.settled()?;
    let paths = lock.paths();
    let mut live = Live::default();
    if let Some(node) = current {
        live.ledger(paths, node, now, conf)?;
    }
    let mut copies = std::collections::BTreeMap::new();
    for name in writer.copies()? {
        if let Some(id) = writer.retained_text(&name)? {
            live.texts.insert(id.clone());
            copies.insert(name, id);
        }
    }
    let ledger = ledger_path(paths);
    let mut seen = BTreeSet::new();
    for receipt in receipts {
        for (i, entry) in receipt
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.path == ledger)
        {
            for (name, side) in [
                (&entry.backup, Side::Before),
                (&entry.baseline, Side::After),
            ] {
                let Some(id) = name.as_ref().and_then(|n| copies.get(n)) else {
                    continue;
                };
                if seen.insert(id) {
                    let node = writer.copy(receipt, i, side).ok_or_else(uncertain)?;
                    live.ledger(paths, &node, now, conf)?;
                }
            }
        }
    }
    live.remove_applies(lock, writer)?;
    texts::sweep(lock, &live.texts)?;
    writer.checkpoint("collect", "texts")
}
