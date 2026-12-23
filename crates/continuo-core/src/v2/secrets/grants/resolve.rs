use super::*;
use crate::v2::{
    adapter::host::{filter::filter_structured_file, SecretLedger},
    contract::{FieldRule, Ownership},
    git::control::{ls_tree, read_blobs},
};
use destination::Slot;
use program::Program;
use sealed::Opener;
use std::sync::Arc;

// Read-only projections of the C1 anchor and C2 approval. Never deserialize
// drafts, private keys or passphrases as part of plan preparation.
#[derive(Deserialize)]
struct Repo {
    repo: PathBuf,
    repo_id: String,
    device: String,
}
#[derive(Deserialize)]
struct Anchor {
    commit: String,
    remote: String,
}
#[derive(Deserialize)]
struct Approval {
    public: String,
    repo_id: String,
    list: String,
    generation: u64,
    remote: String,
}
#[derive(Deserialize)]
struct Device {
    backend: Backend,
    approved: Approval,
    hold: Option<String>,
    pending: Option<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
struct List {
    generation: u64,
    devices: Vec<Member>,
}
#[derive(Deserialize)]
struct Member {
    id: String,
    public_key: String,
}
#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    files: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    path: String,
    generation: u64,
    sha256: String,
}

pub(super) struct Batch {
    pub routes: Vec<Route>,
    pub effective: effective::Loaded,
    pub head: String,
    pub generation: u64,
    staging: Staging,
    remote: String,
    inventory: BTreeMap<String, RepoEntry>,
    backend: Backend,
    account: String,
    public: String,
    repo: PathBuf,
    pub inputs: String,
    ciphers: BTreeMap<String, String>,
}
pub(super) struct Route {
    pub server: String,
    pub active: bool,
    program: Program,
    pub pointer: String,
    pub target: String,
    pub op: PlanOp,
    pub codec: McpCodec,
    pub entry: Value,
    rule: FieldRule,
    pub slots: Vec<Slot>,
    pub display: String,
    pub fingerprint: String,
    pub before: Option<NodeState>,
    pub owners: Vec<Fragment>,
    pub current: String,
}
impl Route {
    pub fn key(&self, n: usize) -> Result<String> {
        digest_json(&(&self.fingerprint, n))
    }
}

fn read(env: &ServiceEnv, path: &Path) -> Result<Vec<u8>> {
    Ok(identity::read(env.guard(), path, true)?
        .ok_or_else(pending)?
        .to_vec())
}
fn local_inputs(env: &ServiceEnv) -> Result<[Vec<u8>; 4]> {
    let paths = env.paths();
    Ok([
        read(env, &paths.repo_state())?,
        read(env, &paths.local_toml())?,
        read(env, &paths.git_state().join("remote.json"))?,
        read(env, &paths.state().join("secrets/device.json"))?,
    ])
}
fn options(agent: &str, raw: &toml::Table) -> Result<serde_json::Map<String, Value>> {
    let value = serde_json::to_value(raw)?;
    let map = value.as_object().ok_or_else(pending)?;
    let source = HOST.with_borrow(Clone::clone).ok_or_else(pending)?;
    source
        .host()?
        .adapters
        .validate_target_extension(agent, map)
}
fn native(env: &ServiceEnv, path: &Path) -> Result<Option<NodeState>> {
    if !path.starts_with(env.home()) || path.starts_with(env.paths().config_dir()) {
        return Err(pending());
    }
    let Some(bytes) = identity::read(env.guard(), path, false)? else {
        return Ok(None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.mode() & 0o7111 != 0 || meta.uid() != unsafe { libc::geteuid() }
        {
            return Err(reason("native_mode"));
        }
        Ok(Some(NodeState::file_mode(bytes.to_vec(), meta.mode())))
    }
    #[cfg(not(unix))]
    {
        let _ = bytes;
        Err(pending())
    }
}
impl Batch {
    pub fn read(env: &ServiceEnv, host: Rc<Host>) -> Result<Self> {
        let device_error = || reason("device_or_library");
        if host.adapters.user_home() != env.home() {
            return Err(device_error());
        }
        Vault::open(env)?;
        let local = local_inputs(env).map_err(|_| device_error())?;
        let repo: Repo = super::super::parse(&local[0])?;
        let cfg: crate::format_v1::Local = super::super::parse(&local[1])?;
        let anchor: Anchor = serde_json::from_slice(&local[2])?;
        let device: Device = serde_json::from_slice(&local[3])?;
        let approval = &device.approved;
        let root = cfg
            .repo
            .strip_prefix("~/")
            .map(|p| env.home().join(p))
            .unwrap_or_else(|| PathBuf::from(&cfg.repo));
        if root != repo.repo
            || cfg.device != repo.device
            || device.pending.is_some()
            || device.hold.is_some()
            || approval.repo_id != repo.repo_id
            || (cfg.key != "keychain:continuo" && cfg.key != device.backend.reference())
        {
            return Err(device_error());
        }
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let head = staging.head()?.ok_or_else(device_error)?;
        let url = staging.remote()?.ok_or_else(device_error)?;
        if anchor.remote != sha256_hex(url.as_bytes())
            || approval.remote != sha256_hex(format!("{url}\n").as_bytes())
        {
            return Err(device_error());
        }
        if head != anchor.commit || staging.worktree_head(&root)?.as_ref() != Some(&head) {
            return Err(Code::PlanChanged.err(WAIT));
        }
        let mut entries = BTreeMap::new();
        let git = Git::default();
        let tree = ls_tree(&git, staging.dir(), &head)?;
        for chunk in tree.chunks(32) {
            let ids: Vec<_> = chunk.iter().map(|e| e.oid.as_str()).collect();
            let blobs = read_blobs(&git, staging.dir(), &ids, super::super::MAX as u64)?;
            for file in chunk {
                if !file.regular() {
                    return Err(device_error());
                }
                let bytes = blobs.get(&file.oid).ok_or_else(device_error)?;
                entries.insert(
                    file.path.clone(),
                    RepoEntry::of(bytes, file.mode == "100755"),
                );
            }
        }
        let library = Library::open(&root)?;
        let paths = crate::format_v1::inventory(&root)?;
        if paths.iter().any(|p| !entries.contains_key(p)) {
            return Err(Code::PlanChanged.err(WAIT));
        }
        let list: List =
            super::super::parse(&staging.show(&head, LIST)?.ok_or_else(device_error)?)?;
        if entries.get(LIST).map(|e| &e.sha256) != Some(&approval.list)
            || list.generation != approval.generation
            || !list
                .devices
                .iter()
                .any(|d| d.id == repo.device && d.public_key == approval.public)
        {
            return Err(device_error());
        }
        let manifest: Manifest =
            super::super::parse(&staging.show(&head, MANIFEST)?.ok_or_else(device_error)?)?;
        let mut ciphers = BTreeMap::new();
        for item in manifest.files {
            if item.generation != list.generation
                || entries.get(&item.path).map(|e| &e.sha256) != Some(&item.sha256)
            {
                return Err(device_error());
            }
            if let Some(id) = item
                .path
                .strip_prefix("secrets/")
                .and_then(|s| s.strip_suffix(".age"))
            {
                if !is_id(id)
                    || id == "recovery-key"
                    || ciphers.insert(id.to_string(), item.sha256).is_some()
                {
                    return Err(device_error());
                }
            }
        }
        let mut result = Self {
            routes: vec![],
            effective: effective::Ledger::load(env.paths(), &Writer::new(env.paths()))
                .map_err(|_| reason("effective_ledger"))?,
            staging,
            remote: anchor.remote,
            inventory: entries,
            head,
            generation: list.generation,
            backend: device.backend,
            account: digest_json(&(&repo.repo_id, &repo.device))?,
            public: approval.public.clone(),
            repo: root,
            inputs: digest_json(&(&local, &host.mapping))?,
            ciphers,
        };
        let view = library
            .reviewed(&result.inventory)
            .map_err(|_| reason("worktree_dirty"))?
            .opened(Arc::new(Opener::new(env)));
        let selection = single::Selection::from_local(&cfg)?;
        let rules = single::Rules {
            options: Some(options),
            ..Default::default()
        };
        let expansion = with_host(host.clone(), || {
            single::expand(&view, env.home(), &selection, &rules)
        })?;
        expansion.require_active()?;
        let owned = Writer::new(env.paths()).ownership()?;
        let mut destinations = BTreeSet::new();
        let local_binding = digest_json(&(
            &approval.list,
            approval.generation,
            &approval.remote,
            &repo.repo_id,
            &repo.device,
            &approval.public,
            device.backend,
        ))?;
        for landing in expansion.ready() {
            let Some(target) = landing.ready() else {
                continue;
            };
            // Composition already narrows `x` to the selected agent's flat options (B5), the
            // only members B3's codec accepts.
            let mut resolved = match compose::resolve(&view, target.clone(), None, &expansion.vars)
            {
                // A landing stopped by an encrypted entry has nothing to release; the
                // others do not wait for it.
                Err(e) if sealed::refused(&e) => continue,
                composed => composed?.target,
            };
            if resolved.mcp.is_empty() {
                continue;
            }
            let AdapterStatus::Available(adapter) = host.adapters.resolve(&resolved.agent) else {
                continue;
            };
            let instance = Instance {
                agent: resolved.agent.clone(),
                home: resolved.home.clone(),
                native_profile: resolved.native_profile.clone(),
                version: host.versions.get(&resolved.id).cloned(),
                read_only: false,
                skills_home: None,
                skills_with: Vec::new(),
            };
            // Where a secret goes depends on the version; one slow answer must not cost a release.
            if host.adapters.silent(&instance) {
                return Err(Code::ProbeFailed.err(
                    "the agent of a connection did not say its version; nothing was decided",
                ));
            }
            let Some(codec) = adapter.mcp_codec(instance.version.as_deref()) else {
                continue;
            };
            resolved.install = host
                .adapters
                .skill_install(&instance, landing.requested_install)
                .map_err(|_| reason("plan_blocked"))?;
            let mut parsed = BTreeMap::new();
            for m in &resolved.mcp {
                if !mcp_codec::find_secret_handles(&m.fields).is_empty() {
                    parsed.insert(&m.id, destination::parse(m)?);
                }
            }
            // C3 writes exactly one structured member. Do not plan unrelated
            // instruction blocks, copies or links when releasing a secret.
            let mut connections = resolved.clone();
            connections.always.clear();
            connections.on_demand.clear();
            connections.skills.clear();
            let rendered = host
                .adapters
                .render(&instance, &connections)
                .map_err(|_| reason("plan_blocked"))?;
            if rendered.plan.blocked()
                || !rendered.secrets.is_empty()
                || rendered.instance.read_only
            {
                return Err(reason("plan_blocked"));
            }
            for m in &resolved.mcp {
                let pointer = codec.server_pointer(&m.id);
                let mut ops = rendered
                    .plan
                    .ops
                    .iter()
                    .filter(|o| o.op.locator().as_ref() == Some(&pointer));
                let op = ops.next().ok_or_else(pending)?.clone();
                if ops.next().is_some()
                    || !destinations.insert((op.op.path().to_owned(), pointer.clone()))
                {
                    return Err(pending());
                }
                let Some(destination) = parsed.remove(&m.id) else {
                    continue;
                };
                let rule = rendered
                    .scope
                    .fields
                    .iter()
                    .find(|f| f.path == op.op.path() && f.format == codec.format)
                    .ok_or_else(pending)?;
                let route = result.route(
                    env,
                    &host,
                    &local_binding,
                    &owned,
                    &resolved,
                    m,
                    &codec,
                    op,
                    destination,
                    rule,
                )?;
                result.routes.push(route);
            }
        }
        view.recheck()?;
        result.recheck(env)?;
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn route(
        &self,
        env: &ServiceEnv,
        host: &Host,
        local_binding: &str,
        owned: &Ownership,
        target: &ResolvedTarget,
        m: &ResolvedMcp,
        codec: &McpCodec,
        op: PlanOp,
        (display, mut slots): (String, Vec<Slot>),
        rule: &FieldRule,
    ) -> Result<Route> {
        let FileOp::StructKey {
            path,
            pointer,
            value: Some(value),
            format,
        } = &op.op
        else {
            return Err(pending());
        };
        if path.starts_with(&self.repo) || *format != codec.format {
            return Err(pending());
        }
        let extra = m
            .fields
            .get("x")
            .and_then(Value::as_object)
            .map(|x| host.adapters.validate_mcp_extension(&target.agent, x))
            .transpose()?;
        if extra
            .as_ref()
            .is_some_and(|x| codec.managed_keys().iter().any(|k| x.contains_key(k)))
        {
            return Err(pending());
        }
        let plain = codec.encode(m, None, extra.as_ref())?;
        if value != &plain.entry || !plain.unsupported.is_empty() || pointer != &plain.pointer {
            return Err(pending());
        }
        let mut symbolic = m.clone();
        let program = Program::bind(
            env,
            host,
            &target.id,
            &self.repo,
            &self.inventory,
            codec.stdio.cwd.is_some(),
            &mut symbolic,
        )?;
        let display = if m.transport == "stdio" {
            let mut command = format!("{} {}", symbolic.fields["command"], symbolic.fields["args"]);
            if let Some(cwd) = symbolic.fields["cwd"].as_str() {
                command.push_str(&format!("，工作目录 {cwd}"));
            }
            command
        } else {
            display
        };
        let mut keys = vec![];
        for slot in &mut slots {
            if let Some(name) = host.variables.get(&(target.id.clone(), slot.id.clone())) {
                slot.prefer_reference(codec, &mut symbolic.fields, name)?;
            }
            keys.push(self.ciphers.get(&slot.id).ok_or_else(pending)?);
        }
        let final_entry = codec.encode(&symbolic, None, extra.as_ref())?;
        if !final_entry.unsupported.is_empty() {
            return Err(pending());
        }
        let before = native(env, path).map_err(|_| reason("native_mode"))?;
        let current = transforms::fragment_sha256(&op.op, before.as_ref())
            .map_err(|_| reason("native_format"))?;
        let owners = owned.get(path).cloned().unwrap_or_default();
        let owner = owners.iter().find(|f| f.locator.as_ref() == Some(pointer));
        if owner.and_then(|f| f.sha256.as_ref()) != current.as_ref()
            || owner.is_some_and(|f| f.readers != [target.id.as_str()])
        {
            return Err(reason("native_changed"));
        }
        let key = EntryKey::new(&target.id, EntrySlot::Mcp, &m.id);
        let live = &self.effective.ledger;
        let active = if let Some(landing) = live.landings.get(&target.id) {
            let instance = Instance {
                agent: target.agent.clone(),
                home: target.home.clone(),
                native_profile: target.native_profile.clone(),
                version: None,
                read_only: false,
                skills_home: None,
                skills_with: Vec::new(),
            };
            live.state(&key) == effective::State::Effective
                && effective::identity(&landing.instance, &landing.target)?
                    == effective::identity(&instance, target)?
                && landing.target.mcp.iter().any(|old| old == m)
        } else {
            false
        };
        // Detect a changed-then-reverted Git destination even if no process
        // was running while the intermediate version was current.
        let mcp_path = format!("mcp/{}.toml", m.id);
        let layout_path = format!("layouts/{}.toml", target.layout);
        let cipher_paths: Vec<_> = slots
            .iter()
            .map(|s| format!("secrets/{}.age", s.id))
            .collect();
        let mut args = vec![
            "rev-list",
            "--full-history",
            &self.head,
            "--",
            &mcp_path,
            &layout_path,
            "sets/",
            LIST,
        ];
        args.extend(cipher_paths.iter().map(String::as_str));
        let program_paths = program.history_paths();
        args.extend(program_paths.iter().map(String::as_str));
        // Hash the full set of relevant commits, independently of author
        // dates and traversal order. A later revert adds to this set.
        let history = Git::default().run(self.staging.dir(), &args, None)?;
        let touch: BTreeSet<_> = std::str::from_utf8(&history)
            .map_err(|_| pending())?
            .lines()
            .collect();
        let landing = digest_json(&(
            &target.id,
            &target.layout,
            &target.agent,
            &target.home,
            &target.native_profile,
            &target.persona,
            &target.extension,
            host.versions.get(&target.id),
            path,
            pointer,
            codec,
            rule,
        ))?;
        let fingerprint = digest_json(&(
            local_binding,
            &program,
            landing,
            m,
            &final_entry.entry,
            &slots,
            keys,
            touch,
        ))?;
        Ok(Route {
            active,
            program,
            target: target.id.clone(),
            server: m.id.clone(),
            pointer: pointer.clone(),
            codec: codec.clone(),
            rule: rule.clone(),
            op,
            display,
            slots,
            entry: final_entry.entry,
            before,
            owners,
            current: digest_json(&current)?,
            fingerprint,
        })
    }

    pub fn unique(&self, target: &str, id: &str) -> Result<usize> {
        let mut found = self
            .routes
            .iter()
            .enumerate()
            .filter(|(_, r)| r.target == target)
            .flat_map(|(i, r)| r.slots.iter().filter(move |s| s.id == id).map(move |_| i));
        let i = found.next().ok_or_else(|| reason("no_route"))?;
        if found.next().is_some() {
            return Err(reason("ambiguous_route"));
        }
        let route = &self.routes[i];
        if !route.active {
            let key = EntryKey::new(target, EntrySlot::Mcp, &route.server);
            let (code, next) = if self.effective.ledger.held(&key).is_some() {
                ("held", "sync.decide")
            } else if self.effective.ledger.pin(&key).is_some() {
                ("pinned", "sync.unpin")
            } else {
                ("not_effective", "sync.run")
            };
            return Err(Code::Blocked
                .err(WAIT)
                .details(json!({"reason":code,"item":key.to_string(),"next":next})));
        }
        Ok(i)
    }
    pub fn recheck(&self, env: &ServiceEnv) -> Result<()> {
        if self.staging.head()?.as_ref() != Some(&self.head)
            || self.staging.worktree_head(&self.repo)?.as_ref() != Some(&self.head)
            || sha256_hex(self.staging.remote()?.ok_or_else(pending)?.as_bytes()) != self.remote
            || digest_json(&(&local_inputs(env)?, &mapping(env)?))? != self.inputs
        {
            return Err(Code::PlanChanged.err(WAIT));
        }
        Ok(())
    }
    pub fn check_release(&self, env: &ServiceEnv) -> Result<()> {
        self.recheck(env)?;
        Library::open(&self.repo)?.reviewed(&self.inventory)?;
        for route in &self.routes {
            route.program.recheck(env)?;
        }
        Ok(())
    }
    pub fn materialize(
        &self,
        lock: &TxLock,
        route: &Route,
        writes: &mut private::Writes,
    ) -> Result<String> {
        let mut op = private::Op(route.op.op.clone());
        let FileOp::StructKey { value, .. } = &mut op.0 else {
            return Err(pending());
        };
        let entry = value.insert(route.entry.clone());
        let mut expected = Vec::new();
        if route.slots.iter().any(|s| s.variable.is_none()) {
            let key = identity::load(lock, self.backend, &self.account, false)?;
            if key.to_public().to_string() != self.public {
                return Err(pending());
            }
            for slot in route.slots.iter().filter(|s| s.variable.is_none()) {
                let bytes = self
                    .staging
                    .show(&self.head, &format!("secrets/{}.age", slot.id))?
                    .ok_or_else(pending)?;
                if self.ciphers.get(&slot.id) != Some(&sha256_hex(&bytes)) {
                    return Err(pending());
                }
                let secret = envelope::decrypt(&bytes, &key)?;
                expected.push(sha256_hex(&secret));
                slot.fill(
                    &route.codec,
                    entry,
                    std::str::from_utf8(&secret).map_err(|_| pending())?,
                )?;
            }
        }
        if !mcp_codec::find_secret_handles(entry).is_empty() {
            return Err(pending());
        }
        writes.0.changes.push(FileChange {
            path: op.0.path().to_owned(),
            before: route.before.clone(),
            after: transforms::materialize(&op.0, route.before.as_ref())?,
            fragments: vec![],
        });
        let change = writes.0.changes.last_mut().ok_or_else(pending)?;
        let after = &mut change.after;
        let Some(NodeState::File { mode, content }) = after else {
            return Err(pending());
        };
        *mode = 0o600;
        // A future B3 import must turn every released value back into a
        // handle. In particular an arbitrary query/header name may not
        // match B3's sensitive-name rules. Do not persist such a value.
        if !expected.is_empty() {
            let mut ledger = SecretLedger::new();
            let filtered = filter_structured_file(&route.rule, content, &mut ledger)?;
            if ledger.leaks_into(&filtered.bytes) {
                return Err(pending());
            }
            let prefix = format!("{}/", route.pointer);
            for record in ledger
                .records()
                .iter()
                .filter(|r| r.pointer.starts_with(&prefix))
            {
                if let Some(i) = expected.iter().position(|s| s == &record.value_sha256) {
                    expected.swap_remove(i);
                }
            }
            if !expected.is_empty() {
                return Err(pending());
            }
        }
        let digest = transforms::fragment_sha256(&op.0, after.as_ref())?;
        let installed = digest_json(&digest)?;
        let mut fragments = route.owners.clone();
        fragments.retain(|f| f.locator.as_ref() != Some(&route.pointer));
        fragments.push(Fragment {
            locator: Some(route.pointer.clone()),
            sources: route.op.sources.clone(),
            readers: vec![route.target.clone()],
            sha256: digest,
            mode: None,
        });
        change.fragments = fragments;
        Ok(installed)
    }
}
