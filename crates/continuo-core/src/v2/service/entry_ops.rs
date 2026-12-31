//! `library.list / read / preview / write / delete / rename_id` (core-model 11.1): library
//! entries as the Library page and MCP work on them.
//!
//! Everything is read from `main` on an isolated export, never from the active worktree: the
//! worktree may stay behind while entries wait for a decision, or hold edits nobody reviewed.
//! An edit becomes one commit on `main` (`Staging::commit_confirmed`, like a confirmed reclaim)
//! and then goes through the same C4 round as a received change, in the same transaction: it is
//! the round that decides what reaches an agent's native files, by the ordinary tiers. Nothing
//! here writes a native file.
//!
//! The edit itself is authorized by its real effects: what the content does wherever it is
//! used, plus what it changes for each landing of this machine.
use super::{
    adapter_ops, effective_ops,
    file_view::{self, FileView, Unavailable},
    leaving, link_ops, native_ops,
    repo_ops::{downcast, settled_head, text},
    state::{active, check_commit_identity, trusted_staging, Active, RepoState},
    targets::{self, Resolved},
    vendor_ops, Ctx, Prepared, Tx,
};
use crate::{
    format_v1::{Layout, Set, SkillMetadata},
    v2::{
        compose,
        contract::{
            api::{Change, FileSummary},
            digest_json,
            error::Code,
            redact, Assurance, Confirmation, ConfirmationBinding, Effect, EffectKind, Effects,
            EntryKind, FileChange, Layer, RepoChangeset, RepoEntry, ResolvedMcp, ResolvedTarget,
            SkillInstall, TxLock,
        },
        diff::Differ,
        effective::{self, exec, held, standing::Standing, Item, Ledger},
        effects::{self as fx, class_of, AutoApply, Class, EntryKey, Reason, Side, Slot},
        git::publish::Staging,
        layout::single::{self, Expansion, Selection},
        library::{materialize, Edit, Library, Reviewed, Storage},
        secrets::{
            encrypt::Tighten,
            grants,
            publish::{Sealing, Vault},
            sealed::{self, Confidential, Opener},
        },
        sync::item_effects,
        takeover::store::load_state,
        vendor::{self, Import, Want},
        writer::Writer,
    },
    Error, Result,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::Arc,
};

/// The library at `main`, on its own export.
pub(super) struct Main<'a> {
    lock: &'a TxLock,
    pub active: &'a Active,
    staging: &'a Staging,
    head: &'a str,
    entries: &'a BTreeMap<String, RepoEntry>,
    pub view: &'a Reviewed<'a>,
}

/// `edit` opens it for an edit on top: nothing on this machine may be half done, and encrypted
/// entries are opened in memory, to render what the edit does to each landing. Without it they
/// stay closed, so a listing never holds their text.
pub(super) fn with_main<T>(ctx: &Ctx, edit: bool, f: impl FnOnce(&Main) -> Result<T>) -> Result<T> {
    effective_ops::locked(ctx, |lock| {
        let active = active(ctx.env)?;
        let staging = trusted_staging(ctx.env, &active.state);
        let head = if edit {
            settled_head(ctx, &active, &staging)?
        } else {
            let head = staging
                .head()?
                .ok_or_else(|| Code::NotFound.err("知识库里还没有任何内容"))?;
            check_commit_identity(&staging, &head, &active.state)?;
            head
        };
        let entries = staging.approved_entries(&head)?;
        let export = staging.export(lock, &head)?;
        let library = Library::open(export.path())?;
        let mut view = library.reviewed(&entries)?;
        if edit {
            view = view.opened(Arc::new(Opener::new(ctx.env)));
        }
        f(&Main {
            lock,
            active: &active,
            staging: &staging,
            head: &head,
            entries: &entries,
            view: &view,
        })
    })
}

fn kind_of(params: &Value) -> Result<EntryKind> {
    serde_json::from_value(params["kind"].clone())
        .map_err(|_| Code::InvalidParams.err("kind is required"))
}

fn id_of<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    text(params, key).ok_or_else(|| Code::InvalidParams.err(format!("{key} is required")))
}

fn kind_name(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Note => "note",
        EntryKind::Skill => "skill",
        EntryKind::Mcp => "mcp",
        EntryKind::Set => "set",
        EntryKind::Layout => "layout",
    }
}

/// Who uses what: sets by entry, layouts by set, and skills by the skills that require them.
struct Index {
    common: String,
    sets: BTreeMap<String, Set>,
    layouts: BTreeMap<String, Layout>,
    metadata: BTreeMap<String, SkillMetadata>,
}

impl Index {
    fn new(view: &Reviewed<'_>) -> Result<Self> {
        fn all<T: serde::de::DeserializeOwned>(
            view: &Reviewed<'_>,
            dir: &str,
        ) -> Result<BTreeMap<String, T>> {
            view.approved_paths()
                .filter_map(|path| {
                    let id = path.strip_prefix(dir)?.strip_suffix(".toml")?;
                    Some(view.parse(path).map(|parsed| (id.to_owned(), parsed)))
                })
                .collect()
        }
        Ok(Self {
            common: view.library().common().to_owned(),
            sets: all(view, "sets/")?,
            layouts: all(view, "layouts/")?,
            metadata: all(view, "skills.d/")?,
        })
    }

    /// Skills that install `id` with them, `id` first.
    fn installers(&self, id: &str) -> Vec<String> {
        let mut found = vec![id.to_owned()];
        let mut at = 0;
        while at < found.len() {
            let next: Vec<String> = self
                .metadata
                .iter()
                .filter(|(other, m)| m.requires.contains(&found[at]) && !found.contains(other))
                .map(|(other, _)| other.clone())
                .collect();
            found.extend(next);
            at += 1;
        }
        found
    }

    /// The sets that name an entry, and how each uses it.
    fn sets(&self, kind: EntryKind, id: &str) -> Vec<Value> {
        let mut out = Vec::new();
        for (set_id, set) in &self.sets {
            let mut used = |how: &str, when: Option<&String>| {
                let mut row = json!({"id": set_id, "use": how});
                if let Some(agents) = set.only.agents(kind, id) {
                    row["only"] = json!(agents);
                }
                if let Some(when) = when {
                    row["when"] = json!(when);
                }
                out.push(row);
            };
            let has = |list: &[String]| list.iter().any(|v| v == id);
            match kind {
                EntryKind::Note => {
                    if has(&set.always) {
                        used("always", None);
                    }
                    if let Some(d) = set.on_demand.iter().find(|d| d.note == id) {
                        used("on_demand", d.when.as_ref());
                    }
                    if has(&set.manual) {
                        used("manual", None);
                    }
                }
                EntryKind::Skill if has(&set.skills) => used("skill", None),
                EntryKind::Mcp if has(&set.mcp) => used("mcp", None),
                _ => {}
            }
        }
        out
    }

    /// Layouts with a target that takes `set`; with `only`, a target of one of those agents.
    fn naming(&self, set: &str, only: Option<&[String]>) -> Vec<String> {
        self.layouts
            .iter()
            .filter(|(_, l)| {
                l.targets.iter().any(|t| {
                    only.is_none_or(|agents| agents.contains(&t.agent))
                        && (set == self.common
                            || t.set.as_deref() == Some(set)
                            || t.native_profiles
                                .iter()
                                .flat_map(|p| p.values())
                                .any(|s| s == set))
                })
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Layouts that bring an entry to some target, through a set or a skill that requires it.
    fn layouts(&self, kind: EntryKind, id: &str) -> BTreeSet<String> {
        let named = |entry: &str| -> BTreeSet<String> {
            self.sets
                .iter()
                .filter(|(_, set)| set.references(kind, entry))
                .flat_map(|(set_id, set)| self.naming(set_id, set.only.agents(kind, entry)))
                .collect()
        };
        match kind {
            EntryKind::Layout => BTreeSet::new(),
            EntryKind::Set => self.naming(id, None).into_iter().collect(),
            EntryKind::Skill => self.installers(id).iter().flat_map(|s| named(s)).collect(),
            _ => named(id),
        }
    }
}

/// Title and description of an entry, and why its head cannot be read. An entry that
/// cannot be read as text (ciphertext, a malformed header) is listed by its ID instead of failing
/// the list.
fn heading(
    view: &Reviewed<'_>,
    index: &Index,
    kind: EntryKind,
    id: &str,
    storage: Storage,
) -> (String, Option<String>, Option<String>) {
    let mut unreadable = None;
    let (title, description) = match (kind, storage) {
        (_, Storage::Encrypted) => (None, None),
        (EntryKind::Note, _) => match view.read_note(id) {
            Ok(Ok((meta, ..))) => (meta.title, meta.description),
            Ok(Err((bad, _))) => {
                unreadable = Some(bad.words());
                (None, None)
            }
            Err(_) => (None, None),
        },
        (EntryKind::Skill, _) => {
            let root = match skill_file(view, id, storage) {
                Some(path) => path.trim_end_matches("/SKILL.md").to_owned(),
                None => return (id.to_owned(), None, None),
            };
            match view.skill_head(&root) {
                Ok(Ok((name, description))) => (Some(name), Some(description)),
                Ok(Err(bad)) => {
                    unreadable = Some(bad.words());
                    (None, None)
                }
                Err(_) => (None, None),
            }
        }
        (EntryKind::Mcp, _) => {
            let fields: Option<Value> = view.parse(&format!("mcp/{id}.toml")).ok();
            let description = fields.and_then(|f| f["description"].as_str().map(str::to_owned));
            (None, description)
        }
        (EntryKind::Set, _) => (index.sets.get(id).and_then(|s| s.title.clone()), None),
        (EntryKind::Layout, _) => match index.layouts.get(id) {
            Some(l) => (l.title.clone(), l.description.clone()),
            None => (None, None),
        },
    };
    (
        title.unwrap_or_else(|| id.to_owned()),
        description,
        unreadable,
    )
}

fn skill_dir(id: &str, storage: Storage) -> String {
    match storage {
        Storage::ThirdParty => format!("vendor/{id}/"),
        _ => format!("skills/{id}/"),
    }
}

/// Repository path of the `SKILL.md` a page opens first: the package's own, or a variant's.
fn skill_file(view: &Reviewed<'_>, id: &str, storage: Storage) -> Option<String> {
    let dir = skill_dir(id, storage);
    let files: Vec<String> = view.package(id).into_iter().map(|f| f.path).collect();
    ["SKILL.md", "default/SKILL.md"]
        .into_iter()
        .find(|p| files.iter().any(|f| f == p))
        .map(str::to_owned)
        .or_else(|| files.into_iter().find(|f| f.ends_with("/SKILL.md")))
        .map(|p| format!("{dir}{p}"))
}

/// What the list and `library.read` both say about an entry.
fn row(
    view: &Reviewed<'_>,
    index: &Index,
    kind: EntryKind,
    id: &str,
    storage: Storage,
) -> Result<Map<String, Value>> {
    let (title, description, unreadable) = heading(view, index, kind, id, storage);
    let mut out = Map::new();
    out.insert("kind".into(), json!(kind));
    out.insert("id".into(), json!(id));
    out.insert("title".into(), json!(title));
    if let Some(description) = description {
        out.insert("description".into(), json!(description));
    }
    if let Some(why) = unreadable {
        out.insert("unreadable".into(), json!(why));
    }
    out.insert("version".into(), json!(view.previous(kind, id)?));
    out.insert("sets".into(), json!(index.sets(kind, id)));
    out.insert("layouts".into(), json!(index.layouts(kind, id)));
    if kind == EntryKind::Skill {
        out.insert(
            "required_by".into(),
            json!(index.installers(id).split_off(1)),
        );
    }
    if kind == EntryKind::Set {
        out.insert("common".into(), json!(id == index.common));
    }
    out.insert("encrypted".into(), json!(storage == Storage::Encrypted));
    out.insert("vendor".into(), json!(storage == Storage::ThirdParty));
    Ok(out)
}

/// Every entry of the library, by kind and ID, including the ones no layout uses.
pub(super) fn list(ctx: &Ctx, params: &Value) -> Result<Value> {
    let only = params.get("kind").map(|_| kind_of(params)).transpose()?;
    with_main(ctx, false, |main| {
        let index = Index::new(main.view)?;
        let entries = main
            .view
            .stored()
            .into_iter()
            .filter(|((kind, _), _)| only.is_none_or(|k| k == *kind))
            .map(|((kind, id), storage)| row(main.view, &index, kind, &id, storage))
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"head": main.head, "entries": entries}))
    })
}

fn missing() -> Error {
    Code::NotFound.err("no such entry in the library")
}

/// One entry with its text. A skill is read file by file (`path`), and ciphertext only says
/// that it is encrypted.
pub(super) fn read(ctx: &Ctx, params: &Value) -> Result<Value> {
    let kind = kind_of(params)?;
    let id = id_of(params, "id")?;
    let path = text(params, "path");
    if path.is_some() && kind != EntryKind::Skill {
        return Err(Code::InvalidParams.err("path only addresses the files of a skill"));
    }
    with_main(ctx, false, |main| {
        let view = main.view;
        let storage = *view
            .stored()
            .get(&(kind, id.to_owned()))
            .ok_or_else(missing)?;
        let index = Index::new(view)?;
        let mut out = row(view, &index, kind, id, storage)?;
        out.insert("head".into(), json!(main.head));
        if storage == Storage::ThirdParty {
            out.insert("pins".into(), json!(vendor::pins(view, id)?));
        }
        let file = match (kind, storage) {
            (EntryKind::Note, Storage::Encrypted) => format!("notes/{id}.md.age"),
            (EntryKind::Skill, Storage::Encrypted) => format!("skills/{id}.tar.age"),
            (EntryKind::Note, _) => format!("notes/{id}.md"),
            (EntryKind::Skill, _) => {
                let files = view.package(id);
                let chosen = match path {
                    Some(p) => files
                        .iter()
                        .find(|f| f.path == p)
                        .map(|f| format!("{}{}", skill_dir(id, storage), f.path)),
                    None => skill_file(view, id, storage),
                };
                out.insert("files".into(), json!(files));
                chosen.ok_or_else(|| Code::NotFound.err("the skill has no such file"))?
            }
            _ => format!("{}/{id}.toml", kind.dir()),
        };
        let metadata = format!("skills.d/{id}.toml");
        let fields: Option<Value> = match kind {
            _ if storage == Storage::Encrypted => None,
            EntryKind::Note => match view.read_note(id)? {
                Ok((meta, ..)) => Some(serde_json::to_value(meta)?),
                Err(_) => None,
            },
            EntryKind::Skill if view.contains(&metadata) => Some(view.parse(&metadata)?),
            EntryKind::Skill => None,
            _ => Some(view.parse(&file)?),
        };
        if let Some(fields) = fields {
            out.insert("fields".into(), fields);
        }
        let content = if storage == Storage::Encrypted {
            Err(Unavailable::Encrypted)
        } else if !view.contains(&file) {
            // A snapshot file stored in parts.
            Err(Unavailable::TooLarge)
        } else {
            let bytes = view.read(&file)?.content;
            if redact::suspect(&bytes).is_some() {
                return Err(Code::Blocked.err(
                    "this file holds something that looks like a credential; it is not shown",
                ));
            }
            file_view::readable(&file, &bytes).map(str::to_owned)
        };
        match content {
            Ok(content) => out.insert("content".into(), json!(content)),
            Err(why) => {
                out.insert("content".into(), Value::Null);
                out.insert("unavailable".into(), json!(why))
            }
        };
        out.insert("path".into(), json!(file));
        Ok(Value::Object(out))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Write,
    Delete,
    /// One file of a skill (`library.delete` with `path`).
    DeleteFile,
    Rename,
    /// A third-party snapshot from its source.
    Update,
    /// Third-party skills from an address the person pasted, several at once.
    Add,
    /// The same entry as ciphertext. Only previewed here: `secrets::publish` does it.
    Encrypt,
}

impl Action {
    fn of(name: &str) -> Result<Self> {
        match name {
            "write" => Ok(Self::Write),
            "delete" => Ok(Self::Delete),
            "rename_id" => Ok(Self::Rename),
            "encrypt" => Ok(Self::Encrypt),
            _ => Err(Code::InvalidParams.err("action must be write, delete, rename_id or encrypt")),
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Write => "library.write",
            Self::Delete | Self::DeleteFile => "library.delete",
            Self::Rename => "library.rename_id",
            Self::Update => "vendor.update",
            Self::Add => "vendor.add",
            Self::Encrypt => "library.encrypt",
        }
    }
}

/// One edit held against `main`: the commit it would be, what it does, and which landings of
/// this machine it reaches.
struct Planned {
    kind: EntryKind,
    id: String,
    /// The ID afterwards; `None` after a deletion.
    new_id: Option<String>,
    head: String,
    state: RepoState,
    before: Option<String>,
    after: Option<String>,
    changes: RepoChangeset,
    files: Vec<FileView>,
    effects: Effects,
    summary: Vec<String>,
    details: Vec<String>,
    binding: ConfirmationBinding,
    /// Sets and layouts that use the entry before the edit.
    sets: Vec<Value>,
    layouts: BTreeSet<String>,
    reached: Vec<Value>,
    unresolved: Vec<Unresolved>,
    /// Of an update: where the snapshot comes from and which commits it moves between. Of an
    /// addition: where the skills come from.
    source: Option<Value>,
    /// Of an addition: every skill, `id` being the first.
    added: Vec<Value>,
    /// Of an encryption: what it does not undo, the landings that use the entry, and the files
    /// other accounts stop reading.
    sealed: Option<(&'static str, Vec<String>, Tighten)>,
}

/// Reads a library file on either side of an edit.
pub(super) type Read<'a> = &'a mut dyn FnMut(Side, &str) -> Result<Option<Vec<u8>>>;

/// One landing of this machine, on both sides of an edit.
pub(super) struct Reached {
    pub id: String,
    pub before: Option<Resolved>,
    pub after: Option<Resolved>,
    /// Entries whose version moves.
    pub moved: BTreeSet<(Slot, String)>,
    /// New here, gone, or bound to another root, agent, profile, persona or option.
    pub relocated: bool,
    effects: Effects,
}

impl Reached {
    pub fn touched(&self) -> bool {
        self.relocated || !self.moved.is_empty()
    }
}

#[derive(Default)]
pub(super) struct Landings {
    pub ready: Vec<Resolved>,
    pub failed: Vec<(String, Error)>,
    /// `None`: this machine follows no layout yet.
    pub expansion: Option<Expansion>,
}

/// Every landing of the layout this machine follows, at one tree.
fn landings(ctx: &Ctx, active: &Active, view: &Reviewed<'_>) -> Result<Landings> {
    match &active.local {
        Some(local) => landings_of(ctx, &local.selection, view),
        None => Ok(Landings::default()),
    }
}

/// Every landing these choices of a machine give, at one tree.
pub(super) fn landings_of(
    ctx: &Ctx,
    selection: &Selection,
    view: &Reviewed<'_>,
) -> Result<Landings> {
    let expansion = single::expand(view, ctx.env.home(), selection, &targets::rules())?;
    let (ready, failed) = targets::resolve_all(ctx.env, view, &expansion);
    Ok(Landings {
        ready,
        failed,
        expansion: Some(expansion),
    })
}

/// A landing nothing can be said about now, and why: an entry it uses does not resolve, a
/// variable is missing, the agent is not there. One the person paused is not among them.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Unresolved {
    pub target: String,
    pub title: Option<String>,
    pub agent: Option<String>,
    pub code: String,
    pub message: String,
    pub details: Option<Value>,
}

impl Landings {
    pub fn unresolved(&self, titles: &BTreeMap<String, String>) -> Vec<Unresolved> {
        let landing = |id: &str| self.expansion.as_ref().and_then(|e| e.get(id));
        self.failed
            .iter()
            .filter(|(id, _)| {
                landing(id).is_none_or(|l| l.status != single::expand::Status::Disabled)
            })
            .map(|(id, e)| Unresolved {
                target: id.clone(),
                title: titles.get(id).cloned(),
                agent: landing(id).map(|l| l.agent.clone()),
                code: e.code.clone(),
                message: e.message.clone(),
                details: e.details.clone(),
            })
            .collect()
    }
}

/// An edit after which a landing no longer resolves (conflicting load modes, a missing
/// trigger, the root whose skills directory it shares gone) is refused: this machine could not
/// render it. So is one after which an entry there cannot be read any more.
fn refuse_broken(before: &Landings, after: &Landings) -> Result<()> {
    let unreadable = after.ready.iter().flat_map(|now| {
        let old = before.ready.iter().find(|r| r.target.id == now.target.id);
        let new = now
            .unreadable
            .iter()
            .filter(move |(key, _)| old.is_some_and(|old| !old.unreadable.contains_key(*key)));
        new.map(|((_, id), one)| {
            let mut row = json!({
                "target": now.target.id,
                "code": Code::InvalidFormat.as_str(),
                "message": one.words(id),
                "line": one.line(),
            });
            let kind = match one.kind() {
                EntryKind::Skill => "skill",
                _ => "note",
            };
            row[kind] = json!(id);
            row
        })
    });
    let failed: Vec<_> = after
        .failed
        .iter()
        .filter(|(id, _)| before.ready.iter().any(|r| r.target.id == *id))
        .collect();
    let broken: Vec<Value> = failed
        .iter()
        .map(|(id, e)| json!({"target": id, "code": e.code, "message": e.message}))
        .chain(unreadable)
        .collect();
    if broken.is_empty() {
        return Ok(());
    }
    let mut details = json!({ "targets": broken });
    let unplaced: Vec<String> = (failed.iter().filter_map(|(_, e)| targets::unplaced(e))).collect();
    if !unplaced.is_empty() {
        details["reason"] = json!(format!(
            "{}。要从这套配置中移除那个，得先移除这个",
            unplaced.join("；")
        ));
    }
    Err(Code::Blocked
        .err("this machine could not render these targets after the edit; nothing was written")
        .details(details))
}

/// Compare the landings of both sides entry by entry, with the effects of each move.
pub(super) fn reached(before: Landings, after: Landings, read: Read<'_>) -> Result<Vec<Reached>> {
    let mut old: BTreeMap<String, Resolved> = before
        .ready
        .into_iter()
        .map(|r| (r.target.id.clone(), r))
        .collect();
    let mut pairs: Vec<(String, Option<Resolved>, Option<Resolved>)> = after
        .ready
        .into_iter()
        .map(|r| (r.target.id.clone(), old.remove(&r.target.id), Some(r)))
        .collect();
    pairs.extend(old.into_iter().map(|(id, r)| (id, Some(r), None)));

    let mut out = Vec::new();
    for (id, before, after) in pairs {
        let identity = |r: &Option<Resolved>| {
            r.as_ref()
                .map(|r| effective::identity(&r.instance, &r.target))
                .transpose()
        };
        let items = |r: &Option<Resolved>| {
            r.as_ref()
                .map(|r| effective::items(&r.target))
                .unwrap_or_default()
        };
        let relocated = identity(&before)? != identity(&after)?;
        let (a, d) = (items(&before), items(&after));
        let mut effects = Effects::none();
        if relocated {
            effects.push(
                EffectKind::LayoutChange,
                None,
                format!("新增或移除配置 {id}，或者更改它对应的 agent、目录或选项"),
            );
        }
        let mut moved = BTreeSet::new();
        for key in a.keys().chain(d.keys()).collect::<BTreeSet<_>>() {
            let (x, y) = (a.get(key), d.get(key));
            let version = |item: Option<&Item>| item.map(Item::version).transpose();
            if version(x)? == version(y)? {
                continue;
            }
            moved.insert(key.clone());
            effects.extend(item_effects(key.0, &key.1, x, y, read)?);
        }
        out.push(Reached {
            id,
            before,
            after,
            moved,
            relocated,
            effects: effects.dedup(),
        });
    }
    Ok(out)
}

/// A connection as its file states it, before any target narrows it down.
fn connection(view: &Reviewed<'_>, id: &str) -> Result<Option<ResolvedMcp>> {
    let path = format!("mcp/{id}.toml");
    if !view.contains(&path) {
        return Ok(None);
    }
    let mut fields: Value = view.parse(&path)?;
    let object = fields
        .as_object_mut()
        .ok_or_else(|| Code::InvalidFormat.err("invalid connection"))?;
    object.remove("description");
    let transport = object
        .remove("transport")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    Ok(Some(ResolvedMcp {
        id: id.to_owned(),
        layer: Layer::Common,
        transport,
        fields,
        sha256: String::new(),
    }))
}

/// What a written entry does wherever it is used, whether or not this machine uses it.
fn written_effects(
    kind: EntryKind,
    id: &str,
    before: &Reviewed<'_>,
    after: &Reviewed<'_>,
    read: Read<'_>,
) -> Result<Effects> {
    Ok(match kind {
        EntryKind::Note => {
            // An index shows the title and the description too.
            let text = |view: &Reviewed<'_>| -> Result<Option<String>> {
                if !view.contains(&format!("notes/{id}.md")) {
                    return Ok(None);
                }
                // One that cannot be read is written nowhere: whatever replaces it is new.
                let Ok((head, body, _)) = view.read_note(id)? else {
                    return Ok(None);
                };
                let shown = [head.title, head.description, Some(body)];
                Ok(Some(
                    shown.into_iter().flatten().collect::<Vec<_>>().join("\n"),
                ))
            };
            fx::note_effects(id, text(before)?.as_deref(), text(after)?.as_deref())
        }
        EntryKind::Skill => {
            let (mut old, mut new) = (before.package(id), after.package(id));
            let mut dir = match after.contains(&format!("vendor/{id}/lock.toml")) {
                true => format!("vendor/{id}/"),
                false => format!("skills/{id}/"),
            };
            // A snapshot every agent shares is named as they have it. The landings that use it
            // say the same then, and it is said once.
            let shared = format!("{}/", vendor_ops::DEFAULT);
            let mut files = old.iter().chain(&new);
            if dir.starts_with("vendor/") && files.all(|f| f.path.starts_with(&shared)) {
                for f in old.iter_mut().chain(&mut new) {
                    f.path.drain(..shared.len());
                }
                dir.push_str(&shared);
            }
            fx::skill_effects(
                id,
                (!old.is_empty()).then_some(old.as_slice()),
                Some(&new),
                &mut |side, path| read(side, &format!("{dir}{path}")),
            )?
        }
        EntryKind::Mcp => fx::mcp_effects(
            connection(before, id)?.as_ref(),
            connection(after, id)?.as_ref(),
        ),
        // A set only takes effect through the landings that use it.
        EntryKind::Set => Effects::none(),
        EntryKind::Layout => {
            let path = format!("layouts/{id}.toml");
            let bindings = |view: &Reviewed<'_>| -> Result<Option<Value>> {
                if !view.contains(&path) {
                    return Ok(None);
                }
                let mut fields: Value = view.parse(&path)?;
                if let Some(object) = fields.as_object_mut() {
                    object.remove("title");
                    object.remove("description");
                }
                Ok(Some(fields))
            };
            let mut effects = Effects::none();
            if bindings(before)? != bindings(after)? {
                effects.0.push(Effect {
                    kind: EffectKind::LayoutChange,
                    path: None,
                    entry: Some(id.to_owned()),
                    detail: "改了哪些内容放到哪个 agent".into(),
                });
            }
            effects
        }
    })
}

/// The text of a write. A set can also come as its fields, the ones `library.read` returns, so
/// that a form never has to write TOML.
fn written(kind: EntryKind, params: &Value) -> Result<String> {
    match (text(params, "content"), params.get("fields")) {
        (Some(content), None) => Ok(content.to_owned()),
        (None, Some(fields)) if kind == EntryKind::Set => {
            serde_json::from_value::<Set>(fields.clone())
                .map_err(|_| Code::InvalidParams.err("fields are not those of a set"))?
                .draft_toml()
        }
        _ => Err(Code::InvalidParams.err("content is required, or fields for a set")),
    }
}

/// The layout this machine follows is named in `local.toml`, which no commit rewrites.
fn refuse_followed_layout(active: &Active, kind: EntryKind, id: &str) -> Result<()> {
    match &active.local {
        Some(local) if kind == EntryKind::Layout && local.layout == id => Err(Code::Blocked
            .err("this machine follows this layout; switch to another one first")
            .details(json!({"layout": id, "next": "layout.preview_switch"}))),
        _ => Ok(()),
    }
}

fn planned(ctx: &Ctx, action: Action, params: &Value, impact: bool) -> Result<Planned> {
    let kind = kind_of(params)?;
    let adding = match action {
        Action::Add => Some(link_ops::adding(ctx, params, !impact)?),
        _ => None,
    };
    let ids = match &adding {
        Some(adding) => adding.ids(),
        None => vec![id_of(params, "id")?.to_owned()],
    };
    let id = ids[0].as_str();
    let expected = text(params, "expected");
    let file = text(params, "path");
    let action = match action {
        Action::Delete if file.is_some() => Action::DeleteFile,
        other => other,
    };
    if action == Action::DeleteFile && kind != EntryKind::Skill {
        return Err(Code::InvalidParams.err("path only addresses the files of a skill"));
    }
    let from = text(params, "from");
    let upstream = match action {
        Action::Update => Some(upstream(ctx, id, params, impact)?),
        _ => None,
    };
    with_main(ctx, true, |main| {
        let exists = main.view.stored().contains_key(&(kind, id.to_owned()));
        let before = match exists {
            true => Some(main.view.previous(kind, id)?),
            false => None,
        };
        // A preview may be asked before the entry was read; the edit itself never.
        let expected = match (impact, expected) {
            (true, None) => before.as_deref(),
            (_, given) => given,
        };
        let sealing = match action {
            Action::Encrypt => {
                let sealing = sealing(ctx, main, kind, id)?;
                unchanged(before.as_deref(), expected)?;
                Some(sealing)
            }
            _ => None,
        };
        let (changes, new_id) = match action {
            Action::Encrypt => {
                let sealing = sealing.as_ref().ok_or_else(missing)?;
                (sealing.changes.clone(), Some(id.to_owned()))
            }
            Action::Write => {
                let content = written(kind, params)?;
                let edit = Edit {
                    content: &content,
                    path: file,
                    executable: params["executable"].as_bool(),
                    from,
                };
                (
                    main.view.write(main.head, kind, id, edit, expected)?,
                    Some(id.to_owned()),
                )
            }
            Action::Update => {
                let (_, sources) = upstream.as_ref().ok_or_else(missing)?;
                let guard = ctx.env.guard();
                let import =
                    vendor::prepare_import(guard, main.view, main.head, id, sources, u64::MAX)?;
                let Import::Ready { mut plan, .. } = import else {
                    return Err(Code::TooLarge.err("the new snapshot is too large to be stored"));
                };
                plan.message = format!("update: vendor/{id}");
                (plan, Some(id.to_owned()))
            }
            Action::DeleteFile => {
                let expected = expected.ok_or_else(missing)?;
                let file = file.unwrap_or_default();
                let changes = main.view.delete_file(main.head, id, file, expected)?;
                (changes, Some(id.to_owned()))
            }
            Action::Add => {
                let adding = adding.as_ref().ok_or_else(missing)?;
                let guard = ctx.env.guard();
                (
                    adding.changes(guard, main.view, main.head)?,
                    Some(id.to_owned()),
                )
            }
            Action::Delete | Action::Rename => {
                unchanged(before.as_deref(), expected)?;
                let current = before.as_deref().ok_or_else(missing)?;
                refuse_followed_layout(main.active, kind, id)?;
                if action == Action::Delete {
                    (main.view.delete(main.head, kind, id, current)?, None)
                } else {
                    let to = id_of(params, "new_id")?;
                    (
                        main.view.rename_id(main.head, kind, id, to)?,
                        Some(to.to_owned()),
                    )
                }
            }
        };
        let local = main.active.local.as_ref().map(|l| l.text.as_str());
        if sealing.is_none() {
            main.staging
                .precheck(&changes, main.view.library().root(), local)?;
        }

        // The same library with the edit in it.
        let export = main.staging.export(main.lock, main.head)?;
        materialize(export.path(), &changes)?;
        let mut entries = main.entries.clone();
        for c in &changes.changes {
            match &c.after {
                Some(blob) => entries.insert(c.path.clone(), blob.entry()),
                None => entries.remove(&c.path),
            };
        }
        let library = Library::open(export.path())?;
        let opener = Arc::new(Opener::new(ctx.env));
        if let Some(s) = &sealing {
            opener.assume(&s.path, &s.cipher, &s.plain)?;
        }
        let view = library.reviewed(&entries)?.opened(opener.clone());
        let old_root = main.view.library().root();
        let mut read = |side: Side, path: &str| {
            let root = match side {
                Side::Approved => old_root,
                Side::Desired => export.path(),
            };
            sealed::read(Some(&opener), path, &|p| Ok(fs::read(root.join(p)).ok()))
        };

        let mut effects = match action {
            Action::Encrypt => sealing
                .as_ref()
                .map(|s| s.effects.clone())
                .unwrap_or_default(),
            Action::Write | Action::DeleteFile | Action::Update | Action::Add => {
                let mut effects = Effects::none();
                for id in &ids {
                    effects.extend(written_effects(kind, id, main.view, &view, &mut read)?);
                }
                // `skill_effects` reports a script that goes, not a text. Whoever takes one out
                // of the library confirms it like any other deletion.
                let gone = match action {
                    Action::DeleteFile => file.map(|f| (f, format!("从技能「{id}」里删掉 {f}"))),
                    _ => from
                        .zip(file)
                        .map(|(old, new)| (old, format!("技能「{id}」里的 {old} 改名为 {new}"))),
                };
                if let Some((file, detail)) = gone {
                    effects.0.push(Effect {
                        kind: EffectKind::Deletion,
                        path: Some(format!("{id}/{file}")),
                        entry: Some(id.to_owned()),
                        detail,
                    });
                }
                effects
            }
            _ => Effects(vec![Effect {
                kind: EffectKind::Deletion,
                path: None,
                entry: Some(id.to_owned()),
                detail: format!("知识库里不再有{}「{id}」", kind.label()),
            }]),
        };
        let before_edit = landings(ctx, main.active, main.view)?;
        let mut landed = landings(ctx, main.active, &view)?;
        refuse_broken(&before_edit, &landed)?;
        let mut titles = BTreeMap::new();
        if impact {
            for (view, side) in [(main.view, &before_edit), (&view, &landed)] {
                if let Some(expansion) = &side.expansion {
                    titles.extend(adapter_ops::titles(view, expansion));
                }
            }
        }
        let unresolved = landed.unresolved(&titles);
        let expansion = landed.expansion.take();
        let hidden = sealing.as_ref().map(|_| format!("{}/{id}", kind.dir()));
        let open = match &hidden {
            Some(entry) => Tighten::find(ctx.env, entry)?,
            None => Tighten::default(),
        };
        let sealed = sealing.as_ref().map(|s| {
            let uses = |r: &&Resolved| {
                let items = effective::items(&r.target);
                items.keys().any(|(slot, i)| i == id && slot.kind() == kind)
            };
            let users = landed.ready.iter().filter(uses);
            (s.notice, users.map(|r| r.target.id.clone()).collect(), open)
        });
        let mut reached = reached(before_edit, landed, &mut read)?;
        let confidential = Confidential::load(main.staging).with(hidden.as_deref());
        for r in &mut reached {
            confidential.screen(&mut r.effects);
            // What an encryption changes here waits for the next round and its own decision.
            if sealing.is_none() {
                effects.extend(Effects(r.effects.0.clone()));
            }
        }
        let effects = effects.dedup();

        // The files of the library this edit writes; it never writes an encrypted entry.
        let differ = Differ::new(ctx.env.home(), Confidential::default());
        let mut files: Vec<FileView> = changes
            .changes
            .iter()
            .filter_map(|c| {
                let before = c
                    .before
                    .as_ref()
                    .and_then(|_| read(Side::Approved, &c.path).ok()?);
                let after = c.after.as_ref().map(|b| b.content.as_slice());
                let was = c.before.as_ref().is_some_and(|b| b.executable);
                let bit = c.after.as_ref().map(|b| b.executable);
                let bit = bit.filter(|now| *now != was);
                let mut view = file_view::file_view(&c.path, before.as_deref(), after, &differ)
                    .or_else(|| bit.map(|_| FileView::same(&c.path)))?;
                view.executable = bit;
                Some(view)
            })
            .collect();
        if sealing.is_some() {
            files.iter_mut().for_each(FileView::conceal);
        }
        let mut summary = vec![match (action, &new_id) {
            (Action::Encrypt, _) => format!("把{}「{id}」整份加密", kind.label()),
            (Action::DeleteFile, _) => {
                format!("从技能「{id}」里删掉 {}", file.unwrap_or_default())
            }
            (Action::Write, _) if from.is_some() => format!(
                "把技能「{id}」里的 {} 改名为 {}",
                from.unwrap_or_default(),
                file.unwrap_or_default()
            ),
            (Action::Write, _) if before.is_none() => format!("新建{}「{id}」", kind.label()),
            (Action::Write, _) => format!("保存{}「{id}」的改动", kind.label()),
            (Action::Update, _)
                if upstream
                    .iter()
                    .flat_map(|(pins, next)| pins.iter().zip(next))
                    .all(|(pin, next)| pin.commit == next.commit) =>
            {
                format!("别人写的技能「{id}」的版本不变，只改来源记录")
            }
            (Action::Update, _) => format!("把别人写的技能「{id}」更新到来源里的新版本"),
            (Action::Add, _) => format!("添加别人写的技能「{}」", ids.join("」「")),
            (_, Some(to)) => format!("把{}「{id}」改名为「{to}」", kind.label()),
            (_, None) => format!("从知识库删除{}「{id}」", kind.label()),
        }];
        let mut details = Vec::new();
        if let Some(adding) = &adding {
            adding.describe(&mut summary, &mut details);
        }
        let named = files.iter().map(|f| {
            let verb = match f.change {
                Change::Create => "新建",
                Change::Remove => "删除",
                _ => "修改",
            };
            let bit = match f.executable {
                Some(true) => "，以后可以直接运行",
                Some(false) => "，以后不能直接运行",
                None => "",
            };
            format!("{verb} {}{bit}", f.path)
        });
        // Every file of a new package is new; how many there are is said above.
        match action {
            Action::Add => details.extend(named),
            _ => summary.extend(named),
        }
        if kind == EntryKind::Mcp && action == Action::Write {
            grants::describe(
                &mut summary,
                &mut details,
                connection(main.view, id)?.as_ref(),
                connection(&view, id)?.as_ref(),
            );
        }
        let source = upstream.as_ref().map(|(pins, next)| {
            json!({
                "repo": pins[0].repo,
                "license": pins[0].license,
                "from_branch": pins[0].branch,
                "branch": next[0].branch,
                "from_commit": pins[0].commit,
                "commit": next[0].commit,
                "binaries": next
                    .iter()
                    .flat_map(|c| c.binary_sha256.keys().map(|p| format!("{}/{p}", c.variant)))
                    .collect::<Vec<_>>(),
            })
        });
        if let Some((pins, next)) = &upstream {
            summary.push(format!("来源 {}，许可 {}", pins[0].repo, pins[0].license));
            let named = |branch: &Option<String>| match branch {
                Some(name) => format!("「{name}」分支"),
                None => "默认分支".to_owned(),
            };
            let followed: BTreeSet<String> = pins.iter().map(|p| named(&p.branch)).collect();
            let follow = named(&next[0].branch);
            if followed.iter().any(|from| *from != follow) {
                let from: Vec<String> = followed.into_iter().collect();
                summary.push(format!(
                    "以后看新版本，从跟来源的{}改成跟{follow}",
                    from.join("、")
                ));
            } else {
                summary.push(format!("看新版本跟来源的{follow}"));
            }
            details.push(format!(
                "「{id}」的来源提交从 {} 换成 {}",
                pins[0].commit, next[0].commit
            ));
            for c in next {
                for (path, sha) in &c.binary_sha256 {
                    summary.push(format!("带二进制文件 {}/{path}", c.variant));
                    details.push(format!("{}/{path} 的内容摘要 {sha}", c.variant));
                }
            }
        }
        let (source, added) = match &adding {
            Some(adding) => adding.view().map(|(from, rows)| (Some(from), rows))?,
            None => (source, Vec::new()),
        };
        let index = Index::new(main.view)?;
        let (sets, layouts) = (index.sets(kind, id), index.layouts(kind, id));
        if matches!(action, Action::Delete | Action::Rename) {
            let named: Vec<String> = index
                .sets(kind, id)
                .iter()
                .filter_map(|v| v["id"].as_str().map(str::to_owned))
                .collect();
            if !named.is_empty() {
                summary.push(format!("这些分组在用它，会一起改：{}", named.join("、")));
            }
            if !layouts.is_empty() {
                let layouts: Vec<&str> = layouts.iter().map(String::as_str).collect();
                summary.push(format!("用到它的配置方案：{}", layouts.join("、")));
            }
        }
        let touched: Vec<&str> = reached
            .iter()
            .filter(|r| r.touched())
            .map(|r| r.id.as_str())
            .collect();
        summary.push(match touched.is_empty() {
            true => "这台电脑上没有配置受影响".to_owned(),
            false => format!("这台电脑上受影响的配置：{}", touched.join("、")),
        });
        if !unresolved.is_empty() {
            let ids: Vec<&str> = unresolved.iter().map(|u| u.target.as_str()).collect();
            summary.push(format!("暂时算不出影响的配置：{}", ids.join("、")));
        }
        let after = match &new_id {
            // Another ciphertext every time: nothing to compare with.
            _ if sealing.is_some() => None,
            _ if adding.is_some() => adding.as_ref().map(|a| a.version(&view)).transpose()?,
            Some(id) => Some(view.previous(kind, id)?),
            None => None,
        };
        let binding = ConfirmationBinding::new(
            action.method(),
            ids.iter()
                .map(|id| format!("{}/{id}", kind_name(kind)))
                .collect(),
            digest_json(&(main.head, &before))?,
            after.clone().unwrap_or_default(),
            changes.digest()?,
        );
        let rows = match impact {
            false => Vec::new(),
            true => {
                let edited = Edited {
                    view: &view,
                    root: export.path(),
                    selection: main.active.local.as_ref().map(|l| &l.selection),
                    expansion: expansion.as_ref(),
                    sealing: hidden.as_deref(),
                };
                rows(ctx, main, &edited, &reached, &titles, &mut read)?
            }
        };
        Ok(Planned {
            kind,
            id: id.to_owned(),
            new_id,
            head: main.head.to_owned(),
            state: main.active.state.clone(),
            before,
            after,
            changes,
            files,
            effects,
            summary,
            details,
            binding,
            sets,
            layouts,
            reached: rows,
            unresolved,
            source,
            added,
            sealed,
        })
    })
}

fn unchanged(current: Option<&str>, expected: Option<&str>) -> Result<()> {
    let current = current.ok_or_else(missing)?;
    if expected.is_some_and(|e| e != current) {
        return Err(Code::PlanChanged.err("the entry changed since it was read; read it again"));
    }
    Ok(())
}

/// The library after `library.encrypt` of an entry it stores as plain text.
fn sealing(ctx: &Ctx, main: &Main, kind: EntryKind, id: &str) -> Result<Sealing> {
    if !matches!(kind, EntryKind::Note | EntryKind::Skill) {
        return Err(Code::InvalidParams.err("only a note or a skill can be encrypted"));
    }
    match main.view.stored().get(&(kind, id.to_owned())) {
        Some(Storage::Plain) => Vault::open(ctx.env)?.sealing(kind_name(kind), id),
        Some(Storage::Encrypted) => {
            Err(Code::Blocked.err(format!("{}「{id}」已经加密了", kind.label())))
        }
        Some(Storage::ThirdParty) => Err(Code::Blocked.err(format!(
            "「{id}」是别人写的技能，保存的副本要和来源一致，不能加密"
        ))),
        None => Err(missing()),
    }
}

/// The recorded sources of a stored third-party skill, and the same variants at the wanted
/// commit in an isolated checkout.
fn upstream(
    ctx: &Ctx,
    id: &str,
    params: &Value,
    newest: bool,
) -> Result<(Vec<vendor::Pin>, Vec<vendor::Checkout>)> {
    let pins = with_main(ctx, true, |main| vendor::pins(main.view, id))?;
    let branch = vendor_ops::branch(&pins, text(params, "branch"))?;
    let want = match (text(params, "commit"), &branch) {
        (Some(commit), _) => Want::Commit(commit),
        (None, _) if !newest => return Err(Code::InvalidParams.err("name the previewed commit")),
        (None, Some(branch)) => Want::Branch(branch),
        (None, None) => Want::Latest,
    };
    let sources = vendor_ops::upstream(ctx, id, &pins, &want, branch.as_deref())?;
    Ok((pins, sources))
}

/// The other side of a comparison: the library and this machine's choices after the edit.
pub(super) struct Edited<'a> {
    pub view: &'a Reviewed<'a>,
    /// Where that library is exported.
    pub root: &'a Path,
    pub selection: Option<&'a Selection>,
    pub expansion: Option<&'a Expansion>,
    /// An entry (`notes/<id>`) the edit encrypts: its text counts as encrypted here.
    pub sealing: Option<&'a str>,
}

/// One row per landing of this machine that the edit reaches ([`Impact::row`]).
pub(super) fn rows(
    ctx: &Ctx,
    main: &Main,
    edited: &Edited,
    reached: &[Reached],
    titles: &BTreeMap<String, String>,
    read: Read<'_>,
) -> Result<Vec<Value>> {
    let ledger = effective_ops::ledger(ctx.env)?;
    let mode = match &main.active.local {
        Some(local) => AutoApply::from_local_toml(&local.text)?,
        None => AutoApply::Text,
    };
    let gone = reached
        .iter()
        .filter(|r| r.after.is_none())
        .map(|r| r.id.clone())
        .collect();
    let at = Impact {
        ctx: Ctx {
            env: ctx.env,
            caller: ctx.caller,
            op: ctx.op,
            lock: Some(main.lock),
            confirmed: None,
            source: ctx.source,
        },
        main,
        view: edited.view,
        selection: edited.selection,
        expansion: edited.expansion,
        gone: &gone,
        ledger: &ledger,
        mode,
        from: edited.root,
        sealing: edited.sealing,
        to: &main.active.state.repo,
    };
    let mut rows = Vec::new();
    for r in reached {
        rows.extend(at.row(r, titles.get(&r.id), read)?);
    }
    Ok(rows)
}

/// What a round would do with an edit on this machine, without writing anything (a round
/// itself writes held copies).
struct Impact<'a> {
    ctx: Ctx<'a>,
    main: &'a Main<'a>,
    /// The edited library, and what the layout this machine follows is in it.
    view: &'a Reviewed<'a>,
    selection: Option<&'a Selection>,
    expansion: Option<&'a Expansion>,
    /// Landings of this machine it no longer has.
    gone: &'a BTreeSet<String>,
    ledger: &'a Ledger,
    mode: AutoApply,
    /// The export the edited library was resolved on, and the worktree agents read later.
    from: &'a Path,
    to: &'a Path,
    sealing: Option<&'a str>,
}

impl Impact<'_> {
    /// This landing is the one the ledger knows: a round freezes everything of any other.
    fn known(&self, r: &Reached) -> Result<bool> {
        Ok(match (self.ledger.landings.get(&r.id), &r.after) {
            (Some(l), Some(after)) => {
                effective::identity(&l.instance, &l.target)?
                    == effective::identity(&after.instance, &after.target)?
            }
            _ => false,
        })
    }

    /// Entries the edit leaves alone that are in `main`, not live here yet and not waiting for
    /// a decision (right after an import, say): the round takes them along, by the same tiers.
    fn also(
        &self,
        r: &Reached,
        read: Read<'_>,
    ) -> Result<BTreeMap<(Slot, String), BTreeSet<Reason>>> {
        let mut out = BTreeMap::new();
        let Some(after) = &r.after else {
            return Ok(out);
        };
        let live = match self.ledger.landings.get(&r.id) {
            Some(l) => effective::items(&l.target),
            None => BTreeMap::new(),
        };
        let main = effective::items(&after.target);
        let known = self.known(r)?;
        for key in live.keys().chain(main.keys()).collect::<BTreeSet<_>>() {
            let entry = EntryKey::new(&r.id, key.0, &key.1);
            if r.moved.contains(key)
                || after.unreadable.contains_key(key)
                || self.ledger.held(&entry).is_some()
                || self.ledger.pin(&entry).is_some()
            {
                continue;
            }
            let (a, d) = (live.get(key), main.get(key));
            if a.map(Item::version).transpose()? == d.map(Item::version).transpose()? {
                continue;
            }
            let mut reasons: BTreeSet<Reason> = item_effects(key.0, &key.1, a, d, read)?
                .0
                .iter()
                .map(|e| Reason::Effect { kind: e.kind })
                .collect();
            if !known {
                reasons.insert(Reason::Layout);
            }
            if self.mode == AutoApply::Off {
                reasons.insert(Reason::Off);
            }
            out.insert(key.clone(), reasons);
        }
        Ok(out)
    }

    /// One landing: its entries that move, how a round would treat them, the budget and the
    /// native files. `None` when a round would do nothing there.
    fn row(&self, r: &Reached, title: Option<&String>, read: Read<'_>) -> Result<Option<Value>> {
        let mut also = self.also(r, read)?;
        if !r.touched() && also.is_empty() {
            return Ok(None);
        }
        let key = |(slot, id): &(Slot, String)| EntryKey::new(&r.id, *slot, id);
        let waiting: Vec<String> = r
            .moved
            .iter()
            .map(key)
            .filter(|k| self.ledger.held(k).is_some() || self.ledger.pin(k).is_some())
            .map(|k| k.to_string())
            .collect();
        let mut reasons: BTreeSet<Reason> = r
            .effects
            .0
            .iter()
            .map(|e| Reason::Effect { kind: e.kind })
            .collect();
        if r.touched() {
            if r.relocated || !self.known(r)? {
                reasons.insert(Reason::Layout);
            }
            if self.mode == AutoApply::Off {
                reasons.insert(Reason::Off);
            }
        }
        for key in r.moved.iter().map(key) {
            if let Some(held) = self.ledger.held(&key) {
                reasons.extend(held.reasons.iter().cloned());
            }
            if self.ledger.pin(&key).is_some() {
                reasons.insert(Reason::Pinned);
            }
        }
        let mut effects = Effects(r.effects.0.clone());
        let at = r.after.as_ref().or(r.before.as_ref()).map(|r| &r.instance);
        let taken = load_state(self.ctx.env.paths())?;
        let standing = at.map(|at| Standing::of(&self.ledger, &taken, &r.id, at));
        let left_alone = match standing.unwrap_or(Standing::Open) {
            Standing::Open => None,
            Standing::Abandoned => Some(Reason::Abandoned),
            Standing::GivenBack => Some(Reason::GivenBack),
            Standing::NotStarted => Some(Reason::NotStarted),
            Standing::WrittenBack => Some(Reason::WrittenBack),
            Standing::Lost => Some(Reason::TakeoverLost),
        };
        let files = match &r.after {
            _ if left_alone.is_some() => {
                // Whatever moves, a round leaves this landing alone.
                reasons = left_alone.into_iter().collect();
                also.clear();
                Ok((Vec::new(), Effects::none(), Effects::none()))
            }
            None => (self.leaving(&r.id)).map(|files| (files, Effects::none(), Effects::none())),
            Some(after) => self.landed(r, after, &mut also),
        };
        let (files, error) = match files {
            Ok((files, derived, along)) => {
                // An entry that waits for another reason is held before anything is rendered.
                if class_of(&reasons) == Class::Auto {
                    reasons.extend(derived.0.iter().map(|e| Reason::Effect { kind: e.kind }));
                    effects.extend(derived);
                }
                if class_of(&reasons) != Class::Auto {
                    effects.extend(along);
                }
                (files, None)
            }
            Err(e) => {
                if e.code == Code::ExternalChange.as_str() {
                    reasons.insert(Reason::HandEdit);
                }
                if let Some(stopped) = at.and_then(|at| self.ctx.env.adapters().stopped(at)) {
                    reasons.insert(stopped.reason);
                }
                (Vec::new(), Some(e))
            }
        };
        let budget = |side: &Option<Resolved>| side.as_ref().map(|r| compose::budget(&r.target));
        let any = r.after.as_ref().or(r.before.as_ref()).map(|r| &r.target);
        let mut out = json!({
            "target": r.id,
            "title": title,
            "agent": any.map(|t| &t.agent),
            "persona": any.and_then(|t| t.persona.as_ref()),
            "items": r.moved.iter().map(|k| key(k).to_string()).collect::<Vec<_>>(),
            "class": class_of(&reasons),
            "reasons": reasons,
            "effects": effects.dedup(),
            "budget": {"before": budget(&r.before), "after": budget(&r.after)},
            "files": files,
        });
        if !waiting.is_empty() {
            out["waiting"] = json!(waiting);
        }
        if !also.is_empty() {
            out["also"] = also
                .iter()
                .map(|(k, reasons)| {
                    json!({
                        "item": key(k).to_string(),
                        "class": class_of(reasons),
                        "reasons": reasons,
                    })
                })
                .collect();
        }
        if let Some(e) = error {
            out["error"] = json!({"code": e.code, "message": e.message, "details": e.details});
        }
        Ok(Some(out))
    }

    /// The native files of a landing, and what writing them adds to the effects of the edit. As
    /// in a round, an entry whose native change turns out to need a decision is left out and
    /// the rest is rendered again. Last, who else reads what the edit writes there.
    fn landed(
        &self,
        r: &Reached,
        after: &Resolved,
        also: &mut BTreeMap<(Slot, String), BTreeSet<Reason>>,
    ) -> Result<(Vec<FileSummary>, Effects, Effects)> {
        loop {
            let native_ops::Impact {
                files,
                effects: derived,
                along: known,
            } = self.files(r, after, also)?;
            let (mut effects, mut along) = (Effects::none(), Effects::none());
            let mut held = false;
            for (key, found) in derived {
                match also.get_mut(&(key.slot, key.id)) {
                    Some(reasons) => {
                        for e in found.0 {
                            held |= reasons.insert(Reason::Effect { kind: e.kind });
                        }
                    }
                    None => effects.extend(found),
                }
            }
            for (key, found) in known {
                if !also.contains_key(&(key.slot, key.id)) {
                    along.extend(found);
                }
            }
            if !held {
                return Ok((files, effects, along));
            }
        }
    }

    /// The landing with this edit accepted, what the round applies by itself in it, and
    /// everything else left as it is live now. A landing this machine has not applied yet, or
    /// that is bound elsewhere now, is only ever accepted whole, so it is shown whole.
    fn files(
        &self,
        r: &Reached,
        after: &Resolved,
        also: &BTreeMap<(Slot, String), BTreeSet<Reason>>,
    ) -> Result<native_ops::Impact> {
        let paths = self.ctx.env.paths();
        let live = match self.known(r)? {
            true => self
                .ledger
                .rendered(paths)?
                .into_iter()
                .find(|(_, t)| t.id == r.id),
            false => None,
        };
        let target = self.served(&after.target);
        let mut chosen = live
            .as_ref()
            .map(|(_, t)| effective::items(t))
            .unwrap_or_default();
        let taken = also
            .iter()
            .filter(|(_, reasons)| class_of(*reasons) == Class::Auto)
            .map(|(key, _)| key);
        let moving: BTreeSet<_> = r.moved.iter().chain(taken).cloned().collect();
        for (key, mut item) in effective::items(&target) {
            if live.is_some() && !moving.contains(&key) {
                continue;
            }
            if let Item::Mcp(m) = &mut item {
                exec::expand(&mut m.fields, &mut |sid| {
                    let skill = target.skills.iter().find(|s| s.id == sid).ok_or_else(|| {
                        Code::Blocked.err("a connection names a skill this target does not install")
                    })?;
                    held::skill_dir(paths, sid, &skill.files)
                })?;
            }
            chosen.insert(key, item);
        }
        let kept = effective::items(&target);
        chosen.retain(|key, _| kept.contains_key(key) || !r.moved.contains(key));
        let order = [target.clone()];
        let shown = effective::with_items(&target, &order, &chosen);
        let resolved = Resolved {
            unreadable: after.unreadable.clone(),
            kept: BTreeMap::new(),
            first: false,
            instance: after.instance.clone(),
            target,
        };
        let moving = moving
            .iter()
            .map(|(slot, id)| EntryKey::new(&r.id, *slot, id))
            .collect();
        native_ops::impact(
            &self.ctx,
            &resolved,
            &shown,
            &self.copies(&resolved.target)?,
            self.ledger,
            self.expansion,
            Confidential::load(self.main.staging).with(self.sealing),
            live.as_ref(),
            &moving,
        )
    }

    /// What goes with landing `id`, which the edited layout no longer has.
    fn leaving(&self, id: &str) -> Result<Vec<FileSummary>> {
        let Some(selection) = self.selection else {
            return Ok(Vec::new());
        };
        let owned = Writer::new(self.ctx.env.paths()).ownership()?;
        let fates = leaving::fates(&self.ctx, self.view, selection, &owned, self.gone)?;
        let differ = Differ::new(self.ctx.env.home(), Confidential::load(self.main.staging));
        let mut files = differ.files(&fates.changes, &owned);
        // Several may leave at once: each names its own files, and the directories above them.
        files.retain(|f| {
            owned.iter().any(|(path, fragments)| {
                path.starts_with(&f.path)
                    && fragments.iter().any(|x| x.readers.iter().any(|r| r == id))
            })
        });
        Ok(files)
    }

    /// Private copies of encrypted packages this machine has not written yet. An edit never
    /// changes them, so they are what `main` holds.
    fn copies(&self, target: &ResolvedTarget) -> Result<Vec<FileChange>> {
        let paths = self.ctx.env.paths();
        let root = held::root(paths);
        let mut out = Vec::new();
        for s in target.skills.iter().filter(|s| s.source.starts_with(&root)) {
            out.extend(held::skill(paths, self.main.staging, self.main.head, s)?.changes);
        }
        Ok(out)
    }

    /// Links point at the active worktree; copies are read from the export, where the edited
    /// bytes are.
    fn served(&self, target: &ResolvedTarget) -> ResolvedTarget {
        let mut out = targets::rebase(target.clone(), self.from, self.to);
        for (s, original) in out.skills.iter_mut().zip(&target.skills) {
            if s.install == SkillInstall::Copy {
                s.source = original.source.clone();
            }
        }
        out
    }
}

/// What an edit would do, before anyone confirms anything: the repository files, every landing
/// of this machine it reaches with the native files and the budget, the tier, and the digest
/// (`plan`) that binds the edit to exactly this.
pub(super) fn preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let action = Action::of(text(params, "action").unwrap_or_default())?;
    show(params, planned(ctx, action, params, true)?)
}

/// `preview` of a third-party snapshot moved to another commit of its source.
pub(super) fn update_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    let params = json!({
        "kind": "skill",
        "action": "update",
        "id": params["id"],
        "commit": params["commit"],
        "branch": params["branch"],
    });
    let mut p = planned(ctx, Action::Update, &params, true)?;
    let source = p.source.take();
    let mut out = show(&params, p)?;
    out["source"] = json!(source);
    Ok(out)
}

/// What an address leads to, and once skills are chosen, what adding them would do.
pub(super) fn add_preview(ctx: &Ctx, params: &Value) -> Result<Value> {
    if params.get("skills").is_none() {
        return link_ops::look(ctx, params);
    }
    let mut p = planned(ctx, Action::Add, &adds(params), true)?;
    let (source, skills) = (p.source.take(), std::mem::take(&mut p.added));
    let mut out = show(&json!({"action": "add"}), p)?;
    out["source"] = json!(source);
    out["skills"] = json!(skills);
    // Words alone are confirmed as well when they are somebody else's.
    if out["assurance"].is_null() {
        out["assurance"] = json!(Assurance::Presence);
    }
    Ok(out)
}

fn adds(params: &Value) -> Value {
    let mut params = params.clone();
    params["kind"] = json!("skill");
    params
}

fn show(params: &Value, p: Planned) -> Result<Value> {
    // `library.encrypt` shows and binds its own confirmation.
    let plan = match p.sealed {
        Some(_) => None,
        None => Some(p.binding.digest()?),
    };
    let mut out = json!({
        "action": text(params, "action"),
        "kind": p.kind,
        "id": p.id,
        "new_id": p.new_id.filter(|id| *id != p.id),
        "head": p.head,
        "plan": plan,
        "version": p.before,
        "next_version": p.after,
        "unchanged": p.files.is_empty(),
        "tier": p.effects.tier(),
        "assurance": (!p.effects.is_empty()).then(|| p.effects.assurance()),
        "effects": p.effects,
        "changes": p.files,
        "sets": p.sets,
        "layouts": p.layouts,
        "targets": p.reached,
        "unresolved": p.unresolved,
    });
    if let Some((notice, readers, open)) = p.sealed {
        out["notice"] = json!(notice);
        out["readers"] = json!(readers);
        out["tightens"] = json!(open.rows());
    }
    Ok(out)
}

fn prepare(ctx: &Ctx, params: &Value, action: Action) -> Result<Prepared> {
    // The same membership rule as a confirmed reclaim: a device the library does not trust yet
    // could never publish the commit.
    Vault::open(ctx.env)?.require_member()?;
    let p = planned(ctx, action, params, false)?;
    if text(params, "plan").is_some_and(|plan| Some(plan) != p.binding.digest().ok().as_deref()) {
        return Err(ctx.env.probes().or_silent(
            Code::PlanChanged
                .err("the library changed since this edit was previewed; preview it again"),
        ));
    }
    let staging = trusted_staging(ctx.env, &p.state);
    let paths: Vec<String> = p.changes.paths().map(str::to_owned).collect();
    let conflicts = staging.conflicts(&p.state.repo, &paths)?;
    if !conflicts.is_empty() {
        return Err(Code::ExternalChange
            .err("the active worktree has local changes in files this edit writes; nothing was committed")
            .details(json!({"paths": conflicts})));
    }
    Ok(Prepared {
        binding: p.binding.clone(),
        effects: p.effects.clone(),
        summary: p.summary.clone(),
        details: p.details.clone(),
        state: Box::new(p),
    })
}

pub(super) fn write_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    prepare(ctx, params, Action::Write)
}

pub(super) fn update_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let mut params = params.clone();
    params["kind"] = json!("skill");
    prepare(ctx, &params, Action::Update)
}

pub(super) fn add_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    prepare(ctx, &adds(params), Action::Add)
}

pub(super) fn delete_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    prepare(ctx, params, Action::Delete)
}

pub(super) fn rename_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    prepare(ctx, params, Action::Rename)
}

/// Commit the edit and run one C4 round on it in the same transaction. Plain text applies to
/// this machine's targets by the ordinary rules and is recorded; anything else is frozen and
/// waits for `sync.decide`. Without the round the active worktree would lag behind `main` and
/// every operation that reads it would stop until the next sync.
pub(super) fn commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    _: Option<Confirmation>,
) -> Result<Value> {
    let p: Planned = downcast(prepared)?;
    let staging = trusted_staging(ctx.env, &p.state);
    let commit = staging.commit_confirmed(&tx.lock, &p.changes, &p.state.repo)?;
    let written = commit != p.head;
    let apply = match written {
        false => Value::Null,
        true => match effective_ops::round(ctx.env, &tx.lock, &commit, None) {
            Ok(report) => report,
            Err(e) => json!({"error": e}),
        },
    };
    let mut out = json!({
        "kind": p.kind,
        "id": p.new_id.as_ref().unwrap_or(&p.id),
        "commit": commit,
        "written": written,
        "version": p.after,
        "changes": p.files
            .iter()
            .map(|f| json!({"path": f.path, "change": f.change}))
            .collect::<Vec<_>>(),
        "apply": apply,
        "next": "the commit stays on this machine until sync.run publishes it",
    });
    if !p.added.is_empty() {
        out["ids"] = p.added.iter().map(|skill| skill["id"].clone()).collect();
    }
    Ok(out)
}
