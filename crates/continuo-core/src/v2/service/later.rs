//! What has to be taken back before an earlier write can be: which of the later writes, when they
//! were and which entries they are about (docs/m1-interfaces.md §12.16). This only words a
//! refusal. Whether something can be taken back is decided before, and nothing here changes it.
use super::{
    effective_ops::{self, SwitchOwner},
    native_ops::{candidates, ledger_after, records, undoable},
    round_ops::with,
    state::active,
    Ctx,
};
use crate::{
    v2::{
        contract::{
            receipt::{tightened, ReceiptEntry},
            Code, NodeState, Receipt,
        },
        effective::{self, items, Item, Ledger, RecordKind},
        effects::{EntryKey, Slot},
        takeover::store::{load_state, BatchRecord},
        writer::{SwitchReceipt, Writer},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const NEXT: &str = "take back what `first` names, in that order, then try again: a round with \
                    sync.undo_apply (record), an apply with local.rollback (receipt), a takeover \
                    with local.takeover_revert (batch)";

/// What was to be taken back.
pub(super) enum Back<'a> {
    Receipt(&'a str),
    /// An apply record.
    Record(&'a str),
}

/// `e` refuses to take `back` back. Where later writes are the reason and each of them can be
/// taken back, `details.first` names them, the newest first; otherwise `e` stays as it is.
pub(super) fn named(ctx: &Ctx, back: Back, e: Error) -> Error {
    if !Code::Blocked.is(&e) && !Code::ExternalChange.is(&e) {
        return e;
    }
    let rows = Writes::read(ctx).and_then(|all| all.before(&back, &e));
    match rows {
        Ok(Some(rows)) if !rows.is_empty() => with(e, &json!({ "first": rows, "next": NEXT })),
        _ => e,
    }
}

type Keys = BTreeSet<EntryKey>;
/// What a write made of something: its version or digest before and after, `None` = absent.
type Step = (Option<String>, Option<String>);

/// Everything written on this machine that is still on record.
struct Writes<'a> {
    ctx: &'a Ctx<'a>,
    writer: Writer,
    receipts: Vec<Receipt>,
    switches: Vec<SwitchReceipt>,
    batches: Vec<BatchRecord>,
    node: Option<NodeState>,
    now: Ledger,
}

impl<'a> Writes<'a> {
    fn read(ctx: &'a Ctx<'a>) -> Result<Self> {
        let writer = Writer::new(ctx.env.paths());
        let loaded = Ledger::load(ctx.env.paths(), &writer)?;
        Ok(Self {
            ctx,
            receipts: writer.receipts()?,
            switches: writer.switch_receipts()?,
            batches: load_state(ctx.env.paths())?.batches,
            node: loaded.node,
            now: loaded.ledger,
            writer,
        })
    }

    fn owner(&self, r: &Receipt) -> Option<SwitchOwner> {
        effective_ops::switch_owner(&self.switches, &r.changeset)
    }

    /// What to take back before `back`, newest first. `None` when that does not help or cannot
    /// be told.
    fn before(&self, back: &Back, e: &Error) -> Result<Option<Vec<Value>>> {
        let at = self.receipts.iter().position(|r| match back {
            Back::Receipt(id) => r.id == *id,
            Back::Record(id) => {
                matches!(self.owner(r), Some(SwitchOwner::Round(record)) if record == *id)
            }
        });
        let Some(at) = at else {
            return Ok(None);
        };
        if Code::ExternalChange.is(e) {
            // A changed file is refused with its name and no more.
            let more = |d: &Value| d.as_object().is_none_or(|d| d.keys().any(|k| k != "path"));
            return match back {
                Back::Receipt(_) if !e.details.as_ref().is_some_and(more) => self.over(at),
                _ => Ok(None),
            };
        }
        let Some(details) = &e.details else {
            return Ok(None);
        };
        let Some(mut left) = self.blocking(at, details)? else {
            return Ok(None);
        };
        let its = self.landings(at)?;
        // What each of them is once the writes named so far are back.
        let mut then = BTreeMap::new();
        for key in &left {
            then.insert(key.clone(), version(&self.now, key)?);
        }
        let mut out = Vec::new();
        for i in (at + 1..self.receipts.len()).rev() {
            let mut hit = self.changed(i)?;
            hit.retain(|k, _| then.contains_key(k));
            if hit.is_empty() {
                continue;
            }
            match self.way(i, &its)? {
                Way::Done => continue,
                Way::None => return Ok(None),
                Way::Back(row) => out.push(with_items(row, hit.keys())),
            }
            if !back_from(&mut then, &hit) {
                return Ok(None);
            }
            left.retain(|k| !hit.contains_key(k));
        }
        let own = self.changed(at)?;
        let there = own.iter().all(|(k, (_, after))| match then.get(k) {
            Some(now) => now == after,
            None => true,
        });
        Ok((there && left.is_empty()).then_some(out))
    }

    /// The entries that are in the way, as the refusal names them. `None` when something is that
    /// is no entry.
    fn blocking(&self, at: usize, details: &Value) -> Result<Option<Keys>> {
        let mut out = Keys::new();
        let holding = list(&details["holding"]).map(|h| &h["item"]);
        for item in holding.chain(list(&details["items"])) {
            match item.as_str().map(effective_ops::entry_key) {
                Some(Ok(key)) => out.insert(key),
                _ => return Ok(None),
            };
        }
        let conflicts: Vec<_> = list(&details["conflicts"]).collect();
        if out.is_empty() && !conflicts.is_empty() {
            let own = self.changed(at)?;
            let owned = self.writer.ownership()?;
            for c in conflicts {
                let path = Path::new(c["path"].as_str().unwrap_or_default());
                let there = owned.get(path).into_iter().flatten();
                let there: Vec<_> = there.flat_map(|f| &f.sources).collect();
                let moved = own.keys().filter(|k| {
                    there
                        .iter()
                        .any(|s| s.kind == k.slot.kind() && s.id == k.id)
                });
                let moved: Vec<_> = moved.collect();
                for target in list(&c["targets"]).filter_map(Value::as_str) {
                    let theirs = moved.iter().map(|k| EntryKey::new(target, k.slot, &k.id));
                    out.extend(
                        theirs.filter(|k| !own.contains_key(k) && self.now.item(k).is_some()),
                    );
                }
            }
        }
        Ok((!out.is_empty()).then_some(out))
    }

    /// The entries write `i` changed for a landing: what its record says, or how the approved
    /// state differs before and after it.
    fn changed(&self, i: usize) -> Result<BTreeMap<EntryKey, Step>> {
        let r = &self.receipts[i];
        if let Some(SwitchOwner::Round(record)) = self.owner(r) {
            if let Some(record) = self.now.record(&record) {
                let of = |item: &Option<Item>| item.as_ref().map(Item::version).transpose();
                let changes = record
                    .changes
                    .iter()
                    .map(|c| c.resolve(self.ctx.env.paths()))
                    .collect::<Result<Vec<_>>>()?;
                let changes = changes.iter();
                return changes
                    .map(|c| Ok((c.key.clone(), (of(&c.from)?, of(&c.to)?))))
                    .collect();
            }
        }
        let path = effective::ledger_path(self.ctx.env.paths());
        if !r.entries.iter().any(|e| e.written && e.path == path) {
            return Ok(BTreeMap::new());
        }
        let before = Ledger::current(self.ctx.env.paths(), &self.writer.backed_up(&r.id, &path)?)?;
        let after = ledger_after(&self.writer, &self.receipts, i, &path, &self.node)?;
        let after = Ledger::current(self.ctx.env.paths(), &after)?;
        before.check_unavailable(&after)?;
        let has = |l: &Ledger, key: &EntryKey| {
            let landing = l.landings.get(&key.target)?;
            // The library code a connection runs is approved with it.
            let code = landing.commit_of(key.slot, &key.id);
            let code = code.filter(|_| key.slot == Slot::Mcp).map(str::to_owned);
            Some((l.item(key)?, code))
        };
        let all = |l: &Ledger| -> Keys {
            let of = |(id, landing): (&String, &effective::Landing)| {
                let keys = items(&landing.target).into_keys();
                let keys = keys.map(|(slot, entry)| EntryKey::new(id, slot, &entry));
                keys.collect::<Vec<_>>()
            };
            l.landings.iter().flat_map(of).collect()
        };
        let mut moved = &all(&before) | &all(&after);
        moved.retain(|key| has(&before, key) != has(&after, key));
        let step = |key: EntryKey| {
            let step = (version(&before, &key)?, version(&after, &key)?);
            Ok((key, step))
        };
        moved.into_iter().map(step).collect()
    }

    /// Later writes of the files write `at` left, when nobody else changed those since.
    fn over(&self, at: usize) -> Result<Option<Vec<Value>>> {
        let config = self.ctx.env.paths().config_dir();
        let entries = &self.receipts[at].entries;
        let its = self.landings(at)?;
        let managed = entries.iter().map(|e| e.path.as_path()).collect();
        let left = |i: usize, e: &ReceiptEntry| {
            let after = tightened(&self.receipts[i + 1..], &e.path, &e.after);
            (e.path.clone(), after)
        };
        let mut own = BTreeMap::new();
        // What each of them is once the writes named so far are back.
        let mut then = BTreeMap::new();
        for e in entries
            .iter()
            .filter(|e| e.written && !e.path.starts_with(config))
        {
            let now = self.writer.digest_among(&managed, &e.path)?;
            let (path, after) = left(at, e);
            if now != e.after && now != after {
                then.insert(path.clone(), now);
                own.insert(path, after);
            }
        }
        let mut out = Vec::new();
        for i in (at + 1..self.receipts.len()).rev() {
            let entries = self.receipts[i].entries.iter();
            let here = entries.filter(|e| e.written && then.contains_key(&e.path));
            let here: Vec<_> = here.collect();
            if here.is_empty() {
                continue;
            }
            let row = match self.way(i, &its)? {
                Way::Done => continue,
                Way::None => return Ok(None),
                Way::Back(row) => row,
            };
            let steps = here.iter().map(|e| {
                let (path, after) = left(i, e);
                (path, (e.before.clone(), after))
            });
            if !back_from(&mut then, &steps.collect()) {
                return Ok(None);
            }
            let changed = self.changed(i)?;
            let mut keys = Keys::new();
            for f in here.iter().flat_map(|e| &e.fragments) {
                for reader in &f.readers {
                    let slots = |kind| Slot::of(kind).iter();
                    let sources = f.sources.iter();
                    keys.extend(sources.flat_map(|s| {
                        slots(s.kind).map(|slot| EntryKey::new(reader, *slot, &s.id))
                    }));
                }
            }
            // Where it left nothing of its own, that is what went.
            let bare = |e: &&ReceiptEntry| e.fragments.iter().all(|f| f.sources.is_empty());
            if here.iter().any(bare) {
                let gone = changed.iter().filter(|(_, (_, after))| after.is_none());
                keys.extend(gone.map(|(k, _)| k.clone()));
            }
            // A file that was put back has the entries it had.
            keys.retain(|k| self.now.item(k).is_some() || changed.contains_key(k));
            if keys.iter().any(|k| changed.contains_key(k)) {
                keys.retain(|k| changed.contains_key(k));
            }
            if keys.is_empty() {
                return Ok(None);
            }
            out.push(with_items(row, &keys));
        }
        Ok((then == own).then_some(out))
    }

    /// The landings write `i` was for, or that read what it wrote.
    fn landings(&self, i: usize) -> Result<BTreeSet<String>> {
        let changed = self.changed(i)?.into_keys().map(|k| k.target);
        let entries = self.receipts[i].entries.iter().filter(|e| e.written);
        let readers = entries.flat_map(|e| &e.fragments).flat_map(|f| &f.readers);
        Ok(changed.chain(readers.cloned()).collect())
    }

    /// How write `i` goes back, for one that is about the landings `its`.
    fn way(&self, i: usize, its: &BTreeSet<String>) -> Result<Way> {
        let r = &self.receipts[i];
        Ok(match self.owner(r) {
            Some(SwitchOwner::Round(id)) => match self.now.record(&id) {
                Some(record) if record.kind == RecordKind::Undo || record.undo.is_some() => {
                    Way::Done
                }
                Some(record) => {
                    Way::Back(json!({ "kind": "round", "record": id, "at": record.at }))
                }
                None => Way::None,
            },
            Some(SwitchOwner::Takeover) => {
                let mut batches = self.batches.iter();
                let batch = batches.find(|b| b.receipt_id.as_ref() == Some(&r.id));
                match batch.filter(|b| b.revertible()) {
                    // A landing that was given back is the person's (§12.38): nothing earlier
                    // of it could go back after that.
                    Some(b) if b.targets.iter().any(|t| its.contains(t)) => Way::None,
                    Some(b) => Way::Back(json!({
                        "kind": "takeover", "batch": b.batch_id, "at": b.created_at,
                    })),
                    None => Way::Done,
                }
            }
            None => {
                let mut all = self.receipts.iter();
                let undone = all.any(|b| b.reverts.as_ref() == Some(&r.id));
                if undone || r.reverts.is_some() || r.tightens {
                    return Ok(Way::Done);
                }
                let paths = self.ctx.env.paths();
                let repo = active(self.ctx.env)?.state.repo;
                let mut can = candidates(&self.receipts, &repo, paths.config_dir());
                if !can.any(|c| c.id == r.id)
                    || !undoable(&self.writer, &self.receipts, r, &records(paths))
                {
                    return Ok(Way::None);
                }
                let mut row = json!({ "kind": "apply", "receipt": r.id });
                if let Some(at) = self.writer.stored_at()?.get(&r.id) {
                    row["at"] = json!(at);
                }
                Way::Back(row)
            }
        })
    }
}

/// How one write is taken back.
enum Way {
    /// It was already, or there is nothing about it to take back.
    Done,
    /// It cannot be any more.
    None,
    Back(Value),
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn with_items<'k>(mut row: Value, keys: impl IntoIterator<Item = &'k EntryKey>) -> Value {
    row["items"] = keys.into_iter().map(EntryKey::to_string).collect();
    row
}

fn version(l: &Ledger, key: &EntryKey) -> Result<Option<String>> {
    l.item(key).map(|item| item.version()).transpose()
}

/// Takes `steps` back in `then`. `false` when one of them is no longer as the write left it: the
/// write cannot be taken back either.
fn back_from<K: Ord + Clone>(
    then: &mut BTreeMap<K, Option<String>>,
    steps: &BTreeMap<K, Step>,
) -> bool {
    steps.iter().all(|(k, (before, after))| {
        let as_left = then.get(k) == Some(after);
        then.insert(k.clone(), before.clone());
        as_left
    })
}
