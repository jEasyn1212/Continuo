//! MCP installation scopes. Workspace changes publish immutable native project configurations.
use super::{install, issues, live, mapping, Profile};
use crate::{adapters::Registry, native, store::Store, workspace, Error, Result};
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

fn hash(v: &impl serde::Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(v)?)))
}
fn split(scope: &str) -> Result<(&str, &str, Option<&str>)> {
    let parts: Vec<_> = scope.split(':').collect();
    match parts.as_slice() {
        ["target", id] if uuid::Uuid::parse_str(id).is_ok() => Ok(("target", id, None)),
        ["workspace", id, agent] if uuid::Uuid::parse_str(id).is_ok() => {
            Ok(("workspace", id, Some(agent)))
        }
        _ => Err(Error::new(
            "mcp_scope_invalid",
            "Choose a listed instance or workspace",
        )),
    }
}
pub(crate) fn selection(store: &Store, id: &str, agent: &str) -> Result<BTreeMap<String, bool>> {
    Ok(store
        .metadata(&format!("workspace_mcp_selection:{id}:{agent}"))?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}
fn selection_fingerprint(store: &Store, selected: &BTreeMap<String, bool>) -> Result<String> {
    let mut versions = vec![];
    for (id, enabled) in selected {
        if *enabled {
            let e = live(store, id)?;
            versions.push(json!({"id":id,"revision":e.revision,"mapping":mapping(store,id)?}));
        }
    }
    hash(&(selected, versions))
}
pub(crate) fn fingerprint(store: &Store, id: &str, agent: &str) -> Result<String> {
    selection_fingerprint(store, &selection(store, id, agent)?)
}
pub(crate) struct Files {
    pub path: Option<String>,
    pub content: Option<String>,
    pub bindings: BTreeMap<String, Value>,
    pub versions: Vec<Value>,
    pub fingerprint: String,
    pub guidance: Option<String>,
}
pub(crate) fn files(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
    override_selection: Option<&BTreeMap<String, bool>>,
) -> Result<Files> {
    let a = registry.get(agent)?;
    let selected = override_selection
        .cloned()
        .unwrap_or(selection(store, id, agent)?);
    let layout = a.workspace_mcp_layout();
    if layout.is_none() && selected.values().any(|v| *v) {
        return Err(Error::new("workspace_mcp_unsupported", "This agent has no verified native workspace MCP contract; configure its instance/profile instead"));
    }
    let mut keys = BTreeSet::new();
    let mut text = None;
    let mut bindings = BTreeMap::new();
    let mut versions = vec![];
    for (id, enabled) in &selected {
        if !enabled {
            continue;
        }
        let e = live(store, id)?;
        let p = Profile::parse(&e.data)?;
        let m = mapping(store, id)?.filter(|m| !m.cleared);
        if !issues(&p, m.as_ref()).is_empty() {
            return Err(Error::new("mcp_not_ready", "Complete the local mapping first; instance-private snapshots cannot be copied to a workspace"));
        }
        if !keys.insert(p.server_key.clone()) {
            return Err(Error::new(
                "mcp_key_collision",
                "Selected workspace MCP definitions share a registration name",
            ));
        }
        let entry = a.mcp_entry(&p, m.as_ref())?;
        text = Some(a.merge_mcp_entry(text.as_deref(), &p.server_key, Some(&entry))?);
        bindings.insert(
            id.clone(),
            json!({"key":p.server_key,"revision":e.revision,"mapping_digest":hash(&m)?}),
        );
        versions.push(json!({"id":id,"revision":e.revision}));
    }
    // A supported workspace always has a native project file, including an empty MCP section.
    if layout.is_some() && text.is_none() {
        text = Some(a.merge_mcp_entry(None, "continuo-empty", None)?);
    }
    Ok(Files {
        path: layout.as_ref().map(|l| l.relative_path.into()),
        content: text,
        bindings,
        versions,
        fingerprint: selection_fingerprint(store, &selected)?,
        guidance: layout.map(|l| l.guidance.into()),
    })
}
pub fn scopes(store: &Store, registry: &Registry) -> Result<Value> {
    let mut scopes = vec![];
    for t in native::list(store, registry)?["targets"]
        .as_array()
        .unwrap()
    {
        scopes.push(json!({"id":format!("target:{}",t["target"]["id"].as_str().unwrap()),"kind":"target","name":t["target"]["label"],"agent":t["target"]["agent"],"profile":t["target"]["profile"],"target_id":t["target"]["id"],"available":t["available"],"supported":true}));
    }
    for w in store.list(Some("workspace"), false)? {
        if w.conflicted {
            continue;
        }
        for a in registry.list() {
            scopes.push(json!({"id":format!("workspace:{}:{}",w.id,a.id),"kind":"workspace","name":w.heads[0].name,"agent":a.id,"workspace_id":w.id,"supported":registry.get(a.id)?.workspace_mcp_layout().is_some(),"available":true}));
        }
    }
    Ok(json!({"scopes":scopes,"device_local":true,"runtime_verified":false}))
}
fn target_view(mut v: Value, scope: &str) -> Value {
    v["scope"] = json!({"id":scope,"kind":"target","name":v["target"]["label"],"agent":v["target"]["agent"],"supported":true});
    v
}
fn workspace_view(
    store: &Store,
    registry: &Registry,
    scope: &str,
    id: &str,
    agent: &str,
) -> Result<Value> {
    let a = registry.get(agent)?;
    let layout = a.workspace_mcp_layout();
    let inspected = workspace::inspect(store, id)?;
    let g = &inspected["generations"][agent];
    let path = g["directory"].as_str().and_then(|dir| {
        layout
            .as_ref()
            .map(|l| std::path::Path::new(dir).join(l.relative_path))
    });
    let text = path
        .as_ref()
        .map(|p| native::read(p))
        .transpose()?
        .flatten();
    let actual = if layout.is_some() {
        a.mcp_entries(text.as_deref())?
    } else {
        BTreeMap::new()
    };
    let bindings: BTreeMap<String, Value> =
        serde_json::from_value(g.get("mcp_bindings").cloned().unwrap_or(json!({})))?;
    let defs = install::library(store)?;
    let selected = selection(store, id, agent)?;
    let modified = !g.is_null() && g["files_intact"] != true;
    let mut rows = vec![];
    let mut handled = BTreeSet::new();
    for (id, binding) in &bindings {
        let key = binding["key"].as_str().unwrap_or("");
        let def = defs.iter().find(|d| d["id"] == *id);
        let native_entry = actual.get(key);
        handled.insert(key.to_string());
        rows.push(json!({"id":id,"key":key,"name":def.map(|d|&d["name"]).unwrap_or(&binding["key"]),"transport":native_entry.map(install::transport).unwrap_or("unknown"),"installed":native_entry.is_some(),"native_enabled":native_entry.and_then(|e|e.get("enabled")).and_then(Value::as_bool).unwrap_or(true),"managed":true,"bound":true,"modified":modified,"update_available":def.map_or(true,|d|d["revision"]!=binding["revision"]||hash(&d["mapping"]).ok().as_deref()!=binding["mapping_digest"].as_str()),"preview":native_entry.map(install::redacted),"ready":layout.is_some()}));
    }
    for (key, entry) in &actual {
        if !handled.contains(key) {
            rows.push(json!({"key":key,"name":key,"transport":install::transport(entry),"installed":true,"managed":false,"bound":false,"modified":true,"preview":install::redacted(entry)}));
        }
    }
    for d in &defs {
        if bindings.contains_key(d["id"].as_str().unwrap()) {
            continue;
        }
        let p: Profile = serde_json::from_value(d["profile"].clone())?;
        let m: Option<super::Mapping> = serde_json::from_value(d["mapping"].clone())?;
        let m = m.filter(|m| !m.cleared);
        let problems = issues(&p, m.as_ref());
        let adapted = if layout.is_some() {
            a.mcp_entry(&p, m.as_ref())
        } else {
            Err(Error::new(
                "workspace_mcp_unsupported",
                "请在实例 / profile 中配置此 agent 的 MCP",
            ))
        };
        rows.push(json!({"id":d["id"],"key":p.server_key,"name":d["name"],"transport":p.transport,"installed":false,"managed":true,"bound":selected.contains_key(d["id"].as_str().unwrap()),"modified":modified,"collision":actual.contains_key(&p.server_key),"ready":problems.is_empty()&&adapted.is_ok(),"issues":problems,"adaptation_error":adapted.as_ref().err().map(|e|json!({"code":e.code,"message":e.message})),"preview":adapted.as_ref().ok().map(install::redacted)}));
    }
    let snapshot = hash(&(scope, &inspected, &text, &defs, &selected))?;
    let installed_count = rows.iter().filter(|r| r["installed"] == true).count();
    let managed_count = rows.iter().filter(|r| r["bound"] == true).count();
    Ok(
        json!({"scope":{"id":scope,"kind":"workspace","name":inspected["workspace"]["name"],"agent":agent,"workspace_id":id,"supported":layout.is_some()},"path":path,"relative_path":layout.as_ref().map(|l|l.relative_path),"guidance":layout.as_ref().map(|l|l.guidance),"directory":g["directory"],"generation_digest":g["digest"],"generated":!g.is_null(),"files_intact":!modified,"source_changed":g["source_changed"],"revision":g["digest"],"snapshot":snapshot,"entries":rows,"installed_count":installed_count,"managed_count":managed_count,"reload":"open_new_generated_directory_and_new_session","runtime_verified":false,"secrets_returned":false,"device_local":true}),
    )
}
pub fn inspect(store: &Store, registry: &Registry, scope: &str) -> Result<Value> {
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        return Ok(target_view(install::inspect(store, registry, id)?, scope));
    }
    let _lock = workspace::lock(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let v = workspace_view(store, registry, scope, id, agent.unwrap())?;
    tx.commit()?;
    Ok(v)
}
fn plan_workspace(
    store: &Store,
    registry: &Registry,
    scope: &str,
    id: &str,
    agent: &str,
    mcp_id: &str,
    enabled: bool,
    expected: Option<&str>,
) -> Result<(Value, workspace::Plan, BTreeMap<String, bool>)> {
    let view = workspace_view(store, registry, scope, id, agent)?;
    if expected.is_some_and(|s| view["snapshot"] != s) {
        return Err(Error::new(
            "mcp_install_stale",
            "Workspace, definitions or local configuration changed; refresh and preview again",
        ));
    }
    if view["scope"]["supported"] != true {
        return Err(Error::new(
            "workspace_mcp_unsupported",
            "Configure this agent's instance/profile MCP instead",
        ));
    }
    if view["files_intact"] != true {
        return Err(Error::new("workspace_modified","Generated workspace has external changes; files are preserved. Reconcile or regenerate it explicitly first"));
    }
    if uuid::Uuid::parse_str(mcp_id).is_err() {
        return Err(Error::new("mcp_scope_invalid", "MCP ID must be a UUID"));
    }
    if !view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"] == mcp_id)
    {
        return Err(Error::new(
            "not_found",
            "MCP definition or installation not found",
        ));
    }
    let mut selected = selection(store, id, agent)?;
    selected.insert(mcp_id.into(), enabled);
    let plan = workspace::build_mcp(store, registry, id, agent, &selected)?;
    let row = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == mcp_id)
        .unwrap();
    let key = if enabled {
        Profile::parse(&live(store, mcp_id)?.data)?.server_key
    } else {
        row["key"].as_str().unwrap_or("").into()
    };
    let entry = if enabled {
        let p = Profile::parse(&live(store, mcp_id)?.data)?;
        let m = mapping(store, mcp_id)?.filter(|m| !m.cleared);
        Some(install::redacted(
            &registry.get(agent)?.mcp_entry(&p, m.as_ref())?,
        ))
    } else {
        None
    };
    let digest = hash(&(
        scope,
        mcp_id,
        enabled,
        &view["snapshot"],
        &plan.public["plan_digest"],
    ))?;
    let layout = registry.get(agent)?.workspace_mcp_layout().unwrap();
    let response = json!({"id":mcp_id,"enabled":enabled,"key":key,"path":std::path::Path::new(plan.public["directory"].as_str().unwrap()).join(layout.relative_path),"entry":entry,"plan_digest":digest,"scope_id":scope,"new_workspace_directory":plan.public["directory"],"previous_workspace_directory":view["directory"],"workspace_plan_digest":plan.public["plan_digest"],"guidance":layout.guidance,"old_directory_preserved":true,"runtime_verified":false,"secrets_returned":false});
    Ok((response, plan, selected))
}
pub fn preview(
    store: &Store,
    registry: &Registry,
    scope: &str,
    mcp_id: &str,
    enabled: bool,
    snapshot: &str,
) -> Result<Value> {
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        return install::preview(store, registry, id, mcp_id, enabled, snapshot);
    }
    let _lock = workspace::lock(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let (v, _, _) = plan_workspace(
        store,
        registry,
        scope,
        id,
        agent.unwrap(),
        mcp_id,
        enabled,
        Some(snapshot),
    )?;
    tx.commit()?;
    Ok(v)
}
pub fn apply(
    store: &Store,
    registry: &Registry,
    scope: &str,
    mcp_id: &str,
    enabled: bool,
    digest: &str,
    confirmed: bool,
) -> Result<Value> {
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        return Ok(target_view(
            install::apply(store, registry, id, mcp_id, enabled, digest, confirmed)?,
            scope,
        ));
    }
    if !confirmed {
        return Err(Error::new(
            "confirmation_required",
            "Confirm the reviewed workspace configuration",
        ));
    }
    let agent = agent.unwrap();
    let _lock = workspace::lock(store)?;
    crate::markdown::refresh(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let (v, plan, selected) =
        plan_workspace(store, registry, scope, id, agent, mcp_id, enabled, None)?;
    if v["plan_digest"] != digest {
        return Err(Error::new(
            "mcp_install_stale",
            "Preview changed; refresh and review the new workspace directory",
        ));
    }
    store.set_metadata(
        &format!("workspace_mcp_selection:{id}:{agent}"),
        &serde_json::to_string(&selected)?,
    )?;
    workspace::publish_plan(store, id, agent, plan)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    let mut result = workspace_view(store, registry, scope, id, agent)?;
    result["new_workspace_directory"] = result["directory"].clone();
    Ok(result)
}
