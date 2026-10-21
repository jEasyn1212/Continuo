//! Identity installation views, sharing the native and immutable workspace writers.
use crate::{adapters::Registry, native, store::Store, workspace, Error, Result};
use serde_json::{json, Value};

fn split(scope: &str) -> Result<(&str, &str, Option<&str>)> {
    let parts: Vec<_> = scope.split(':').collect();
    match parts.as_slice() {
        ["target", id] if uuid::Uuid::parse_str(id).is_ok() => Ok(("target", id, None)),
        ["workspace", id, agent] if uuid::Uuid::parse_str(id).is_ok() => {
            Ok(("workspace", id, Some(agent)))
        }
        _ => Err(Error::new(
            "identity_scope_invalid",
            "Choose a listed instance or workspace",
        )),
    }
}
pub fn scopes(store: &Store, registry: &Registry) -> Result<Value> {
    let mut scopes = vec![];
    for item in native::list(store, registry)?["targets"]
        .as_array()
        .unwrap()
    {
        let t = &item["target"];
        scopes.push(json!({"id":format!("target:{}",t["id"].as_str().unwrap()),"kind":"target","name":t["label"],"agent":t["agent"],"profile":t["profile"],"target_id":t["id"],"available":item["available"]}));
    }
    for w in store.list(Some("workspace"), false)? {
        if w.conflicted {
            continue;
        }
        for a in registry.list() {
            if registry.get(a.id)?.workspace_layout().is_ok() {
                scopes.push(json!({"id":format!("workspace:{}:{}",w.id,a.id),"kind":"workspace","name":w.heads[0].name,"agent":a.id,"workspace_id":w.id,"available":true}));
            }
        }
    }
    Ok(json!({"scopes":scopes,"device_local":true,"current_session_verified":false}))
}
pub fn inspect(store: &Store, registry: &Registry, scope: &str) -> Result<Value> {
    let (kind, id, agent) = split(scope)?;
    let mut v = if kind == "target" {
        native::inspect(store, registry, id)?
    } else {
        let actual = workspace::identity_files(store, registry, id, agent.unwrap())?;
        let g = &actual["generation"];
        json!({"files":actual["files"],"source_id":actual["source_id"],"configured_source_id":actual["configured_source_id"],"workspace":actual["workspace"],"directory":g["directory"],"revision":g.get("digest").unwrap_or(&json!("none")),"source_changed":g["source_changed"],"file_state":if g.is_null(){"not_applied"}else if g["files_intact"]==true{"applied"}else{"modified"},"current_session_verified":false,"can_rollback":false})
    };
    v["scope"] = json!({"id":scope,"kind":kind,"agent":agent.map(str::to_owned).unwrap_or_else(||v["target"]["agent"].as_str().unwrap().into()),"name":if kind=="target"{&v["target"]["label"]}else{&v["workspace"]["name"]}});
    if kind == "workspace" {
        if let Some(id) = v["source_id"].as_str() {
            if let Ok(e) = store.get(id) {
                v["source"] = json!({"id":id,"kind":e.kind,"name":e.heads[0].name,"available":!e.conflicted && !e.heads[0].deleted});
            }
        }
    }
    Ok(v)
}
pub fn preview(
    store: &Store,
    registry: &Registry,
    scope: &str,
    source: Option<&str>,
) -> Result<Value> {
    let (kind, id, agent) = split(scope)?;
    let mut v = if kind == "target" {
        native::preview(
            store,
            registry,
            source.ok_or_else(|| {
                Error::new("identity_source_required", "Choose an identity or preset")
            })?,
            id,
        )?
    } else {
        // The workspace's portable source remains authoritative, independent of its agent.
        if source.is_some() {
            return Err(Error::new(
                "workspace_identity_source",
                "Edit the workspace composition to change its portable identity source",
            ));
        }
        let mut plan = workspace::preview(store, registry, id, agent.unwrap())?;
        let actual = workspace::identity_files(store, registry, id, agent.unwrap())?;
        let mut changes: Vec<_> = plan["identity_files"].as_array().unwrap().iter().map(|file| {
            let before = actual["files"].as_array().unwrap().iter().find(|old|old["relative_path"]==file["relative_path"]);
            json!({"path":file["path"],"relative_path":file["relative_path"],"before_path":before.map(|f|&f["path"]),"before":before.map(|f|&f["content"]),"after":file["content"],"purpose":file["purpose"]})
        }).collect();
        for old in actual["files"].as_array().unwrap() {
            if !plan["identity_files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["relative_path"] == old["relative_path"])
            {
                let rel = old["relative_path"].as_str().unwrap();
                changes.push(json!({"path":std::path::Path::new(plan["directory"].as_str().unwrap()).join(rel),"relative_path":rel,"before_path":old["path"],"before":old["content"],"after":null,"purpose":old["purpose"]}));
            }
        }
        plan["changes"] = json!(changes);
        plan["current_directory"] = actual["generation"]["directory"].clone();
        plan
    };
    v["scope_id"] = json!(scope);
    Ok(v)
}
pub fn apply(
    store: &Store,
    registry: &Registry,
    scope: &str,
    source: Option<&str>,
    digest: &str,
    confirmed: bool,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "native_confirmation_required",
            "Review generated file differences before applying",
        ));
    }
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        native::apply(
            store,
            registry,
            source.ok_or_else(|| {
                Error::new("identity_source_required", "Choose an identity or preset")
            })?,
            id,
            digest,
            true,
        )?;
    } else {
        if source.is_some() {
            return Err(Error::new(
                "workspace_identity_source",
                "Edit the workspace composition to change its portable identity source",
            ));
        }
        workspace::generate(store, registry, id, agent.unwrap(), digest)?;
    }
    inspect(store, registry, scope)
}

/// A complete, explicitly reviewed application; source content remains portable, mappings stay local.
pub fn bundle_preview(
    store: &Store,
    registry: &Registry,
    scope: &str,
    source: Option<&str>,
    include_mcp: bool,
) -> Result<Value> {
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        let mut p = native::bundle_preview(
            store,
            registry,
            source.ok_or_else(|| {
                Error::new("identity_source_required", "Choose an identity or preset")
            })?,
            id,
            include_mcp,
        )?;
        p["scope_id"] = json!(scope);
        return Ok(p);
    }
    if source.is_some() {
        return Err(Error::new(
            "workspace_identity_source",
            "Edit the workspace composition instead",
        ));
    }
    workspace_bundle(store, registry, id, agent.unwrap(), include_mcp).map(|(mut p, _, _)| {
        p["scope_id"] = json!(scope);
        p
    })
}
fn hash(v: &Value) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(serde_json::to_vec(v).unwrap()))
}
fn workspace_bundle(
    store: &Store,
    registry: &Registry,
    id: &str,
    agent: &str,
    include: bool,
) -> Result<(
    Value,
    Option<workspace::Plan>,
    std::collections::BTreeMap<String, bool>,
)> {
    let mut p = preview(store, registry, &format!("workspace:{id}:{agent}"), None)?;
    let ids: Vec<String> = serde_json::from_value(p["mcp_ids"].clone()).unwrap_or_default();
    let mut selected = crate::mcp::scope::selection(store, id, agent)?;
    let previous = store.metadata(&format!("workspace_bundle_mcp:{id}:{agent}"))?;
    let old: Vec<String> = previous
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let mut blockers = vec![];
    let mut plan = None;
    if include {
        for old in old.iter().filter(|old| !ids.contains(old)) {
            if selected.get(old) == Some(&true) {
                selected.remove(old);
            }
        }
        for id in &ids {
            selected.entry(id.clone()).or_insert(true);
        }
        match workspace::build_mcp(store, registry, id, agent, &selected) {
            Ok(b) => {
                let mut identity_changes = p["changes"].clone();
                for ch in identity_changes.as_array_mut().unwrap() {
                    if let Some(rel) = ch["relative_path"].as_str() {
                        ch["path"] = json!(std::path::Path::new(
                            b.public["directory"].as_str().unwrap()
                        )
                        .join(rel));
                    }
                }
                p = b.public.clone();
                p["changes"] = identity_changes;
                plan = Some(b);
            }
            Err(e) => blockers.push(json!({"kind":"mcp","code":e.code,"message":e.message})),
        }
    }
    p["mcp_plan"] = json!({"ids":ids,"selection":selected,"supported":registry.get(agent)?.workspace_mcp_layout().is_some()});
    p["ready"] = json!(blockers.is_empty());
    p["blockers"] = json!(blockers);
    p["include_mcp"] = json!(include);
    p["complete"] = json!(true);
    p["selection_revision"] = json!(hash(
        &json!({"previous":previous,"selected":crate::mcp::scope::selection(store,id,agent)?})
    ));
    p.as_object_mut().unwrap().remove("plan_digest");
    p["plan_digest"] = json!(hash(&p));
    Ok((p, plan, selected))
}
pub fn bundle_apply(
    store: &Store,
    registry: &Registry,
    scope: &str,
    source: Option<&str>,
    digest: &str,
    confirmed: bool,
    include_mcp: bool,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "native_confirmation_required",
            "Review the application first",
        ));
    }
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        native::bundle_apply(
            store,
            registry,
            source.ok_or_else(|| {
                Error::new("identity_source_required", "Choose an identity or preset")
            })?,
            id,
            digest,
            true,
            include_mcp,
        )?;
    } else {
        if source.is_some() {
            return Err(Error::new(
                "workspace_identity_source",
                "Edit the workspace composition instead",
            ));
        }
        if !include_mcp {
            let p = bundle_preview(store, registry, scope, None, false)?;
            if p["plan_digest"] != digest {
                return Err(Error::new(
                    "application_stale",
                    "Composition changed; preview again",
                ));
            }
            let old = preview(store, registry, scope, None)?;
            workspace::generate(
                store,
                registry,
                id,
                agent.unwrap(),
                old["plan_digest"].as_str().unwrap(),
            )?;
        } else {
            let _lock = workspace::lock(store)?;
            let tx = rusqlite::Transaction::new_unchecked(
                &store.conn,
                rusqlite::TransactionBehavior::Immediate,
            )?;
            let (p, plan, selected) = workspace_bundle(store, registry, id, agent.unwrap(), true)?;
            if p["plan_digest"] != digest {
                return Err(Error::new(
                    "application_stale",
                    "Composition or local selections changed; preview again",
                ));
            }
            if p["ready"] == false {
                return Err(Error::new(
                    "application_not_ready",
                    "Resolve application blockers first",
                )
                .details(p["blockers"].clone()));
            }
            store.set_metadata(
                &format!("workspace_mcp_selection:{id}:{}", agent.unwrap()),
                &serde_json::to_string(&selected)?,
            )?;
            store.set_metadata(
                &format!("workspace_bundle_mcp:{id}:{}", agent.unwrap()),
                &serde_json::to_string(&p["mcp_ids"])?,
            )?;
            workspace::publish_plan(store, id, agent.unwrap(), plan.unwrap())?;
            tx.commit()?;
            crate::markdown::flush_metadata(store)?;
        }
    }
    let mut result = inspect(store, registry, scope)?;
    result["application_complete"] = json!(true);
    result["mcp_included"] = json!(include_mcp);
    result["results"] = json!([{"kind":"identity","status":"applied"},{"kind":"references","status":"applied_on_demand"},{"kind":"skills","status":"applied"},{"kind":"mcp","status":if include_mcp{"applied_with_saved_selections"}else{"excluded"}}]);
    Ok(result)
}
