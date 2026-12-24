//! `adapter.list`: the adapters this machine knows, the agents it finds with each, and the
//! landings of the layout it follows, with the names pages show. Names come from the adapter
//! manifests and the library, never from a list in the service.
use super::{entry_ops::with_main, import_ops, state::RepoState, targets, Ctx};
use crate::{
    format_v1::Set,
    v2::{
        adapter::{self, host::AdapterHost},
        contract::Instance,
        layout::single::{self, Expansion},
        library::Reviewed,
    },
    Result,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

/// The part of `adapters/<id>.toml` format v1 defines. The rest is the adapter's own and is
/// not trusted here.
#[derive(Deserialize)]
struct Carried {
    id: String,
    name: String,
    api: u32,
}

/// Name of an agent: its built-in manifest, the envelope the library carries, or the ID.
fn agent_name(view: &Reviewed<'_>, agent: &str) -> String {
    if let Ok(manifest) = adapter::builtin_manifest(agent) {
        return manifest.info.name;
    }
    let path = format!("adapters/{agent}.toml");
    match view.contains(&path) {
        true => view.parse::<Carried>(&path).map(|c| c.name).ok(),
        false => None,
    }
    .unwrap_or_else(|| agent.to_owned())
}

/// A title for every landing of a layout: the agent's name alone when the layout has one
/// landing of that agent, otherwise with its persona or native profile, and with the target ID
/// when that is still not enough to tell them apart.
pub(super) fn titles(view: &Reviewed<'_>, expansion: &Expansion) -> BTreeMap<String, String> {
    let set_title = |id: &str| {
        view.parse::<Set>(&format!("sets/{id}.toml"))
            .ok()
            .and_then(|s| s.title)
            .unwrap_or_else(|| id.to_owned())
    };
    let mut titles: BTreeMap<String, String> = BTreeMap::new();
    for l in &expansion.landings {
        let name = agent_name(view, &l.agent);
        let alone = expansion
            .landings
            .iter()
            .filter(|o| o.agent == l.agent)
            .count()
            == 1;
        let target = l.target.as_ref();
        let detail = target
            .and_then(|t| t.persona.as_deref())
            .map(set_title)
            .or_else(|| target.and_then(|t| t.native_profile.clone()));
        let title = match detail {
            Some(detail) if !alone => format!("{name} · {detail}"),
            _ => name,
        };
        titles.insert(l.id.clone(), title);
    }
    let shared: Vec<String> = titles
        .iter()
        .filter(|(_, t)| titles.values().filter(|o| o == t).count() > 1)
        .map(|(id, _)| id.clone())
        .collect();
    for id in shared {
        if let Some(title) = titles.get_mut(&id) {
            *title = format!("{title} ({id})");
        }
    }
    titles
}

/// What the library adds: the followed layout's landings and the adapters it carries.
#[derive(Default)]
struct FromLibrary {
    layout: Option<String>,
    landings: Vec<(String, Value)>,
    /// Agent and configuration directory of each landing.
    homes: Vec<(String, PathBuf)>,
    carried: Vec<Carried>,
}

fn from_library(ctx: &Ctx) -> Result<FromLibrary> {
    // A machine without a library still lists what it can translate.
    if RepoState::load(ctx.env)?.is_none() {
        return Ok(FromLibrary::default());
    }
    with_main(ctx, false, |main| {
        let view = main.view;
        let mut out = FromLibrary {
            carried: view
                .approved_paths()
                .filter(|p| p.starts_with("adapters/"))
                .map(|p| view.parse(p))
                .collect::<Result<_>>()?,
            ..FromLibrary::default()
        };
        let Some(local) = &main.active.local else {
            return Ok(out);
        };
        let expansion = single::expand(view, ctx.env.home(), &local.selection, &targets::rules())?;
        let titles = titles(view, &expansion);
        for l in &expansion.landings {
            let target = l.target.as_ref();
            out.homes
                .extend(target.map(|t| (l.agent.clone(), t.home.clone())));
            out.landings.push((
                l.agent.clone(),
                json!({
                    "id": l.id,
                    "title": titles.get(&l.id),
                    "home": target.map(|t| &t.home),
                    "native_profile": target.and_then(|t| t.native_profile.as_ref()),
                    "persona": target.and_then(|t| t.persona.as_ref()),
                    "status": l.status,
                }),
            ));
        }
        out.layout = Some(expansion.layout);
        Ok(out)
    })
}

/// `supported`: the detected version is one the manifest writes for. `unsupported`: it is not,
/// so the configuration can be imported but not written. `unknown`: no version was found.
/// `no_answer`: it did not say this time, which is neither. `asking`: a page looks and the
/// answer is still to come.
fn instance_view(host: &AdapterHost, instance: &Instance) -> Value {
    let read_only = host.prepare_instance(instance).read_only;
    let support = match (&instance.version, read_only) {
        (None, _) if host.asking(instance) => "asking",
        (None, _) if host.silent(instance) => "no_answer",
        (None, _) => "unknown",
        (Some(_), true) => "unsupported",
        (Some(_), false) => "supported",
    };
    json!({
        "home": instance.home,
        "native_profile": instance.native_profile,
        "version": instance.version,
        "support": support,
        "writable": !read_only,
    })
}

/// What one adapter finds at its default roots, and at the directories its own landings use:
/// another agent's directory is not an installation of this one.
fn instances(ctx: &Ctx, agent: &str, homes: &[(String, PathBuf)]) -> Result<Vec<Instance>> {
    let mut found = import_ops::detected_by(ctx.env, agent, Vec::new())?;
    let mut roots: Vec<PathBuf> = homes
        .iter()
        .filter(|(a, _)| a == agent)
        .map(|(_, home)| home.clone())
        .collect();
    roots.sort();
    roots.dedup();
    if !roots.is_empty() {
        for i in import_ops::detected_by(ctx.env, agent, roots)? {
            if !found.contains(&i) {
                found.push(i);
            }
        }
    }
    Ok(found)
}

pub(super) fn list(ctx: &Ctx, _: &Value) -> Result<Value> {
    let library = from_library(ctx)?;
    let host = ctx.env.adapters();
    let landings = |agent: &str| -> Vec<&Value> {
        library
            .landings
            .iter()
            .filter(|(a, _)| a == agent)
            .map(|(_, l)| l)
            .collect()
    };
    let mut adapters = Vec::new();
    for id in adapter::builtin_ids() {
        let manifest = adapter::builtin_manifest(id)?;
        adapters.push(json!({
            "id": id,
            "name": manifest.info.name,
            "api": manifest.info.api,
            "source": "builtin",
            "trusted": true,
            "supported_versions": manifest.supported_versions,
            "instances": instances(ctx, id, &library.homes)?
                .iter()
                .map(|i| instance_view(&host, i))
                .collect::<Vec<_>>(),
            "landings": landings(id),
        }));
    }
    // A carried adapter is a file of the library: listed, never run (core-model 6.2).
    for c in library
        .carried
        .iter()
        .filter(|c| adapter::builtin_manifest(&c.id).is_err())
    {
        adapters.push(json!({
            "id": c.id,
            "name": c.name,
            "api": c.api,
            "source": "library",
            "trusted": false,
            "supported_versions": null,
            "instances": [],
            "landings": landings(&c.id),
        }));
    }
    Ok(json!({"layout": library.layout, "adapters": adapters}))
}
