//! Landings that share a place: every Codex profile reads one `AGENTS.md` and one skill
//! directory. The place holds one content, so all open landings that render it have to want the
//! same there (docs/m1-interfaces.md §12.38).
//!
//! What is compared is the content itself: what a landing's approved version renders there
//! against what is about to be written, or against what is there. Which list an entry is on
//! (waiting, kept, none) only decides what the person is told to do next.
use super::{native_ops, targets, Ctx};
use crate::{
    v2::{
        adapter::{
            host::HostView,
            planner::beside::{wants, Place, Want},
        },
        contract::{Changeset, Code, Instance, Ownership, Plan},
        effective::{self, standing::Standing, Ledger},
        effects::{EntryKey, Slot},
        layout::single::Expansion,
        sync,
        takeover::store::load_state,
        writer::Writer,
    },
    Result,
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// Why another landing wants something else at a place, and so what leads out of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Why {
    /// A change of its entry waits for a decision.
    Waiting,
    /// The person kept the older version of its entry on this machine.
    Kept,
    /// The library has the same for both by now: the next round brings it, or asks.
    Behind,
    /// The layout gives the two landings different content at one place.
    Layout,
}

impl Why {
    /// `items`: the entries of the other landing.
    fn next(self, items: &[String]) -> String {
        let next = match self {
            Self::Waiting => {
                "sync.held lists the entry with what it waits for; accept it with sync.decide, then try again"
            }
            Self::Kept => {
                return format!(
                    "{} 你在这台电脑上选过保持不变。先恢复跟随，同步一次，它又列在「等你处理」里就接受，再试一次。{}",
                    items.join("、"),
                    sync::follow_again(items)
                )
            }
            Self::Behind => {
                "run sync.run, accept the entry with sync.decide if it is listed by sync.held, then try again"
            }
            Self::Layout => {
                "give both targets the same entries in the layout, or turn one of them off, then run sync.run"
            }
        };
        next.to_owned()
    }
}

/// A landing that wants something else at a place.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Other {
    target: String,
    path: PathBuf,
    /// Its entries that differ there, as `sync.decide` and `sync.unpin` name them.
    items: Vec<String>,
    why: Why,
    next: String,
}

type Wanted = BTreeMap<String, (Instance, BTreeMap<Place, Want>)>;

/// The open landings of `ledger` that `one` lets through, with what their approved version
/// renders. `managed`: without what the person took out of Continuo's hands.
fn approved(
    ctx: &Ctx,
    ledger: &Ledger,
    managed: bool,
    one: impl Fn(&str) -> bool,
) -> Result<Wanted> {
    let host = ctx.env.adapters();
    let takeover = load_state(ctx.env.paths())?;
    let mut out = BTreeMap::new();
    for (instance, target) in ledger.rendered(ctx.env.paths())? {
        if !one(&target.id)
            || Standing::of(ledger, &takeover, &target.id, &instance) != Standing::Open
        {
            continue;
        }
        // One that cannot be rendered now keeps the place it is recorded at by other rules.
        let Ok(rendered) = host.render(&instance, &target) else {
            continue;
        };
        let mut plan = rendered.plan;
        if plan.blocked() {
            continue;
        }
        let resolved = targets::Resolved {
            instance,
            target,
            unreadable: Default::default(),
            first: false,
            kept: BTreeMap::new(),
        };
        if managed {
            let mut skills = resolved.target.skills.clone();
            native_ops::exclude_unmanaged(ctx, &resolved, &mut plan, &mut skills)?;
        }
        out.insert(resolved.target.id, (resolved.instance, wants(&plan)?));
    }
    Ok(out)
}

/// What the library and the layout give a landing now, rendered; `None` when that cannot be
/// worked out.
struct Library<'a, 'b> {
    ctx: &'a Ctx<'b>,
    approved: targets::Approved,
    expansion: Expansion,
}

impl<'a, 'b> Library<'a, 'b> {
    fn load(ctx: &'a Ctx<'b>) -> Result<Self> {
        let approved = targets::Approved::load(ctx.env)?;
        let expansion = approved.expansion(ctx.env, &approved.opened(ctx.env)?)?;
        Ok(Self {
            ctx,
            approved,
            expansion,
        })
    }

    fn wants(&self, id: &str, at: &Instance) -> Option<BTreeMap<Place, Want>> {
        let view = self.approved.opened(self.ctx.env).ok()?;
        let target = targets::wanted(self.ctx.env, &view, &self.expansion, id, at).ok()?;
        wants(&self.ctx.env.adapters().render(at, &target).ok()?.plan).ok()
    }
}

/// `other` wants `theirs` where `ours` of `holder` is or will be: which of its entries, and what
/// to do.
fn judged(
    ledger: &Ledger,
    library: &Option<Library<'_, '_>>,
    place: &Place,
    (other, at, theirs): (&str, &Instance, &Want),
    (holder, holds, ours): (&str, &Instance, &Want),
) -> Other {
    let landing = &ledger.landings[other];
    let differs = theirs.differs(ours);
    let named = |k: &EntryKey| {
        k.target == other
            && differs
                .iter()
                .any(|(slot, id)| *id == k.id && Slot::of(slot.kind()).contains(&k.slot))
    };
    let held: Vec<String> = (ledger.held.iter().map(|h| &h.key))
        .filter(|k| named(k))
        .map(|k| k.to_string())
        .collect();
    let pins: Vec<String> = (ledger.pins.iter().map(|p| &p.key))
        .filter(|k| named(k))
        .map(|k| k.to_string())
        .collect();
    // What the library has for both by now, entry by entry of what differs here.
    let gives = |id: &str, at: &Instance| {
        let mut wants = library.as_ref()?.wants(id, at)?;
        wants.remove(place)
    };
    let agree = match (gives(other, at), gives(holder, holds)) {
        (Some(a), Some(b)) => a.same(&b),
        _ => true,
    };
    let (why, items) = if !held.is_empty() {
        (Why::Waiting, held)
    } else if !pins.is_empty() {
        (Why::Kept, pins)
    } else {
        // Its own entries, and those it would get.
        let has = effective::items(&landing.target);
        let items = differs.iter().map(|(slot, id)| {
            let mut slots = Slot::of(slot.kind()).iter();
            let own = slots.find(|s| has.contains_key(&(**s, id.clone())));
            EntryKey::new(other, *own.unwrap_or(slot), id).to_string()
        });
        (Why::Behind, items.collect())
    };
    let why = if agree { why } else { Why::Layout };
    Other {
        target: other.to_owned(),
        path: place.0.clone(),
        next: why.next(&items),
        items,
        why,
    }
}

/// Whether `changes` alters the place, not only who is recorded as reading it.
fn altered(changes: &Changeset, owned: &Ownership, want: &Want) -> bool {
    let (path, at) = (want.op.path(), want.op.locator());
    let mut below = changes
        .changes
        .iter()
        .filter(|c| c.path == path || at.is_none() && c.path.starts_with(path));
    below.any(|c| {
        let was = owned.get(&c.path).into_iter().flatten();
        let was = was.filter(|f| f.locator == at && f.sha256.is_some());
        let is = c.fragments.iter().find(|f| f.locator == at);
        !c.is_noop() && (at.is_none() || was.map(|f| &f.sha256).next() != is.map(|f| &f.sha256))
    })
}

/// Refuses to write `changes`, which `plan` of `target` asks for, over what another open landing
/// has approved at the same place.
pub(super) fn check(
    ctx: &Ctx,
    ledger: &Ledger,
    resolved: &targets::Resolved,
    plan: &Plan,
    changes: &Changeset,
    owned: &Ownership,
    replaced: &BTreeSet<String>,
) -> Result<()> {
    let target = resolved.target.id.as_str();
    if ledger.landings.keys().all(|id| id == target) {
        return Ok(());
    }
    let mut ours = wants(plan)?;
    ours.retain(|_, want| altered(changes, owned, want));
    if ours.is_empty() {
        return Ok(());
    }
    let mut library = None;
    let mut others = Vec::new();
    let beside = |id: &str| id != target && !replaced.contains(id);
    for (id, (at, theirs)) in approved(ctx, ledger, true, beside)? {
        for (place, want) in &ours {
            let Some(other) = theirs.get(place).filter(|w| !w.same(want)) else {
                continue;
            };
            let library = library.get_or_insert_with(|| Library::load(ctx).ok());
            let ours = (target, &resolved.instance, want);
            others.push(judged(ledger, library, place, (&id, &at, other), ours));
        }
    }
    if others.is_empty() {
        return Ok(());
    }
    let next: BTreeSet<&str> = others.iter().map(|o| o.next.as_str()).collect();
    let items: Vec<&String> = (others.iter())
        .filter(|o| matches!(o.why, Why::Waiting | Why::Kept))
        .flat_map(|o| &o.items)
        .collect();
    let mut details = json!({
        "target": target,
        "beside": others,
        "next": next.into_iter().collect::<Vec<_>>().join("; "),
    });
    if !items.is_empty() {
        details["items"] = json!(items);
    }
    Err(Code::Blocked
        .err("another target reads the same place and has something else approved there; nothing is written")
        .details(details))
}

/// Open landings whose approved content is not what is at a place they share with another one
/// that has it there: an earlier version let one of them write over the other. A round leaves
/// the place alone for them until the person did what `next` says.
fn disagreeing(ctx: &Ctx, ledger: &Ledger) -> Result<Vec<Other>> {
    let owned = Writer::new(ctx.env.paths()).ownership()?;
    let shared: BTreeSet<&str> = (owned.values().flatten())
        .filter(|f| f.sha256.is_some() && f.readers.len() > 1)
        .flat_map(|f| f.readers.iter().map(String::as_str))
        .collect();
    if shared.is_empty() {
        return Ok(Vec::new());
    }
    let find = |managed| -> Result<Vec<Other>> {
        let all = approved(ctx, ledger, managed, |id| shared.contains(id))?;
        let mut library = None;
        let mut out = Vec::new();
        for (id, (at, theirs)) in &all {
            let scope = ctx.env.adapters().scope(at)?;
            let view = HostView::open(&scope.write, &scope.fields)?;
            let view = view.materializer();
            let there = |want: &Want| want.is_there(&owned, &view).unwrap_or(false);
            for (place, want) in theirs {
                let beside = all.iter().filter(|(other, _)| *other != id);
                let mut beside =
                    beside.filter_map(|(id, (at, w))| Some((id.as_str(), at, w.get(place)?)));
                let Some(live) = beside.find(|(_, _, w)| !w.same(want) && there(w)) else {
                    continue;
                };
                if !there(want) {
                    let library = library.get_or_insert_with(|| Library::load(ctx).ok());
                    out.push(judged(ledger, library, place, (id, at, want), live));
                }
            }
        }
        Ok(out)
    };
    // What is unmanaged is only looked up, under the transaction lock, when it matters.
    match find(false)? {
        found if found.is_empty() => Ok(found),
        _ => find(true),
    }
}

/// `sync.status`: see [`disagreeing`]. A status is shown also when this cannot be worked out.
pub(super) fn status(ctx: &Ctx, ledger: &Ledger) -> Vec<Other> {
    disagreeing(ctx, ledger).unwrap_or_default()
}
