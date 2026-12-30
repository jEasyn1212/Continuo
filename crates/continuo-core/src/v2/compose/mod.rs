//! Resolve one target from an approved library. No writes or adapter calls.
//! Project mode checks inherited references but returns only project additions.
pub(crate) mod home;
use crate::{
    format_v1::{is_id, BadNote, Set, SkillMetadata},
    v2::{
        contract::{
            redact, Budget, Code, EntryKind, FragmentSource, Layer, LoadMode, ResolvedMcp,
            ResolvedNote, ResolvedOnDemand, ResolvedSkill, ResolvedTarget, SkillFile,
        },
        effects::Slot,
        library::{head::BadHead, Reviewed},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug)]
pub struct Origin {
    pub set: String,
    pub source: FragmentSource,
    pub required_by: Option<String>,
}

#[derive(Debug)]
pub struct Composition {
    pub target: ResolvedTarget,
    /// Includes repeated references and dependencies, even when emitted only once.
    pub origins: Vec<Origin>,
    /// Project-relative globs to preserve or degrade to hints during rendering.
    pub on_demand_paths: BTreeMap<String, Vec<String>>,
    pub budget: Budget,
    /// Entries left out of `target`, which would have them: their head cannot be read.
    pub unreadable: Unreadable,
}

/// Skills and notes. Only these wait; what this machine installed of them stays.
pub type Unreadable = BTreeMap<(Slot, String), Unread>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub why: Why,
    /// Version of the entry this is about.
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Skill(BadHead),
    Note(BadNote),
}

/// Why the text of a landing is not written where it would replace what is there: `unread`, one
/// of its notes, would be missing.
pub(crate) fn lacking(unread: &str) -> String {
    format!("{unread}。少了这一篇就把说明文件写进去，agent 里原来的文字会少一段，所以先不写。改好这一篇再试")
}

impl Unread {
    pub fn words(&self, id: &str) -> String {
        match &self.why {
            Why::Skill(bad) => format!("技能「{id}」先不写进 agent：{}", bad.words()),
            Why::Note(bad) => format!("笔记「{id}」这一版先不写进 agent：{}", bad.words()),
        }
    }

    pub fn line(&self) -> Option<usize> {
        match &self.why {
            Why::Skill(bad) => bad.line,
            Why::Note(bad) => bad.line,
        }
    }

    pub fn kind(&self) -> EntryKind {
        match &self.why {
            Why::Skill(_) => EntryKind::Skill,
            Why::Note(_) => EntryKind::Note,
        }
    }
}

impl Composition {
    pub fn sources<'a>(&'a self, kind: EntryKind, id: &'a str) -> impl Iterator<Item = &'a Origin> {
        self.origins
            .iter()
            .filter(move |o| o.source.kind == kind && o.source.id == id)
    }
}

/// Count Unicode scalar values, excluding note headers and manual bodies.
/// The adapter can revise this estimate after choosing the native representation.
pub fn budget(target: &ResolvedTarget) -> Budget {
    let resident_chars = target
        .always
        .iter()
        .map(|n| n.body.chars().count() as u64)
        .sum::<u64>();
    let index_chars = target
        .on_demand
        .iter()
        .map(|n| format!("{}: {}\n", n.title, n.when).chars().count() as u64)
        .sum::<u64>();
    Budget {
        resident_chars,
        index_chars,
        estimated_tokens: (resident_chars + index_chars).div_ceil(4),
    }
}

/// B2 supplies an empty target with binding, persona and install mode resolved.
/// With a project set, pass the project destination; inherited items are not emitted.
pub fn resolve(
    view: &Reviewed<'_>,
    target: ResolvedTarget,
    project: Option<&str>,
    vars: &BTreeMap<String, String>,
) -> Result<Composition> {
    resolve_at(view, target, project, vars, None)
}

pub(crate) fn resolve_at(
    view: &Reviewed<'_>,
    mut target: ResolvedTarget,
    project: Option<&str>,
    vars: &BTreeMap<String, String>,
    home: Option<&Path>,
) -> Result<Composition> {
    if !view.library().root().is_absolute() || !is_id(&target.agent) {
        return Err(Code::InvalidFormat.err("invalid composition root or agent"));
    }
    if !target.always.is_empty()
        || !target.on_demand.is_empty()
        || !target.manual.is_empty()
        || !target.skills.is_empty()
        || !target.mcp.is_empty()
    {
        return Err(Code::Blocked.err("expected an empty target binding"));
    }
    let common = view.library().common();
    if target.persona.as_deref() == Some(common) {
        return Err(Code::InvalidFormat.err("common set cannot be a persona"));
    }
    let persona = target.persona.clone();
    let mut state = State::default();
    let mut on_demand_paths = BTreeMap::new();
    let mut layers = Vec::new();
    for (layer, name) in [
        (Layer::Common, Some(common)),
        (Layer::Persona, persona.as_deref()),
        (Layer::Project, project),
    ] {
        let Some(set_id) = name else {
            continue;
        };
        if !is_id(set_id) {
            return Err(Code::InvalidFormat.err("invalid set ID"));
        }
        let set: Set = view.parse(&format!("sets/{set_id}.toml"))?;
        layers.push((layer, set_id, set));
    }
    // An entry reaches this agent when any set that names it lets it through. A skill that every
    // set keeps from this agent must not come back in as the dependency of another one.
    let agent = target.agent.clone();
    let named = |allowed: bool| -> BTreeSet<String> {
        layers
            .iter()
            .flat_map(|(_, _, set)| set.skills.iter().map(move |id| (set, id)))
            .filter(|(set, id)| set.only.allows(EntryKind::Skill, id, &agent) == allowed)
            .map(|(_, id)| id.clone())
            .collect()
    };
    state.denied = &named(false) - &named(true);
    for (layer, set_id, set) in layers {
        let allowed = |kind, id: &str| set.only.allows(kind, id, &agent);
        let scope = Scope {
            layer,
            set: set_id,
            emit: project.is_none() || layer == Layer::Project,
        };
        for (id, mode, trigger) in set
            .always
            .iter()
            .map(|id| (id, LoadMode::Always, None))
            .chain(
                set.on_demand
                    .iter()
                    .map(|d| (&d.note, LoadMode::OnDemand, d.when.clone())),
            )
            .chain(set.manual.iter().map(|id| (id, LoadMode::Manual, None)))
            .filter(|(id, ..)| allowed(EntryKind::Note, id))
        {
            let (meta, body, sha256) = match view.read_note(id)? {
                Ok(note) => note,
                Err((bad, sha256)) => {
                    let slot = match mode {
                        LoadMode::Always => Slot::Always,
                        LoadMode::OnDemand => Slot::OnDemand,
                        LoadMode::Manual => {
                            // Nothing of it is written, only its name is listed.
                            if scope.emit && !target.manual.contains(id) {
                                target.manual.push(id.clone());
                            }
                            continue;
                        }
                    };
                    if scope.emit {
                        let why = Why::Note(bad);
                        let one = Unread { why, sha256 };
                        state.unreadable.insert((slot, id.clone()), one);
                    }
                    continue;
                }
            };
            let when = if mode == LoadMode::OnDemand {
                Some(
                    trigger
                        .or(meta.description)
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| {
                            Code::InvalidFormat.err(format!(
                                "笔记「{id}」按需读，但没说什么时候读：在它的开头写上说明（description），或者在组合「{set_id}」里给它写 when"
                            ))
                        })?,
                )
            } else {
                None
            };
            state
                .origins
                .push(scope.origin(EntryKind::Note, id, &sha256, None));
            let reference = (mode, when.clone(), sha256.clone());
            if let Some(old) = state.notes.get(id) {
                if old != &reference {
                    return Err(Code::Blocked.err("conflicting note mode or trigger"));
                }
                continue;
            }
            state.notes.insert(id.clone(), reference);
            if !scope.emit {
                continue;
            }
            let paths = if mode == LoadMode::OnDemand {
                meta.paths.clone()
            } else {
                Vec::new()
            };
            if !paths.is_empty() {
                on_demand_paths.insert(id.clone(), meta.paths);
            }
            let title = meta.title.unwrap_or_else(|| id.clone());
            match mode {
                LoadMode::Always => target.always.push(ResolvedNote {
                    id: id.clone(),
                    layer,
                    title,
                    body,
                    sha256,
                }),
                LoadMode::Manual => target.manual.push(id.clone()),
                LoadMode::OnDemand => target.on_demand.push(ResolvedOnDemand {
                    id: id.clone(),
                    layer,
                    title,
                    body,
                    path: view.note_source(id, &sha256)?,
                    sha256,
                    when: when.unwrap_or_default(),
                    paths,
                }),
            }
        }
        for id in set.skills.iter().filter(|id| allowed(EntryKind::Skill, id)) {
            state.skill(view, &scope, &mut target, id.clone())?;
        }
        for id in set.mcp.iter().filter(|id| allowed(EntryKind::Mcp, id)) {
            state.connection(view, &scope, &mut target, id, vars, home)?;
        }
    }
    view.recheck()?;
    Ok(Composition {
        budget: budget(&target),
        target,
        origins: state.origins,
        on_demand_paths,
        unreadable: state.unreadable,
    })
}

struct Scope<'a> {
    layer: Layer,
    set: &'a str,
    emit: bool,
}
impl Scope<'_> {
    fn origin(
        &self,
        kind: EntryKind,
        id: &str,
        sha256: &str,
        required_by: Option<String>,
    ) -> Origin {
        Origin {
            set: self.set.into(),
            source: FragmentSource {
                kind,
                id: id.into(),
                layer: self.layer,
                sha256: sha256.into(),
            },
            required_by,
        }
    }
}

#[derive(Default)]
struct State {
    origins: Vec<Origin>,
    notes: BTreeMap<String, (LoadMode, Option<String>, String)>,
    // One approved tree, agent and install mode per resolution. An ID has
    // exactly one variant here. Distinct IDs may still collide by native name.
    installed: BTreeMap<String, String>,
    /// Skills the sets of this target keep from its agent.
    denied: BTreeSet<String>,
    names: BTreeMap<String, Vec<SkillFile>>,
    unreadable: Unreadable,
    connections: BTreeMap<String, Value>,
    accounts: BTreeMap<String, Vec<(String, String)>>,
}

impl State {
    fn skill(
        &mut self,
        view: &Reviewed<'_>,
        scope: &Scope<'_>,
        target: &mut ResolvedTarget,
        id: String,
    ) -> Result<()> {
        enum Visit {
            Enter(String, Option<String>),
            Emit(String, String, String),
        }
        let mut stack = vec![Visit::Enter(id, None)];
        let mut visiting = BTreeSet::new();
        while let Some(step) = stack.pop() {
            match step {
                Visit::Enter(id, parent) => {
                    if let Some(sha) = self.installed.get(&id) {
                        self.origins
                            .push(scope.origin(EntryKind::Skill, &id, sha, parent));
                        continue;
                    }
                    if self.denied.contains(&id) {
                        return Err(Code::Blocked.err("required skill excluded for target"));
                    }
                    if !visiting.insert(id.clone()) {
                        return Err(Code::Blocked.err("cyclic skill dependency"));
                    }
                    let path = format!("skills.d/{id}.toml");
                    let meta: SkillMetadata = if view.contains(&path) {
                        view.parse(&path)?
                    } else {
                        SkillMetadata::default()
                    };
                    if meta.exclude.contains(&target.agent) {
                        if parent.is_some() {
                            return Err(Code::Blocked.err("required skill excluded for target"));
                        }
                        visiting.remove(&id);
                        continue;
                    }
                    let variant = meta.variants.get(&target.agent);
                    let root = if view.contains(&format!("vendor/{id}/lock.toml")) {
                        format!(
                            "vendor/{id}/{}",
                            variant.map(String::as_str).unwrap_or("default")
                        )
                    } else if let Some(dir) = variant {
                        format!("skills/{id}/{dir}")
                    } else {
                        format!("skills/{id}")
                    };
                    let sha = view.version(&id)?;
                    self.origins
                        .push(scope.origin(EntryKind::Skill, &id, &sha, parent));
                    stack.push(Visit::Emit(id.clone(), root, sha));
                    for dep in meta.requires.into_iter().rev() {
                        stack.push(Visit::Enter(dep, Some(id.clone())));
                    }
                }
                Visit::Emit(id, root, sha256) => {
                    visiting.remove(&id);
                    let files = view.skill_files(&root)?;
                    let name = match view.skill_head(&root)? {
                        Ok((name, _)) => name,
                        Err(why) => {
                            if scope.emit {
                                let why = Why::Skill(why);
                                let one = Unread { why, sha256 };
                                self.unreadable.insert((Slot::Skill, id), one);
                            }
                            continue;
                        }
                    };
                    if self.names.get(&name).is_some_and(|other| other != &files) {
                        return Err(Code::Blocked.err("same skill name has different content"));
                    }
                    self.names.insert(name, files.clone());
                    self.installed.insert(id.clone(), sha256.clone());
                    if scope.emit {
                        let (source, install) =
                            view.skill_source(&id, &root, &files, target.install)?;
                        target.skills.push(ResolvedSkill {
                            id,
                            layer: scope.layer,
                            source,
                            install,
                            root,
                            sha256,
                            files,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn connection(
        &mut self,
        view: &Reviewed<'_>,
        scope: &Scope<'_>,
        target: &mut ResolvedTarget,
        id: &str,
        vars: &BTreeMap<String, String>,
        home: Option<&Path>,
    ) -> Result<()> {
        let path = format!("mcp/{id}.toml");
        let mut fields: Value = view.parse(&path)?;
        if excluded(&fields, &target.agent) {
            return Ok(());
        }
        let object = fields
            .as_object_mut()
            .ok_or_else(|| Code::InvalidFormat.err("invalid connection"))?;
        object.remove("targets");
        object.remove("description");
        // The repository namespaces options by agent. The host validates the selected
        // adapter's flat map; never forward options belonging to a different adapter.
        if let Some(Value::Object(mut extensions)) = object.remove("x") {
            if let Some(options) = extensions.remove(&target.agent) {
                object.insert("x".into(), options);
            }
        }
        let transport = object
            .remove("transport")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| Code::InvalidFormat.err("missing transport"))?;
        for key in EXPANDED {
            if let Some(v) = object.get_mut(key) {
                expand(v, vars).map_err(|mut e| {
                    if let Some(details) = &mut e.details {
                        details["entry"] = json!(id);
                    }
                    e
                })?;
                if let Some(home) = home {
                    home::expand(key, v, home);
                }
            }
        }
        let (service, accounts) = account_key(&transport, &fields)?;
        if self
            .accounts
            .insert(service, accounts.clone())
            .is_some_and(|old| old != accounts)
        {
            return Err(Code::Blocked.err("different credentials for the same service"));
        }
        let sha256 = view.previous(EntryKind::Mcp, id)?;
        self.origins
            .push(scope.origin(EntryKind::Mcp, id, &sha256, None));
        if let Some(old) = self.connections.insert(id.into(), fields.clone()) {
            if old != fields {
                return Err(Code::Blocked.err("conflicting connection settings"));
            }
        } else if scope.emit {
            target.mcp.push(ResolvedMcp {
                id: id.into(),
                layer: scope.layer,
                transport,
                fields,
                sha256,
            });
        }
        Ok(())
    }
}

/// Fields of a connection that may name layout variables.
const EXPANDED: [&str; 6] = ["cwd", "command", "args", "env", "headers", "url"];

fn excluded(fields: &Value, agent: &str) -> bool {
    fields
        .pointer("/targets/exclude")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(agent)))
}

/// Variables the connections of one landing name, by connection: what this machine needs a
/// value for before [`resolve`] succeeds. Only the binding of `target` (agent, persona) counts.
pub fn variables(
    view: &Reviewed<'_>,
    target: &ResolvedTarget,
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    fn names(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::Array(values) => values.iter().for_each(|v| names(v, out)),
            Value::Object(fields) => fields.values().for_each(|v| names(v, out)),
            Value::String(s) => out.extend(references(s).map(str::to_owned)),
            _ => (),
        }
    }
    let mut out = BTreeMap::new();
    for set_id in [Some(view.library().common()), target.persona.as_deref()]
        .into_iter()
        .flatten()
    {
        let set: Set = view.parse(&format!("sets/{set_id}.toml"))?;
        for id in &set.mcp {
            if !set.only.allows(EntryKind::Mcp, id, &target.agent) {
                continue;
            }
            let fields: Value = view.parse(&format!("mcp/{id}.toml"))?;
            if excluded(&fields, &target.agent) {
                continue;
            }
            let mut found = BTreeSet::new();
            for key in EXPANDED {
                names(&fields[key], &mut found);
            }
            if !found.is_empty() {
                out.insert(id.clone(), found);
            }
        }
    }
    Ok(out)
}

/// Names of the layout variables a text refers to.
pub fn references(text: &str) -> impl Iterator<Item = &str> {
    text.split("${var:")
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(name, _)| name))
}

// Only expand pre-resolved, non-sensitive layout variables. Never evaluate
// shell syntax, environment or secret references.
fn expand(v: &mut Value, vars: &BTreeMap<String, String>) -> Result<()> {
    match v {
        Value::Array(values) => {
            for item in values {
                expand(item, vars)?;
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                expand(item, vars)?;
            }
        }
        Value::String(s) => {
            let mut text = String::new();
            let mut rest = s.as_str();
            while let Some((prefix, tail)) = rest.split_once("${var:") {
                let (name, suffix) = tail
                    .split_once('}')
                    .ok_or_else(|| Code::Blocked.err("invalid variable"))?;
                let value = vars
                    .get(name)
                    .filter(|v| !v.is_empty() && !v.contains("${") && !v.contains(['\r', '\n']))
                    .ok_or_else(|| {
                        Code::Blocked
                            .err("missing or unresolved variable")
                            .details(json!({ "variable": name }))
                    })?;
                text.push_str(prefix);
                text.push_str(value);
                rest = suffix;
            }
            text.push_str(rest);
            if redact::suspect(text.as_bytes()).is_some() {
                return Err(Code::Blocked.err("credential-like variable"));
            }
            *s = text;
        }
        _ => (),
    }
    Ok(())
}

fn account_key(transport: &str, fields: &Value) -> Result<(String, Vec<(String, String)>)> {
    let mut accounts = Vec::new();
    let mut collect = |key: String, value: &str| {
        for part in value.split("${secret:").skip(1) {
            if let Some((id, _)) = part.split_once('}') {
                accounts.push((key.clone(), id.to_owned()));
            }
        }
    };
    let endpoint = if transport == "http" {
        let invalid = || Code::Blocked.err("invalid service address");
        let mut url =
            url::Url::parse(fields["url"].as_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        for (key, value) in url.query_pairs() {
            collect(format!("query/{key}"), &value);
        }
        url.set_query(None);
        url.to_string()
    } else {
        format!(
            "stdio/{}/{}/{}",
            fields["command"], fields["args"], fields["cwd"]
        )
    };
    for key in ["headers", "env"] {
        if let Some(values) = fields[key].as_object() {
            for (name, value) in values {
                let name = if key == "headers" {
                    name.to_ascii_lowercase()
                } else {
                    name.clone()
                };
                collect(format!("{key}/{name}"), value.as_str().unwrap_or_default());
            }
        }
    }
    accounts.sort();
    Ok((endpoint, accounts))
}
