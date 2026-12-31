//! Whether Continuo may write a landing of this machine now: the one answer every operation
//! that writes agents' files asks for, and the one the writer asks for itself.
//!
//! A landing is written once the person applied it or took it over here, and until they give it
//! back; and not while a tool it was taken over from writes there again. `Ledger::started` keeps
//! the first and is set by nothing but an apply or a takeover that succeeded; the takeover state
//! keeps the second, and `Ledger::resumed` its end. `Writer::apply` holds every change set
//! written under the service's lock against both, so an operation that forgot to ask is refused
//! as well. What only goes on record (the effective ledger, who a place belongs to) is asked for
//! like a file: a later round writes from it. Only a write the person confirmed for the landing itself is let through
//! ([`TxLock::by_hand`]): `local.apply`, a takeover, and giving one back.
use super::{held, items, ledger_path, Item, Landing, Ledger};
use crate::{
    v2::{
        contract::{
            plan::Fragment, Changeset, Code, FileChange, Instance, LocalPaths, NodeState, TxLock,
        },
        takeover::store::{load_state, GivenBack, TakeoverState},
        writer::Writer,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The person had it written here: later changes follow by the apply rules.
    Open,
    /// The person gave it back with a takeover and did not apply it since.
    GivenBack,
    /// The person abandoned a damaged record. The old files were left in place.
    Abandoned,
    /// Nobody applied it or took it over here yet.
    NotStarted,
    /// A tool it was taken over from wrote there again, and what it wrote is still there
    /// ([`TakeoverState::paused_targets`]). It is open again once that is gone.
    WrittenBack,
    /// The takeover record is gone ([`TakeoverState::lost`]), and with it which landings were
    /// given back: it may be any of them.
    Lost,
}

/// The give-back of the landing `target` at `at`, unless it was written again since.
fn given_back<'a>(
    ledger: &Ledger,
    takeover: &'a TakeoverState,
    target: &str,
    at: &Instance,
) -> Option<&'a GivenBack> {
    let found = takeover.given_back(target, at)?;
    ledger.gave_back(found).then_some(found)
}

/// How a landing changes its standing. Every one of them is part of the ledger write that goes
/// with the files, so it holds exactly when that succeeded and goes back with it. The one step
/// that is not here is giving back ([`TakeoverState::give_back`]): it is on record before the
/// first file goes back.
impl Ledger {
    /// The person applied or took over the landing: whatever it was, it is open from now on, and
    /// what it waited for was confirmed with it. An entry nobody can read was not: it still waits.
    pub fn open(&mut self, target: &str, at: &Instance, takeover: &TakeoverState) {
        self.held
            .retain(|h| h.key.target != target || h.unreadable());
        self.pins.retain(|p| p.key.target != target);
        let starts = self.started.get_or_insert_default();
        starts.insert(target.to_owned(), at.clone());
        if let Some(ended) = takeover.given_back(target, at) {
            let batch = ended.batch_id.clone();
            self.resumed.insert(ended.target.clone(), batch);
        }
    }

    /// Whether the landing is [`Standing::Open`], for whoever knows only its name.
    pub fn open_by_name(&self, target: &str, takeover: &TakeoverState) -> bool {
        let mut starts = self.started.iter().flatten();
        let mut back = takeover.given_back.iter();
        !self.abandoned.contains(target)
            && starts.any(|(id, _)| id == target)
            && !back.any(|g| g.target == target && self.gave_back(g))
    }

    /// Whether what `record` says was given back was not written again since.
    pub fn gave_back(&self, record: &GivenBack) -> bool {
        self.resumed.get(&record.target) != Some(&record.batch_id)
    }

    /// Nobody applied the landing any more: nothing of it waits for a decision or is kept.
    pub fn close(&mut self, target: &str) {
        if let Some(started) = &mut self.started {
            started.remove(target);
        }
        self.held.retain(|h| h.key.target != target);
        self.pins.retain(|p| p.key.target != target);
    }

    /// Take back what the write that led from `before` to `after` made of the standings, where
    /// nothing changed them again since.
    pub fn close_again(&mut self, before: &Ledger, after: &Ledger) {
        for (target, at) in after.started.iter().flatten() {
            let same = |l: &Ledger| {
                l.started
                    .iter()
                    .flatten()
                    .any(|(t, i)| (t, i) == (target, at))
            };
            if !before.started(target, at) && same(self) {
                self.close(target);
            }
        }
        for (target, batch) in &after.resumed {
            let was = before.resumed.get(target);
            if was != Some(batch) && self.resumed.get(target) == Some(batch) {
                match was {
                    Some(was) => self.resumed.insert(target.clone(), was.clone()),
                    None => self.resumed.remove(target),
                };
            }
        }
    }
}

impl Standing {
    pub(crate) const ABANDONED: &str = "你已放弃这份配置的记录，重新交给 Continuo 后才会继续写。";

    pub fn of(ledger: &Ledger, takeover: &TakeoverState, target: &str, at: &Instance) -> Self {
        if takeover.lost {
            Self::Lost
        } else if ledger.abandoned.contains(target) {
            Self::Abandoned
        } else if given_back(ledger, takeover, target, at).is_some() {
            Self::GivenBack
        } else if !ledger.started(target, at) {
            Self::NotStarted
        } else if takeover.is_target_paused(target) {
            Self::WrittenBack
        } else {
            Self::Open
        }
    }

    /// Refuses to write `target` unless it is open.
    pub fn check(self, target: &str) -> Result<()> {
        let why = match self {
            Self::Open => return Ok(()),
            Self::Abandoned => Self::ABANDONED,
            Self::GivenBack => {
                "这份配置已经还原到交接前，先不自动写入。要恢复自动更新，请再写入一次，或重新交给 Continuo"
            }
            Self::NotStarted => {
                "这个 agent 还没写入过。先写入这份配置，或把它交给 Continuo，以后才会自动更新"
            }
            Self::WrittenBack => {
                "旧工具又写了这份配置的文件，这里先不写，免得和它来回覆盖；停掉旧工具，删掉它写的内容，就会自己恢复"
            }
            Self::Lost => {
                "这台电脑交接过，但交接记录不见了，分不清哪些配置已还原，所有配置都先不写。请从备份放回这个文件，或重新交给 Continuo"
            }
        };
        let reason = match self {
            Self::Open => return Ok(()),
            Self::GivenBack => "given_back",
            Self::Abandoned => "abandoned",
            Self::NotStarted => "not_started",
            Self::WrittenBack => "written_back",
            Self::Lost => "takeover_lost",
        };
        let next = match self {
            Self::Abandoned => "local.takeover_preview, then local.takeover",
            Self::Lost => "put state/takeover/state.json back from a backup, or local.takeover",
            Self::WrittenBack => {
                "stop the earlier tool and take out what it wrote (takeover.alerts in local.status names both), then sync.run; or local.apply for this target"
            }
            _ => "local.apply for this target, or local.takeover",
        };
        Err(Code::Blocked.err(why).details(serde_json::json!({
            "target": target,
            "reason": reason,
            "next": next,
        })))
    }
}

/// The regions of `change` that are not as they are recorded, each as the landings that read it
/// and whether nothing of it stays on record.
fn moved<'a>(
    change: &'a FileChange,
    before: &'a [Fragment],
    copies: &Path,
) -> Vec<(BTreeSet<&'a str>, bool)> {
    let all = || change.fragments.iter().chain(before);
    let readers = |at: &Option<String>| {
        let there = all().filter(|f| &f.locator == at);
        there
            .flat_map(|f| f.readers.iter().map(String::as_str))
            .collect::<BTreeSet<_>>()
    };
    let gone = |at: &Option<String>| {
        let mut live = change.fragments.iter().filter(|f| f.sha256.is_some());
        !live.any(|f| &f.locator == at)
    };
    let copied = mentions(change.after.as_ref(), copies);
    let same = |at: &Option<String>| {
        let find = |of: &'a [Fragment]| of.iter().find(|f| &f.locator == at);
        match (find(&change.fragments), find(before)) {
            (Some(a), Some(b)) => {
                // The same entries, now read from their approved copies: see `kept_as_it_is`.
                a.sha256 == b.sha256 || copied && a.sha256.is_some() && a.sources == b.sources
            }
            _ => false,
        }
    };
    let regions: BTreeSet<&Option<String>> = all().map(|f| &f.locator).collect();
    let moved: Vec<_> = (regions.iter().filter(|at| !same(at)))
        .map(|at| (readers(at), gone(at)))
        .collect();
    // Other bytes with the same content on record (permissions, a link that leads elsewhere).
    if moved.is_empty() && !copied {
        return (regions.iter().map(|at| (readers(at), gone(at)))).collect();
    }
    moved
}

/// The regions of a file that stays as it is which someone else is on record to read with
/// `change`, each as its landings. Letting go of one writes nothing, now or later.
fn claimed<'a>(change: &'a FileChange, before: &[Fragment]) -> Vec<(BTreeSet<&'a str>, bool)> {
    let live = change.fragments.iter().filter(|f| f.sha256.is_some());
    live.filter_map(|f| {
        let was = before.iter().find(|b| b.locator == f.locator);
        let was = was.filter(|b| b.sha256.is_some());
        let new = |r: &String| was.is_none_or(|b| !b.readers.contains(r));
        let readers = f.readers.iter().map(String::as_str).collect();
        f.readers.iter().any(new).then_some((readers, false))
    })
    .collect()
}

fn mentions(node: Option<&NodeState>, copies: &Path) -> bool {
    let copies = copies.to_str().unwrap_or_default();
    let text = match node {
        Some(NodeState::File { content, .. }) => std::str::from_utf8(content).unwrap_or_default(),
        _ => return false,
    };
    !copies.is_empty() && text.contains(copies)
}

/// A link that led into the active worktree and leads to the approved copy of the same content
/// from now on: what the agent reads stays, which is the point for a landing that is not open.
fn kept_as_it_is(change: &FileChange, copies: &Path) -> bool {
    let leads = |node: &Option<NodeState>, held: bool| matches!(node, Some(NodeState::Symlink { target }) if target.starts_with(copies) == held);
    leads(&change.before, false) && leads(&change.after, true)
}

/// The entries `landing` has approved, by version.
fn versions(landing: &Landing) -> Result<BTreeSet<(String, String)>> {
    let all = items(&landing.target).into_iter();
    all.map(|((slot, id), item): (_, Item)| Ok((super::slot_key(slot, &id), item.version()?)))
        .collect()
}

/// The landings that are not on record in `next` as in `now`: other entries, or another standing.
fn recorded(now: &Ledger, next: &Ledger) -> Result<BTreeSet<String>> {
    let starts = |l: &Ledger, id: &String| {
        let at = l.started.iter().flatten().find(|(t, _)| *t == id);
        (
            at.map(|(_, i)| i.clone()),
            l.resumed.get(id).cloned(),
            l.abandoned.contains(id),
        )
    };
    let all = [now, next].into_iter().flat_map(|l| {
        let started = l.started.iter().flatten().map(|(id, _)| id);
        l.landings
            .keys()
            .chain(started)
            .chain(l.resumed.keys())
            .chain(l.abandoned.iter())
    });
    let mut out = BTreeSet::new();
    for id in all.collect::<BTreeSet<_>>() {
        let has = |l: &Ledger| l.landings.get(id).map(versions).transpose();
        if starts(now, id) != starts(next, id) || has(now)? != has(next)? {
            out.insert(id.clone());
        }
    }
    Ok(out)
}

/// The landings something else is on record of in `next`: also the same content from another
/// commit, as when an apply finds that a round wrote it already.
pub fn touched(now: &Ledger, next: &Ledger) -> Result<BTreeSet<String>> {
    let mut out = recorded(now, next)?;
    let all = now.landings.keys().chain(next.landings.keys());
    let other = all.filter(|id| now.landings.get(*id) != next.landings.get(*id));
    out.extend(other.cloned());
    Ok(out)
}

/// Refuses a ledger that has a landing which is not open start by itself, or approves something
/// of it that was not approved: the next round would write it. An import's record of a place,
/// which approves nothing, and one that goes are neither.
fn keeps_closed(now: &Ledger, next: &Ledger, takeover: &TakeoverState) -> Result<()> {
    for target in recorded(now, next)? {
        let place = next.landings.get(&target).map(|l| &l.instance);
        let start = next.started.iter().flatten().find(|(t, _)| **t == target);
        let Some(at) = place.or(start.map(|(_, at)| at)) else {
            continue;
        };
        let was = Standing::of(now, takeover, &target, at);
        if was == Standing::Open {
            continue;
        }
        let has = |l: &Ledger| l.landings.get(&target).map(versions).transpose();
        let (had, has) = (
            has(now)?.unwrap_or_default(),
            has(next)?.unwrap_or_default(),
        );
        if Standing::of(next, takeover, &target, at) == Standing::Open || !has.is_subset(&had) {
            was.check(&target)?;
        }
    }
    Ok(())
}

/// The writer's own question, except under a lock taken outside the service and for a write the
/// person confirmed for the landing itself.
pub(in crate::v2) fn guard(lock: &TxLock, writer: &Writer, changes: &Changeset) -> Result<()> {
    match lock.asks_standing() {
        true => check(lock.paths(), writer, changes),
        false => Ok(()),
    }
}

/// Refuses `changes` when they write a landing that is not open on this machine. A region an
/// open landing reads too is that one's to write: they share the file. What a landing left
/// behind when it went (`Ledger::left`) may still be taken away, and a rollback may put it back
/// as such; the person confirms both. So are changes that only go on record: who a place belongs
/// to, and what the ledger says of a landing.
pub fn check(paths: &LocalPaths, writer: &Writer, changes: &Changeset) -> Result<()> {
    check_with(paths, writer, changes, None)
}

/// [`check`] with the planned next ledger already in memory, so a preview checks it without
/// writing new landing texts to disk first.
pub(crate) fn check_with(
    paths: &LocalPaths,
    writer: &Writer,
    changes: &Changeset,
    planned: Option<&Ledger>,
) -> Result<()> {
    let config = paths.config_dir();
    let copies = held::root(paths);
    let native: Vec<&FileChange> = (changes.changes.iter())
        .filter(|c| !c.path.starts_with(config) && !kept_as_it_is(c, &copies))
        .collect();
    let record = (changes.changes.iter()).find(|c| c.path == ledger_path(paths));
    if native.is_empty() && record.is_none_or(FileChange::is_noop) {
        return Ok(());
    }
    let receipts = writer.receipts()?;
    let owned = Writer::owned(receipts.iter().cloned());
    let regions: BTreeSet<(BTreeSet<&str>, bool)> = native
        .iter()
        .flat_map(|c| {
            let recorded = owned.get(&c.path).map_or(&[][..], Vec::as_slice);
            match c.is_noop() {
                true => claimed(c, recorded),
                false => moved(c, recorded, &copies),
            }
        })
        .collect();
    if regions.is_empty() && record.is_none_or(FileChange::is_noop) {
        return Ok(());
    }
    let ledger = Ledger::load_among(paths, writer, &receipts)?.ledger;
    let takeover = load_state(paths)?;
    // Where a landing is that this write brings along under a new name.
    let (next, stays) = match record {
        Some(change) => {
            let parsed;
            let next = match planned {
                Some(next) => next,
                None => {
                    parsed = Ledger::current(paths, &change.after)?;
                    if parsed.kept.unavailable != ledger.kept.unavailable {
                        return Err(Code::Blocked.err("配置需要的记录或正文丢失、损坏，什么都没写"));
                    }
                    &parsed
                }
            };
            keeps_closed(&ledger, next, &takeover)?;
            (next.landings.clone(), next.left.clone())
        }
        None => (BTreeMap::new(), ledger.left.clone()),
    };
    let standing = |target: &str| {
        let place = next.get(target).or_else(|| ledger.landings.get(target));
        place.map_or(Standing::NotStarted, |landing| {
            Standing::of(&ledger, &takeover, target, &landing.instance)
        })
    };
    let left = |target: &str, gone: bool| {
        let has = |places: &[Landing]| places.iter().any(|p| p.target.id == target);
        let known = next.contains_key(target) || ledger.landings.contains_key(target);
        !takeover.lost && (gone && has(&ledger.left) || !known && has(&stays))
    };
    for (readers, gone) in regions {
        for id in &readers {
            ledger.available(id)?;
        }
        if readers.iter().any(|t| standing(t) == Standing::Open) {
            continue;
        }
        for target in readers.into_iter().filter(|t| !left(t, gone)) {
            standing(target).check(target)?;
        }
    }
    Ok(())
}
