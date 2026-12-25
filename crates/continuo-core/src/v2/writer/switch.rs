//! C4 · worktree switch journal (core-model 7.6 「写入和失败恢复」).
//!
//! One apply round touches three things that are each atomic on their own: native nodes and
//! the effective ledger (one `Writer::apply`), the active worktree (one detached checkout) and
//! this journal's receipt. Before the first link or node changes, the round persists a
//! `Switch` with everything a restart needs to finish or undo it: the old and new checkout,
//! every managed node with its digests before and after (the bytes are in the writer's own
//! journal and backups), the links that change, the frozen entries, the effective baseline
//! (ledger digest) and the expected new state. The round is complete only when a switch receipt
//! is on disk; then the journal is cleared. Recovery itself lives in `sync` (it needs Git and the
//! ledger); this module only stores, lists and clears records, through the writer's own
//! same-directory temp file, fsync, rename and read-back.
use super::{nodes, Writer};
use crate::{
    v2::contract::{digest_json, Code, NodeState, TxLock},
    Result,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;

const JOURNAL: &str = "switch.json";
const RECEIPT_PREFIX: &str = "switch-receipt-";

/// A managed node of the round with its digests (`NodeState::sha256`) before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchNode {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A managed link the round re-points (reader of the active worktree or of a held copy).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchLink {
    pub path: PathBuf,
    pub before: Option<PathBuf>,
    pub after: Option<PathBuf>,
}

/// Write-ahead record of one apply round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    /// UUIDv4.
    pub id: String,
    /// What the round does: `round`, `decide`, `undo`.
    pub kind: String,
    /// Digest of the whole round plan; used for the two-failures stop.
    pub plan: String,
    pub worktree: PathBuf,
    /// Commit the active worktree had when the round started.
    pub from: Option<String>,
    /// Commit the round moves the worktree to; `None` keeps it where it is.
    pub to: Option<String>,
    /// `Changeset::digest()` of the native transaction (managed nodes and the ledger).
    pub changeset: String,
    /// Writer receipts that existed when the round started; a newer receipt with
    /// `changeset` proves the native transaction completed.
    pub receipts_before: usize,
    pub nodes: Vec<SwitchNode>,
    pub links: Vec<SwitchLink>,
    /// Frozen entries (display keys) after the round.
    pub held: Vec<String>,
    /// Ledger bytes digest before and after (the effective baseline and the expected state).
    pub ledger: SwitchNode,
    /// Apply record this round wrote, if any (D1: `local.rollback` routes the round's writer
    /// receipt to `sync.undo_apply` of this record instead of restoring bytes itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
}

/// Outcome of a journaled round, kept after the journal is cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchOutcome {
    /// Native nodes, ledger and worktree reached the planned state.
    Completed,
    /// Nothing of the round is live; the worktree is back at `from`.
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchReceipt {
    pub switch: Switch,
    pub outcome: SwitchOutcome,
    /// Seconds since the epoch, as given by the caller.
    pub at: u64,
}

#[derive(Serialize, Deserialize)]
struct Checked<T> {
    digest: String,
    data: T,
}

fn damaged() -> crate::Error {
    Code::Io.err("the switch journal is incomplete or damaged; keep it and resolve by hand")
}

/// A receipt that cannot be read, by name: it is put right, or put back, by hand.
fn unreadable(name: &str) -> crate::Error {
    Code::Io.err(format!(
        "切换回执「{name}」不完整或已损坏。先别删，把完好的那一份放回去就能继续"
    ))
}

fn temp_name() -> String {
    format!(".continuo-{}.tmp", uuid::Uuid::new_v4())
}

fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|u| u.get_version_num() == 4 && u.to_string() == id)
}

impl Writer {
    fn read_checked<T: Serialize + DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        match nodes::read(&self.dir.join(name))? {
            None => Ok(None),
            Some(NodeState::File { content, mode }) if mode & 0o177 == 0 => {
                let record: Checked<T> = serde_json::from_slice(&content).map_err(|_| damaged())?;
                if record.digest != digest_json(&record.data)? {
                    return Err(damaged());
                }
                Ok(Some(record.data))
            }
            _ => Err(damaged()),
        }
    }

    fn node_of<T: Serialize>(data: &T) -> Result<Option<NodeState>> {
        let checked = Checked {
            digest: digest_json(data)?,
            data,
        };
        Ok(Some(NodeState::file_mode(
            serde_json::to_vec(&checked).map_err(|_| damaged())?,
            0o600,
        )))
    }

    /// The pending switch journal, if a round did not finish.
    pub fn switch_pending(&self) -> Result<Option<Switch>> {
        let journal: Option<Switch> = self.read_checked(JOURNAL)?;
        if journal.as_ref().is_some_and(|j| !valid_id(&j.id)) {
            return Err(damaged());
        }
        Ok(journal)
    }

    /// Persist the journal before the round's first native or link change. Refused while
    /// another round is pending.
    pub fn begin_switch(&self, lock: &TxLock, switch: &Switch) -> Result<()> {
        self.check_lock(lock)?;
        if !valid_id(&switch.id) {
            return Err(Code::Internal.err("invalid switch journal ID"));
        }
        if self.switch_pending()?.is_some() {
            return Err(Code::JournalPending.err("an earlier apply round is still pending"));
        }
        self.checkpoint("switch", "begin")?;
        nodes::private_dir(&self.dir)?;
        self.replace(
            "switch",
            &self.dir.join(JOURNAL),
            &None,
            &Self::node_of(switch)?,
            &temp_name(),
            None,
        )
    }

    /// Write the switch receipt, then clear the journal. A receipt that is already there for
    /// this journal (a crash between the two steps) is accepted as it is.
    pub fn finish_switch(
        &self,
        lock: &TxLock,
        switch: &Switch,
        outcome: SwitchOutcome,
        at: u64,
    ) -> Result<SwitchReceipt> {
        self.check_lock(lock)?;
        if self.switch_pending()?.as_ref() != Some(switch) {
            return Err(Code::PlanChanged.err("the pending switch journal changed"));
        }
        let name = format!("{RECEIPT_PREFIX}{}.json", switch.id);
        let receipt = match self.switch_receipt(&switch.id)? {
            Some(existing) if existing.switch == *switch && existing.outcome == outcome => existing,
            Some(_) => return Err(damaged()),
            None => {
                let receipt = SwitchReceipt {
                    switch: switch.clone(),
                    outcome,
                    at,
                };
                self.checkpoint("switch", "receipt")?;
                self.replace(
                    "switch",
                    &self.dir.join(&name),
                    &None,
                    &Self::node_of(&receipt)?,
                    &temp_name(),
                    None,
                )?;
                receipt
            }
        };
        self.checkpoint("switch", "clear")?;
        self.replace(
            "switch",
            &self.dir.join(JOURNAL),
            &Self::node_of(switch)?,
            &None,
            "",
            None,
        )?;
        Ok(receipt)
    }

    /// The receipt of the round `id`, whatever became of the receipts of others.
    pub fn switch_receipt(&self, id: &str) -> Result<Option<SwitchReceipt>> {
        let name = format!("{RECEIPT_PREFIX}{id}.json");
        if !valid_id(id) {
            return Err(unreadable(&name));
        }
        let receipt: Option<SwitchReceipt> =
            self.read_checked(&name).map_err(|_| unreadable(&name))?;
        match receipt {
            Some(receipt) if receipt.switch.id != id => Err(unreadable(&name)),
            receipt => Ok(receipt),
        }
    }

    /// Completed and rolled-back rounds, oldest first.
    pub fn switch_receipts(&self) -> Result<Vec<SwitchReceipt>> {
        let mut out = Vec::new();
        for name in nodes::names(&self.dir)? {
            let name = name.to_str().ok_or_else(damaged)?;
            if let Some(id) = name
                .strip_prefix(RECEIPT_PREFIX)
                .and_then(|n| n.strip_suffix(".json"))
            {
                out.push(self.switch_receipt(id)?.ok_or_else(|| unreadable(name))?);
            }
        }
        out.sort_by(|a, b| (a.at, &a.switch.id).cmp(&(b.at, &b.switch.id)));
        Ok(out)
    }

    /// Current digest of a native node, for recovery decisions (no follow of a final link).
    pub fn node_digest(&self, path: &std::path::Path) -> Result<Option<String>> {
        Ok(nodes::read(path)?.as_ref().map(NodeState::sha256))
    }

    /// [`Self::node_digest`] of one of the nodes `managed` that were written together: absent
    /// while one of them above it is a link, instead of being looked up through it.
    pub fn digest_among(
        &self,
        managed: &std::collections::BTreeSet<&std::path::Path>,
        path: &std::path::Path,
    ) -> Result<Option<String>> {
        Ok(nodes::read_among(managed, path)?
            .as_ref()
            .map(NodeState::sha256))
    }
}
