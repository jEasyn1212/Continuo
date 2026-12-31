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
    // An unreadable ledger may hide ordinary apply files as well as shared texts.
    unknown_ledger: bool,
    unknown_shared: bool,
    paused: BTreeSet<String>,
    issues: BTreeSet<String>,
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
        current: bool,
    ) -> Result<()> {
        let NodeState::File { content, .. } = node else {
            return Err(uncertain());
        };
        let wire: WireLedger = serde_json::from_slice(content).map_err(|_| uncertain())?;
        if wire.format != FORMAT {
            return Err(uncertain());
        }
        for (target, id) in wire.landings {
            if !self.landings.insert(id.clone()) {
                continue;
            }
            self.texts.insert(id.clone());
            let landing = texts::read(paths, &id)
                .ok()
                .and_then(|b| serde_json::from_slice::<StoredLanding>(&b).ok());
            if let Some(landing) = landing {
                self.texts.extend(landing.dependencies().cloned());
                continue;
            }
            self.unknown_shared = true;
            if current {
                let kept = match wire.private_texts.get(&id) {
                    Some(children) => {
                        self.texts.extend(children.iter().cloned());
                        "，仍保留它可能使用的敏感内容"
                    }
                    None => "",
                };
                self.paused.insert(format!(
                    "配置 {target} 的记录丢失或损坏{kept}。请在本机重新写入。如果已从这套配置中移除，请放弃损坏记录，再同步。"
                ));
            } else {
                self.issues.insert(format!(
                    "旧记录里的配置 {target} 读不了，依赖它的写入无法退回。"
                ));
            }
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
                    match records::dependencies(paths, &id) {
                        Ok(deps) => self.texts.extend(deps),
                        Err(_) => {
                            self.unknown_shared = true;
                            self.issues.insert(format!(
                                "写入 {} 的版本丢失或损坏，无法撤回这次写入。",
                                row.id
                            ));
                        }
                    }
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
                || (self.unknown_ledger && !self.expired.contains(id))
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

/// Before removing an encrypted entry's old manifests, identify any texts
/// that were shared before it was encrypted. A still-live reference wins.
pub(crate) fn retiring(
    paths: &LocalPaths,
    writer: &Writer,
    retired: &[(&Receipt, usize, Side)],
    conf: &Confidential,
) -> BTreeSet<TextId> {
    use crate::v2::contract::EntryKind;
    let ledger = ledger_path(paths);
    let mut seen = BTreeSet::new();
    let mut sensitive = BTreeSet::new();
    for &(receipt, i, side) in retired {
        let e = &receipt.entries[i];
        let name = match side {
            Side::Before => &e.backup,
            Side::After => &e.baseline,
        };
        let Some(id) = name
            .as_ref()
            .and_then(|n| writer.retained_text(n).ok().flatten())
        else {
            continue;
        };
        if e.path != ledger {
            sensitive.insert(id);
            continue;
        }
        if !seen.insert(id) {
            continue;
        }
        let Some(NodeState::File { content, .. }) = writer.copy(receipt, i, side) else {
            continue;
        };
        let Ok(wire) = serde_json::from_slice::<WireLedger>(&content) else {
            continue;
        };
        for id in wire.landings.into_values().filter(|t| !t.is_apart()) {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(raw) = texts::read(paths, &id) else {
                continue;
            };
            let Ok(l) = serde_json::from_slice::<StoredLanding>(&raw) else {
                continue;
            };
            // Titles and on-demand descriptions live in the landing itself.
            // Treat that whole file as confidential even if it predates encryption.
            let skills = l
                .target
                .skills
                .iter()
                .chain(l.bound.values().flatten().map(|b| &b.skill));
            for skill in skills.filter(|s| conf.holds(EntryKind::Skill, &s.id)) {
                sensitive.insert(id.clone());
                sensitive.insert(skill.files.clone());
            }
            let notes = l
                .target
                .always
                .into_iter()
                .map(|n| (n.id, n.body))
                .chain(l.target.on_demand.into_iter().map(|n| (n.id, n.body)));
            for (_, body) in notes.filter(|(id, _)| conf.holds(EntryKind::Note, id)) {
                sensitive.insert(id.clone());
                sensitive.insert(body);
            }
        }
        for m in wire.records.into_iter().flat_map(|r| r.changes) {
            if conf.holds(m.key.slot.kind(), &m.key.id) {
                for id in m.from.into_iter().chain(m.to) {
                    if sensitive.insert(id.clone()) {
                        sensitive.extend(records::dependencies(paths, &id).unwrap_or_default());
                    }
                }
            }
        }
    }
    sensitive
}

pub(crate) fn collect(
    lock: &TxLock,
    writer: &Writer,
    receipts: &[Receipt],
    current: Option<&NodeState>,
    now: u64,
    conf: &Confidential,
    retiring: &BTreeSet<TextId>,
) -> Result<Option<String>> {
    writer.settled()?;
    let paths = lock.paths();
    let mut live = Live::default();
    if let Some(node) = current {
        live.ledger(paths, node, now, conf, true)?;
    }
    let mut copies = std::collections::BTreeMap::new();
    let mut damaged_manifests = Vec::new();
    for name in writer.copies()? {
        match writer.retained_text(&name) {
            Ok(Some(id)) => {
                live.texts.insert(id.clone());
                copies.insert(name, id);
            }
            Ok(None) => {}
            Err(_) => {
                live.unknown_ledger = true;
                live.unknown_shared = true;
                damaged_manifests.push(format!("清单 {name} 损坏，依赖它的留底无法使用。"));
            }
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
                    let node = writer.copy(receipt, i, side);
                    if !node.is_some_and(|n| live.ledger(paths, &n, now, conf, false).is_ok()) {
                        live.unknown_ledger = true;
                        live.unknown_shared = true;
                        live.issues.insert(format!(
                            "旧账本 {} 丢失或损坏，依赖它的退回不可用。",
                            id.as_str()
                        ));
                    }
                }
            }
        }
    }
    // Leaf damage cannot hide other references. Name it without preventing
    // cleanup of unrelated leaves or disclosing the contents.
    for id in &live.texts {
        if !live.landings.contains(id)
            && !live.versions.contains(id)
            && !seen.contains(id)
            && texts::read(paths, id).is_err()
        {
            live.issues.insert(format!(
                "原文 {} 丢失或损坏，依赖它的留底无法使用。",
                id.as_str()
            ));
        }
    }
    live.remove_applies(lock, writer)?;
    texts::sweep_unused(lock, &live.texts, |id| {
        !live.unknown_shared || id.is_apart() || retiring.contains(id)
    })?;
    texts::expire_saved(lock, now, retiring)?;
    writer.checkpoint("collect", "texts")?;
    if live.paused.is_empty() && damaged_manifests.is_empty() && live.issues.is_empty() {
        return Ok(None);
    }
    // Never bury the recovery instructions under a long list of old records.
    let details: String = live
        .paused
        .into_iter()
        .chain(damaged_manifests.into_iter().chain(live.issues).take(6))
        .collect();
    Ok(Some(format!(
        "清理时发现本机记录不完整，引用不明的普通原文已保留。{details}"
    )))
}
