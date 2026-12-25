//! What `local.status` says about places of a landing where the agent has something of its own
//! (docs/m1-interfaces.md §12.40): which entries do not get there, why, and the way out.
use crate::{
    v2::{
        adapter::{
            host::HostView,
            planner::own::{self, Place},
        },
        contract::{EffectKind, FragmentSource, Instance, ResolvedTarget},
        drift::{left, Drift},
        effective::{self, Ledger},
        effects::{EntryKey, Reason, Slot},
        sync,
    },
    Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    /// `sync.held` has it.
    Waiting,
    /// The person said no.
    Declined,
    /// No round looked at it since.
    Found,
}

#[derive(Debug, Serialize)]
pub(super) struct Row {
    path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    locator: Option<String>,
    /// The entries that would go there, as `sync.decide` and `sync.unpin` name them.
    items: BTreeSet<String>,
    /// It was the library's until the person gave it back.
    returned: bool,
    state: State,
    why: String,
    next: String,
}

impl Row {
    fn new(
        place: Place,
        returned: bool,
        why: String,
        state: State,
        target: &str,
        items: BTreeSet<String>,
    ) -> Self {
        let next = match state {
            State::Waiting => "sync.decide with accept puts the library's version there, with revoke leaves it to the agent",
            State::Declined => &format!(
                "你选过留着 agent 自己的那份。想换成知识库的，在「本机应用」里应用这个落点，或者在终端里运行 continuo apply --target {target}，会先请你确认。想让 Continuo 再问一次，就恢复跟随，同步一次：{}",
                sync::follow_again(&items)
            ),
            State::Found => "sync.run lists it in sync.held; local.apply puts the library's version there after a confirmation",
        };
        Self {
            path: place.0,
            locator: place.1,
            items,
            returned,
            state,
            why,
            next: next.to_owned(),
        }
    }
}

/// The places of `target`, an open landing as it is approved. What cannot be judged now is said
/// by the rest of `local.status`.
pub(super) fn rows(
    drift: &Drift<'_>,
    ledger: &Ledger,
    (instance, target): (&Instance, &ResolvedTarget),
) -> Vec<Row> {
    let mut out: BTreeMap<Place, Row> = BTreeMap::new();
    for h in ledger.held.iter().filter(|h| h.key.target == target.id) {
        for reason in &h.reasons {
            let Reason::Own {
                path,
                locator,
                returned,
            } = reason
            else {
                continue;
            };
            let at = path.to_str();
            let mut said = h.effects.0.iter();
            let said = said.find(|e| e.kind == EffectKind::Takeover && e.path.as_deref() == at);
            let why = said.map(|e| e.detail.clone()).unwrap_or_default();
            let place = (path.clone(), locator.clone());
            let row = Row::new(
                place.clone(),
                *returned,
                why,
                State::Waiting,
                &target.id,
                BTreeSet::new(),
            );
            let row = out.entry(place).or_insert(row);
            row.items.insert(h.key.to_string());
        }
    }
    for own in found(drift, ledger, instance, target).unwrap_or_default() {
        if out.contains_key(&own.place) {
            continue;
        }
        let keys: BTreeSet<_> = own.sources.iter().flat_map(|s| keys(target, s)).collect();
        let state = if keys.iter().any(|k| ledger.pin(k).is_some()) {
            State::Declined
        } else {
            State::Found
        };
        let items = keys.iter().map(ToString::to_string).collect();
        let row = Row::new(
            own.place.clone(),
            own.returned,
            own.words(),
            state,
            &target.id,
            items,
        );
        out.insert(own.place, row);
    }
    out.into_values().collect()
}

/// The entries of `target` that `src` names.
fn keys(target: &ResolvedTarget, src: &FragmentSource) -> Vec<EntryKey> {
    let items = effective::items(target).into_keys();
    let of = items.filter(|(slot, id)| id == &src.id && Slot::of(src.kind).contains(slot));
    of.map(|(slot, id)| EntryKey::new(&target.id, slot, &id))
        .collect()
}

fn found(
    drift: &Drift<'_>,
    ledger: &Ledger,
    instance: &Instance,
    target: &ResolvedTarget,
) -> Result<Vec<own::Own>> {
    let rendered = drift.host.render(instance, target)?;
    let mut plan = rendered.plan;
    if plan.blocked() {
        return Ok(Vec::new());
    }
    let mut skills = target.skills.clone();
    let renders = |path: &Path, at: &Option<String>| {
        let mut ops = plan.ops.iter();
        ops.any(|p| p.op.path() == path && &p.op.locator() == at)
    };
    let receipts = drift.writer.receipts()?;
    let mut owned = drift.writer.ownership()?;
    left::recall(
        &mut owned, &receipts, drift.host, &target.id, instance, renders,
    );
    drift.exclude_unmanaged(&mut plan, &mut skills)?;
    let view = HostView::open(&rendered.scope.write, &rendered.scope.fields)?;
    let declined = sync::declined(ledger)?;
    let declined = |src: &FragmentSource| keys(target, src).iter().any(|k| declined.contains(k));
    let (returned, view) = (own::returned(&receipts), view.materializer());
    own::find(&plan.ops, &skills, &owned, &returned, declined, &view)
}
