//! Interface transport. Domain operations remain in remote/local Service::call.
mod discovery;
mod rpc;
use continuo_core::{
    api::{envelope, Policy, Service},
    Error, Result,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use uuid::Uuid;
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    pub writes: bool,
    pub admin: bool,
    pub sync: bool,
    pub probes: bool,
    pub processes: bool,
}
impl Permissions {
    fn policy(&self, limit: Policy) -> Policy {
        Policy {
            writes: self.writes && limit.writes,
            admin: self.admin && limit.admin,
            sync: self.sync && limit.sync,
            probes: self.probes && limit.probes,
            processes: self.processes && limit.processes,
        }
    }
    fn validate(&self) -> Result<()> {
        if ((self.admin || self.sync) && !self.writes)
            || ((self.probes || self.processes) && (!self.writes || !self.admin))
        {
            return Err(error(
                "invalid_connection",
                "Write/admin permissions are required for the selected operations",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub id: String,
    pub label: String,
    pub destination: String,
    pub binary: String,
    pub data_dir: String,
    pub permissions: Permissions,
    pub revision: String,
}
impl Host {
    fn validate(&self) -> Result<()> {
        if self.label.trim().is_empty()
            || self.label.len() > 80
            || self.label.chars().any(char::is_control)
        {
            return Err(error("invalid_connection", "Use a short host label"));
        }
        if self.destination.is_empty()
            || self.destination.len() > 253
            || self.destination.starts_with('-')
            || !self
                .destination
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"@._-".contains(&c))
        {
            return Err(error(
                "invalid_connection",
                "Use an SSH config alias or user@hostname; configure ports/keys in SSH config",
            ));
        }
        path(&self.binary)?;
        path(&self.data_dir)?;
        self.permissions.validate()
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    revision: String,
    selected: String,
    hosts: Vec<Host>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: "none".into(),
            selected: "local".into(),
            hosts: vec![],
        }
    }
}
fn error(code: &str, message: &str) -> Error {
    Error::new(code, message)
}
fn path(value: &str) -> Result<()> {
    let p = Path::new(value);
    if value.len() > 4096
        || value.chars().any(char::is_control)
        || !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(error(
            "invalid_connection",
            "Use absolute paths on the execution host, without traversal",
        ));
    }
    Ok(())
}
fn guarded(p: &Path) -> Result<()> {
    let mut c = PathBuf::new();
    for part in p.components() {
        c.push(part);
        match fs::symlink_metadata(&c) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(error(
                    "unsafe_connection_file",
                    "Connection settings must not use symlinks",
                ))
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
fn read_settings(root: &Path) -> Result<Settings> {
    let file = root.join(".continuo/client-connections.json");
    guarded(&file)?;
    match fs::metadata(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.into()),
        Ok(m) if !m.is_file() || m.len() > 131072 => Err(error(
            "invalid_connection",
            "Connection settings exceed limits",
        )),
        Ok(_) => {
            let s: Settings = serde_json::from_slice(&fs::read(file)?)?;
            if s.hosts.len() > 32 {
                return Err(error("invalid_connection", "At most 32 hosts"));
            }
            for h in &s.hosts {
                h.validate()?;
            }
            if s.selected != "local" && !s.hosts.iter().any(|h| h.id == s.selected) {
                return Err(error("invalid_connection", "The selected host is missing"));
            }
            Ok(s)
        }
    }
}
fn write_settings(root: &Path, s: &Settings) -> Result<()> {
    let dir = root.join(".continuo");
    guarded(&dir)?;
    fs::create_dir_all(&dir)?;
    let file = dir.join("client-connections.json");
    guarded(&file)?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o600))?;
    }
    temp.write_all(&serde_json::to_vec(s)?)?;
    temp.as_file().sync_all()?;
    temp.persist(file)
        .map_err(|_| error("connection_save_failed", "Could not persist host settings"))?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}
fn settings_lock(root: &Path) -> Result<fs::File> {
    let dir = root.join(".continuo");
    guarded(&dir)?;
    fs::create_dir_all(&dir)?;
    let p = dir.join("client-connections.lock");
    guarded(&p)?;
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(p)?;
    f.try_lock_exclusive().map_err(|_| {
        error(
            "connection_busy",
            "Another connection settings update is running",
        )
    })?;
    Ok(f)
}
struct State {
    host: Option<Host>,
    epoch: String,
    rpc: Option<Arc<rpc::Rpc>>,
    attempted: bool,
}
pub struct Manager {
    root: PathBuf,
    limit: Policy,
    native: bool,
    state: Mutex<State>,
    active: AtomicUsize,
}
impl Manager {
    pub fn open(root: &Path, limit: Policy, native: bool) -> Result<Self> {
        Self::open_for(root, limit, native, None)
    }
    pub fn open_for(
        root: &Path,
        limit: Policy,
        native: bool,
        selected: Option<&str>,
    ) -> Result<Self> {
        Service::open(root, limit)?;
        let root = fs::canonicalize(root)?;
        let settings = read_settings(&root)?;
        let selected = selected
            .filter(|s| *s != "selected")
            .unwrap_or(&settings.selected);
        if selected != "local" && !settings.hosts.iter().any(|h| h.id == selected) {
            return Err(error("connection_missing", "Unknown execution host"));
        }
        let host = settings.hosts.iter().find(|h| h.id == selected).cloned();
        Ok(Self {
            root,
            limit,
            native,
            state: Mutex::new(State {
                host,
                epoch: Uuid::new_v4().to_string(),
                rpc: None,
                attempted: false,
            }),
            active: AtomicUsize::new(0),
        })
    }
    fn remote_limit(&self) -> Policy {
        let mut p = self.limit;
        if self.native {
            p.probes = true;
            p.processes = true;
        }
        p
    }
    fn session(&self, state: &mut State) -> Result<Option<Arc<rpc::Rpc>>> {
        if let Some(h) = &state.host {
            if state.attempted && state.rpc.is_none() {
                return Err(error(
                    "ssh_unavailable",
                    "SSH connection failed. Reconnect explicitly; no local fallback",
                ));
            }
            if state.rpc.is_none() {
                state.attempted = true;
                state.rpc = Some(Arc::new(rpc::Rpc::connect(h, self.remote_limit())?));
            }
            let rpc = state.rpc.as_ref().unwrap();
            if !rpc.alive() {
                return Err(error(
                    "ssh_disconnected",
                    "SSH connection ended. Verify the remote state before retrying a write",
                ));
            }
            Ok(Some(rpc.clone()))
        } else {
            Ok(None)
        }
    }
    fn local_policy(&self, method: &str, params: &Value) -> Policy {
        let mut p = self.limit;
        if self.native
            && (method == "system.describe"
                || (method == "mcp.probe" && params["confirm_execution"] == true))
        {
            p.probes = true;
        }
        if self.native
            && (method == "system.describe"
                || (method == "process.start" && params["confirm_simulation"] == true))
        {
            p.processes = true;
        }
        p
    }
    pub fn call(&self, method: &str, params: Value, epoch: Option<&str>) -> Result<Value> {
        let (remote, _guard) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| error("connection_busy", "Connection state unavailable"))?;
            if epoch.is_some_and(|e| e != state.epoch)
                || (epoch.is_none() && (state.host.is_some() || state.attempted))
            {
                return Err(error(
                    "execution_host_changed",
                    "Execution host changed; reconnect and inspect before applying",
                ));
            }
            let r = self.session(&mut state)?;
            self.active.fetch_add(1, Ordering::SeqCst);
            (r, Active(&self.active))
        };
        if let Some(r) = remote {
            if [
                "skill.choose_source",
                "workspace.choose_directory",
                "workspace.reveal",
            ]
            .contains(&method)
            {
                return Err(error("remote_path_required","Use a path on the remote host; local GUI choosers cannot select remote directories"));
            }
            r.call(method, params)
        } else {
            Service::open(&self.root, self.local_policy(method, &params)).and_then(|s| {
                s.with_simulator(std::env::current_exe()?)
                    .call(method, params)
            })
        }
    }
    pub fn tools(&self) -> Result<Vec<Value>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| error("connection_busy", "Connection state unavailable"))?;
        if let Some(r) = self.session(&mut state)? {
            Ok(r.tools.clone())
        } else {
            Ok(Service::open(&self.root,self.local_policy("system.describe",&json!({})))?.available().into_iter().map(|op|json!({"name":op.tool,"description":op.description,"inputSchema":op.input_schema})).collect())
        }
    }
    pub fn status(&self) -> Result<Value> {
        let state = self
            .state
            .lock()
            .map_err(|_| error("connection_busy", "Connection state unavailable"))?;
        let s = read_settings(&self.root)?;
        let p = state
            .host
            .as_ref()
            .map(|h| h.permissions.policy(self.remote_limit()))
            .unwrap_or(self.limit);
        Ok(
            json!({"revision":s.revision,"hosts":s.hosts,"selected":state.host.as_ref().map(|h|h.id.as_str()).unwrap_or("local"),"persisted_selected":s.selected,"execution":{"id":state.host.as_ref().map(|h|h.id.as_str()).unwrap_or("local"),"kind":if state.host.is_some(){"ssh"}else{"local"},"label":state.host.as_ref().map(|h|h.label.as_str()).unwrap_or("本机"),"destination":state.host.as_ref().map(|h|h.destination.as_str()),"data_dir":state.host.as_ref().map(|h|h.data_dir.as_str()).unwrap_or(self.root.to_str().unwrap_or("")),"epoch":state.epoch,"connected":state.host.is_none()||state.rpc.as_ref().is_some_and(|r|r.alive())},"permissions":{"writes":p.writes,"admin":p.admin,"sync":p.sync,"probes":p.probes||self.native&&state.host.is_none(),"processes":p.processes},"version":state.rpc.as_ref().map(|r|&r.version),"compatible":state.rpc.as_ref().is_none_or(|r|r.version["features"].as_array().is_some_and(|f|f.iter().any(|v|v=="bundle_application")&&f.iter().any(|v|v=="source_reconcile")&&f.iter().any(|v|v=="directory_browse"))),"control_writable":self.limit.writes&&self.limit.admin}),
        )
    }
    pub fn control(&self, action: &str, params: Value) -> Result<Value> {
        if action == "status" {
            return self.status();
        }
        if !self.limit.writes || !self.limit.admin {
            return Err(error(
                "permission_denied",
                "Connection administration requires local writes/admin",
            ));
        }
        if action == "probe" {
            return discovery::probe(&params);
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| error("connection_busy", "Connection state unavailable"))?;
        if self.active.load(Ordering::SeqCst) > 0 {
            return Err(error(
                "connection_busy",
                "Wait for in-flight operations before changing the execution host",
            ));
        }
        let _lock = settings_lock(&self.root)?;
        let mut settings = read_settings(&self.root)?;
        if params["expected_revision"] != settings.revision {
            return Err(error(
                "connection_revision_conflict",
                "Host settings changed; reload before saving",
            ));
        }
        match action {
            "save" => {
                let mut h: Host = serde_json::from_value(params["host"].clone())?;
                h.validate()?;
                if h.id.is_empty() {
                    h.id = Uuid::new_v4().to_string();
                } else if !settings.hosts.iter().any(|x| x.id == h.id) {
                    return Err(error("connection_missing", "Host no longer exists"));
                }
                h.revision = Uuid::new_v4().to_string();
                settings.hosts.retain(|x| x.id != h.id);
                settings.hosts.push(h);
                if settings.hosts.len() > 32 {
                    return Err(error("invalid_connection", "At most 32 hosts"));
                }
            }
            "remove" => {
                let id = params["id"]
                    .as_str()
                    .ok_or_else(|| error("invalid_connection", "Host ID required"))?;
                if settings.selected == id || state.host.as_ref().is_some_and(|h| h.id == id) {
                    return Err(error(
                        "connection_active",
                        "Switch away from this host before removing it",
                    ));
                }
                if !settings.hosts.iter().any(|h| h.id == id) {
                    return Err(error("connection_missing", "Host no longer exists"));
                }
                settings.hosts.retain(|h| h.id != id);
            }
            "select" | "reconnect" => {
                let id = if action == "reconnect" {
                    state
                        .host
                        .as_ref()
                        .map(|h| h.id.as_str())
                        .unwrap_or("local")
                } else {
                    params["id"]
                        .as_str()
                        .ok_or_else(|| error("invalid_connection", "Host ID required"))?
                };
                let host = if id == "local" {
                    None
                } else {
                    Some(
                        settings
                            .hosts
                            .iter()
                            .find(|h| h.id == id)
                            .cloned()
                            .ok_or_else(|| error("connection_missing", "Host no longer exists"))?,
                    )
                };
                let rpc = host
                    .as_ref()
                    .map(|h| rpc::Rpc::connect(h, self.remote_limit()).map(Arc::new))
                    .transpose()?;
                settings.selected = id.into();
                settings.revision = Uuid::new_v4().to_string();
                write_settings(&self.root, &settings)?;
                *state = State {
                    host,
                    epoch: Uuid::new_v4().to_string(),
                    rpc,
                    attempted: true,
                };
                drop(state);
                return self.status();
            }
            _ => {
                return Err(error(
                    "invalid_connection",
                    "Unknown connection control action",
                ))
            }
        }
        settings.revision = Uuid::new_v4().to_string();
        write_settings(&self.root, &settings)?;
        drop(state);
        self.status()
    }
}
struct Active<'a>(&'a AtomicUsize);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
pub fn control_tool() -> Value {
    json!({"name":"continuo_connection_control","description":"Manage interface-local SSH execution hosts; never synchronize paths or credentials. Read status/revision before a change.","inputSchema":{"type":"object","properties":{"action":{"type":"string","enum":["status","save","remove","select","reconnect","probe"]},"params":{"type":"object"}},"required":["action"],"additionalProperties":false}})
}
pub fn tool_result(result: Result<Value>) -> Value {
    let failed = result.is_err();
    let value = envelope(result);
    json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,"isError":failed})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Manager) {
        let t = tempfile::tempdir().unwrap();
        let m = Manager::open(&t.path().join("client"), Policy::local_user(), false).unwrap();
        (t, m)
    }
    fn host() -> Value {
        json!({"id":"","label":"Mini","destination":"mini","binary":"/opt/continuo/bin/continuo","data_dir":"/data/vault","revision":"","permissions":{"writes":false,"admin":false,"sync":false,"probes":false,"processes":false}})
    }
    #[test]
    fn local_domain_calls_are_real_and_old_host_epochs_cannot_mutate_new_context() {
        let (_t, m) = fixture();
        let old = m.status().unwrap();
        let e = m
            .call(
                "entity.create",
                json!({"kind":"task","name":"Local fixture","data":{}}),
                old["execution"]["epoch"].as_str(),
            )
            .unwrap();
        assert!(e["id"].is_string());
        m.control(
            "select",
            json!({"id":"local","expected_revision":old["revision"]}),
        )
        .unwrap();
        assert_eq!(
            m.call(
                "entity.create",
                json!({"kind":"task","name":"stale","data":{}}),
                old["execution"]["epoch"].as_str()
            )
            .unwrap_err()
            .code,
            "execution_host_changed"
        );
        assert_eq!(
            m.call("system.status", json!({}), None).unwrap_err().code,
            "execution_host_changed"
        );
        let now = m.status().unwrap();
        assert_eq!(
            m.call("entity.list", json!({}), now["execution"]["epoch"].as_str())
                .unwrap()["entities"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn host_configuration_is_local_cas_protected_and_never_added_to_portable_events() {
        let (_t, m) = fixture();
        let info = m.status().unwrap();
        let s = m
            .control(
                "save",
                json!({"host":host(),"expected_revision":info["revision"]}),
            )
            .unwrap();
        assert_eq!(s["hosts"].as_array().unwrap().len(), 1);
        assert_eq!(
            m.control(
                "save",
                json!({"host":host(),"expected_revision":info["revision"]})
            )
            .unwrap_err()
            .code,
            "connection_revision_conflict"
        );
        let service = Service::open(&m.root, Policy::local_user()).unwrap();
        assert!(service.store.events().unwrap().is_empty());
        let ro = Manager::open(&m.root, Policy::read_only(), false).unwrap();
        assert!(ro.status().is_ok());
        assert_eq!(
            ro.control(
                "save",
                json!({"host":host(),"expected_revision":s["revision"]})
            )
            .unwrap_err()
            .code,
            "permission_denied"
        );
    }
    #[test]
    fn unsafe_ssh_destinations_paths_and_inconsistent_permissions_fail_before_process_launch() {
        let (_t, m) = fixture();
        for bad in [
            "mini; touch /tmp/no",
            "-oProxyCommand=bad",
            "mini\ncommand",
            "user@mini $(bad)",
        ] {
            let mut h = host();
            h["destination"] = json!(bad);
            assert!(m
                .control("save", json!({"host":h,"expected_revision":"none"}))
                .is_err());
        }
        for path in ["~/vault", "/tmp/../vault", "/tmp/a\nb"] {
            let mut h = host();
            h["data_dir"] = json!(path);
            assert!(m
                .control("save", json!({"host":h,"expected_revision":"none"}))
                .is_err());
        }
        let mut h = host();
        h["permissions"]["admin"] = json!(true);
        assert!(m
            .control("save", json!({"host":h,"expected_revision":"none"}))
            .is_err());
        assert_eq!(m.status().unwrap()["revision"], "none");
    }
    #[test]
    fn connection_setting_symlinks_are_not_followed() {
        let (t, m) = fixture();
        let outside = t.path().join("outside.json");
        fs::write(&outside, "private").unwrap();
        std::os::unix::fs::symlink(&outside, m.root.join(".continuo/client-connections.json"))
            .unwrap();
        assert!(m.status().is_err());
        assert_eq!(fs::read_to_string(outside).unwrap(), "private");
    }
}
