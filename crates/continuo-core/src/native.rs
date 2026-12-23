//! Explicit device-local native targets and reviewed identity deployment.
//! Never starts/stops agents, switches their active profile, or reads credentials/history.
use crate::{
    adapters::{AgentAdapter, NativeLayout, Registry},
    composition,
    lease::FileLease,
    store::{private_permissions, Store},
    Error, Result,
};
use rusqlite::{Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;
const START: &str = "<!-- continuo:identity:start -->";
const END: &str = "<!-- continuo:identity:end -->";
fn digest(value: &impl Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}
fn key(id: &str) -> String {
    format!("native_applied:{id}")
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Target {
    pub id: String,
    pub revision: String,
    pub agent: String,
    pub config_root: PathBuf,
    pub profile: String,
    pub label: String,
    #[serde(default = "auto_update_default")]
    pub auto_update: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct Change {
    path: PathBuf,
    before: Option<String>,
    after: Option<String>,
    purpose: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct MetadataChange {
    key: String,
    before: Option<String>,
    after: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Applied {
    revision: String,
    source_id: String,
    source_revision: String,
    #[serde(default = "reload_default")]
    reload: String,
    versions: Vec<Value>,
    target: Target,
    changes: Vec<Change>,
    previous: Option<String>,
    #[serde(default)]
    skill_selection: BTreeMap<String, bool>,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    mcp_bindings: Vec<String>,
    #[serde(default)]
    metadata: Vec<MetadataChange>,
}
#[derive(Serialize, Deserialize)]
struct Journal {
    target_id: String,
    changes: Vec<Change>,
    previous: Option<Applied>,
    next: Option<Applied>,
    #[serde(default)]
    metadata: Vec<MetadataChange>,
}
fn auto_update_default() -> bool {
    true
}
fn reload_default() -> String {
    "new_session_or_restart_required".into()
}
fn reload_for(changes: &[Change]) -> String {
    if changes.iter().any(|c| {
        ["resident_instructions", "mcp_configuration"].contains(&c.purpose.as_str())
            && c.before != c.after
    }) {
        reload_default()
    } else {
        "on_next_resource_read".into()
    }
}
fn vault_path(store: &Store, name: &str) -> Result<PathBuf> {
    Ok(fs::canonicalize(&store.data_dir)?.join(name))
}
fn targets(store: &Store) -> Result<Vec<Target>> {
    Ok(store
        .metadata("native_targets")?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}
fn applied(store: &Store, id: &str) -> Result<Option<Applied>> {
    Ok(store
        .metadata(&key(id))?
        .map(|s| serde_json::from_str::<Option<Applied>>(&s))
        .transpose()?
        .flatten())
}
pub(crate) fn target(store: &Store, id: &str) -> Result<Target> {
    targets(store)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| {
            Error::new(
                "native_target_missing",
                "Choose a target configured on this device",
            )
        })
}
pub(crate) fn guard(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(Error::new(
            "unsafe_native_path",
            "Use an absolute path without traversal",
        ));
    }
    let mut current = PathBuf::new();
    for c in path.components() {
        current.push(c.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink()
                    || (!meta.is_dir() && current != path)
                    || (!meta.is_dir() && !meta.is_file())
                {
                    return Err(Error::new(
                        "unsafe_native_path",
                        "Symlinks and special files are not supported for native deployment",
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.is_file() && meta.nlink() != 1 {
                        return Err(Error::new(
                            "unsafe_native_path",
                            "Refusing a hard-linked native file",
                        ));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
pub(crate) fn read(path: &Path) -> Result<Option<String>> {
    guard(path)?;
    match fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(m) if !m.is_file() || m.len() > 1024 * 1024 => Err(Error::new(
            "unsafe_native_file",
            "Expected a UTF-8 regular file up to 1 MiB",
        )),
        Ok(_) => Ok(Some(fs::read_to_string(path)?)),
    }
}
pub(crate) fn write(path: &Path, content: &Option<String>) -> Result<()> {
    guard(path)?;
    if let Some(content) = content {
        let parent = path
            .parent()
            .ok_or_else(|| Error::new("unsafe_native_path", "Missing parent"))?;
        // Create only missing directories, and never change an existing runtime's permissions.
        let mut missing = vec![];
        let mut ancestor = parent;
        while !ancestor.exists() {
            missing.push(ancestor.to_path_buf());
            ancestor = ancestor
                .parent()
                .ok_or_else(|| Error::new("unsafe_native_path", "Missing ancestor"))?;
        }
        for dir in missing.iter().rev() {
            fs::create_dir(dir)?;
            private_permissions(dir, true)?;
        }
        guard(path)?;
        use std::io::Write;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(content.as_bytes())?;
        temp.as_file().sync_all()?;
        private_permissions(temp.path(), false)?;
        temp.persist(path)
            .map_err(|e| Error::new("native_write_failed", e.to_string()))?;
        fs::File::open(parent)?.sync_all()?;
    } else if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}
pub(crate) fn layout(adapter: &dyn AgentAdapter, t: &Target) -> Result<NativeLayout> {
    guard(&t.config_root)?;
    let layout = adapter.native_layout(&t.config_root, &t.profile)?;
    guard(&layout.profile_home)?;
    if !layout.profile_home.is_dir() {
        return Err(Error::new(
            "native_profile_missing",
            "Profile home must already exist; create it in the agent first",
        ));
    }
    Ok(layout)
}
pub fn discover(adapter: &dyn AgentAdapter, explicit: Option<&str>) -> Result<Value> {
    let root = if let Some(root) = explicit {
        PathBuf::from(root)
    } else if let Some(root) = std::env::var_os(adapter.native_home_variable()) {
        root.into()
    } else {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or_else(|| Error::new("invalid_path", "Choose a local configuration root"))?;
        PathBuf::from(home).join(adapter.native_config_directory())
    };
    guard(&root)?;
    let mut profiles = vec![];
    if root.is_dir() {
        profiles
            .push(json!({"profile":"default","layout":adapter.native_layout(&root,"default")?}));
        if adapter.supports_native_profiles() && root.join("profiles").is_dir() {
            guard(&root.join("profiles"))?;
            for entry in fs::read_dir(root.join("profiles"))? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if name == "default" {
                    continue;
                }
                if [
                    "config.yaml",
                    ".env",
                    "SOUL.md",
                    "profile.yaml",
                    "auth.json",
                    "state.db",
                ]
                .iter()
                .any(|f| entry.path().join(f).exists())
                {
                    if let Ok(l) = adapter.native_layout(&root, &name) {
                        profiles.push(json!({"profile":name,"layout":l}));
                    }
                }
            }
        }
    }
    profiles.sort_by_key(|p| p["profile"].as_str().unwrap_or("").to_owned());
    Ok(
        json!({"agent":adapter.descriptor().id,"config_root":root,"profiles":profiles,"scope":"this_device","active_profile_verified":false,"credentials_read":false,"native_named_profiles":adapter.supports_native_profiles()}),
    )
}
pub fn list(store: &Store, registry: &Registry) -> Result<Value> {
    let mut items = vec![];
    for t in targets(store)? {
        match layout(registry.get(&t.agent)?, &t) {
            Ok(l) => {
                let application=applied(store,&t.id)?.filter(|a|!a.source_id.is_empty()).map(|a|json!({"source_id":a.source_id,"source_revision":a.source_revision,"revision":a.revision}));
                items.push(
                    json!({"target":t,"layout":l,"available":true,"application":application}),
                );
            }
            Err(e) => {
                let application=applied(store,&t.id)?.filter(|a|!a.source_id.is_empty()).map(|a|json!({"source_id":a.source_id,"source_revision":a.source_revision,"revision":a.revision}));
                items.push(
                    json!({"target":t,"available":false,"error":e,"application":application}),
                );
            }
        }
    }
    Ok(
        json!({"targets":items,"device_id":store.device_id()?,"scope":"device","detached":detached(store)?,"selection_changes_agent_profile":false}),
    )
}
pub fn map(store: &Store, registry: &Registry, params: &Value) -> Result<Value> {
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let mut items = targets(store)?;
    let id = params["id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let old = items.iter().find(|t| t.id == id);
    if old.is_none() && detached(store)?.iter().any(|t| t.id == id) {
        return Err(Error::new(
            "native_target_detached",
            "Restore the detached target before editing; its backup and identity are retained",
        ));
    }
    if old.map(|t| t.revision.as_str()).unwrap_or("none")
        != params["expected_revision"].as_str().unwrap()
    {
        return Err(Error::new(
            "native_target_conflict",
            "Target changed; refresh before saving",
        ));
    }
    let t = Target {
        id: id.clone(),
        revision: Uuid::new_v4().to_string(),
        agent: params["target_agent"].as_str().unwrap().into(),
        config_root: params["config_root"].as_str().unwrap().into(),
        profile: params["profile"].as_str().unwrap().into(),
        label: params["label"].as_str().unwrap().into(),
        auto_update: old.map(|t| t.auto_update).unwrap_or(true),
    };
    if let Some(old) = old {
        if (applied(store, &id)?.is_some() || crate::mcp::install::target_in_use(store, &id)?)
            && (old.agent != t.agent
                || old.config_root != t.config_root
                || old.profile != t.profile)
        {
            return Err(Error::new("native_target_in_use","Roll back the applied configuration before changing its agent, directory or profile; the label can be edited now"));
        }
    }
    if t.label.len() > 256
        || t.label.chars().any(char::is_control)
        || Uuid::parse_str(&id).ok().map(|u| u.to_string()).as_ref() != Some(&id)
    {
        return Err(Error::new("invalid_params", "Invalid target label or ID"));
    }
    let l = layout(registry.get(&t.agent)?, &t)?;
    for other in &items {
        if other.id != id
            && registry
                .get(&other.agent)?
                .native_layout(&other.config_root, &other.profile)?
                .profile_home
                == l.profile_home
        {
            return Err(Error::new(
                "native_target_duplicate",
                "This profile home already has a target",
            ));
        }
    }
    items.retain(|i| i.id != id);
    items.push(t.clone());
    if items.len() > 64 {
        return Err(Error::new(
            "native_targets_full",
            "At most 64 local targets",
        ));
    }
    store.set_metadata("native_targets", &serde_json::to_string(&items)?)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    Ok(json!({"target":t,"layout":l}))
}
fn detached(store: &Store) -> Result<Vec<Target>> {
    Ok(store
        .metadata("native_detached_targets")?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or_default())
}
/// Persist device-local update policy with target CAS; never writes native files.
pub fn settings(store: &Store, id: &str, expected: &str, auto_update: bool) -> Result<Value> {
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let mut items = targets(store)?;
    let t = items
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or_else(|| Error::new("native_target_missing", "Restore or bind this target first"))?;
    if t.revision != expected {
        return Err(Error::new(
            "native_target_conflict",
            "Target changed; refresh before changing update policy",
        ));
    }
    t.auto_update = auto_update;
    t.revision = Uuid::new_v4().to_string();
    let result = t.clone();
    store.set_metadata("native_targets", &serde_json::to_string(&items)?)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    Ok(json!({"target":result,"native_files_changed":false,"scope":"device"}))
}
pub fn remove(store: &Store, id: &str, expected: &str, confirmed: bool) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "native_detach_confirmation_required",
            "Confirm detaching this target; native files and backups are retained",
        ));
    }
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let mut items = targets(store)?;
    let mut t = target(store, id)?;
    if t.revision != expected {
        return Err(Error::new(
            "native_target_conflict",
            "Target changed; refresh before detaching",
        ));
    }
    let mut removed = detached(store)?;
    t.revision = Uuid::new_v4().to_string();
    removed.retain(|i| i.id != id);
    removed.push(t.clone());
    items.retain(|i| i.id != id);
    store.set_metadata("native_targets", &serde_json::to_string(&items)?)?;
    store.set_metadata("native_detached_targets", &serde_json::to_string(&removed)?)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    Ok(json!({"target":t,"detached":true,"native_files_preserved":true,"backups_preserved":true}))
}
pub fn restore_target(
    store: &Store,
    registry: &Registry,
    id: &str,
    expected: &str,
) -> Result<Value> {
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let mut removed = detached(store)?;
    let mut t = removed
        .iter()
        .find(|t| t.id == id)
        .cloned()
        .ok_or_else(|| Error::new("native_target_missing", "Detached target is missing"))?;
    if t.revision != expected {
        return Err(Error::new(
            "native_target_conflict",
            "Detached target changed; refresh first",
        ));
    }
    let mut items = targets(store)?;
    let l = layout(registry.get(&t.agent)?, &t)?;
    for item in &items {
        if registry
            .get(&item.agent)?
            .native_layout(&item.config_root, &item.profile)?
            .profile_home
            == l.profile_home
        {
            return Err(Error::new(
                "native_target_duplicate",
                "This profile home is already bound",
            ));
        }
    }
    if items.len() >= 64 {
        return Err(Error::new(
            "native_targets_full",
            "At most 64 local targets",
        ));
    }
    t.revision = Uuid::new_v4().to_string();
    removed.retain(|i| i.id != id);
    items.push(t.clone());
    store.set_metadata("native_targets", &serde_json::to_string(&items)?)?;
    store.set_metadata("native_detached_targets", &serde_json::to_string(&removed)?)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    Ok(json!({"target":t,"layout":l,"restored":true,"native_files_changed":false}))
}
fn replace_block(before: &str, resident: &str) -> Result<String> {
    let block = format!("{START}\n{resident}\n{END}");
    let starts: Vec<_> = before.match_indices(START).map(|(i, _)| i).collect();
    let ends: Vec<_> = before.match_indices(END).map(|(i, _)| i).collect();
    match (starts.as_slice(),ends.as_slice()) {
        ([],[])=>Ok(format!("{before}{}{block}\n",if before.is_empty() || before.ends_with('\n') {""} else {"\n"})),
        ([start],[end]) if start<end=>Ok(format!("{}{}{}",&before[..*start],block,&before[end+END.len()..])),
        _=>Err(Error::new("native_marker_conflict","Identity ownership markers are malformed or duplicated; preserve and repair the file first")),
    }
}
fn read_skill_link(path: &Path) -> Result<Option<String>> {
    guard(
        path.parent()
            .ok_or_else(|| Error::new("unsafe_native_path", "Invalid Skill destination"))?,
    )?;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(m) if m.file_type().is_symlink() => {
            Ok(Some(fs::read_link(path)?.to_string_lossy().into()))
        }
        Ok(_) => Err(Error::new(
            "native_resource_collision",
            "An existing Skill directory is not owned by this application; preserve it",
        )),
    }
}
fn read_change(ch: &Change) -> Result<Option<String>> {
    if ch.purpose == "skill_package" {
        read_skill_link(&ch.path)
    } else {
        read(&ch.path)
    }
}
fn write_change(ch: &Change, value: &Option<String>) -> Result<()> {
    if ch.purpose != "skill_package" {
        return write(&ch.path, value);
    }
    let parent = ch
        .path
        .parent()
        .ok_or_else(|| Error::new("unsafe_native_path", "Invalid Skill destination"))?;
    guard(parent)?;
    fs::create_dir_all(parent)?;
    read_skill_link(&ch.path)?;
    if let Some(target) = value {
        let target = PathBuf::from(target);
        guard(&target)?;
        if !target.is_dir() {
            return Err(Error::new(
                "skill_content_missing",
                "Skill package directory is missing",
            ));
        }
        let stage = tempfile::tempdir_in(parent)?;
        let link = stage.path().join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link)?;
        #[cfg(not(unix))]
        return Err(Error::new(
            "skill_links_unsupported",
            "Skill links currently require macOS/Linux",
        ));
        fs::rename(link, &ch.path)?;
    } else if fs::symlink_metadata(&ch.path).is_ok() {
        fs::remove_file(&ch.path)?;
    }
    Ok(())
}
fn preview_inner(store: &Store, registry: &Registry, id: &str, target_id: &str) -> Result<Value> {
    if applied(store, target_id)?.is_some_and(|a| a.complete) {
        return bundle_preview_inner(store, registry, id, target_id, true);
    }
    preview_selected(store, registry, id, target_id, None)
}
fn preview_selected(
    store: &Store,
    registry: &Registry,
    id: &str,
    target_id: &str,
    selection: Option<&BTreeMap<String, bool>>,
) -> Result<Value> {
    let t = target(store, target_id)?;
    let adapter = registry.get(&t.agent)?;
    let l = layout(adapter, &t)?;
    let mut c = composition::compose(store, id, adapter)?;
    let old = applied(store, target_id)?;
    let selected = selection.cloned().unwrap_or_else(|| {
        old.as_ref()
            .map(|a| a.skill_selection.clone())
            .unwrap_or_default()
    });
    c.capabilities = crate::skill_scope::selected(store, adapter, c.capabilities, &selected)?;
    for e in &c.capabilities {
        if !c.versions.iter().any(|v| v["id"] == e.entity_id) {
            c.versions
                .push(json!({"id":e.entity_id,"revision":e.revision}));
        }
    }
    let mut resident = c.instructions.clone();
    let mut changes = vec![];
    let mut reference_index = vec![];
    let mut skill_index = vec![];
    for e in &c.references {
        let path = l.references_path.join(format!("{}.md", e.entity_id));
        let body = e.data["body"].as_str().unwrap_or("");
        changes.push(Change {
            before: read(&path)?,
            path: path.clone(),
            after: Some(body.into()),
            purpose: "reference_on_demand".into(),
        });
        reference_index.push(json!({"id":e.entity_id,"revision":e.revision,"name":e.name,"description":e.data["description"],"read_path":path,"loaded":false}));
    }
    for e in &c.capabilities {
        let p = crate::capability::Profile::parse(&e.data)?;
        if let Some(package) = &p.package {
            let source = crate::skill::ensure_package(store, package)?;
            let path = l.skills_path.join(&package.name);
            if changes.iter().any(|c| c.path == path) {
                return Err(Error::new(
                    "skill_name_conflict",
                    "Two selected Skills have the same native directory name",
                ));
            }
            let before = read_skill_link(&path)?;
            changes.push(Change {
                path: path.clone(),
                before,
                after: Some(source.to_string_lossy().into()),
                purpose: "skill_package".into(),
            });
            skill_index.push(json!({"id":e.entity_id,"revision":e.revision,"name":e.name,"description":package.description,"read_path":path.join("SKILL.md"),"package_digest":package.digest,"loaded":false}));
            continue;
        }
        let path = l
            .skills_path
            .join(format!("continuo-{}", e.entity_id))
            .join("SKILL.md");
        let name = format!("continuo-{}", e.entity_id);
        let mut body = format!(
            "---\nname: {name}\ndescription: {}\n---\n\n",
            serde_json::to_string(&composition::one_line(if p.description.is_empty() {
                &e.name
            } else {
                &p.description
            }))?
        );
        if !p.requires.is_empty() {
            body.push_str("Read required skills on demand before using this skill:\n");
            for dep in &p.requires {
                body.push_str(&format!(
                    "- {}\n",
                    l.skills_path
                        .join(format!("continuo-{dep}"))
                        .join("SKILL.md")
                        .display()
                ));
            }
        }
        body.push_str(&p.body);
        changes.push(Change {
            before: read(&path)?,
            path: path.clone(),
            after: Some(body),
            purpose: "skill_on_demand".into(),
        });
        skill_index.push(json!({"id":e.entity_id,"revision":e.revision,"name":e.name,"description":p.description,"read_path":path,"loaded":false}));
    }
    if !reference_index.is_empty() || !skill_index.is_empty() {
        resident.push_str("\n\n## References and skills — read only when needed\nUse your file-reading tool on the exact path below only when its purpose is relevant. Do not preload these files.\n");
        for item in reference_index.iter().chain(skill_index.iter()) {
            resident.push_str(&format!(
                "- {} — {} — read file `{}`\n",
                composition::one_line(item["name"].as_str().unwrap()),
                composition::one_line(item["description"].as_str().unwrap_or("")),
                item["read_path"].as_str().unwrap()
            ));
        }
    }
    // @imports expand at launch in Claude; resident identity instructions must not auto-import resources.
    if resident.contains("@/")
        || resident.contains("@~/")
        || resident
            .split_whitespace()
            .any(|token| token.starts_with('@'))
    {
        return Err(Error::new(
            "resident_import_forbidden",
            "Use on-demand reference links instead of auto-expanding @imports",
        ));
    }
    if let Some(previous) = &old {
        for owned in previous.changes.iter().filter(|ch| {
            !["resident_instructions", "mcp_configuration"].contains(&ch.purpose.as_str())
                && ch.after.is_some()
        }) {
            if read_change(owned)? != owned.after {
                return Err(Error::new(
                    "native_resource_modified",
                    "An owned skill/reference changed externally; preserve it before applying",
                )
                .details(json!({"path":owned.path})));
            }
            if !changes.iter().any(|ch| ch.path == owned.path) {
                changes.push(Change {
                    path: owned.path.clone(),
                    before: owned.after.clone(),
                    after: None,
                    purpose: owned.purpose.clone(),
                });
            }
        }
    }
    for ch in &changes {
        if ch.before.is_some()
            && old.as_ref().is_none_or(|a| {
                !a.changes
                    .iter()
                    .any(|owned| owned.path == ch.path && owned.after.is_some())
            })
        {
            return Err(Error::new(
                "native_resource_collision",
                "An existing resource at the generated path is not owned by Continuo",
            )
            .details(json!({"path":ch.path})));
        }
    }
    let before = read(&l.instruction_path)?;
    changes.push(Change {
        path: l.instruction_path.clone(),
        after: Some(replace_block(before.as_deref().unwrap_or(""), &resident)?),
        before,
        purpose: "resident_instructions".into(),
    });
    if changes
        .iter()
        .any(|ch| ch.after.as_ref().is_some_and(|s| s.len() > 1024 * 1024))
    {
        return Err(Error::new(
            "native_file_too_large",
            "A generated native file exceeds 1 MiB",
        ));
    }
    let mut preview = json!({"source_id":id,"source_revision":c.source.revision,"source_name":c.source.name,"versions":c.versions,"target":t,"layout":l,"expected_revision":old.as_ref().map(|a|a.revision.as_str()).unwrap_or("none"),"resident_instructions":resident,"reference_index":reference_index,"skill_index":skill_index,"changes":changes,"mcp_ids":c.mcp_ids,"mcp_deployed":false,"reload":reload_for(&changes),"current_session_verified":false,"agent_profile_switched":false,"security_isolation":false});
    preview["plan_digest"] = json!(digest(&preview)?);
    Ok(preview)
}
pub fn preview(store: &Store, registry: &Registry, id: &str, target_id: &str) -> Result<Value> {
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let result = preview_inner(store, registry, id, target_id)?;
    tx.commit()?;
    Ok(result)
}
pub fn inspect(store: &Store, registry: &Registry, target_id: &str) -> Result<Value> {
    let t = target(store, target_id)?;
    let l = layout(registry.get(&t.agent)?, &t)?;
    let a = applied(store, target_id)?;
    let mut issues = vec![];
    if let Some(a) = &a {
        for ch in a
            .changes
            .iter()
            .filter(|c| c.purpose != "mcp_configuration")
        {
            match read_change(ch) {
                Ok(content) if content == ch.after => {}
                Ok(_) => issues.push(json!({"path":ch.path,"code":"file_changed"})),
                Err(e) => issues.push(json!({"path":ch.path,"code":e.code})),
            }
        }
    }
    let source_changed = a.as_ref().is_some_and(|a| {
        a.versions.iter().any(|v| {
            store.get(v["id"].as_str().unwrap()).map_or(true, |view| {
                view.conflicted || view.heads[0].deleted || view.heads[0].revision != v["revision"]
            })
        })
    });
    let pending = vault_path(store, "native-journal.json")?.exists();
    let mut files = vec![current_file(&l.instruction_path, "resident_instructions")];
    if let Some(a) = &a {
        for ch in &a.changes {
            if ch.purpose == "reference_on_demand" && ch.after.is_some() {
                files.push(current_file(&ch.path, &ch.purpose));
            }
        }
    }
    let source = a.as_ref().filter(|a| !a.source_id.is_empty()).and_then(|a| {
        store.get(&a.source_id).ok().map(|e| json!({"id":e.id,"name":e.heads.first().map(|h|&h.name),"kind":e.kind,"revision":a.source_revision,"available":!e.conflicted && !e.heads[0].deleted}))
    });
    Ok(
        json!({"target":t,"layout":l,"revision":a.as_ref().map(|a|a.revision.as_str()).unwrap_or("none"),"source_id":a.as_ref().filter(|a|!a.source_id.is_empty()).map(|a|&a.source_id),"source_revision":a.as_ref().map(|a|&a.source_revision),"source":source,"files":files,"file_state":if pending{"recovery_required"}else if a.is_none(){"not_applied"}else if issues.is_empty(){"applied"}else{"modified"},"issues":issues,"source_changed":source_changed,"reload":a.as_ref().map(|a|a.reload.as_str()).unwrap_or("not_applied"),"current_session_verified":false,"can_rollback":a.is_some(),"mcp_deployed":a.as_ref().is_some_and(|a|a.complete),"application_mode":if a.as_ref().is_some_and(|a|a.complete){"complete"}else{"identity"},"agent_profile_switched":false}),
    )
}

/// Live reads stay separate from source composition and retained deployment backups.
pub(crate) fn current_file(path: &Path, purpose: &str) -> Value {
    match read(path) {
        Ok(content) => {
            let managed = content.as_deref().and_then(|body| {
                let starts: Vec<_> = body.match_indices(START).collect();
                let ends: Vec<_> = body.match_indices(END).collect();
                match (starts.as_slice(), ends.as_slice()) {
                    ([(start, _)], [(end, _)]) if start < end => {
                        Some(json!({"start":start,"end":end + END.len()}))
                    }
                    _ => None,
                }
            });
            json!({"path":path,"purpose":purpose,"exists":content.is_some(),"content":content,"managed_range":managed})
        }
        Err(error) => {
            json!({"path":path,"purpose":purpose,"exists":null,"content":null,"error":error})
        }
    }
}

pub fn rollback_preview(store: &Store, registry: &Registry, target_id: &str) -> Result<Value> {
    let t = target(store, target_id)?;
    let l = layout(registry.get(&t.agent)?, &t)?;
    let old = applied(store, target_id)?
        .ok_or_else(|| Error::new("native_not_applied", "No application to roll back"))?;
    let mut changes = vec![];
    for ch in &old.changes {
        let current = read_change(ch)?;
        if current != ch.after {
            return Err(Error::new(
                "native_file_conflict",
                "Native files changed externally; rollback refuses to overwrite them",
            ));
        }
        changes.push(Change {
            path: ch.path.clone(),
            before: current,
            after: ch.before.clone(),
            purpose: ch.purpose.clone(),
        });
    }
    Ok(
        json!({"target":t,"layout":l,"expected_revision":old.revision,"changes":changes.iter().filter(|c|c.purpose!="mcp_configuration").collect::<Vec<_>>(),"mcp_changes":changes.iter().filter(|c|c.purpose=="mcp_configuration").map(|c|json!({"path":c.path,"purpose":c.purpose,"restore":true})).collect::<Vec<_>>(),"reload":reload_for(&changes),"current_session_verified":false,"action":"rollback","restores_previous_application":old.previous.is_some()}),
    )
}
pub(crate) fn lock(store: &Store) -> Result<FileLease> {
    let path = vault_path(store, "native-apply.lock")?;
    guard(&path)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(path)?;
    FileLease::try_exclusive(file).map_err(|_| {
        Error::new(
            "native_apply_busy",
            "Another native configuration update is running",
        )
    })
}
fn persist_selection(store: &Store, id: &str, value: &Option<Applied>) -> Result<()> {
    if let Some(version) = value {
        store.set_metadata(
            &format!("native_version:{id}:{}", version.revision),
            &serde_json::to_string(version)?,
        )?;
    }
    store.set_metadata(
        &key(id),
        &value
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?
            .unwrap_or("null".into()),
    )
}
pub(crate) fn recover(store: &Store) -> Result<()> {
    let path = vault_path(store, "native-journal.json")?;
    guard(&path)?;
    if !path.exists() {
        return Ok(());
    }
    if fs::metadata(&path)?.len() > 32 * 1024 * 1024 {
        return Err(Error::new(
            "native_recovery_conflict",
            "Recovery journal exceeds limit",
        ));
    }
    let contents = fs::read_to_string(&path)?;
    let j: Journal = serde_json::from_str(&contents)?;
    if applied(store, &j.target_id)?
        .as_ref()
        .map(|a| a.revision.as_str())
        == j.next.as_ref().map(|a| a.revision.as_str())
        && j.changes
            .iter()
            .all(|ch| read_change(ch).is_ok_and(|v| v == ch.after))
        && j.metadata
            .iter()
            .all(|m| store.metadata(&m.key).is_ok_and(|v| v == m.after))
    {
        fs::remove_file(path)?;
        return Ok(());
    }
    for m in &j.metadata {
        let current = store.metadata(&m.key)?;
        if current != m.before && current != m.after {
            return Err(Error::new(
                "native_recovery_conflict",
                "Application metadata changed during interrupted update",
            ));
        }
    }
    for ch in &j.changes {
        let current = read_change(ch)?;
        if current != ch.before && current != ch.after {
            return Err(Error::new("native_recovery_conflict","Interrupted update has external changes; automatic recovery will not overwrite them"));
        }
    }
    for ch in j.changes.iter().rev() {
        write_change(ch, &ch.before)?;
    }
    for m in &j.metadata {
        write_metadata(store, &m.key, &m.before)?;
    }
    persist_selection(store, &j.target_id, &j.previous)?;
    fs::remove_file(path)?;
    Ok(())
}
fn publish(
    store: &Store,
    id: &str,
    changes: Vec<Change>,
    previous: Option<Applied>,
    next: Option<Applied>,
) -> Result<()> {
    publish_metadata(store, id, changes, previous, next, vec![])
}
fn write_metadata(store: &Store, key: &str, value: &Option<String>) -> Result<()> {
    if let Some(value) = value {
        store.set_metadata(key, value)
    } else {
        store
            .conn
            .execute("DELETE FROM metadata WHERE key=?1", [key])?;
        Ok(())
    }
}
fn publish_metadata(
    store: &Store,
    id: &str,
    changes: Vec<Change>,
    previous: Option<Applied>,
    next: Option<Applied>,
    metadata: Vec<MetadataChange>,
) -> Result<()> {
    for m in &metadata {
        if store.metadata(&m.key)? != m.before {
            return Err(Error::new(
                "native_revision_conflict",
                "Application metadata changed; preview again",
            ));
        }
    }
    let path = vault_path(store, "native-journal.json")?;
    for ch in &changes {
        if read_change(ch)? != ch.before {
            return Err(Error::new(
                "native_file_conflict",
                "A native file changed since preview; refresh the differences",
            ));
        }
    }
    let journal = Journal {
        target_id: id.into(),
        changes: changes.clone(),
        previous,
        next: next.clone(),
        metadata: metadata.clone(),
    };
    let serialized = serde_json::to_string(&journal)?;
    if serialized.len() > 32 * 1024 * 1024 {
        return Err(Error::new("native_history_too_large","Native rollback journal exceeds 32 MiB; retain existing backups and do not write files"));
    }
    write(&path, &Some(serialized))?;
    let outcome = (|| {
        for ch in &changes {
            if read_change(ch)? != ch.before {
                return Err(Error::new(
                    "native_file_conflict",
                    "A file changed during application",
                ));
            }
            write_change(ch, &ch.after)?;
        }
        for m in &metadata {
            write_metadata(store, &m.key, &m.after)?;
        }
        persist_selection(store, id, &next)
    })();
    if let Err(e) = outcome {
        recover(store)?;
        return Err(e);
    }
    // Caller commits SQLite before removing the durable journal.
    Ok(())
}
pub fn apply(
    store: &Store,
    registry: &Registry,
    id: &str,
    target_id: &str,
    expected_digest: &str,
    confirmed: bool,
) -> Result<Value> {
    apply_checked(
        store,
        registry,
        id,
        target_id,
        expected_digest,
        confirmed,
        false,
        applied(store, target_id)?
            .filter(|a| a.complete)
            .map(|_| true),
    )
}
fn apply_checked(
    store: &Store,
    registry: &Registry,
    id: &str,
    target_id: &str,
    expected_digest: &str,
    confirmed: bool,
    require_auto_update: bool,
    application_mode: Option<bool>,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "native_confirmation_required",
            "Review exact target paths and file differences before applying",
        ));
    }
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    if require_auto_update && !target(store, target_id)?.auto_update {
        return Err(Error::new(
            "native_auto_update_disabled",
            "Automatic updates are disabled for this target",
        ));
    }
    let complete = application_mode == Some(true);
    let p = if let Some(include) = application_mode {
        bundle_preview_inner(store, registry, id, target_id, include)?
    } else {
        preview_selected(store, registry, id, target_id, None)?
    };
    if p["ready"] == false {
        return Err(Error::new(
            "application_not_ready",
            "Resolve the listed application blockers first",
        )
        .details(p["blockers"].clone()));
    }
    if p["plan_digest"] != expected_digest {
        return Err(Error::new(
            "native_preview_stale",
            "Source, target or native files changed; preview again",
        ));
    }
    let old = applied(store, target_id)?;
    let mut changes: Vec<Change> = serde_json::from_value(p["changes"].clone())?;
    let mut metadata = vec![];
    let mcp_ids: Vec<String> = serde_json::from_value(p["mcp_ids"].clone()).unwrap_or_default();
    if complete {
        let b = crate::mcp::install::bundle(
            store,
            registry,
            target_id,
            &mcp_ids,
            &old.as_ref()
                .map(|a| a.mcp_bindings.clone())
                .unwrap_or_default(),
        )?;
        if b.before != b.after {
            changes.push(Change {
                path: b.path,
                before: b.before,
                after: b.after,
                purpose: "mcp_configuration".into(),
            });
        }
        if b.metadata_before != b.metadata_after {
            metadata.push(MetadataChange {
                key: b.metadata_key,
                before: b.metadata_before,
                after: b.metadata_after,
            });
        }
    }
    if old.as_ref().is_some_and(|a| {
        a.source_id == id
            && a.complete == complete
            && a.versions == p["versions"].as_array().unwrap().to_vec()
    }) && changes.iter().all(|c| c.before == c.after)
        && metadata.is_empty()
    {
        tx.commit()?;
        return inspect(store, registry, target_id);
    }
    let next = Applied {
        revision: Uuid::new_v4().to_string(),
        source_id: id.into(),
        source_revision: p["source_revision"].as_str().unwrap().into(),
        reload: p["reload"].as_str().unwrap().into(),
        versions: serde_json::from_value(p["versions"].clone())?,
        target: target(store, target_id)?,
        changes,
        complete,
        mcp_bindings: if complete {
            mcp_ids
        } else {
            old.as_ref()
                .map(|a| a.mcp_bindings.clone())
                .unwrap_or_default()
        },
        metadata: metadata.clone(),
        previous: old.as_ref().map(|a| a.revision.clone()),
        skill_selection: old
            .as_ref()
            .map(|a| a.skill_selection.clone())
            .unwrap_or_default(),
    };
    publish_metadata(
        store,
        target_id,
        next.changes.clone(),
        old,
        Some(next),
        metadata,
    )?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    fs::remove_file(vault_path(store, "native-journal.json")?)?;
    inspect(store, registry, target_id)
}
pub fn rollback(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    expected: &str,
) -> Result<Value> {
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    // A retained backup does not authorize writes after management is detached.
    target(store, target_id)?;
    let old = applied(store, target_id)?
        .ok_or_else(|| Error::new("native_not_applied", "No application to roll back"))?;
    if old.revision != expected {
        return Err(Error::new(
            "native_revision_conflict",
            "Application changed; inspect again",
        ));
    }
    let mut changes = vec![];
    for ch in &old.changes {
        if read_change(ch)? != ch.after {
            return Err(Error::new(
                "native_file_conflict",
                "Native files changed externally; rollback refuses to overwrite them",
            ));
        }
        changes.push(Change {
            path: ch.path.clone(),
            before: ch.after.clone(),
            after: ch.before.clone(),
            purpose: ch.purpose.clone(),
        });
    }
    let mut restored: Option<Applied> = old
        .previous
        .as_ref()
        .map(|revision| {
            let encoded = store
                .metadata(&format!("native_version:{target_id}:{revision}"))?
                .ok_or_else(|| {
                    Error::new(
                        "native_history_missing",
                        "The selected native backup is missing",
                    )
                })?;
            serde_json::from_str::<Applied>(&encoded).map_err(Error::from)
        })
        .transpose()?;
    if let Some(r) = &mut restored {
        r.revision = Uuid::new_v4().to_string();
        r.reload = reload_for(&changes);
    }
    let metadata = old
        .metadata
        .iter()
        .map(|m| MetadataChange {
            key: m.key.clone(),
            before: m.after.clone(),
            after: m.before.clone(),
        })
        .collect();
    publish_metadata(store, target_id, changes, Some(old), restored, metadata)?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    fs::remove_file(vault_path(store, "native-journal.json")?)?;
    inspect(store, registry, target_id)
}
/// Update targets already applied by this user. External edits block automatic projection.
pub fn refresh(store: &Store, registry: &Registry, changed_id: &str) -> Result<Value> {
    let mut results = vec![];
    for t in targets(store)? {
        if !t.auto_update {
            continue;
        }
        let Some(a) = applied(store, &t.id)? else {
            continue;
        };
        if a.source_id.is_empty() || !a.versions.iter().any(|v| v["id"] == changed_id) {
            continue;
        }
        let result = (|| {
            let state = inspect(store, registry, &t.id)?;
            if state["file_state"] != "applied" {
                return Err(Error::new(
                    "native_external_change",
                    "Automatic update is blocked; inspect external changes first",
                ));
            }
            let p = preview(store, registry, &a.source_id, &t.id)?;
            apply_checked(
                store,
                registry,
                &a.source_id,
                &t.id,
                p["plan_digest"].as_str().unwrap(),
                true,
                true,
                a.complete.then_some(true),
            )
        })();
        if result
            .as_ref()
            .is_err_and(|e| e.code == "native_auto_update_disabled")
        {
            continue;
        }
        results.push(match result {
            Ok(value) => json!({"target_id":t.id,"ok":true,"status":value}),
            Err(error) => json!({"target_id":t.id,"ok":false,"error":error}),
        });
    }
    Ok(
        json!({"results":results,"current_session_verified":false,"reload":"new_session_or_restart_required"}),
    )
}

/// Device-local Skill selection shares the native journal and ownership history.
pub(crate) fn skill_state(store: &Store, registry: &Registry, id: &str) -> Result<Value> {
    let t = target(store, id)?;
    let l = layout(registry.get(&t.agent)?, &t)?;
    let a = applied(store, id)?;
    let mut bindings = BTreeMap::new();
    if let Some(applied) = &a {
        for v in &applied.versions {
            if v["id"]
                .as_str()
                .is_some_and(|id| applied.skill_selection.get(id) == Some(&false))
            {
                continue;
            }
            let (Some(entity), Some(revision)) = (v["id"].as_str(), v["revision"].as_str()) else {
                continue;
            };
            if let Ok(event) = store.history_version(entity, revision) {
                if event.kind == "capability" {
                    if let Some(package) = crate::capability::Profile::parse(&event.data)?.package {
                        let expected = fs::canonicalize(&store.data_dir)?
                            .join(".continuo/skill-packages")
                            .join(package.digest)
                            .join(package.name);
                        if let Some(change) = applied.changes.iter().find(|c| {
                            c.purpose == "skill_package" && c.after.as_deref() == expected.to_str()
                        }) {
                            bindings.insert(entity.to_string(), change.path.clone());
                        }
                    }
                }
            }
        }
    }
    Ok(
        json!({"bindings":bindings,"target":t,"layout":l,"revision":a.as_ref().map(|a|a.revision.as_str()).unwrap_or("none"),"selection":a.as_ref().map(|a|&a.skill_selection),"owned":a.as_ref().map(|a|a.changes.iter().filter(|c|c.purpose=="skill_package").map(|c|json!({"path":c.path,"target":c.after})).collect::<Vec<_>>()).unwrap_or_default()}),
    )
}
pub(crate) fn toggle_skill(
    store: &Store,
    registry: &Registry,
    target_id: &str,
    id: &str,
    enabled: bool,
    expected: &str,
    revision: &str,
) -> Result<Value> {
    let _lock = lock(store)?;
    recover(store)?;
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Immediate)?;
    let scope = format!("target:{target_id}");
    crate::skill_scope::check(store, registry, &scope, expected, id, revision)?;
    let t = target(store, target_id)?;
    let adapter = registry.get(&t.agent)?;
    let l = layout(adapter, &t)?;
    let old = applied(store, target_id)?;
    let mut selection = old
        .as_ref()
        .map(|a| a.skill_selection.clone())
        .unwrap_or_default();
    selection.insert(id.into(), enabled);
    let (changes, versions) = if let Some(a) = old.as_ref().filter(|a| !a.source_id.is_empty()) {
        let p = preview_selected(store, registry, &a.source_id, target_id, Some(&selection))?;
        (
            serde_json::from_value::<Vec<Change>>(p["changes"].clone())?,
            serde_json::from_value::<Vec<Value>>(p["versions"].clone())?,
        )
    } else {
        let skills = crate::skill_scope::selected(store, adapter, vec![], &selection)?;
        let mut changes = vec![];
        let mut versions = vec![];
        for e in skills {
            let p = crate::capability::Profile::parse(&e.data)?;
            let package = p.package.as_ref().ok_or_else(|| {
                Error::new(
                    "skill_package_required",
                    "Import a complete Skill package first",
                )
            })?;
            let path = l.skills_path.join(&package.name);
            let before = read_skill_link(&path)?;
            if changes.iter().any(|c: &Change| c.path == path) {
                return Err(Error::new(
                    "skill_name_conflict",
                    "Two enabled Skills have the same directory name",
                ));
            }
            if before.is_some()
                && old.as_ref().is_none_or(|a| {
                    !a.changes
                        .iter()
                        .any(|c| c.path == path && c.after == before)
                })
            {
                return Err(Error::new(
                    "native_resource_collision",
                    "An unmanaged resource occupies this directory",
                ));
            }
            changes.push(Change {
                path,
                before,
                after: Some(
                    crate::skill::ensure_package(store, package)?
                        .to_string_lossy()
                        .into(),
                ),
                purpose: "skill_package".into(),
            });
            versions.push(json!({"id":e.entity_id,"revision":e.revision}));
        }
        if let Some(a) = &old {
            for c in a
                .changes
                .iter()
                .filter(|c| c.purpose != "mcp_configuration")
            {
                if read_change(c)? != c.after {
                    return Err(Error::new(
                        "native_resource_modified",
                        "Managed files changed externally",
                    ));
                }
                if !changes.iter().any(|n| n.path == c.path) {
                    changes.push(Change {
                        path: c.path.clone(),
                        before: c.after.clone(),
                        after: None,
                        purpose: c.purpose.clone(),
                    });
                }
            }
        }
        (changes, versions)
    };
    let next = Applied {
        revision: Uuid::new_v4().to_string(),
        source_id: old
            .as_ref()
            .map(|a| a.source_id.clone())
            .unwrap_or_default(),
        source_revision: old
            .as_ref()
            .map(|a| a.source_revision.clone())
            .unwrap_or_default(),
        reload: reload_for(&changes),
        versions,
        target: t,
        changes: changes.clone(),
        previous: old.as_ref().map(|a| a.revision.clone()),
        skill_selection: selection,
        complete: old.as_ref().is_some_and(|a| a.complete),
        mcp_bindings: old
            .as_ref()
            .map(|a| a.mcp_bindings.clone())
            .unwrap_or_default(),
        metadata: vec![],
    };
    publish(store, target_id, changes, old, Some(next))?;
    tx.commit()?;
    crate::markdown::flush_metadata(store)?;
    fs::remove_file(vault_path(store, "native-journal.json")?)?;
    crate::skill_scope::inspect(store, registry, &scope, None)
}

fn bundle_preview_inner(
    store: &Store,
    registry: &Registry,
    id: &str,
    target_id: &str,
    include_mcp: bool,
) -> Result<Value> {
    let mut p = preview_selected(store, registry, id, target_id, None)?;
    let ids: Vec<String> = serde_json::from_value(p["mcp_ids"].clone())?;
    let old = applied(store, target_id)?;
    let mut blockers = vec![];
    if include_mcp {
        match crate::mcp::install::bundle(
            store,
            registry,
            target_id,
            &ids,
            &old.as_ref()
                .map(|a| a.mcp_bindings.clone())
                .unwrap_or_default(),
        ) {
            Ok(b) => {
                if let Some(steps) = b.public["steps"].as_array() {
                    for step in steps.iter().filter(|s| s["ready"] == false) {
                        let e = &step["error"];
                        blockers.push(json!({"kind":"mcp","id":step["id"],"code":e["code"],"message":e["message"],"details":e["details"]}));
                    }
                }
                if b.before != b.after {
                    p["reload"] = json!(reload_default());
                }
                p["mcp_plan"] = b.public;
            }
            Err(e) => blockers
                .push(json!({"kind":"mcp","code":e.code,"message":e.message,"details":e.details})),
        }
    }
    p["include_mcp"] = json!(include_mcp);
    p["complete"] = json!(true);
    p["ready"] = json!(blockers.is_empty());
    p["blockers"] = json!(blockers);
    p["mcp_deployed"] = json!(false);
    p.as_object_mut().unwrap().remove("plan_digest");
    p["plan_digest"] = json!(digest(&p)?);
    Ok(p)
}
pub fn bundle_preview(
    store: &Store,
    registry: &Registry,
    id: &str,
    target_id: &str,
    include_mcp: bool,
) -> Result<Value> {
    let tx = Transaction::new_unchecked(&store.conn, TransactionBehavior::Deferred)?;
    let p = bundle_preview_inner(store, registry, id, target_id, include_mcp)?;
    tx.commit()?;
    Ok(p)
}
pub fn bundle_apply(
    store: &Store,
    registry: &Registry,
    id: &str,
    target_id: &str,
    digest: &str,
    confirmed: bool,
    include_mcp: bool,
) -> Result<Value> {
    apply_checked(
        store,
        registry,
        id,
        target_id,
        digest,
        confirmed,
        false,
        Some(include_mcp),
    )
}

/// Detect causal source changes across Markdown, API writes and imported events.
/// Only previously applied targets and their saved automatic policy may write files.
pub fn reconcile(store: &Store, registry: &Registry) -> Result<Value> {
    let mut results = vec![];
    let mut changed = false;
    for t in targets(store)? {
        let Some(a) = applied(store, &t.id)? else {
            continue;
        };
        if a.source_id.is_empty() {
            continue;
        }
        let state = match inspect(store, registry, &t.id) {
            Ok(s) => s,
            Err(e) => {
                results.push(json!({"target_id":t.id,"label":t.label,"state":"blocked","error":e}));
                continue;
            }
        };
        let mapping_changed = if a.complete {
            crate::mcp::install::bundle(store, registry, &t.id, &a.mcp_bindings, &a.mcp_bindings)
                .map(|b| {
                    b.before != b.after
                        || b.metadata_before != b.metadata_after
                        || b.public["ready"] == false
                })
                .unwrap_or(true)
        } else {
            false
        };
        if state["source_changed"] != true && !mapping_changed {
            results.push(json!({"target_id":t.id,"label":t.label,"state":if state["file_state"]=="modified"{"external_changes"}else{"files_current"},"reload":state["reload"],"current_session_verified":false}));
            continue;
        }
        if !t.auto_update {
            results.push(json!({"target_id":t.id,"label":t.label,"state":"pending_apply"}));
            continue;
        }
        let result = (|| {
            if state["file_state"] != "applied" {
                return Err(Error::new(
                    "native_external_change",
                    "Automatic update is blocked by external edits",
                ));
            }
            let p = preview(store, registry, &a.source_id, &t.id)?;
            apply_checked(
                store,
                registry,
                &a.source_id,
                &t.id,
                p["plan_digest"].as_str().unwrap(),
                true,
                true,
                a.complete.then_some(true),
            )
        })();
        match result {
            Ok(value) => {
                changed = true;
                results.push(json!({"target_id":t.id,"label":t.label,"state":"updated","reload":value["reload"],"current_session_verified":false}));
            }
            Err(e) => {
                results.push(json!({"target_id":t.id,"label":t.label,"state":"blocked","error":e}))
            }
        }
    }
    Ok(
        json!({"changed":changed,"results":results,"current_session_verified":false,"agent_restarted":false}),
    )
}

#[cfg(test)]
mod lease_tests {
    use super::*;
    #[test]
    fn native_lock_release_is_not_delayed_by_an_inherited_file_description() {
        let t = tempfile::tempdir().unwrap();
        let store = Store::open(t.path()).unwrap();
        let held = lock(&store).unwrap();
        let inherited = held.inherited();
        assert_eq!(lock(&store).err().unwrap().code, "native_apply_busy");
        drop(held);
        assert!(lock(&store).is_ok(), "completed owner's lock must release even while a fork-like descriptor copy still exists");
        drop(inherited);
    }
}
