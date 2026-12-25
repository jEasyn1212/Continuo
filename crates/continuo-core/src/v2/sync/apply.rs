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
//! * it did not: the writer has taken back what it wrote, so a native file with other bytes was
//!   changed by somebody else and stays. The ledger must be at its old bytes, the worktree
//!   returns to the old commit, and the switch is closed as rolled back;
//! * anything else (another ledger, a refused rollback) pauses with the journal kept, and
//!   nothing is overwritten.
//!
//! A change whose switch rolled back twice in a row is only attempted again when a person asks.
use super::{
    compute::{Planned, ROUND},
    Engine, Path, Report,
};
use crate::{
    v2::{
        contract::{plan::node_sha256, Changeset, Code, NodeState, Receipt, Recovery, TxLock},
        effective::{
            status::{Cause, Failure, Notice, Status, Stop},
            RecordKind,
        },
        secrets::sealed::Confidential,
        writer::{refused_node, Switch, SwitchLink, SwitchNode, SwitchOutcome, Writer},
    },
    Result,
};

fn paused(detail: &str) -> crate::Error {
    Code::ExternalChange
        .err("上一次写到一半停了，现在接不上也退不回去，所以先停着，没有覆盖任何内容")
        .details(serde_json::json!({ "detail": detail }))
}

/// Write down where an unfinished switch stopped, before its files go back: with `cause` when the
/// write itself said it, without when the program was ended. It is only told to the person, so
/// not being able to write it down stops nothing.
pub(crate) fn note_stop(writer: &Writer, lock: &TxLock, cause: Option<&crate::Error>) {
    let note = || -> Result<()> {
        let pending = writer.switch_pending()?;
        let Some(sw) = pending.filter(|sw| sw.kind.starts_with("sync.")) else {
            return Ok(());
        };
        let mut status = Status::load(lock.paths())?;
        if cause.is_none() && status.stop.as_ref().is_some_and(|s| s.switch == sw.id) {
            return Ok(());
        }
        // The error names the file when it was about one, of the agents or of the library.
        let detail = |key: &str| cause.and_then(|e| e.details.as_ref()?.get(key));
        let named = cause.and_then(refused_node).or_else(|| {
            let first = detail("paths")?.get(0)?.as_str()?;
            Some(sw.worktree.join(first))
        });
        status.stop = Some(Stop {
            path: match named {
                Some(path) => Some(path),
                None => writer.stopped_at()?,
            },
            switch: sw.id,
            cause: cause.map(|e| Cause {
                code: e.code.clone(),
                message: match detail("reason").and_then(|reason| reason.as_str()) {
                    Some(reason) => format!("{}: {reason}", e.message),
                    None => e.message.clone(),
                },
            }),
        });
        status.save(lock)
    };
    let _ = note();
}

/// [`paused`] because of `cause`: the files it names, or else the checkout at `library`, and why.
/// Files of the library are relative to it.
fn paused_by(detail: &str, library: Option<&Path>, cause: &crate::Error) -> crate::Error {
    let base = library.unwrap_or(Path::new(""));
    let named = cause.details.as_ref().and_then(|d| d["paths"].as_array());
    let mut paths: Vec<_> = named
        .into_iter()
        .flatten()
        .filter_map(|path| Some(base.join(path.as_str()?)))
        .collect();
    if paths.is_empty() {
        paths.extend(library.map(Path::to_path_buf));
    }
    let stuck: Vec<_> = paths
        .iter()
        .map(|path| serde_json::json!({"path": path, "code": cause.code, "reason": cause.message}))
        .collect();
    let mut details = serde_json::json!({ "detail": detail, "paths": paths, "stuck": stuck });
    // What the cause knows better than the general advice.
    for key in ["git", "next"] {
        if let Some(value) = cause.details.as_ref().and_then(|d| d.get(key)) {
            details[key] = value.clone();
        }
    }
    paused(detail).details(details)
}

impl Engine<'_> {
    /// The version a switch from `from` to `to` brings to `place`: `native` is what it writes
    /// there itself, the rest comes with the checkout. `None` when it leaves the place alone, or
    /// nobody can tell.
    fn brings(
        &self,
        place: &Path,
        (from, to): (Option<&str>, Option<&str>),
        native: Option<Option<String>>,
    ) -> Option<String> {
        let version = |v: Option<String>| v.unwrap_or_else(|| "deleted".into());
        if let Some(after) = native {
            return Some(version(after));
        }
        let path = place.strip_prefix(self.worktree).ok()?.to_str()?;
        let blob = |commit: &str| Some(self.staging.blob_ids(commit).ok()?.remove(path));
        let before = from.map_or(Some(None), blob)?;
        let after = blob(to?)?;
        (before != after).then(|| version(after))
    }

    /// [`Self::brings`] for the place where `status` has it that a write stopped.
    fn planned(&self, status: &Status, p: &Planned) -> Option<String> {
        let place = status.failure.as_ref()?.place()?;
        let mut native = p.native.effective().filter(|c| c.path == place);
        let native = native.next().map(|c| node_sha256(&c.after));
        self.brings(place, (p.from.as_deref(), p.to.as_deref()), native)
    }

    fn switched(&self, place: Option<&Path>, sw: &Switch) -> Option<String> {
        let place = place?;
        let mut native = sw.nodes.iter().filter(|n| n.path == place);
        let native = native.next().map(|n| n.after.clone());
        self.brings(place, (sw.from.as_deref(), sw.to.as_deref()), native)
    }

    /// `sw` is over. Only the change that failed before ends its record or adds to it, and a
    /// round, which has everything that is still to be written; anything else that a person or a
    /// program asked for says nothing about it.
    fn ended(&self, status: &mut Status, sw: &Switch, outcome: SwitchOutcome) {
        let about = status.failure.as_ref().is_none_or(|f| {
            sw.kind == ROUND || sw.plan == f.plan || self.switched(f.place(), sw).is_some()
        });
        if !about {
            status.stop = None;
        } else if outcome == SwitchOutcome::Completed {
            status.succeeded();
        } else {
            let at = status.stop.as_ref().and_then(|s| s.path.clone());
            status.failed(&sw.plan, self.switched(at.as_deref(), sw));
        }
    }

    /// `asked`: a person asked for exactly this just now, so it is tried whatever came of it
    /// before.
    pub(super) fn execute(&self, mut p: Planned, asked: bool) -> Result<Report> {
        let paths = self.lock.paths();
        let mut status = Status::load(paths)?;
        if !asked && status.stopped(&p.plan, self.planned(&status, &p).as_deref()) {
            let refusal = status.refusal(self.lock.guard().home());
            return Err(refusal.unwrap_or_else(|| Code::Internal.err("missing failure record")));
        }
        let confidential = Confidential::load(self.staging);
        let mut revert = None;
        if let Some(inverse) = &p.inverse {
            // The size is known before the commit is: it takes no more than this.
            let mut full = p.ledger.clone();
            if let Some(undo) = full.records.last_mut() {
                undo.commit = Some("0".repeat(64));
            }
            full.stage(paths, &p.loaded, &confidential)?;
            let undo = p
                .ledger
                .records
                .last_mut()
                .filter(|r| r.kind == RecordKind::Undo && Some(&r.id) == p.record.as_ref())
                .ok_or_else(|| Code::Internal.err("missing undo record"))?;
            revert = Some(self.staging.stage_inverse(self.lock, inverse)?);
            undo.commit = revert.clone();
        }
        let staged = p.ledger.stage(paths, &p.loaded, &confidential)?;
        let ledger_change = staged.change.clone();
        let ledger_path = ledger_change.path.clone();
        let mut changes = p.native.changes.clone();
        changes.push(ledger_change.clone());
        let changeset = Changeset {
            changes,
            reverts: None,
            links: p.native.links.clone(),
        };
        let moves_worktree = p.to.is_some() && p.to != p.from;
        let mut report = Report {
            method: p.method,
            commit: p.ledger.applied.clone(),
            record: p.record.clone(),
            applied: p.moved.iter().map(|c| c.key.clone()).collect(),
            held: self.views(&p.ledger)?,
            manual_steps: p.manual_steps.clone(),
            given_back: (p.given_back.iter().filter(|_| !p.lost).cloned()).collect(),
            takeover_lost: p.lost,
            not_started: p.not_started.iter().cloned().collect(),
            written_back: p.written_back.iter().cloned().collect(),
            unreachable: p.unreachable.clone(),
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
        staged
            .texts
            .write_with_fault(self.lock, &mut |step| self.hooks.fault(step))?;
        self.fault("after_texts")?;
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
        let written = || -> Result<()> {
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
            if let Some(commit) = &revert {
                self.staging.finish_inverse(self.lock, commit)?;
            }
            self.fault("receipt")
        };
        if let Err(cause) = written() {
            note_stop(self.writer, self.lock, Some(&cause));
            return Err(cause);
        }
        if revert.is_some() {
            report.commit = revert;
        }
        self.writer
            .finish_switch(self.lock, &switch, SwitchOutcome::Completed, self.now)?;
        self.settle(&mut status, &p)?;
        report.summary = status.summary.clone();
        Ok(report)
    }

    /// Bookkeeping after a completed (or empty) switch.
    fn settle(&self, status: &mut Status, p: &Planned) -> Result<()> {
        // Only the change that failed before ends its record, or a round, which has everything
        // that is still to be written.
        let its = |f: &Failure| f.plan == p.plan || self.planned(status, p).is_some();
        if p.whole || status.failure.as_ref().is_some_and(its) {
            status.succeeded();
        }
        // That an earlier tool writes again stays said for as long as something waits for it.
        if p.written_back.is_empty() {
            status.paused = None;
        }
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
        for (target, entry, secret) in &p.grants {
            self.hooks.granted(self.lock, target, entry, secret)?;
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
        note_stop(self.writer, self.lock, None);
        let report = self.writer.recover(self.lock)?;
        if let Recovery::Blocked { paths } = &report.action {
            return Err(Code::ExternalChange
                .err("上一次写到一半停了，之后有文件被改过；改过的内容都留着，写入先停在这里")
                .details(serde_json::json!({ "paths": paths })));
        }
        let Some(sw) = self.writer.switch_pending()? else {
            return Ok(None);
        };
        let mut status = Status::load(self.lock.paths())?;
        let receipts = self.writer.receipts()?;
        // Not when an earlier attempt returned the native half already and the worktree could not
        // follow it.
        let returned = |r: &Receipt| receipts.iter().any(|b| b.reverts.as_ref() == Some(&r.id));
        let done = receipts
            .iter()
            .skip(sw.receipts_before)
            .find(|r| r.changeset == sw.changeset && !returned(r));
        let ledger_now = self.writer.node_digest(&sw.ledger.path)?;
        if let Some(receipt) = done {
            if ledger_now != sw.ledger.after {
                return Err(paused("写完以后，生效记录又变了"));
            }
            let from = sw.from.as_deref();
            let moved = |commit: &str, other: Option<&str>| {
                self.staging.resume(self.lock, &sw.worktree, commit, other)
            };
            let followed = sw.to.as_deref().map(|to| moved(to, from));
            if followed.is_some_and(|moved| moved.is_err()) {
                // The worktree cannot follow: return the native half, but for what somebody
                // changed since.
                let edited = |e| paused_by("写完以后，agent 的文件又变了", None, &e);
                let rollback = self.writer.rollback_plan_keeping(&receipt.id);
                let rollback = rollback.map_err(edited)?;
                self.writer.apply(self.lock, &rollback).map_err(edited)?;
                if let Some(from) = from {
                    moved(from, sw.to.as_deref()).map_err(|e| {
                        paused_by("知识库目录换不回原来的版本", Some(&sw.worktree), &e)
                    })?;
                }
                self.writer
                    .finish_switch(self.lock, &sw, SwitchOutcome::RolledBack, self.now)?;
                self.ended(&mut status, &sw, SwitchOutcome::RolledBack);
                status.save(self.lock)?;
                return Ok(Some(SwitchOutcome::RolledBack));
            }
            if sw.kind == "sync.undo_apply" {
                let ledger =
                    crate::v2::effective::Ledger::load(self.lock.paths(), self.writer)?.ledger;
                let undo = sw
                    .record
                    .as_deref()
                    .and_then(|id| ledger.record(id))
                    .filter(|r| r.kind == RecordKind::Undo)
                    .ok_or_else(|| paused("找不到这次撤销的记录"))?;
                if let Some(commit) = &undo.commit {
                    self.staging.finish_inverse(self.lock, commit)?;
                }
            }
            self.writer
                .finish_switch(self.lock, &sw, SwitchOutcome::Completed, self.now)?;
            self.ended(&mut status, &sw, SwitchOutcome::Completed);
            status.save(self.lock)?;
            return Ok(Some(SwitchOutcome::Completed));
        }
        if ledger_now != sw.ledger.before {
            return Err(paused("生效记录不是写之前的样子"));
        }
        if let Some(from) = &sw.from {
            self.staging
                .resume(self.lock, &sw.worktree, from, sw.to.as_deref())
                .map_err(|e| {
                    let detail = "知识库目录换不回确认过的版本";
                    paused_by(detail, Some(&sw.worktree), &e)
                })?;
        }
        self.writer
            .finish_switch(self.lock, &sw, SwitchOutcome::RolledBack, self.now)?;
        self.ended(&mut status, &sw, SwitchOutcome::RolledBack);
        status.save(self.lock)?;
        Ok(Some(SwitchOutcome::RolledBack))
    }
}
