//! What a change brings onto this machine, for the person who confirms it (§12.16).
//!
//! Everything that writes native files outside a round goes through [`graded`]: `local.plan` and
//! `local.apply`, a rollback, putting a hand edit back, a takeover and its revert. The entries
//! that arrive are graded as a round grades them ([`super::Engine::between`]); on top of that
//! every managed region that will hold other content than the file does now is read as an entry
//! of its kind and goes through the same function (`item_effects`), so whatever that comes to
//! grade is graded here too.
//!
//! Both sides of a region are the nodes of the change set, never what a receipt says was
//! written. Records only say where a region is and name the entries in it. What goes away is not
//! judged here (`transforms::derive_effects`), nor what a link leads to: that is an entry's.
use super::item_effects;
use crate::{
    v2::{
        adapter::{
            manifest::marked_note,
            transforms::{marked, structured::get_pointer, swap},
        },
        contract::{
            sha256_hex, Changeset, Code, Effect, EffectKind, Effects, EntryKind, Fragment,
            FragmentSource, Layer, NodeState, Ownership, ResolvedMcp, ResolvedSkill, SkillFile,
            SkillInstall,
        },
        diff::document,
        effective::{held, Item},
        effects::{note_effects, same_lines, Side, Slot},
        secrets::sealed::{hide, Confidential},
    },
    Result,
};
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Files of one installed package that change, by their path in it.
#[derive(Default)]
struct Package<'a> {
    sources: Vec<&'a FragmentSource>,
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
    if own.is_empty() {
        // The person's own files, which come back with a revert: into the place Continuo had a
        // package at, or next to the `SKILL.md` that comes with them. A skill can hold another
        // one, which is no package of its own.
        let comes = |dir: &&Path| {
            let doc = dir.join("SKILL.md");
            changes.changes.iter().any(|c| c.path == doc)
        };
        let had = above.ancestors().filter(|dir| !entries(dir).is_empty());
        let start = had
            .last()
            .or_else(|| above.ancestors().filter(comes).last());
        return start.unwrap_or(above).to_path_buf();
    }
    above
        .ancestors()
        .take_while(|dir| !entries(dir).is_disjoint(&own))
        .last()
        .unwrap_or(above)
        .to_path_buf()
}

/// Whether a file of the package at `root` is left after `changes`.
fn stays(changes: &Changeset, owned: &Ownership, root: &Path) -> bool {
    let inside = || {
        let all = owned.range(root.to_path_buf()..);
        all.take_while(|(path, _)| path.starts_with(root))
    };
    let parent = |path: &Path| inside().any(|(p, _)| p != path && p.starts_with(path));
    inside().any(|(path, records)| {
        let next = changes.changes.iter().find(|c| c.path == *path);
        records
            .iter()
            .any(|f| f.locator.is_none() && f.sha256.is_some())
            && next.map_or(true, |c| c.after.is_some())
            && !parent(path)
    })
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

/// The text of a region by the note each part belongs to; `None` for what nothing names, such as
/// a block from before notes were told apart, when it holds more than one. `ids` are the notes
/// on record there.
fn parts(text: &str, ids: &BTreeSet<&str>) -> BTreeMap<Option<String>, String> {
    let mut sections: Vec<(Option<&str>, Vec<&str>)> = vec![(None, Vec::new())];
    for line in text.lines() {
        match marked_note(line) {
            Some(id) => sections.push((Some(id), Vec::new())),
            None => sections.last_mut().into_iter().for_each(|s| s.1.push(line)),
        }
    }
    // Notes read on demand have a line each at the end, under whatever note comes last.
    let own: BTreeSet<&str> = sections.iter().filter_map(|s| s.0).collect();
    let mut listed: BTreeSet<&str> = ids.difference(&own).copied().collect();
    let mut index = Vec::new();
    if let Some((_, lines)) = sections.last_mut() {
        while let Some(id) = lines.last().and_then(|line| {
            let line = line.strip_prefix("- ")?.strip_suffix(".md)")?;
            listed
                .iter()
                .copied()
                .find(|id| line.ends_with(&format!("/{id}")))
        }) {
            listed.remove(id);
            index.extend(lines.pop().map(|line| (Some(id), vec![line])));
        }
    }
    if !listed.is_empty() && !own.is_empty() {
        // Some line of the last note may be another's.
        sections.last_mut().into_iter().for_each(|s| s.0 = None);
    }
    let only = (ids.len() == 1).then(|| ids.first().copied()).flatten();
    let mut out: BTreeMap<Option<String>, String> = BTreeMap::new();
    for (id, lines) in sections.into_iter().chain(index) {
        let id = id.filter(|id| ids.contains(id)).or(only).map(str::to_owned);
        let text = out.entry(id).or_default();
        lines.iter().for_each(|line| {
            text.push_str(line);
            text.push('\n');
        });
    }
    out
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

fn text(node: Option<&NodeState>) -> Cow<'_, str> {
    String::from_utf8_lossy(node.map(bytes).unwrap_or_default())
}

fn bytes(node: &NodeState) -> &[u8] {
    match node {
        NodeState::File { content, .. } => content,
        _ => &[],
    }
}

/// Effects of what is not there now, or is there with other content, and will be after
/// `changes`. `known` are effects the caller has from the entries themselves: what they say
/// already is not said twice.
fn native_effects(
    changes: &Changeset,
    owned: &Ownership,
    known: &Effects,
    confidential: &Confidential,
) -> Result<Effects> {
    let mut out = Effects::none();
    let mut add = |found: Effects, sources: &[&FragmentSource], at: &Path| {
        for mut e in found.0 {
            let ours = |id: &str| match &e.entry {
                Some(entry) => entry == id,
                None => sources.iter().any(|s| s.id == id),
            };
            let said = known.0.iter().any(|k| {
                k.kind == e.kind
                    && k.entry.as_deref().is_some_and(ours)
                    && match e.kind {
                        EffectKind::McpConnection | EffectKind::SecretDestination => true,
                        _ => k.detail == e.detail || same_lines(k, &e),
                    }
            });
            if said {
                continue;
            }
            if e.entry.is_none() && confidential.withholds(sources.iter().copied()) {
                hide(&mut e);
            }
            e.path = at.to_str().map(str::to_owned);
            out.0.push(e);
        }
    };
    let mut packages: BTreeMap<PathBuf, Package> = BTreeMap::new();
    for c in changes.effective().filter(|c| !swap::swept(c)) {
        let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
        let mut regions: BTreeMap<Option<&str>, Vec<&FragmentSource>> = BTreeMap::new();
        for f in recorded.iter().chain(&c.fragments) {
            let sources = regions.entry(f.locator.as_deref()).or_default();
            sources.extend(&f.sources);
        }
        if regions.is_empty() {
            regions.insert(None, Vec::new());
        }
        for (at, sources) in regions {
            let Some(at) = at else {
                let root = root(changes, owned, &c.path);
                let then = match &c.after {
                    Some(then @ NodeState::File { .. }) => Some(then),
                    None if stays(changes, owned, &root) => None,
                    _ => continue,
                };
                let name = c.path.strip_prefix(&root).unwrap_or(&c.path);
                // A copy that takes the place of a link Continuo made: what is read now is
                // behind the link. Nobody looks behind any other.
                let link = changes.changes.iter().find(|r| r.path == root);
                let now = match link.and_then(|r| r.before.as_ref()) {
                    Some(node @ NodeState::Symlink { target }) => {
                        let digest = Some(node.sha256());
                        let mut records = owned.get(&root).into_iter().flatten();
                        match records.any(|f| f.locator.is_none() && f.sha256 == digest) {
                            true => held::read_node(&target.join(name))?,
                            false => None,
                        }
                    }
                    _ => c.before.clone(),
                };
                let name = name.to_string_lossy().into_owned();
                let package = packages.entry(root).or_default();
                package.sources.extend(sources);
                if let Some(now @ NodeState::File { .. }) = now {
                    package.now.insert(name.clone(), now);
                }
                if let Some(then) = then {
                    package.then.insert(name, then);
                }
                continue;
            };
            let file = c.path.file_name().unwrap_or_default().to_string_lossy();
            if at == marked::START {
                // The person's own text goes along when a takeover is given back.
                let own = marked::splice(Some(&text(c.after.as_ref())), at, marked::END, None);
                let own = own.unwrap_or_default();
                let mut found = note_effects(&file, Some(&text(c.before.as_ref())), Some(&own));
                found.0.iter_mut().for_each(|e| e.entry = None);
                add(found, &[], &c.path);
            }
            let side = |node: &Option<NodeState>| content(node.as_ref(), &c.path, at);
            let (now, then) = match (side(&c.before), side(&c.after)) {
                (Ok(_), Ok(None)) => continue,
                (Ok(now), Ok(Some(then))) => (now, then),
                (Err(e), _) | (_, Err(e)) => {
                    let unknown = Effect {
                        kind: EffectKind::Unknown,
                        path: None,
                        entry: None,
                        detail: e.message,
                    };
                    add(Effects(vec![unknown]), &sources, &c.path);
                    continue;
                }
            };
            let ids: BTreeSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
            let connects = sources.iter().any(|s| s.kind == EntryKind::Mcp);
            let then = match then {
                Value::String(then) if !connects => then,
                then => {
                    let id = ids.first().copied().unwrap_or(at);
                    let (now, then) = (now.map(|v| connection(id, v)), connection(id, then));
                    let mut none = |_, _: &str| Ok(None);
                    let mut found =
                        item_effects(Slot::Mcp, id, now.as_ref(), Some(&then), &mut none)?;
                    if ids.len() != 1 {
                        found.0.iter_mut().for_each(|e| e.entry = None);
                    }
                    add(found, &sources, &c.path);
                    continue;
                }
            };
            let now = match &now {
                Some(Value::String(now)) => parts(now, &ids),
                _ => BTreeMap::new(),
            };
            let then = parts(&then, &ids);
            for part in now.keys().chain(then.keys()).collect::<BTreeSet<_>>() {
                let (now, then) = (now.get(part), then.get(part));
                // A note that leaves is a removal, which is not judged here.
                let then = then.map_or("", String::as_str);
                let named = part.as_deref().unwrap_or(&file);
                let mut found = note_effects(named, now.map(String::as_str), Some(then));
                if part.is_none() {
                    found.0.iter_mut().for_each(|e| e.entry = None);
                }
                add(found, &sources, &c.path);
            }
        }
    }
    for (root, p) in packages {
        let ids: BTreeSet<&str> = p.sources.iter().map(|s| s.id.as_str()).collect();
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let id = ids.first().copied().unwrap_or(&name);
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
        let mut found = item_effects(Slot::Skill, id, Some(&now), Some(&then), &mut read)?;
        for mut e in std::mem::take(&mut found.0) {
            let file = e.path.as_deref().and_then(|p| p.split_once('/'));
            let at = file.map_or_else(|| root.clone(), |(_, file)| root.join(file));
            if ids.len() != 1 {
                e.entry = None;
            }
            add(Effects(vec![e]), &p.sources, &at);
        }
    }
    Ok(out)
}

/// Whether `said` has what `effect` reports: a script by the skill it is in and not only by its
/// path, the commands of a text and not only how many there are.
fn repeats(said: &Effects, effect: &Effect) -> bool {
    let file = effect.path.as_deref().map(Path::new);
    said.0
        .iter()
        .filter(|s| s.kind == effect.kind)
        .any(|s| match effect.kind {
            EffectKind::DynamicCommand | EffectKind::ExternalReference => {
                effect.entry.is_some() && s.entry == effect.entry
            }
            EffectKind::ExecutableBit | EffectKind::ExecutableContent => s
                .path
                .as_ref()
                .is_some_and(|p| file.is_some_and(|f| f.ends_with(p))),
            _ => false,
        })
}

/// `content`, what entries and regions bring, and of the `rest` (what adapters report and what
/// follows from the nodes alone) all that it does not say already.
pub(crate) fn joined(content: Effects, rest: Effects) -> Effects {
    let mut effects = content.dedup();
    let more = rest.0.into_iter().filter(|e| !repeats(&effects, e));
    let more: Vec<Effect> = more.collect();
    effects.0.extend(more);
    effects.dedup()
}

/// Every effect of writing `native`, as it may be shown. `entries` are the effects of the
/// entries that arrive with it, `rest` what else the caller knows about the change.
pub(crate) fn graded(
    native: &Changeset,
    owned: &Ownership,
    entries: Effects,
    rest: Effects,
    confidential: &Confidential,
) -> Result<Effects> {
    let mut content = entries;
    content.extend(native_effects(native, owned, &content, confidential)?);
    let mut effects = joined(content, rest);
    confidential.screen(&mut effects);
    Ok(effects)
}
