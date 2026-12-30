//! B7's source bytes and private inputs stay in the host. The service carries
//! only a selection and digest across the local confirmation boundary.
use super::{
    import_ops::{self, approve_roots, check_scope, instances_at},
    repo_ops::{approved_remote, downcast, text},
    state::{
        active, check_commit_identity, checked, expand_path, local_toml, trusted_staging,
        write_private, PendingImport, DEFAULT_LAYOUT,
    },
    targets, vendor_ops, Ctx, Prepared, ServiceEnv, Tx,
};
use crate::{
    v2::{
        adapter,
        contract::{
            caller::Origin, digest_json, Code, Confirmation, Instance, RepoBlob, RepoFileChange,
            TxLock,
        },
        git::publish::Staging,
        import::batch::{Batch, Destination, Preview, Selection, Source},
        layout::single::{self, bind, Conflict, Expansion, ImportedRoot, Role, Status},
        secrets::publish::Vault,
        writer::Writer,
    },
    Error, Result,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Where this machine's library stores a batch. Judged once per plan and part of the context
/// its digest and the confirmation are bound to: another way, another repository or another
/// verified commit there is another plan, and the commit does only what was confirmed.
#[derive(Debug, Clone, Serialize)]
struct Store {
    way: Way,
    /// The approved repository, `None` before one is connected.
    destination: Option<String>,
    /// The last commit verified there.
    base: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
enum Way {
    /// An approved remote that already holds this library: committed and pushed together.
    Push(String),
    /// No remote yet, or nothing pushed to it yet: a local commit. A later `sync.run` pushes it,
    /// with the same destination review and full history scan as every first push.
    Local { remote: bool },
}

impl Store {
    fn of(s: &Staging) -> Result<Self> {
        let base = s.anchor()?;
        Ok(Self {
            way: match s.remote()? {
                Some(url) if base.is_some() => Way::Push(url),
                remote => Way::Local {
                    remote: remote.is_some(),
                },
            },
            destination: s.destination()?,
            base,
        })
    }

    fn pushes(&self) -> bool {
        matches!(self.way, Way::Push(_))
    }
}

/// Chosen items this machine cannot store without a private repository, by why. A device-only
/// secret counts too: the repository's secret list names it, and that list is only ever
/// published together with the recipients.
#[derive(Debug, Default, Serialize)]
struct NeedsRemote {
    /// Secrets that would be synchronized as ciphertext.
    synced_secrets: Vec<Value>,
    /// Secrets kept in this device's keychain.
    local_secrets: Vec<Value>,
    /// Notes and skills encrypted as a whole.
    encrypted: Vec<Value>,
}

impl NeedsRemote {
    fn of(p: &Preview) -> Self {
        let mut out = Self::default();
        for row in &p.items {
            let Some(choice) = p.choices.get(&row.key) else {
                continue;
            };
            let item = json!({"key": row.key, "kind": row.kind, "id": choice.id});
            for (route, list) in [
                (Destination::Encrypted, &mut out.synced_secrets),
                (Destination::LocalOnly, &mut out.local_secrets),
            ] {
                let fields: Vec<&str> = row
                    .secrets
                    .iter()
                    .filter(|f| choice.route_for(f) == Some(route))
                    .map(|f| f.field.as_str())
                    .collect();
                if !fields.is_empty() {
                    let mut item = item.clone();
                    item["fields"] = json!(fields);
                    list.push(item);
                }
            }
            if choice.encrypt {
                out.encrypted.push(item);
            }
        }
        out
    }

    fn kinds(&self) -> [(&'static str, &[Value]); 3] {
        [
            ("要同步的密钥", &self.synced_secrets),
            ("仅本机的密钥", &self.local_secrets),
            ("要加密的内容", &self.encrypted),
        ]
    }

    fn is_empty(&self) -> bool {
        self.kinds().iter().all(|(_, items)| items.is_empty())
    }

    fn refusal(&self, remote: bool) -> crate::Error {
        let listed: Vec<String> = self
            .kinds()
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(kind, items)| {
                let ids: Vec<&str> = items.iter().filter_map(|i| i["id"].as_str()).collect();
                format!("{kind}：{}", ids.join("、"))
            })
            .collect();
        let (connect, next) = if remote {
            ("先执行一次 sync.run 完成首次推送", "sync.run")
        } else {
            ("先连接私有仓并完成首次推送", "repo.remote")
        };
        Code::Blocked
            .err(format!(
                "这一批里有内容必须先有私有仓才能保存，什么都没有写入。{}。请{connect}；或者这次不选这几项，让它们只留在本机原来的配置里。",
                listed.join("；")
            ))
            .details(json!({
                "reason": "private_remote_required",
                "needs_remote": self,
                "next": next,
            }))
    }
}

fn invalid() -> crate::Error {
    Code::InvalidParams.err("invalid batch selection or source")
}

/// Review B M1: the layout this machine follows (or `default` on a machine that follows none)
/// binds every imported root to the persona its content is filed under, in the same commit; a
/// machine without `local.toml` then follows that layout. `store` is where all of it goes.
#[derive(Debug, Clone)]
struct Landings {
    layout: String,
    /// Bindings this batch adds to the layout.
    added: Vec<String>,
    /// Landings of existing bindings that get the persona they were missing.
    filled: Vec<String>,
    /// Landings that are new here: of added bindings and of added profiles.
    fresh: Vec<String>,
    /// Existing bindings that say something else. The batch waits until they are settled.
    conflicts: Vec<Conflict>,
    /// No `local.toml` yet: the batch selects `layout` on this machine.
    selects: bool,
    store: Store,
    /// The layout as it will be on this machine.
    planned: Expansion,
    sources: Vec<SourceView>,
    refused: Vec<Refused>,
    /// What was found for each third-party skill the person named a folder for.
    vendors: Vec<Value>,
}

/// What the preview says about one ticked root.
#[derive(Debug, Clone, Serialize)]
struct SourceView {
    agent: String,
    root: String,
    native_profile: Option<String>,
    /// The persona set its content is suggested for; `None`: common only.
    persona: Option<String>,
    from: PersonaFrom,
    /// Every profile of the agent reads this root, so it cannot belong to one persona.
    shared: bool,
    /// The layout has a landing for it already.
    bound: bool,
    /// Other roots that read the same skills directory.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shares_skills: Vec<String>,
    /// The one of them that directory belongs to; this root has a link to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    skills_of: Option<String>,
}

/// A ticked root this machine does not read, and why. The others go on without it.
#[derive(Debug, Clone, Serialize)]
struct Refused {
    /// Which of the sources asked for.
    source: usize,
    agent: String,
    root: String,
    native_profile: Option<String>,
    path: String,
    reason: String,
}

impl Refused {
    /// `source` is the root `agent` was asked for at, and which one of them.
    fn of(
        env: &ServiceEnv,
        source: (usize, &Path),
        agent: &str,
        profile: Option<&str>,
        e: &Error,
    ) -> Self {
        let said = |name: &str| e.details.as_ref()?.get(name)?.as_str().map(str::to_owned);
        let root = import_ops::portable(env.home(), source.1);
        Self {
            source: source.0,
            agent: agent.to_owned(),
            native_profile: profile.map(str::to_owned),
            path: said("path").unwrap_or_else(|| root.clone()),
            root,
            reason: said("reason").unwrap_or_else(|| "它不在允许读取的范围里".into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PersonaFrom {
    /// The caller said so.
    Chosen,
    /// The layout on this machine binds the root already.
    Layout,
    /// Named after the native profile.
    Profile,
    None,
}

/// Where one chosen entry lands on this machine once the batch is applied.
#[derive(Debug, Serialize)]
struct Reach<'a> {
    key: &'a str,
    id: &'a str,
    set: &'a str,
    only: &'a [String],
    targets: Vec<&'a str>,
}

impl Landings {
    /// Roots with a link to the skills directory of another one that has no landing here: they
    /// stay unwritten until it has.
    fn alone(&self, home: &Path) -> Vec<String> {
        let ready = |agent: &str, root: &str| {
            (self.planned.landings.iter())
                .filter(|l| l.agent == agent)
                .filter_map(|l| l.ready())
                .any(|t| import_ops::portable(home, &t.home) == root)
        };
        let of = |s: &SourceView| {
            let of = s.skills_of.clone().filter(|of| !ready(&s.agent, of))?;
            Some(format!(
                "{} 和 {of} 共用技能目录，布局里还没有 {of}：把那个也加进来之前，{} 先不写",
                s.root, s.root
            ))
        };
        self.sources.iter().filter_map(of).collect()
    }

    /// A landing takes the common set and its own persona; the persona increment of a shared
    /// root leaves the common entries to the root. Landings that wait or are paused count as
    /// nothing written.
    fn reach<'a>(&'a self, p: &'a Preview, common: &str) -> Vec<Reach<'a>> {
        p.choices
            .iter()
            .map(|(key, choice)| Reach {
                key,
                id: &choice.id,
                set: &choice.set,
                only: &choice.only,
                targets: self
                    .planned
                    .landings
                    .iter()
                    .filter(|l| l.status == Status::Ready)
                    .filter(|l| choice.only.is_empty() || choice.only.contains(&l.agent))
                    .filter(|l| {
                        if choice.set == common {
                            !matches!(l.role, Role::ProfileIncrement { .. })
                        } else {
                            l.target.as_ref().and_then(|t| t.persona.as_deref())
                                == Some(choice.set.as_str())
                        }
                    })
                    .map(|l| l.id.as_str())
                    .collect(),
            })
            .collect()
    }
}

/// `~/…` for a root under home; a root elsewhere has no portable target.
fn portable(home: &Path, root: &Path) -> Option<String> {
    let rest = root.strip_prefix(home).ok()?;
    let rest = rest.to_str()?;
    (!rest.is_empty()).then(|| format!("~/{rest}"))
}

/// The instance of `agent` at `root`, once everything it reads may be read.
fn readable(
    env: &ServiceEnv,
    agent: &str,
    root: &PathBuf,
    profile: Option<&str>,
) -> Result<Instance> {
    checked(env, root)?;
    let adapter = adapter::builtin(agent)?;
    let instance = instances_at(env, adapter.as_ref(), root)?
        .into_iter()
        .find(|i| i.native_profile.as_deref() == profile)
        .ok_or_else(|| Code::NotFound.err("no matching native instance at the selected root"))?;
    env.adapters().own_skills(&instance, env.guard())?;
    let scope = adapter.scope(&instance)?;
    for part in &scope.read {
        check_scope(env, part)?;
    }
    for rule in &scope.fields {
        checked(env, &rule.path)?;
    }
    Ok(instance)
}

fn with_batch<T>(
    ctx: &Ctx,
    params: &Value,
    f: impl FnOnce(&Batch<'_>, &Selection, &str, &str, &Landings) -> Result<T>,
) -> Result<T> {
    let env = ctx.env;
    let active = active(env)?;
    let record = &active.state;
    if PendingImport::load(env, record)?.is_some() {
        return Err(Code::Blocked.err("finish the pending single-source import first"));
    }
    let s = trusted_staging(env, record);
    let head = s.head()?.ok_or_else(invalid)?;
    let live = s.worktree_head(&record.repo)?.ok_or_else(invalid)?;
    check_commit_identity(&s, &head, record)?;
    check_commit_identity(&s, &live, record)?;
    // C2 may already have created the recovery envelope in staging. Never
    // substitute a newer, unreviewed set or skill for the user's active copy.
    if head != live
        && (!s.ancestor(&live, &head)?
            || s.changed(&live, &head)?
                .iter()
                .any(|p| !p.starts_with("secrets/")))
    {
        return Err(Code::Blocked.err("review the active library before importing"));
    }
    let entries = s.approved_entries(&live)?;
    let view = active.library.reviewed(&entries)?;
    let layout = active
        .local
        .as_ref()
        .map_or(DEFAULT_LAYOUT.to_owned(), |l| l.layout.clone());
    let path = format!("layouts/{layout}.toml");
    let existing = s
        .show(&head, &path)?
        .map(|bytes| String::from_utf8(bytes).map_err(|_| invalid()))
        .transpose()?;
    let machine = match &active.local {
        Some(local) => local.selection.clone(),
        None => single::Selection::new(&layout)?,
    };
    let rules = targets::rules();
    let common = active.library.common();
    let mut sources = vec![];
    let mut views = vec![];
    let mut roots = vec![];
    let mut selected = BTreeSet::new();
    let mut refused: Vec<(Refused, Error)> = vec![];
    let asked = params["sources"].as_array().ok_or_else(invalid)?;
    for (n, source) in asked.iter().enumerate() {
        let root = expand_path(env, text(source, "root").ok_or_else(invalid)?)?;
        let agent = text(source, "agent").ok_or_else(invalid)?;
        let profile = text(source, "native_profile");
        if !selected.insert((agent, root.clone(), profile)) {
            return Err(invalid());
        }
        let instance = match readable(env, agent, &root, profile) {
            Ok(instance) => instance,
            Err(e) if Code::OutOfScope.is(&e) => {
                refused.push((Refused::of(env, (n, &root), agent, profile, &e), e));
                continue;
            }
            Err(e) => return Err(e),
        };
        let home = portable(env.home(), &root);
        let shared = rules.shared_instructions.contains(agent);
        let mut imported = ImportedRoot {
            agent: agent.to_owned(),
            home: home.clone().unwrap_or_default(),
            root,
            native_profile: profile.map(str::to_owned),
            persona: None,
            shared,
        };
        // Said by the person, else what the layout binds, else the profile's own name. A landing
        // that is there without a persona was left that way: nothing is guessed for it.
        let bound = bind::bound_set(
            &layout,
            existing.as_deref(),
            env.home(),
            &machine,
            &imported,
        )?;
        let covered = bound.is_some();
        let (persona, from) = if let Some(set) = text(source, "persona") {
            ((set != common).then(|| set.to_owned()), PersonaFrom::Chosen)
        } else if let Some(set) = bound {
            (set, PersonaFrom::Layout)
        } else if let Some(name) = profile.filter(|name| *name != common) {
            (Some(name.to_owned()), PersonaFrom::Profile)
        } else {
            (None, PersonaFrom::None)
        };
        imported.persona = persona.clone();
        // A profile without a persona needs nothing beyond the root its agent shares.
        let covered = covered
            || shared
                && profile.is_some()
                && persona.is_none()
                && bind::bound_set(
                    &layout,
                    existing.as_deref(),
                    env.home(),
                    &machine,
                    &ImportedRoot {
                        native_profile: None,
                        ..imported.clone()
                    },
                )?
                .is_some();
        views.push(SourceView {
            agent: agent.to_owned(),
            root: home
                .clone()
                .unwrap_or_else(|| imported.root.display().to_string()),
            native_profile: imported.native_profile.clone(),
            persona: persona.clone(),
            from,
            shared: shared && profile.is_none(),
            bound: covered,
            shares_skills: (instance.skills_with.iter())
                .map(|p| import_ops::portable(env.home(), p))
                .collect(),
            skills_of: (instance.skills_home.as_ref()).map(|p| import_ops::portable(env.home(), p)),
        });
        if home.is_some() {
            roots.push(imported);
        }
        sources.push(Source { instance, persona });
    }
    // Nothing is left to go on with.
    if sources.is_empty() && !refused.is_empty() {
        return Err(refused.remove(0).1);
    }
    let refused: Vec<Refused> = refused.into_iter().map(|(r, _)| r).collect();
    let choices: Selection = match params.get("choices") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| invalid())?,
        None => Selection::new(),
    };
    let remote = s.remote()?;
    if let Some(url) = &remote {
        approved_remote(ctx, record, url)?;
    }
    let store = Store::of(&s)?;
    let context = digest_json(&(Vault::open(env)?.import_context()?, &live, &store, &refused))?;
    let bound = single::bind_roots(&layout, existing.as_deref(), env.home(), &machine, &roots)?;
    let text = bound.text.clone().or_else(|| existing.clone());
    let personas = match &text {
        Some(text) => bind::bound_sets(&layout, text)?,
        None => BTreeSet::new(),
    };
    let planned = match &text {
        Some(text) => {
            let spec = crate::format_v1::parse(&path, text)?;
            // Sets of this commit's choices exist by the time the layout is read.
            let known =
                |set: &str| personas.contains(set) || view.contains(&format!("sets/{set}.toml"));
            single::expand::expand_spec(
                &spec,
                &layout,
                (common, &known),
                env.home(),
                &machine,
                &rules,
            )?
        }
        None => Expansion {
            layout: layout.clone(),
            state: single::LayoutState::Active,
            vars: BTreeMap::new(),
            unresolved: BTreeSet::new(),
            landings: vec![],
            notices: vec![],
        },
    };
    let layout_change = match bound.text {
        Some(text) => Some(RepoFileChange {
            before: s.approved_entries(&head)?.get(&path).cloned(),
            path,
            after: Some(RepoBlob::text(text)),
        }),
        None => None,
    };
    let granted = vendor_ops::granted(ctx, params)?;
    let landings = Landings {
        layout,
        added: bound.added,
        filled: bound.filled,
        fresh: bound.landings,
        conflicts: bound.conflicts,
        selects: active.local.is_none(),
        store,
        planned,
        sources: views,
        refused,
        vendors: granted.views,
    };
    let host = env.adapters();
    let ownership = Writer::new(env.paths()).ownership()?;
    let batch = Batch {
        host: &host,
        library: &view,
        parent: &head,
        sources: &sources,
        ownership: &ownership,
        // No implicit external path grants or vendor provenance from RPC: only the folders this
        // request names, one by one, and never for a caller that is not the person.
        trusted: &[],
        vendors: &granted.checkouts,
        capacity: u64::MAX,
        guard: env.guard(),
        layout: layout_change.as_ref(),
        personas: &personas,
        connect: params["connect"] == true,
    };
    f(&batch, &choices, &context, &live, &landings)
}

fn inspect(ctx: &Ctx, params: &Value) -> Result<(Preview, Landings, String)> {
    with_batch(ctx, params, |batch, choices, binding, _, landings| {
        Ok((
            batch.preview_for(choices, binding)?,
            landings.clone(),
            batch.library.library().common().to_owned(),
        ))
    })
}

fn landing_view(p: &Preview, l: &Landings) -> Value {
    let writes = p
        .changes
        .iter()
        .any(|c| c.path == format!("layouts/{}.toml", l.layout));
    json!({
        "layout": l.layout,
        "targets": if writes { l.added.clone() } else { Vec::new() },
        "filled": if writes { l.filled.clone() } else { Vec::new() },
        "selects": writes && l.selects,
        "conflicts": l.conflicts,
        "landings": l.planned.landings.iter().map(|landing| {
            let bound = landing.target.as_ref();
            json!({
                "id": landing.id,
                "agent": landing.agent,
                "native_profile": bound.and_then(|t| t.native_profile.as_deref()),
                "persona": bound.and_then(|t| t.persona.as_deref()),
                "status": landing.status,
            })
        }).collect::<Vec<_>>(),
    })
}

pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let (p, landings, common) = inspect(ctx, params)?;
    let mut out = serde_json::to_value(&p)?;
    // Native text goes to the person at this machine only; an agent asking gets the names.
    out["differences"] = match ctx.caller.origin() {
        Origin::Mcp | Origin::Background => json!({}),
        _ => {
            for (row, item) in p
                .items
                .iter()
                .zip(out["items"].as_array_mut().into_iter().flatten())
            {
                if let Some(quote) = &row.quote {
                    item["quote"]["before"] = json!(quote.before);
                    item["quote"]["after"] = json!(quote.after);
                }
            }
            serde_json::to_value(&p.differences)?
        }
    };
    out["layout"] = landing_view(&p, &landings);
    // Without a private repository the batch is stored on this machine only, and these items
    // keep it from being stored at all.
    if !landings.store.pushes() {
        out["local_only"] = json!({"needs_remote": NeedsRemote::of(&p)});
    }
    out["sources"] = serde_json::to_value(&landings.sources)?;
    out["refused"] = serde_json::to_value(&landings.refused)?;
    out["vendors"] = json!(landings.vendors);
    out["reach"] = serde_json::to_value(landings.reach(&p, &common))?;
    Ok(out)
}

pub(super) fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let (p, landings, common) = inspect(ctx, params)?;
    if text(params, "preview") != Some(p.digest.as_str()) {
        return Err(ctx
            .env
            .probes()
            .or_silent(Code::PlanChanged.err("batch changed, preview the selection again")));
    }
    if p.choices.is_empty() && p.changes.is_empty() {
        return Err(invalid());
    }
    if !landings.conflicts.is_empty() {
        return Err(Code::Blocked
            .err(
                "the layout already binds some of these roots to something else; change the \
                 persona of the source or the layout first, nothing is overwritten",
            )
            .details(json!({"layout": landings.layout, "conflicts": landings.conflicts})));
    }
    let what = |library: &str| match p.choices.len() {
        0 => format!("不导入内容，只在{library}的布局里接上新的 agent 配置"),
        count => format!("导入 {count} 项到{library}"),
    };
    let mut summary = vec![match &landings.store.way {
        Way::Push(url) => format!(
            "{}，并推送到私有仓 {url}；agent 自己的文件不变",
            what("知识库")
        ),
        Way::Local { remote } => {
            let needs = NeedsRemote::of(&p);
            if !needs.is_empty() {
                return Err(needs.refusal(*remote));
            }
            format!(
                "{}，先不推送，agent 自己的文件不变；连上私有仓后，下次同步再推送，推送前会照常核对私有仓并检查全部历史",
                what("这台电脑上的知识库")
            )
        }
    }];
    summary.extend(landings.refused.iter().map(|r| {
        format!(
            "{} 的 {} 这次不导入。{}：{}",
            r.agent, r.root, r.path, r.reason
        )
    }));
    summary.extend(landings.alone(ctx.env.home()));
    let mut details = Vec::new();
    if let Some(base) = &landings.store.base {
        details.push(format!("私有仓上核验过的提交 {base}"));
    }
    let reach = landings.reach(&p, &common);
    for row in p.items.iter().filter(|r| p.choices.contains_key(&r.key)) {
        let choice = &p.choices[&row.key];
        let kind = row.kind.label();
        let stored = match choice.encrypt {
            true => "，整份加密",
            false => "",
        };
        let name = match row.id == choice.id {
            true => format!("{kind}「{}」", row.id),
            false => format!("{kind}「{}」，存成「{}」", row.id, choice.id),
        };
        let sources: Vec<String> = row
            .sources
            .iter()
            .map(|s| format!("{} 的 {}", s.agent, s.source.path.display()))
            .collect();
        let only = match choice.only.is_empty() {
            true => String::new(),
            false => format!("，只给 {}", choice.only.join("、")),
        };
        summary.push(format!(
            "{name}，放进组合「{}」{only}{stored}；来自 {}",
            choice.set,
            sources.join("、")
        ));
        let targets = reach
            .iter()
            .find(|r| r.key == row.key)
            .map(|r| r.targets.join("、"))
            .unwrap_or_default();
        summary.push(if targets.is_empty() {
            format!(
                "「{}」在这台电脑上没有会装它的落点，只存进知识库",
                choice.id
            )
        } else {
            format!("「{}」会装到 {targets}", choice.id)
        });
        if choice.quote_description {
            summary.push(format!("「{}」的说明会加上引号，只改知识库那份", choice.id));
        }
        for pin in &row.pins {
            summary.push(format!(
                "「{}」是第三方技能，来自 {} 的 {}（{}），许可 {}",
                choice.id, pin.repo, pin.subdir, pin.variant, pin.license
            ));
            if let Some(branch) = &pin.branch {
                summary.push(format!(
                    "「{}」以后看新版本，跟来源的「{branch}」分支",
                    choice.id
                ));
            }
            details.push(format!("{} 的来源提交 {}", choice.id, pin.commit));
        }
        for field in &row.secrets {
            let route = choice.route_for(field).ok_or_else(invalid)?;
            if field.uncertain {
                let kept = match route {
                    Destination::Encrypted => "已选加密，存进密文",
                    Destination::LocalOnly => "已选只存在这台电脑上",
                    Destination::Plain => "已选照旧明文，会明文进库",
                    Destination::Discard => "不导入，以后重新填",
                };
                summary.push(format!(
                    "「{}」里认不出来的 {}（不加密会明文进库）：{kept}",
                    choice.id, field.field
                ));
            } else {
                let kept = match route {
                    Destination::Encrypted => "加密后存进知识库",
                    Destination::LocalOnly => "只存在这台电脑上",
                    Destination::Discard => "不导入，以后重新填",
                    Destination::Plain => return Err(invalid()),
                };
                summary.push(format!(
                    "「{}」里 {} 的密钥：{kept}",
                    choice.id, field.field
                ));
            }
        }
        summary.extend(
            row.warnings
                .iter()
                .map(|w| format!("「{}」：{w}", choice.id)),
        );
        details.push(format!("{} 的内容摘要 {}", choice.id, row.sha256));
    }
    let layout = landing_view(&p, &landings);
    if layout["filled"].as_array().is_some_and(|t| !t.is_empty()) {
        summary.push(format!(
            "布局 {} 里这些目标补上缺的人格：{}",
            landings.layout,
            landings.filled.join("、")
        ));
    }
    if let Some(targets) = layout["targets"].as_array().filter(|t| !t.is_empty()) {
        let ids: Vec<&str> = targets.iter().filter_map(Value::as_str).collect();
        summary.push(format!(
            "布局「{}」新增落点：{}",
            landings.layout,
            ids.join("、")
        ));
        if landings.selects {
            summary.push(format!("这台电脑开始用布局「{}」", landings.layout));
        }
    }
    Ok(Prepared {
        binding: p.binding,
        effects: p.effects,
        summary,
        details,
        state: Box::new(params.clone()),
    })
}

pub(super) fn commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let params: Value = downcast(prepared)?;
    let proof =
        proof.ok_or_else(|| Code::NeedsLocalConfirmation.err("review this batch locally"))?;
    with_batch(ctx, &params, |batch, choices, context, live, landings| {
        // Of the context `store_for` compares with the confirmation before it stores anything.
        let pushes = landings.store.pushes();
        let mut commit = None;
        let outcome = batch.store_for(
            &tx.lock,
            choices,
            &proof,
            Some(context),
            |change, private| {
                let mut vault = Vault::open(ctx.env)?;
                commit = Some(if pushes {
                    vault.publish_import(&tx.lock, change, private)?
                } else {
                    vault.store_import(&tx.lock, change, &private)?
                });
                Ok(())
            },
        )?;
        let mut layout = Value::Null;
        if let Some(oid) = &commit {
            finish(ctx, &tx.lock, live, oid, pushes)?;
            layout = land(ctx, &tx, landings, oid).map_err(|e| {
                let mut details = e.details.clone().unwrap_or_else(|| json!({}));
                details["published"] = json!(pushes);
                details["commit"] = json!(oid);
                details["next"] =
                    json!("the batch is committed; select the layout with layout.select to finish");
                e.details(details)
            })?;
        }
        Ok(
            json!({"commit":commit,"published":outcome.published && pushes,"incomplete":outcome.incomplete,"layout":layout}),
        )
    })
}

/// After the batch commit is checked out: select the layout on a machine that followed none,
/// then record each added target's landing identity (the import read those roots, so applying
/// to them is not a layout change; every entry still moves only through apply or a sync round).
fn land(ctx: &Ctx, tx: &Tx, landings: &Landings, oid: &str) -> Result<Value> {
    let record = super::state::RepoState::load(ctx.env)?.ok_or_else(invalid)?;
    let s = trusted_staging(ctx.env, &record);
    if !s
        .files(oid)?
        .contains_key(&format!("layouts/{}.toml", landings.layout))
    {
        return Ok(Value::Null);
    }
    let selection = match active(ctx.env)?.local {
        Some(local) => local.selection,
        None if landings.selects => {
            let text = local_toml(&record, &landings.layout)?;
            s.validate_local(&tx.lock, oid, &text)?;
            write_private(ctx.env, &ctx.env.paths().local_toml(), &text)?;
            single::Selection::from_local(&crate::format_v1::parse("local.toml", &text)?)?
        }
        None => return Ok(Value::Null),
    };
    if selection.layout.as_deref() == Some(landings.layout.as_str()) {
        approve_roots(ctx, tx, &selection, oid, &landings.fresh)?;
    }
    Ok(json!({
        "layout": landings.layout,
        "targets": landings.added,
        "filled": landings.filled,
        "selected": landings.selects,
    }))
}

fn finish(ctx: &Ctx, lock: &TxLock, live: &str, oid: &str, pushed: bool) -> Result<()> {
    let done = if pushed {
        "批次已发布"
    } else {
        "批次已提交"
    };
    let record = super::state::RepoState::load(ctx.env)?.ok_or_else(invalid)?;
    let s = trusted_staging(ctx.env, &record);
    if s.head()?.as_deref() != Some(oid) || s.worktree_head(&record.repo)?.as_deref() != Some(live)
    {
        return Err(Code::ExternalChange
            .err(format!("{done}，本机检出已改变，请核对"))
            .details(json!({"published":pushed,"commit":oid})));
    }
    super::effective_ops::follow(ctx.env, lock, oid).map_err(|e| {
        Code::ExternalChange
            .err(format!("{done}，本机检出未完成，请核对原文件"))
            .details(json!({"published":pushed,"commit":oid,"checkout_error":e.code}))
    })
}
