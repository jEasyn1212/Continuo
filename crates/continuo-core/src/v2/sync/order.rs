//! What a round makes of a text that only acts because of where it stands now (§12.9.1).
//!
//! Notes of one file are read as one text, so a line nobody touched can start to run something
//! or read something in when what stands before it changes: another note, or the order of the
//! notes. The whole file is judged as it would be written ([`super::native::standing`]). If its
//! notes would change places, they first stay where they are and that waits, under the note the
//! line is in; if that is not what does it, the notes of the file that would change wait.
use super::native::Standing;
use crate::{
    v2::{
        contract::{digest_json, Effects, ResolvedTarget},
        effective::Ledger,
        effects::{EntryKey, Reason, Slot, Tiers},
        secrets::sealed::Confidential,
    },
    Result,
};
use std::collections::{BTreeMap, BTreeSet};

/// A note of a landing.
type Note = (Slot, String);

/// The notes of a landing in the order they are written.
pub(super) fn notes(target: &ResolvedTarget) -> Vec<Note> {
    let always = target.always.iter().map(|n| (Slot::Always, n.id.clone()));
    let listed = target.on_demand.iter();
    always
        .chain(listed.map(|n| (Slot::OnDemand, n.id.clone())))
        .collect()
}

/// `target` with its notes in the order of `notes`.
pub(super) fn arranged(target: &ResolvedTarget, notes: &[Note]) -> ResolvedTarget {
    let mut out = target.clone();
    let place = |slot, id: &str| {
        let found = notes.iter().position(|n| n.0 == slot && n.1 == id);
        found.unwrap_or(notes.len())
    };
    out.always.sort_by_key(|n| place(Slot::Always, &n.id));
    out.on_demand.sort_by_key(|n| place(Slot::OnDemand, &n.id));
    out
}

/// `next` with the notes that are in `now` as well in the order they have there. New ones are
/// where `next` has them.
pub(super) fn kept(now: &ResolvedTarget, next: &ResolvedTarget) -> ResolvedTarget {
    let (now, all) = (notes(now), notes(next));
    let mut stay = both(&now, &all).into_iter();
    let place = |n: Note| match now.contains(&n) {
        true => stay.next().unwrap_or(n),
        false => n,
    };
    let notes: Vec<Note> = all.iter().cloned().map(place).collect();
    arranged(next, &notes)
}

/// Those of `a` that are in `b`.
fn both(a: &[Note], b: &[Note]) -> Vec<Note> {
    a.iter().filter(|n| b.contains(n)).cloned().collect()
}

/// A landing whose notes stay in the order they have.
pub(super) struct Wait {
    /// The note it waits under.
    pub key: EntryKey,
    pub effects: Effects,
    /// The notes of that file in the order they would get. Every landing that reads the file
    /// has the same ones.
    order: Vec<Note>,
}

impl Wait {
    /// What a decision is about, with the note at the version it would have.
    pub fn candidate(&self, version: Option<&str>) -> Result<String> {
        digest_json(&("order", version, &self.order))
    }
}

/// What the notes of a round wait for because of the order they stand in, by landing.
#[derive(Default)]
pub(super) struct Orders(pub BTreeMap<String, Wait>);

impl Orders {
    /// Hold back what makes something act in `standing`. Returns whether there was anything, so
    /// that the state has to be worked out again. `next` are the landings as they are rendered,
    /// `moving` the entries that change in them.
    pub fn hold(
        &mut self,
        standing: &[Standing],
        ledger: &Ledger,
        next: &[(&str, &ResolvedTarget)],
        moving: &BTreeSet<EntryKey>,
        confidential: &Confidential,
        tiers: &mut Tiers,
        content: &mut BTreeMap<EntryKey, Effects>,
    ) -> bool {
        let mut any = false;
        for s in standing {
            let effects = s.shown(confidential);
            let mut turned = false;
            for (id, target) in next.iter().filter(|(id, _)| s.readers.contains(id)) {
                let Some(now) = ledger.landings.get(*id).map(|l| &l.target) else {
                    continue;
                };
                let here = |target| -> Vec<Note> {
                    let has = |(slot, note): &Note| s.has(&EntryKey::new(id, *slot, note));
                    notes(target).into_iter().filter(has).collect()
                };
                let (now, order) = (here(now), here(target));
                if self.0.contains_key(*id) || both(&now, &order) == both(&order, &now) {
                    continue;
                }
                // The note a line that would act is in, if that note itself stays as it is.
                let keys: Vec<EntryKey> = now
                    .into_iter()
                    .map(|(slot, note)| EntryKey::new(id, slot, &note))
                    .filter(|k| !moving.contains(k))
                    .collect();
                let acts =
                    |k: &&EntryKey| effects.0.iter().any(|e| e.entry.as_ref() == Some(&k.id));
                let Some(key) = keys.iter().find(acts).or(keys.first()) else {
                    continue;
                };
                turned = true;
                let wait = Wait {
                    key: key.clone(),
                    effects: effects.clone(),
                    order,
                };
                self.0.insert((*id).to_owned(), wait);
            }
            any |= turned;
            for key in moving.iter().filter(|k| !turned && s.has(k)) {
                for e in &effects.0 {
                    any |= tiers.add(key, Reason::Effect { kind: e.kind });
                }
                let said = content.entry(key.clone()).or_default();
                said.extend(effects.clone());
                // Without that change the order may not matter.
                self.0.remove(&key.target);
            }
        }
        any
    }
}
