use super::{
    found::numbers,
    spots::{spots, Key},
    *,
};
use crate::v2::{
    adapter::host::{
        filter::{filter_structured_file, filter_structured_file_with_uncertain},
        SecretLedger,
    },
    contract::paths::{not_a_file, InTheWay},
    git::control::{ls_tree, read_blobs},
    library::Reviewed,
    service::onlookers,
    takeover::agent_name,
};
use ledger::Basis;
use place::{bound, differences, recorded, Asks, At, History, Stopped, Taker};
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

/// Of which moment the releases are judged. The later ones are for whoever confirms the step.
#[derive(Clone, Copy)]
pub enum When<'a> {
    Now,
    /// By the devices this one trusts, also while another list waits for the person.
    Trusted,
    /// Once these secrets were published with a new value.
    Renewed(&'a BTreeSet<String>),
    /// Once another list of devices is the trusted one.
    Relisted,
    /// Once this machine follows another layout.
    Following(&'a str),
}

/// Why nothing is planned for `instance`: what is in the way of the file with its connections,
/// where it is that.
fn unplanned(env: &ServiceEnv, host: &Host, instance: &Instance, codec: &McpCodec) -> crate::Error {
    let scope = host.adapters.scope(instance).unwrap_or_default();
    let table = format!("/{}/", codec.table);
    let mut files = scope
        .fields
        .iter()
        .filter(|f| f.format == codec.format && f.portable.iter().any(|at| at.starts_with(&table)));
    let found = files.find_map(|f| native(env, &f.path).err());
    found
        .filter(|e| why(e) == "native_mode")
        .unwrap_or_else(|| reason("plan_blocked"))
}

pub(super) struct Batch {
    pub routes: Vec<Route>,
    pub stopped: Vec<Stopped>,
    /// Landings that are not to be written: nobody applied them, or they were given back. They
    /// have no say in what is released to the others.
    pub asleep: BTreeSet<String>,
    /// Landings an earlier tool writes to again: nothing is released to them meanwhile.
    pub written_back: BTreeSet<String>,
    /// The landings of the layout that work on this machine.
    pub here: BTreeSet<String>,
    /// Those of every layout of the library, also the ones this machine does not follow.
    pub laid_out: BTreeSet<String>,
    /// Where a secret goes once such a landing is applied ([`super::ahead`]), for everybody who
    /// takes the same there.
    pub ahead: Vec<Route>,
    pub effective: effective::Loaded,
    pub head: String,
    pub generation: u64,
    /// See [`Basis`].
    device: String,
    list: String,
    staging: Staging,
    remote: String,
    inventory: BTreeMap<String, RepoEntry>,
    backend: Backend,
    account: String,
    public: String,
    repo: PathBuf,
    pub inputs: String,
    /// The library, the device list and this device.
    local: String,
    ciphers: BTreeMap<String, String>,
}
/// The landings a layout has; none where it cannot be read, which stops somewhere else.
fn landings(layout: &[u8]) -> BTreeSet<String> {
    let layout = super::super::parse::<crate::format_v1::Layout>(layout);
    let all = layout.into_iter().flat_map(|l| l.targets);
    all.flat_map(|t| {
        let profiles = t.native_profiles.unwrap_or_default().into_keys();
        let mut ids: Vec<_> = profiles.map(|p| format!("{}/{p}", t.id)).collect();
        ids.push(t.id);
        ids
    })
    .collect()
}
fn read(env: &ServiceEnv, path: &Path) -> Result<Vec<u8>> {
    Ok(identity::read(env.guard(), path, true)?
        .ok_or_else(pending)?
        .to_vec())
}
/// The folder of the library.
pub(super) fn library(env: &ServiceEnv) -> Result<PathBuf> {
    let repo: Repo = super::super::parse(&read(env, &env.paths().repo_state())?)?;
    Ok(repo.repo)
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
/// A file no secret is put into as it is: `words` say which and what to do.
fn unfit(path: &Path, why: &str, words: String) -> crate::Error {
    let details = json!({"reason": "native_mode", "path": path, "why": why, "says": words});
    Code::Blocked.err(WAIT).details(details)
}
fn native(env: &ServiceEnv, path: &Path) -> Result<Option<NodeState>> {
    if !path.starts_with(env.home()) || path.starts_with(env.paths().config_dir()) {
        return Err(pending());
    }
    if let Some((why, words)) = InTheWay::at(env.home(), path) {
        let words = match why {
            // Its agent reads that file, whatever is released to whom.
            InTheWay::Link => format!("{words}。它读的就是那边的文件，那里有密钥，它就读得到"),
            InTheWay::HardLink => words,
        };
        return Err(unfit(path, why.code(), words));
    }
    if std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) {
        return Err(unfit(path, "not_a_file", not_a_file(&path.display())));
    }
    let Some(bytes) = identity::read(env.guard(), path, false)? else {
        return Ok(None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path)?;
        let shown = path.display();
        if !meta.is_file() {
            return Err(unfit(path, "not_a_file", not_a_file(&shown)));
        }
        if meta.uid() != unsafe { libc::geteuid() } {
            let words = format!("{shown} 是别的账户的文件。先把它换成你自己的，再放行");
            return Err(unfit(path, "owner", words));
        }
        if meta.mode() & 0o7111 != 0 {
            let mode = meta.mode() & 0o7777;
            let words = format!("{shown} 的权限是 {mode:04o}，像程序，不像配置文件。先把权限改成 0600（终端里 chmod 600 {shown}），再放行");
            return Err(unfit(path, "mode", words));
        }
        Ok(Some(NodeState::file_mode(bytes.to_vec(), meta.mode())))
    }
    #[cfg(not(unix))]
    {
        let _ = bytes;
        Err(pending())
    }
}
fn instance(host: &Host, target: &ResolvedTarget) -> Instance {
    Instance {
        agent: target.agent.clone(),
        home: target.home.clone(),
        native_profile: target.native_profile.clone(),
        version: host.versions.get(&target.id).cloned(),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    }
}
/// (connection, secret ID) of every secret `m` asks for.
fn uses(m: &ResolvedMcp) -> Vec<(String, String)> {
    let ids = secret_ids(&m.fields).into_iter();
    ids.map(|id| (m.id.clone(), id)).collect()
}
impl Batch {
    pub fn read(env: &ServiceEnv, host: Rc<Host>) -> Result<Self> {
        Self::read_when(env, host, When::Now)
    }
    pub fn read_when(env: &ServiceEnv, host: Rc<Host>, when: When) -> Result<Self> {
        let device_error = || reason("device_or_library");
        if host.adapters.user_home() != env.home() {
            return Err(device_error());
        }
        Vault::open(env)?;
        let local = local_inputs(env).map_err(|_| device_error())?;
        let repo: Repo = super::super::parse(&local[0])?;
        let mut cfg: crate::format_v1::Local = super::super::parse(&local[1])?;
        if let When::Following(layout) = when {
            cfg.layout = layout.to_owned();
        }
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
            || (device.hold.is_some() && !matches!(when, When::Trusted | When::Relisted))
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
        if head != anchor.commit {
            return Err(Code::PlanChanged.err(WAIT));
        }
        if staging.worktree_head(&root)?.as_ref() != Some(&head) {
            let e = Code::PlanChanged.err(WAIT);
            return Err(e.details(json!({ "reason": BEHIND })));
        }
        let (mut entries, mut laid_out) = (BTreeMap::new(), BTreeSet::new());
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
                if file.path.starts_with("layouts/") {
                    laid_out.extend(landings(bytes));
                }
                entries.insert(
                    file.path.clone(),
                    RepoEntry::of(bytes, file.mode == "100755"),
                );
            }
        }
        let dirty = |_| reason(DIRTY);
        let library = Library::open(&root).map_err(dirty)?;
        let paths = crate::format_v1::inventory(&root).map_err(dirty)?;
        if paths.iter().any(|p| !entries.contains_key(p)) {
            let e = Code::PlanChanged.err(WAIT);
            return Err(e.details(json!({ "reason": DIRTY })));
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
        // No release was given for a value nobody has yet, nor for a list nobody made yet.
        if let When::Renewed(ids) = when {
            let replaced = ciphers.iter_mut().filter(|(id, _)| ids.contains(*id));
            replaced.for_each(|(_, sha256)| sha256.clear());
        }
        let trusted = match when {
            When::Relisted => "",
            _ => &approval.list,
        };
        let mut result = Self {
            routes: vec![],
            stopped: vec![],
            asleep: BTreeSet::new(),
            written_back: BTreeSet::new(),
            here: BTreeSet::new(),
            laid_out,
            ahead: vec![],
            effective: effective::Ledger::load(env.paths(), &Writer::new(env.paths()))
                .map_err(|_| reason("effective_ledger"))?,
            device: digest_json(&(
                &approval.remote,
                &repo.repo_id,
                &repo.device,
                &approval.public,
                device.backend,
            ))?,
            list: digest_json(&(trusted, approval.generation))?,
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
            local: digest_json(&(
                trusted,
                approval.generation,
                &approval.remote,
                &repo.repo_id,
                &repo.device,
                &approval.public,
                device.backend,
            ))?,
            ciphers,
        };
        let view = library
            .reviewed(&result.inventory)
            .map_err(dirty)?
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
        let takeover = load_state(env.paths()).map_err(|_| reason("takeover_state"))?;
        let mut everywhere = BTreeMap::new();
        for target in expansion.ready().filter_map(|l| l.ready()) {
            let at = instance(&host, target);
            let live = &result.effective.ledger;
            match Standing::of(live, &takeover, &target.id, &at) {
                Standing::GivenBack | Standing::NotStarted | Standing::Abandoned => {
                    result.asleep.insert(target.id.clone());
                }
                Standing::WrittenBack => {
                    result.written_back.insert(target.id.clone());
                }
                Standing::Open | Standing::Lost => {}
            }
            result.here.insert(target.id.clone());
            everywhere.insert(target.id.clone(), at);
        }
        // Each landing says what it wants where. What cannot be judged stops there.
        let mut places: BTreeMap<At, Vec<Taker>> = BTreeMap::new();
        let mut stopped = Vec::new();
        for landing in expansion.ready() {
            let Some(target) = landing.ready() else {
                continue;
            };
            let mut stop = |server: Option<String>, uses, error| {
                stopped.push(Stopped {
                    target: target.id.clone(),
                    server,
                    uses,
                    unsettled: unsettled(&error),
                    error: diagnostic(error),
                })
            };
            match result.taken(env, &host, &view, &expansion, target, landing) {
                Err(e) => {
                    let live = result.effective.ledger.landings.get(&target.id);
                    let known = live.into_iter().flat_map(|l| &l.target.mcp);
                    stop(None, known.flat_map(uses).collect(), e)
                }
                Ok(found) => {
                    for (m, taker) in found {
                        match taker {
                            Ok((at, taker)) => places.entry(at).or_default().push(taker),
                            Err(e) => stop(Some(m.id.clone()), uses(&m), e),
                        }
                    }
                }
            }
        }
        let readers = Readers::live(&host.adapters, &result.effective.ledger);
        let live = &result.effective.ledger;
        let released = Released::new(live, &host.adapters, env.paths(), Some(env));
        let mut routes = Vec::new();
        let dir = result.staging.dir().to_path_buf();
        let commit = result.head.clone();
        let mut history = History::new(&dir, &commit);
        // Whoever reads the files once every landing is applied.
        let live = result.effective.ledger.landings.iter();
        let live = live.map(|(id, l)| (id, &l.instance));
        let open = |(id, _): &(&String, &Instance)| !result.asleep.contains(*id);
        let open = everywhere.iter().filter(open);
        let open = open.map(|(id, at)| (id.clone(), at.clone())).collect();
        let onlookers = match places.is_empty() {
            true => vec![],
            false => {
                let live = &result.effective.ledger;
                onlookers::besides(env, &expansion, live, &open, &owned)?
            }
        };
        let agent_of = |id: &String| {
            let live = result.effective.ledger.landings.get(id);
            let at = everywhere.get(id).or(live.map(|l| &l.instance))?;
            Some(at.agent.clone())
        };
        let beside = |path: &Path, readers: &BTreeSet<String>| {
            let agents: BTreeSet<String> = readers.iter().filter_map(agent_of).collect();
            let agents = agents.iter().map(String::as_str).collect();
            // Of one agent's profiles that read the same file those that are written come last, and
            // say so.
            let all = onlookers.iter().rev();
            all.filter_map(|o| {
                let seen = o.meets(path, &agents)?;
                let state = match o.written {
                    true => "Continuo 也在写它",
                    false => "Continuo 现在不写它",
                };
                let words = format!("{}（{state}；{}）", agent_name(&o.agent), seen.words());
                Some(digest_json(&o.told(seen)).map(|id| (id, words)))
            })
            .collect::<Result<BTreeMap<_, _>>>()
        };
        let everywhere = Readers::new(&host.adapters, live.chain(&everywhere));
        for ((path, pointer), takers) in places {
            let (asleep, takers): (Vec<_>, Vec<_>) = takers
                .into_iter()
                .partition(|t| result.asleep.contains(&t.target.id));
            let mut groups: BTreeMap<String, Vec<Taker>> = BTreeMap::new();
            for t in asleep {
                groups.entry(digest_json(&t.asks)?).or_default().push(t);
            }
            for group in groups.into_values() {
                let ids: Vec<_> = (group.iter())
                    .map(|t| (t.target.id.clone(), uses(&t.asks.mcp)))
                    .collect();
                let server = group[0].asks.mcp.id.clone();
                let at = (path.clone(), pointer.clone());
                let others = everywhere.of(&path, None);
                let beside = beside(&path, &others)?;
                let open: Vec<&Taker> = takers.iter().filter(|t| t.active).collect();
                let others = (others, beside);
                match result.ahead(library.common(), &mut history, at, group, &open, others) {
                    Ok(route) => result.ahead.push(route),
                    Err(e) => stopped.extend(ids.into_iter().map(|(target, uses)| Stopped {
                        target,
                        server: Some(server.clone()),
                        uses,
                        unsettled: false,
                        error: diagnostic(e.clone()),
                    })),
                }
            }
            if takers.is_empty() {
                continue;
            }
            let owners = owned.get(&path).cloned().unwrap_or_default();
            let others = readers.of(&path, recorded(&owners, &pointer));
            let server = takers[0].asks.mcp.id.clone();
            let everybody: BTreeSet<String> = takers
                .iter()
                .map(|t| t.target.id.clone())
                .chain(others.iter().cloned())
                .collect();
            // One that reads the file and cannot be judged may want something else there.
            let blocked = stopped.iter().find(|s| {
                everybody.contains(&s.target)
                    && !result.asleep.contains(&s.target)
                    && s.server.as_ref().is_none_or(|id| id == &server)
            });
            let wanted: Vec<_> = takers
                .iter()
                .map(|t| (t.target.id.clone(), uses(&t.asks.mcp)))
                .collect();
            let waits = blocked.is_some_and(|s| s.unsettled);
            let beside = beside(&path, &everybody)?;
            let route = match blocked {
                Some(s) => Err(about(s.error.clone(), "target", json!(s.target))),
                None => result.route(
                    env,
                    &released,
                    library.common(),
                    &mut history,
                    (path, pointer),
                    takers,
                    (others, beside),
                    owners,
                ),
            };
            match route {
                Ok(route) => routes.push(route),
                Err(e) => {
                    let error = match everybody.len() {
                        1 => diagnostic(e),
                        _ => about(diagnostic(e), "targets", json!(everybody)),
                    };
                    stopped.extend(wanted.into_iter().map(|(target, uses)| Stopped {
                        target,
                        server: Some(server.clone()),
                        uses,
                        error: error.clone(),
                        unsettled: waits,
                    }));
                }
            }
        }
        result.routes = routes;
        result.stopped = stopped;
        view.recheck()?;
        result.recheck(env)?;
        Ok(result)
    }

    /// The connections with a secret one landing takes, each with where it goes.
    #[allow(clippy::type_complexity)]
    fn taken(
        &self,
        env: &ServiceEnv,
        host: &Host,
        view: &Reviewed<'_>,
        expansion: &single::Expansion,
        target: &ResolvedTarget,
        landing: &single::Landing,
    ) -> Result<Vec<(ResolvedMcp, Result<(At, Taker)>)>> {
        // Composition already narrows `x` to the selected agent's flat options (B5), the
        // only members B3's codec accepts.
        let mut resolved = match compose::resolve_at(
            view,
            target.clone(),
            None,
            &expansion.vars,
            Some(env.home()),
        ) {
            // A landing stopped by an encrypted entry has nothing to release; the
            // others do not wait for it.
            Err(e) if sealed::refused(&e) => return Ok(vec![]),
            composed => composed?.target,
        };
        let connections: Vec<ResolvedMcp> = std::mem::take(&mut resolved.mcp)
            .into_iter()
            .filter(|m| !mcp_codec::find_secret_handles(&m.fields).is_empty())
            .collect();
        if connections.is_empty() {
            return Ok(vec![]);
        }
        let AdapterStatus::Available(adapter) = host.adapters.resolve(&resolved.agent) else {
            return Ok(vec![]);
        };
        let instance = instance(host, &resolved);
        // Where a secret goes depends on the version; one slow answer must not cost a release.
        if host.adapters.silent(&instance) {
            return Err(Code::ProbeFailed
                .err("用这个连接的 agent 这次没答上来版本，什么都没做，请再试一次"));
        }
        let Some(codec) = adapter.mcp_codec(instance.version.as_deref()) else {
            return Ok(vec![]);
        };
        resolved.install = host
            .adapters
            .skill_install(&instance, landing.requested_install)
            .map_err(|_| reason("plan_blocked"))?;
        // C3 writes exactly one structured member. Do not plan anything else when releasing a
        // secret, so that nothing else can stop it either.
        resolved.always.clear();
        resolved.on_demand.clear();
        resolved.skills.clear();
        Ok(connections
            .into_iter()
            .map(|m| {
                resolved.mcp = vec![m.clone()];
                let taker = self.taker(env, host, &instance, &codec, &resolved);
                (m, taker)
            })
            .collect())
    }

    /// What `target`, with this one connection, wants and where.
    fn taker(
        &self,
        env: &ServiceEnv,
        host: &Host,
        instance: &Instance,
        codec: &McpCodec,
        target: &ResolvedTarget,
    ) -> Result<(At, Taker)> {
        let [m] = target.mcp.as_slice() else {
            return Err(pending());
        };
        let destination::Destination {
            display,
            mut slots,
            references,
        } = destination::parse(m)?;
        let rendered = host
            .adapters
            .render(instance, target)
            .map_err(|_| unplanned(env, host, instance, codec))?;
        if rendered.plan.blocked() || !rendered.secrets.is_empty() || rendered.instance.read_only {
            return Err(unplanned(env, host, instance, codec));
        }
        let member = codec.server_pointer(&m.id);
        let mut ops = rendered
            .plan
            .ops
            .iter()
            .filter(|o| o.op.locator().as_ref() == Some(&member));
        let op = ops.next().ok_or_else(pending)?.clone();
        if ops.next().is_some() {
            return Err(pending());
        }
        let rule = rendered
            .scope
            .fields
            .iter()
            .find(|f| f.path == op.op.path() && f.format == codec.format)
            .ok_or_else(pending)?
            .clone();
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
        for slot in &mut slots {
            if let Some(name) = host.variables.get(&(target.id.clone(), slot.id.clone())) {
                slot.prefer_reference(codec, &mut symbolic.fields, name)?;
            }
        }
        let last = codec.encode(&symbolic, None, extra.as_ref())?;
        if !last.unsupported.is_empty() {
            return Err(pending());
        }
        let key = EntryKey::new(&target.id, EntrySlot::Mcp, &m.id);
        let live = &self.effective.ledger;
        let active = match live.landings.get(&target.id) {
            // What it has on record is from before.
            Some(_) if self.asleep.contains(&target.id) => false,
            Some(landing) => {
                live.state(&key) == effective::State::Effective
                    && effective::identity(&landing.instance, &landing.target)?
                        == effective::identity(instance, target)?
                    && landing.target.mcp.iter().any(|old| old == m)
            }
            None => false,
        };
        let at = (path.clone(), pointer.clone());
        let taker = Taker {
            target: target.clone(),
            active,
            display,
            asks: Asks {
                mcp: m.clone(),
                op,
                codec: codec.clone(),
                rule,
                slots,
                references,
                program,
                entry: last.entry,
                version: instance.version.clone(),
            },
        };
        Ok((at, taker))
    }

    /// The place as this machine has it now, for everybody who reads it.
    #[allow(clippy::too_many_arguments)]
    fn route(
        &self,
        env: &ServiceEnv,
        released: &Released<'_>,
        common: &str,
        history: &mut History,
        (path, pointer): At,
        takers: Vec<Taker>,
        (mut others, beside): (BTreeSet<String>, BTreeMap<String, String>),
        owners: Vec<Fragment>,
    ) -> Result<Route> {
        let (mut bindings, mut all) = (BTreeMap::new(), BTreeMap::new());
        for t in &takers {
            let how = bound(&t.target, &t.asks.mcp, common, history)?;
            let live = t.active.then(|| how.now.clone());
            bindings.insert(t.target.id.clone(), live);
            all.insert(t.target.id.clone(), how);
        }
        let live: Vec<&Taker> = takers.iter().filter(|t| t.active).collect();
        if let Some(differs) = differences(&live)? {
            // A shared file cannot get its command from just one profile.
            for t in &live {
                if let Some(info) = t
                    .asks
                    .program
                    .info
                    .as_ref()
                    .filter(|p| p.selected.is_none())
                {
                    let error =
                        program::missing(&info.command, "共用此配置的落点还没选程序，请统一选择");
                    let error = about(error, "program", json!(info));
                    return Err(about(error, "target", json!(t.target.id)));
                }
            }
            return Err(about(reason("readers_differ"), "differs", json!(differs)));
        }
        let active = !live.is_empty();
        let before = native(env, &path).map_err(|e| match why(&e) {
            "native_mode" => e,
            _ => reason("native_mode"),
        })?;
        // Landings whose live version is another one have no say in what is there.
        let index = takers.iter().position(|t| t.active).unwrap_or(0);
        let Taker { display, asks, .. } = takers.into_iter().nth(index).ok_or_else(pending)?;
        transforms::unambiguous(&asks.op.op, before.as_ref())?;
        let current = transforms::fragment_sha256(&asks.op.op, before.as_ref())
            .map_err(|_| reason("native_format"))?;
        let owner = owners.iter().find(|f| f.locator.as_ref() == Some(&pointer));
        others.retain(|id| !bindings.get(id).is_some_and(Option::is_some));
        let known = recorded(&owners, &pointer);
        let written = owner.and_then(|f| f.sha256.as_ref());
        let mut intact = written == current.as_ref();
        let (mut by_hand, mut elsewhere, mut draft) = (Vec::new(), Vec::new(), false);
        // The person was faster and wrote another value of the secret there, and changed nothing
        // else: a release writes this member anyway.
        if let Some(f) = known.filter(|_| !intact && active) {
            if let Found::Unsure(unsure) = released.found(&path, f, &Ok(before.clone())) {
                if unsure.again() {
                    intact = true;
                    (by_hand, elsewhere) = unsure.split();
                    draft = unsure.draft();
                }
            }
        }
        let why = if !intact {
            Some(match written {
                None => "own",
                Some(_) => "edited",
            })
        } else {
            let here = |f: &Fragment| {
                let mut all = bindings.iter().filter(|(_, how)| how.is_some());
                all.all(|(id, _)| f.readers.contains(id))
            };
            known.is_some_and(|f| !here(f)).then_some("not_applied")
        };
        if let Some(why) = why {
            let e = about(reason("native_changed"), "path", json!(path));
            return Err(about(e, "why", json!(why)));
        }
        let fingerprint = self.fingerprint(&path, &pointer, &asks)?;
        Ok(Route {
            server: asks.mcp.id.clone(),
            takers: bindings,
            bound: all,
            others,
            beside,
            path,
            pointer,
            asks,
            display,
            fingerprint,
            before,
            by_hand,
            draft,
            elsewhere,
            owners,
            current: digest_json(&current)?,
            ahead: false,
        })
    }

    /// The place as it is once the landings of `group`, which all want the same, are applied
    /// where `open` have it already. Whatever is in the file now: the person sees what becomes
    /// of that when they apply.
    fn ahead(
        &self,
        common: &str,
        history: &mut History,
        (path, pointer): At,
        group: Vec<Taker>,
        open: &[&Taker],
        (mut others, beside): (BTreeSet<String>, BTreeMap<String, String>),
    ) -> Result<Route> {
        let all: Vec<&Taker> = group.iter().chain(open.iter().copied()).collect();
        if let Some(differs) = differences(&all)? {
            return Err(about(reason("readers_differ"), "differs", json!(differs)));
        }
        let (mut takers, mut bounds) = (BTreeMap::new(), BTreeMap::new());
        for t in &all {
            let how = bound(&t.target, &t.asks.mcp, common, history)?;
            takers.insert(t.target.id.clone(), Some(how.now.clone()));
            bounds.insert(t.target.id.clone(), how);
        }
        others.retain(|id| !takers.contains_key(id));
        let first = group.into_iter().next().ok_or_else(pending)?;
        let Taker { display, asks, .. } = first;
        Ok(Route {
            server: asks.mcp.id.clone(),
            fingerprint: self.fingerprint(&path, &pointer, &asks)?,
            takers,
            bound: bounds,
            others,
            beside,
            path,
            pointer,
            asks,
            display,
            before: None,
            by_hand: vec![],
            draft: false,
            elsewhere: vec![],
            owners: vec![],
            current: digest_json(&"ahead")?,
            ahead: true,
        })
    }

    /// Everything a release is about: another one of any of it needs a new release.
    fn fingerprint(&self, path: &Path, pointer: &str, asks: &Asks) -> Result<String> {
        digest_json(&("by set", self.rests_on(path, pointer, asks)?))
    }

    /// Digest of the connection as it goes into the file, with everything of the library and of
    /// this machine it rests on. How it comes to each landing is said in [`place::Bound`].
    fn rests_on(&self, path: &Path, pointer: &str, asks: &Asks) -> Result<String> {
        let keys = asks
            .slots
            .iter()
            .map(|s| self.ciphers.get(&s.id).ok_or_else(pending))
            .collect::<Result<Vec<_>>>()?;
        // Detect a changed-then-reverted Git destination even if no process
        // was running while the intermediate version was current.
        let mcp_path = format!("mcp/{}.toml", asks.mcp.id);
        let cipher_paths: Vec<_> = asks
            .slots
            .iter()
            .map(|s| format!("secrets/{}.age", s.id))
            .collect();
        let mut paths = vec![mcp_path.as_str(), LIST];
        paths.extend(cipher_paths.iter().map(String::as_str));
        let program_paths = asks.program.history_paths();
        paths.extend(program_paths.iter().map(String::as_str));
        let touch = self.touched(&paths)?;
        digest_json(&(&self.local, path, pointer, asks, keys, touch))
    }

    /// The commits that changed one of `paths`: all of them, independently of author dates and
    /// traversal order. A later revert adds to this set.
    fn touched(&self, paths: &[&str]) -> Result<BTreeSet<String>> {
        let mut args = vec!["rev-list", "--full-history", &self.head, "--"];
        args.extend(paths);
        let history = Git::default().run(self.staging.dir(), &args, None)?;
        let history = std::str::from_utf8(&history).map_err(|_| pending())?;
        Ok(history.lines().map(str::to_owned).collect())
    }

    /// What a release of `route` rests on now.
    pub fn basis(&self, route: &Route) -> Result<Basis> {
        let asks = &route.asks;
        let mut secrets = BTreeMap::new();
        let each = |of: fn(&place::Bound) -> &String| {
            let all = route.bound.iter();
            all.map(|(id, bound)| (sha256_hex(id.as_bytes()), of(bound).clone()))
                .collect()
        };
        for slot in &asks.slots {
            let cipher = self.ciphers.get(&slot.id).ok_or_else(pending)?;
            secrets.insert(sha256_hex(slot.id.as_bytes()), cipher.clone());
        }
        let mcp_path = format!("mcp/{}.toml", asks.mcp.id);
        let program_paths = asks.program.history_paths();
        let mut paths = vec![mcp_path.as_str()];
        paths.extend(program_paths.iter().map(String::as_str));
        Ok(Basis {
            device: self.device.clone(),
            list: self.list.clone(),
            connection: digest_json(&(
                &asks.mcp,
                &asks.op,
                &asks.codec,
                &asks.rule,
                &asks.slots,
                &asks.entry,
            ))?,
            program: digest_json(&asks.program)?,
            version: digest_json(&asks.version)?,
            edits: digest_json(&self.touched(&paths)?)?,
            readers: ledger::readers(route)?,
            layouts: each(|bound| &bound.layout),
            sets: each(|bound| &bound.sets),
            secrets,
        })
    }

    /// The secret `id` as the library has it now, encrypted.
    pub fn cipher(&self, id: &str) -> Result<Vec<u8>> {
        let path = format!("secrets/{id}.age");
        let bytes = (self.staging.show(&self.head, &path)?).ok_or_else(pending)?;
        match self.ciphers.get(id) == Some(&sha256_hex(&bytes)) {
            true => Ok(bytes),
            false => Err(pending()),
        }
    }

    /// Where the secrets of `target` go, now or once it is applied.
    pub fn of(&self, target: &str) -> &[Route] {
        match self.asleep.contains(target) {
            true => &self.ahead,
            false => &self.routes,
        }
    }

    /// The connection of `target` that takes secret `id`, among [`Self::of`]: `entry`, or the
    /// only one there is.
    pub fn find(&self, target: &str, id: &str, entry: Option<&str>) -> Result<usize> {
        let asked = |server: &str| entry.is_none_or(|e| e == server);
        let taken = |r: &Route| {
            let mut slots = r.asks.slots.iter();
            asked(&r.server) && r.takers.contains_key(target) && slots.any(|s| s.id == id)
        };
        let routes = self.of(target);
        let found = routes.iter().position(taken);
        // What cannot be judged now takes it too.
        let mine = |s: &&Stopped| s.target == target;
        let stopped = self.stopped.iter().filter(mine).flat_map(|s| {
            let uses = s.uses.iter().filter(|(e, used)| used == id && asked(e));
            uses.map(move |(server, _)| (server, &s.error))
        });
        let stopped: Vec<_> = stopped.collect();
        let mut servers: BTreeSet<&String> = stopped.iter().map(|(server, _)| *server).collect();
        servers.extend(routes.iter().filter(|r| taken(r)).map(|r| &r.server));
        if servers.len() > 1 {
            return Err(ambiguous(servers));
        }
        let Some(i) = found else {
            let why = stopped.first();
            let why = why.map(|(server, e)| about((*e).clone(), "entry", json!(server)));
            return Err(why.unwrap_or_else(|| {
                let e = about(reason("no_route"), "entry", json!(entry));
                match self.here.contains(target) {
                    true => e,
                    false => about(e, "why", json!("not_here")),
                }
            }));
        };
        let route = &routes[i];
        if route.takers[target].is_none() {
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
    /// Everything `routes` rest on is still what it was when this was read.
    pub fn check_release<'r>(
        &self,
        env: &ServiceEnv,
        routes: impl IntoIterator<Item = &'r Route>,
    ) -> Result<()> {
        self.recheck(env)?;
        Library::open(&self.repo)?.reviewed(&self.inventory)?;
        let mut routes = routes.into_iter();
        routes.try_for_each(|route| route.asks.program.recheck(env))
    }
    pub fn materialize(
        &self,
        lock: &TxLock,
        route: &Route,
        writes: &mut private::Writes,
    ) -> Result<String> {
        let (after, digest) = self.filled(lock, route, &route.before)?;
        let installed = digest_json(&digest)?;
        let mut fragments = route.owners.clone();
        fragments.retain(|f| f.locator.as_ref() != Some(&route.pointer));
        fragments.push(Fragment {
            locator: Some(route.pointer.clone()),
            sources: route.asks.op.sources.clone(),
            readers: route.recorded(),
            sha256: digest,
            mode: None,
        });
        writes.0.changes.push(FileChange {
            path: route.path.clone(),
            before: route.before.clone(),
            after: Some(after),
            fragments,
        });
        Ok(installed)
    }

    /// `node` with the connection of `route` and the secrets in it, and the digest of that
    /// member.
    pub fn filled(
        &self,
        lock: &TxLock,
        route: &Route,
        node: &Option<NodeState>,
    ) -> Result<(NodeState, Option<String>)> {
        let mut op = private::Op(route.asks.op.op.clone());
        let FileOp::StructKey { value, .. } = &mut op.0 else {
            return Err(pending());
        };
        let entry = value.insert(route.asks.entry.clone());
        let mut expected = Vec::new();
        let mut lost = false;
        if route.asks.slots.iter().any(|s| s.variable.is_none()) {
            let key = identity::load(lock, self.backend, &self.account, false)?;
            if key.to_public().to_string() != self.public {
                return Err(pending());
            }
            for slot in route.asks.slots.iter().filter(|s| s.variable.is_none()) {
                let secret = envelope::decrypt(&self.cipher(&slot.id)?, &key)?;
                expected.push((slot, sha256_hex(&secret)));
                let text = std::str::from_utf8(&secret).map_err(|_| pending())?;
                let around = route.asks.entry.to_string();
                lost |= known::common([&around, &route.pointer], text);
                slot.fill(&route.asks.codec, entry, text)?;
            }
        }
        if !mcp_codec::find_secret_handles(entry).is_empty() {
            return Err(pending());
        }
        let mut after = private::Node(transforms::materialize(&op.0, node.as_ref())?);
        let Some(NodeState::File { mode, content }) = &mut after.0 else {
            return Err(pending());
        };
        *mode = 0o600;
        // A future B3 import must turn every released value back into a
        // handle. In particular an arbitrary query/header name may not
        // match B3's sensitive-name rules. Do not persist such a value.
        if !expected.is_empty() {
            let mut ledger = SecretLedger::new();
            let prefix = format!("{}/", route.pointer);
            let filtered = filter_structured_file(&route.asks.rule, content, &mut ledger);
            let filtered = filtered.and_then(|f| {
                // Every released value inside this connection must not appear anywhere outside
                // it, including inside another connection's unrecognized header/env/arg.
                let released_values: Vec<Vec<u8>> = ledger
                    .records()
                    .iter()
                    .filter(|r| {
                        r.pointer.starts_with(&prefix)
                            && expected.iter().any(|(_, sha)| sha == &r.value_sha256)
                    })
                    .filter_map(|r| ledger.raw_value(&r.handle).map(|v| v.as_bytes().to_vec()))
                    .collect();
                let contains_released = |haystack: &[u8]| {
                    released_values.iter().any(|v| {
                        v.len() >= 8 && haystack.windows(v.len()).any(|w| w == v.as_slice())
                    })
                };
                let outside_uncertain = ledger.records().iter().any(|r| {
                    r.uncertain
                        && !r.pointer.starts_with(&prefix)
                        && (expected.iter().any(|(_, sha)| sha == &r.value_sha256)
                            || ledger.raw_value(&r.handle).is_some_and(|raw| {
                                ledger.leaks_into(raw.as_bytes())
                                    || contains_released(raw.as_bytes())
                            }))
                });
                match ledger.leaks_into(&f.bytes)
                    || contains_released(&f.bytes)
                    || outside_uncertain
                {
                    true => Err(pending()),
                    false => Ok(()),
                }
            });
            filtered.map_err(|e| match lost {
                true => too_common(route),
                false => in_plain_sight(route, node, &ledger).unwrap_or(e),
            })?;
            // Batch re-import additionally recognises portable paths and native
            // interpolation. Both adapter views must hide this exact slot.
            let mut intake = SecretLedger::new();
            filter_structured_file_with_uncertain(
                &route.asks.rule,
                content,
                &mut intake,
                lock.guard().home(),
            )
            .map_err(|_| pending())?;
            for (slot, digest) in expected {
                let pointer = slot.pointer(&route.asks.codec, &route.pointer)?;
                for view in [&ledger, &intake] {
                    if !view
                        .records()
                        .iter()
                        .any(|r| r.pointer == pointer && r.value_sha256 == digest)
                    {
                        return Err(if lost { too_common(route) } else { pending() });
                    }
                }
            }
        }
        let digest = transforms::fragment_sha256(&op.0, after.0.as_ref())?;
        Ok((after.0.take().ok_or_else(pending)?, digest))
    }
}

fn too_common(route: &Route) -> crate::Error {
    Code::Blocked
        .err(format!(
            "连接「{}」的密钥太短或太常见，{} 里别的文字也会和它一样，放行以后分不清哪里是密钥，所以没有放行。换一个密钥（命令行是 secret.set 和 secret.publish），再放行",
            route.server,
            route.path.display()
        ))
        .details(json!({
            "reason": keep::COMMON, "path": route.path, "entry": route.server,
        }))
}

/// The value of a secret stands in the file where nothing says it is one, as the text of
/// another connection: once released it could not be told from what the person wrote there.
fn in_plain_sight(
    route: &Route,
    node: &Option<NodeState>,
    ledger: &SecretLedger,
) -> Option<crate::Error> {
    let Some(NodeState::File { content, .. }) = node else {
        return None;
    };
    let text = std::str::from_utf8(content).ok()?;
    let (all, _) = route.pointer.rsplit_once('/')?;
    let secret = |key: &Key| {
        let mut records = ledger.records().iter();
        key.within(&route.pointer)
            || !key.name && records.any(|r| !r.uncertain && r.pointer == key.at)
    };
    let mut lines = BTreeSet::new();
    for record in ledger
        .records()
        .iter()
        .filter(|r| r.pointer.starts_with(&format!("{}/", route.pointer)))
    {
        let value = ledger.raw_value(&record.handle)?.as_bytes();
        let spots = spots(
            route.asks.rule.format,
            text,
            std::str::from_utf8(value).ok()?,
        );
        let plain = spots
            .iter()
            .filter(|s| (s.keys.iter()).any(|key| key.within(all) && !secret(key)));
        lines.extend(plain.map(|s| s.line));
    }
    (!lines.is_empty()).then(|| {
        Code::Blocked
            .err(format!(
                "{} 第 {} 行有和密钥同样的内容，但那里看不出是密钥，放行以后没法替你收干净，所以没有放行。把这几行里的那一份删掉或者改掉，再试一次",
                route.path.display(),
                numbers(&lines)
            ))
            .details(json!({
                "reason": keep::REMAINS, "path": route.path, "entry": route.server, "lines": lines,
            }))
    })
}

impl Batch {
    /// Add the mapping to this place's journal, alongside the release. Use
    /// the predicted digest (never a fresh unverified snapshot) as the CAS
    /// for the next place of the same confirmation.
    pub(super) fn remember(
        &self,
        env: &ServiceEnv,
        route: &Route,
        writes: &mut private::Writes,
    ) -> Result<String> {
        use crate::v2::takeover::verify::read_node;
        let Some(info) = route.asks.program.info.as_ref().filter(|p| !p.fixed) else {
            return Ok(self.inputs.clone());
        };
        let current = host(env)?;
        let takers = route.takers.iter().filter(|(_, live)| live.is_some());
        if takers.clone().all(|(target, _)| {
            current
                .programs
                .get(&(target.clone(), info.command.clone()))
                == info.selected.as_ref()
        }) {
            return Ok(self.inputs.clone());
        }
        let path = env.paths().config_dir().join("programs.toml");
        let before = read_node(env.guard(), &path)?;
        let text = match &before {
            Some(NodeState::File { content, .. }) => {
                Some(std::str::from_utf8(content).map_err(|_| pending())?)
            }
            None => None,
            _ => return Err(pending()),
        };
        let local = local_inputs(env)?;
        if digest_json(&(&local, text.map(|s| sha256_hex(s.as_bytes()))))? != self.inputs {
            return Err(Code::PlanChanged.err(WAIT));
        }
        let selected = info
            .selected
            .as_ref()
            .and_then(|p| p.to_str())
            .ok_or_else(pending)?;
        let mut doc: toml_edit::DocumentMut =
            text.unwrap_or_default().parse().map_err(|_| pending())?;
        let mut changed = false;
        for (target, _) in takers {
            let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
            for key in ["programs", target.as_str()] {
                table = table
                    .entry(key)
                    .or_insert(toml_edit::table())
                    .as_table_like_mut()
                    .ok_or_else(pending)?;
            }
            if table.get(&info.command).and_then(toml_edit::Item::as_str) != Some(selected) {
                table.insert(&info.command, toml_edit::value(selected));
                changed = true;
            }
        }
        if !changed {
            return Ok(self.inputs.clone());
        }
        let bytes = doc.to_string().into_bytes();
        let inputs = digest_json(&(&local, Some(sha256_hex(&bytes))))?;
        writes.0.changes.push(FileChange {
            path,
            before,
            after: Some(NodeState::file_mode(bytes, 0o600)),
            fragments: vec![],
        });
        Ok(inputs)
    }
}
