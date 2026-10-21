//! Device-local Skill visibility. Ownership is proved by application manifests, never names.
use crate::{
    adapters::{AgentAdapter, Registry},
    capability, composition,
    model::Event,
    native, skill,
    store::Store,
    workspace, Error, Result,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
fn hash(v: &Value) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(v)?)))
}
fn invalid(message: &str) -> Error {
    Error::new("skill_scope_invalid", message)
}
fn split(scope: &str) -> Result<(&str, &str, Option<&str>)> {
    let parts: Vec<_> = scope.split(':').collect();
    match parts.as_slice() {
        ["target", id] if uuid::Uuid::parse_str(id).is_ok() => Ok(("target", id, None)),
        ["workspace", id, agent] if uuid::Uuid::parse_str(id).is_ok() => {
            Ok(("workspace", id, Some(agent)))
        }
        _ => Err(invalid("Choose a listed native target or workspace")),
    }
}
pub(crate) fn workspace_selection(
    store: &Store,
    id: &str,
    agent: &str,
) -> Result<BTreeMap<String, bool>> {
    Ok(store
        .metadata(&format!("workspace_skill_selection:{id}:{agent}"))?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}
pub(crate) fn selected(
    store: &Store,
    adapter: &dyn AgentAdapter,
    original: Vec<Event>,
    selection: &BTreeMap<String, bool>,
) -> Result<Vec<Event>> {
    let mut all: BTreeMap<_, _> = original
        .into_iter()
        .map(|e| (e.entity_id.clone(), e))
        .collect();
    for (id, enabled) in selection {
        if *enabled {
            let e = composition::live(store, id, "capability")?;
            let p = capability::Profile::parse(&e.data)?;
            if p.package.is_none() {
                return Err(invalid("Only complete Skill packages can be enabled here"));
            }
            all.insert(id.clone(), e);
        } else {
            all.remove(id);
        }
    }
    let ids: Vec<_> = all.keys().cloned().collect();
    let prepared = capability::prepare_inner(store, &ids, adapter)?;
    // Dependencies are included by the shared graph resolver; a disabled dependency blocks the change.
    for a in prepared["applications"]
        .as_array()
        .ok_or_else(|| invalid("Invalid capability graph"))?
    {
        let id = a["id"]
            .as_str()
            .ok_or_else(|| invalid("Missing dependency"))?;
        if selection.get(id) == Some(&false) {
            return Err(Error::new(
                "skill_dependency_enabled",
                "Another enabled Skill requires this Skill; disable the dependent first",
            ));
        }
        all.entry(id.into())
            .or_insert(composition::live(store, id, "capability")?);
    }
    Ok(all.into_values().collect())
}
pub fn scopes(store: &Store, registry: &Registry) -> Result<Value> {
    let native = native::list(store, registry)?;
    let mut scopes = vec![];
    for t in native["targets"].as_array().unwrap() {
        scopes.push(json!({"id":format!("target:{}",t["target"]["id"].as_str().unwrap()),"kind":"target","name":t["target"]["label"],"agent":t["target"]["agent"],"profile":t["target"]["profile"],"directory":t["layout"]["skills_path"],"available":t["available"],"target_id":t["target"]["id"]}));
    }
    for e in store.list(Some("workspace"), false)? {
        if e.conflicted {
            continue;
        }
        let event = &e.heads[0];
        let i = workspace::inspect(store, &e.id)?;
        for a in registry.list() {
            let g = &i["generations"][a.id];
            scopes.push(json!({"id":format!("workspace:{}:{}",e.id,a.id),"kind":"workspace","name":event.name,"agent":a.id,"directory":g["directory"],"generated":!g.is_null(),"available":true,"workspace_id":e.id}));
        }
    }
    Ok(json!({"scopes":scopes,"device_local":true,"runtime_verified":false}))
}
struct Context {
    scope: Value,
    roots: Vec<(PathBuf, String, bool)>,
    owned: BTreeMap<PathBuf, Option<String>>,
    bindings: BTreeMap<String, PathBuf>,
    selection: BTreeMap<String, bool>,
    disabled: BTreeSet<PathBuf>,
    settings_issue: Option<String>,
}
fn context(store: &Store, registry: &Registry, scope: &str) -> Result<Context> {
    let (kind, id, agent) = split(scope)?;
    if kind == "target" {
        let v = native::skill_state(store, registry, id)?;
        let layout: crate::adapters::NativeLayout = serde_json::from_value(v["layout"].clone())?;
        let a = registry.get(v["target"]["agent"].as_str().unwrap())?;
        let mut roots = vec![(layout.skills_path.clone(), "实例 / profile".into(), true)];
        roots.extend(
            a.additional_skill_roots(&layout)
                .into_iter()
                .map(|p| (p, "共享 / 系统目录".into(), false)),
        );
        let owned: BTreeMap<PathBuf, Option<String>> = v["owned"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    PathBuf::from(c["path"].as_str().unwrap()),
                    c["target"].as_str().map(str::to_string),
                )
            })
            .collect();
        for path in owned.keys() {
            if let Some(parent) = path.parent() {
                if !roots.iter().any(|(p, _, _)| p == parent) {
                    roots.push((parent.into(), "已管理的兼容目录".into(), false));
                }
            }
        }
        let bindings = serde_json::from_value(v["bindings"].clone())?;
        let (disabled, settings_issue) = match a.disabled_skill_paths(&layout) {
            Ok(d) => (d, None),
            Err(e) => (BTreeSet::new(), Some(e.code)),
        };
        Ok(Context {
            bindings,
            disabled,
            settings_issue,
            scope: json!({"id":scope,"kind":kind,"name":v["target"]["label"],"agent":v["target"]["agent"],"profile":v["target"]["profile"],"directory":layout.skills_path,"revision":v["revision"],"target_revision":v["target"]["revision"],"reload":"new_session_or_restart_required"}),
            roots,
            owned,
            selection: serde_json::from_value(
                v["selection"]
                    .as_object()
                    .map(|_| v["selection"].clone())
                    .unwrap_or(json!({})),
            )?,
        })
    } else {
        let agent = agent.unwrap();
        let a = registry.get(agent)?;
        let i = workspace::inspect(store, id)?;
        let g = &i["generations"][agent];
        let dir = g["directory"].as_str().map(PathBuf::from);
        let skill_rel = a.workspace_layout()?.skills_directory;
        let owned: BTreeMap<PathBuf, Option<String>> = g["links"]
            .as_array()
            .map(|links| {
                links
                    .iter()
                    .filter_map(|l| {
                        let rel = l["path"].as_str()?;
                        if !rel.starts_with(&format!("{skill_rel}/")) {
                            return None;
                        }
                        Some((
                            dir.as_ref()?.join(rel),
                            l["target"].as_str().map(str::to_string),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let roots = dir
            .as_ref()
            .map(|d| vec![(d.join(skill_rel), "工作区".into(), true)])
            .unwrap_or_default();
        let selection = workspace_selection(store, id, agent)?;
        let mut bindings = BTreeMap::new();
        if let Some(versions) = g["versions"].as_array() {
            for v in versions {
                if v["id"]
                    .as_str()
                    .is_some_and(|id| selection.get(id) == Some(&false))
                {
                    continue;
                }
                let (Some(entity), Some(revision)) = (v["id"].as_str(), v["revision"].as_str())
                else {
                    continue;
                };
                if let Ok(event) = store.history_version(entity, revision) {
                    if event.kind == "capability" {
                        if let Some(package) = capability::Profile::parse(&event.data)?.package {
                            let expected = fs::canonicalize(&store.data_dir)?
                                .join(".continuo/skill-packages")
                                .join(package.digest)
                                .join(package.name);
                            if let Some((path, _)) = owned
                                .iter()
                                .find(|(_, target)| target.as_deref() == expected.to_str())
                            {
                                bindings.insert(entity.into(), path.clone());
                            }
                        }
                    }
                }
            }
        }
        Ok(Context {
            bindings,
            disabled: BTreeSet::new(),
            settings_issue: None,
            scope: json!({"id":scope,"kind":kind,"name":i["workspace"]["name"],"agent":agent,"directory":dir,"skills_directory":skill_rel,"revision":g["digest"],"workspace_revision":i["workspace"]["revision"],"source_changed":g["source_changed"],"intact":g["files_intact"],"reload":"open_new_workspace_directory"}),
            roots,
            owned,
            selection,
        })
    }
}
fn document(path: &Path) -> Result<String> {
    use std::io::Read;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.len() > 65536 {
        return Err(invalid("Expected a regular SKILL.md up to 64 KiB"));
    }
    let mut bytes = vec![];
    file.take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return Err(invalid("SKILL.md grew beyond the preview limit"));
    }
    String::from_utf8(bytes).map_err(|_| invalid("SKILL.md must be UTF-8"))
}

fn fields(text: &str) -> Option<(String, String)> {
    let text = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let end = text.find("\n---")?;
    let v: Value = serde_yaml::from_str(&text[..end]).ok()?;
    Some((
        v["name"].as_str()?.to_string(),
        v["description"].as_str().unwrap_or("").to_string(),
    ))
}
fn scan(
    root: &Path,
    origin: &str,
    recursive: bool,
    rows: &mut Vec<Value>,
    issues: &mut Vec<Value>,
    budget: &mut usize,
) -> Result<()> {
    if *budget == 0 {
        issues.push(json!({"path":root,"code":"scan_limit"}));
        return Ok(());
    }
    let read = match fs::read_dir(root) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            issues.push(json!({"path":root,"code":"directory_unreadable"}));
            return Ok(());
        }
    };
    let mut entries = vec![];
    for e in read {
        if entries.len() >= 512 {
            issues.push(json!({"path":root,"code":"scan_limit"}));
            break;
        }
        if let Ok(e) = e {
            entries.push(e.path());
        }
    }
    entries.sort();
    for path in entries {
        if *budget == 0 {
            issues.push(json!({"path":root,"code":"scan_limit"}));
            break;
        }
        *budget -= 1;
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_dir() && !meta.file_type().is_symlink() {
            continue;
        }
        let skill_path = path.join("SKILL.md");
        let filemeta = fs::symlink_metadata(&skill_path);
        match filemeta {
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => match document(&skill_path) {
                Ok(text) => {
                    if let Some((skill_name, description)) = fields(&text) {
                        rows.push(json!({"key":format!("path:{}",hash(&json!(path))?),"name":skill_name,"description":description,"path":path,"origin":origin,"state":"available","managed":false,"toggle_allowed":false,"document_hash":format!("{:x}",Sha256::digest(text.as_bytes())),"link":fs::read_link(&path).ok()}));
                    } else {
                        issues.push(json!({"path":skill_path,"code":"invalid_skill_metadata"}));
                    }
                }
                Err(_) => issues.push(json!({"path":skill_path,"code":"skill_unreadable"})),
            },
            _ if meta.is_dir() && recursive => scan(&path, origin, false, rows, issues, budget)?,
            _ if meta.file_type().is_symlink() => {
                issues.push(json!({"path":path,"code":"broken_or_invalid_skill_link"}))
            }
            _ => {}
        }
    }
    Ok(())
}
pub fn inspect(
    store: &Store,
    registry: &Registry,
    scope: &str,
    inherited: Option<&str>,
) -> Result<Value> {
    let mut c = context(store, registry, scope)?;
    let mut issues = vec![];
    let mut inherited_owned = BTreeMap::new();
    if let Some(id) = inherited {
        if c.scope["kind"] != "workspace" {
            return Err(invalid("Inheritance is only available for a workspace"));
        }
        let parent = context(store, registry, &format!("target:{id}"))?;
        if parent.scope["agent"] != c.scope["agent"] {
            return Err(invalid("Choose an instance of the same agent"));
        }
        inherited_owned = parent.owned;
        c.disabled.extend(parent.disabled);
        if let Some(code) = parent.settings_issue {
            issues.push(json!({"path":parent.scope["directory"],"code":code}));
        }
        c.roots.extend(
            parent
                .roots
                .into_iter()
                .map(|(p, _, _)| (p, "继承实例 / profile".into(), false)),
        );
    }
    if let Some(code) = &c.settings_issue {
        issues.push(json!({"path":c.scope["directory"],"code":code}));
    }
    let mut scanned = vec![];
    let mut seen = BTreeSet::new();
    let mut budget = 2048;
    for (p, origin, _) in &c.roots {
        if seen.insert(p.clone()) {
            scan(
                p,
                origin,
                registry
                    .get(c.scope["agent"].as_str().unwrap())?
                    .nested_skill_directories(),
                &mut scanned,
                &mut issues,
                &mut budget,
            )?;
        }
    }
    for row in &mut scanned {
        let path = PathBuf::from(row["path"].as_str().unwrap());
        if inherited_owned
            .get(&path)
            .and_then(|t| t.as_ref())
            .is_some_and(|t| row["link"] == *t)
        {
            row["managed"] = json!(true);
            row["inherited_scope"] = json!(format!("target:{}", inherited.unwrap()));
        }
        row["native_disabled"] =
            json!(c.disabled.contains(&path) || c.disabled.contains(&path.join("SKILL.md")));
    }
    let primary = c
        .roots
        .first()
        .filter(|(_, _, write)| *write)
        .map(|(p, _, _)| p.clone());
    let mut rows = vec![];
    for e in store.list(Some("capability"), false)? {
        if e.conflicted {
            continue;
        }
        let head = &e.heads[0];
        let p = capability::Profile::parse(&head.data)?;
        let Some(package) = p.package else {
            continue;
        };
        let path = c
            .bindings
            .get(&e.id)
            .cloned()
            .or_else(|| primary.as_ref().map(|p| p.join(&package.name)));
        let ownership = path.as_ref().and_then(|p| c.owned.get(p)).filter(|target| {
            c.bindings.get(&e.id) == path.as_ref()
                || (target.is_none() && c.selection.get(&e.id) == Some(&false))
        });
        let found = path
            .as_ref()
            .and_then(|p| scanned.iter().position(|r| r["path"] == json!(p)));
        let owned_available = ownership
            .and_then(|v| v.as_ref())
            .is_some_and(|target| found.is_some_and(|n| scanned[n]["link"] == *target));
        let current_link = path
            .as_ref()
            .and_then(|p| fs::read_link(p).ok())
            .map(|p| p.to_string_lossy().into_owned());
        let exists = path
            .as_ref()
            .is_some_and(|p| fs::symlink_metadata(p).is_ok());
        let modified = ownership.is_some_and(|o| *o != current_link)
            || (ownership.is_some_and(|o| o.is_none()) && exists);
        let collision = exists && !owned_available;
        if owned_available {
            scanned.remove(found.unwrap());
        }
        let native_disabled = path
            .as_ref()
            .is_some_and(|p| c.disabled.contains(p) || c.disabled.contains(&p.join("SKILL.md")));
        let configured_disabled = c.selection.get(&e.id) == Some(&false);
        let expected_package = fs::canonicalize(&store.data_dir)?
            .join(".continuo/skill-packages")
            .join(&package.digest)
            .join(&package.name);
        let update_available = owned_available
            && ownership
                .and_then(|v| v.as_ref())
                .is_some_and(|v| Path::new(v) != expected_package);
        let state = if modified {
            "modified"
        } else if owned_available {
            "available"
        } else if collision {
            "collision"
        } else {
            "disabled"
        };
        rows.push(json!({"key":format!("library:{}",e.id),"id":e.id,"revision":head.revision,"name":package.name,"description":package.description,"tags":p.tags,"digest":package.digest,"update_available":update_available,"source":p.skill_source,"path":path,"origin":if c.scope["kind"]=="workspace"{"工作区"}else{"实例 / profile"},"state":state,"managed":ownership.is_some()||c.selection.contains_key(&e.id),"in_library":true,"native_disabled":native_disabled,"toggle_allowed":!native_disabled&&c.settings_issue.is_none()&&!modified&&!collision&&(p.agent_targets.is_empty()||p.agent_targets.iter().any(|a|json!(a)==c.scope["agent"])),"explicitly_disabled":configured_disabled,"installed_target":ownership.and_then(|v|v.as_ref())}));
    }
    rows.extend(scanned);
    rows.sort_by(|a, b| {
        a["name"]
            .as_str()
            .cmp(&b["name"].as_str())
            .then(a["key"].as_str().cmp(&b["key"].as_str()))
    });
    let mut result = json!({"scope":c.scope,"rows":rows,"issues":issues,"selection":c.selection,"directories":c.roots.iter().map(|(p,o,w)|json!({"path":p,"origin":o,"writable":w})).collect::<Vec<_>>(),"inherited_target_id":inherited,"runtime_verified":false,"coverage":"Registered local directories only; plugins, account skills and runtime caches are not enumerated"});
    result["snapshot"] = json!(hash(&result)?);
    if inherited.is_some() {
        result["mutation_snapshot"] = inspect(store, registry, scope, None)?["snapshot"].clone();
    }
    Ok(result)
}
pub(crate) fn check(
    store: &Store,
    registry: &Registry,
    scope: &str,
    expected: &str,
    id: &str,
    revision: &str,
) -> Result<()> {
    let i = inspect(store, registry, scope, None)?;
    if i["snapshot"] != expected {
        return Err(Error::new(
            "skill_scope_changed",
            "Skill scope changed; refresh before applying",
        ));
    }
    let row = i["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .ok_or_else(|| invalid("Skill is not in this scope preview"))?;
    if row["revision"] != revision {
        return Err(Error::new(
            "revision_conflict",
            "Skill changed; inspect again",
        ));
    }
    if row["toggle_allowed"] != true {
        return Err(Error::new(
            "skill_scope_collision",
            "This location is unmanaged or externally modified; preserve it before enabling",
        ));
    }
    Ok(())
}
pub fn toggle(
    store: &Store,
    registry: &Registry,
    scope: &str,
    id: &str,
    enabled: bool,
    expected: &str,
    revision: &str,
) -> Result<Value> {
    let (kind, target, agent) = split(scope)?;
    if kind == "target" {
        native::toggle_skill(store, registry, target, id, enabled, expected, revision)
    } else {
        workspace::toggle_skill(
            store,
            registry,
            target,
            agent.unwrap(),
            id,
            enabled,
            expected,
            revision,
        )
    }
}
pub fn read(
    store: &Store,
    registry: &Registry,
    scope: &str,
    key: &str,
    inherited: Option<&str>,
) -> Result<Value> {
    let i = inspect(store, registry, scope, inherited)?;
    let row = i["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == key)
        .ok_or_else(|| invalid("Choose a row in the current scope"))?;
    if row["state"] != "available" {
        if let Some(id) = row["id"].as_str() {
            return skill::read_file(store, Some(id), None, None, None, "SKILL.md");
        }
    }
    let path = Path::new(
        row["path"]
            .as_str()
            .ok_or_else(|| invalid("Skill path is missing"))?,
    )
    .join("SKILL.md");
    let text = document(&path)?;
    Ok(json!({"relative":"SKILL.md","content":text,"read_only":true,"source_path":path}))
}
pub fn import_preview(
    store: &Store,
    registry: &Registry,
    scope: &str,
    key: &str,
    inherited: Option<&str>,
) -> Result<Value> {
    let i = inspect(store, registry, scope, inherited)?;
    let row = i["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == key && r["id"].is_null())
        .ok_or_else(|| invalid("Choose an unmanaged Skill"))?;
    let path = fs::canonicalize(
        row["path"]
            .as_str()
            .ok_or_else(|| invalid("Skill path is missing"))?,
    )?;
    skill::preview_local(
        store,
        path.to_str().ok_or_else(|| invalid("Use a UTF-8 path"))?,
    )
}
