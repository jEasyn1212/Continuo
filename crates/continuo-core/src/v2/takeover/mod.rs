//! C5 · three-agent atomic takeover & full revert (`docs/plan-m1.md` C5, `core-model-v2.md` §8.2).
//!
//! Takes over all three first-party agents (`claude-code`, `codex`, `hermes` — all seven
//! instruction landings, skills, verified third-party snapshots, MCP connections, links, legacy
//! entries, and ownership) in ONE single-page preview, ONE local interactive confirmation, and
//! ONE atomic transaction reusing A3 (`Writer`) and C4 (`Switch`, `effective::Ledger`,
//! `effective::held`, `effective::exec`, `effective::status::Status`).
//!
//! No second transaction engine is introduced:
//! * Every native file, link, held copy, and `effective.json` write runs through A3 `Writer::apply`
//!   inside a C4 `Writer::begin_switch` / `finish_switch` journal.
//! * Any failure rolls back the entire batch through A3 `Writer::recover` / `Writer::rollback_plan`
//!   and C4 switch recovery, verifies bytes, modes, ownership, links, worktree HEAD, ledger, and
//!   merge drivers, and ONLY THEN restores controllable legacy entries.
//! * Pushed import commits are NEVER reverted or rewritten.
//! * Any external modification encountered during rollback or explicit revert preserves the scene
//!   untouched, marks `"退回未完成"` (`RevertIncomplete`), and keeps BOTH Continuo's background
//!   writes and controllable legacy entries paused.
//! * Manual legacy entries (`me sync`, my-hub 同步按钮, `link-skills`, `link-rules`, `sync-all`)
//!   are documented step-by-step in the wizard; Continuo never modifies old repos, never stops
//!   services, and never claims to disable manual commands. If legacy markers reappear after
//!   takeover, `detect_writeback` raises an alert and pauses the affected landings.
//! * Hermes automatic memory (`memories/`) is strictly zero-read and zero-write.
mod aside;
pub mod legacy;
pub mod plan;
mod revert;
mod skills;
pub mod store;
pub mod verify;

pub use aside::Unwritable;
pub use legacy::{
    default_manual_entries, tool_of, LegacyBlock, LegacyController, LegacyEntry, LegacyEntryKind,
    LegacyEntryState, ManualOnlyLegacy, MY_HUB_END, MY_HUB_SKILL_MARKERS, MY_HUB_START,
    MY_SKILLS_END, MY_SKILLS_START,
};
pub(crate) use plan::agent_name;
pub use plan::{
    Blocker, BlockerKind, LandingReadiness, LinkBehind, LinkPreview, OwnershipPreview,
    ResourcePreview, Skipped, TakeoverLanding, TakeoverPreview, TargetPreview,
    UnverifiedCapability, Without,
};
pub use store::{
    BatchRecord, BatchStatus, DriverSnapshot, JournalKind, RevertIncomplete, TakeoverBackupMeta,
    TakeoverJournal, TakeoverState, WritebackAlert,
};
pub use verify::DriverCheck;

use revert::paused_by;

use crate::{
    v2::{
        adapter::{
            host::{self, AdapterHost},
            onlookers::Onlooker,
            planner::KnownReader,
            transforms::{self, swap},
        },
        contract::{
            authorize, digest_json, node_sha256, plan::dir_mode_changed, redact::redact, Caller,
            Changeset, Code, Confirm, Confirmation, ConfirmationBinding, Effect, EffectKind,
            Effects, FileChange, LocalPaths, NodeState, Ownership, PathGuard, Receipt, Recovery,
            RecoveryReport, TxLock,
        },
        effective::{exec::MergeDriver, status::Status, Ledger},
        git::publish::Staging,
        secrets::grants::Due,
        writer::{Found, Switch, SwitchLink, SwitchNode, SwitchOutcome, Writer},
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Why a write failed: the place and what helps there, when it was just one, which `details` get
/// too (`AdapterHost::placed`).
fn because(cause: &crate::Error, details: &mut serde_json::Value) -> String {
    let of = |name: &str| cause.details.as_ref()?.get(name)?.as_str();
    let (Some(path), Some(reason)) = (of("path"), of("reason")) else {
        return cause.message.clone();
    };
    details["target"] = serde_json::json!(of("target"));
    details["path"] = serde_json::json!(path);
    details["reason"] = serde_json::json!(reason);
    format!("{path}：{reason}")
}

const REVERT_INCOMPLETE_LABEL: &str = "退回未完成";
pub(in crate::v2) const NOT_YET: &str = "还不能换过去，请先解决下面的问题，再重新预览";
/// The same for a takeover that stopped halfway: it goes on with giving the batch back too.
const TAKEOVER_INCOMPLETE_LABEL: &str = "接管未完成";

fn label(kind: JournalKind) -> &'static str {
    match kind {
        JournalKind::Takeover => TAKEOVER_INCOMPLETE_LABEL,
        JournalKind::Revert => REVERT_INCOMPLETE_LABEL,
    }
}

/// Host-supplied inputs for takeover (mirroring C4 `sync::Hooks`).
pub trait Hooks {
    /// The reviewed commit in staging to take over (default: staging `main` HEAD).
    fn commit(&self) -> Result<String>;
    /// Selected layout ID.
    fn layout(&self) -> Result<String>;
    /// Every landing resolved at `commit` (from B2 layout expansion + B1 composition).
    fn landings(&self, commit: &str) -> Result<Vec<TakeoverLanding>>;
    /// Controller for legacy tool entries (default: Mini's five manual-only entries).
    fn legacy(&self) -> &dyn LegacyController;
    /// Configured `[merge_drivers]` from `local.toml`.
    fn drivers(&self) -> Result<Vec<MergeDriver>> {
        Ok(Vec::new())
    }
    /// Monitored external driver files (e.g. fake task repo merge driver in isolated tests).
    fn driver_checks(&self) -> Result<Vec<DriverCheck>> {
        Ok(Vec::new())
    }
    /// Additional known readers of shared directories.
    fn known_readers(&self) -> Vec<KnownReader> {
        Vec::new()
    }
    /// Agents of this machine that are not taken over with `taken`, with what they read. Asked
    /// after [`Self::landings`].
    fn onlookers(
        &self,
        _taken: &BTreeSet<String>,
        _ledger: &Ledger,
        _owned: &Ownership,
    ) -> Result<Vec<Onlooker>> {
        Ok(Vec::new())
    }
    /// Folders the person let an import of this library read on this machine: what a link leads
    /// to may be compared there too.
    fn approved_sources(&self, _repo_id: &str) -> Result<Vec<PathBuf>> {
        Ok(Vec::new())
    }
    /// Links the person chose to have moved away although nobody could check them, as the
    /// blockers of a preview name them.
    fn replace_links(&self) -> BTreeSet<PathBuf> {
        BTreeSet::new()
    }
    /// Agents the person goes on without this time. Counts only for one whose blocker has
    /// [`Blocker::may_skip`]; nothing of it is written.
    fn skip(&self) -> BTreeSet<String> {
        BTreeSet::new()
    }
    /// For links a revert points at a copy of their own whose content was edited since
    /// ([`EditedCopy`]): what the person chose for each.
    fn copies(&self) -> BTreeMap<PathBuf, CopyChoice> {
        BTreeMap::new()
    }
    /// What was released for landings nobody may write yet, for the takeover that opens them.
    fn due(&self, _opening: &BTreeSet<String>) -> Result<Option<Due>> {
        Ok(None)
    }
    /// The way back for a takeover that failed after everything was written.
    fn undo(&self, writer: &Writer, receipt: &str) -> Result<Changeset> {
        writer.rollback_plan(receipt)
    }
    /// Files a revert finds changed since the takeover that the person wants back as they were
    /// before it ([`RevertPreview::restorable`]); what they hold now is kept as a backup.
    fn restore(&self) -> BTreeSet<PathBuf> {
        BTreeSet::new()
    }
    /// Agents a complete takeover has to include when this machine has them (default: all three
    /// M1 first-party agents).
    fn required_agents(&self) -> Vec<String> {
        vec!["claude-code".into(), "codex".into(), "hermes".into()]
    }
    /// Why a required agent is not among the landings of this commit, asked after
    /// [`Self::landings`]. Only what is certainly not installed is passed over; everything else
    /// stops the takeover, with what to do about it.
    fn without(&self, agent: &str) -> Result<Without> {
        Ok(Without::Blocked {
            target: None,
            detail: format!("缺少必需的 agent 配置：{agent}"),
            leftover: None,
        })
    }
    /// Deterministic test interruption points (`after_pause`, `after_wait_idle`, `after_backup`,
    /// `after_switch_begin`, `before_apply`, `after_apply`, `after_checkout`, `after_readback`,
    /// `before_recovery`, `before_revert_apply`, `after_revert_apply`, `after_revert_checkout`).
    #[doc(hidden)]
    fn fault(&self, _step: &str) -> bool {
        false
    }
}

/// Three-agent takeover coordinator bound to one local environment.
pub struct Takeover<'a> {
    pub paths: &'a LocalPaths,
    pub guard: &'a PathGuard,
    pub staging: &'a Staging,
    pub writer: &'a Writer,
    pub host: &'a AdapterHost,
    pub worktree: &'a Path,
    pub hooks: &'a dyn Hooks,
    /// Seconds since the epoch, supplied by the caller.
    pub now: u64,
}

/// Result of a completed three-agent takeover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverReport {
    pub batch_id: String,
    pub layout: String,
    pub commit: String,
    pub receipt_id: Option<String>,
    pub switch_id: String,
    pub backup_path: PathBuf,
    pub writer_switched: bool,
    pub targets: Vec<String>,
    pub written_paths: Vec<PathBuf>,
    pub reload_required: Vec<String>,
    pub manual_steps: Vec<String>,
    pub unverified_native_capabilities: Vec<UnverifiedCapability>,
}

/// What a link leads to after a revert when its copy was edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyChoice {
    /// The copy with those edits.
    Edited,
    /// Another copy, as it was before the takeover. The edited one stays where it is.
    Original,
}

/// A link that would lead to a copy of its own content which somebody edited since an earlier
/// revert made it. The edits are in no library; the person says which content the link shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditedCopy {
    pub link: PathBuf,
    /// The edited copy.
    pub copy: PathBuf,
    /// What is not as it was in it.
    pub files: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<CopyChoice>,
}

/// Read-only preview of giving one takeover batch back (`local.takeover_revert`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertPreview {
    pub batch_id: String,
    pub ready: bool,
    /// Paths that are neither as the takeover left them nor as they were before it; NEVER
    /// overwritten unless the person asks for exactly that one. The revert is ready once each
    /// is put back or named in `keep` or `restore`.
    pub external_conflicts: Vec<PathBuf>,
    /// Those of `external_conflicts` that nobody edited, or not only: they cannot be written now, or
    /// are a directory that is not there.
    /// Mending one is enough; a directory named in `keep` keeps what is below it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unwritable: Vec<Unwritable>,
    /// Those of `external_conflicts` that `restore` may name: files whose earlier content can
    /// take the place of what is there now.
    #[serde(default)]
    pub restorable: Vec<PathBuf>,
    /// The requested `restore`: what they hold now goes to the backup of this revert.
    #[serde(default)]
    pub replaced: Vec<PathBuf>,
    /// Files an interrupted write has written, which go back to what they were before it first.
    #[serde(default)]
    pub taken_back: Vec<PathBuf>,
    /// Files the takeover changed that are already back as they were before it.
    #[serde(default)]
    pub already_restored: Vec<PathBuf>,
    /// Left as they are: the requested `keep` and directories that still hold something.
    #[serde(default)]
    pub kept: Vec<PathBuf>,
    pub plan: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ConfirmationBinding>,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub restore_paths: Vec<PathBuf>,
    /// Automatic entries the takeover paused; giving the batch back starts them again.
    pub legacy_entries_to_restore: Vec<LegacyEntry>,
    /// Entries only a person runs. Continuo never stopped them and does not start them.
    #[serde(default)]
    pub legacy_entries_manual: Vec<LegacyEntry>,
    /// Landings nothing is written to by itself after this revert, until the person applies
    /// them or takes them over again.
    #[serde(default)]
    pub gives_back: Vec<String>,
    /// Agents nothing is written for whose own file is a link to one that goes back, in words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_along: Vec<String>,
    /// Links that led into the active worktree: put back leading to a held copy with the same
    /// content, since the worktree follows the library again.
    #[serde(default)]
    pub fixed_links: Vec<PathBuf>,
    /// Copies of such links that were edited: each needs a choice before the revert is ready.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited_copies: Vec<EditedCopy>,
    /// Where the files from before the takeover are kept, also afterwards.
    #[serde(default)]
    pub backup_path: PathBuf,
}

/// A file whose content a revert replaced on request, and where that content is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaced {
    pub path: PathBuf,
    /// `None` when there was no file any more.
    pub backup: Option<PathBuf>,
}

/// Result of a completed, verified explicit revert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertReport {
    pub batch_id: String,
    pub receipt_id: Option<String>,
    pub switch_id: String,
    pub restored_paths: Vec<PathBuf>,
    #[serde(default)]
    pub kept_paths: Vec<PathBuf>,
    /// Files changed since the takeover whose earlier content the person asked for, each with
    /// the local backup of what it held.
    #[serde(default)]
    pub replaced: Vec<Replaced>,
    pub legacy_restored: bool,
    pub drivers_verified: usize,
    pub backup_preserved: PathBuf,
}

/// Outcome of recovering an interrupted takeover or revert journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RecoveryOutcome {
    Completed {
        batch_id: String,
        kind: JournalKind,
    },
    RolledBack {
        batch_id: String,
        kind: JournalKind,
        legacy_restored: bool,
    },
}

/// Report returned by post-takeover legacy writeback detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WritebackReport {
    pub alerts: Vec<WritebackAlert>,
    pub paused_targets: Vec<String>,
}

fn check_lock(paths: &LocalPaths, guard: &PathGuard, lock: &TxLock) -> Result<()> {
    if lock.paths() != paths || lock.guard() != guard {
        return Err(Code::Internal.err("the transaction lock belongs to other local paths"));
    }
    Ok(())
}

/// The files an error of the writer says it is stuck on.
fn named(err: &crate::Error) -> Vec<PathBuf> {
    let paths = err.details.as_ref().and_then(|d| d["paths"].as_array());
    let texts = paths.into_iter().flatten().filter_map(|p| p.as_str());
    texts.map(PathBuf::from).collect()
}

fn redact_effects(effects: &Effects) -> Effects {
    Effects(
        effects
            .0
            .iter()
            .map(|e| Effect {
                kind: e.kind,
                path: e.path.as_deref().map(redact),
                entry: e.entry.as_deref().map(redact),
                detail: redact(&e.detail),
            })
            .collect(),
    )
}

const INTERRUPTED: &str = "interrupted transaction met externally modified files";

impl Takeover<'_> {
    fn fault(&self, step: &str) -> Result<()> {
        if self.hooks.fault(step) {
            return Err(Code::Io.err(format!("injected takeover interruption at `{step}`")));
        }
        Ok(())
    }

    /// Read-only durable takeover state (`state/takeover/state.json`).
    pub fn state(&self) -> Result<TakeoverState> {
        store::load_state(self.paths)
    }

    /// Read-only safe metadata of a permanent takeover backup (zero raw bytes).
    pub fn backup_meta(&self, batch_id: &str) -> Result<Option<TakeoverBackupMeta>> {
        let Some(backup) = store::load_backup(self.paths, batch_id)? else {
            return Ok(None);
        };
        let path = store::backup_file(self.paths, batch_id)?;
        Ok(Some(backup.meta(path)))
    }

    /// Single-page read-only takeover preview (`local.takeover_preview`).
    /// Writes NOTHING to disk and never mutates native files or Git.
    pub fn preview(&self) -> Result<TakeoverPreview> {
        Ok(self.compute(None, None, None)?.preview)
    }

    /// Obtain ONE local interactive confirmation covering the entire takeover preview.
    /// Non-interactive callers (MCP, background, Web, batch CLI) get `needs_local_confirmation`.
    /// Blocked previews cannot be confirmed (`Code::Blocked`).
    pub fn authorize_takeover(
        &self,
        caller: &Caller,
        preview: &TakeoverPreview,
    ) -> Result<Confirmation> {
        if !preview.ready {
            return Err(preview.refused(NOT_YET));
        }
        let binding = preview
            .binding
            .as_ref()
            .ok_or_else(|| Code::Blocked.err("takeover preview has no confirmation binding"))?;
        authorize(
            Confirm::Always,
            caller,
            binding,
            &preview.effects,
            &preview.summary,
        )?
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("local interactive confirmation required"))
    }

    /// Execute the confirmed three-agent takeover under the shared `TxLock` (`local.takeover`).
    ///
    /// Order (`docs/plan-m1.md`「C5 的接管演练」step 2):
    /// 1. Persist takeover journal;
    /// 2. Pause controllable legacy entries & Continuo's own background writes;
    /// 3. Wait for any in-flight legacy write to finish;
    /// 4. Re-verify the entire preview under `TxLock` (any change → restore legacy entries &
    ///    return `confirmation_stale`);
    /// 5. Persist permanent takeover backup (only touched nodes) + C4 `Switch` write-ahead journal;
    /// 6. Execute atomic A3 `Writer::apply` (native + held copies + `effective.json`) + worktree
    ///    checkout + full readback verification;
    /// 7. Record receipt & finish C4 `Switch`, ONLY THEN switch active writer to Continuo.
    ///
    /// On ANY write/checkout/readback failure: roll back entire batch via A3 + C4, verify bytes,
    /// modes, ownership, links, worktree HEAD, ledger, and merge drivers, and ONLY THEN restore
    /// controllable legacy entries. External edits during rollback preserve the scene, mark
    /// `"退回未完成"`, and keep BOTH writers paused.
    pub fn execute(
        &self,
        lock: &TxLock,
        expected_plan: &str,
        proof: &Confirmation,
    ) -> Result<TakeoverReport> {
        check_lock(self.paths, self.guard, lock)?;
        if expected_plan.is_empty() || expected_plan != proof.binding() {
            return Err(Code::ConfirmationStale
                .err("the takeover confirmation does not match the previewed plan"));
        }

        let mut state = store::load_state(self.paths)?;
        if let Some(inc) = &state.revert_incomplete {
            return Err(Code::ExternalChange
                .err("上次还原没完成，请先用 local.takeover_revert 完成还原，再换过去")
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": inc.batch_id,
                    "paths": inc.paths,
                })));
        }
        if state.pending.is_some() || self.writer.switch_pending()?.is_some() {
            return Err(Code::JournalPending.err(crate::v2::writer::UNFINISHED));
        }

        // Capture pre-pause legacy states so re-verification compares against the previewed states
        // (and so controllable entries can be restored cleanly if anything aborts before apply).
        let pre_pause_legacy: Vec<LegacyEntry> = self
            .hooks
            .legacy()
            .inspect()?
            .into_iter()
            .map(LegacyEntry::sanitized)
            .collect();
        if pre_pause_legacy.iter().any(LegacyEntry::blocks_takeover) {
            return Err(Code::Blocked.err(
                "cannot verify legacy automatic writers are stopped; takeover stays in preview",
            ));
        }

        let batch_id = format!("t{}-{}", self.now, uuid::Uuid::new_v4());
        let pre_background_paused = state.background_paused;
        let commit_hint = self.hooks.commit()?;

        // Step 1: Persist takeover journal before pausing or touching anything.
        state.pending = Some(TakeoverJournal {
            batch_id: batch_id.clone(),
            kind: JournalKind::Takeover,
            binding: expected_plan.to_owned(),
            commit: commit_hint,
            started_at: self.now,
            pre_background_paused,
            pre_legacy_entries: pre_pause_legacy.clone(),
            backup_ready: false,
            switch_id: None,
            keep: Vec::new(),
            left: Vec::new(),
            given_back: Vec::new(),
        });
        store::save_state(lock, &state)?;

        // Step 2: Pause controllable legacy entries AND Continuo's own background writes.
        if let Err(err) = self.hooks.legacy().pause_controllable() {
            state.pending = None;
            store::save_state(lock, &state)?;
            return Err(err);
        }
        state.background_paused = true;
        state.legacy_paused = true;
        store::save_state(lock, &state)?;
        let mut sync_status = Status::load(self.paths)?;
        sync_status.paused = Some("三家接管执行中，后台自动写入已暂停".into());
        sync_status.save(lock)?;

        let abort_before_write = |state: &mut TakeoverState,
                                  sync_status: &mut Status,
                                  err: crate::Error|
         -> Result<TakeoverReport> {
            let _ = self.hooks.legacy().restore_controllable(&pre_pause_legacy);
            state.background_paused = pre_background_paused;
            state.legacy_paused = false;
            state.pending = None;
            store::save_state(lock, state)?;
            sync_status.paused = None;
            sync_status.save(lock)?;
            Err(err)
        };

        if let Err(err) = self.fault("after_pause") {
            return abort_before_write(&mut state, &mut sync_status, err);
        }

        // Step 3: Wait for any in-flight legacy write to finish.
        if let Err(err) = self.hooks.legacy().wait_idle() {
            return abort_before_write(
                &mut state,
                &mut sync_status,
                Code::Blocked.err(format!(
                    "无法核实旧写入已结束，停止交接：{}",
                    redact(&err.message)
                )),
            );
        }
        if let Err(err) = self.fault("after_wait_idle") {
            return abort_before_write(&mut state, &mut sync_status, err);
        }

        // Verify post-pause legacy state shows no active or unverifiable automatic writer.
        let post_pause_legacy = match self.hooks.legacy().inspect() {
            Ok(list) => list,
            Err(err) => return abort_before_write(&mut state, &mut sync_status, err),
        };
        if post_pause_legacy.iter().any(|e| {
            e.blocks_takeover()
                || (e.kind == LegacyEntryKind::ControllableAuto
                    && e.state != LegacyEntryState::Paused)
        }) {
            return abort_before_write(
                &mut state,
                &mut sync_status,
                Code::Blocked.err("没能确认可以控制的旧工具已经暂停，交接已全部停止"),
            );
        }

        // Step 4: Under the shared TxLock, re-compute & re-verify the entire preview.
        let mut computed = match self.compute(Some(lock), Some(&pre_pause_legacy), Some(&batch_id))
        {
            Ok(c) => c,
            Err(err) => return abort_before_write(&mut state, &mut sync_status, err),
        };
        if !computed.preview.ready {
            return abort_before_write(
                &mut state,
                &mut sync_status,
                (computed.preview).refused(
                    "写入前再次核对时发现问题，交接已全部停止，没有写入任何 agent 的配置文件",
                ),
            );
        }
        if computed.preview.plan != expected_plan || computed.preview.plan != proof.binding() {
            return abort_before_write(
                &mut state,
                &mut sync_status,
                Code::ConfirmationStale
                    .err("预览后本机文件、链接、所有权或旧入口发生变化，请重新预览并确认")
                    .details(serde_json::json!({
                        "expected": expected_plan,
                        "actual": computed.preview.plan,
                    })),
            );
        }

        // Step 5: Persist permanent takeover backup (ONLY touched nodes, excluded from rotation).
        let next_ledger = computed
            .next_ledger
            .as_ref()
            .ok_or_else(|| Code::Internal.err("ready takeover plan missing effective ledger"))?;
        let confidential = crate::v2::secrets::sealed::Confidential::load(self.staging);
        let staged = next_ledger.stage(self.paths, &computed.ledger_before_node, &confidential)?;
        if let Err(err) = staged
            .texts
            .write(lock)
            .and_then(|()| self.fault("after_texts"))
        {
            return abort_before_write(&mut state, &mut sync_status, err);
        }
        let mut ledger_change = staged.change;
        let ledger_path = ledger_change.path.clone();

        let mut unified_changes = computed.held_copy_changes.clone();
        unified_changes.extend(computed.native_changeset.changes.clone());
        unified_changes.push(ledger_change.clone());
        if let Some(due) = computed.due.take() {
            if let Err(err) = due.fill(lock, &mut unified_changes) {
                return abort_before_write(&mut state, &mut sync_status, err);
            }
            for c in &unified_changes {
                if c.path == ledger_path {
                    ledger_change = c.clone();
                }
                let mut nodes = computed.backed_nodes.iter_mut();
                if let Some(node) = nodes.find(|n| n.path == c.path) {
                    node.after_sha256 = node_sha256(&c.after);
                }
            }
        }
        let unified = Changeset {
            changes: unified_changes,
            reverts: None,
            links: computed.native_changeset.links.clone(),
        };

        let switch_id = uuid::Uuid::new_v4().to_string();
        let mut backup = store::TakeoverBackup {
            batch_id: batch_id.clone(),
            created_at: self.now,
            permanent: true,
            repo_id: computed.repo_id.clone(),
            layout: computed.preview.layout.clone(),
            commit: computed.preview.commit.clone(),
            worktree_commit_before: computed.worktree_before.clone(),
            ledger_before: node_sha256(&computed.ledger_before_node),
            receipt_id: None,
            switch_id: Some(switch_id.clone()),
            nodes: computed.backed_nodes.clone(),
            original_links: computed.original_links.clone(),
            ownership_before: computed.ownership_before.clone(),
            legacy_entries: pre_pause_legacy.clone(),
            drivers: computed.drivers.clone(),
        };
        let backup_path = match store::save_backup(lock, &backup) {
            Ok(p) => p,
            Err(err) => return abort_before_write(&mut state, &mut sync_status, err),
        };
        if let Some(j) = &mut state.pending {
            j.backup_ready = true;
            j.switch_id = Some(switch_id.clone());
        }
        store::save_state(lock, &state)?;
        if let Err(err) = self.fault("after_backup") {
            return abort_before_write(&mut state, &mut sync_status, err);
        }

        // Step 6: Write C4 `Switch` write-ahead journal before any native file or link changes.
        let moves_worktree =
            computed.worktree_before.as_deref() != Some(computed.preview.commit.as_str());
        let switch = Switch {
            id: switch_id.clone(),
            kind: "local.takeover".into(),
            // Not a C4 apply record: `local.rollback` leaves takeovers to `local.takeover_revert`.
            record: None,
            plan: computed.preview.plan.clone(),
            worktree: self.worktree.to_path_buf(),
            from: computed.worktree_before.clone(),
            to: Some(computed.preview.commit.clone()),
            changeset: unified.digest()?,
            receipts_before: self.writer.receipts()?.len(),
            nodes: unified
                .changes
                .iter()
                .filter(|c| c.path != ledger_path && !c.is_noop())
                .map(|c| SwitchNode {
                    path: c.path.clone(),
                    before: node_sha256(&c.before),
                    after: node_sha256(&c.after),
                })
                .collect(),
            links: unified
                .changes
                .iter()
                .filter(|c| {
                    !c.is_noop()
                        && (matches!(c.before, Some(NodeState::Symlink { .. }))
                            || matches!(c.after, Some(NodeState::Symlink { .. })))
                })
                .map(|c| {
                    let target = |n: &Option<NodeState>| match n {
                        Some(NodeState::Symlink { target }) => Some(target.clone()),
                        _ => None,
                    };
                    SwitchLink {
                        path: c.path.clone(),
                        before: target(&c.before),
                        after: target(&c.after),
                    }
                })
                .collect(),
            held: Vec::new(),
            ledger: SwitchNode {
                path: ledger_path,
                before: node_sha256(&ledger_change.before),
                after: node_sha256(&ledger_change.after),
            },
        };
        if let Err(err) = self.writer.begin_switch(lock, &switch) {
            return abort_before_write(&mut state, &mut sync_status, err);
        }

        // Step 7: Execute atomic A3 write + worktree checkout + full readback verification.
        let readers = host::readers(&unified, &computed.ownership_before);
        let exec_result = (|| -> Result<Option<String>> {
            self.fault("after_switch_begin")?;
            self.fault("before_apply")?;
            let _by_hand = lock.by_hand();
            let receipt = self.writer.apply(lock, &unified);
            let receipt = receipt.map_err(|e| self.host.placed(e, &readers))?;
            let receipt_id = receipt.map(|r| r.id);
            self.fault("after_apply")?;
            if moves_worktree {
                self.staging
                    .checkout(lock, self.worktree, &computed.preview.commit)?;
            }
            self.fault("after_checkout")?;
            // Full readback verification of bytes, modes, links, ledger, worktree, and drivers.
            let bad_nodes = verify::verify_nodes_applied(self.guard, &backup.nodes)?;
            if !bad_nodes.is_empty() {
                return Err(Code::ExternalChange
                    .err("takeover readback verification failed on managed nodes")
                    .details(serde_json::json!({ "paths": bad_nodes })));
            }
            let loaded = Ledger::load(self.paths, self.writer)?;
            if node_sha256(&loaded.node) != node_sha256(&ledger_change.after) {
                return Err(Code::ExternalChange.err("effective ledger readback mismatch"));
            }
            if self.staging.worktree_head(self.worktree)?.as_deref()
                != Some(computed.preview.commit.as_str())
            {
                return Err(Code::ExternalChange.err("active worktree HEAD readback mismatch"));
            }
            let bad_drivers = verify::verify_drivers(self.guard, &backup.drivers)?;
            if !bad_drivers.is_empty() {
                return Err(Code::ExternalChange
                    .err("merge driver digest changed during takeover")
                    .details(serde_json::json!({ "paths": bad_drivers })));
            }
            self.fault("after_readback")?;
            Ok(receipt_id)
        })();

        let receipt_id = match exec_result {
            Ok(id) => id,
            Err(exec_err) => {
                return self.rollback_failed_takeover(
                    lock,
                    &mut state,
                    &mut sync_status,
                    &backup,
                    &backup_path,
                    &switch,
                    pre_background_paused,
                    exec_err,
                );
            }
        };

        // Step 8: Persist receipt ID into permanent backup, finish C4 Switch, and ONLY NOW
        // switch the active writer to Continuo.
        backup.receipt_id = receipt_id.clone();
        store::save_backup(lock, &backup)?;
        self.writer
            .finish_switch(lock, &switch, SwitchOutcome::Completed, self.now)?;

        let targets: Vec<String> = computed
            .preview
            .targets
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let written_paths: Vec<PathBuf> = computed
            .native_changeset
            .changes
            .iter()
            .filter(|c| !c.is_noop())
            .map(|c| c.path.clone())
            .collect();

        if std::mem::take(&mut state.lost) {
            // Whether these were given back is not known: they wait for the person.
            let others = next_ledger.started.iter().flatten();
            let others = others
                .filter(|(id, _)| !targets.contains(id))
                .map(|(id, at)| (id.clone(), Some(at.clone())))
                .collect();
            state.give_back(&batch_id, self.now, next_ledger, others);
        }
        state.writer_switched = true;
        state.active_batch = Some(batch_id.clone());
        state.background_paused = false;
        state.legacy_paused = true;
        state.pending = None;
        state.batches.push(BatchRecord {
            batch_id: batch_id.clone(),
            layout: computed.preview.layout.clone(),
            commit: computed.preview.commit.clone(),
            targets: targets.clone(),
            status: BatchStatus::Active,
            created_at: self.now,
            updated_at: self.now,
            receipt_id: receipt_id.clone(),
            switch_id: Some(switch_id.clone()),
            backup_path: backup_path.clone(),
        });
        store::save_state(lock, &state)?;
        sync_status.paused = None;
        sync_status.failure = None;
        sync_status.save(lock)?;

        Ok(TakeoverReport {
            batch_id,
            layout: computed.preview.layout,
            commit: computed.preview.commit,
            receipt_id,
            switch_id,
            backup_path,
            writer_switched: true,
            targets,
            written_paths,
            reload_required: computed.preview.reload_required,
            manual_steps: computed.preview.manual_steps,
            unverified_native_capabilities: computed.preview.unverified_native_capabilities,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn rollback_failed_takeover(
        &self,
        lock: &TxLock,
        state: &mut TakeoverState,
        sync_status: &mut Status,
        backup: &store::TakeoverBackup,
        backup_path: &Path,
        switch: &Switch,
        pre_background_paused: bool,
        cause: crate::Error,
    ) -> Result<TakeoverReport> {
        // What an earlier attempt to undo this left as somebody made it.
        let mut left: BTreeSet<PathBuf> = noted(state);
        let mut mark_incomplete = |reason: String, paths: Vec<PathBuf>| -> Result<TakeoverReport> {
            let mut paths = paths;
            paths.sort();
            paths.dedup();
            state.writer_switched = false;
            state.background_paused = true;
            state.legacy_paused = true;
            state.pending = None;
            state.revert_incomplete = Some(RevertIncomplete {
                batch_id: backup.batch_id.clone(),
                label: REVERT_INCOMPLETE_LABEL.into(),
                reason: redact(&reason),
                paths: paths.clone(),
                recorded_at: self.now,
            });
            upsert_batch(
                state,
                backup,
                backup_path,
                BatchStatus::RevertIncomplete,
                self.now,
            );
            store::save_state(lock, state)?;
            sync_status.paused = Some(format!(
                "{REVERT_INCOMPLETE_LABEL}：接管失败退回遇外部改动，两边自动写入保持暂停"
            ));
            sync_status.save(lock)?;
            Err(Code::ExternalChange
                .err(format!(
                    "{REVERT_INCOMPLETE_LABEL}：退回过程中检测到外部改动或校验不一致，已保护现场，两边自动写入均保持暂停"
                ))
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": backup.batch_id,
                    "reason": redact(&reason),
                    "paths": paths,
                    "background_paused": true,
                    "legacy_paused": true,
                })))
        };

        // Optional test hook right before recovery starts (e.g. simulate external edit during rollback).
        let _ = self.hooks.fault("before_recovery");

        // 1. A3 transactional writer recovery first. What somebody else changed before it was
        // written stays as it is, and is not expected back.
        match self.recover_write(lock) {
            Ok(report) => {
                if let Recovery::Blocked { paths } = report.action {
                    return mark_incomplete(
                        "writer recovery encountered externally modified files".into(),
                        paths,
                    );
                }
                left.extend(report.kept);
            }
            Err(err) => {
                return mark_incomplete(
                    format!("writer recovery failed: {}", err.message),
                    named(&err),
                );
            }
        }

        // 2. C4 switch recovery: if the A3 native transaction had completed (receipt exists),
        // roll it back through A3 `rollback_plan` + `apply` so native files & ledger return to `before`.
        if let Some(pending_sw) = self.writer.switch_pending()? {
            if let Some(receipt) = self.standing(&pending_sw)? {
                match self.hooks.undo(self.writer, &receipt.id) {
                    Ok(rollback) => {
                        let _by_hand = lock.by_hand();
                        if let Err(err) = self.writer.apply(lock, &rollback) {
                            let conflicts =
                                verify::external_edits_since_takeover(self.guard, backup)
                                    .unwrap_or_default();
                            return mark_incomplete(
                                format!("rollback apply refused: {}", err.message),
                                conflicts,
                            );
                        }
                    }
                    Err(err) => {
                        let conflicts = verify::external_edits_since_takeover(self.guard, backup)
                            .unwrap_or_default();
                        return mark_incomplete(
                            format!("rollback plan detected external changes: {}", err.message),
                            conflicts,
                        );
                    }
                }
            }
            // Restore active worktree back to `from` commit if it had advanced.
            if let Some(from) = &pending_sw.from {
                let to = pending_sw.to.as_deref();
                if let Err(err) = self.staging.resume(lock, &pending_sw.worktree, from, to) {
                    return mark_incomplete(
                        format!(
                            "worktree failed to return to pre-takeover commit: {}",
                            err.message
                        ),
                        vec![pending_sw.worktree.clone()],
                    );
                }
            }
        }

        // 3. Full verification of bytes, modes, symlink targets, ownership, worktree HEAD,
        // effective ledger, and merge drivers BEFORE closing switch or restoring legacy entries.
        let check = verify::verify_full_restore(
            self.guard,
            self.paths,
            self.writer,
            self.staging,
            self.worktree,
            backup,
            &verify::Except {
                left: &left,
                whole: true,
            },
        )?;
        if !check.ok() {
            return mark_incomplete(check.reasons.join("; "), check.mismatches);
        }

        // Close C4 switch journal as RolledBack.
        if self.writer.switch_pending()?.as_ref() == Some(switch) {
            self.writer
                .finish_switch(lock, switch, SwitchOutcome::RolledBack, self.now)?;
        }

        // 4. ONLY AFTER full verification passes: restore controllable legacy entries!
        if let Err(err) = self
            .hooks
            .legacy()
            .restore_controllable(&backup.legacy_entries)
        {
            return mark_incomplete(
                format!(
                    "restoring controllable legacy entries failed: {}",
                    err.message
                ),
                Vec::new(),
            );
        }

        state.writer_switched = false;
        state.background_paused = pre_background_paused;
        state.legacy_paused = false;
        state.pending = None;
        upsert_batch(
            state,
            backup,
            backup_path,
            BatchStatus::RolledBack,
            self.now,
        );
        store::save_state(lock, state)?;
        sync_status.paused = None;
        sync_status.save(lock)?;

        let mut details = serde_json::json!({
            "batch_id": backup.batch_id,
            "rolled_back": true,
            "legacy_restored": true,
            "cause_code": cause.code,
        });
        if !left.is_empty() {
            details["kept"] = serde_json::json!(left);
        }
        let why = because(&cause, &mut details);
        Err(Code::Io
            .err(format!(
                "交接写入失败。已整批还原，核对了文件内容、权限、所有权、链接和驱动，并恢复了旧入口。收进库的提交没有撤回：{}",
                redact(&why)
            ))
            .details(details))
    }

    /// The batch only `local.takeover_revert` goes on with: its revert is unfinished, or the
    /// takeover or revert was interrupted and somebody changed a file of it since.
    pub fn stopped(&self) -> Result<Option<RevertIncomplete>> {
        let state = store::load_state(self.paths)?;
        if state.revert_incomplete.is_some() {
            return Ok(state.revert_incomplete);
        }
        let Some(journal) = state.pending else {
            return Ok(None);
        };
        let halfway = self.writer.unfinished(self.guard)?;
        Ok(halfway
            .filter(|h| !h.unknown.is_empty())
            .map(|h| RevertIncomplete {
                batch_id: journal.batch_id,
                label: label(journal.kind).into(),
                reason: INTERRUPTED.into(),
                paths: h.unknown,
                recorded_at: journal.started_at,
            }))
    }

    /// What became of the attempt `journal` is of, when its switch has a receipt: written once
    /// everything is on disk and checked, or once everything is back and checked.
    fn told(&self, journal: &TakeoverJournal) -> Result<Option<SwitchOutcome>> {
        let Some(id) = &journal.switch_id else {
            return Ok(None);
        };
        Ok(self.writer.switch_receipt(id)?.map(|r| r.outcome))
    }

    /// The takeover `backup` is of was interrupted with everything written: it is in force.
    fn record(
        &self,
        lock: &TxLock,
        state: &mut TakeoverState,
        sync_status: &mut Status,
        backup: &store::TakeoverBackup,
        backup_path: &Path,
    ) -> Result<()> {
        state.writer_switched = true;
        state.active_batch = Some(backup.batch_id.clone());
        state.background_paused = false;
        state.legacy_paused = true;
        state.pending = None;
        upsert_batch(state, backup, backup_path, BatchStatus::Active, self.now);
        store::save_state(lock, state)?;
        sync_status.paused = None;
        sync_status.save(lock)
    }

    /// [`Writer::recover`], with the files it is to leave as somebody made them on record first:
    /// it clears its journal, and after an interruption before the switch has its receipt nothing
    /// else tells that they are not expected back.
    fn recover_write(&self, lock: &TxLock) -> Result<RecoveryReport> {
        let mut state = store::load_state(self.paths)?;
        let halfway = match state.pending {
            Some(_) => self.writer.unfinished(self.guard)?,
            None => None,
        };
        // One that waits for the person is undone in the revert they confirm.
        let halfway = halfway.filter(|h| h.unknown.is_empty());
        if let (Some(journal), Some(halfway)) = (&mut state.pending, halfway) {
            let left = halfway.nodes.into_iter();
            let left = left
                .filter(|(path, found)| *found == Found::Changed && !journal.left.contains(path));
            let left: Vec<PathBuf> = left.map(|(path, _)| path).collect();
            if !left.is_empty() {
                journal.left.extend(left);
                store::save_state(lock, &state)?;
            }
        }
        self.writer.recover(lock)
    }

    /// Recover an interrupted takeover or revert journal after a crash/restart, reusing A3
    /// `Writer::recover` and C4 `Switch` recovery.
    pub fn recover(&self, lock: &TxLock) -> Result<Option<RecoveryOutcome>> {
        check_lock(self.paths, self.guard, lock)?;
        let report = self.recover_write(lock)?;
        let mut state = store::load_state(self.paths)?;
        // Changed by somebody else before it was written: it stays, and is not expected back.
        let mut left = noted(&state);
        left.extend(report.kept);
        let mut sync_status = Status::load(self.paths)?;

        if let Recovery::Blocked { paths } = report.action {
            // Marked before, or the write of another operation: nothing of it is decided here.
            let Some(journal) = state.pending.take() else {
                return Ok(None);
            };
            let (batch_id, label) = (journal.batch_id, label(journal.kind));
            if let Some(backup) = store::load_backup(self.paths, &batch_id)? {
                let at = store::backup_file(self.paths, &batch_id)?;
                let status = BatchStatus::RevertIncomplete;
                upsert_batch(&mut state, &backup, &at, status, self.now);
            }
            state.background_paused = true;
            state.legacy_paused = true;
            state.revert_incomplete = Some(RevertIncomplete {
                batch_id: batch_id.clone(),
                label: label.into(),
                reason: INTERRUPTED.into(),
                paths: paths.clone(),
                recorded_at: self.now,
            });
            store::save_state(lock, &state)?;
            sync_status.paused = Some(format!("{label}：重启恢复遇外部改动，两边自动写入保持暂停"));
            sync_status.save(lock)?;
            return Err(Code::JournalPending
                .err(format!(
                    "{label}：写到一半停下以后，有文件被别处改过。先什么都不动，请用「全部还原到交接前」收尾"
                ))
                .details(serde_json::json!({
                    "status": label,
                    "batch_id": batch_id,
                    "next": "local.takeover_revert",
                    "paths": paths,
                    "background_paused": true,
                    "legacy_paused": true,
                })));
        }

        let Some(journal) = state.pending.clone() else {
            return Ok(None);
        };
        let backup = store::load_backup(self.paths, &journal.batch_id)?;
        let backup_path = store::backup_file(self.paths, &journal.batch_id)?;

        match journal.kind {
            JournalKind::Takeover => {
                let own = |s: &Switch| Some(&s.id) == journal.switch_id.as_ref();
                let mut pending_sw = self.writer.switch_pending()?.filter(own);
                let told = self.told(&journal)?;
                if let Some(outcome) = told {
                    if let Some(sw) = pending_sw.take() {
                        self.writer.finish_switch(lock, &sw, outcome, self.now)?;
                    }
                }
                let whole = told == Some(SwitchOutcome::Completed);
                if let Some(backup) = backup.as_ref().filter(|_| whole) {
                    // Everything had been read back when the receipt was written: only the batch
                    // is not on record yet, and what changed since is an edit like any other.
                    self.record(lock, &mut state, &mut sync_status, backup, &backup_path)?;
                    return Ok(Some(RecoveryOutcome::Completed {
                        batch_id: journal.batch_id,
                        kind: JournalKind::Takeover,
                    }));
                }
                if let (Some(sw), Some(mut backup)) = (pending_sw, backup.clone()) {
                    if let Some(receipt) = self.standing(&sw)? {
                        // Native transaction succeeded before crash: finish checkout & verify,
                        // or roll back cleanly if checkout/verification fails.
                        let checkout_ok = if let Some(to) = &sw.to {
                            let from = sw.from.as_deref();
                            self.staging.resume(lock, &sw.worktree, to, from).is_ok()
                        } else {
                            true
                        };
                        let applied_ok = checkout_ok
                            && verify::verify_nodes_applied(self.guard, &backup.nodes)?.is_empty()
                            && verify::verify_drivers(self.guard, &backup.drivers)?.is_empty();
                        if applied_ok {
                            backup.receipt_id = Some(receipt.id.clone());
                            store::save_backup(lock, &backup)?;
                            self.writer.finish_switch(
                                lock,
                                &sw,
                                SwitchOutcome::Completed,
                                self.now,
                            )?;
                            self.record(lock, &mut state, &mut sync_status, &backup, &backup_path)?;
                            return Ok(Some(RecoveryOutcome::Completed {
                                batch_id: journal.batch_id,
                                kind: JournalKind::Takeover,
                            }));
                        }
                        // Roll back the completed native half cleanly.
                        let _ = self.rollback_failed_takeover(
                            lock,
                            &mut state,
                            &mut sync_status,
                            &backup,
                            &backup_path,
                            &sw,
                            journal.pre_background_paused,
                            Code::Io.err("interrupted takeover rolled back on recovery"),
                        )?;
                    } else {
                        // Native transaction did not complete, or was taken back already and only
                        // the worktree is left; verify pre-takeover state & restore legacy.
                        if let Some(from) = &sw.from {
                            // The verification says so when it stays where it is.
                            let to = sw.to.as_deref();
                            let _ = self.staging.resume(lock, &sw.worktree, from, to);
                        }
                        let check = verify::verify_full_restore(
                            self.guard,
                            self.paths,
                            self.writer,
                            self.staging,
                            self.worktree,
                            &backup,
                            &verify::Except {
                                left: &left,
                                whole: true,
                            },
                        )?;
                        if !check.ok() {
                            state.background_paused = true;
                            state.legacy_paused = true;
                            state.pending = None;
                            state.revert_incomplete = Some(RevertIncomplete {
                                batch_id: journal.batch_id.clone(),
                                label: REVERT_INCOMPLETE_LABEL.into(),
                                reason: check.reasons.join("; "),
                                paths: check.mismatches.clone(),
                                recorded_at: self.now,
                            });
                            store::save_state(lock, &state)?;
                            sync_status.paused = Some(format!(
                                "{REVERT_INCOMPLETE_LABEL}：中断恢复校验不通过，两边自动写入保持暂停"
                            ));
                            sync_status.save(lock)?;
                            return Err(Code::ExternalChange
                                .err(format!("{REVERT_INCOMPLETE_LABEL}：中断恢复校验不通过"))
                                .details(serde_json::json!({
                                    "status": REVERT_INCOMPLETE_LABEL,
                                    "paths": check.mismatches,
                                })));
                        }
                        self.writer.finish_switch(
                            lock,
                            &sw,
                            SwitchOutcome::RolledBack,
                            self.now,
                        )?;
                        self.hooks
                            .legacy()
                            .restore_controllable(&journal.pre_legacy_entries)?;
                        state.writer_switched = false;
                        state.background_paused = journal.pre_background_paused;
                        state.legacy_paused = false;
                        state.pending = None;
                        upsert_batch(
                            &mut state,
                            &backup,
                            &backup_path,
                            BatchStatus::RolledBack,
                            self.now,
                        );
                        store::save_state(lock, &state)?;
                        sync_status.paused = None;
                        sync_status.save(lock)?;
                        return Ok(Some(RecoveryOutcome::RolledBack {
                            batch_id: journal.batch_id,
                            kind: JournalKind::Takeover,
                            legacy_restored: true,
                        }));
                    }
                } else {
                    // Crashed before switch began (nothing native written yet), or once all of it
                    // was back: restore legacy.
                    self.hooks
                        .legacy()
                        .restore_controllable(&journal.pre_legacy_entries)?;
                    state.background_paused = journal.pre_background_paused;
                    state.legacy_paused = false;
                    state.pending = None;
                    if let Some(backup) = backup.filter(|_| told.is_some()) {
                        let status = BatchStatus::RolledBack;
                        upsert_batch(&mut state, &backup, &backup_path, status, self.now);
                    }
                    store::save_state(lock, &state)?;
                    sync_status.paused = None;
                    sync_status.save(lock)?;
                    return Ok(Some(RecoveryOutcome::RolledBack {
                        batch_id: journal.batch_id,
                        kind: JournalKind::Takeover,
                        legacy_restored: true,
                    }));
                }
            }
            JournalKind::Revert => {
                return self.recover_revert(lock, &mut state, &mut sync_status, &journal, left);
            }
        }
        Ok(None)
    }

    /// Legacy write-back as it stands now, without recording anything (status views).
    pub fn writeback(&self) -> Result<WritebackReport> {
        let alerts = self.standing_alerts(&store::load_state(self.paths)?)?;
        Ok(WritebackReport {
            paused_targets: paused_by(&alerts).into_iter().collect(),
            alerts,
        })
    }

    /// Detect whether legacy tools (`me sync`, `link-rules`, `link-skills`, `sync-all`, etc.)
    /// wrote legacy markers or re-pointed managed links back after takeover, and record it.
    ///
    /// An alert stands for one marker in one file of one batch: it is recorded once, with the
    /// time and digest it was first seen with, and goes away with the marker, as does the pause
    /// of the landings only it named. Nothing is written when nothing changed. The file itself
    /// is never overwritten. Never reads or writes Hermes `memories/` or any unmanaged directory.
    pub fn detect_writeback(&self, lock: &TxLock) -> Result<WritebackReport> {
        const NOTICE: &str = "检测到旧工具标记写回";
        check_lock(self.paths, self.guard, lock)?;
        let mut state = store::load_state(self.paths)?;
        let alerts = self.standing_alerts(&state)?;
        let paused = paused_by(&alerts);
        if alerts != state.writeback_alerts || paused != state.paused_targets {
            state.writeback_alerts.clone_from(&alerts);
            state.paused_targets.clone_from(&paused);
            store::save_state(lock, &state)?;
        }
        let paused_targets: Vec<String> = paused.into_iter().collect();
        if state.revert_incomplete.is_none() {
            let mut sync_status = Status::load(self.paths)?;
            let shown = sync_status.paused.as_deref();
            let notice = (!alerts.is_empty()).then(|| {
                let tools: BTreeSet<_> = alerts
                    .iter()
                    .map(|a| legacy::tool_of(&a.marker).0)
                    .collect();
                format!(
                    "{NOTICE}，先不写这些落点：{}。停掉旧工具（{}），删掉它写的内容，就会自己恢复",
                    paused_targets.join("、"),
                    Vec::from_iter(tools).join("、"),
                )
            });
            // Another reason to pause is left alone when the last marker is gone.
            let ours = shown.is_some_and(|s| s.starts_with(NOTICE));
            if shown != notice.as_deref() && (notice.is_some() || ours) {
                sync_status.paused = notice;
                sync_status.save(lock)?;
            }
        }
        Ok(WritebackReport {
            alerts,
            paused_targets,
        })
    }

    /// Every legacy marker present in the active batch now, one alert each. One that `state`
    /// already records keeps its record.
    fn standing_alerts(&self, state: &TakeoverState) -> Result<Vec<WritebackAlert>> {
        let Some(batch_id) = state.active_batch.clone() else {
            return Ok(Vec::new());
        };
        let Some(backup) = store::load_backup(self.paths, &batch_id)? else {
            return Ok(state.writeback_alerts.clone());
        };
        let mut alerts: Vec<WritebackAlert> = Vec::new();
        let mut alert = |path: &Path, targets: &[String], marker: &str, digest: Option<String>| {
            let marker = redact(marker);
            let same =
                |a: &WritebackAlert| a.batch_id == batch_id && a.path == path && a.marker == marker;
            if alerts.iter().any(same) {
                return;
            }
            let known = state.writeback_alerts.iter().find(|a| same(a));
            alerts.push(WritebackAlert {
                batch_id: batch_id.clone(),
                path: path.to_path_buf(),
                targets: targets.to_vec(),
                marker,
                observed_digest: known.map_or(digest, |a| a.observed_digest.clone()),
                detected_at: known.map_or(self.now, |a| a.detected_at),
            });
        };
        let mut checked_skill_parents = BTreeSet::new();
        let managed = verify::managed(&backup.nodes);
        let owned = self.writer.ownership()?;
        for node in &backup.nodes {
            // Defense in depth: never read auto-memory paths.
            if node.path.components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("memories"))
            }) {
                continue;
            }
            // A file nobody can read now says nothing new; what is on record for it stays.
            let Ok(current) = verify::read_among(self.guard, &managed, &node.path) else {
                let known = state.writeback_alerts.iter();
                for a in known.filter(|a| a.batch_id == batch_id && a.path == node.path) {
                    alert(&a.path, &a.targets, &a.marker, a.observed_digest.clone());
                }
                continue;
            };
            let observed_digest = node_sha256(&current);
            match &current {
                Some(current @ NodeState::File { content, .. }) => {
                    if let Ok(text) = std::str::from_utf8(content) {
                        let mut markers = legacy::scan_legacy_markers(text);
                        if !markers.is_empty() {
                            let theirs = legacy::beside_ours(&owned, &node.path, current, text);
                            markers = legacy::scan_legacy_markers(&theirs);
                        }
                        for marker in markers {
                            alert(&node.path, &node.targets, &marker, observed_digest.clone());
                        }
                    }
                }
                Some(NodeState::Symlink { target }) => {
                    if let Some(orig) = backup.original_links.get(&node.path) {
                        if target == orig && observed_digest != node.after_sha256 {
                            let marker = format!("{}{}", legacy::RELINKED, orig.display());
                            alert(&node.path, &node.targets, &marker, observed_digest);
                        }
                    }
                    if let Some(parent) = node.path.parent() {
                        if checked_skill_parents.insert(parent.to_path_buf()) {
                            for m in MY_HUB_SKILL_MARKERS {
                                let marker_path = parent.join(m);
                                if let Ok(Some(found)) = verify::read_node(self.guard, &marker_path)
                                {
                                    alert(&marker_path, &node.targets, m, Some(found.sha256()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if alerts.is_empty() {
            return Ok(alerts);
        }
        // Whoever has something in the same place by now stops with it.
        for a in &mut alerts {
            let folder = MY_HUB_SKILL_MARKERS.contains(&a.marker.as_str());
            let folder = a.path.parent().filter(|_| folder);
            let there = |path: &Path| path == a.path || folder.is_some() && path.parent() == folder;
            let nodes = backup.nodes.iter().filter(|n| there(&n.path));
            let mut all: BTreeSet<String> = nodes.flat_map(|n| n.targets.clone()).collect();
            let now = owned.iter().filter(|(path, _)| there(path));
            all.extend(now.flat_map(|(_, f)| f.iter().flat_map(|f| f.readers.clone())));
            all.extend(a.targets.drain(..));
            a.targets = all.into_iter().collect();
        }
        Ok(alerts)
    }
}

/// What was left as somebody made it when the attempt on record was undone before.
fn noted(state: &TakeoverState) -> BTreeSet<PathBuf> {
    let journal = state.pending.iter();
    journal.flat_map(|j| j.left.iter().cloned()).collect()
}

/// Where the landings `targets` of a takeover are.
fn upsert_batch(
    state: &mut TakeoverState,
    backup: &store::TakeoverBackup,
    backup_path: &Path,
    status: BatchStatus,
    now: u64,
) {
    if let Some(existing) = state.batch_mut(&backup.batch_id) {
        existing.status = status;
        existing.updated_at = now;
        existing.receipt_id = backup.receipt_id.clone();
        return;
    }
    let targets: Vec<String> = backup
        .nodes
        .iter()
        .flat_map(|n| n.targets.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    state.batches.push(BatchRecord {
        batch_id: backup.batch_id.clone(),
        layout: backup.layout.clone(),
        commit: backup.commit.clone(),
        targets,
        status,
        created_at: backup.created_at,
        updated_at: now,
        receipt_id: backup.receipt_id.clone(),
        switch_id: backup.switch_id.clone(),
        backup_path: backup_path.to_path_buf(),
    });
}
