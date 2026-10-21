//! Native MCP installation: exact-entry ownership, device-only journals and reviewed CAS writes.
use super::{live, mapping, Profile};
use crate::{
    adapters::{AgentAdapter, Registry},
    native,
    store::Store,
    Error, Result,
};
use rusqlite::{Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::PathBuf};
use uuid::Uuid;
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct State {
    revision: String,
    entries: BTreeMap<String, Owned>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Owned {
    id: String,
    definition_revision: String,
    mapping_revision: Option<String>,
    enabled: bool,
    entry: Value,
    #[serde(default)]
    profile_digest: Option<String>,
    #[serde(default = "default_manual_disabled")]
    manual_disabled: bool,
}
fn default_manual_disabled() -> bool {
    true
}
#[derive(Serialize, Deserialize)]
struct Journal {
    target_id: String,
    path: PathBuf,
    before: Option<String>,
    after: String,
    previous: State,
    next: State,
}
fn key(id: &str) -> String {
    format!("mcp_install:{id}")
}
fn hash(value: &impl Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}
fn profile_digest(p: &Profile) -> Result<String> {
    hash(
        &json!({"key":p.server_key,"transport":p.transport,"endpoint":p.endpoint,"required_env":p.required_env,"credential_refs":p.credential_refs}),
    )
}
fn state(store: &Store, id: &str) -> Result<State> {
    Ok(store
        .metadata(&key(id))?
        .map(|v| serde_json::from_str(&v))
        .transpose()?
        .unwrap_or_else(|| State {
            revision: "none".into(),
            ..State::default()
        }))
}
pub(crate) fn target_in_use(store: &Store, id: &str) -> Result<bool> {
    Ok(!state(store, id)?.entries.is_empty())
}
fn journal_path(store: &Store) -> Result<PathBuf> {
    Ok(fs::canonicalize(&store.data_dir)?.join("mcp-install-journal.json"))
}
fn recover(store: &Store) -> Result<()> {
    let path = journal_path(store)?;
    let Some(text) = native::read(&path)? else {
        return Ok(());
    };
    let j: Journal = serde_json::from_str(&text)?;
    let current = native::read(&j.path)?;
    let selected = state(store, &j.target_id)?;
    if selected.revision == j.next.revision && current.as_deref() == Some(&j.after) {
        crate::markdown::flush_metadata(store)?;
        fs::remove_file(path)?;
        return Ok(());
    }
    if selected.revision != j.previous.revision
        || (current != j.before && current.as_deref() != Some(&j.after))
    {
        return Err(Error::new(
            "mcp_recovery_conflict",
            "Interrupted installation has external changes; original and staged files retained",
        ));
    }
    native::write(&j.path, &j.before)?;
    fs::remove_file(path)?;
    Ok(())
}
#[derive(Clone)]
struct Context<'a> {
    target: native::Target,
    adapter: &'a dyn AgentAdapter,
    path: PathBuf,
    text: Option<String>,
    native: BTreeMap<String, Value>,
    state: State,
}
fn context<'a>(store: &Store, registry: &'a Registry, id: &str) -> Result<Context<'a>> {
    let target = native::target(store, id)?;
    let adapter = registry.get(&target.agent)?;
    let layout = native::layout(adapter, &target)?;
    let path = adapter.mcp_config_path(&layout)?;
    let text = native::read(&path)?;
    let entries = adapter.mcp_entries(text.as_deref())?;
    Ok(Context {
        target,
        adapter,
        path,
        text,
        native: entries,
        state: state(store, id)?,
    })
}
pub(crate) fn redacted(entry: &Value) -> Value {
    // Unknown fields can carry credentials: emit only names and structure, never raw native strings.
    fn hide(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), hide(v))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(hide).collect()),
            Value::Bool(_) | Value::Null => v.clone(),
            _ => json!("[隐藏值]"),
        }
    }
    hide(entry)
}
pub(crate) fn transport(entry: &Value) -> &'static str {
    if let Some(kind) = entry.get("type").and_then(Value::as_str) {
        if kind == "sse" {
            return "sse";
        }
        if !["stdio", "http"].contains(&kind) {
            return "unknown";
        }
    }
    if entry.get("command").is_some() && entry.get("url").is_some() {
        return "unknown";
    }
    if entry.get("command").is_some() {
        "stdio"
    } else if entry.get("url").is_some() {
        "http"
    } else {
        "unknown"
    }
}
pub(crate) fn library(store: &Store) -> Result<Vec<Value>> {
    let mut rows = vec![];
    for view in store.list(Some("mcp"), false)? {
        if view.conflicted {
            continue;
        }
        let e = &view.heads[0];
        let p = Profile::parse(&e.data)?;
        let m = mapping(store, &view.id)?;
        rows.push(json!({"id":view.id,"name":e.name,"revision":e.revision,"profile":p,"mapping_revision":m.as_ref().map(|m|&m.revision),"mapping":m}));
    }
    Ok(rows)
}
pub fn inspect(store: &Store, registry: &Registry, id: &str) -> Result<Value> {
    let _lock = native::lock(store)?;
    if journal_path(store)?.exists() {
        return Err(Error::new(
            "mcp_recovery_required",
            "An interrupted MCP update requires recovery before inspection",
        ));
    }
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let c = context(store, registry, id)?;
    let defs = library(store)?;
    let mut rows = vec![];
    for (server_key, entry) in &c.native {
        let owned = c.state.entries.get(server_key);
        let unchanged = owned.is_some_and(|o| o.enabled && o.entry == *entry);
        rows.push(json!({"key":server_key,"id":owned.map(|o|&o.id),"name":owned.and_then(|o|defs.iter().find(|d|d["id"]==o.id)).map(|d|&d["name"]).unwrap_or(&json!(server_key)),"transport":transport(entry),"installed":true,"native_enabled":entry["enabled"]!=false,"managed":owned.is_some(),"bound":owned.is_some(),"modified":owned.is_some()&&!unchanged,"update_available":owned.is_some_and(|o|defs.iter().find(|d|d["id"]==o.id).is_some_and(|d|d["revision"]!=o.definition_revision||d["mapping_revision"]!=json!(o.mapping_revision))),"preview":redacted(entry)}));
    }
    for (server_key, owned) in &c.state.entries {
        if !c.native.contains_key(server_key) {
            rows.push(json!({"key":server_key,"id":owned.id,"name":defs.iter().find(|d|d["id"]==owned.id).map(|d|&d["name"]).unwrap_or(&json!(server_key)),"transport":transport(&owned.entry),"installed":false,"native_enabled":false,"managed":true,"bound":true,"modified":owned.enabled,"preview":redacted(&owned.entry)}));
        }
    }
    for d in &defs {
        if !c.state.entries.values().any(|o| o.id == d["id"]) {
            let p: Profile = serde_json::from_value(d["profile"].clone())?;
            let m = mapping(store, d["id"].as_str().unwrap())?.filter(|m| !m.cleared);
            let issue = super::issues(&p, m.as_ref());
            let adaptation = c.adapter.mcp_entry(&p, m.as_ref());
            rows.push(json!({"key":p.server_key,"id":d["id"],"name":d["name"],"transport":p.transport,"installed":false,"managed":true,"bound":false,"modified":false,"collision":c.native.contains_key(&p.server_key),"ready":issue.is_empty()&&adaptation.is_ok(),"issues":issue,"adaptation_error":adaptation.err(),"preview":d["profile"]}));
        }
    }
    let snapshot =
        hash(&json!({"target":c.target,"state":c.state,"native":c.text,"library":defs}))?;
    let out = json!({"target":c.target,"path":c.path,"revision":c.state.revision,"snapshot":snapshot,"entries":rows,"installed_count":c.native.len(),"managed_count":c.state.entries.len(),"reload":"new_session_or_restart_required","runtime_verified":false,"secrets_returned":false});
    tx.commit()?;
    Ok(out)
}
struct Plan {
    public: Value,
    journal: Journal,
}
fn plan(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    id: &str,
    enabled: bool,
) -> Result<Plan> {
    plan_context(store, id, enabled, context(store, registry, target_id)?)
}
fn plan_context(store: &Store, id: &str, enabled: bool, c: Context<'_>) -> Result<Plan> {
    let target_id = c.target.id.clone();
    let mut text = c.text.clone();
    let mut next = c.state.clone();
    let old = next
        .entries
        .iter()
        .find(|(_, o)| o.id == id)
        .map(|(k, o)| (k.clone(), o.clone()));
    if let Some((key, owned)) = &old {
        let actual = c.native.get(key);
        if (owned.enabled && actual != Some(&owned.entry)) || (!owned.enabled && actual.is_some()) {
            return Err(Error::new("mcp_native_modified","This managed entry was changed outside Continuo; inspect and restore it before updating"));
        }
    }
    let (server_key, entry, definition_revision, mapping_revision, portable_digest) = if enabled {
        let e = live(store, id)?;
        let p = Profile::parse(&e.data)?;
        let m = mapping(store, id)?.filter(|m| !m.cleared);
        let reuse_native = old.as_ref().is_some_and(|(_, o)| {
            (o.profile_digest.as_ref() == profile_digest(&p).ok().as_ref()
                || (o.profile_digest.is_none() && o.definition_revision == e.revision))
                && o.mapping_revision == m.as_ref().map(|m| m.revision.clone())
        });
        let checks: Vec<_> = super::issues(&p, m.as_ref())
            .into_iter()
            .filter(|i| !reuse_native || i["code"] != "native_snapshot_mapping")
            .collect();
        if !checks.is_empty() {
            return Err(Error::new(
                "mcp_not_ready",
                "Repair the definition and local mapping before installation",
            )
            .details(json!({"issues":checks})));
        }
        let mut entry = if reuse_native {
            old.as_ref().unwrap().1.entry.clone()
        } else {
            c.adapter.mcp_entry(&p, m.as_ref())?
        };
        if entry["enabled"] == false {
            entry["enabled"] = json!(true);
        }
        if c.native.contains_key(&p.server_key)
            && old.as_ref().map(|(k, _)| k.as_str()) != Some(p.server_key.as_str())
        {
            return Err(Error::new("mcp_name_conflict","An existing native entry uses this server key; it will not be overwritten or silently adopted"));
        }
        (
            p.server_key.clone(),
            entry,
            e.revision,
            m.map(|m| m.revision),
            Some(profile_digest(&p)?),
        )
    } else {
        let (key, o) = old.clone().ok_or_else(|| {
            Error::new(
                "mcp_not_managed",
                "Only entries installed by Continuo can be disabled here",
            )
        })?;
        (
            key,
            o.entry,
            o.definition_revision,
            o.mapping_revision,
            o.profile_digest,
        )
    };
    if let Some((oldkey, _)) = &old {
        if oldkey != &server_key {
            text = Some(c.adapter.merge_mcp_entry(text.as_deref(), oldkey, None)?);
            next.entries.remove(oldkey);
        }
    }
    let after =
        c.adapter
            .merge_mcp_entry(text.as_deref(), &server_key, enabled.then_some(&entry))?;
    let entry = if enabled {
        c.adapter
            .mcp_entries(Some(&after))?
            .remove(&server_key)
            .ok_or_else(|| Error::new("mcp_native_invalid", "Generated entry missing"))?
    } else {
        entry
    };
    next.entries.insert(
        server_key.clone(),
        Owned {
            id: id.into(),
            definition_revision: definition_revision.clone(),
            mapping_revision: mapping_revision.clone(),
            enabled,
            entry: entry.clone(),
            profile_digest: portable_digest,
            manual_disabled: !enabled,
        },
    );
    let mut public = json!({"target":c.target,"id":id,"enabled":enabled,"key":server_key,"path":c.path,"definition_revision":definition_revision,"mapping_revision":mapping_revision,"expected_revision":c.state.revision,"native_digest":hash(&c.text)?,"snapshot":hash(&json!({"target":c.target,"state":c.state,"native":c.text,"library":library(store)?}))?,"entry":redacted(&entry),"reload":"new_session_or_restart_required","agent_started":false,"permissions_granted":false});
    let previous = old.as_ref().map(|(_, o)| &o.entry);
    let fields: std::collections::BTreeSet<_> = entry
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .chain(
            previous
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|m| m.keys()),
        )
        .collect();
    let changes:Vec<_> = fields.into_iter().filter_map(|field| {
        let before=previous.and_then(|v|v.get(field));let after=enabled.then(||entry.get(field)).flatten();
        if before==after {None} else {Some(json!({"field":field,"change":if before.is_none(){"added"}else if after.is_none(){"removed"}else{"changed"}}))}
    }).collect();
    public["changed_fields"] = json!(changes);
    public["plan_digest"] = json!(hash(&public)?);
    // Digest excludes new random revision, but includes the exact file bytes, target binding and source revisions.
    next.revision = Uuid::new_v4().to_string();
    Ok(Plan {
        public,
        journal: Journal {
            target_id: target_id.clone(),
            path: c.path,
            before: c.text,
            after,
            previous: c.state,
            next,
        },
    })
}
pub fn preview(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    id: &str,
    enabled: bool,
    snapshot: &str,
) -> Result<Value> {
    let _lock = native::lock(store)?;
    if journal_path(store)?.exists() {
        return Err(Error::new(
            "mcp_recovery_required",
            "Recover the interrupted MCP installation first",
        ));
    }
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let out = plan(store, registry, target_id, id, enabled)?.public;
    if out["snapshot"] != snapshot {
        return Err(Error::new(
            "mcp_install_changed",
            "Native files, library or target changed; refresh installation state",
        ));
    }
    tx.commit()?;
    Ok(out)
}
pub fn apply(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    id: &str,
    enabled: bool,
    digest: &str,
    confirmed: bool,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "mcp_confirmation_required",
            "Confirm the reviewed installation plan",
        ));
    }
    let _lock = native::lock(store)?;
    native::recover(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let p = plan(store, registry, target_id, id, enabled)?;
    if p.public["plan_digest"] != digest {
        return Err(Error::new(
            "mcp_install_changed",
            "The reviewed native installation plan changed",
        ));
    }
    if native::read(&p.journal.path)? != p.journal.before {
        return Err(Error::new(
            "mcp_install_changed",
            "Native configuration changed",
        ));
    }
    let path = journal_path(store)?;
    let journal_text = serde_json::to_string(&p.journal)?;
    if journal_text.len() > 1024 * 1024 {
        return Err(Error::new(
            "mcp_native_too_large",
            "Native configuration exceeds the recoverable installation size limit",
        ));
    }
    native::write(&path, &Some(journal_text))?;
    native::write(&p.journal.path, &Some(p.journal.after.clone()))?;
    if native::read(&p.journal.path)?.as_deref() != Some(&p.journal.after) {
        return Err(Error::new(
            "mcp_native_modified",
            "Native file changed while installing; recovery retained",
        ));
    }
    let backup = fs::canonicalize(&store.data_dir)?
        .join("mcp-install-backups")
        .join(format!("{}.json", p.journal.next.revision));
    native::write(&backup, &Some(serde_json::to_string(&p.journal)?))?;
    store.set_metadata(&key(target_id), &serde_json::to_string(&p.journal.next)?)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    fs::remove_file(path)?;
    drop(_lock);
    inspect(store, registry, target_id)
}

pub fn recover_installation(store: &Store) -> Result<Value> {
    let _lock = native::lock(store)?;
    native::recover(store)?;
    recover(store)?;
    Ok(json!({"recovered":true,"agent_started":false}))
}
pub fn forget(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    id: &str,
    expected: &str,
) -> Result<Value> {
    let _lock = native::lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let c = context(store, registry, target_id)?;
    let mut next = c.state;
    if next.revision != expected {
        return Err(Error::new(
            "mcp_install_changed",
            "Management state changed",
        ));
    }
    let keys: Vec<_> = next
        .entries
        .iter()
        .filter(|(_, o)| o.id == id)
        .map(|(k, _)| k.clone())
        .collect();
    if keys.is_empty() {
        return Err(Error::new(
            "mcp_not_managed",
            "No management binding for this record",
        ));
    }
    // Explicitly detach ownership only. Native entries, including external edits, remain untouched.
    for k in keys {
        next.entries.remove(&k);
    }
    next.revision = Uuid::new_v4().to_string();
    store.set_metadata(&key(target_id), &serde_json::to_string(&next)?)?;
    tx.commit()?;
    drop(_lock);
    inspect(store, registry, target_id)
}
struct ImportPlan {
    public: Value,
    profile: Profile,
    mapping: super::Mapping,
    entry: Value,
}
fn import_plan(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    server_key: &str,
) -> Result<ImportPlan> {
    let c = context(store, registry, target_id)?;
    if c.state.entries.contains_key(server_key) {
        return Err(Error::new(
            "mcp_already_managed",
            "This native entry already has a management binding",
        ));
    }
    let entry = c
        .native
        .get(server_key)
        .cloned()
        .ok_or_else(|| Error::new("mcp_native_missing", "Native entry no longer exists"))?;
    let mut profile = Profile {
        server_key: server_key.into(),
        transport: transport(&entry).into(),
        ..Profile::default()
    };
    let mut map = super::Mapping::default();
    if profile.transport == "stdio" {
        let command = entry["command"].as_str().ok_or_else(|| {
            Error::new("mcp_import_unsupported", "Native command must be a string")
        })?;
        profile.command_hint = std::path::Path::new(command)
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .into();
        // Relative commands are resolved without executing them. No argv/env values become portable data.
        let executable = if std::path::Path::new(command).is_absolute() {
            Some(PathBuf::from(command))
        } else {
            std::env::var_os("PATH").and_then(|path| {
                std::env::split_paths(&path)
                    .map(|p| p.join(command))
                    .find(|p| p.is_file())
            })
        }
        .ok_or_else(|| {
            Error::new(
                "mcp_import_unsupported",
                "Command not found on this execution host; create its local mapping manually",
            )
        })?;
        map.executable = executable.to_string_lossy().into();
        if entry
            .get("args")
            .is_some_and(|v| !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
        {
            return Err(Error::new(
                "mcp_import_unsupported",
                "Native args must be strings",
            ));
        }
    } else if profile.transport == "http" {
        profile.endpoint = entry["url"].as_str().map(str::to_string);
    } else {
        return Err(Error::new(
            "mcp_import_unsupported",
            "Only stdio and HTTP entries can be imported",
        ));
    }
    // Credential values stay in the original entry and local backup. Never infer secrets from names.
    Profile::parse(&serde_json::to_value(&profile)?)?;
    map.validate(&profile.transport)?;
    map.native_snapshot = true;
    let mut public = json!({"target_id":target_id,"key":server_key,"profile":profile,"native_preview":redacted(&entry),"original_preserved":true,"credentials_copied_to_library":false,"runtime_summary":{"executable":map.executable,"argument_count":entry["args"].as_array().map(Vec::len).unwrap_or(0),"parameters_hidden":true},"native_digest":hash(&c.text)?,"target_revision":c.target.revision,"state_revision":c.state.revision});
    public["plan_digest"] = json!(hash(&public)?);
    Ok(ImportPlan {
        public,
        profile,
        mapping: map,
        entry,
    })
}
pub fn import_preview(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    server_key: &str,
) -> Result<Value> {
    let _lock = native::lock(store)?;
    if journal_path(store)?.exists() {
        return Err(Error::new(
            "mcp_recovery_required",
            "Recover interrupted installation first",
        ));
    }
    Ok(import_plan(store, registry, target_id, server_key)?.public)
}
pub fn import(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    server_key: &str,
    digest: &str,
    name: &str,
    confirmed: bool,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "mcp_confirmation_required",
            "Confirm importing and adopting this exact native connection",
        ));
    }
    let _lock = native::lock(store)?;
    recover(store)?;
    let p = import_plan(store, registry, target_id, server_key)?;
    if p.public["plan_digest"] != digest {
        return Err(Error::new(
            "mcp_install_changed",
            "Native configuration or target changed",
        ));
    }
    let e = store.create("mcp", name, serde_json::to_value(&p.profile)?)?;
    let mut mapping = p.mapping.clone();
    mapping.revision = Uuid::new_v4().to_string();
    store.set_metadata(&super::key(&e.id), &serde_json::to_string(&mapping)?)?;
    // No native file is written during adoption. Backup before persisting ownership.
    let c = context(store, registry, target_id)?;
    if c.native.get(server_key) != Some(&p.entry) || hash(&c.text)? != p.public["native_digest"] {
        return Err(Error::new(
            "mcp_install_changed",
            "Native entry changed during import; library copy retained",
        )
        .details(json!({"id":e.id})));
    }
    let mut next = c.state.clone();
    next.revision = Uuid::new_v4().to_string();
    next.entries.insert(
        server_key.into(),
        Owned {
            id: e.id.clone(),
            definition_revision: e.heads[0].revision.clone(),
            mapping_revision: Some(mapping.revision.clone()),
            enabled: true,
            entry: p.entry,
            profile_digest: Some(profile_digest(&p.profile)?),
            manual_disabled: false,
        },
    );
    let backup = fs::canonicalize(&store.data_dir)?
        .join("mcp-install-backups")
        .join(format!("{}.json", next.revision));
    native::write(
        &backup,
        &Some(serde_json::to_string(
            &json!({"target_id":target_id,"path":c.path,"original":c.text,"state":next}),
        )?),
    )?;
    store.set_metadata(&key(target_id), &serde_json::to_string(&next)?)?;
    drop(_lock);
    let mut out = inspect(store, registry, target_id)?;
    out["imported_id"] = json!(e.id);
    Ok(out)
}

/// Private batch material is consumed only by the shared native journal. Public entries are redacted.
pub(crate) struct Bundle {
    pub public: Value,
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
    pub metadata_key: String,
    pub metadata_before: Option<String>,
    pub metadata_after: Option<String>,
}
pub(crate) fn bundle(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    ids: &[String],
    previous_ids: &[String],
) -> Result<Bundle> {
    if journal_path(store)?.exists() {
        return Err(Error::new(
            "mcp_recovery_required",
            "Recover the interrupted MCP update first",
        ));
    }
    let first = context(store, registry, target_id)?;
    let path = first.path.clone();
    let before = first.text.clone();
    let previous_metadata = store.metadata(&key(target_id))?;
    let mut current = first;
    let mut steps = vec![];
    let requests = previous_ids
        .iter()
        .filter(|id| !ids.contains(id))
        .map(|id| (id, false))
        .chain(ids.iter().map(|id| (id, true)));
    for (id, enabled) in requests {
        let old = current.state.entries.values().find(|e| e.id == *id);
        if !enabled && old.is_none_or(|e| !e.enabled) {
            continue;
        }
        if enabled && old.is_some_and(|e| !e.enabled && e.manual_disabled) {
            steps.push(json!({"id":id,"action":"kept_disabled","ready":true}));
            continue;
        }
        let mut next = match plan_context(store, id, enabled, current.clone()) {
            Ok(p) => p,
            Err(e) => {
                steps.push(json!({"id":id,"ready":false,"error":e}));
                continue;
            }
        };
        let unchanged = next.journal.before.as_deref() == Some(next.journal.after.as_str());
        steps.push(json!({"id":id,"action":if unchanged{"unchanged"}else if enabled{"enable_or_update"}else{"disable"},"plan":next.public,"ready":true}));
        if let Some(owned) = next.journal.next.entries.values_mut().find(|e| e.id == *id) {
            owned.manual_disabled = false;
        }
        next.journal.next.revision = if next.journal.next.entries == next.journal.previous.entries
            && unchanged
        {
            next.journal.previous.revision.clone()
        } else {
            hash(
                &json!({"before":next.journal.previous,"after":next.journal.after,"entries":next.journal.next.entries}),
            )?
        };
        let a = registry.get(&next.public["target"]["agent"].as_str().unwrap())?;
        current = Context {
            target: serde_json::from_value(next.public["target"].clone())?,
            adapter: a,
            path: next.journal.path,
            text: Some(next.journal.after.clone()),
            native: a.mcp_entries(Some(&next.journal.after))?,
            state: next.journal.next,
        };
    }
    let metadata_after = if steps.iter().any(|s| s["plan"].is_object()) {
        Some(serde_json::to_string(&current.state)?)
    } else {
        previous_metadata.clone()
    };
    Ok(Bundle {
        public: json!({"ready":steps.iter().all(|s|s["ready"]==true),"steps":steps,"path":path,"snapshot":hash(&json!({"text":before,"state":previous_metadata,"target":current.target}))?}),
        path,
        before,
        after: current.text,
        metadata_key: key(target_id),
        metadata_before: previous_metadata,
        metadata_after,
    })
}
