//! What moves, held against the agents that look on (`adapter::onlookers`): they read some of the
//! places written here through a link of their own, so an entry that moves there reaches more than
//! the landings it is for.
use super::compute::reached;
use crate::v2::{
    adapter::onlookers::{alters, effect, effect_straight, Ahead, Onlooker, Told},
    contract::{Changeset, Effect, NodeState, Ownership},
    effects::EntryKey,
    takeover::agent_name,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Noticed {
    pub effect: Effect,
    pub told: Told,
    /// [`Onlooker::written`].
    written: bool,
}

impl Noticed {
    /// The person is asked about it by itself.
    pub fn asks(&self, known: &BTreeSet<Told>) -> bool {
        !self.written && !known.contains(&self.told)
    }

    /// What the person is told of from now on, so as not to be asked again.
    pub fn tells(&self) -> Option<Told> {
        (!self.written).then(|| self.told.clone())
    }
}

/// Per entry that moves, who else reads it from now on. `agent_of` names the agent of a landing.
/// Who reads the library's folder, at `folder.0`, by itself has it from there: `folder.1`.
pub(crate) fn noticed(
    native: &Changeset,
    owned: &Ownership,
    moving: &BTreeSet<EntryKey>,
    agent_of: &dyn Fn(&str) -> Option<String>,
    onlookers: &[Onlooker],
    folder: (&Path, Ahead),
) -> BTreeMap<EntryKey, Vec<Noticed>> {
    let mut out: BTreeMap<EntryKey, Vec<Noticed>> = BTreeMap::new();
    for c in &native.changes {
        let (mut keys, readers) = reached(c, owned, moving, None);
        let target = match &c.after {
            Some(NodeState::Symlink { target }) => Some(target),
            _ => None,
        };
        // A link of ours that stays shows other content when the entry behind it moves.
        if !(alters(c) || target.is_some() && !keys.is_empty()) {
            continue;
        }
        if keys.is_empty() {
            // Nothing that moves explains it: a link led to an approved copy of the same, a
            // directory on the way, permissions. Anything else is every moving entry's.
            let same = match (&c.before, &c.after) {
                (Some(NodeState::Symlink { .. }), Some(NodeState::Symlink { .. })) => true,
                (_, Some(NodeState::DirMode { .. })) => true,
                (
                    Some(NodeState::File { content: a, .. }),
                    Some(NodeState::File { content: b, .. }),
                ) => a == b,
                _ => false,
            };
            if same {
                continue;
            }
            let theirs = moving.iter().filter(|k| readers.contains(&k.target));
            keys.extend(theirs.cloned());
        }
        let agents: Vec<String> = readers.iter().filter_map(|id| agent_of(id)).collect();
        let writers = agents.iter().map(String::as_str).collect();
        for o in onlookers {
            let mut places = std::iter::once(&c.path).chain(target);
            let Some(seen) = places.find_map(|path| o.meets(path, &writers)) else {
                continue;
            };
            let name = agent_name(&o.agent);
            let found = Noticed {
                effect: match seen.place.starts_with(folder.0) {
                    true => effect_straight(&name, &seen, folder.1),
                    false => effect(&c.path, &name, &seen, None),
                },
                told: o.told(seen),
                written: o.written,
            };
            for k in &keys {
                let list = out.entry(k.clone()).or_default();
                if list.iter().all(|n| n.told != found.told) {
                    list.push(found.clone());
                }
            }
        }
    }
    out
}

/// Who else reads what an entry of a landing of `agent` that still waits would be written to, at
/// `path`. Who reads it from the library's folder is no matter of that ([`effect_straight`]).
pub(crate) fn along(
    path: &Path,
    agent: &str,
    onlookers: &[Onlooker],
    library: &Path,
) -> Vec<Effect> {
    let writers = BTreeSet::from([agent]);
    let reads = |o: &Onlooker| {
        let seen = o.meets(path, &writers)?;
        let straight = seen.place.starts_with(library);
        (!straight).then(|| effect(path, &agent_name(&o.agent), &seen, None))
    };
    onlookers.iter().filter_map(reads).collect()
}
