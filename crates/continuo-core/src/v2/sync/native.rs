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
        effects::{file_effects, note_effects, same_lines, EntryKey, Side, Slot},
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

/// The note each line of a region is from; `None` for what nothing names, such as a block from
/// before notes were told apart, when it holds more than one. `ids` are the notes on record
/// there.
fn owners(lines: &[&str], ids: &BTreeSet<&str>) -> Vec<Option<String>> {
    let mut id = None;
    let mut out: Vec<Option<&str>> = Vec::with_capacity(lines.len());
    for line in lines {
        id = marked_note(line).or(id);
        out.push(id);
    }
    // Notes read on demand have a line each at the end, under whatever note comes last.
    let own: BTreeSet<&str> = out.iter().copied().flatten().collect();
    let mut listed: BTreeSet<&str> = ids.difference(&own).copied().collect();
    let mut end = lines.len();
    while let Some(id) = end.checked_sub(1).and_then(|at| {
        let line = lines[at].strip_prefix("- ")?.strip_suffix(".md)")?;
        let mut listed = listed.iter().copied();
        listed.find(|id| line.ends_with(&format!("/{id}")))
    }) {
        end -= 1;
        listed.remove(id);
        out[end] = Some(id);
    }
    if !listed.is_empty() && !own.is_empty() {
        // Some line of the last note may be another's.
        let last = out[..end].iter().rposition(|of| *of != id);
        out[last.map_or(0, |at| at + 1)..end].fill(None);
    }
    let only = (ids.len() == 1).then(|| ids.first().copied()).flatten();
    out.into_iter()
        .map(|id| id.filter(|id| ids.contains(id)).or(only))
        .map(|id| id.map(str::to_owned))
        .collect()
}

/// The text of a region by the note each part belongs to ([`owners`]).
fn parts(text: &str, ids: &BTreeSet<&str>) -> BTreeMap<Option<String>, String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: BTreeMap<Option<String>, String> = BTreeMap::new();
    for (line, id) in lines.iter().zip(owners(&lines, ids)) {
        if marked_note(line).is_none() {
            let text = out.entry(id).or_default();
            text.push_str(line);
            text.push('\n');
        }
    }
    out
}

/// A file agents read as one text, and what they may act on in it after a change that they do
/// not now, with everything where it will stand.
pub(crate) struct Standing<'a> {
    path: &'a Path,
    /// Who has text there, and what reads it.
    sources: Vec<&'a FragmentSource>,
    pub readers: BTreeSet<&'a str>,
    effects: Effects,
}

impl Standing<'_> {
    /// Whether `key` has text there.
    pub fn has(&self, key: &EntryKey) -> bool {
        self.readers.contains(key.target.as_str())
            && self
                .sources
                .iter()
                .any(|s| s.id == key.id && s.kind == key.slot.kind())
    }

    /// The effects as they may be shown.
    pub fn shown(&self, confidential: &Confidential) -> Effects {
        let mut effects = self.effects.clone();
        if confidential.withholds(self.sources.iter().copied()) {
            let unnamed = effects.0.iter_mut().filter(|e| e.entry.is_none());
            unnamed.for_each(hide);
        }
        confidential.screen(&mut effects);
        effects
    }
}

/// The files of notes among `changes` in which something starts to act. What a note itself
/// brings is among it; so is a line nobody touched that stands behind something else now.
pub(crate) fn standing<'a>(changes: &'a Changeset, owned: &'a Ownership) -> Vec<Standing<'a>> {
    let mut out = Vec::new();
    for c in changes.effective() {
        let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
        let mut regions: BTreeMap<&str, Vec<&Fragment>> = BTreeMap::new();
        for f in recorded.iter().chain(&c.fragments) {
            if let Some(at) = &f.locator {
                regions.entry(at).or_default().push(f);
            }
        }
        for (at, fragments) in regions {
            let sources: Vec<_> = fragments.iter().flat_map(|f| &f.sources).collect();
            if sources.iter().any(|s| s.kind != EntryKind::Note) {
                continue;
            }
            let ids: BTreeSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
            let marked = at == marked::START;
            let whole = |node: &Option<NodeState>| match marked {
                true => Some(text(node.as_ref()).into_owned()),
                // What cannot be read is reported where the region itself is judged.
                false => match content(node.as_ref(), &c.path, at) {
                    Ok(Some(Value::String(text))) => Some(text),
                    _ => None,
                },
            };
            let Some(then) = whole(&c.after) else {
                continue;
            };
            let now = whole(&c.before).unwrap_or_default();
            let file = c.path.file_name().unwrap_or_default().to_string_lossy();
            let effects = file_effects(&file, (&now, &then), |lines| {
                let edge = |mark| lines.iter().position(|l| l.trim() == mark);
                let region = match marked {
                    true => edge(marked::START)
                        .zip(edge(marked::END))
                        .map_or(0..0, |(start, end)| start + 1..end.max(start + 1)),
                    false => 0..lines.len(),
                };
                let mut whose = vec![None; region.start];
                whose.extend(owners(&lines[region], &ids));
                whose
            });
            if !effects.is_empty() {
                out.push(Standing {
                    path: &c.path,
                    sources,
                    readers: fragments
                        .iter()
                        .flat_map(|f| &f.readers)
                        .map(String::as_str)
                        .collect(),
                    effects,
                });
            }
        }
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
    let add = |out: &mut Effects, found: Effects, sources: &[&FragmentSource], at: &Path| {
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
    let mut out = Effects::none();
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
                add(&mut out, found, &[], &c.path);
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
                    add(&mut out, Effects(vec![unknown]), &sources, &c.path);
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
                    add(&mut out, found, &sources, &c.path);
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
                add(&mut out, found, &sources, &c.path);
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
            add(&mut out, Effects(vec![e]), &p.sources, &at);
        }
    }
    for mut s in standing(changes, owned) {
        let here = |o: &&Effect| o.path.as_deref() == s.path.to_str();
        let said: Vec<&Effect> = out.0.iter().filter(here).collect();
        let new = |e: &Effect| !said.iter().any(|o| o.entry == e.entry && same_lines(o, e));
        s.effects.0.retain(new);
        add(&mut out, s.effects, &s.sources, s.path);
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
