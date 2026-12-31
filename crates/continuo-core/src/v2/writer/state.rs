//! Local, immutable backups and receipts. The journal carries its own copies
//! of both states, so a restart does not depend on a fresh render.
use super::{changed, nodes, places::Places, Code, NodeState, Receipt, Result, TxLock, Writer};
use crate::v2::contract::{
    digest_json,
    plan::{dir_mode_changed, node_sha256},
    Changeset, FileChange, ReceiptEntry,
};
use crate::v2::effective::KEEP_SECS;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Checked<T> {
    digest: String,
    data: T,
}

pub(super) fn corrupt() -> crate::Error {
    Code::Io.err("写入的记录不完整或者坏了，请留着记录和备份")
}

/// What was there before a write is not stored any more, or not all of it.
fn lost() -> crate::Error {
    Code::Io
        .err(
            "撤回要用的备份丢了或者不完整，算不出撤回以后的样子，什么都没改。\
             要让文件回到知识库里的内容，重新写入这份配置（命令行是 local.apply）",
        )
        .details(json!({"reason": LOST}))
}
const LOST: &str = "backup_lost";
/// Whether `e` says that a backup is gone, whatever else could be wrong.
pub fn is_lost(e: &crate::Error) -> bool {
    (e.details.as_ref()).is_some_and(|d| d["reason"] == LOST)
}

/// Whether what was stored at `at` may be gone because its time is over.
pub fn past(at: u64) -> bool {
    let now = std::time::UNIX_EPOCH.elapsed();
    now.is_ok_and(|now| now.as_secs().saturating_sub(at) >= KEEP_SECS)
}

/// Writer state files are private: 0600.
const STATE_MODE: u32 = 0o600;

fn encoded<T: Serialize>(value: &T) -> Result<Option<NodeState>> {
    let checked = Checked {
        digest: digest_json(value)?,
        data: value,
    };
    Ok(Some(NodeState::file_mode(
        serde_json::to_vec(&checked).map_err(|_| corrupt())?,
        STATE_MODE,
    )))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Journal {
    pub seq: u64,
    pub receipt: Receipt,
    pub changes: Changeset,
    /// Where the nodes are, as an earlier version kept it: `None` now that it has its own file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<Places>,
}

/// What a node was before the pending write.
pub struct Earlier {
    pub path: PathBuf,
    /// `nothing`, `file`, `link` or `directory`.
    pub was: &'static str,
    /// Its permissions, which have to be the same as well.
    pub mode: Option<u32>,
    /// For a file, the verified original bytes in the local text store.
    pub backup: Option<PathBuf>,
}

pub(super) fn backup_name(id: &str, index: usize) -> String {
    format!("backup-{id}-{index}.json")
}

/// Stored copy of the `after` node of a file: the baseline B8 compares hand edits against.
pub(super) fn baseline_name(id: &str, index: usize) -> String {
    format!("baseline-{id}-{index}.json")
}

/// The receipt a stored copy belongs to, by its file name.
pub(super) fn copy_of(name: &str) -> Option<&str> {
    let rest = name
        .strip_prefix("backup-")
        .or_else(|| name.strip_prefix("baseline-"))?;
    let (id, index) = rest.strip_suffix(".json")?.rsplit_once('-')?;
    (valid_id(id) && index.parse::<usize>().ok()?.to_string() == index).then_some(id)
}

/// The name [`Writer::save`] gives a file before it is moved into place.
fn staging_name() -> String {
    format!(".continuo-{}.tmp", Uuid::new_v4())
}

pub(super) fn staged(name: &str) -> bool {
    name.strip_prefix(".continuo-")
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .is_some_and(valid_id)
}

/// The ID in a name [`receipt_name`] made.
pub(super) fn receipt_id(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("receipt-")?.strip_suffix(".json")?;
    rest.split_once('-').map(|(_, id)| id)
}

pub(super) fn receipt_name(seq: u64, id: &str) -> String {
    format!("receipt-{seq:020}-{id}.json")
}

pub(super) fn make_receipt(
    id: String,
    changes: &Changeset,
    reverts: Option<String>,
) -> Result<Receipt> {
    let entries = changes
        .changes
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let written = !c.is_noop();
            ReceiptEntry {
                path: c.path.clone(),
                before: node_sha256(&c.before),
                after: node_sha256(&c.after),
                before_mode: c.before.as_ref().and_then(NodeState::dir_mode),
                after_mode: c.dir_mode(),
                backup: (written && c.before.is_some()).then(|| backup_name(&id, index)),
                baseline: matches!(c.after, Some(NodeState::File { .. }))
                    .then(|| baseline_name(&id, index)),
                written,
                fragments: c.fragments.clone(),
            }
        })
        .collect();
    Ok(Receipt {
        rebuilt: None,
        changeset: changes.digest()?,
        id,
        writes: changes.effective().count(),
        entries,
        tightens: reverts.is_none() && only_tightens(changes),
        reverts,
    })
}

/// The files written keep their text, and only other accounts lose permissions on them.
fn only_tightens(changes: &Changeset) -> bool {
    let tighter = |c: &FileChange| match (&c.before, &c.after) {
        (
            Some(NodeState::File { content, mode }),
            Some(NodeState::File {
                content: same,
                mode: left,
            }),
        ) => content == same && left & !mode == 0 && (mode ^ left) & !0o077 == 0,
        _ => false,
    };
    !changes.is_noop() && changes.effective().all(tighter)
}

fn decoded<T: DeserializeOwned + Serialize>(node: Option<NodeState>) -> Result<Option<T>> {
    match node {
        None => Ok(None),
        Some(NodeState::File { content, mode }) if mode & 0o111 == 0 => {
            let record: Checked<T> = serde_json::from_slice(&content).map_err(|_| corrupt())?;
            if record.digest != digest_json(&record.data)? {
                return Err(corrupt());
            }
            Ok(Some(record.data))
        }
        _ => Err(corrupt()),
    }
}

impl Writer {
    pub(super) fn load<T: DeserializeOwned + Serialize>(&self, name: &str) -> Result<Option<T>> {
        decoded(nodes::read(&self.dir.join(name))?)
    }

    pub(super) fn save(&self, phase: &str, name: &str, data: &impl Serialize) -> Result<()> {
        let temp = staging_name();
        self.replace(
            phase,
            &self.dir.join(name),
            &None,
            &encoded(data)?,
            &temp,
            None,
        )
    }

    /// [`Self::save`] over an earlier one.
    pub(super) fn save_over(&self, phase: &str, name: &str, data: &impl Serialize) -> Result<()> {
        let path = self.dir.join(name);
        let temp = format!(".continuo-{}.tmp", Uuid::new_v4());
        let now = nodes::read(&path)?;
        self.replace(phase, &path, &now, &encoded(data)?, &temp, None)
    }

    pub(super) fn check_pending(&self) -> Result<()> {
        if nodes::read(&self.dir.join("journal.json"))?.is_some() {
            return Err(Code::JournalPending.err(super::UNFINISHED));
        }
        Ok(())
    }

    pub(super) fn journal(&self) -> Result<Option<Journal>> {
        let Some(j): Option<Journal> = self.load("journal.json")? else {
            return Ok(None);
        };
        let r = &j.receipt;
        let mut made = make_receipt(r.id.clone(), &j.changes, r.reverts.clone())?;
        made.rebuilt.clone_from(&r.rebuilt);
        // An earlier version did not mark these.
        made.tightens &= r.tightens;
        // An earlier version kept no permissions of directories.
        let silent = |e: &ReceiptEntry| e.before_mode.is_none() && e.after_mode.is_none();
        if r.entries.iter().all(silent) {
            for entry in &mut made.entries {
                (entry.before_mode, entry.after_mode) = (None, None);
            }
        }
        if !valid_id(&r.id) || j.changes.is_noop() || *r != made {
            return Err(corrupt());
        }
        Ok(Some(j))
    }

    pub(super) fn prepare(&self, lock: &TxLock, j: &Journal, places: &Places) -> Result<()> {
        self.verify_backups(lock, j)?;
        self.start_progress(j)?;
        self.save_places(j, places)?;
        self.save("journal", "journal.json", j)
    }

    pub(super) fn verify_backups(&self, lock: &TxLock, j: &Journal) -> Result<()> {
        let apart =
            crate::v2::service::retention::apart(lock, self, &j.receipt, super::Side::Before)?;
        let nodes =
            j.receipt
                .entries
                .iter()
                .zip(&j.changes.changes)
                .filter_map(|(entry, change)| {
                    Some((
                        entry.backup.as_deref()?,
                        change.before.as_ref()?,
                        apart.contains(&entry.path),
                        self.rebuild
                            .as_ref()
                            .and_then(|r| r.backups.get(&entry.path)),
                    ))
                });
        self.store_copies(lock, "backup", nodes)
    }

    pub(super) fn save_baselines(
        &self,
        lock: &TxLock,
        receipt: &Receipt,
        changes: &Changeset,
    ) -> Result<()> {
        let apart = crate::v2::service::retention::apart(lock, self, receipt, super::Side::After)?;
        let nodes = receipt
            .entries
            .iter()
            .zip(&changes.changes)
            .filter_map(|(entry, change)| {
                Some((
                    entry.baseline.as_deref()?,
                    change.after.as_ref()?,
                    apart.contains(&entry.path),
                    None,
                ))
            });
        self.store_copies(lock, "baseline", nodes)
    }

    pub(super) fn stored_baseline(&self, entry: &ReceiptEntry) -> Result<Option<NodeState>> {
        let Some(name) = &entry.baseline else {
            return Ok(None);
        };
        let node = self.load_copy(name)?;
        if node_sha256(&node) != entry.after {
            return Err(corrupt());
        }
        Ok(node)
    }

    pub(super) fn backup(
        &self,
        id: &str,
        index: usize,
        entry: &ReceiptEntry,
    ) -> Result<Option<NodeState>> {
        let expected = entry.before.as_ref().map(|_| backup_name(id, index));
        if entry.backup != expected {
            return Err(corrupt());
        }
        let node = match expected {
            Some(name) => match self.load_copy(&name).map_err(|_| lost())? {
                Some(node) => Some(node),
                // Cleared after its time (`retain`), or gone some other way before that.
                None if self.stored_at()?.get(id).is_some_and(|at| past(*at)) => {
                    return Err(Code::NotFound.err(
                        "the backup this needs is no longer stored: it was cleared after its \
                         retention, and that write can no longer be rolled back",
                    ))
                }
                None => return Err(lost()),
            },
            None => None,
        };
        if node_sha256(&node) != entry.before || dir_mode_changed(node.as_ref(), entry.before_mode)
        {
            return Err(lost());
        }
        Ok(node)
    }

    pub(super) fn clear(&self, j: &Journal) -> Result<()> {
        self.replace(
            "clear",
            &self.dir.join("journal.json"),
            &encoded(j)?,
            &None,
            "",
            None,
        )?;
        self.end_progress();
        self.end_places();
        Ok(())
    }

    /// For each of `paths` the pending write was about to change: what it was before, and which
    /// of this writer's files has it.
    pub fn earlier(&self, paths: &[PathBuf]) -> Result<Vec<Earlier>> {
        let Some(j) = self.journal()? else {
            return Ok(Vec::new());
        };
        let changes = j.receipt.entries.iter().zip(&j.changes.changes);
        Ok(changes
            .filter(|(_, c)| paths.contains(&c.path))
            .map(|(entry, c)| Earlier {
                path: c.path.clone(),
                was: match &c.before {
                    None => "nothing",
                    Some(NodeState::File { .. }) => "file",
                    Some(NodeState::Symlink { .. }) => "link",
                    Some(NodeState::Dir | NodeState::DirMode { .. }) => "directory",
                },
                mode: match &c.before {
                    Some(NodeState::File { mode, .. } | NodeState::DirMode { mode }) => Some(*mode),
                    _ => None,
                },
                backup: self.original(entry),
            })
            .collect())
    }

    /// The record of an unfinished write that cannot be read, if it is one of those that say
    /// how far the write got.
    pub fn damaged(&self) -> Option<PathBuf> {
        let at = |name: &str| Some(self.dir.join(name));
        let Ok(journal) = self.journal() else {
            return at("journal.json");
        };
        if self.switch_pending().is_err() {
            return at(super::switch::JOURNAL);
        }
        match self.saved_places(&journal?) {
            Err(_) => at(super::places::FILE),
            Ok(_) => None,
        }
    }

    // A sequence assigned under TxLock gives a stable order even across clock changes.
    pub(super) fn receipt_files(&self) -> Result<Vec<(u64, String)>> {
        let mut files = Vec::new();
        for name in nodes::names(&self.dir)? {
            let name = name.to_str().ok_or_else(corrupt)?;
            if let Some(rest) = name
                .strip_prefix("receipt-")
                .and_then(|n| n.strip_suffix(".json"))
            {
                let (seq, id) = rest.split_once('-').ok_or_else(corrupt)?;
                if seq.len() != 20 || !valid_id(id) {
                    return Err(corrupt());
                }
                files.push((seq.parse().map_err(|_| corrupt())?, name.to_owned()));
            }
        }
        files.sort_unstable();
        Ok(files)
    }

    pub(super) fn stored(&self, name: &str) -> Result<Receipt> {
        checked_receipt(name, self.load(name)?)
    }

    /// Every receipt stays for good and most operations read them all, so the directory is
    /// looked up once and not again for each file.
    pub(super) fn all_stored(&self) -> Result<Vec<Receipt>> {
        let files = self.receipt_files()?;
        let names: Vec<&str> = files.iter().map(|(_, name)| name.as_str()).collect();
        let nodes = nodes::read_in(&self.dir, &names)?;
        names
            .iter()
            .zip(nodes)
            .map(|(name, node)| checked_receipt(name, decoded(node)?))
            .collect()
    }

    pub(super) fn finish(&self, lock: &TxLock, j: &Journal, complete: bool) -> Result<()> {
        let name = receipt_name(j.seq, &j.receipt.id);
        let existing: Option<Receipt> = self.load(&name)?;
        if let Some(r) = existing {
            if r != j.receipt {
                return Err(changed());
            }
            if complete {
                self.save_baselines(lock, &j.receipt, &j.changes)?;
                nodes::sync_parent(&self.dir.join(&name))?;
            } else {
                let path = self.dir.join(name);
                self.replace("withdraw", &path, &encoded(&r)?, &None, "", None)?;
            }
        } else if complete {
            self.save_baselines(lock, &j.receipt, &j.changes)?;
            self.save("receipt", &name, &j.receipt)?;
        }
        self.clear(j)
    }
}

fn checked_receipt(name: &str, receipt: Option<Receipt>) -> Result<Receipt> {
    let receipt = receipt.ok_or_else(corrupt)?;
    if !valid_id(&receipt.id) || !name.ends_with(&format!("-{}.json", receipt.id)) {
        return Err(corrupt());
    }
    Ok(receipt)
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.get_version_num() == 4 && uuid.to_string() == id)
}

pub(super) fn temp_path(j: &Journal, index: usize) -> PathBuf {
    j.changes.changes[index]
        .path
        .with_file_name(format!(".continuo-{}-{index}.tmp", j.receipt.id))
}
