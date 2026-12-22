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
pub mod legacy;
pub mod plan;
pub mod store;
pub mod verify;

pub use legacy::{
    default_manual_entries, LegacyBlock, LegacyController, LegacyEntry, LegacyEntryKind,
    LegacyEntryState, ManualOnlyLegacy, MY_HUB_END, MY_HUB_SKILL_MARKERS, MY_HUB_START,
    MY_SKILLS_END, MY_SKILLS_START,
};
pub use plan::{
    Blocker, BlockerKind, LandingReadiness, LinkPreview, OwnershipPreview, ResourcePreview,
    TakeoverLanding, TakeoverPreview, TargetPreview, UnverifiedCapability,
};
pub use store::{
    BatchRecord, BatchStatus, DriverSnapshot, JournalKind, RevertIncomplete, TakeoverBackupMeta,
    TakeoverJournal, TakeoverState, WritebackAlert,
};
pub use verify::DriverCheck;

use crate::{
    v2::{
        adapter::{host::AdapterHost, planner::KnownReader, transforms},
        contract::{
            authorize, digest_json, node_sha256, redact::redact, Caller, Changeset, Code, Confirm,
            Confirmation, ConfirmationBinding, Effect, EffectKind, Effects, LocalPaths, NodeState,
            PathGuard, Recovery, TxLock,
        },
        effective::{exec::MergeDriver, status::Status, Ledger},
        git::publish::Staging,
        writer::{Switch, SwitchLink, SwitchNode, SwitchOutcome, Writer},
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const REVERT_INCOMPLETE_LABEL: &str = "退回未完成";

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
    /// Agents required for a complete takeover (default: all three M1 first-party agents).
    fn required_agents(&self) -> Vec<String> {
        vec!["claude-code".into(), "codex".into(), "hermes".into()]
    }
    /// Deterministic test interruption points (`after_pause`, `after_wait_idle`, `after_backup`,
    /// `after_switch_begin`, `before_apply`, `after_apply`, `after_checkout`, `after_readback`,
    /// `before_recovery`, `before_revert_apply`, `after_revert_apply`).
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

/// Read-only preview of reverting one active takeover batch (`local.takeover_revert`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertPreview {
    pub batch_id: String,
    pub ready: bool,
    /// Paths modified externally since takeover; NEVER overwritten.
    pub external_conflicts: Vec<PathBuf>,
    pub plan: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ConfirmationBinding>,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub restore_paths: Vec<PathBuf>,
    pub legacy_entries_to_restore: Vec<LegacyEntry>,
}

/// Result of a completed, verified explicit revert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertReport {
    pub batch_id: String,
    pub receipt_id: Option<String>,
    pub switch_id: String,
    pub restored_paths: Vec<PathBuf>,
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
            return Err(Code::Blocked
                .err("takeover preview is blocked; resolve all blockers before confirming")
                .details(serde_json::json!({ "blockers": preview.blockers })));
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
                .err("上一次退回未完成，请先人工核对现场后再接管")
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": inc.batch_id,
                    "paths": inc.paths,
                })));
        }
        if state.pending.is_some() || self.writer.switch_pending()?.is_some() {
            return Err(Code::JournalPending
                .err("an earlier takeover or switch transaction is still pending; recover first"));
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
                    "无法核实旧写入已结束，停止接管：{}",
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
                Code::Blocked.err("可控旧入口未能确认暂停，整体中止接管"),
            );
        }

        // Step 4: Under the shared TxLock, re-compute & re-verify the entire preview.
        let computed = match self.compute(Some(lock), Some(&pre_pause_legacy), Some(&batch_id)) {
            Ok(c) => c,
            Err(err) => return abort_before_write(&mut state, &mut sync_status, err),
        };
        if !computed.preview.ready {
            return abort_before_write(
                &mut state,
                &mut sync_status,
                Code::Blocked
                    .err("锁内复核发现阻断项，整体中止接管，未写入任何原生文件")
                    .details(serde_json::json!({ "blockers": computed.preview.blockers })),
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
        let ledger_change = next_ledger.change(self.paths, &computed.ledger_before_node)?;
        let ledger_path = ledger_change.path.clone();

        let mut unified_changes = computed.held_copy_changes.clone();
        unified_changes.extend(computed.native_changeset.changes.clone());
        unified_changes.push(ledger_change.clone());
        let unified = Changeset {
            changes: unified_changes,
            reverts: None,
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
        let exec_result = (|| -> Result<Option<String>> {
            self.fault("after_switch_begin")?;
            self.fault("before_apply")?;
            let receipt = self.writer.apply(lock, &unified)?;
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

        // 1. A3 transactional writer recovery first.
        match self.writer.recover(lock) {
            Ok(report) => {
                if let Recovery::Blocked { paths } = report.action {
                    return mark_incomplete(
                        "writer recovery encountered externally modified files".into(),
                        paths,
                    );
                }
            }
            Err(err) => {
                return mark_incomplete(
                    format!("writer recovery failed: {}", err.message),
                    Vec::new(),
                );
            }
        }

        // 2. C4 switch recovery: if the A3 native transaction had completed (receipt exists),
        // roll it back through A3 `rollback_plan` + `apply` so native files & ledger return to `before`.
        if let Some(pending_sw) = self.writer.switch_pending()? {
            let receipts = self.writer.receipts()?;
            let done = receipts
                .iter()
                .skip(pending_sw.receipts_before)
                .find(|r| r.changeset == pending_sw.changeset)
                .cloned();
            if let Some(receipt) = done {
                match self.writer.rollback_plan(&receipt.id) {
                    Ok(rollback) => {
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
            let current_head = self.staging.worktree_head(&pending_sw.worktree)?;
            if current_head != pending_sw.from {
                if let Some(from) = &pending_sw.from {
                    if let Err(err) = self.staging.checkout(lock, &pending_sw.worktree, from) {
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

        Err(Code::Io
            .err(format!(
                "接管写入失败，已整批恢复并复验字节、模式、所有权、链接与驱动，旧入口已恢复（未撤回导入提交）：{}",
                redact(&cause.message)
            ))
            .details(serde_json::json!({
                "batch_id": backup.batch_id,
                "rolled_back": true,
                "legacy_restored": true,
                "cause_code": cause.code,
            })))
    }

    /// Read-only preview of explicitly reverting an active takeover batch (`local.takeover_revert`).
    /// Never overwrites external edits; lists every conflicting path.
    pub fn preview_revert(&self, batch_id: &str) -> Result<RevertPreview> {
        let state = store::load_state(self.paths)?;
        if let Some(inc) = &state.revert_incomplete {
            return Err(Code::ExternalChange
                .err("上一次退回未完成，请先人工核对现场")
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": inc.batch_id,
                    "paths": inc.paths,
                })));
        }
        let record = state
            .batch(batch_id)
            .ok_or_else(|| Code::NotFound.err("takeover batch not found"))?;
        if record.status != BatchStatus::Active {
            return Err(Code::Blocked.err("only an active takeover batch can be reverted"));
        }
        let backup = store::load_backup(self.paths, batch_id)?
            .ok_or_else(|| Code::NotFound.err("permanent takeover backup not found"))?;
        let receipt_id = backup
            .receipt_id
            .as_deref()
            .ok_or_else(|| Code::NotFound.err("takeover batch has no recorded receipt"))?;

        let mut conflicts = verify::external_edits_since_takeover(self.guard, &backup)?;
        let driver_bad = verify::verify_drivers(self.guard, &backup.drivers)?;
        conflicts.extend(driver_bad);
        conflicts.sort();
        conflicts.dedup();

        let restore_paths: Vec<PathBuf> = backup.nodes.iter().map(|n| n.path.clone()).collect();
        if !conflicts.is_empty() {
            return Ok(RevertPreview {
                batch_id: batch_id.to_owned(),
                ready: false,
                external_conflicts: conflicts.clone(),
                plan: String::new(),
                binding: None,
                effects: Effects::none(),
                summary: vec![format!(
                    "检测到 {} 处接管后外部改动，为保护现场不会覆盖",
                    conflicts.len()
                )],
                restore_paths,
                legacy_entries_to_restore: backup.legacy_entries,
            });
        }

        let rollback = match self.writer.rollback_plan(receipt_id) {
            Ok(plan) => plan,
            Err(err) if Code::ExternalChange.is(&err) => {
                return Ok(RevertPreview {
                    batch_id: batch_id.to_owned(),
                    ready: false,
                    external_conflicts: restore_paths.clone(),
                    plan: String::new(),
                    binding: None,
                    effects: Effects::none(),
                    summary: vec!["检测到接管后外部改动，为保护现场不会覆盖".into()],
                    restore_paths,
                    legacy_entries_to_restore: backup.legacy_entries,
                });
            }
            Err(err) => return Err(err),
        };

        let owned = self.writer.ownership()?;
        let mut effects = redact_effects(&transforms::derive_effects(&rollback, &owned));
        // Giving agents back is a takeover too (review B M3): macOS verifies the device owner.
        effects.push(
            EffectKind::Takeover,
            None,
            format!("退回接管批次 `{batch_id}`，所有受管资源交还原工具"),
        );
        let mut scope: Vec<String> = restore_paths
            .iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect();
        scope.push(format!("batch:{batch_id}"));
        let before = digest_json(&(
            rollback
                .changes
                .iter()
                .map(|c| (&c.path, node_sha256(&c.before)))
                .collect::<Vec<_>>(),
            &owned,
            self.staging.worktree_head(self.worktree)?,
        ))?;
        let operations = rollback.digest()?;
        let binding =
            ConfirmationBinding::new("local.takeover_revert", scope, before, batch_id, operations);
        let plan = binding.digest()?;
        let summary = vec![
            format!(
                "整体退回接管批次 `{batch_id}`：恢复 {} 个受管资源、所有权与旧入口状态（不撤回已推导入提交）",
                restore_paths.len()
            ),
            format!("永久备份将保留在 {}", store::backup_file(self.paths, batch_id)?.display()),
        ];

        Ok(RevertPreview {
            batch_id: batch_id.to_owned(),
            ready: true,
            external_conflicts: Vec::new(),
            plan,
            binding: Some(binding),
            effects,
            summary,
            restore_paths,
            legacy_entries_to_restore: backup.legacy_entries,
        })
    }

    /// Obtain local interactive confirmation for reverting a takeover batch (`Confirm::Always`).
    pub fn authorize_revert(
        &self,
        caller: &Caller,
        preview: &RevertPreview,
    ) -> Result<Confirmation> {
        if !preview.ready {
            return Err(Code::ExternalChange
                .err("takeover revert detected external edits; resolve conflicts before reverting")
                .details(serde_json::json!({
                    "batch_id": preview.batch_id,
                    "conflicts": preview.external_conflicts,
                })));
        }
        let binding = preview
            .binding
            .as_ref()
            .ok_or_else(|| Code::Blocked.err("revert preview has no confirmation binding"))?;
        authorize(
            Confirm::Always,
            caller,
            binding,
            &preview.effects,
            &preview.summary,
        )?
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("local interactive confirmation required"))
    }

    /// Execute a confirmed explicit overall revert (`local.takeover_revert`) under `TxLock`.
    ///
    /// If ANY external edit is found (either at re-verify or during apply/verification),
    /// preserves the scene untouched, marks `"退回未完成"`, keeps BOTH Continuo's background
    /// writes AND controllable legacy entries paused, and NEVER reports success.
    pub fn revert(
        &self,
        lock: &TxLock,
        batch_id: &str,
        proof: &Confirmation,
    ) -> Result<RevertReport> {
        check_lock(self.paths, self.guard, lock)?;
        let mut state = store::load_state(self.paths)?;
        if let Some(inc) = &state.revert_incomplete {
            return Err(Code::ExternalChange
                .err("上一次退回未完成，请先人工核对现场")
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": inc.batch_id,
                    "paths": inc.paths,
                })));
        }
        if state.pending.is_some() || self.writer.switch_pending()?.is_some() {
            return Err(
                Code::JournalPending.err("an earlier transaction is still pending; recover first")
            );
        }
        let backup = store::load_backup(self.paths, batch_id)?
            .ok_or_else(|| Code::NotFound.err("permanent takeover backup not found"))?;
        let backup_path = store::backup_file(self.paths, batch_id)?;
        let receipt_id = backup
            .receipt_id
            .clone()
            .ok_or_else(|| Code::NotFound.err("takeover batch has no recorded receipt"))?;

        // Pause Continuo's own background writes while keeping controllable legacy entries paused.
        let pre_background_paused = state.background_paused;
        state.background_paused = true;
        state.legacy_paused = true;
        state.pending = Some(TakeoverJournal {
            batch_id: batch_id.to_owned(),
            kind: JournalKind::Revert,
            binding: proof.binding().to_owned(),
            commit: backup.commit.clone(),
            started_at: self.now,
            pre_background_paused,
            pre_legacy_entries: backup.legacy_entries.clone(),
            backup_ready: true,
            switch_id: None,
        });
        store::save_state(lock, &state)?;
        let mut sync_status = Status::load(self.paths)?;
        sync_status.paused = Some("整体退回执行中，两边自动写入保持暂停".into());
        sync_status.save(lock)?;

        let mark_incomplete = |state: &mut TakeoverState,
                               sync_status: &mut Status,
                               reason: String,
                               mut paths: Vec<PathBuf>|
         -> Result<RevertReport> {
            paths.sort();
            paths.dedup();
            state.background_paused = true;
            state.legacy_paused = true;
            state.pending = None;
            state.revert_incomplete = Some(RevertIncomplete {
                batch_id: batch_id.to_owned(),
                label: REVERT_INCOMPLETE_LABEL.into(),
                reason: redact(&reason),
                paths: paths.clone(),
                recorded_at: self.now,
            });
            upsert_batch(
                state,
                &backup,
                &backup_path,
                BatchStatus::RevertIncomplete,
                self.now,
            );
            store::save_state(lock, state)?;
            sync_status.paused = Some(format!(
                "{REVERT_INCOMPLETE_LABEL}：退回遇外部改动，两边自动写入均保持暂停"
            ));
            sync_status.save(lock)?;
            Err(Code::ExternalChange
                .err(format!(
                    "{REVERT_INCOMPLETE_LABEL}：退回过程中检测到外部改动，已保护现场，两边自动写入均保持暂停"
                ))
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": batch_id,
                    "reason": redact(&reason),
                    "paths": paths,
                    "background_paused": true,
                    "legacy_paused": true,
                })))
        };

        // Re-check for external edits under the lock BEFORE writing anything.
        let mut conflicts = verify::external_edits_since_takeover(self.guard, &backup)?;
        conflicts.extend(verify::verify_drivers(self.guard, &backup.drivers)?);
        if !conflicts.is_empty() {
            return mark_incomplete(
                &mut state,
                &mut sync_status,
                "external modification detected on managed files before revert".into(),
                conflicts,
            );
        }

        let rollback = match self.writer.rollback_plan(&receipt_id) {
            Ok(r) => r,
            Err(err) if Code::ExternalChange.is(&err) => {
                return mark_incomplete(
                    &mut state,
                    &mut sync_status,
                    "external modification detected by writer rollback_plan".into(),
                    backup.nodes.iter().map(|n| n.path.clone()).collect(),
                );
            }
            Err(err) => {
                state.background_paused = pre_background_paused;
                state.pending = None;
                store::save_state(lock, &state)?;
                sync_status.paused = None;
                sync_status.save(lock)?;
                return Err(err);
            }
        };

        // Re-verify confirmation binding under TxLock.
        let owned = self.writer.ownership()?;
        let mut scope: Vec<String> = backup
            .nodes
            .iter()
            .filter_map(|n| n.path.to_str().map(str::to_owned))
            .collect();
        scope.push(format!("batch:{batch_id}"));
        let before = digest_json(&(
            rollback
                .changes
                .iter()
                .map(|c| (&c.path, node_sha256(&c.before)))
                .collect::<Vec<_>>(),
            &owned,
            self.staging.worktree_head(self.worktree)?,
        ))?;
        let binding = ConfirmationBinding::new(
            "local.takeover_revert",
            scope,
            before,
            batch_id,
            rollback.digest()?,
        );
        if binding.digest()? != proof.binding() {
            state.background_paused = pre_background_paused;
            state.pending = None;
            store::save_state(lock, &state)?;
            sync_status.paused = None;
            sync_status.save(lock)?;
            return Err(Code::ConfirmationStale
                .err("the revert plan changed after confirmation; preview again"));
        }

        // Write C4 Switch journal for the revert.
        let switch_id = uuid::Uuid::new_v4().to_string();
        let current_head = self.staging.worktree_head(self.worktree)?;
        let ledger_path = Ledger::path(self.paths);
        let ledger_node = rollback.changes.iter().find(|c| c.path == ledger_path);
        let switch = Switch {
            id: switch_id.clone(),
            kind: "local.takeover_revert".into(),
            record: None,
            plan: proof.binding().to_owned(),
            worktree: self.worktree.to_path_buf(),
            from: current_head.clone(),
            to: backup.worktree_commit_before.clone(),
            changeset: rollback.digest()?,
            receipts_before: self.writer.receipts()?.len(),
            nodes: rollback
                .changes
                .iter()
                .filter(|c| c.path != ledger_path && !c.is_noop())
                .map(|c| SwitchNode {
                    path: c.path.clone(),
                    before: node_sha256(&c.before),
                    after: node_sha256(&c.after),
                })
                .collect(),
            links: rollback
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
                before: ledger_node.and_then(|c| node_sha256(&c.before)),
                after: ledger_node.and_then(|c| node_sha256(&c.after)),
            },
        };
        if let Some(j) = &mut state.pending {
            j.switch_id = Some(switch_id.clone());
        }
        store::save_state(lock, &state)?;
        self.writer.begin_switch(lock, &switch)?;

        let apply_res = (|| -> Result<Option<String>> {
            self.fault("before_revert_apply")?;
            let r = self.writer.apply(lock, &rollback)?;
            self.fault("after_revert_apply")?;
            if current_head != backup.worktree_commit_before {
                if let Some(prev) = &backup.worktree_commit_before {
                    self.staging.checkout(lock, self.worktree, prev)?;
                }
            }
            Ok(r.map(|r| r.id))
        })();

        let revert_receipt_id = match apply_res {
            Ok(id) => id,
            Err(err) => {
                // Attempt recovery; any unknown state preserves scene and marks RevertIncomplete.
                if let Ok(rep) = self.writer.recover(lock) {
                    if let Recovery::Blocked { paths } = rep.action {
                        return mark_incomplete(
                            &mut state,
                            &mut sync_status,
                            "revert interrupted with externally modified files".into(),
                            paths,
                        );
                    }
                }
                return mark_incomplete(
                    &mut state,
                    &mut sync_status,
                    format!("revert execution failed: {}", err.message),
                    Vec::new(),
                );
            }
        };

        // Full verification BEFORE restoring controllable legacy entries!
        let check = verify::verify_full_restore(
            self.guard,
            self.paths,
            self.writer,
            self.staging,
            self.worktree,
            &backup,
        )?;
        if !check.ok() {
            return mark_incomplete(
                &mut state,
                &mut sync_status,
                check.reasons.join("; "),
                check.mismatches,
            );
        }

        self.writer
            .finish_switch(lock, &switch, SwitchOutcome::Completed, self.now)?;

        // ONLY AFTER full verification passes: restore controllable legacy entries!
        if let Err(err) = self
            .hooks
            .legacy()
            .restore_controllable(&backup.legacy_entries)
        {
            return mark_incomplete(
                &mut state,
                &mut sync_status,
                format!(
                    "restoring controllable legacy entries failed: {}",
                    err.message
                ),
                Vec::new(),
            );
        }

        state.writer_switched = false;
        state.active_batch = None;
        state.background_paused = false;
        state.legacy_paused = false;
        state.pending = None;
        state.paused_targets.clear();
        upsert_batch(
            &mut state,
            &backup,
            &backup_path,
            BatchStatus::Reverted,
            self.now,
        );
        store::save_state(lock, &state)?;
        sync_status.paused = None;
        sync_status.save(lock)?;

        Ok(RevertReport {
            batch_id: batch_id.to_owned(),
            receipt_id: revert_receipt_id,
            switch_id,
            restored_paths: backup.nodes.iter().map(|n| n.path.clone()).collect(),
            legacy_restored: true,
            drivers_verified: backup.drivers.len(),
            backup_preserved: backup_path,
        })
    }

    /// Recover an interrupted takeover or revert journal after a crash/restart, reusing A3
    /// `Writer::recover` and C4 `Switch` recovery.
    pub fn recover(&self, lock: &TxLock) -> Result<Option<RecoveryOutcome>> {
        check_lock(self.paths, self.guard, lock)?;
        let report = self.writer.recover(lock)?;
        let mut state = store::load_state(self.paths)?;
        let mut sync_status = Status::load(self.paths)?;

        if let Recovery::Blocked { paths } = report.action {
            let batch_id = state
                .pending
                .as_ref()
                .map(|j| j.batch_id.clone())
                .unwrap_or_else(|| "unknown".into());
            state.background_paused = true;
            state.legacy_paused = true;
            state.pending = None;
            state.revert_incomplete = Some(RevertIncomplete {
                batch_id: batch_id.clone(),
                label: REVERT_INCOMPLETE_LABEL.into(),
                reason: "interrupted transaction met externally modified files".into(),
                paths: paths.clone(),
                recorded_at: self.now,
            });
            store::save_state(lock, &state)?;
            sync_status.paused = Some(format!(
                "{REVERT_INCOMPLETE_LABEL}：重启恢复遇外部改动，两边自动写入保持暂停"
            ));
            sync_status.save(lock)?;
            return Err(Code::ExternalChange
                .err(format!(
                    "{REVERT_INCOMPLETE_LABEL}：恢复遇外部改动，已保护现场"
                ))
                .details(serde_json::json!({
                    "status": REVERT_INCOMPLETE_LABEL,
                    "batch_id": batch_id,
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
        let pending_sw = self.writer.switch_pending()?;

        match journal.kind {
            JournalKind::Takeover => {
                if let (Some(sw), Some(mut backup)) = (pending_sw, backup) {
                    let receipts = self.writer.receipts()?;
                    let done = receipts
                        .iter()
                        .skip(sw.receipts_before)
                        .find(|r| r.changeset == sw.changeset)
                        .cloned();
                    if let Some(receipt) = done {
                        // Native transaction succeeded before crash: finish checkout & verify,
                        // or roll back cleanly if checkout/verification fails.
                        let checkout_ok = if let Some(to) = &sw.to {
                            if self.staging.worktree_head(&sw.worktree)?.as_deref()
                                != Some(to.as_str())
                            {
                                self.staging.checkout(lock, &sw.worktree, to).is_ok()
                            } else {
                                true
                            }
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
                            state.writer_switched = true;
                            state.active_batch = Some(journal.batch_id.clone());
                            state.background_paused = false;
                            state.legacy_paused = true;
                            state.pending = None;
                            upsert_batch(
                                &mut state,
                                &backup,
                                &backup_path,
                                BatchStatus::Active,
                                self.now,
                            );
                            store::save_state(lock, &state)?;
                            sync_status.paused = None;
                            sync_status.save(lock)?;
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
                        // Native transaction did not complete; verify pre-takeover state & restore legacy.
                        let check = verify::verify_full_restore(
                            self.guard,
                            self.paths,
                            self.writer,
                            self.staging,
                            self.worktree,
                            &backup,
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
                    // Crashed before switch began (nothing native written yet): restore legacy.
                    self.hooks
                        .legacy()
                        .restore_controllable(&journal.pre_legacy_entries)?;
                    state.background_paused = journal.pre_background_paused;
                    state.legacy_paused = false;
                    state.pending = None;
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
                if let (Some(sw), Some(backup)) = (pending_sw, backup) {
                    let check = verify::verify_full_restore(
                        self.guard,
                        self.paths,
                        self.writer,
                        self.staging,
                        self.worktree,
                        &backup,
                    )?;
                    if check.ok() {
                        self.writer
                            .finish_switch(lock, &sw, SwitchOutcome::Completed, self.now)?;
                        self.hooks
                            .legacy()
                            .restore_controllable(&backup.legacy_entries)?;
                        state.writer_switched = false;
                        state.active_batch = None;
                        state.background_paused = false;
                        state.legacy_paused = false;
                        state.pending = None;
                        upsert_batch(
                            &mut state,
                            &backup,
                            &backup_path,
                            BatchStatus::Reverted,
                            self.now,
                        );
                        store::save_state(lock, &state)?;
                        sync_status.paused = None;
                        sync_status.save(lock)?;
                        return Ok(Some(RecoveryOutcome::Completed {
                            batch_id: journal.batch_id,
                            kind: JournalKind::Revert,
                        }));
                    }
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
                        "{REVERT_INCOMPLETE_LABEL}：中断退回恢复遇异常，两边自动写入保持暂停"
                    ));
                    sync_status.save(lock)?;
                    return Err(Code::ExternalChange
                        .err(format!("{REVERT_INCOMPLETE_LABEL}：退回恢复未通过核验"))
                        .details(serde_json::json!({
                            "status": REVERT_INCOMPLETE_LABEL,
                            "paths": check.mismatches,
                        })));
                }
                state.pending = None;
                store::save_state(lock, &state)?;
            }
        }
        Ok(None)
    }

    /// Detect whether legacy tools (`me sync`, `link-rules`, `link-skills`, `sync-all`, etc.)
    /// wrote legacy markers or re-pointed managed links back after takeover.
    ///
    /// When detected: records the alert and observed state digest (never overwrites the file),
    /// pauses all affected landings in `TakeoverState::paused_targets`, and marks `Status.paused`.
    /// Never reads or writes Hermes `memories/` or any unmanaged directory.
    pub fn detect_writeback(&self, lock: &TxLock) -> Result<WritebackReport> {
        check_lock(self.paths, self.guard, lock)?;
        let mut state = store::load_state(self.paths)?;
        let Some(batch_id) = state.active_batch.clone() else {
            return Ok(WritebackReport {
                alerts: Vec::new(),
                paused_targets: state.paused_targets.into_iter().collect(),
            });
        };
        let Some(backup) = store::load_backup(self.paths, &batch_id)? else {
            return Ok(WritebackReport {
                alerts: Vec::new(),
                paused_targets: state.paused_targets.into_iter().collect(),
            });
        };

        let mut new_alerts = Vec::new();
        let mut checked_skill_parents = BTreeSet::new();

        for node in &backup.nodes {
            // Defense in depth: never read auto-memory paths.
            if node.path.components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("memories"))
            }) {
                continue;
            }
            let current = verify::read_node(self.guard, &node.path)?;
            let observed_digest = node_sha256(&current);
            match &current {
                Some(NodeState::File { content, .. }) => {
                    if let Ok(text) = std::str::from_utf8(content) {
                        let markers = legacy::scan_legacy_markers(text);
                        for marker in markers {
                            new_alerts.push(WritebackAlert {
                                batch_id: batch_id.clone(),
                                path: node.path.clone(),
                                targets: node.targets.clone(),
                                marker,
                                observed_digest: observed_digest.clone(),
                                detected_at: self.now,
                            });
                        }
                    }
                }
                Some(NodeState::Symlink { target }) => {
                    if let Some(orig) = backup.original_links.get(&node.path) {
                        if target == orig && observed_digest != node.after_sha256 {
                            new_alerts.push(WritebackAlert {
                                batch_id: batch_id.clone(),
                                path: node.path.clone(),
                                targets: node.targets.clone(),
                                marker: format!(
                                    "legacy-symlink-restored:{}",
                                    redact(&orig.display().to_string())
                                ),
                                observed_digest: observed_digest.clone(),
                                detected_at: self.now,
                            });
                        }
                    }
                    if let Some(parent) = node.path.parent() {
                        if checked_skill_parents.insert(parent.to_path_buf()) {
                            for m in MY_HUB_SKILL_MARKERS {
                                let marker_path = parent.join(m);
                                if let Ok(Some(m_node)) =
                                    verify::read_node(self.guard, &marker_path)
                                {
                                    new_alerts.push(WritebackAlert {
                                        batch_id: batch_id.clone(),
                                        path: marker_path,
                                        targets: node.targets.clone(),
                                        marker: m.into(),
                                        observed_digest: Some(m_node.sha256()),
                                        detected_at: self.now,
                                    });
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if !new_alerts.is_empty() {
            for alert in &new_alerts {
                for tid in &alert.targets {
                    state.paused_targets.insert(tid.clone());
                }
            }
            state.writeback_alerts.extend(new_alerts.clone());
            store::save_state(lock, &state)?;
            let paused_list: Vec<String> = state.paused_targets.iter().cloned().collect();
            let mut sync_status = Status::load(self.paths)?;
            sync_status.paused = Some(format!(
                "检测到旧工具标记写回，已报警并暂停相关落点：{}",
                paused_list.join(", ")
            ));
            sync_status.save(lock)?;
        }

        Ok(WritebackReport {
            alerts: new_alerts,
            paused_targets: state.paused_targets.into_iter().collect(),
        })
    }
}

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
