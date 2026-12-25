//! Permanent takeover backup & durable takeover state under `<config>/state/takeover/`.
//!
//! Per `docs/format-v1.md` §8:
//! * `state/takeover/<batch>/backup.json` holds ONLY the nodes Continuo touches during takeover,
//!   along with pre-takeover link targets, ownership, legacy entry states, merge driver digests,
//!   worktree commit, and ledger digest. It is PERMANENT (excluded from backup rotation).
//! * `state/takeover/state.json` holds active/completed/reverted batches, background write pause
//!   status, controllable legacy pause status, any `RevertIncomplete` («退回未完成») freeze,
//!   post-takeover legacy writeback alerts & paused targets, and the in-flight takeover journal.
//! * Raw backup bytes stay private on disk (0600, dirs 0700) and are never leaked in `Debug`,
//!   previews, reports, or errors.
use super::legacy::LegacyEntry;
use crate::{
    v2::{
        contract::{
            digest_json,
            limits::{Limit, TAKEOVER, TAKEOVER_BACKUP},
            node_sha256,
            plan::dir_mode_changed,
            redact::redact,
            Code, Instance, LocalPaths, NodeState, Ownership, TxLock,
        },
        effective::{same_place, Ledger},
        writer::Writer,
    },
    Result,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const STATE_FILE: &str = "state.json";
const BACKUP_FILE: &str = "backup.json";
/// Left free by a backup that is new: it gets the ID of its receipt after everything is written.
const RECEIPT_ROOM: usize = 4096;

pub fn root(paths: &LocalPaths) -> PathBuf {
    paths.takeover_state()
}

pub(crate) fn state_file(paths: &LocalPaths) -> PathBuf {
    root(paths).join(STATE_FILE)
}

pub fn batch_dir(paths: &LocalPaths, batch_id: &str) -> Result<PathBuf> {
    validate_batch_id(batch_id)?;
    Ok(root(paths).join(batch_id))
}

pub fn backup_file(paths: &LocalPaths, batch_id: &str) -> Result<PathBuf> {
    Ok(batch_dir(paths, batch_id)?.join(BACKUP_FILE))
}

pub fn validate_batch_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !id.starts_with('-');
    if ok {
        Ok(())
    } else {
        Err(Code::InvalidParams.err("invalid takeover batch ID"))
    }
}

#[derive(Serialize, Deserialize)]
struct Checked<T> {
    digest: String,
    data: T,
}

/// Snapshot of a merge driver or companion driver config verified before and after takeover/revert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverSnapshot {
    pub id: String,
    pub path: PathBuf,
    pub sha256: String,
}

/// One backed-up node (raw bytes/mode/link target stored ONLY in the 0600 permanent backup file).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackedNode {
    pub path: PathBuf,
    pub before: Option<NodeState>,
    /// Expected `NodeState::sha256` after takeover (used for verification & revert conflict checks).
    pub after_sha256: Option<String>,
    /// Permissions a directory has after takeover. Earlier backups do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_mode: Option<u32>,
    pub targets: Vec<String>,
}

impl BackedNode {
    /// `node` is what the takeover left here.
    pub fn left(&self, node: &Option<NodeState>) -> bool {
        node_sha256(node) == self.after_sha256 && !dir_mode_changed(node.as_ref(), self.after_mode)
    }
}

// Never dump raw bytes (which might hold pre-takeover native secrets) in Debug logs.
impl std::fmt::Debug for BackedNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackedNode")
            .field("path", &self.path)
            .field("before_sha256", &node_sha256(&self.before))
            .field("after_sha256", &self.after_sha256)
            .field("targets", &self.targets)
            .finish()
    }
}

/// Permanent pre-takeover backup for one batch (`state/takeover/<batch_id>/backup.json`).
/// Permanently excluded from retention/rotation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverBackup {
    pub batch_id: String,
    pub created_at: u64,
    /// Permanent flag: never rotated or auto-deleted.
    pub permanent: bool,
    pub repo_id: String,
    pub layout: String,
    pub commit: String,
    /// Active worktree commit before takeover (may be `None` or an earlier commit).
    pub worktree_commit_before: Option<String>,
    /// `effective.json` digest before takeover (`None` if no ledger existed yet).
    pub ledger_before: Option<String>,
    /// `Writer` receipt ID created by this takeover batch (set once apply succeeds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
    /// C4 `Switch` journal ID created for this takeover batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_id: Option<String>,
    /// ONLY the native nodes Continuo touches (never whole shared directories or auto-memory).
    pub nodes: Vec<BackedNode>,
    /// Original symlink targets recorded before takeover (`path -> original raw target`).
    pub original_links: BTreeMap<PathBuf, PathBuf>,
    /// Full ownership map before takeover.
    pub ownership_before: Ownership,
    /// Legacy entries and their original states before takeover.
    pub legacy_entries: Vec<LegacyEntry>,
    /// Verified merge driver & companion driver digests before takeover.
    pub drivers: Vec<DriverSnapshot>,
}

impl std::fmt::Debug for TakeoverBackup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TakeoverBackup")
            .field("batch_id", &self.batch_id)
            .field("permanent", &self.permanent)
            .field("commit", &self.commit)
            .field("nodes", &self.nodes.len())
            .field("links", &self.original_links.len())
            .finish()
    }
}

/// Safe public metadata view of a permanent backup (zero raw file bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverBackupMeta {
    pub batch_id: String,
    pub path: PathBuf,
    pub created_at: u64,
    pub permanent: bool,
    pub layout: String,
    pub commit: String,
    pub receipt_id: Option<String>,
    pub switch_id: Option<String>,
    pub node_count: usize,
    pub backed_paths: Vec<PathBuf>,
    pub original_links: BTreeMap<PathBuf, PathBuf>,
    pub legacy_entries: Vec<LegacyEntry>,
    pub drivers: Vec<DriverSnapshot>,
}

impl TakeoverBackup {
    pub fn meta(&self, path: PathBuf) -> TakeoverBackupMeta {
        TakeoverBackupMeta {
            batch_id: self.batch_id.clone(),
            path,
            created_at: self.created_at,
            permanent: self.permanent,
            layout: self.layout.clone(),
            commit: self.commit.clone(),
            receipt_id: self.receipt_id.clone(),
            switch_id: self.switch_id.clone(),
            node_count: self.nodes.len(),
            backed_paths: self.nodes.iter().map(|n| n.path.clone()).collect(),
            original_links: self.original_links.clone(),
            legacy_entries: self.legacy_entries.clone(),
            drivers: self.drivers.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    /// Takeover completed, verified, and writer switched to Continuo.
    Active,
    /// Takeover failed mid-way and rolled back cleanly to pre-takeover state.
    RolledBack,
    /// Explicit overall revert (`local.takeover_revert`) completed and verified cleanly.
    Reverted,
    /// Rollback or revert encountered external modification; scene preserved, both writers paused.
    RevertIncomplete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchRecord {
    pub batch_id: String,
    pub layout: String,
    pub commit: String,
    pub targets: Vec<String>,
    pub status: BatchStatus,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_id: Option<String>,
    pub backup_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalKind {
    Takeover,
    Revert,
}

/// In-flight journal persisted BEFORE pausing legacy entries or writing any native file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverJournal {
    pub batch_id: String,
    pub kind: JournalKind,
    pub binding: String,
    pub commit: String,
    pub started_at: u64,
    pub pre_background_paused: bool,
    pub pre_legacy_entries: Vec<LegacyEntry>,
    pub backup_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_id: Option<String>,
    /// For a revert: paths the confirmed plan leaves as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<PathBuf>,
    /// For a revert: landings it gives back that were not given back before. They are on record
    /// before anything is written, and leave the record again when the attempt is undone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub given_back: Vec<String>,
    /// Files somebody else changed before the attempt came to them: they stay as they are when it
    /// is undone. On record before the writer's own journal goes, which alone could tell it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<PathBuf>,
}

/// A landing the person gave back with a whole takeover batch: nothing is written there by
/// itself until they apply it or take it over again and that succeeds. Known on this machine
/// only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenBack {
    pub target: String,
    pub batch_id: String,
    pub at: u64,
    /// Where it was, so that the same place under another name in the layout is given back too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<Instance>,
}

impl GivenBack {
    fn is(&self, target: &str, at: &Instance) -> bool {
        self.target == target || self.instance.as_ref().is_some_and(|i| same_place(i, at))
    }
}

/// Recorded when rollback or explicit revert encounters external edits or verification failure.
/// Both Continuo's background writes and controllable legacy entries remain paused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertIncomplete {
    pub batch_id: String,
    /// Always `"退回未完成"`.
    pub label: String,
    pub reason: String,
    pub paths: Vec<PathBuf>,
    pub recorded_at: u64,
}

/// Alert recorded when legacy markers or pre-takeover link targets reappear after takeover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WritebackAlert {
    pub batch_id: String,
    pub path: PathBuf,
    pub targets: Vec<String>,
    pub marker: String,
    pub observed_digest: Option<String>,
    pub detected_at: u64,
}

/// Durable takeover state stored at `<config>/state/takeover/state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TakeoverState {
    /// Active writer has switched to Continuo (`true` ONLY after full readback & receipt).
    #[serde(default)]
    pub writer_switched: bool,
    /// Continuo's own background automatic writes are paused.
    #[serde(default)]
    pub background_paused: bool,
    /// Controllable legacy automatic entries are currently paused.
    #[serde(default)]
    pub legacy_paused: bool,
    /// Active batch ID when `writer_switched` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_batch: Option<String>,
    /// In-flight takeover or revert journal (cleared once finalized).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<TakeoverJournal>,
    /// Set when a rollback or explicit revert met external edits and could not finish safely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert_incomplete: Option<RevertIncomplete>,
    /// Landings paused because legacy markers were written back after takeover.
    #[serde(default)]
    pub paused_targets: BTreeSet<String>,
    /// Recorded writeback alerts (observed states preserved).
    #[serde(default)]
    pub writeback_alerts: Vec<WritebackAlert>,
    /// Landings given back. One that was written again since stays here until something else is
    /// given back: `Ledger::resumed` has the end of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub given_back: Vec<GivenBack>,
    /// Links that led into the active worktree before a takeover and lead to a held copy since
    /// the revert: link → copy. The copies stay: they are the person's content now, and a later
    /// takeover's backup may lead there again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fixed_links: BTreeMap<PathBuf, PathBuf>,
    /// A revert took the active worktree back; one round brings it to the library's latest
    /// commit again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catch_up: bool,
    /// Something was taken over here, but this record was gone: which landings were given back
    /// is not known, so nothing is written by itself until a takeover makes a new record.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lost: bool,
    /// History of all takeover batches (oldest first).
    #[serde(default)]
    pub batches: Vec<BatchRecord>,
}

impl BatchRecord {
    /// `local.takeover_revert` can give this batch back, or finish an earlier attempt to.
    pub fn revertible(&self) -> bool {
        matches!(
            self.status,
            BatchStatus::Active | BatchStatus::RevertIncomplete
        )
    }
}

impl TakeoverState {
    pub fn batch(&self, batch_id: &str) -> Option<&BatchRecord> {
        self.batches.iter().find(|b| b.batch_id == batch_id)
    }

    pub fn batch_mut(&mut self, batch_id: &str) -> Option<&mut BatchRecord> {
        self.batches.iter_mut().find(|b| b.batch_id == batch_id)
    }

    pub fn is_target_paused(&self, target_id: &str) -> bool {
        self.paused_targets.contains(target_id)
    }

    /// The last time the person gave back the landing `target` at `instance`, ended or not:
    /// `effective::standing` says which.
    pub fn given_back(&self, target: &str, instance: &Instance) -> Option<&GivenBack> {
        self.given_back.iter().find(|g| g.is(target, instance))
    }

    /// Record that `landings` are given back with `batch_id`. Returns those that were not yet;
    /// `ledger` says which were written again since an earlier time.
    pub(super) fn give_back(
        &mut self,
        batch_id: &str,
        at: u64,
        ledger: &Ledger,
        landings: Vec<(String, Option<Instance>)>,
    ) -> Vec<String> {
        self.given_back.retain(|g| ledger.gave_back(g));
        let mut added = Vec::new();
        for (target, instance) in landings {
            if self.given_back.iter().any(|g| g.target == target) {
                continue;
            }
            added.push(target.clone());
            self.given_back.push(GivenBack {
                target,
                batch_id: batch_id.to_owned(),
                at,
                instance,
            });
        }
        added
    }

    /// The attempt that recorded `added` was undone.
    pub(super) fn take_back(&mut self, added: &[String]) {
        self.given_back.retain(|g| !added.contains(&g.target));
    }

    pub fn fixed_copies(&self) -> BTreeSet<PathBuf> {
        self.fixed_links.values().cloned().collect()
    }
}

fn damaged(msg: &str) -> crate::Error {
    Code::Io.err(msg)
}

fn read_checked<T: Serialize + DeserializeOwned>(path: &Path, limit: &Limit) -> Result<Option<T>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() {
        return Err(damaged("takeover state file is not a regular file"));
    }
    if meta.len() > limit.most {
        return Err(limit.unreadable(path, meta.len()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o177 != 0 {
            return Err(damaged("takeover state file permissions are too wide"));
        }
    }
    let bytes = fs::read(path)?;
    let checked: Checked<T> =
        serde_json::from_slice(&bytes).map_err(|_| damaged("takeover state file is damaged"))?;
    if checked.digest != digest_json(&checked.data)? {
        return Err(damaged("takeover state file checksum mismatch"));
    }
    Ok(Some(checked.data))
}

fn write_checked<T: Serialize + DeserializeOwned>(
    lock: &TxLock,
    path: &Path,
    data: &T,
    limit: &Limit,
    spare: usize,
) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Code::OutOfScope.err("missing parent directory for takeover state"))?;
    lock.guard().verify(dir)?;
    lock.guard().create_dir_all(dir)?;
    let checked = Checked {
        digest: digest_json(data)?,
        data,
    };
    let bytes = serde_json::to_vec(&checked)?;
    limit.room(path, bytes.len() + spare)?;
    let tmp = dir.join(format!(".takeover-{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let res = (|| -> Result<()> {
        let mut f = options.open(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res?;
    // Read back and verify integrity before returning.
    let read_back: Option<T> = read_checked(path, limit)?;
    if read_back.is_none() {
        return Err(damaged("takeover state file vanished on read-back"));
    }
    Ok(())
}

/// Read-only load of `state/takeover/state.json`. Never writes anything. A machine without the
/// file was never taken over, unless a backup or a receipt says otherwise.
pub fn load_state(paths: &LocalPaths) -> Result<TakeoverState> {
    Ok(match read_checked(&state_file(paths), &TAKEOVER)? {
        Some(state) => state,
        None => TakeoverState {
            lost: taken_over_before(paths)?,
            ..TakeoverState::default()
        },
    })
}

fn taken_over_before(paths: &LocalPaths) -> Result<bool> {
    match fs::read_dir(root(paths)) {
        Ok(entries) => {
            for entry in entries {
                if entry?.path().join(BACKUP_FILE).exists() {
                    return Ok(true);
                }
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let switches = Writer::new(paths).switch_receipts()?;
    Ok(switches
        .iter()
        .any(|r| r.switch.kind.starts_with("local.takeover")))
}

/// Save `state/takeover/state.json` atomically under `TxLock`.
pub fn save_state(lock: &TxLock, state: &TakeoverState) -> Result<()> {
    let mut sanitized = state.clone();
    if let Some(inc) = &mut sanitized.revert_incomplete {
        inc.reason = redact(&inc.reason);
    }
    for alert in &mut sanitized.writeback_alerts {
        alert.marker = redact(&alert.marker);
    }
    write_checked(lock, &state_file(lock.paths()), &sanitized, &TAKEOVER, 0)
}

/// Read-only load of a permanent takeover backup.
pub fn load_backup(paths: &LocalPaths, batch_id: &str) -> Result<Option<TakeoverBackup>> {
    let path = backup_file(paths, batch_id)?;
    read_checked(&path, &TAKEOVER_BACKUP)
}

/// Persist and read-back-verify a permanent takeover backup under `state/takeover/<batch_id>/`.
pub fn save_backup(lock: &TxLock, backup: &TakeoverBackup) -> Result<PathBuf> {
    let path = backup_file(lock.paths(), &backup.batch_id)?;
    let spare = backup.receipt_id.as_ref().map_or(RECEIPT_ROOM, |_| 0);
    write_checked(lock, &path, backup, &TAKEOVER_BACKUP, spare)?;
    Ok(path)
}

/// The round after a revert was tried ([`TakeoverState::catch_up`]).
pub fn caught_up(lock: &TxLock) -> Result<()> {
    let mut state = load_state(lock.paths())?;
    if state.catch_up {
        state.catch_up = false;
        save_state(lock, &state)?;
    }
    Ok(())
}
