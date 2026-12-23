//! What a change of native files brings onto this machine, graded like the entries it comes from.
//!
//! A round, a decision and an undo know which entries move and grade them (`item_effects`).
//! Putting files back from a receipt, or over a hand edit, only has bytes: every managed region
//! that will hold other content than it does now is read as an entry of its kind and goes
//! through the same function, so whatever that comes to grade is graded here too.
//!
//! Both sides are the nodes of the change set, never what a receipt says was written. Records
//! only say where a region is and name the entries in it. What goes away is not judged here
//! (`transforms::derive_effects`), nor what a link leads to: a new or changed link needs the
//! device owner already.
use super::item_effects;
use crate::{
    v2::{
        adapter::transforms::{marked, structured::get_pointer, swap},
        contract::{
            sha256_hex, Changeset, Code, Effect, EffectKind, Effects, EntryKind, Fragment, Layer,
            NodeState, Ownership, ResolvedMcp, ResolvedNote, ResolvedSkill, SkillFile,
            SkillInstall,
        },
        diff::document,
        effective::{held, Item},
        effects::{Side, Slot},
    },
    Result,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Files of one installed package that change, by their path in it.
#[derive(Default)]
struct Package<'a> {
    ids: BTreeSet<&'a str>,
    now: BTreeMap<String, NodeState>,
    then: BTreeMap<String, &'a NodeState>,
}

/// Whole-node records of `path`, now and after the change.
fn whole<'a>(
    changes: &'a Changeset,
    owned: &'a Ownership,
    path: &Path,
) -> impl Iterator<Item = &'a Fragment> {
    let next = changes.changes.iter().find(|c| c.path == path);
    owned
        .get(path)
        .into_iter()
        .flatten()
        .chain(next.into_iter().flat_map(|c| &c.fragments))
        .filter(|f| f.locator.is_none())
}

/// Where the package with this file starts: the outermost of the directories above it that
/// belong to the same entry.
fn root(changes: &Changeset, owned: &Ownership, path: &Path) -> PathBuf {
    let entries = |path: &Path| -> BTreeSet<(EntryKind, String)> {
        whole(changes, owned, path)
            .flat_map(|f| &f.sources)
            .map(|s| (s.kind, s.id.clone()))
            .collect()
    };
    let own = entries(path);
    let above = path.parent().unwrap_or(path);
    above
        .ancestors()
        .take_while(|dir| !entries(dir).is_disjoint(&own))
        .last()
        .unwrap_or(above)
        .to_path_buf()
}

/// The content of a region: the text of a marked block, or the value of a key.
fn content(node: Option<&NodeState>, path: &Path, at: &str) -> Result<Option<Value>> {
    let Some(NodeState::File { content, .. }) = node else {
        return Ok(None);
    };
    let unreadable = || Code::Blocked.err("the file cannot be read as text or settings");
    let text = std::str::from_utf8(content).map_err(|_| unreadable())?;
    if !at.starts_with('/') {
        return Ok(marked::extract(text, at, marked::END)?.map(Value::String));
    }
    let doc = document(&path.to_string_lossy(), text).ok_or_else(unreadable)?;
    Ok(get_pointer(&doc, at)?.cloned())
}

fn note(id: &str, body: String) -> Item {
    Item::Always(ResolvedNote {
        id: id.to_owned(),
        layer: Layer::Common,
        title: String::new(),
        body,
        sha256: String::new(),
    })
}

fn connection(id: &str, fields: Value) -> Item {
    Item::Mcp(ResolvedMcp {
        id: id.to_owned(),
        layer: Layer::Common,
        transport: String::new(),
        fields,
        sha256: String::new(),
    })
}

fn package<'n>(id: &str, files: impl Iterator<Item = (&'n String, &'n NodeState)>) -> Item {
    Item::Skill(ResolvedSkill {
        id: id.to_owned(),
        layer: Layer::Common,
        root: String::new(),
        install: SkillInstall::Copy,
        sha256: String::new(),
        source: PathBuf::new(),
        files: files
            .map(|(path, node)| {
                let bytes = bytes(node);
                SkillFile {
                    path: path.clone(),
                    sha256: sha256_hex(bytes),
                    executable: node.executable(),
                    len: bytes.len() as u64,
                }
            })
            .collect(),
    })
}

fn bytes(node: &NodeState) -> &[u8] {
    match node {
        NodeState::File { content, .. } => content,
        _ => &[],
    }
}

/// Effects of what is not there now, or is there with other content, and will be after
/// `changes`. `known` are effects the caller has from the entries themselves: the same kind for
/// the same entry is not said twice.
pub(crate) fn native_effects(
    changes: &Changeset,
    owned: &Ownership,
    known: &Effects,
) -> Result<Effects> {
    let mut out = Effects::none();
    let mut add = |found: Effects, ids: &BTreeSet<&str>, at: &Path| {
        for mut e in found.0 {
            let said = |k: &Effect| {
                k.kind == e.kind && k.entry.as_deref().is_some_and(|id| ids.contains(id))
            };
            if known.0.iter().any(said) {
                continue;
            }
            // Text of several entries: which of them it was is not known.
            e.entry = e.entry.filter(|_| ids.len() == 1);
            e.path = e.path.or_else(|| at.to_str().map(str::to_owned));
            out.0.push(e);
        }
    };
    let mut packages: BTreeMap<PathBuf, Package> = BTreeMap::new();
    for c in changes.effective().filter(|c| !swap::swept(c)) {
        let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
        let mut regions: BTreeMap<Option<&str>, Vec<_>> = BTreeMap::new();
        for f in recorded.iter().chain(&c.fragments) {
            let sources = regions.entry(f.locator.as_deref()).or_default();
            sources.extend(&f.sources);
        }
        if regions.is_empty() {
            regions.insert(None, Vec::new());
        }
        for (at, sources) in regions {
            let ids: BTreeSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
            let Some(at) = at else {
                let Some(then @ NodeState::File { .. }) = &c.after else {
                    continue;
                };
                let root = root(changes, owned, &c.path);
                let name = c.path.strip_prefix(&root).unwrap_or(&c.path);
                // A copy that takes the place of a link: what is read now is behind the link.
                let link = changes.changes.iter().find(|r| r.path == root);
                let now = match link.and_then(|r| r.before.as_ref()) {
                    Some(NodeState::Symlink { target }) => held::read_node(&target.join(name))?,
                    _ => c.before.clone(),
                };
                let name = name.to_string_lossy().into_owned();
                let package = packages.entry(root).or_default();
                package.ids.extend(ids);
                if let Some(now @ NodeState::File { .. }) = now {
                    package.now.insert(name.clone(), now);
                }
                package.then.insert(name, then);
                continue;
            };
            let id = ids.first().copied().unwrap_or(at);
            let connects = sources.iter().any(|s| s.kind == EntryKind::Mcp);
            let item = |value: Value| match value {
                Value::String(text) if !connects => note(id, text),
                value => connection(id, value),
            };
            let side = |node: &Option<NodeState>| content(node.as_ref(), &c.path, at);
            let found = match (side(&c.before), side(&c.after)) {
                (Ok(_), Ok(None)) => continue,
                (Ok(now), Ok(Some(then))) => {
                    let (now, then) = (now.map(item), item(then));
                    let mut none = |_, _: &str| Ok(None);
                    item_effects(then.slot(), id, now.as_ref(), Some(&then), &mut none)?
                }
                (Err(e), _) | (_, Err(e)) => Effects(vec![Effect {
                    kind: EffectKind::Unknown,
                    path: None,
                    entry: None,
                    detail: e.message,
                }]),
            };
            add(found, &ids, &c.path);
        }
    }
    for (root, p) in packages {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let id = p.ids.first().copied().unwrap_or(&name);
        let now = package(id, p.now.iter());
        let then = package(id, p.then.iter().map(|(path, node)| (path, *node)));
        let mut read = |side, path: &str| {
            let path = path.trim_start_matches('/');
            let node = match side {
                Side::Approved => p.now.get(path),
                Side::Desired => p.then.get(path).copied(),
            };
            Ok(node.map(|n| bytes(n).to_vec()))
        };
        let found = item_effects(Slot::Skill, id, Some(&now), Some(&then), &mut read)?;
        add(found, &p.ids, &root);
    }
    Ok(out)
}
