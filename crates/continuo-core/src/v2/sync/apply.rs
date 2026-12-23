//! Executing a computed switch and recovering an interrupted one (review 5, M1 exit ⑪).
//!
//! Order: switch journal (old and new checkout, native digests, frozen entries, ledger before
//! and after) → one writer transaction with the native changes and the ledger → checkout of
//! the active worktree → switch receipt, journal cleared. Any error leaves the journal; the
//! next call recovers before doing anything else:
//!
//! * the writer transaction completed (its receipt exists): the ledger must be at its new
//!   bytes, the worktree is moved to the new commit, and the switch completes; when the
//!   checkout is refused, the native half is rolled back through the writer instead;
//! * it did not: every native node and the ledger must be back at their old bytes, the
//!   worktree returns to the old commit, and the switch is closed as rolled back;
//! * anything else (bytes nobody journaled, a refused rollback) pauses with the journal kept,
//!   and nothing is overwritten.
//!
//! A plan whose switch rolled back twice in a row is not attempted again.
use super::{compute::Planned, views, Engine, Report};
use crate::{
    v2::{
        contract::{plan::node_sha256, Changeset, Code, NodeState, Recovery},
        effective::{
            status::{Notice, Status},
            RecordKind,
        },
        writer::{Switch, SwitchLink, SwitchNode, SwitchOutcome},
    },
    Result,
};

fn paused(detail: &str) -> crate::Error {
    Code::ExternalChange
        .err("an interrupted apply could not be completed or rolled back; it is paused and nothing was overwritten")
        .details(serde_json::json!({ "detail": detail }))
}

impl Engine<'_> {
    pub(super) fn execute(&self, mut p: Planned) -> Result<Report> {
        let paths = self.lock.paths();
        let mut status = Status::load(paths)?;
        if status.stopped(&p.plan) {
            return Err(Code::Blocked.err(
                "this change failed twice in a row and is not retried automatically; review it on this machine",
            ));
        }
        let mut revert = None;
        if let Some(inverse) = &p.inverse {
            let undo = p
                .ledger
                .records
                .last_mut()
                .filter(|r| r.kind == RecordKind::Undo && Some(&r.id) == p.record.as_ref())
                .ok_or_else(|| Code::Internal.err("missing undo record"))?;
            revert = Some(self.staging.stage_inverse(self.lock, inverse)?);
            undo.commit = revert.clone();
        }
        let ledger_change = p.ledger.change(paths, &p.loaded)?;
        let ledger_path = ledger_change.path.clone();
        let mut changes = p.native.changes.clone();
        changes.push(ledger_change.clone());
        let changeset = Changeset {
            changes,
            reverts: None,
        };
        let moves_worktree = p.to.is_some() && p.to != p.from;
        let mut report = Report {
            method: p.method,
            commit: p.ledger.applied.clone(),
            record: p.record.clone(),
            applied: p.moved.iter().map(|c| c.key.clone()).collect(),
            held: views(&p.ledger),
            given_back: (p.given_back.iter().filter(|_| !p.lost).cloned()).collect(),
            takeover_lost: p.lost,
            not_started: p.not_started.iter().cloned().collect(),
            checkout: p.to.clone(),
            advanced: moves_worktree,
            summary: p.offline.clone().or(status.summary.clone()),
            disclosure: self.disclosure(&status),
            recovered: None,
        };
        let ownership = changeset.ownership_changed(&self.writer.ownership()?);
        if changeset.is_noop() && !ownership && !moves_worktree {
            self.settle(&mut status, &p)?;
            return Ok(report);
        }
        let switch = Switch {
            id: uuid::Uuid::new_v4().to_string(),
            kind: p.method.to_owned(),
            plan: p.plan.clone(),
            worktree: self.worktree.to_path_buf(),
            from: p.from.clone(),
            to: p.to.clone(),
            changeset: changeset.digest()?,
            receipts_before: self.writer.receipts()?.len(),
            nodes: changeset
                .changes
                .iter()
                .filter(|c| c.path != ledger_path && !c.is_noop())
                .map(|c| SwitchNode {
                    path: c.path.clone(),
                    before: node_sha256(&c.before),
                    after: node_sha256(&c.after),
                })
                .collect(),
            links: changeset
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
            held: p.held.iter().map(|h| h.key.to_string()).collect(),
            ledger: SwitchNode {
                path: ledger_path,
                before: node_sha256(&ledger_change.before),
                after: node_sha256(&ledger_change.after),
            },
            record: p.record.clone(),
        };
        self.writer.begin_switch(self.lock, &switch)?;
        self.fault("native")?;
        {
            let _by_hand = (!p.brought_back.is_empty()).then(|| self.lock.by_hand());
            self.writer.apply(self.lock, &changeset)?;
        }
        self.fault("checkout")?;
        if moves_worktree {
            let to = p.to.as_deref().unwrap_or_default();
            self.staging.checkout(self.lock, self.worktree, to)?;
        }
        if let Some(commit) = revert {
            self.staging.finish_inverse(self.lock, &commit)?;
            report.commit = Some(commit);
        }
        self.fault("receipt")?;
        self.writer
            .finish_switch(self.lock, &switch, SwitchOutcome::Completed, self.now)?;
        self.settle(&mut status, &p)?;
        report.summary = status.summary.clone();
        Ok(report)
    }

    /// Bookkeeping after a completed (or empty) switch.
    fn settle(&self, status: &mut Status, p: &Planned) -> Result<()> {
        status.failure = None;
        status.paused = None;
        if let Some(at) = p.fetched_at {
            status.last_remote_check = Some(at);
            status.acknowledged = None;
        }
        if p.offline.is_some() {
            status.summary = p.offline.clone();
        }
        if let (Some(id), Some(record)) = (&p.record, p.ledger.records.last()) {
            if record.kind == RecordKind::Auto && &record.id == id {
                status.notices.push(Notice {
                    record: id.clone(),
                    at: self.now,
                    entries: record.changes.iter().map(|c| c.key.to_string()).collect(),
                });
            }
        }
        status.save(self.lock)?;
        // C3 observes every effective-version change, including removals and rollbacks.
        for (target, secret) in &p.grants {
            self.hooks.granted(self.lock, target, secret)?;
        }
        // The switch has its receipt and no active reader points to discarded
        // copies. The cleanup gets its own journal and rechecks every node.
        crate::v2::effective::held::collect(
            self.lock,
            self.writer,
            &p.ledger,
            &self.hooks.drivers()?,
            self.hooks.read_copies(),
        )
    }

    /// Complete or roll back an interrupted switch. `None` when nothing was pending.
    pub fn recover(&self) -> Result<Option<SwitchOutcome>> {
        let report = self.writer.recover(self.lock)?;
        if let Recovery::Blocked { paths } = &report.action {
            return Err(Code::ExternalChange
                .err("an interrupted apply met files changed by someone else; they were kept and the apply is paused")
                .details(serde_json::json!({ "paths": paths })));
        }
        let Some(sw) = self.writer.switch_pending()? else {
            return Ok(None);
        };
        let mut status = Status::load(self.lock.paths())?;
        let receipts = self.writer.receipts()?;
        let done = receipts
            .iter()
            .skip(sw.receipts_before)
            .find(|r| r.changeset == sw.changeset)
            .cloned();
        let head = self.staging.worktree_head(&sw.worktree)?;
        let ledger_now = self.writer.node_digest(&sw.ledger.path)?;
        if let Some(receipt) = done {
            if ledger_now != sw.ledger.after {
                return Err(paused("the effective ledger changed after the apply"));
            }
            if head != sw.to {
                if let Some(to) = &sw.to {
                    if self.staging.checkout(self.lock, &sw.worktree, to).is_err() {
                        // The worktree cannot follow: return the native half.
                        let rollback = self
                            .writer
                            .rollback_plan(&receipt.id)
                            .map_err(|_| paused("native files changed after the apply"))?;
                        self.writer
                            .apply(self.lock, &rollback)
                            .map_err(|_| paused("native files changed after the apply"))?;
                        if head != sw.from {
                            if let Some(from) = &sw.from {
                                self.staging
                                    .checkout(self.lock, &sw.worktree, from)
                                    .map_err(|_| paused("the worktree cannot return"))?;
                            }
                        }
                        self.writer.finish_switch(
                            self.lock,
                            &sw,
                            SwitchOutcome::RolledBack,
                            self.now,
                        )?;
                        status.failed(&sw.plan);
                        status.save(self.lock)?;
                        return Ok(Some(SwitchOutcome::RolledBack));
                    }
                }
            }
            if sw.kind == "sync.undo_apply" {
                let ledger =
                    crate::v2::effective::Ledger::load(self.lock.paths(), self.writer)?.ledger;
                let undo = sw
                    .record
                    .as_deref()
                    .and_then(|id| ledger.record(id))
                    .filter(|r| r.kind == RecordKind::Undo)
                    .ok_or_else(|| paused("missing receipt-backed undo record"))?;
                if let Some(commit) = &undo.commit {
                    self.staging.finish_inverse(self.lock, commit)?;
                }
            }
            self.writer
                .finish_switch(self.lock, &sw, SwitchOutcome::Completed, self.now)?;
            status.failure = None;
            status.save(self.lock)?;
            return Ok(Some(SwitchOutcome::Completed));
        }
        let managed = sw.nodes.iter().map(|n| n.path.as_path()).collect();
        for node in &sw.nodes {
            if self.writer.digest_among(&managed, &node.path)? != node.before {
                return Err(paused(
                    "a native file is neither at its old nor its new bytes",
                ));
            }
        }
        if ledger_now != sw.ledger.before {
            return Err(paused("the effective ledger is not at its old bytes"));
        }
        if head != sw.from {
            if let Some(from) = &sw.from {
                self.staging
                    .checkout(self.lock, &sw.worktree, from)
                    .map_err(|_| paused("the worktree cannot return to the approved commit"))?;
            }
        }
        self.writer
            .finish_switch(self.lock, &sw, SwitchOutcome::RolledBack, self.now)?;
        status.failed(&sw.plan);
        status.save(self.lock)?;
        Ok(Some(SwitchOutcome::RolledBack))
    }
}
