//! Which agents of this machine only look on while Continuo writes: a landing nobody applied or
//! that was given back, one whose agent is stopped or paused, and an agent the layout does not
//! have. What they read is worked out by `adapter::onlookers`.
use super::{import_ops, ServiceEnv};
use crate::{
    v2::{
        adapter::{
            self,
            onlookers::{Onlooker, Reads},
            transforms::swap,
        },
        contract::{paths::physical_path, Instance, NodeState, Ownership},
        effective::Ledger,
        layout::single::Expansion,
        writer::Writer,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// A landing of this machine; `written`: Continuo writes it now, so it is no onlooker.
#[derive(Clone)]
pub(super) struct Place {
    pub instance: Instance,
    pub written: bool,
}

/// Every landing the layout has here, also one that is paused or whose agent is missing.
pub(super) fn listed(expansion: &Expansion) -> BTreeMap<String, Instance> {
    let landings = expansion.landings.iter().filter_map(|l| {
        let target = l.target.as_ref()?;
        let instance = Instance {
            agent: target.agent.clone(),
            home: target.home.clone(),
            native_profile: target.native_profile.clone(),
            version: None,
            read_only: true,
            skills_home: None,
            skills_with: Vec::new(),
        };
        Some((l.id.clone(), instance))
    });
    landings.collect()
}

/// `listed` and what the ledger still has, with those `written` lets through.
pub(super) fn places(
    listed: &BTreeMap<String, Instance>,
    ledger: &Ledger,
    written: impl Fn(&str) -> bool,
) -> Vec<Place> {
    let recorded = (ledger.landings.iter()).map(|(id, landing)| (id, &landing.instance));
    let place = |(id, instance): (&String, &Instance)| Place {
        instance: instance.clone(),
        written: written(id),
    };
    listed.iter().chain(recorded).map(place).collect()
}

pub(super) fn onlookers(
    env: &ServiceEnv,
    mut places: Vec<Place>,
    owned: &Ownership,
) -> Result<Vec<Onlooker>> {
    let host = env.adapters();
    for agent in adapter::builtin_ids() {
        let usual = import_ops::usual(env, agent)?.into_iter();
        places.extend(usual.map(|instance| Place {
            instance,
            written: false,
        }));
    }
    let at = |i: &Instance| {
        let home = physical_path(&i.home);
        (i.agent.clone(), home, i.native_profile.clone())
    };
    let written = places.iter().filter(|p| p.written);
    let mut done: BTreeSet<_> = written.map(|p| at(&p.instance)).collect();
    // A folder alone is not an agent, and nobody reads for one that is not here.
    let mut here: BTreeMap<&str, bool> = BTreeMap::new();
    for p in &places {
        let agent = p.instance.agent.as_str();
        if !here.contains_key(agent) {
            let homes = places.iter().filter(|p| p.instance.agent == agent);
            let homes = homes.map(|p| p.instance.home.clone()).collect();
            let there =
                !host.not_here(agent) || import_ops::configured(env, agent, homes).unwrap_or(true);
            here.insert(agent, there);
        }
    }
    let enter = env.guard().outside_legacy();
    let receipts = Writer::new(env.paths()).receipts()?;
    let ours = |path: &Path, to: &Path| {
        let target = to.to_path_buf();
        swap::made(owned, path, &NodeState::Symlink { target }, &receipts)
    };
    let mut out = Vec::new();
    for Place { instance, .. } in &places {
        if !here[instance.agent.as_str()] || !done.insert(at(instance)) {
            continue;
        }
        let read = host.scope(instance)?.read;
        let reads = Reads::of(&read, &host.shadowed(instance)?, &enter, &ours);
        out.push(Onlooker::new(&instance.agent, &instance.home, read, reads));
    }
    Ok(out)
}
