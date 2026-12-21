//! Local, immutable backups and receipts. The journal carries its own copies
//! of both states, so a restart does not depend on a fresh render.
use super::{changed, nodes, Code, NodeState, Receipt, Result, Writer};
use crate::v2::contract::{digest_json, plan::node_sha256, Changeset, ReceiptEntry};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Checked<T> {
    digest: String,
    data: T,
}

fn corrupt() -> crate::Error {
    Code::Io.err("writer state is incomplete or damaged; keep the journal and backups")
}

fn encoded<T: Serialize>(value: &T) -> Result<Option<NodeState>> {
    let checked = Checked {
        digest: digest_json(value),
        data: value,
    };
    Ok(Some(NodeState::file(
        serde_json::to_vec(&checked).map_err(|_| corrupt())?,
    )))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Journal {
    pub seq: u64,
    pub receipt: Receipt,
    pub changes: Changeset,
}

fn backup_name(id: &str, index: usize) -> String {
    format!("backup-{id}-{index}.json")
}

pub(super) fn make_receipt(id: String, changes: &Changeset, reverts: Option<String>) -> Receipt {
    let entries = changes
        .changes
        .iter()
        .enumerate()
        .map(|(index, c)| {
            let written = !c.is_noop();
            ReceiptEntry {
                path: c.path.clone(),
                locator: c.locator.clone(),
                readers: c.readers.clone(),
                before: node_sha256(&c.before),
                after: node_sha256(&c.after),
                backup: (written && c.before.is_some()).then(|| backup_name(&id, index)),
                written,
            }
        })
        .collect();
    Receipt {
        id,
        changeset: changes.digest(),
        writes: changes.effective().count(),
        entries,
        reverts,
    }
}

impl Writer {
    fn load<T: DeserializeOwned + Serialize>(&self, name: &str) -> Result<Option<T>> {
        match nodes::read(&self.dir.join(name))? {
            None => Ok(None),
            Some(NodeState::File {
                content,
                executable: false,
            }) => {
                let record: Checked<T> = serde_json::from_slice(&content).map_err(|_| corrupt())?;
                if record.digest != digest_json(&record.data) {
                    return Err(corrupt());
                }
                Ok(Some(record.data))
            }
            _ => Err(corrupt()),
        }
    }

    fn save(&self, phase: &str, name: &str, data: &impl Serialize) -> Result<()> {
        let temp = format!(".continuo-{}.tmp", Uuid::new_v4());
        self.replace(phase, &self.dir.join(name), &None, &encoded(data)?, &temp)
    }

    pub(super) fn check_pending(&self) -> Result<()> {
        if nodes::read(&self.dir.join("journal.json"))?.is_some() {
            return Err(Code::JournalPending.err("recover the pending writer transaction first"));
        }
        Ok(())
    }

    pub(super) fn journal(&self) -> Result<Option<Journal>> {
        let Some(j): Option<Journal> = self.load("journal.json")? else {
            return Ok(None);
        };
        let r = &j.receipt;
        if !valid_id(&r.id)
            || j.changes.is_noop()
            || *r != make_receipt(r.id.clone(), &j.changes, r.reverts.clone())
        {
            return Err(corrupt());
        }
        Ok(Some(j))
    }

    pub(super) fn prepare(&self, j: &Journal) -> Result<()> {
        nodes::private_dir(&self.dir)?;
        for (entry, change) in j.receipt.entries.iter().zip(&j.changes.changes) {
            if let (Some(name), Some(before)) = (&entry.backup, &change.before) {
                self.save("backup", name, before)?;
            }
        }
        self.save("journal", "journal.json", j)
    }

    pub(super) fn verify_backups(&self, j: &Journal) -> Result<()> {
        for (entry, change) in j.receipt.entries.iter().zip(&j.changes.changes) {
            if let (Some(name), Some(before)) = (&entry.backup, &change.before) {
                match self.load::<NodeState>(name)? {
                    Some(node) if Some(node.sha256()) == entry.before => {}
                    // The journal is still authoritative. Repair a missing copy,
                    // but never overwrite an unexpected one.
                    None => self.save("backup", name, before)?,
                    Some(_) => return Err(corrupt()),
                }
            }
        }
        Ok(())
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
            Some(name) => self.load(&name)?,
            None => None,
        };
        if node_sha256(&node) != entry.before {
            return Err(corrupt());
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
        )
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
        let receipt: Receipt = self.load(name)?.ok_or_else(corrupt)?;
        if !valid_id(&receipt.id) || !name.ends_with(&format!("-{}.json", receipt.id)) {
            return Err(corrupt());
        }
        Ok(receipt)
    }

    pub(super) fn finish(&self, j: &Journal, complete: bool) -> Result<()> {
        let name = format!("receipt-{:020}-{}.json", j.seq, j.receipt.id);
        let existing: Option<Receipt> = self.load(&name)?;
        if let Some(r) = existing {
            if r != j.receipt {
                return Err(changed());
            }
            if complete {
                nodes::sync_parent(&self.dir.join(&name))?;
            } else {
                self.replace("withdraw", &self.dir.join(name), &encoded(&r)?, &None, "")?;
            }
        } else if complete {
            self.save("receipt", &name, &j.receipt)?;
        }
        self.clear(j)
    }
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.get_version_num() == 4 && uuid.to_string() == id)
}

pub(super) fn temp_path(j: &Journal, index: usize) -> PathBuf {
    j.changes.changes[index]
        .path
        .with_file_name(format!(".continuo-{}-{index}.tmp", j.receipt.id))
}
