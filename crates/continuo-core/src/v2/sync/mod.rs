//! C4 · applying what Git received (core-model 7.6, appendix D; sync.md 「三档」).
//!
//! Git only merges into the staging `main` (C1). A round renders the integrated commit for
//! this machine and moves the effective state forward entry by entry:
//!
//! * plain text with no high-risk effect, on a resource without local edits, applies
//!   automatically under `auto_apply = "text"` (the default), is recorded and can be undone
//!   locally with one action;
//! * a local hand edit, or an entry this machine undid and that changed again, asks first;
//! * executable behaviour, imports, permissions, deletions, layout, connections and credential
//!   destinations always need a local confirmation; `unknown` pauses.
//!
//! Frozen entries keep their first approved version (A) while later arrivals only replace the
//! candidate, so a confirmation shows A→C. Every reader stays on A: worktree-backed entries are
//! served from held copies, `${skill_dir:}` resolves to verified copies, and when a reader
//! cannot be redirected the active worktree does not advance. Each round is one switch: a
//! journal written before the first native change records the old checkout, native digests,
//! frozen entries and the ledger before and after; restart completes or rolls back.
//!
//! Background rounds (`Caller::background`, the launchd template) never approve anything: a
//! decision or an undo with effects needs `authorize` with a local confirmer.
mod apply;
pub mod cadence;
mod checkout;
mod compute;
pub mod grants;
pub mod launchd;
mod merge;
mod native;
mod noticed;
mod order;
pub mod readers;
mod straight;
mod together;
pub use together::{OneChange, With};

pub(crate) use apply::note_stop;
pub(crate) use checkout::{declined, not_as_approved, Holding};
pub(crate) use compute::{
    between, follow_again, fresh_effects, item_effects, left_as_own, links_into, Back,
};
pub(crate) use native::{graded, joined, standing};
pub(crate) use noticed::noticed;

use crate::{
    v2::{
        adapter::{
            host::{AdapterHost, HostView, Obstacle, Readers, Stopped},
            onlookers::Onlooker,
            planner::{
                retire::{package, Users},
                KnownReader,
            },
            transforms::swap,
        },
        contract::{
            api::KeptPackage, authorize_with, redact::redact, view, Caller, Code, Confirm,
            Confirmation, Effect, Effects, EntryKind, Fragment, Instance, Ownership,
            ResolvedTarget, TxLock,
        },
        effective::{
            exec::MergeDriver, standing::Standing, status::Status, status::Summary,
            status::Unreachable, Held, Landing, Ledger, Pin, RecordIndex, State,
        },
        effects::{AutoApply, Class, EntryKey, Reason, Slot, AUTO_APPLY_DISCLOSURE},
        git::publish::Staging,
        secrets::sealed::Confidential,
        writer::{refused_node, SwitchOutcome, Writer},
    },
    Error, Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Landings a layout has that are not rendered here → their root, when it is known.
pub type Absent = BTreeMap<String, Option<PathBuf>>;

/// Skills and notes whose head cannot be read → why, and the version of the entry that is about.
pub type Unreadable = BTreeMap<EntryKey, (String, String)>;

/// What the integrator supplies.
pub trait Hooks {
    /// Every landing of this machine resolved at `commit`: library at that commit → layout →
    /// composition (D1). Worktree-backed sources point into the active worktree.
    fn landings(&self, commit: &str) -> Result<Vec<(Instance, ResolvedTarget)>>;
    /// Landings left out of `landings(commit)` because an encrypted entry they use cannot be
    /// opened on this machine, or because their skills are behind a link that is not followed,
    /// with why. They keep what this machine approved and stay paused;
    /// they are never taken for a landing the library removed.
    fn unopened(&self, _commit: &str) -> Result<BTreeMap<String, String>> {
        Ok(BTreeMap::new())
    }
    /// Those of [`Self::unopened`] that have a place nobody can read or write now.
    fn unreachable(&self, _commit: &str) -> Result<Vec<Unreachable>> {
        Ok(Vec::new())
    }
    /// Landings the layout of `commit` has that are not rendered on this machine (paused, agent
    /// missing, shadowed, unopened), and those it dropped whose agent cannot be judged now, with
    /// their root when that is known. What they installed is
    /// theirs: leaving them out is never a request to delete.
    fn absent(&self, _commit: &str) -> Result<Absent> {
        Ok(Absent::new())
    }
    /// Landings the layout of `commit` dropped whose agent has no version Continuo writes for
    /// now, with why. Taking them away waits for the version like writing would.
    fn dropped(&self, _commit: &str) -> Result<BTreeMap<String, Stopped>> {
        Ok(BTreeMap::new())
    }
    /// Entries left out of `landings(commit)` one by one because their head cannot be read.
    /// Never taken for removed: the version this machine approved stays, everything else goes on.
    fn unreadable(&self, _commit: &str) -> Result<Unreadable> {
        Ok(Unreadable::new())
    }
    /// Whether what is still recorded for `place`, which its landing left, can be judged on this
    /// machine now. Without an answer nothing there is taken for gone.
    fn judged(&self, _place: &Landing) -> bool {
        false
    }
    /// Why nothing is written for the agent of `instance` now, asked on this machine whatever
    /// version is on record.
    fn stopped(&self, _instance: &Instance) -> Option<Stopped> {
        None
    }
    /// C3 grant status of `secret` for the connection `entry` of `target`
    /// (`secrets::grants::inspect`); `false` = 待配置.
    fn granted(&self, lock: &TxLock, target: &str, entry: &str, secret: &str) -> Result<bool>;
    /// `[merge_drivers]` of `local.toml`.
    fn drivers(&self) -> Result<Vec<MergeDriver>> {
        Ok(Vec::new())
    }
    /// Whether this landing may be written here without the person ([`Standing::of`]). One that
    /// may not is left alone: what is there is theirs.
    fn standing(&self, ledger: &Ledger, target: &str, instance: &Instance) -> Standing;
    /// Held copies somebody besides the ledger still reads.
    fn read_copies(&self) -> BTreeSet<PathBuf> {
        BTreeSet::new()
    }
    /// Agents that read shared paths without being a landing.
    fn known_readers(&self) -> Vec<KnownReader> {
        Vec::new()
    }
    /// Agents of this machine nothing is written for at `commit`, with what they read. Asked
    /// only when something is about to be written.
    fn onlookers(
        &self,
        _commit: Option<&str>,
        _ledger: &Ledger,
        _owned: &Ownership,
    ) -> Result<Vec<Onlooker>> {
        Ok(Vec::new())
    }
    /// Contract-test interruption points: `native`, `checkout`, `receipt`.
    #[doc(hidden)]
    fn fault(&self, _step: &str) -> bool {
        false
    }
}

pub struct Engine<'a> {
    pub lock: &'a TxLock,
    pub staging: &'a Staging,
    pub writer: &'a Writer,
    pub host: &'a AdapterHost,
    /// The active worktree (detached checkout).
    pub worktree: &'a Path,
    pub mode: AutoApply,
    pub hooks: &'a dyn Hooks,
    /// Seconds since the epoch.
    pub now: u64,
}

#[derive(Debug, Clone)]
pub(crate) enum Request {
    Round {
        commit: String,
        fetched_at: Option<u64>,
        /// Entries this round leaves alone, as if they had not changed ([`Engine::list`]).
        later: BTreeSet<EntryKey>,
    },
    Decide {
        keys: BTreeSet<EntryKey>,
    },
    Undo {
        record: String,
        repository: bool,
    },
}

/// A frozen entry as `sync.held` shows it: from the approved version to the latest candidate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeldView {
    pub key: EntryKey,
    pub class: Class,
    pub state: State,
    pub reasons: Vec<Reason>,
    pub base: Option<String>,
    pub candidate: Option<String>,
    pub commits: Vec<String>,
    pub since: u64,
    pub effects: Effects,
    /// Skills this takes away whose folder stays as a whole when it is accepted now.
    pub kept_packages: Vec<KeptPackage>,
    /// See [`Held::unreachable`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<Unreachable>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub method: &'static str,
    pub commit: Option<String>,
    /// Apply record of what moved (automatic, confirmed or undo).
    pub record: Option<String>,
    pub applied: Vec<EntryKey>,
    pub held: Vec<HeldView>,
    /// What this left to the person: something in an agent's file to take out, a secret to
    /// release again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub manual_steps: Vec<String>,
    /// Landings this round left alone because the person gave them back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub given_back: Vec<String>,
    /// This round wrote no landing: the takeover record that says which are the person's is gone.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub takeover_lost: bool,
    /// Landings this round left alone because nobody applied them or took them over here yet.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_started: Vec<String>,
    /// Landings this round left alone because an earlier tool writes there again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub written_back: Vec<String>,
    /// Landings that wait as a whole because one of their places cannot be read or written.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreachable: Vec<Unreachable>,
    /// Active worktree commit after the switch.
    pub checkout: Option<String>,
    pub advanced: bool,
    /// Offline or large-batch summary waiting to be seen.
    pub summary: Option<Summary>,
    /// Shown until acknowledged: what `auto_apply = "text"` does and cannot do.
    pub disclosure: Option<&'static [&'static str]>,
    pub recovered: Option<SwitchOutcome>,
}

/// A decision or an undo computed against the current state, bound for confirmation.
pub struct Prepared {
    pub method: &'static str,
    /// `ConfirmationBinding::digest()`.
    pub binding: String,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub details: Vec<String>,
    confirm: Confirm,
    request: Request,
    planned: compute::Planned,
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("method", &self.method)
            .field("binding", &self.binding)
            .field("effects", &self.effects)
            .finish_non_exhaustive()
    }
}

impl Prepared {
    /// Accepting a frozen entry always asks; an undo asks when it has effects.
    pub fn confirm(&self) -> Confirm {
        self.confirm
    }

    /// What a confirmation binds to (D1: the service confirms through its own pipeline;
    /// `binding` is this binding's digest).
    pub fn confirmation_binding(&self) -> &crate::v2::contract::ConfirmationBinding {
        &self.planned.binding
    }

    /// Native nodes this writes. Holds raw bytes: shown only through `v2::diff`.
    pub(crate) fn native(&self) -> &crate::v2::contract::Changeset {
        &self.planned.native
    }

    /// Skills nothing uses after this that stay as a whole.
    pub(crate) fn kept_packages(&self) -> &[KeptPackage] {
        &self.planned.packages
    }

    /// Left to the person after this: see `Report::manual_steps`.
    pub(crate) fn manual_steps(&self) -> &[String] {
        &self.planned.manual_steps
    }
}

fn redacted(effects: &Effects) -> Effects {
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

impl Engine<'_> {
    fn fault(&self, step: &str) -> Result<()> {
        if self.hooks.fault(step) {
            return Err(Code::Io.err("injected sync interruption"));
        }
        Ok(())
    }

    /// Frozen entries, approved version → latest candidate.
    pub fn held(&self) -> Result<Vec<HeldView>> {
        let l = Ledger::load(self.lock.paths(), self.writer)?.ledger;
        self.views(&l)
    }

    fn views(&self, l: &Ledger) -> Result<Vec<HeldView>> {
        let mut kept = self.kept_packages(l)?;
        // What was an ordinary entry when it was held may be encrypted by now.
        let confidential = Confidential::load(self.staging);
        let said = |effects: &Effects| {
            let mut effects = redacted(effects);
            confidential.screen(&mut effects);
            effects
        };
        let shown = |h: &Held| HeldView {
            key: h.key.clone(),
            class: h.class,
            state: l.state(&h.key),
            reasons: h.reasons.clone(),
            base: h.base.clone(),
            candidate: h.candidate.clone(),
            commits: h.commits.clone(),
            since: h.since,
            effects: said(&h.effects),
            kept_packages: kept.remove(&h.key).unwrap_or_default(),
            unreachable: h.unreachable.clone(),
        };
        Ok(l.held.iter().map(shown).collect())
    }

    /// Per entry that waits, the folders that stay although accepting it takes the skill away:
    /// something in them is not as Continuo wrote it.
    fn kept_packages(&self, l: &Ledger) -> Result<BTreeMap<EntryKey, Vec<KeptPackage>>> {
        let mut out: BTreeMap<EntryKey, Vec<KeptPackage>> = BTreeMap::new();
        let owned = self.writer.ownership()?;
        for h in l.held.iter().filter(|h| h.key.slot == Slot::Skill) {
            let Some(landing) = l.landings.get(&h.key.target) else {
                continue;
            };
            let its = |f: &&Fragment| {
                f.readers.contains(&h.key.target)
                    && f.sources
                        .iter()
                        .any(|s| s.kind == EntryKind::Skill && s.id == h.key.id)
            };
            let scope = self.host.scope(&landing.instance)?;
            let view = HostView::open_each(&scope.write, &scope.fields)?;
            // Nobody looks through a link that took the place of the directory it wrote, or into
            // what is closed.
            let left = self.host.left_skills(&landing.instance)?;
            let (id, instance) = (&h.key.target, &landing.instance);
            let hidden = self.host.obstacles(id, instance, &owned, &[])?;
            let its_place = |p: &&PathBuf| {
                view::allowed(&scope.write, p)
                    && !left.as_ref().is_some_and(|l| p.starts_with(l))
                    && !hidden.iter().any(|o| o.hides(p))
            };
            for path in owned.keys().filter(its_place) {
                let Some(f) = swap::whole(&owned, path).filter(its) else {
                    continue;
                };
                let targets = f.readers.clone();
                // What cannot be looked at, like a place behind a link the person made, says
                // nothing here, and stops nobody else.
                if let Ok(Some(kept)) = package(&view.materializer(), &owned, path, targets) {
                    out.entry(h.key.clone()).or_default().push(kept);
                }
            }
        }
        let Some(commit) = l.applied.as_ref().filter(|_| !out.is_empty()) else {
            return Ok(BTreeMap::new());
        };
        // Only what no landing uses once everything that waits is accepted.
        let mut users = Users::new(&self.writer.receipts()?);
        for (instance, target) in self.hooks.landings(commit)? {
            let rendered = self.host.render(&instance, &target).ok();
            users.add(
                &target.id,
                rendered.as_ref().map(|r| &r.plan),
                &target.skills,
            );
        }
        let stopped = self.hooks.unopened(commit)?;
        for id in self.hooks.absent(commit)?.keys().chain(stopped.keys()) {
            users.add(id, None, &[]);
        }
        for kept in out.values_mut() {
            kept.retain(|p| users.of(&p.path, &None).is_empty());
        }
        Ok(out)
    }

    /// Apply records, oldest first.
    pub fn records(&self) -> Result<Vec<RecordIndex>> {
        let mut ledger = Ledger::load(self.lock.paths(), self.writer)?.ledger;
        // Listing can precede the first cleanup after the deadline.
        if ledger
            .records
            .iter()
            .any(|r| !r.expired && self.now.saturating_sub(r.at) >= crate::v2::effective::KEEP_SECS)
        {
            ledger.expire(self.now, &Confidential::load(self.staging));
        }
        Ok(ledger.records)
    }

    pub fn pins(&self) -> Result<Vec<Pin>> {
        Ok(Ledger::load(self.lock.paths(), self.writer)?.ledger.pins)
    }

    pub fn status(&self) -> Result<Status> {
        Status::load(self.lock.paths())
    }

    /// One round after C1 integrated `commit` into `main`. Safe for background callers: only
    /// plain text moves; everything else is frozen and listed. `fetched_at` is the time of the
    /// successful remote check that preceded it (offline summary).
    pub fn round(&self, commit: &str, fetched_at: Option<u64>) -> Result<Report> {
        self.rounded(commit, fetched_at, false)
    }

    /// The same round for a person who asked for it just now: what failed twice in a row is
    /// tried once more, after what is left of the last time went back.
    pub fn round_asked(&self, commit: &str, fetched_at: Option<u64>) -> Result<Report> {
        self.rounded(commit, fetched_at, true)
    }

    fn rounded(&self, commit: &str, fetched_at: Option<u64>, asked: bool) -> Result<Report> {
        let recovered = self.recover()?;
        Ledger::load(self.lock.paths(), self.writer)?
            .ledger
            .repair(self.lock, self.staging, self.hooks)?;
        let request = Request::Round {
            commit: commit.to_owned(),
            fetched_at,
            later: BTreeSet::new(),
        };
        let mut stuck = compute::Stuck::new();
        loop {
            let planned = self.compute(&request, true, stuck.clone())?;
            let readers = planned.readers.clone();
            match self.execute(planned, asked) {
                Ok(mut report) => {
                    report.recovered = recovered;
                    return Ok(report);
                }
                // What was written goes back, then everything is written again without the
                // landings that have this place.
                Err(e) => {
                    let (o, ids) = self.put_back(e, &readers)?;
                    let mut again = false;
                    for id in &ids {
                        let known = stuck.entry(id.clone()).or_default();
                        if known.iter().all(|k| k.at != o.at) {
                            known.push(o.clone());
                            again = true;
                        }
                    }
                    // Something that goes there without any of them, like a secret to take out.
                    if !again {
                        let target = ids.first().map_or("", String::as_str);
                        return Err(self.host.barred(target, "", &o));
                    }
                }
            }
        }
    }

    /// Give back at once what a failed switch had written, when it failed at a node of some
    /// landings alone: that node and those landings. Any other failure is returned.
    fn put_back(&self, e: crate::Error, readers: &Readers) -> Result<(Obstacle, BTreeSet<String>)> {
        let at = refused_node(&e).and_then(|at| readers.get_key_value(&at));
        let Some((path, ids)) = at.filter(|(_, ids)| !ids.is_empty()) else {
            return Err(self.host.placed(e, readers));
        };
        self.recover()?;
        Ok((Obstacle::failed(path, &e), ids.clone()))
    }

    /// What a round to `commit` fails on now, without writing anything.
    pub fn stopped_by(&self, commit: &str) -> Option<Error> {
        let request = Request::Round {
            commit: commit.to_owned(),
            fetched_at: None,
            later: BTreeSet::new(),
        };
        self.compute(&request, false, compute::Stuck::new()).err()
    }

    /// A round that leaves the agents' files alone: it records what waits for a decision. What
    /// a round applies by itself is left for the next one.
    pub fn list(&self, commit: &str) -> Result<Report> {
        let recovered = self.recover()?;
        let mut later = BTreeSet::new();
        loop {
            let request = Request::Round {
                commit: commit.to_owned(),
                fetched_at: None,
                later: later.clone(),
            };
            let planned = self.compute(&request, true, compute::Stuck::new())?;
            if planned.moved.is_empty() {
                let mut report = self.execute(planned, false)?;
                report.recovered = recovered;
                return Ok(report);
            }
            later.extend(planned.moved.into_iter().map(|c| c.key));
        }
    }

    /// Accept frozen entries (`sync.decide` accept). Nothing moves until `commit`.
    pub fn prepare_decide(&self, keys: &[EntryKey]) -> Result<Prepared> {
        self.recover()?;
        let request = Request::Decide {
            keys: keys.iter().cloned().collect(),
        };
        self.prepare(request, Confirm::Always)
            .map_err(|e| self.way_out(keys, e))
    }

    /// Undo one apply on this machine only (`sync.undo_apply`). The entries are pinned.
    pub fn prepare_undo(&self, record: &str) -> Result<Prepared> {
        self.recover()?;
        self.prepare(
            Request::Undo {
                record: record.to_owned(),
                repository: false,
            },
            Confirm::IfHighRisk,
        )
    }

    /// [`Self::prepare_undo`] for a read: the same plan and binding, but an unfinished
    /// transaction is refused instead of recovered, and a held copy the undo still needs is
    /// read from its approved commit instead of being created.
    pub fn preview_undo(&self, record: &str) -> Result<Prepared> {
        self.writer.settled()?;
        let request = Request::Undo {
            record: record.to_owned(),
            repository: false,
        };
        let planned = self.compute(&request, false, compute::Stuck::new())?;
        self.prepared(request, Confirm::IfHighRisk, planned)
    }

    /// Explicit repository undo, always confirmed, with the inverse bound to staging main.
    pub fn prepare_revert(&self, record: &str) -> Result<Prepared> {
        self.recover()?;
        self.prepare(
            Request::Undo {
                record: record.to_owned(),
                repository: true,
            },
            Confirm::Always,
        )
    }

    fn prepare(&self, request: Request, confirm: Confirm) -> Result<Prepared> {
        let planned = self.compute(&request, true, compute::Stuck::new())?;
        self.prepared(request, confirm, planned)
    }

    fn prepared(
        &self,
        request: Request,
        confirm: Confirm,
        planned: compute::Planned,
    ) -> Result<Prepared> {
        // One that cannot be written is not offered.
        let confidential = Confidential::load(self.staging);
        (planned.ledger).stage(self.lock.paths(), &planned.loaded, &confidential)?;
        Ok(Prepared {
            method: planned.method,
            binding: planned.binding.digest()?,
            effects: redacted(&planned.effects),
            summary: planned.summary.iter().map(|s| redact(s)).collect(),
            details: planned.details.iter().map(|s| redact(s)).collect(),
            confirm,
            request,
            planned,
        })
    }

    /// Ask the caller's local confirmer about exactly this plan. Callers without one (MCP,
    /// background, batch CLI) get `needs_local_confirmation`.
    pub fn authorize(&self, caller: &Caller, prepared: &Prepared) -> Result<Option<Confirmation>> {
        authorize_with(
            prepared.confirm,
            caller,
            &prepared.planned.binding,
            &prepared.planned.effects,
            &prepared.summary,
            &prepared.details,
        )
    }

    /// Execute a prepared decision or undo. The plan is computed again under the same lock;
    /// any change since the preview makes the confirmation stale.
    pub fn commit(&self, prepared: Prepared, proof: Option<&Confirmation>) -> Result<Report> {
        self.recover()?;
        let again = self.compute(&prepared.request, true, compute::Stuck::new())?;
        if again.binding.digest()? != prepared.binding {
            return Err(Code::ConfirmationStale
                .err("确认以后情况又变了，请重新看一遍再确认")
                .details(serde_json::json!({ "binding": prepared.binding })));
        }
        let needs = prepared.confirm == Confirm::Always || !again.effects.is_empty();
        if needs && proof.map(Confirmation::binding) != Some(prepared.binding.as_str()) {
            return Err(Code::NeedsLocalConfirmation
                .err("这个改动要在 Continuo App 或者命令行里当面确认")
                .details(serde_json::json!({
                    "method": prepared.method,
                    "binding": prepared.binding,
                    "summary": prepared.summary,
                })));
        }
        // Only what was confirmed is written: all of it, or nothing. Asked for this one time, and
        // never repeated by itself.
        let readers = again.readers.clone();
        let placed = |e| self.host.placed(e, &readers);
        self.execute(again, true).map_err(placed)
    }

    /// Keep the approved versions and do not offer these candidates again (`sync.decide`
    /// revoke). A later, different candidate asks first.
    pub fn revoke(&self, keys: &BTreeSet<EntryKey>) -> Result<()> {
        let loaded = Ledger::load(self.lock.paths(), self.writer)?;
        let mut l = loaded.ledger.clone();
        let codes = self.codes(&l)?;
        for key in keys {
            let held = l
                .held(key)
                .cloned()
                .ok_or_else(|| Code::NotFound.err("这一条没有在等决定"))?;
            // Refusing what else a connection waits for leaves its code as it was refused.
            let before = l.pin(key).and_then(|p| p.code.clone());
            l.held.retain(|h| &h.key != key);
            l.pins.retain(|p| &p.key != key);
            l.pins.push(Pin {
                key: key.clone(),
                undone: held.candidate,
                record: String::new(),
                at: self.now,
                code: codes.get(key).cloned().or(before),
            });
        }
        self.write_ledger(&l, &loaded.node)
    }

    /// Release pins; the next round classifies the entries again.
    pub fn unpin(&self, keys: &BTreeSet<EntryKey>) -> Result<()> {
        let loaded = Ledger::load(self.lock.paths(), self.writer)?;
        let mut l = loaded.ledger.clone();
        if keys.iter().any(|key| l.pin(key).is_none()) {
            return Err(Code::NotFound.err("这一条没有停在旧版本"));
        }
        l.pins.retain(|p| !keys.contains(&p.key));
        self.write_ledger(&l, &loaded.node)
    }

    fn write_ledger(
        &self,
        l: &Ledger,
        before: &Option<crate::v2::contract::NodeState>,
    ) -> Result<()> {
        let confidential = Confidential::load(self.staging);
        let change = l.change_with(self.lock, before, &confidential)?;
        self.writer.apply(
            self.lock,
            &crate::v2::contract::Changeset {
                changes: vec![change],
                reverts: None,
                links: Vec::new(),
            },
        )?;
        Ok(())
    }

    /// The offline summary was seen; the next round applies the final result in one go.
    pub fn acknowledge_summary(&self) -> Result<()> {
        let mut status = Status::load(self.lock.paths())?;
        status.acknowledged = status.summary.take();
        status.save(self.lock)
    }

    pub fn acknowledge_disclosure(&self) -> Result<()> {
        let mut status = Status::load(self.lock.paths())?;
        status.disclosed = true;
        status.save(self.lock)
    }

    /// Notices of automatic applies were seen.
    pub fn clear_notices(&self) -> Result<()> {
        let mut status = Status::load(self.lock.paths())?;
        status.notices.clear();
        status.save(self.lock)
    }

    fn disclosure(&self, status: &Status) -> Option<&'static [&'static str]> {
        disclosure(self.mode, status)
    }
}

/// What `auto_apply = "text"` means, until the person has acknowledged it.
pub(crate) fn disclosure(mode: AutoApply, status: &Status) -> Option<&'static [&'static str]> {
    (mode == AutoApply::Text && !status.disclosed).then_some(&AUTO_APPLY_DISCLOSURE[..])
}
