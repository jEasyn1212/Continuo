//! Which agents of this machine look on while Continuo writes. Some only do that: a landing nobody
//! applied or that was given back, one whose agent is stopped or paused, and an agent the layout
//! does not have. Those it writes may read what is another one's as well, through a link of the
//! person's. What they read is worked out by `adapter::onlookers`.
use super::{import_ops, targets, ServiceEnv};
use crate::{
    v2::{
        adapter::{
            self,
            onlookers::{Onlooker, Reads},
            transforms::swap,
        },
        contract::{
            paths::{identity, physical_path},
            Instance, NodeState, Ownership,
        },
        effective::Ledger,
        layout::single::Expansion,
        writer::Writer,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// A landing of this machine; `written`: Continuo writes it now.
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

/// Everybody, with the landings of `open` whose agent runs here as written.
pub(crate) fn besides(
    env: &ServiceEnv,
    expansion: &Expansion,
    ledger: &Ledger,
    open: &BTreeMap<String, Instance>,
    owned: &Ownership,
) -> Result<Vec<Onlooker>> {
    let writes = |id: &str| {
        let at = open.get(id);
        at.is_some_and(|at| targets::stopped(env, at).is_none())
    };
    onlookers(env, places(&listed(expansion), ledger, writes), owned)
}

pub(super) fn onlookers(
    env: &ServiceEnv,
    mut places: Vec<Place>,
    owned: &Ownership,
) -> Result<Vec<Onlooker>> {
    let host = env.adapters();
    for agent in adapter::builtin_ids() {
        // One that is written elsewhere does not run in a usual folder nobody has made.
        let elsewhere = places
            .iter()
            .any(|p| p.written && p.instance.agent == agent);
        let usual = import_ops::usual(env, agent)?.into_iter();
        let usual = usual.filter(|i| !elsewhere || i.home.exists());
        places.extend(usual.map(|instance| Place {
            instance,
            written: false,
        }));
    }
    let at = |i: &Instance| {
        let home = physical_path(&i.home);
        (i.agent.clone(), home, i.native_profile.clone())
    };
    // Listed twice, it is the one that is written, with the skills directory it really uses.
    places.sort_by_key(|p| (!p.written, p.instance.skills_home.is_none()));
    let mut done = BTreeSet::new();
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
    // The links on record that are where the record says, by what they are on the disk.
    let id = |path: &Path| fs::symlink_metadata(path).ok().map(|meta| identity(&meta));
    let links = owned.keys().filter(|path| {
        let dir = path.parent();
        path.is_symlink() && dir.is_some_and(|dir| physical_path(dir) == dir)
    });
    let links: BTreeMap<_, &PathBuf> = links.filter_map(|p| Some((id(p)?, p))).collect();
    let ours = |path: &Path, to: &Path| {
        let target = to.to_path_buf();
        let recorded = match owned.contains_key(path) {
            true => path,
            // Somebody may spell its path in another way.
            false => id(path).and_then(|id| links.get(&id)).map_or(path, |p| p),
        };
        swap::made(owned, recorded, &NodeState::Symlink { target }, &receipts)
    };
    let mut out = Vec::new();
    for Place { instance, written } in &places {
        if !here[instance.agent.as_str()] || !done.insert(at(instance)) {
            continue;
        }
        let read = host.scope(instance)?.read;
        let reads = Reads::of(&read, &host.shadowed(instance)?, &enter, &ours);
        let mut onlooker = Onlooker::new(&instance.agent, &instance.home, read, reads);
        onlooker.written = *written;
        out.push(onlooker);
    }
    Ok(out)
}
