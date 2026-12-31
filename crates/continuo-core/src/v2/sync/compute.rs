//! The next effective state (core-model 7.6, appendix D): classify every entry that differs
//! from the ledger, render the mixed state (frozen entries at their approved version, readers
//! served from held copies where the worktree no longer has that version), attribute the
//! rendered effects back to entries until nothing new is frozen, and decide whether the active
//! worktree may advance.
use super::{
    checkout::{Holding, Stand},
    noticed::{along, noticed, Noticed},
    order::{self, Orders},
    readers::{self, Reads},
    redacted,
    straight::Reader,
    together::{layout, Together},
    Absent, Engine, Request, Unreadable,
};
use crate::{
    v2::{
        adapter::{
            host::{self, read_by, HostView, Obstacle, Stopped, TWICE},
            onlookers::{effect_straight, straight, Ahead, How, Onlooker},
            planner::{
                self,
                beside::{stands, wants, Place, Want},
                own::{self, Own},
                retire::{away, retire, Users},
                PhysicalPaths, PlanConflict, TargetPlan,
            },
            transforms,
        },
        compose::lacking,
        contract::{
            api::KeptPackage,
            digest_json,
            display::{bounded, DETAIL_LIMIT},
            paths::{identity, link_on_the_way, physical_path},
            sha256_hex, view, Changeset, Code, ConfirmationBinding, Effect, EffectKind, Effects,
            EntryKind, FieldRule, FileChange, FileOp, Fragment, FragmentSource, Instance,
            LocalPaths, NodeState, Ownership, PathScope, PlanOp, ReadOnlyView, ResolvedSkill,
            ResolvedTarget, ScopedView, SkillInstall, UNDETERMINED,
        },
        drift::{left, Drift, Status as DriftStatus},
        effective::{
            self, exec, held, standing::Standing, status::Status, status::Summary,
            status::Unreachable, Bound, Change, Held, Item, Landing, Ledger, Loaded, Pin, Record,
            RecordKind, Turned,
        },
        effects::{self as fx, same_lines, AutoApply, Class, EntryKey, Reason, Side, Slot, Tiers},
        git::publish::Staging,
        secrets::{
            grants,
            sealed::{self, Confidential, Reach},
        },
        takeover::{agent_name, verify},
        writer::check_permissions,
    },
    Result,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

/// An entry at one version, with the commit its bytes come from and, for connections, the
/// skill copies `${skill_dir:}` resolves to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Versioned {
    pub item: Item,
    pub commit: String,
    pub bound: Vec<Bound>,
}

impl Versioned {
    pub fn version(&self) -> Result<String> {
        if self.bound.is_empty() {
            return self.item.version();
        }
        let bound = self
            .bound
            .iter()
            .map(|b| Ok((b.skill.id.clone(), held::skill_digest(&b.skill.files)?)))
            .collect::<Result<Vec<_>>>()?;
        digest_json(&(self.item.version()?, bound))
    }

    pub fn reads(&self, worktree: &Path, home: &Path) -> Option<Reads> {
        match &self.item {
            Item::Mcp(m) => readers::reads(m, worktree, home),
            _ => None,
        }
    }
}

pub(super) type Entries = BTreeMap<EntryKey, Versioned>;

/// What landings could not write, found while this call planned or wrote.
pub(super) type Stuck = BTreeMap<String, Vec<Obstacle>>;

/// `Planned::method` of a round.
pub(super) const ROUND: &str = "sync.run";

/// Result of a computation, ready to execute.
pub(super) struct Planned {
    pub inverse: Option<crate::v2::contract::RepoChangeset>,
    pub method: &'static str,
    /// A round that puts nothing off.
    pub whole: bool,
    pub loaded: Option<NodeState>,
    pub ledger: Ledger,
    pub from: Option<String>,
    pub to: Option<String>,
    pub native: Changeset,
    pub moved: Vec<Change>,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub details: Vec<String>,
    /// Left to the person after this: see `Report::manual_steps`.
    pub manual_steps: Vec<String>,
    pub packages: Vec<KeptPackage>,
    pub binding: ConfirmationBinding,
    pub plan: String,
    pub offline: Option<Summary>,
    pub fetched_at: Option<u64>,
    pub record: Option<String>,
    /// Connections whose credential grant C3 re-inspects after the switch.
    pub grants: BTreeSet<(String, String, String)>,
    pub held: Vec<Held>,
    /// Landings left alone because the person gave them back.
    pub given_back: BTreeSet<String>,
    /// Landings left alone because nobody applied them or took them over here yet.
    pub not_started: BTreeSet<String>,
    /// Landings left alone because an earlier tool writes there again.
    pub written_back: BTreeSet<String>,
    /// Every landing is in `given_back`, because the takeover record that would tell is gone.
    pub lost: bool,
    /// Landings an undo brings back to this machine; asked for as a layout change.
    pub brought_back: BTreeSet<String>,
    pub unreachable: Vec<Unreachable>,
    /// Per node this writes, the landings that read it.
    pub readers: host::Readers,
}

struct Next {
    instance: Instance,
    shape: ResolvedTarget,
    order: Vec<ResolvedTarget>,
    items: BTreeMap<(Slot, String), Versioned>,
}

struct Served {
    id: String,
    instance: Instance,
    /// As rendered: sources served, `${skill_dir:}` expanded.
    rendered: ResolvedTarget,
    /// As recorded: sources served, `${skill_dir:}` unexpanded.
    logical: ResolvedTarget,
    commits: BTreeMap<String, String>,
    bound: BTreeMap<String, Vec<Bound>>,
}

/// A native file, or one place in it.
type Region = (PathBuf, Option<String>);

/// What the candidate landing finds in a target's native regions (see `hand_edits`).
#[derive(Default)]
struct Converged {
    regions: BTreeSet<Region>,
    written: BTreeSet<EntryKey>,
}

/// What people changed in the files of the agents (see `hand_edits`).
#[derive(Default)]
struct HandEdits {
    keys: BTreeMap<EntryKey, Reason>,
    /// Not written.
    regions: BTreeSet<Region>,
    /// Already as the candidate renders them, with their entries.
    converged: BTreeMap<Region, BTreeSet<EntryKey>>,
    reclaimed: BTreeSet<EntryKey>,
    /// What a person has to change in a file first.
    obstacles: BTreeMap<EntryKey, crate::Error>,
}

struct Rendered {
    native: Changeset,
    conflicts: Vec<PlanConflict>,
    blocked: BTreeSet<String>,
    /// New adapter-reported effects per target, compared with the approved render.
    adapter: BTreeMap<String, Vec<Effect>>,
    /// Sources of operations dropped because their region was edited by hand.
    dropped: BTreeSet<(String, EntryKind, String)>,
    /// Those operations, with the landing each is of.
    kept_out: Vec<(String, PlanOp)>,
    /// Link targets this plan serves (worktree sources and held copies).
    served: BTreeSet<PathBuf>,
    /// Files whose permissions are tightened because they hold encrypted content.
    tightened: Vec<String>,
    /// What stays in a native file although no entry uses it any more, the secrets that have to
    /// be released again, and what to do.
    steps: Vec<String>,
    /// The skills among that, which stay as a whole.
    packages: Vec<KeptPackage>,
    /// Files with released secrets that were not written, and the members a secret was taken
    /// out of.
    left: Vec<grants::Left>,
    taken_back: BTreeMap<(PathBuf, String), Option<String>>,
    /// Where a landing's skills are behind a link it does not follow, and no other landing
    /// writes: a link that was there may be read elsewhere now, and nobody re-points it. The
    /// same for what is in a directory that cannot be read or written.
    out_of_reach: BTreeSet<PathBuf>,
    /// Landings with such a directory, and what is in the way.
    barred: BTreeMap<String, Obstacle>,
    /// Places of a landing that hold something of the agent's own: not written.
    own: Vec<(String, Own)>,
    /// Those that are, because the person said so, and who has what with them.
    claimed: Vec<Own>,
    owned: Option<Ownership>,
}

/// Why nobody can say what a connection is in the file of its agent now.
const UNREAD: &str = "现在读不出它在 agent 的文件里是什么样：文件打不开、内容坏了，或者认不出这个 agent 的版本；修好以后再来决定";

/// The checkout cannot go where the connections of a decision or an undo need it.
fn cannot_move(holding: &[Holding], item: &EntryKey, undo: bool) -> crate::Error {
    let mut seen = Vec::new();
    for h in holding {
        if !seen.contains(&h) {
            seen.push(h);
        }
    }
    let (what, next) = match undo {
        false => (
            "知识库目录现在换不到这份代码，所以这次没有接受，什么都没改",
            "先处理 `holding` 里列的，再决定一次",
        ),
        true => (
            "代码现在退不回去，所以这次没有撤回，什么都没改",
            "先撤回 `holding` 里列的、后来的那些（sync.undo_apply，从最新的开始），再试一次",
        ),
    };
    Code::Blocked.err(what).details(serde_json::json!({
        "item": item.to_string(),
        "holding": seen,
        "next": next,
    }))
}

/// What a request says about places that hold something of the agent's own ([`own`]).
#[derive(Default)]
struct Asked {
    /// Entries the person had left as they are on this machine, at the version it is now.
    declined: BTreeSet<EntryKey>,
    /// The entries that move take their places from the agent: the person decided them.
    takes: bool,
    /// These go back to what the agent had there.
    back: Vec<(Place, FileOp)>,
}

/// `entries` once the entries `moving` names are what it says.
fn follow<'a>(
    entries: &mut Entries,
    moving: impl IntoIterator<Item = (&'a EntryKey, &'a Option<Versioned>)>,
) {
    for (k, v) in moving {
        match v {
            Some(v) => entries.insert(k.clone(), v.clone()),
            None => entries.remove(k),
        };
    }
}

fn key_of(target: &str, slot: Slot, id: &str) -> EntryKey {
    EntryKey::new(target, slot, id)
}

/// How the person lets `items` follow the library again, in the App and to copy to a terminal.
pub(crate) fn follow_again<T: std::fmt::Display>(items: impl IntoIterator<Item = T>) -> String {
    let each = items.into_iter();
    let each = each.map(|item| format!("continuo unpin --item {item}；"));
    let each: String = each.collect();
    format!("在 App 里是同步页的「记录」；在终端里依次运行：{each}continuo sync")
}

/// Entries the person said no to on this machine that are the same version already: what they
/// said no to is the place they go to.
pub fn left_as_own(l: &Ledger) -> Result<BTreeSet<EntryKey>> {
    let approved = approved(l);
    let mut out = BTreeSet::new();
    for pin in &l.pins {
        if let Some(at) = approved.get(&pin.key) {
            if pin.undone == Some(at.version()?) {
                out.insert(pin.key.clone());
            }
        }
    }
    Ok(out)
}

/// Keys in `entries` of `target` an op source of `kind`/`id` names.
fn keys_for<'a>(
    target: &str,
    kind: EntryKind,
    id: &str,
    known: impl Fn(&EntryKey) -> bool + 'a,
) -> Vec<EntryKey> {
    fx::Slot::of(kind)
        .iter()
        .map(|slot| key_of(target, *slot, id))
        .filter(|k| known(k))
        .collect()
}

/// The entries in `moving` a change is about, only those named `entry` if it is given, and
/// every landing that reads there.
pub(super) fn reached(
    c: &FileChange,
    owned: &Ownership,
    moving: &BTreeSet<EntryKey>,
    entry: Option<&str>,
) -> (BTreeSet<EntryKey>, BTreeSet<String>) {
    let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or(&[]);
    let (mut keys, mut readers) = (BTreeSet::new(), BTreeSet::new());
    for f in c.fragments.iter().chain(recorded) {
        readers.extend(f.readers.iter().cloned());
        for reader in &f.readers {
            for s in &f.sources {
                if entry.is_none_or(|id| id == s.id) {
                    keys.extend(keys_for(reader, s.kind, &s.id, |k| moving.contains(k)));
                }
            }
        }
    }
    (keys, readers)
}

/// What other landings keep at a place this decision needs (`details.others`): the state of
/// their entry there, and what they want of it. `wants` is `None` when that is not known now.
fn others<'a>(
    conflicts: &[PlanConflict],
    owned: &Ownership,
    l: &Ledger,
    moving: &BTreeMap<EntryKey, Option<Versioned>>,
    wants: impl Fn(&EntryKey) -> Option<Option<&'a Versioned>>,
) -> Vec<serde_json::Value> {
    let mut out = BTreeMap::new();
    for conflict in conflicts {
        let (path, at, targets) = match conflict {
            PlanConflict::InstallMode { path, targets, .. }
            | PlanConflict::NodeKind { path, targets, .. } => (path, None, targets),
            PlanConflict::Content {
                path,
                locator,
                targets,
                ..
            } => (path, locator.as_ref(), targets),
            _ => continue,
        };
        let there: BTreeSet<(EntryKind, &str)> = owned
            .get(path)
            .into_iter()
            .flatten()
            .filter(|f| at.is_none() || f.locator.as_ref() == at)
            .flat_map(|f| f.sources.iter().map(|s| (s.kind, s.id.as_str())))
            .collect();
        for (k, new) in moving {
            if !targets.contains(&k.target) {
                continue;
            }
            let written = there.contains(&(k.slot.kind(), &k.id));
            for target in targets {
                let other = key_of(target, k.slot, &k.id);
                // Nothing is written there of an entry that is new, and one landing may have
                // said no to it.
                let asked = l.held(&other).is_some() || l.pin(&other).is_some();
                if moving.contains_key(&other) || !(written || asked) {
                    continue;
                }
                let state = match (l.held(&other), l.pin(&other)) {
                    (Some(_), _) => "waiting",
                    (None, Some(_)) => "kept",
                    (None, None) => "unchanged",
                };
                let wants = wants(&other).map(|v| match v.map(|v| &v.item) {
                    None => serde_json::json!({ "removed": true }),
                    Some(Item::Skill(s)) => serde_json::json!({
                        "install": s.install,
                        "same_content": matches!(
                            new.as_ref().map(|v| &v.item),
                            Some(Item::Skill(n)) if n.sha256 == s.sha256
                        ),
                    }),
                    Some(item) => serde_json::json!({
                        "same_content": new.as_ref().is_some_and(|n| &n.item == item),
                    }),
                });
                let row = serde_json::json!({
                    "item": other.to_string(), "target": target, "state": state, "wants": wants,
                });
                out.insert(other, row);
            }
        }
    }
    out.into_values().collect()
}

fn under(path: &Path, root: &Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()
        .and_then(|p| p.to_str())
        .map(str::to_owned)
}

fn touches(changed: &BTreeSet<String>, rel: &str) -> bool {
    rel.is_empty()
        || changed
            .iter()
            .any(|p| p == rel || p.starts_with(&format!("{rel}/")))
}

/// `path` is seen only through a link the person made.
fn behind_a_link(home: &Path, path: &Path) -> bool {
    link_on_the_way(home, path).is_some_and(|link| link != path)
}

/// Whatever is on record and may be a link into `worktree` at something `changed` names, by its
/// path: where it leads there, however it is written, or `None` when it cannot be read. One seen
/// through another link is judged where it really is, if that is on record too.
pub(crate) fn links_into(
    worktree: &Path,
    changed: &BTreeSet<String>,
    owned: &Ownership,
    home: &Path,
) -> BTreeMap<PathBuf, Option<String>> {
    let elsewhere = |path: &Path| {
        let real = || Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?));
        behind_a_link(home, path) && real().is_some_and(|real| owned.contains_key(&real))
    };
    let root = physical_path(worktree);
    let links = owned.keys().filter_map(|p| fs::symlink_metadata(p).ok());
    let links = links.filter(|meta| meta.file_type().is_symlink());
    let on_record: BTreeSet<_> = links.map(|meta| identity(&meta)).collect();
    let mut out = BTreeMap::new();
    for path in owned.keys() {
        let leads = match held::read_node(path) {
            Ok(node) => match leads_into(worktree, changed, &node).or_else(|| {
                let to = really(path, &node, &on_record)?;
                under(&to, &root).filter(|rel| touches(changed, rel))
            }) {
                Some(rel) => Some(rel),
                None => continue,
            },
            // What cannot be read stops nobody else, but it may be such a link.
            Err(_) if transforms::swap::linked(owned, path) => None,
            Err(_) => continue,
        };
        if !elsewhere(path) {
            out.insert(path.clone(), leads);
        }
    }
    out
}

/// The place the link `node` at `path` leads to, whatever name it has for it. Not one it reaches
/// by way of another link on record: that one is judged itself.
fn really(
    path: &Path,
    node: &Option<NodeState>,
    on_record: &BTreeSet<(u64, u64)>,
) -> Option<PathBuf> {
    let Some(NodeState::Symlink { target }) = node else {
        return None;
    };
    let mut at = path.parent()?.canonicalize().ok()?;
    let mut rest = vec![target.clone()];
    // As many links in a row as macOS follows.
    for _ in 0..32 {
        let way: PathBuf = rest.iter().rev().collect();
        rest.clear();
        let mut parts = way.components();
        while let Some(part) = parts.next() {
            at.push(part);
            if part == Component::ParentDir {
                at.pop();
                at.pop();
            }
            let Ok(meta) = fs::symlink_metadata(&at) else {
                return Some(physical_path(&at.join(parts.as_path())));
            };
            if meta.file_type().is_symlink() {
                if on_record.contains(&identity(&meta)) {
                    return None;
                }
                rest = vec![parts.as_path().to_owned(), fs::read_link(&at).ok()?];
                at.pop();
                break;
            }
        }
        if rest.is_empty() {
            return Some(physical_path(&at));
        }
    }
    None
}

fn leads_into(
    worktree: &Path,
    changed: &BTreeSet<String>,
    node: &Option<NodeState>,
) -> Option<String> {
    let Some(NodeState::Symlink { target }) = node else {
        return None;
    };
    under(target, worktree).filter(|rel| touches(changed, rel))
}

/// Effects of moving one entry of a landing from `a` to `d`, judged from content. `read` gives
/// a repository file of either side. Shared by a round and by the impact of a library edit.
pub(crate) fn item_effects(
    slot: Slot,
    id: &str,
    a: Option<&Item>,
    d: Option<&Item>,
    read: &mut dyn FnMut(Side, &str) -> Result<Option<Vec<u8>>>,
) -> Result<Effects> {
    let mut effects = Effects::none();
    match slot {
        Slot::Always | Slot::OnDemand => {
            effects.extend(fx::note_effects(
                id,
                a.and_then(Item::text).as_deref(),
                d.and_then(Item::text).as_deref(),
            ));
            let when = |v: Option<&Item>| match v {
                Some(Item::OnDemand(note)) => Some(note.when.clone()),
                _ => None,
            };
            if let Some(new) = when(d) {
                effects.extend(fx::when_effects(id, when(a).as_deref(), &new));
            }
        }
        Slot::Skill => {
            let skill = |v: Option<&Item>| match v {
                Some(Item::Skill(s)) => Some(s.clone()),
                _ => None,
            };
            let (old, new) = (skill(a), skill(d));
            if let (Some(o), Some(n)) = (&old, &new) {
                let mut push = |kind, detail: &str| {
                    effects.0.push(Effect {
                        kind,
                        path: None,
                        entry: Some(id.to_owned()),
                        detail: detail.into(),
                    })
                };
                if o.root != n.root {
                    push(EffectKind::ExternalReference, "技能换了来源目录");
                }
                if o.install != n.install {
                    push(EffectKind::LayoutChange, "安装方式变了");
                }
            }
            effects.extend(fx::skill_effects(
                id,
                old.as_ref().map(|s| s.files.as_slice()),
                new.as_ref().map(|s| s.files.as_slice()),
                &mut |side, path| {
                    let skill = match side {
                        Side::Approved => &old,
                        Side::Desired => &new,
                    };
                    match skill {
                        Some(s) => read(side, &format!("{}/{path}", s.root.trim_end_matches('/'))),
                        None => Ok(None),
                    }
                },
            )?);
        }
        Slot::Mcp => {
            let mcp = |v: Option<&Item>| match v {
                Some(Item::Mcp(m)) => Some(m.clone()),
                _ => None,
            };
            effects.extend(fx::mcp_effects(mcp(a).as_ref(), mcp(d).as_ref()));
        }
    }
    Ok(effects)
}

/// Effects an adapter reports for this render and did not report for the approved one.
pub(crate) fn fresh_effects(
    rendered: &Effects,
    approved: impl IntoIterator<Item = Effect>,
) -> Vec<Effect> {
    let before: BTreeSet<(EffectKind, Option<String>, Option<String>)> = approved
        .into_iter()
        .map(|e| (e.kind, e.path, e.entry))
        .collect();
    rendered
        .0
        .iter()
        .filter(|e| !before.contains(&(e.kind, e.path.clone(), e.entry.clone())))
        .cloned()
        .collect()
}

/// Landings that approved different content for one place, which an earlier version let happen:
/// the place holds what one of them has. For the others nothing is there to keep, so unless an
/// entry of theirs moves there they are planned with what the place holds: they stay among its
/// readers, nothing is written for them, and the round goes on. `sync.status` lists them
/// (`disagreeing`) until they agree. A landing that is not open (`closed`) has no say in a place
/// an open one renders.
fn settle_apart(
    plans: &mut [TargetPlan],
    closed: &BTreeSet<String>,
    before: &[BTreeMap<Place, Want>],
    moving: &BTreeSet<EntryKey>,
    owned: &Ownership,
    view: &crate::v2::adapter::host::MaterializeView<'_>,
) -> Result<()> {
    if plans.len() < 2 {
        return Ok(());
    }
    let wanted = |plans: &[TargetPlan]| -> Result<Vec<BTreeMap<Place, Want>>> {
        plans.iter().map(|p| wants(&p.plan)).collect()
    };
    let paths = PhysicalPaths::from_fs();
    let mut now = wanted(plans)?;
    if plans.iter().any(|p| closed.contains(&p.target_id)) {
        let open: BTreeSet<Place> = (plans.iter().zip(&now))
            .filter(|(p, _)| !closed.contains(&p.target_id))
            .flat_map(|(_, wants)| wants.keys().cloned())
            .collect();
        for plan in plans.iter_mut().filter(|p| closed.contains(&p.target_id)) {
            plan.plan.ops.retain(|p| {
                let here = paths.resolve(p.op.path());
                !here.is_ok_and(|path| open.contains(&(path, p.op.locator())))
            });
        }
        now = wanted(plans)?;
    }
    let mut settled = Vec::new();
    for (at, mine) in now.iter().enumerate() {
        for (place, want) in mine {
            // It moves here when an entry of either version does.
            let moves = |i: usize| {
                let of = [now[i].get(place), before[i].get(place)];
                let mut sources = of.into_iter().flatten().flat_map(|w| &w.sources);
                let target = &plans[i].target_id;
                sources.any(|s| !keys_for(target, s.kind, &s.id, |k| moving.contains(k)).is_empty())
            };
            let others = (0..now.len()).filter(|i| *i != at);
            let mut others = others.filter_map(|i| Some((i, now[i].get(place)?)));
            if !others.clone().any(|(_, w)| !w.same(want)) || moves(at) {
                continue;
            }
            if want.is_there(owned, view)? {
                continue;
            }
            for (i, live) in others.by_ref() {
                if !live.same(want) && !moves(i) && live.is_there(owned, view)? {
                    settled.push((at, i, place.clone(), live.clone()));
                    break;
                }
            }
        }
    }
    for (at, from, place, live) in settled {
        let ids: BTreeSet<&str> = live.sources.iter().map(|s| s.id.as_str()).collect();
        let packages: Vec<_> = (plans[from].skills.iter())
            .filter(|s| ids.contains(s.id.as_str()))
            .cloned()
            .collect();
        let plan = &mut plans[at];
        for planned in &mut plan.plan.ops {
            let here = paths.resolve(planned.op.path())?;
            if (here, planned.op.locator()) == place {
                let path = planned.op.path().to_path_buf();
                planned.op = planner::with_path(live.op.clone(), path);
                planned.sources = live.sources.clone();
            }
        }
        for package in packages {
            plan.skills.retain(|s| s.id != package.id);
            plan.skills.push(package);
        }
    }
    Ok(())
}

/// What undoing `ch` leaves of its entry, which is `current` (version `now`) by now.
fn reverted(
    current: Option<&Versioned>,
    now: &Option<String>,
    ch: &Change,
    placed: bool,
) -> Result<Option<Versioned>> {
    let to = ch.to.as_ref().map(|item| Versioned {
        item: item.clone(),
        commit: ch.to_commit.clone().unwrap_or_default(),
        bound: ch.to_bound.clone(),
    });
    let from = ch.from.as_ref().map(|item| Versioned {
        item: item.clone(),
        commit: ch.from_commit.clone().unwrap_or_default(),
        bound: ch.from_bound.clone(),
    });
    let after = to.as_ref().map(Versioned::version).transpose()?;
    // Only the place changed hands with it: the version on record stays.
    if placed && from.as_ref().map(Versioned::version).transpose()? == after {
        return Ok(current.cloned());
    }
    if *now == after {
        return Ok(from);
    }
    super::merge::revert_note(current, to.as_ref(), from.as_ref()).map(Some)
}

/// Whether the entries of apply records can go back from what is approved now: the same
/// judgement an undo makes, without planning any file.
pub(crate) struct Back {
    now: BTreeMap<EntryKey, (Versioned, String)>,
    /// Several landings have the same change of an entry.
    known: RefCell<BTreeMap<String, bool>>,
}

impl Back {
    pub(crate) fn new(l: &Ledger) -> Result<Self> {
        let now = approved(l).into_iter().map(|(key, v)| {
            let version = v.version()?;
            Ok((key, (v, version)))
        });
        Ok(Self {
            now: now.collect::<Result<_>>()?,
            known: RefCell::default(),
        })
    }

    pub(crate) fn allows(
        &self,
        paths: &crate::v2::contract::LocalPaths,
        record: &effective::RecordIndex,
    ) -> Result<bool> {
        record.verify(paths)?;
        let placed = record.placed;
        for movement in &record.changes {
            let ch = movement.resolve(paths)?;
            let ch = &ch;
            let (current, now) = self
                .now
                .get(&ch.key)
                .map(|(v, now)| (v, now.clone()))
                .unzip();
            let change = digest_json(&(
                (&now, placed),
                (&ch.from, &ch.to, &ch.to_commit, &ch.to_bound),
            ))?;
            let known = self.known.borrow().get(&change).copied();
            let allowed = known.unwrap_or_else(|| reverted(current, &now, ch, placed).is_ok());
            self.known.borrow_mut().insert(change, allowed);
            if !allowed {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// What the landings of `l` hold, entry by entry.
pub(super) fn approved(l: &Ledger) -> Entries {
    let mut out = Entries::new();
    for (tid, landing) in &l.landings {
        for ((slot, id), item) in effective::items(&landing.target) {
            let commit = landing
                .commit_of(slot, &id)
                .map(str::to_owned)
                .or_else(|| l.applied.clone())
                .unwrap_or_default();
            let bound = if slot == Slot::Mcp {
                landing.bound.get(&id).cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            out.insert(
                key_of(tid, slot, &id),
                Versioned {
                    item,
                    commit,
                    bound,
                },
            );
        }
    }
    out
}

/// Effects of moving one entry from `a` to `d`, judged from content.
fn content_effects(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    paths: &LocalPaths,
    key: &EntryKey,
    a: Option<&Versioned>,
    d: Option<&Versioned>,
) -> Result<Effects> {
    let judged = item_effects(
        key.slot,
        &key.id,
        a.map(|v| &v.item),
        d.map(|v| &v.item),
        &mut |side, path| {
            let version = match side {
                Side::Approved => a,
                Side::Desired => d,
            };
            let Some(version) = version else {
                return Ok(None);
            };
            match (staging.clear(&version.commit, path), &version.item) {
                // An encrypted version approved under an older recipient list: this
                // machine still has its verified copy.
                (Err(e), Item::Skill(s)) if sealed::refused(&e) => {
                    let file = path
                        .strip_prefix(s.root.trim_end_matches('/'))
                        .and_then(|rest| rest.strip_prefix('/'))
                        .unwrap_or(path);
                    let copy = held::skill_dir(paths, &s.id, &s.files)?.join(file);
                    match held::read_node(&copy)? {
                        Some(NodeState::File { content, .. }) => Ok(Some(content)),
                        _ => Err(e),
                    }
                }
                (bytes, _) => bytes,
            }
        },
    );
    let mut effects = match judged {
        Err(e) if sealed::refused(&e) => Effects(vec![Effect {
            kind: EffectKind::Unknown,
            path: None,
            entry: Some(key.id.clone()),
            detail: e.message,
        }]),
        judged => judged?,
    };
    if let (Slot::Mcp, Some(a), Some(d)) = (key.slot, a, d) {
        let digests = |v: &Versioned| {
            v.bound
                .iter()
                .map(|b| Ok((b.skill.id.clone(), held::skill_digest(&b.skill.files)?)))
                .collect::<Result<Vec<_>>>()
        };
        if a.item == d.item && digests(a)? != digests(d)? {
            effects.0.push(Effect {
                kind: EffectKind::ExecutableContent,
                path: None,
                entry: Some(key.id.clone()),
                detail: "这个连接要运行的技能副本变了".into(),
            });
        }
        let code = loaded_code(staging, worktree, home, a, Some(d))?;
        if !code.is_empty() {
            let short = |v: &Versioned| v.commit.chars().take(12).collect::<String>();
            let named = match &d.item {
                Item::Mcp(m) => readers::named_first([m], code),
                _ => code,
            };
            let detail = format!(
                "连接「{}」会从知识库目录加载代码，从版本 {} 到 {} 有 {} 个文件变了：{}",
                key.id,
                short(a),
                short(d),
                named.len(),
                named.join("、")
            );
            effects.0.push(Effect {
                kind: EffectKind::ExecutableContent,
                path: None,
                entry: Some(key.id.clone()),
                detail,
            });
            let secret = |v: &Versioned| match &v.item {
                Item::Mcp(m) => !fx::secret_ids(&m.fields).is_empty(),
                _ => false,
            };
            if secret(d) {
                effects.0.push(Effect {
                    kind: EffectKind::SecretDestination,
                    path: None,
                    entry: Some(key.id.clone()),
                    detail: "密钥会交给变过的代码".into(),
                });
            }
        }
    }
    Ok(effects)
}

/// What the connection that `reads` describes may load and is another at `to` than at `from`.
fn code_between(staging: &Staging, reads: &Reads, from: &str, to: &str) -> Result<Vec<String>> {
    if from.is_empty() || from == to {
        return Ok(Vec::new());
    }
    let mut changed: Vec<String> = staging.changed(from, to)?.into_iter().collect();
    changed.retain(|p| reads.code(p));
    Ok(changed)
}

/// Library code the connection `a` may load that is another at `d`. Its definition stays the
/// same then, so this is part of what is approved with it. Nothing for one that loads none there.
fn loaded_code(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    a: &Versioned,
    d: Option<&Versioned>,
) -> Result<Vec<String>> {
    match (a.reads(worktree, home), d) {
        (Some(reads), Some(d)) if d.reads(worktree, home).is_some() => {
            code_between(staging, &reads, &a.commit, &d.commit)
        }
        _ => Ok(Vec::new()),
    }
}

/// Whether `d` is `a` but for the code in it: a connection as it was, whatever it runs, or a
/// skill whose other files are the same. So are those of the skills a connection starts in.
fn only_code(a: Option<&Versioned>, d: Option<&Versioned>) -> bool {
    let words = |s: &ResolvedSkill| {
        let mut s = s.clone();
        s.source = PathBuf::new();
        s.sha256.clear();
        s.files
            .retain(|f| !readers::code_path(&format!("{}/{}", s.root, f.path)));
        s
    };
    let (Some(a), Some(d)) = (a, d) else {
        return false;
    };
    let bound = |v: &Versioned| -> Vec<_> { v.bound.iter().map(|b| words(&b.skill)).collect() };
    bound(a) == bound(d)
        && match (&a.item, &d.item) {
            (Item::Mcp(a), Item::Mcp(d)) => a == d,
            (Item::Skill(a), Item::Skill(d)) => words(a) == words(d),
            _ => false,
        }
}

/// Effects of the landings going from those of `now` to those of `then` outside a round
/// (`local.apply`, a rollback, a takeover): every entry that arrives or gets another version,
/// graded as a round grades it.
pub(crate) fn between(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    paths: &LocalPaths,
    now: &Ledger,
    then: &Ledger,
) -> Result<Effects> {
    let (now, then) = (approved(now), approved(then));
    let mut effects = Effects::none();
    for (key, next) in &then {
        let current = now.get(key);
        let other = match current {
            Some(now) => {
                now.version()? != next.version()?
                    || !loaded_code(staging, worktree, home, now, Some(next))?.is_empty()
            }
            None => true,
        };
        if other {
            effects.extend(content_effects(
                staging,
                worktree,
                home,
                paths,
                key,
                current,
                Some(next),
            )?);
        }
    }
    Ok(effects.dedup())
}

/// A note that cannot be read stays where this machine has it, also when the library uses it in
/// another way by now: that is not a removal.
fn placed(unread: &Unreadable, approved: &Entries) -> Unreadable {
    let moved = |mut key: EntryKey| {
        let other = match key.slot {
            Slot::Always => Slot::OnDemand,
            Slot::OnDemand => Slot::Always,
            _ => return key,
        };
        let there = EntryKey::new(&key.target, other, &key.id);
        if !approved.contains_key(&key) && approved.contains_key(&there) {
            key = there;
        }
        key
    };
    let unread = unread.clone().into_iter();
    unread.map(|(key, why)| (moved(key), why)).collect()
}

/// `pairs` with the version this machine has of what cannot be read: what a round leaves behind.
fn with_kept(
    pairs: &[(Instance, ResolvedTarget)],
    approved: &[(Instance, ResolvedTarget)],
    unreadable: &Unreadable,
) -> Vec<(Instance, ResolvedTarget)> {
    let mut out = pairs.to_vec();
    for (_, t) in &mut out {
        let Some((_, live)) = approved.iter().find(|(_, live)| live.id == t.id) else {
            continue;
        };
        let mut chosen = effective::items(t);
        let mut kept = effective::items(live);
        kept.retain(|(slot, id), _| unreadable.contains_key(&key_of(&t.id, *slot, id)));
        if !kept.is_empty() {
            chosen.append(&mut kept);
            *t = effective::with_items(t, &[t.clone(), live.clone()], &chosen);
        }
    }
    out
}

impl Engine<'_> {
    fn released<'a>(&'a self, live: &'a Ledger) -> grants::Released<'a> {
        grants::Released::new(live, self.host, self.lock.paths(), self.staging.env())
    }

    /// Desired entries of `commit`; a `${skill_dir:}` that names no skill of that commit
    /// leaves the connection unbound (`unknown`).
    fn desired(
        &self,
        pairs: &[(Instance, ResolvedTarget)],
        commit: &str,
        unbound: &mut BTreeSet<EntryKey>,
        unreadable: &Unreadable,
        approved: &Entries,
    ) -> Result<Entries> {
        let mut out = Entries::new();
        for (_, t) in pairs {
            for ((slot, id), item) in effective::items(t) {
                let mut bound = Vec::new();
                if let Item::Mcp(m) = &item {
                    for skill in fx::skill_dir_ids(&m.fields) {
                        let found = t
                            .skills
                            .iter()
                            .chain(pairs.iter().flat_map(|(_, o)| o.skills.iter()))
                            .find(|s| s.id == skill);
                        match found {
                            Some(s) => bound.push(Bound {
                                skill: s.clone(),
                                commit: commit.to_owned(),
                            }),
                            None => {
                                let key = key_of(&t.id, slot, &id);
                                // It goes on with the version this machine kept.
                                let kept = approved
                                    .get(&key)
                                    .filter(|_| {
                                        unreadable.contains_key(&key_of(&t.id, Slot::Skill, &skill))
                                    })
                                    .and_then(|a| a.bound.iter().find(|b| b.skill.id == skill));
                                match kept {
                                    Some(b) => bound.push(b.clone()),
                                    None => {
                                        unbound.insert(key);
                                    }
                                }
                            }
                        }
                    }
                }
                out.insert(
                    key_of(&t.id, slot, &id),
                    Versioned {
                        item,
                        commit: commit.to_owned(),
                        bound,
                    },
                );
            }
        }
        Ok(out)
    }

    fn code_changed(&self, reads: &Reads, from: &str, to: &str) -> Result<bool> {
        Ok(!code_between(self.staging, reads, from, to)?.is_empty())
    }

    /// The version `d` is offered as to a landing that has `a`: with the library code it would
    /// load, when that is another. The commit is not part of it, so that the same change is
    /// not a new question whenever something else changes.
    pub(super) fn offered(
        &self,
        a: Option<&Versioned>,
        d: Option<&Versioned>,
    ) -> Result<Option<String>> {
        let (Some(a), Some(to)) = (a, d) else {
            return d.map(Versioned::version).transpose();
        };
        let version = to.version()?;
        if loaded_code(self.staging, self.worktree, self.home(), a, d)?.is_empty() {
            return Ok(Some(version));
        }
        let code = match to.reads(self.worktree, self.home()) {
            Some(reads) => self.staging.picked(&to.commit, |path| reads.code(path))?,
            None => Vec::new(),
        };
        digest_json(&(version, code)).map(Some)
    }

    pub(super) fn home(&self) -> &Path {
        self.lock.guard().home()
    }

    fn content_effects(
        &self,
        key: &EntryKey,
        a: Option<&Versioned>,
        d: Option<&Versioned>,
    ) -> Result<Effects> {
        content_effects(
            self.staging,
            self.worktree,
            self.home(),
            self.lock.paths(),
            key,
            a,
            d,
        )
    }

    /// Approved landings as last rendered: sources served, `${skill_dir:}` expanded to
    /// verified copies.
    fn approved_rendered(&self, l: &Ledger) -> Result<Vec<(Instance, ResolvedTarget)>> {
        l.rendered(self.lock.paths())
    }

    /// B8 on every approved landing: keys whose region was edited by hand, and the regions
    /// that must not be written.
    ///
    /// A region whose native bytes already are exactly what the `candidate` landing renders
    /// (a reclaim, or the same edit made on both sides) converged: applying the candidate
    /// overwrites nothing, so it is not a hand edit (review B M2). Only the region's
    /// ownership moves, with the rest of the apply. Until its entry is applied (a connection
    /// waits for its confirmation) such a region is not written either: what is approved would
    /// take the person's edit back. Keys whose every region converged or stays clean are
    /// returned too: the person wrote them, so the round's apply record leaves them out and
    /// undoing the round never takes their text back (review B N3).
    ///
    /// What is gone from the file of an entry that `leaves` converged as well. That entry stays in
    /// the record: nobody wrote it by hand. Where the whole file is not there it is not gone: it
    /// is back with the file, so as long as the landing goes on it waits for that.
    ///
    /// What a landing left `behind` where it was before says nothing about where it is now, nor
    /// does a place that cannot be read.
    fn hand_edits(
        &self,
        approved: &[(Instance, ResolvedTarget)],
        candidate: &[(Instance, ResolvedTarget)],
        behind: &[left::Left],
        owned: &Ownership,
        known: &dyn Fn(&EntryKey) -> bool,
        leaves: &dyn Fn(&EntryKey) -> bool,
    ) -> Result<HandEdits> {
        let mut out = HandEdits::default();
        let goes = |keys: &BTreeSet<EntryKey>| !keys.is_empty() && keys.iter().all(leaves);
        let drift = Drift {
            host: self.host,
            writer: self.writer,
            staging: self.staging,
            targets: approved,
            lock: self.lock,
            records: None,
        };
        let next = Drift {
            targets: candidate,
            ..drift
        };
        for (instance, t) in approved {
            let mut converged: Option<Converged> = None;
            let left_skills = self.host.left_skills(instance)?;
            let hidden = self.host.obstacles(&t.id, instance, owned, &[])?;
            let goes_on = candidate.iter().any(|(_, c)| c.id == t.id);
            let file_away = |(path, locator): &Region| {
                goes_on && locator.is_some() && self.host.not_there(owned, path).is_some()
            };
            for review in drift.inspect(&t.id)? {
                let region = (review.region.path.clone(), review.region.locator.clone());
                let elsewhere =
                    |l: &left::Left| l.place.target.id == t.id && l.regions.contains(&region);
                if behind.iter().any(elsewhere)
                    || left_skills
                        .as_ref()
                        .is_some_and(|d| region.0.starts_with(d))
                    || hidden.iter().any(|o| o.hides(&region.0))
                {
                    continue;
                }
                let sources = review.candidates.iter();
                let keys: BTreeSet<EntryKey> = sources
                    .flat_map(|s| keys_for(&review.region.target, s.kind, &s.id, known))
                    .collect();
                let reason = match review.status {
                    DriftStatus::Clean
                    | DriftStatus::Update
                    | DriftStatus::Remove
                    | DriftStatus::Kept
                    | DriftStatus::Converged => continue,
                    DriftStatus::Edited | DriftStatus::Conflict => {
                        let converged = match &mut converged {
                            Some(c) => c,
                            None => converged.insert(self.converged(&next, t, known)?),
                        };
                        if converged.regions.contains(&region) {
                            out.reclaimed.extend(keys.iter().cloned());
                            out.converged.entry(region).or_default().extend(keys);
                            continue;
                        }
                        Reason::HandEdit
                    }
                    // Gone already, and it is to go: taking it away writes nothing over an edit.
                    DriftStatus::Deleted
                        if goes(&keys)
                            && !file_away(&region)
                            && self.unused(candidate, &region)? =>
                    {
                        out.converged.entry(region).or_default().extend(keys);
                        continue;
                    }
                    DriftStatus::Deleted | DriftStatus::PendingReview => Reason::HandEdit,
                    DriftStatus::Blocked => Reason::Effect {
                        kind: EffectKind::Unknown,
                    },
                };
                out.regions.insert(region);
                let obstacle = drift.obstacle(&review)?;
                for key in keys {
                    out.obstacles
                        .extend(obstacle.clone().map(|e| (key.clone(), e)));
                    out.keys.insert(key, reason.clone());
                }
            }
            if let Some(c) = converged {
                out.reclaimed.retain(|k| !c.written.contains(k));
            }
        }
        out.reclaimed.retain(|k| !out.keys.contains_key(k));
        Ok(out)
    }

    /// Whether no landing of `candidate` is about to write this region. One that takes over from
    /// another writes in the same place.
    fn unused(
        &self,
        candidate: &[(Instance, ResolvedTarget)],
        (path, locator): &Region,
    ) -> Result<bool> {
        for (instance, t) in candidate {
            if !view::allowed(&self.host.scope(instance)?.write, path) {
                continue;
            }
            let plan = self.host.render(instance, t).ok().map(|r| r.plan);
            let mut users = Users::default();
            users.add(&t.id, plan.as_ref(), &t.skills);
            if !users.dropped(&t.id, path, locator) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Regions of `approved`'s target `t` whose native bytes equal what the same target
    /// renders in the candidate landing, and the keys of every other region the candidate
    /// would still write. A target the candidate drops, or whose instance or address changed,
    /// converges nowhere.
    fn converged(
        &self,
        next: &Drift<'_>,
        t: &ResolvedTarget,
        known: &dyn Fn(&EntryKey) -> bool,
    ) -> Result<Converged> {
        let mut out = Converged::default();
        let same = next.targets.iter().filter(|(_, c)| c.id == t.id).count() == 1
            && next.targets.iter().any(|(i, c)| {
                c.id == t.id && c.agent == t.agent && c.home == t.home && i.agent == t.agent
            });
        if !same {
            return Ok(out);
        }
        // A candidate that cannot be inspected proves nothing; keep the hand edit.
        for r in next.inspect(&t.id).unwrap_or_default() {
            match r.status {
                DriftStatus::Converged => {
                    out.regions.insert((r.region.path, r.region.locator));
                }
                DriftStatus::Clean => {}
                _ => {
                    for source in &r.candidates {
                        out.written.extend(keys_for(
                            &r.region.target,
                            source.kind,
                            &source.id,
                            known,
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Approved entries of landings that cannot be composed at `w` (an encrypted entry does
    /// not open) still read the worktree where the switch to `w` leaves their files alone.
    fn unopened_at(
        &self,
        w: &str,
        unopened: &BTreeMap<String, String>,
        approved: &Entries,
    ) -> Result<Entries> {
        let mut out = Entries::new();
        for (key, v) in approved
            .iter()
            .filter(|(k, _)| unopened.contains_key(&k.target))
        {
            let source = match &v.item {
                Item::Skill(s) => &s.source,
                Item::OnDemand(n) => &n.path,
                _ => continue,
            };
            let Some(rel) = under(source, self.worktree) else {
                continue;
            };
            if v.commit == w || !touches(&self.staging.changed(&v.commit, w)?, &rel) {
                out.insert(key.clone(), v.clone());
            }
        }
        Ok(out)
    }

    /// The source a worktree-backed item has in the worktree at `w`, if it is that version.
    /// The private copy an encrypted entry is read from is not one: it may still have to be
    /// written.
    fn worktree_source(&self, item: &Item, at_w: &Entries) -> Result<Option<PathBuf>> {
        for (key, v) in at_w {
            if key.slot != item.slot() || key.id != item.id() {
                continue;
            }
            match (item, &v.item) {
                (Item::Skill(a), Item::Skill(b))
                    if a.root == b.root
                        && b.source.starts_with(self.worktree)
                        && held::skill_digest(&a.files)? == held::skill_digest(&b.files)? =>
                {
                    return Ok(Some(b.source.clone()))
                }
                (Item::OnDemand(a), Item::OnDemand(b))
                    if a.sha256 == b.sha256 && b.path.starts_with(self.worktree) =>
                {
                    return Ok(Some(b.path.clone()))
                }
                _ => {}
            }
        }
        Ok(None)
    }

    /// Serve every next target: worktree-backed items from the worktree at `w` when it holds
    /// exactly that version, else from a held copy; copy installs always from a held copy;
    /// `${skill_dir:}` from the bound copy. What is left to the person never reads the worktree again:
    /// it could not follow. Returns the held copies still to write.
    fn serve(
        &self,
        next: Vec<(String, Next)>,
        at_w: &Entries,
        by_hand: &BTreeSet<String>,
        copies: &mut BTreeMap<PathBuf, FileChange>,
        unservable: &mut BTreeSet<EntryKey>,
    ) -> Result<Vec<Served>> {
        let paths = self.lock.paths();
        let mut out = Vec::new();
        for (tid, n) in next {
            let mut logical_items = BTreeMap::new();
            let mut rendered_items = BTreeMap::new();
            let mut commits = BTreeMap::new();
            let mut bound = BTreeMap::new();
            for ((slot, id), v) in n.items {
                let key = key_of(&tid, slot, &id);
                let mut item = v.item.clone();
                commits.insert(effective::slot_key(slot, &id), v.commit.clone());
                let in_worktree = match &item {
                    Item::Skill(s) if s.install == SkillInstall::Copy => None,
                    _ if by_hand.contains(&tid) => None,
                    Item::Skill(_) | Item::OnDemand(_) => self.worktree_source(&item, at_w)?,
                    _ => None,
                };
                let copy = match (&item, in_worktree) {
                    (_, Some(src)) => Ok(Some(held::Copy {
                        path: src,
                        changes: Vec::new(),
                    })),
                    (Item::Skill(s), None) => {
                        held::skill(paths, self.staging, &v.commit, s).map(Some)
                    }
                    (Item::OnDemand(o), None) => {
                        held::note(paths, self.staging, &v.commit, o).map(Some)
                    }
                    _ => Ok(None),
                };
                match copy {
                    Ok(Some(copy)) => {
                        for c in &copy.changes {
                            copies.insert(c.path.clone(), c.clone());
                        }
                        held::serve(&mut item, &copy);
                    }
                    Ok(None) => {}
                    Err(e) if Code::Blocked.is(&e) => {
                        unservable.insert(key.clone());
                    }
                    Err(e) => return Err(e),
                }
                let mut shown = item.clone();
                if let Item::Mcp(m) = &mut shown {
                    let mut expanded = Ok(());
                    let mut resolve = |sid: &str| -> Result<PathBuf> {
                        let b = v
                            .bound
                            .iter()
                            .find(|b| b.skill.id == sid)
                            .ok_or_else(|| Code::Blocked.err("unbound ${skill_dir:}"))?;
                        let copy = held::skill(paths, self.staging, &b.commit, &b.skill)?;
                        for c in &copy.changes {
                            copies.insert(c.path.clone(), c.clone());
                        }
                        Ok(copy.path)
                    };
                    if let Err(e) = exec::expand(&mut m.fields, &mut resolve) {
                        expanded = Err(e);
                    }
                    if let Err(e) = expanded {
                        if Code::Blocked.is(&e) {
                            unservable.insert(key.clone());
                        } else {
                            return Err(e);
                        }
                    }
                    if !v.bound.is_empty() {
                        bound.insert(id.clone(), v.bound.clone());
                    }
                }
                logical_items.insert((slot, id.clone()), item);
                rendered_items.insert((slot, id), shown);
            }
            out.push(Served {
                id: tid,
                instance: n.instance,
                rendered: effective::with_items(&n.shape, &n.order, &rendered_items),
                logical: effective::with_items(&n.shape, &n.order, &logical_items),
                commits,
                bound,
            });
        }
        Ok(out)
    }

    /// Whether the landings of `group` can be written whole now.
    fn ready(
        &self,
        group: &BTreeSet<&str>,
        l: &Ledger,
        pairs: &[(Instance, ResolvedTarget)],
        absent: &Absent,
        stopped: &BTreeMap<String, Stopped>,
    ) -> Result<()> {
        // A landing of this layout that is not rendered here keeps its place.
        for id in group {
            let Some(landing) = l.landings.get(*id).map(|l| &l.instance) else {
                continue;
            };
            let old = &landing.home;
            if pairs.iter().any(|(i, t)| t.id == *id && &i.home == old) {
                continue;
            }
            let same = |home: &&PathBuf| physical_path(home) == physical_path(old);
            if let Some((by, _)) = absent
                .iter()
                .find(|(by, home)| by == id || home.as_ref().filter(same).is_some())
            {
                if let Some(o) = self.host.root_obstacle(old) {
                    return Err(self.host.barred(id, &landing.agent, &o));
                }
                // One the layout dropped whose agent is not on this machine any more is told what
                // to do with its directory: no version will come.
                let gone = by == id && self.host.not_here(&landing.agent);
                if let Some(stopped) = stopped.get(by).filter(|_| !gone) {
                    let mut e = self.host.refusal(stopped);
                    if let Some(details) = e.details.as_mut() {
                        details["target"] = serde_json::json!(id);
                        details["waits_for"] = serde_json::json!(by);
                    }
                    return Err(e);
                }
                let (message, reason, next) = if by == id {
                    (
                        "这台电脑现在没法判断这份配置，它的文件都不动",
                        format!(
                            "这份配置停用了，或者找不到它的 agent。恢复以后同步一次，再来决定；真的不用了，把它从这套配置中移除，再把它的目录 {} 挪走或者删掉，同步一次，就能接受移除",
                            self.host.shown(old)
                        ),
                        "让它的 agent 恢复正常，或者重新启用这份配置（缺什么看 adapter.list 和 layout.list），运行一次同步（sync.run），再决定一次；真的不用了，先从这套配置中移除，再把它的目录挪走",
                    )
                } else {
                    (
                        "同一套里的另一份配置用同一个目录。它在这台电脑上还没准备好，所以文件都不动",
                        format!("配置 {by} 和它用同一个目录，现在暂停写入。等 {by} 恢复以后，再来决定"),
                        "先启用那份配置，或解决它暂停写入的原因（看 layout.list），再决定一次",
                    )
                };
                return Err(Code::Blocked.err(message).details(serde_json::json!({
                    "target": id,
                    "waits_for": by,
                    "reason": reason,
                    "next": next,
                })));
            }
        }
        Ok(())
    }

    fn render(
        &self,
        served: &[Served],
        approved: &[(Instance, ResolvedTarget)],
        regions: &BTreeSet<Region>,
        owned: &Ownership,
        ledger: &Ledger,
        moving: &BTreeSet<EntryKey>,
        confidential: &Confidential,
        absent: &Absent,
        pins: &BTreeSet<EntryKey>,
        stuck: &Stuck,
        by_hand: &BTreeSet<String>,
        pending: Option<&BTreeMap<PathBuf, FileChange>>,
        asked: &Asked,
    ) -> Result<Rendered> {
        let mut out = Rendered {
            native: Changeset::default(),
            conflicts: Vec::new(),
            blocked: BTreeSet::new(),
            adapter: BTreeMap::new(),
            dropped: BTreeSet::new(),
            kept_out: Vec::new(),
            served: BTreeSet::new(),
            tightened: Vec::new(),
            steps: Vec::new(),
            packages: Vec::new(),
            left: Vec::new(),
            taken_back: BTreeMap::new(),
            out_of_reach: BTreeSet::new(),
            barred: BTreeMap::new(),
            own: Vec::new(),
            claimed: Vec::new(),
            owned: None,
        };
        let drift = Drift {
            host: self.host,
            writer: self.writer,
            staging: self.staging,
            targets: approved,
            lock: self.lock,
            records: None,
        };
        let receipts = self.writer.receipts()?;
        let mut users = Users::new(&receipts);
        let mut relocated: BTreeSet<String> = BTreeSet::new();
        let mut left_skills = BTreeSet::new();
        let mut plans = Vec::new();
        // What each landing of `plans` has approved, by place.
        let mut before = Vec::new();
        let mut scopes: Vec<PathScope> = Vec::new();
        let mut fields: Vec<FieldRule> = Vec::new();
        for s in served {
            for skill in &s.rendered.skills {
                out.served.insert(skill.source.clone());
            }
            let r = self.host.render(&s.instance, &s.rendered)?;
            users.add(&s.id, Some(&r.plan), &s.rendered.skills);
            if r.plan.blocked() {
                out.blocked.insert(s.id.clone());
                continue;
            }
            let was = approved
                .iter()
                .find(|(_, t)| t.id == s.id)
                .and_then(|(i, t)| self.host.render(i, t).ok())
                .map(|r| r.plan);
            let effects = was.iter().flat_map(|p| p.effects.0.clone());
            let fresh = fresh_effects(&r.plan.effects, effects);
            out.adapter.insert(s.id.clone(), fresh);
            // A landing without entries writes nothing; what it had is retired below, unless
            // another landing takes it.
            if effective::items(&s.logical).is_empty() {
                scopes.extend(r.scope.write);
                fields.extend(r.scope.fields);
                continue;
            }
            let mut plan = r.plan;
            let mut skills = s.rendered.skills.clone();
            // What it installed there stays on record; but it neither writes that directory now,
            // nor keeps the landings that do at its version. The same where it cannot be read or
            // written; what it has elsewhere still counts for whoever shares it.
            let left = self.host.left_skills(&s.instance)?;
            let mut hidden = (self.host).obstacles(&s.id, &s.instance, owned, &plan.ops)?;
            hidden.extend(stuck.get(&s.id).into_iter().flatten().cloned());
            plan.ops.retain(|p| {
                let path = p.op.path();
                let away = left.as_ref().is_some_and(|dir| path.starts_with(dir))
                    || hidden.iter().any(|o| o.hides(path));
                if away {
                    out.out_of_reach.insert(path.to_path_buf());
                }
                !away
            });
            if left.is_some() {
                left_skills.insert(s.id.as_str());
            }
            if left.is_some() || !hidden.is_empty() {
                let installs = |p: &PlanOp, id: &str| {
                    matches!(p.op, FileOp::Dir { .. })
                        && (p.sources.iter()).any(|s| s.kind == EntryKind::Skill && s.id == id)
                };
                skills.retain(|k| plan.ops.iter().any(|p| installs(p, &k.id)));
            }
            if let Some(o) = hidden.into_iter().next() {
                out.barred.insert(s.id.clone(), o);
            }
            drift.exclude_unmanaged(&mut plan, &mut skills)?;
            plan.ops.retain(|p| {
                let hit = regions.contains(&(p.op.path().to_path_buf(), p.op.locator()));
                if hit {
                    for src in &p.sources {
                        out.dropped.insert((s.id.clone(), src.kind, src.id.clone()));
                    }
                    out.kept_out.push((s.id.clone(), p.clone()));
                }
                !hit
            });
            // The planner expands a copied package into its files: leave out the edited ones too.
            for p in &plan.ops {
                let FileOp::Dir { path } = &p.op else {
                    continue;
                };
                for skill in skills.iter_mut().filter(|k| {
                    k.install == SkillInstall::Copy
                        && p.sources
                            .iter()
                            .any(|src| src.kind == EntryKind::Skill && src.id == k.id)
                }) {
                    let all = skill.files.len();
                    skill
                        .files
                        .retain(|file| !regions.contains(&(path.join(&file.path), None)));
                    if skill.files.len() < all {
                        out.dropped
                            .insert((s.id.clone(), EntryKind::Skill, skill.id.clone()));
                    }
                }
            }
            scopes.extend(r.scope.write.iter().cloned());
            fields.extend(r.scope.fields.iter().cloned());
            // A landing that moved to another root gives up what it had at the old one, also
            // entries whose new version was undone here: they are written at the new root too.
            let old = ledger.landings.get(&s.id);
            if let Some(old) = old.filter(|old| old.moved_to(&s.instance)) {
                relocated.insert(s.id.clone());
                let scope = self.host.scope(&old.instance)?;
                scopes.extend(scope.write);
                fields.extend(scope.fields);
            }
            before.push(was.as_ref().map(wants).transpose()?.unwrap_or_default());
            plans.push(TargetPlan {
                target_id: s.id.clone(),
                plan,
                write_scope: r.scope.write,
                read_paths: Vec::new(),
                skills,
            });
        }
        for p in plans.iter().flat_map(|t| &t.plan.ops) {
            out.out_of_reach.remove(p.op.path());
        }
        if scopes.is_empty() {
            return Ok(out);
        }
        let view = HostView::open_each(&scopes, &fields)?;
        // A landing that is not open is here to have its links lead to copies, nothing else: what
        // is not there any more is not put back, whatever the ledger still says of it (a
        // rollback of an earlier version brought such a record back).
        for plan in plans.iter_mut().filter(|p| by_hand.contains(&p.target_id)) {
            let target = &plan.target_id;
            if moving.iter().any(|k| &k.target == target) {
                continue;
            }
            let mut stay = Vec::new();
            for op in std::mem::take(&mut plan.plan.ops) {
                if stands(&op, target, owned, &view.materializer())? {
                    stay.push(op);
                }
            }
            plan.plan.ops = stay;
        }
        let paths = PhysicalPaths::from_fs();
        let returned = own::returned(&receipts);
        for p in &mut plans {
            let (id, ops) = (&p.target_id, &mut p.plan.ops);
            let of = |src: &FragmentSource, keys: &BTreeSet<EntryKey>| {
                !keys_for(id, src.kind, &src.id, |k| keys.contains(k)).is_empty()
            };
            for (place, _) in &asked.back {
                own::spare(ops, &mut p.skills, place, &paths)?;
            }
            let view = view.materializer();
            let declined = |src: &FragmentSource| of(src, &asked.declined);
            let agent = served.iter().find(|s| &s.id == id);
            let agent = agent.map_or("", |s| s.instance.agent.as_str());
            for own in own::find(agent, ops, &p.skills, owned, &returned, declined, &view)? {
                if asked.takes && own.sources.iter().any(|src| of(src, moving)) {
                    let owned = out.owned.get_or_insert_with(|| owned.clone());
                    own::claim(owned, &own, &view)?;
                    out.claimed.push(own);
                } else {
                    own::without(ops, &own.place, &paths)?;
                    out.own.push((id.clone(), own));
                }
            }
        }
        let claimed = out.owned.clone();
        let owned = claimed.as_ref().unwrap_or(owned);
        settle_apart(
            &mut plans,
            by_hand,
            &before,
            moving,
            owned,
            &view.materializer(),
        )?;
        let sources: Option<Box<dyn ReadOnlyView>> = match pending {
            Some(copies) => {
                let skills: Vec<_> = plans.iter().flat_map(|p| p.skills.clone()).collect();
                let copies: Vec<_> = copies.values().cloned().collect();
                Some(Box::new(held::sources(&skills, &copies)?))
            }
            None => {
                let root = held::root(self.lock.paths());
                if root.is_dir() {
                    let scope = PathScope::new(&root).tree("");
                    Some(Box::new(ScopedView::new(&[scope])?))
                } else {
                    None
                }
            }
        };
        let outcome = planner::inspect(
            &plans,
            &self.hooks.known_readers(),
            &PhysicalPaths::from_fs(),
            view.materializer(),
            sources.as_deref(),
            owned,
        )
        .map_err(|e| {
            let now = served.iter().map(|s| (&s.id, &s.instance));
            ledger.renamed(self.host, owned, now, e)
        })?;
        out.conflicts = outcome.conflicts;
        if let Some(merged) = outcome.merged {
            out.native = merged.changeset;
            own::clear(&mut out.native, &out.claimed, &view.materializer())?;
            // A landing this round leaves alone (given back, never applied) still reads its files.
            let mut there: BTreeMap<_, _> = (ledger.landings.iter())
                .map(|(id, l)| (id, &l.instance))
                .collect();
            let here = served.iter().filter(|s| {
                !effective::items(&s.logical).is_empty() || ledger.landings.contains_key(&s.id)
            });
            there.extend(here.map(|s| (&s.id, &s.instance)));
            let keep = grants::Keep {
                released: self.released(ledger),
                owned,
                readers: grants::Readers::new(self.host, there),
                pins: pins.clone(),
                read: &|path| verify::read_node(self.lock.guard(), path),
            };
            let all: Vec<_> = plans.iter().map(|p| &p.plan).collect();
            let mut kept = keep.run(&all, &mut out.native, &|k| moving.contains(k))?;
            // What moves away takes its files, links and keys with it. Nothing else does: a
            // region no moving entry explains waits for a plan a person confirms.
            let retired = retire(
                &mut out.native,
                owned,
                &users,
                view.materializer(),
                &scopes,
                &fields,
                self.lock.guard().home(),
                |reader, path, f| {
                    !absent.contains_key(reader)
                        && users.dropped(reader, path, &f.locator)
                        && !f.sources.is_empty()
                        && (relocated.contains(reader)
                            || f.sources.iter().all(|src| {
                                !keys_for(reader, src.kind, &src.id, |k| moving.contains(k))
                                    .is_empty()
                            }))
                },
            )?;
            keep.settle(&mut out.native, &mut kept, &retired.by_hand)?;
            own::put_back(
                &mut out.native,
                &asked.back,
                owned,
                &view.materializer(),
                self.writer,
            )?;
            let holds = kept.left.iter().flat_map(|l| &l.holds);
            out.dropped.extend(holds.cloned());
            kept.say_left();
            out.steps = kept.steps().into_iter().chain(retired.stays()).collect();
            out.left = kept.left;
            out.taken_back = kept.taken_back;
            out.packages = retired.kept;
            out.tightened = confidential.tighten(&mut out.native, owned, Reach::Written);
            let (here, gone): (Vec<_>, Vec<_>) = served
                .iter()
                .filter(|s| !absent.contains_key(&s.id) && !left_skills.contains(s.id.as_str()))
                .partition(|s| !effective::items(&s.logical).is_empty());
            let mut links = (self.host).links(here.iter().map(|s| &s.instance), &out.native)?;
            links.extend((self.host).links_left(gone.iter().map(|s| &s.instance), &out.native)?);
            out.native.links = links;
        }
        Ok(out)
    }

    /// Derived effects of the native diff, per entry that moves. `None` for an effect no moving
    /// entry explains (reported against every moving entry of the readers). `adapter` holds the
    /// new effects each target's adapter reports, `served` the link targets this render uses.
    pub(crate) fn derived(
        native: &Changeset,
        owned: &Ownership,
        adapter: &BTreeMap<String, Vec<Effect>>,
        served: &BTreeSet<PathBuf>,
        moving: &BTreeSet<EntryKey>,
    ) -> BTreeMap<EntryKey, Effects> {
        let mut out: BTreeMap<EntryKey, Effects> = BTreeMap::new();
        let mut effects = transforms::derive_effects(native, owned);
        effects.extend(transforms::fragment_effects(native, owned));
        for e in effects.0 {
            let Some(c) = native
                .changes
                .iter()
                .find(|c| e.path.as_deref() == c.path.to_str())
            else {
                continue;
            };
            // Re-pointing an existing managed link at an approved copy or the worktree
            // version of the same entry is how freezing works, not a new reference.
            if e.kind == EffectKind::ExternalReference {
                if let (Some(NodeState::Symlink { .. }), Some(NodeState::Symlink { target })) =
                    (&c.before, &c.after)
                {
                    if served.contains(target) {
                        continue;
                    }
                }
            }
            let (mut keys, readers) = reached(c, owned, moving, e.entry.as_deref());
            if keys.is_empty() {
                if c.is_noop() {
                    continue;
                }
                keys.extend(
                    moving
                        .iter()
                        .filter(|k| readers.contains(&k.target))
                        .cloned(),
                );
            }
            for k in keys {
                out.entry(k).or_default().0.push(e.clone());
            }
        }
        for (tid, list) in adapter {
            for e in list {
                let keys: Vec<EntryKey> = match &e.entry {
                    Some(id) => moving
                        .iter()
                        .filter(|k| &k.target == tid && &k.id == id)
                        .cloned()
                        .collect(),
                    None => moving
                        .iter()
                        .filter(|k| &k.target == tid)
                        .cloned()
                        .collect(),
                };
                for k in keys {
                    out.entry(k).or_default().0.push(e.clone());
                }
            }
        }
        out
    }

    /// Points the links Continuo made that nobody writes any more, and that read what the switch
    /// from `h` to `c` changes, at copies of what they read now: neither does it change under
    /// whoever still reads there, nor do they keep the worktree where it is for everybody else.
    /// The rest is left to [`Self::isolated`]. Returns the copies.
    fn detach(
        &self,
        h: &str,
        c: &str,
        r: &mut Rendered,
        owned: &Ownership,
        idle: &dyn Fn(&Path, &[Fragment]) -> bool,
    ) -> Result<Vec<FileChange>> {
        let (home, paths) = (self.lock.guard().home(), self.lock.paths());
        let changed = self.staging.changed(h, c)?;
        // Two links may lead to files of one folder: each is written once.
        let mut copies = BTreeMap::new();
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let receipts = self.writer.receipts()?;
        for (path, rel) in links_into(self.worktree, &changed, owned, home) {
            let planned = r.native.changes.iter().position(|c| c.path == path);
            let settled = planned.is_some_and(|at| !r.native.changes[at].is_noop());
            let (Some(rel), Some(link)) = (rel, link_on_the_way(home, &path)) else {
                continue;
            };
            let mut fragments = owned.get(&path).cloned().unwrap_or_default();
            if settled || link != path || !idle(&path, &fragments) {
                continue;
            }
            let Some(node) = held::read_node(&path)? else {
                continue;
            };
            let kept = match transforms::swap::made(owned, &path, &node, &receipts) {
                true => held::anything(paths, self.staging, h, &rel)?,
                false => None,
            };
            let Some(held::Anything { copy, .. }) = kept else {
                continue;
            };
            let after = NodeState::Symlink { target: copy.path };
            if let Some(f) = fragments.iter_mut().find(|f| f.sha256.is_some()) {
                f.sha256 = Some(after.sha256());
            }
            r.steps.push(format!(
                "{} 已没有配置在用，链接指向库里正在用的版本。现在改为指向一份固定副本，读到的内容不变，以后同步也不会改变它",
                path.display()
            ));
            let change = FileChange {
                path,
                before: Some(node),
                after: Some(after),
                fragments,
            };
            match planned {
                Some(at) => r.native.changes[at] = change,
                None => r.native.changes.push(change),
            }
            copies.extend(copy.changes.into_iter().map(|c| (c.path.clone(), c)));
        }
        Ok(copies.into_values().collect())
    }

    /// (landing, place) where links into the library went away with the directory they are in.
    /// What a landing nobody writes any more reads is the person's own affair.
    fn links_away(
        &self,
        approved: &[(Instance, ResolvedTarget)],
        by_hand: &BTreeSet<String>,
        owned: &Ownership,
    ) -> Result<BTreeSet<(String, String)>> {
        let mut out = BTreeSet::new();
        for (instance, t) in approved.iter().filter(|(_, t)| !by_hand.contains(&t.id)) {
            let scope = self.host.scope(instance)?;
            let hidden = |(path, all): (&PathBuf, &Vec<Fragment>)| {
                let its = all.iter().any(|f| f.readers.contains(&t.id))
                    && view::allowed(&scope.write, path)
                    && transforms::swap::linked(owned, path)
                    && matches!(held::read_node(path), Ok(None));
                its.then(|| away(owned, path)).flatten()
            };
            let hidden = owned.iter().filter_map(hidden);
            out.extend(hidden.map(|why| (t.id.clone(), self.host.shown(why.path()))));
        }
        Ok(out)
    }

    /// What keeps the checkout from going from `h` to `c`: files in its way, and readers of what
    /// the switch changes that this plan does not serve something else. `unserved` gets the links
    /// among them.
    fn isolated(
        &self,
        h: &str,
        c: &str,
        r: &Rendered,
        served: &[Served],
        approved: &[(Instance, ResolvedTarget)],
        by_hand: &BTreeSet<String>,
        dropped: &dyn Fn(&str, &Instance) -> bool,
        owned: &Ownership,
        unserved: &mut BTreeSet<PathBuf>,
    ) -> Result<Vec<Holding>> {
        let changed = self.staging.changed(h, c)?;
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let list: Vec<String> = changed.iter().cloned().collect();
        let mut out = Vec::new();
        let mut hold = |path: &Path, why: &str| out.push(Holding::file(path, self.home(), why));
        let edited = self.staging.unreviewed(self.worktree, h, &list)?;
        for path in self.staging.conflicts(self.worktree, &list)? {
            if !edited.contains(&path) {
                hold(
                    &self.worktree.join(path),
                    "知识库目录里有别的文件占着它的位置",
                );
            }
        }
        for path in edited {
            hold(
                &self.worktree.join(path),
                "知识库目录里的这个文件有没提交的改动",
            );
        }
        // Targets that could not be rendered keep reading whatever they read now.
        for (_, t) in approved.iter().filter(|(_, t)| r.blocked.contains(&t.id)) {
            let paths = t
                .skills
                .iter()
                .map(|s| s.source.clone())
                .chain(t.on_demand.iter().map(|n| n.path.clone()));
            for p in paths {
                if let Some(rel) = under(&p, self.worktree) {
                    if touches(&changed, &rel) {
                        hold(&p, "一份现在写不了的配置还在读它");
                    }
                }
            }
        }
        // Every managed link into the worktree after the switch must be one this plan serves.
        let worktree_sources: BTreeSet<PathBuf> = served
            .iter()
            .flat_map(|s| s.rendered.skills.iter().map(|k| k.source.clone()))
            .filter(|p| p.starts_with(self.worktree))
            .collect();
        unserved.clear();
        let mut links = links_into(self.worktree, &changed, owned, self.lock.guard().home());
        for c in &r.native.changes {
            match leads_into(self.worktree, &changed, &c.after) {
                Some(rel) => links.insert(c.path.clone(), Some(rel)),
                None => links.remove(&c.path),
            };
        }
        for (path, rel) in &links {
            let served = |rel: &String| {
                worktree_sources.contains(&self.worktree.join(rel))
                    && !r.out_of_reach.contains(path)
            };
            let why = match rel {
                // It is on record under a name nothing is written at: no plan points it at a
                // copy, whoever else is served what it leads to.
                _ if behind_a_link(self.home(), path) => {
                    "要经过别人建的链接才到得了，Continuo 不顺着链接改里面的东西"
                }
                Some(rel) if served(rel) => continue,
                Some(_) => "这个链接还指着知识库目录里现在的版本",
                None => "读不了，它可能是链到知识库目录的链接",
            };
            hold(path, why);
            unserved.insert(path.clone());
        }
        for driver in self.hooks.drivers()? {
            for arg in &driver.command {
                if let Some(rel) = under(Path::new(arg), self.worktree) {
                    if touches(&changed, &rel) {
                        hold(Path::new(arg), "一个合并程序在知识库目录里，它会变");
                    }
                }
            }
        }
        // A link in a directory that is away comes back with it, and leads there then.
        for (id, place) in self.links_away(approved, by_hand, owned)? {
            let mut reason =
                "这个目录现在不在，里面有指向知识库的技能链接，它回来时会读到那里的内容".to_owned();
            // The record of a landing the layout dropped goes first, and with it what may come
            // back here.
            let its = approved.iter().find(|(_, t)| t.id == id);
            let its = its.filter(|(instance, _)| dropped(&id, instance));
            let first = its.and_then(|(_, t)| effective::items(t).into_keys().next());
            if let Some((slot, first)) = first {
                let first = key_of(&id, slot, &first);
                reason += &format!(
                    "。配置 {id} 已经从这套配置中移除：先单独接受移除它（例如 {first}），再接受其余的"
                );
            }
            out.push(Holding {
                item: None,
                path: Some(place),
                reason,
            });
        }
        Ok(out)
    }

    /// `write: false` is for reads: held copies a plan needs and this machine does not have are
    /// not created, only read from memory (an encrypted package must not reach the disk here).
    /// `stuck` is what an attempt of this call could not write.
    pub(super) fn compute(&self, request: &Request, write: bool, stuck: Stuck) -> Result<Planned> {
        let mut stuck = stuck;
        // Entries that wait with another landing they share a place with.
        let mut waits_with: BTreeMap<EntryKey, String> = BTreeMap::new();
        let paths = self.lock.paths();
        let Loaded {
            ledger: mut l,
            node,
        } = Ledger::load(paths, self.writer)?;
        let status = Status::load(paths)?;
        let head = self.staging.worktree_head(self.worktree)?;
        let receipts = self.writer.current_receipts(None, None)?;
        let damaged = self.writer.damaged_baselines(
            &receipts,
            self.lock.guard(),
            (write && matches!(request, Request::Round { .. })).then_some(self.lock),
        );
        let mut owned = crate::v2::writer::Writer::owned(receipts);
        if let (Request::Round { .. }, Some(head)) = (request, &head) {
            self.as_it_runs(&mut l, head)?;
        }
        let approved = approved(&l);
        let mut approved_rendered = self.approved_rendered(&l)?;
        let (commit, mut pairs) = match request {
            Request::Round { commit, .. } => (Some(commit.clone()), self.hooks.landings(commit)?),
            Request::Decide { .. } => {
                let c = l
                    .applied
                    .clone()
                    .ok_or_else(|| Code::NotFound.err("这台电脑上没有等着决定的改动"))?;
                let pairs = self.hooks.landings(&c)?;
                (Some(c), pairs)
            }
            Request::Undo { .. } => (None, Vec::new()),
        };
        let broken: BTreeSet<String> = l
            .unavailable()
            .map(|(id, _)| id.clone())
            .chain(damaged.keys().cloned())
            .collect();
        let mut outside = broken.clone();
        for (_, t) in &pairs {
            outside.remove(&t.id);
        }
        pairs.retain(|(_, t)| !broken.contains(&t.id));
        if let Request::Decide { keys } = request {
            for k in keys {
                l.available(&k.target)?;
                if let Some(why) = damaged.get(&k.target) {
                    return Err(Code::Blocked.err(why.clone()));
                }
            }
        }
        // Landings this decision writes, also at a place they left before.
        let decided: BTreeSet<String> = match request {
            Request::Decide { keys } => {
                let (all, _) = Together::new(self.host, &l, &pairs, &owned)?.of(keys);
                all.into_iter().map(|k| k.target).collect()
            }
            _ => BTreeSet::new(),
        };
        // What landings left where they were before: what is gone from there loses its record
        // here, so a landing that comes back finds a free place, and what is there exactly as
        // it was is its own again.
        let behind = left::left(&l, &owned, self.host);
        let mut written = Users::default();
        for (i, t) in pairs.iter().filter(|(_, t)| decided.contains(&t.id)) {
            let plan = self.host.render(i, t)?.plan;
            written.add(&t.id, Some(&plan), &t.skills);
        }
        let forgotten = left::forget(
            &l,
            &mut owned,
            self.host,
            None,
            |place| self.hooks.judged(place),
            |id, (path, locator)| written.renders(id, path, locator),
        );
        if !decided.is_empty() {
            let receipts = self.writer.receipts()?;
            for (i, t) in pairs.iter().filter(|(_, t)| decided.contains(&t.id)) {
                left::recall(
                    &mut owned,
                    &receipts,
                    self.host,
                    &t.id,
                    i,
                    |path, locator| written.renders(&t.id, path, locator),
                );
            }
        }
        let unopened = match &commit {
            Some(c) => self.hooks.unopened(c)?,
            None => BTreeMap::new(),
        };
        let unread = match &commit {
            Some(c) => self.hooks.unreadable(c)?,
            None => Unreadable::new(),
        };
        let unreadable = placed(&unread, &approved);
        let mut absent = match &commit {
            Some(c) => self.hooks.absent(c)?,
            None => Absent::new(),
        };
        for id in &broken {
            if absent.contains_key(id) {
                outside.remove(id);
            }
            let home = l
                .started
                .as_ref()
                .and_then(|s| s.get(id))
                .map(|s| s.home.clone());
            absent.insert(id.clone(), home);
        }
        let missing: BTreeSet<String> = absent.keys().cloned().collect();
        // Given back by the person: not rendered, and nothing of theirs is anyone's to remove.
        // Never applied here: not rendered either, but nothing there is recorded as its own, so
        // it holds no other landing back.
        // Not while an earlier tool writes there either: the same as given back for as long.
        let mut abandoned = BTreeSet::new();
        let (mut given_back, mut not_started) = (BTreeSet::new(), BTreeSet::new());
        let (mut written_back, mut lost) = (BTreeSet::new(), false);
        for (instance, id) in (l.landings.iter().map(|(id, a)| (&a.instance, id)))
            .chain(pairs.iter().map(|(i, t)| (i, &t.id)))
        {
            match self.hooks.standing(&l, id, instance) {
                Standing::Open => {}
                at @ (Standing::GivenBack | Standing::Lost | Standing::WrittenBack) => {
                    lost |= at == Standing::Lost;
                    absent.insert(id.clone(), Some(instance.home.clone()));
                    match at {
                        Standing::WrittenBack => written_back.insert(id.clone()),
                        _ => given_back.insert(id.clone()),
                    };
                    not_started.remove(id);
                }
                Standing::Abandoned => {
                    absent.insert(id.clone(), Some(instance.home.clone()));
                    abandoned.insert(id.clone());
                }
                Standing::NotStarted if given_back.contains(id) || written_back.contains(id) => {}
                Standing::NotStarted => {
                    absent.entry(id.clone()).or_default();
                    not_started.insert(id.clone());
                }
            }
        }
        let standing = |id: &str| match (given_back.contains(id), not_started.contains(id)) {
            _ if abandoned.contains(id) => Standing::Abandoned,
            (true, _) if lost => Standing::Lost,
            (true, _) => Standing::GivenBack,
            (_, true) => Standing::NotStarted,
            _ if written_back.contains(id) => Standing::WrittenBack,
            _ => Standing::Open,
        };
        let mut by_hand: BTreeSet<String> = given_back.union(&not_started).cloned().collect();
        by_hand.extend(written_back.iter().cloned());
        by_hand.extend(abandoned.iter().cloned());
        let confidential = Confidential::load(self.staging);
        // Targets whose agent has no version Continuo writes for now: they wait, and what is on
        // record about them stays (a version nobody writes for would outlive the moment).
        let mut stopped: BTreeMap<String, Stopped> = pairs
            .iter()
            .filter_map(|(i, t)| Some((t.id.clone(), self.host.stopped(i)?)))
            .collect();
        if let Some(c) = &commit {
            stopped.extend(self.hooks.dropped(c)?);
        }
        // Recorded with a version nobody writes for, while the agent had one for a time: what is
        // approved is judged with the version it has again, or it would wait one more round.
        for (recorded, target) in &mut approved_rendered {
            let now = pairs.iter().find(|(_, t)| t.id == target.id);
            if let Some((now, _)) = now.filter(|(now, _)| effective::same_place(recorded, now)) {
                if !stopped.contains_key(&target.id) && self.host.stopped(recorded).is_some() {
                    recorded.version = now.version.clone();
                    recorded.read_only = now.read_only;
                }
            }
        }
        let mut unbound = BTreeSet::new();
        let mut desired = match &commit {
            Some(c) => self.desired(&pairs, c, &mut unbound, &unreadable, &approved)?,
            None => Entries::new(),
        };
        let reads = |v: &Versioned| v.reads(self.worktree, self.home());
        // An undo is about what the last round found.
        let library = commit.as_deref().or(l.applied.as_deref());
        let stand = match library {
            Some(to) => self.stand(&l, &desired, head.as_deref(), to)?,
            None => Stand::default(),
        };
        // The code was refused: whatever else they wait for comes with the code that stays.
        if let Some(stays) = &stand.stays {
            let loading = desired.values_mut().filter(|v| reads(v).is_some());
            loading.for_each(|v| v.commit.clone_from(stays));
        }
        let identity = |tid: &str| -> Result<Option<bool>> {
            let a = l.landings.get(tid);
            let d = pairs.iter().find(|(_, t)| t.id == tid);
            Ok(match (a, d) {
                (Some(a), Some((i, t))) => {
                    Some(effective::identity(&a.instance, &a.target)? == effective::identity(i, t)?)
                }
                _ => None,
            })
        };
        let moved = |tid: &str| -> bool {
            let now = pairs.iter().find(|(_, t)| t.id == tid);
            l.landings
                .get(tid)
                .zip(now)
                .is_some_and(|(a, (i, _))| a.moved_to(i))
        };
        let elsewhere = |k: &EntryKey| Effect {
            kind: EffectKind::LayoutChange,
            path: None,
            entry: Some(k.id.clone()),
            detail: "这份配置换了目录：写到新的目录，这里的移除".into(),
        };
        let known = |k: &EntryKey| approved.contains_key(k) || desired.contains_key(k);
        // The library has it no more, or the layout the landing: not one that is only missing now
        // or cannot be read.
        let leaves = |k: &EntryKey| {
            let gone = commit.is_some() && !desired.contains_key(k);
            gone && !missing.contains(&k.target) && !unreadable.contains_key(k)
        };
        // The layout has the landing no more, nor another one in its place.
        let dropped = |id: &str, at: &Instance| {
            let here = |(i, t): &(Instance, ResolvedTarget)| t.id == id || i.home == at.home;
            commit.is_some() && !missing.contains(id) && !pairs.iter().any(here)
        };
        let then = with_kept(&pairs, &approved_rendered, &unreadable);
        let hand = self.hand_edits(&approved_rendered, &then, &behind, &owned, &known, &leaves)?;

        // Classify.
        let mut tiers = Tiers::default();
        let mut content: BTreeMap<EntryKey, Effects> = BTreeMap::new();
        // key -> (approved version, candidate version, target state)
        let mut changed: BTreeMap<EntryKey, (Option<String>, Option<String>, Option<Versioned>)> =
            BTreeMap::new();
        let mut grants = BTreeSet::new();
        let mut offline = None;
        let mut pins_removed = BTreeSet::new();
        let mut undo_pins = Vec::new();
        let mut inverse = None;
        let mut undo_of: Option<String> = None;
        let mut asked = Asked {
            declined: left_as_own(&l)?,
            ..Asked::default()
        };
        let mut left_alone = BTreeSet::new();
        let mut returning: Vec<Landing> = Vec::new();
        // Landings whose notes get the order an undone record found.
        let mut earlier: BTreeMap<String, Turned> = BTreeMap::new();
        let mut orders = Orders::default();
        let mut brought_back = BTreeSet::new();
        let method;
        match request {
            Request::Round {
                commit: c,
                fetched_at,
                later,
            } => {
                method = ROUND;
                left_alone.clone_from(later);
                let mut keys: BTreeSet<EntryKey> = approved.keys().cloned().collect();
                keys.extend(desired.keys().chain(unreadable.keys()).cloned());
                for k in keys.difference(later) {
                    // A broken baseline leaves the approved entries readable but
                    // deliberately excludes the landing from this round's render.
                    // Keep its existing decisions, never propose deleting the lot.
                    if broken.contains(&k.target) || abandoned.contains(&k.target) {
                        continue;
                    }
                    let a = approved.get(k);
                    let d = desired.get(k);
                    // The one thing of a landing left to the person that a round may not pass over: a
                    // connection the agent still runs that would load other code.
                    let refused = stand.refused.contains(k) && !moved(&k.target);
                    if !stand.asks(k) && (refused || by_hand.contains(&k.target)) {
                        continue;
                    }
                    let va = a.map(Versioned::version).transpose()?;
                    if let Some(why) = unopened.get(&k.target) {
                        // What arrived for this landing cannot be read here, so its effect is
                        // unknown: the approved version stays and nothing can accept it. A
                        // key that is only locked for now, with nothing new, freezes nothing.
                        let known = l.applied.as_deref() == Some(c.as_str()) && l.held(k).is_none();
                        if known && !stand.asks(k) {
                            continue;
                        }
                        let mut ce = Effects::none();
                        ce.push(EffectKind::Unknown, None, why.clone());
                        tiers.add(
                            k,
                            Reason::Effect {
                                kind: EffectKind::Unknown,
                            },
                        );
                        content.insert(k.clone(), ce);
                        let candidate = digest_json(&("unopened", c, k))?;
                        changed.insert(k.clone(), (va, Some(candidate), None));
                        continue;
                    }
                    if let Some((why, version)) = unreadable.get(k) {
                        let mut ce = Effects::none();
                        ce.push(EffectKind::Unknown, None, why.clone());
                        tiers.add(k, Reason::Unreadable);
                        content.insert(k.clone(), ce);
                        let candidate = digest_json(&("unreadable", version))?;
                        changed.insert(k.clone(), (va, Some(candidate), None));
                        continue;
                    }
                    let vd = self.offered(a, d)?;
                    // The same version at another directory still has files to write and remove.
                    let moves = moved(&k.target);
                    if va == vd && !moves {
                        continue;
                    }
                    if let Some(pin) = l.pin(k) {
                        let same = pin.undone == vd
                            || (pin.undone.is_some()
                                && d.map(Versioned::version).transpose()? == pin.undone);
                        // With the others when somebody of them has to be asked.
                        if same && !stand.asks(k) {
                            continue;
                        }
                        tiers.add(k, Reason::Pinned);
                    }
                    match identity(&k.target)? {
                        Some(true) => {}
                        _ => {
                            tiers.add(k, Reason::Layout);
                        }
                    }
                    if let Some(stopped) = stopped.get(&k.target) {
                        tiers.add(k, stopped.reason.clone());
                    }
                    if self.mode == AutoApply::Off {
                        tiers.add(k, Reason::Off);
                    }
                    let mut ce = self.content_effects(k, a, d)?;
                    if moves {
                        ce.0.push(elsewhere(k));
                    }
                    if unbound.contains(k) {
                        ce.push(
                            EffectKind::Unknown,
                            None,
                            "${skill_dir:} 写的技能不存在，或者它的 SKILL.md 读不了",
                        );
                    }
                    for e in &ce.0 {
                        tiers.add(k, Reason::Effect { kind: e.kind });
                    }
                    if let Some(Item::Mcp(m)) = d.map(|v| &v.item) {
                        for secret in fx::secret_ids(&m.fields) {
                            if !self.hooks.granted(self.lock, &k.target, &k.id, &secret)? {
                                tiers.add(k, Reason::NotGranted);
                            }
                        }
                    }
                    // Nothing can be told about its files for the same reason, which is said.
                    let told = |r: &&Reason| {
                        !stopped.contains_key(&k.target) || !matches!(r, Reason::Effect { .. })
                    };
                    if let Some(reason) = hand.keys.get(k).filter(told) {
                        tiers.add(k, reason.clone());
                        if reason == &Reason::HandEdit {
                            tiers.add(k, Reason::DoubleEdit);
                        }
                    }
                    content.insert(k.clone(), ce);
                    changed.insert(k.clone(), (va, vd, d.cloned()));
                }
                let logical: BTreeSet<String> = changed.keys().map(EntryKey::logical).collect();
                offline = match (&status.summary, fetched_at) {
                    (Some(s), _) => Some(Summary {
                        entries: logical.iter().cloned().collect(),
                        commit: c.clone(),
                        ..s.clone()
                    }),
                    (None, Some(at)) => Summary::check(status.last_remote_check, *at, logical, c)
                        .filter(|candidate| {
                            !status.acknowledged.as_ref().is_some_and(|seen| {
                                candidate.offline < crate::v2::effective::status::OFFLINE_SECS
                                    && seen.commit == candidate.commit
                                    && seen.entries == candidate.entries
                            })
                        }),
                    (None, None) => None,
                };
                if offline.is_some() {
                    for k in changed.keys() {
                        tiers.add(k, Reason::Summary);
                    }
                }
            }
            Request::Decide { keys } => {
                method = "sync.decide";
                asked.takes = true;
                asked.declined.retain(|k| !keys.contains(k));
                let (all, whole) = Together::new(self.host, &l, &pairs, &owned)?.of(keys);
                // The others go no further without one that loads the same code: it is said which.
                let named = |k: &EntryKey, e: crate::Error| {
                    let mut details = e.details.clone().unwrap_or_else(|| serde_json::json!({}));
                    details["item"] = serde_json::json!(k.to_string());
                    if stand.asks(k) {
                        let said = |name: &str| details[name].as_str().map(str::to_owned);
                        // Some reasons are words for programs.
                        let reason = said("reason").filter(|reason| !reason.is_ascii());
                        let why = match (said("what"), said("next")) {
                            (Some(what), Some(next)) => format!("{what}。{next}"),
                            _ => reason.unwrap_or_else(|| e.message.clone()),
                        };
                        details["holding"] = serde_json::json!([Holding::item(k, why)]);
                    }
                    e.details(details)
                };
                for id in &whole {
                    let group = BTreeSet::from([*id]);
                    let ready = self.ready(&group, &l, &pairs, &absent, &stopped);
                    ready.map_err(|e| {
                        let its = |k: &&EntryKey| &k.target == id;
                        let mut its = all.iter().filter(its);
                        let first = its.clone().find(|k| stand.asks(k)).or_else(|| its.next());
                        first.map_or(e.clone(), |k| named(k, e))
                    })?;
                }
                // Where this machine has no version of the text, accepting writes all of it.
                let anew = |id: &str| {
                    let named = whole.contains(id) || all.iter().any(|k| k.target == id);
                    let first = moved(id) || !l.landings.contains_key(id);
                    named && first && !by_hand.contains(id)
                };
                let mut texts = unread.iter().filter(|(u, _)| u.slot == Slot::Always);
                if let Some((u, (why, _))) = texts.find(|(u, _)| anew(&u.target)) {
                    return Err(Code::Blocked.err(lacking(why)).details(
                        serde_json::json!({ "target": u.target, "item": u.to_string() }),
                    ));
                }
                // Nobody can say what an agent has of the ones whose file is not there. One of a
                // landing that is in the layout no more may leave all the same.
                let away = self.away(
                    &l,
                    &owned,
                    (all.iter())
                        .filter(|k| hand.keys.contains_key(k) || stand.asks(k) && !leaves(k)),
                )?;
                if !away.is_empty() {
                    let e = self.without(&away, false);
                    let mut keys = away.iter().flat_map(|a| &a.keys);
                    let goes = keys.find_map(|k| pairs.iter().find(|(_, t)| t.id == k.target));
                    return Err(match goes {
                        Some((i, t)) => l.emptied(self.host, &owned, (&t.id, i), e),
                        None => e,
                    });
                }
                // A released value may still be in what the person edited where `k` is written.
                let now = pairs.iter().chain(&approved_rendered);
                let readers = grants::Readers::new(self.host, now.map(|(i, t)| (&t.id, i)));
                let released = self.released(&l);
                let read = |path: &Path| verify::read_node(self.lock.guard(), path);
                let unsure = |k: &EntryKey| {
                    let here = |path: &Path, f: &Fragment| {
                        grants::connection(f).as_ref() == Some(&k.id)
                            && readers.of(path, Some(f)).contains(&k.target)
                    };
                    let unsure = match k.slot {
                        Slot::Mcp => released.unsure(&owned, &read, here),
                        _ => None,
                    };
                    let item = serde_json::json!({ "item": k.to_string() });
                    unsure.map(|unsure| unsure.refuses(item))
                };
                let mut accept = |k: &EntryKey| -> Result<()> {
                    let h = l
                        .held(k)
                        .ok_or_else(|| Code::NotFound.err("这一条没有在等决定"))?;
                    let runs = (approved.get(k))
                        .is_some_and(|a| a.reads(self.worktree, self.home()).is_some());
                    let left = given_back.contains(&k.target) || written_back.contains(&k.target);
                    if !(runs && left) {
                        standing(&k.target).check(&k.target)?;
                    }
                    if let Some(stopped) = stopped.get(&k.target) {
                        return Err(self.host.refusal(stopped));
                    }
                    if h.reasons.iter().any(Reason::of_the_agent) {
                        return Err(Code::Blocked
                            .err("这个 agent 的版本现在认得出了，没有做任何改动")
                            .details(serde_json::json!({
                                "target": k.target,
                                "next": "再同步一次（sync.run）：不用问你的会自动写入，要问你的再来决定。",
                            })));
                    }
                    // Which one it is: not always the entry that was chosen.
                    let which = || serde_json::json!({ "item": k.to_string() });
                    if let Some((why, _)) = unreadable.get(k) {
                        return Err(Code::Blocked.err(why.clone()).details(which()));
                    }
                    if let Some(e) = hand.obstacles.get(k) {
                        return Err(e.clone());
                    }
                    if h.class == Class::Pause || hand.keys.contains_key(k) {
                        if let Some(e) = unsure(k) {
                            return Err(e);
                        }
                    }
                    if h.class == Class::Pause {
                        let unknown = |e: &&Effect| e.kind == EffectKind::Unknown;
                        let effects = redacted(&h.effects);
                        let why = effects.0.iter().find(unknown).map(|e| e.detail.as_str());
                        let unread = matches!(hand.keys.get(k), Some(Reason::Effect { .. }));
                        let why = why.or(unread.then_some(UNREAD));
                        let mut details = which();
                        details["reason"] =
                            serde_json::json!(why.unwrap_or("这次改动的影响还不清楚，先不写入"));
                        return Err(Code::Blocked.err(UNDETERMINED).details(details));
                    }
                    if let Some(why) = unopened.get(&k.target) {
                        return Err(Code::Blocked.err(why.clone()));
                    }
                    match hand.keys.get(k) {
                        Some(Reason::Effect { .. }) => {
                            return Err(Code::Blocked.err(
                                "这台电脑现在没法判断这一条（agent 不在，或者认不出版本），先保持原样",
                            )
                            .details(serde_json::json!({ "item": k.to_string(), "reason": UNREAD })))
                        }
                        Some(_) => {
                            let e = Code::ExternalChange
                                .err("agent 的文件被手工改过，先处理那处手改，再接受")
                                .details(serde_json::json!({
                                    "reason": self.edited(),
                                    "next": "先换回批准的那份（local.reclaim 的 restore），再来接受；手改会被换掉，想留着先自己另存一份",
                                }));
                            let goes = pairs.iter().find(|(_, t)| t.id == k.target);
                            return Err(match goes {
                                Some((i, t)) => l.emptied(self.host, &owned, (&t.id, i), e),
                                None => e,
                            });
                        }
                        None => {}
                    }
                    let a = approved.get(k);
                    let d = desired.get(k);
                    let target = d.cloned();
                    let va = a.map(Versioned::version).transpose()?;
                    let vd = self.offered(a, d)?;
                    let mut ce = self.content_effects(k, a, d)?;
                    if moved(&k.target) {
                        ce.0.push(elsewhere(k));
                    }
                    if unbound.contains(k) {
                        return Err(Code::Blocked
                            .err("${skill_dir:} 指的技能不存在，先停在这里")
                            .details(which()));
                    }
                    if let Some(Item::Mcp(m)) = d.map(|v| &v.item) {
                        for secret in fx::secret_ids(&m.fields) {
                            if !self.hooks.granted(self.lock, &k.target, &k.id, &secret)? {
                                ce.0.push(Effect {
                                    kind: EffectKind::SecretDestination,
                                    path: None,
                                    entry: Some(k.id.clone()),
                                    detail: "这台电脑还没允许这条连接用密钥，允许前先不写入连接"
                                        .into(),
                                });
                            }
                        }
                    }
                    for r in &h.reasons {
                        tiers.add(k, r.clone());
                    }
                    content.insert(k.clone(), ce);
                    pins_removed.insert(k.clone());
                    changed.insert(k.clone(), (va, vd, target));
                    Ok(())
                };
                // Which one it is: not always the entry that was chosen.
                for k in &all {
                    accept(k).map_err(|e| named(k, e))?;
                }
            }
            Request::Undo { record, repository } => {
                method = "sync.undo_apply";
                let r = l
                    .record(record)
                    .ok_or_else(|| Code::NotFound.err("找不到这次写入的记录"))?;
                r.check_time(self.now, &confidential)?;
                if r.kind == RecordKind::Undo {
                    return Err(Code::Blocked.err("撤回不能再撤回。要恢复就把这一条重新写入一次"));
                }
                if r.undo.is_some() {
                    return Err(Code::AlreadyExists.err("这次写入已经撤回过了"));
                }
                let r = &r.read(self.lock.paths())?;
                for change in &r.changes {
                    l.available(&change.key.target)?;
                    standing(&change.key.target).check(&change.key.target)?;
                }
                // What goes with it is back with its file. A landing whose directory is not there
                // waits as a whole, below.
                let mut away = self.away(&l, &owned, r.changes.iter().map(|c| &c.key))?;
                away.retain(|a| !a.directory);
                if !away.is_empty() {
                    return Err(self.without(&away, true));
                }
                // Taking back is the person's way out, so it does not wait for a version: it is
                // written for the one on record, the last one Continuo wrote for.
                let landings = r.changes.iter().map(|c| l.landings.get(&c.key.target));
                let mut unwritable = landings
                    .flatten()
                    .filter(|a| self.host.stopped(&a.instance).is_some());
                if let Some(s) = unwritable.find_map(|a| self.hooks.stopped(&a.instance)) {
                    return Err(self.host.refusal(&s));
                }
                if *repository {
                    if status.source.is_some()
                        || !self.staging.source_drafts(self.worktree)?.is_empty()
                    {
                        return Err(Code::Blocked.err(
                            "知识库里还有没处理的改动或冲突，先处理完，再撤回知识库里的提交",
                        ));
                    }
                    inverse = Some(self.staging.inverse(r, super::merge::merge3)?);
                }
                undo_of = Some(r.id.clone());
                asked.back = self.behind(r, &approved_rendered)?;
                returning = r.left.clone();
                earlier = r.order.clone();
                // It was written here until this very change took it off the machine. Having it
                // back is a new start, so the person is asked like for a first apply.
                brought_back = (returning.iter().map(|b| b.target.id.clone()))
                    .filter(|id| !l.landings.contains_key(id))
                    .collect();
                for ch in &r.changes {
                    let current = approved.get(&ch.key);
                    // The code of a connection is no part of its version.
                    if let (Some(current), Some(to)) = (current, &ch.to_commit) {
                        let other = |reads| self.code_changed(&reads, to, &current.commit);
                        if reads(current).is_some_and(|reads| other(reads).unwrap_or(true)) {
                            let why = "它后来又接受了新的代码，先撤回那一次";
                            let holding = [Holding::item(&ch.key, why)];
                            return Err(cannot_move(&holding, &ch.key, true));
                        }
                    }
                    let vc = current.map(Versioned::version).transpose()?;
                    let reverted =
                        reverted(current, &vc, ch, !r.replaced.is_empty()).map_err(|e| {
                            e.details(serde_json::json!({ "items": [ch.key.to_string()] }))
                        })?;
                    let vr = reverted.as_ref().map(Versioned::version).transpose()?;
                    let mut ce = self.content_effects(&ch.key, current, reverted.as_ref())?;
                    if brought_back.contains(&ch.key.target) {
                        ce.push(
                            EffectKind::LayoutChange,
                            None,
                            format!(
                                "配置 {} 会回到这台电脑上，以后知识库里的文字改动又会自动写进去",
                                ch.key.target
                            ),
                        );
                    }
                    content.insert(ch.key.clone(), ce);
                    // With the text as it was, the order is what is undone.
                    let turned = earlier.get(&ch.key.target).filter(|_| vc == vr);
                    let undone = match turned {
                        Some(turned) => turned.candidate.clone(),
                        None => self.offered(reverted.as_ref(), current)?,
                    };
                    let code = match &reverted {
                        Some(v) => self.refused_with(&stand, v, current, library)?,
                        None => None,
                    };
                    undo_pins.push(Pin {
                        key: ch.key.clone(),
                        undone,
                        code,
                        record: String::new(),
                        at: self.now,
                    });
                    changed.insert(ch.key.clone(), (vc, vr, reverted));
                }
            }
        }

        // What stays at an earlier version once this is applied.
        let pins: BTreeSet<EntryKey> = (l.pins.iter())
            .filter(|p| !pins_removed.contains(&p.key))
            .chain(&undo_pins)
            .map(|p| p.key.clone())
            .collect();

        // No round writes `path` for any of its `readers`, and the agents that may still read it
        // can be told.
        let idle = |path: &Path, recorded: &[Fragment]| {
            let region = (path.to_path_buf(), None);
            let place = behind.iter().find(|b| b.regions.contains(&region));
            let readers = || recorded.iter().flat_map(|f| &f.readers);
            let managed = recorded.iter().any(|f| f.sha256.is_some());
            let mut rest = readers().map(|id| by_hand.contains(id) || !l.landings.contains_key(id));
            let mut agents = (place.iter().map(|b| &b.place))
                .chain(readers().filter_map(|id| l.landings.get(id)));
            (place.is_some() || !managed || rest.all(|rests| rests))
                && agents.all(|landing| self.hooks.judged(landing))
        };
        // Render the mixed state until no new entry is frozen, then check the worktree.
        let mut holding = Vec::new();
        // Looked for when they may read what changes, once: nothing is written while this runs.
        let mut onlookers: Option<Vec<Onlooker>> = None;
        let checkout = physical_path(self.worktree);
        let look = |known: &mut Option<Vec<Onlooker>>| -> Result<()> {
            if known.is_none() {
                let at = commit.as_deref().or(l.applied.as_deref());
                *known = Some(self.hooks.onlookers(at, &l, &owned)?);
            }
            Ok(())
        };
        // Of the entries of landings that are written, those with a file somebody reads from the
        // checkout who would have other code there, not confirmed yet, or taken back. A landing
        // an old tool writes to only waits: what was not confirmed for it still is not.
        let ours = |all: &Entries| -> Entries {
            let all = all
                .iter()
                .filter(|(k, _)| !by_hand.contains(&k.target) || written_back.contains(&k.target));
            all.map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        let read_there = |known: &mut Option<Vec<Onlooker>>,
                          then: &Entries,
                          there: &Entries,
                          files: &BTreeSet<String>,
                          to: &str|
         -> Result<Vec<Reader>> {
            let files = self.unconfirmed((&ours(then), &ours(there)), files, to)?;
            if files.is_empty() {
                return Ok(Vec::new());
            }
            look(known)?;
            let known = known.as_deref().unwrap_or_default();
            Ok(Self::read_there(&files, known, &checkout))
        };
        let undo = matches!(request, Request::Undo { .. });
        let mut wanted = approved.clone();
        if undo {
            follow(&mut wanted, changed.iter().map(|(k, (_, _, v))| (k, v)));
        }
        let mut readers: Vec<Reader> = Vec::new();
        if let Some(h) = &head {
            if let Some(c) = commit.as_ref().filter(|c| *c != h) {
                let files = self.staging.changed(h, c)?;
                readers = read_there(&mut onlookers, &approved, &desired, &files, c)?;
            } else if undo {
                let mut files = BTreeSet::new();
                for v in changed.keys().filter_map(|k| wanted.get(k)) {
                    if v.item.file().is_some() {
                        files.extend(self.staging.changed(&v.commit, h)?);
                    }
                }
                readers = read_there(&mut onlookers, &wanted, &Entries::new(), &files, h)?;
            }
        }
        // What becomes of these entries, they decide for the checkout as well.
        let decides: BTreeSet<EntryKey> = (readers.iter().flat_map(|r| r.keys.iter().cloned()))
            .filter(|k| !undo || changed.contains_key(k))
            .collect();
        let back = decides.iter().filter(|_| undo).cloned().collect();
        let mut ways = self.ways(&commit, &head, &wanted, &back, undo, &mut holding)?;
        // Unknown links may still read the last approved checkout.
        if !broken.is_empty() {
            ways.clear();
        }
        // The orders a decision accepts, with the ones they replace. Any other stays out of it.
        let mut turned: BTreeMap<String, Turned> = BTreeMap::new();
        let mut stay = BTreeSet::new();
        if let Request::Decide { .. } = request {
            for (tid, landing) in &l.landings {
                let chosen = |h: &&Held| &h.key.target == tid && changed.contains_key(&h.key);
                let mut chosen = l.held.iter().filter(chosen);
                let order = |h: &&Held| h.reasons.contains(&Reason::Order);
                if let Some(h) = chosen.clone().find(order) {
                    let of = Turned {
                        before: order::notes(&landing.target),
                        candidate: h.candidate.clone(),
                    };
                    turned.insert(tid.clone(), of);
                } else if !chosen.any(layout) {
                    stay.insert(tid.clone());
                }
            }
        }
        let mut unserved = BTreeSet::new();
        let held_by_tiers = |tiers: &Tiers, k: &EntryKey| -> bool {
            matches!(request, Request::Round { .. }) && tiers.held(k)
        };
        let mut looked = false;
        let ahead = |w: &Option<String>, k: &EntryKey| match request {
            Request::Round { .. } if decides.contains(k) => Ahead::Then,
            Request::Round { .. } if *w != commit => Ahead::Soon,
            Request::Round { .. } => Ahead::Reads,
            _ if *w != head => Ahead::Then,
            Request::Decide { .. } if *w == commit => Ahead::Reads,
            _ => Ahead::Stays,
        };
        let agent_of = |id: &str| {
            let now = pairs.iter().find(|(_, t)| t.id == id).map(|(i, _)| i);
            let known = now.or_else(|| Some(&l.landings.get(id)?.instance));
            known.map(|i| i.agent.clone())
        };
        // What a try with the checkout at one place found is no matter when it goes to another.
        let before = (tiers.clone(), content.clone(), changed.clone());
        let (served, rendered, moving, mut derived, beside, copies, w, then) = loop {
            let w = ways.pop_front().unwrap_or_else(|| head.clone());
            let advance = !ways.is_empty();
            (tiers, content, changed) = before.clone();
            orders.0.clear();
            let at_w = match (&w, &commit) {
                (Some(w), Some(c)) if w == c => {
                    let mut at_w = desired.clone();
                    at_w.extend(self.unopened_at(w, &unopened, &approved)?);
                    at_w
                }
                (Some(w), _) => {
                    let mut ignore = BTreeSet::new();
                    let pairs = self.hooks.landings(w)?;
                    let mut at_w = self.desired(&pairs, w, &mut ignore, &unreadable, &approved)?;
                    at_w.extend(self.unopened_at(w, &self.hooks.unopened(w)?, &approved)?);
                    at_w
                }
                (None, _) => Entries::new(),
            };
            let mut rounds = 0;
            let result = loop {
                rounds += 1;
                let moving: BTreeMap<EntryKey, Option<Versioned>> = changed
                    .iter()
                    .filter(|(k, _)| !held_by_tiers(&tiers, k))
                    .map(|(k, (_, _, t))| (k.clone(), t.clone()))
                    .collect();
                let stays =
                    |t: &str| stay.contains(t) || orders.0.contains_key(t) || by_hand.contains(t);
                let next = self.next_targets(
                    &l, &pairs, &returning, &approved, &moving, &by_hand, stays, &earlier,
                );
                let mut copies = BTreeMap::new();
                let mut unservable = BTreeSet::new();
                let served = self.serve(next, &at_w, &by_hand, &mut copies, &mut unservable)?;
                // An entry that moves but cannot be served is frozen (paused); an approved
                // reader that cannot be redirected keeps the worktree where it is.
                let mut added = false;
                let mut stay = false;
                for k in &unservable {
                    match (moving.contains_key(k), request) {
                        (true, Request::Round { .. }) => added |= tiers.add(k, Reason::Unisolated),
                        (false, _) if advance => {
                            stay = true;
                            holding.push(Holding::item(k, "它批准过的那份副本现在拿不到"));
                        }
                        _ => {
                            return Err(Code::Blocked.err("取不到已经确认过的那份内容，什么都没写"))
                        }
                    }
                }
                if stay {
                    break None;
                }
                if added {
                    continue;
                }
                if write {
                    self.write_copies(copies.values().cloned().collect())?;
                }
                let moving_keys: BTreeSet<EntryKey> = moving.keys().cloned().collect();
                let waits = |k: &EntryKey| -> Result<bool> {
                    let version = |e: &Entries| e.get(k).map(Versioned::version).transpose();
                    // What cannot be read stays as it is, and converged as it is.
                    let stays = moving.contains_key(k) || unreadable.contains_key(k);
                    Ok(!stays && version(&approved)? != version(&desired)?)
                };
                let mut regions = hand.regions.clone();
                for (region, keys) in &hand.converged {
                    for k in keys {
                        if waits(k)? {
                            regions.insert(region.clone());
                        }
                    }
                }
                let mut rendered = self.render(
                    &served,
                    &approved_rendered,
                    &regions,
                    &owned,
                    &l,
                    &moving_keys,
                    &confidential,
                    &absent,
                    &pins,
                    &stuck,
                    &by_hand,
                    (!write).then_some(&copies),
                    &asked,
                )?;
                forgotten.record(&mut rendered.native, &owned);
                let claimed = rendered.owned.clone();
                let owned = claimed.as_ref().unwrap_or(&owned);
                // A landing with a place that cannot be read or written now waits as a whole.
                // Whoever has the same place does too, and nobody else.
                let agent = |id: &str| {
                    let its = served.iter().find(|s| s.id == id);
                    its.map_or("", |s| s.instance.agent.as_str())
                };
                let mut barred = rendered.barred.clone();
                let mut unwritable = None;
                let mut again = false;
                for (change, o) in self.host.unwritable(&rendered.native) {
                    for id in read_by(change, &owned) {
                        let known = stuck.entry(id.clone()).or_default();
                        if !known.contains(&o) {
                            known.push(o.clone());
                            again = true;
                        }
                        barred.entry(id.clone()).or_insert_with(|| o.clone());
                        unwritable = Some((id, o.clone()));
                    }
                }
                for k in &moving_keys {
                    let Some(o) = barred.get(&k.target) else {
                        continue;
                    };
                    let Request::Round { .. } = request else {
                        return Err(self.host.barred(&k.target, agent(&k.target), o));
                    };
                    let kind = EffectKind::Unknown;
                    if tiers.add(k, Reason::Effect { kind }) {
                        let effects = content.entry(k.clone()).or_default();
                        effects.push(kind, None, self.host.words(o));
                        again = true;
                    }
                }
                if again {
                    continue;
                }
                // Not something a landing can go without, like a secret to take out of a file.
                if let Some((id, o)) = unwritable {
                    return Err(self.host.barred(&id, agent(&id), &o));
                }
                let mut derived = Self::derived(
                    &rendered.native,
                    owned,
                    &rendered.adapter,
                    &rendered.served,
                    &moving_keys,
                );
                if !matches!(request, Request::Round { .. }) {
                    let undo = matches!(request, Request::Undo { .. });
                    let (native, kept_out) = (&rendered.native, &rendered.kept_out);
                    let gone = self.gone(owned, native, kept_out, &moving_keys, undo, agent)?;
                    if !gone.is_empty() {
                        return Err(self.without(&gone, undo));
                    }
                }
                let beside = match moving_keys.is_empty() || rendered.native.changes.is_empty() {
                    true => BTreeMap::new(),
                    // Working out what they read takes a walk through their folders.
                    false => {
                        look(&mut onlookers)?;
                        looked = true;
                        noticed(
                            &rendered.native,
                            owned,
                            &moving_keys,
                            &agent_of,
                            onlookers.as_deref().unwrap_or_default(),
                            (&checkout, &|k| ahead(&w, k)),
                        )
                    }
                };
                let news = |list: &[Noticed]| -> Vec<Effect> {
                    let new = list.iter().filter(|n| n.asks(&l.told));
                    new.map(|n| n.effect.clone()).collect()
                };
                if let Request::Round { .. } = request {
                    let mut added = false;
                    for (k, list) in &beside {
                        for e in news(list) {
                            added |= tiers.add(k, Reason::Effect { kind: e.kind });
                            // Who it is, for the list of what waits.
                            let said = content.entry(k.clone()).or_default();
                            if !said.0.contains(&e) {
                                said.0.push(e);
                            }
                        }
                    }
                    for (tid, kind, id) in &rendered.dropped {
                        for k in keys_for(tid, *kind, id, |k| moving_keys.contains(k)) {
                            added |= tiers.add(&k, Reason::HandEdit);
                        }
                    }
                    for tid in rendered.left.iter().flat_map(|left| &left.strangers) {
                        for k in moving_keys.iter().filter(|k| &k.target == tid) {
                            added |= tiers.add(k, Reason::HandEdit);
                        }
                    }
                    for (tid, own) in &rendered.own {
                        for src in &own.sources {
                            for k in keys_for(tid, src.kind, &src.id, &known) {
                                if !changed.contains_key(&k) {
                                    // Written before, or left to the agent by the person: that
                                    // is not asked again until there is something new.
                                    if left_alone.contains(&k)
                                        || l.pin(&k).is_some()
                                        || !approved.contains_key(&k)
                                    {
                                        continue;
                                    }
                                    let version = |e: &Entries| -> Result<Option<String>> {
                                        e.get(&k).map(Versioned::version).transpose()
                                    };
                                    let to = desired.get(&k).or(approved.get(&k)).cloned();
                                    let now = (version(&approved)?, version(&desired)?, to);
                                    changed.insert(k.clone(), now);
                                }
                                let why = own.reason();
                                if tiers.add(&k, why) {
                                    let said = content.entry(k.clone()).or_default();
                                    said.0.push(own.effect(&src.id));
                                    added |= true;
                                }
                            }
                        }
                    }
                    for tid in &rendered.blocked {
                        for k in moving_keys.iter().filter(|k| &k.target == tid) {
                            added |= tiers.add(
                                k,
                                Reason::Effect {
                                    kind: EffectKind::Unknown,
                                },
                            );
                        }
                    }
                    for conflict in &rendered.conflicts {
                        let (targets, reason) = match conflict {
                            PlanConflict::BlockedPlan { target, .. } => (
                                vec![target.clone()],
                                Reason::Effect {
                                    kind: EffectKind::Unknown,
                                },
                            ),
                            PlanConflict::InstallMode { targets, .. }
                            | PlanConflict::Content { targets, .. }
                            | PlanConflict::NodeKind { targets, .. }
                            | PlanConflict::UnownedRemoval { targets, .. } => {
                                (targets.clone(), Reason::Shared)
                            }
                        };
                        let hit: Vec<&EntryKey> = moving_keys
                            .iter()
                            .filter(|k| targets.contains(&k.target))
                            .collect();
                        if hit.is_empty() {
                            return Err(Code::Blocked
                                .err("按已经确认过的内容排不出写法，什么都没写")
                                .details(serde_json::json!({ "conflicts": rendered.conflicts })));
                        }
                        // Whoever has the same place as a landing that waits, waits with it.
                        let waits = targets.iter().find_map(|t| {
                            let why = match rendered.barred.get(t) {
                                Some(o) => self.host.words(o),
                                None => unopened.get(t)?.clone(),
                            };
                            Some((t, format!("和 {t} 共用同一个位置，它现在暂停写入：{why}")))
                        });
                        for k in hit {
                            let Some((with, why)) = &waits else {
                                added |= tiers.add(k, reason.clone());
                                continue;
                            };
                            waits_with.insert(k.clone(), (*with).clone());
                            let kind = EffectKind::Unknown;
                            if tiers.add(k, Reason::Effect { kind }) {
                                let effects = content.entry(k.clone()).or_default();
                                effects.push(kind, None, why.clone());
                                added = true;
                            }
                        }
                    }
                    for (k, effects) in &derived {
                        for e in &effects.0 {
                            added |= tiers.add(k, Reason::Effect { kind: e.kind });
                        }
                    }
                    if !added {
                        let next: Vec<_> =
                            served.iter().map(|s| (s.id.as_str(), &s.logical)).collect();
                        added = orders.hold(
                            &super::standing(&rendered.native, &owned),
                            &l,
                            &next,
                            &moving_keys,
                            &confidential,
                            &mut tiers,
                            &mut content,
                        );
                    }
                    if added && rounds < 16 {
                        continue;
                    }
                } else if let Some((_, own)) = rendered.own.iter().find(|(tid, own)| {
                    let moves = |src: &FragmentSource| {
                        !keys_for(tid, src.kind, &src.id, |k| moving_keys.contains(k)).is_empty()
                    };
                    own.sources.iter().any(moves)
                }) {
                    return Err(own.refusal());
                } else if let Some(left) = rendered.left.iter().find(|left| {
                    let moves = |(t, kind, id): &(String, EntryKind, String)| {
                        !keys_for(t, *kind, id, |k| moving_keys.contains(k)).is_empty()
                    };
                    let arrives = |k: &EntryKey| left.strangers.contains(&k.target);
                    moving_keys.iter().any(arrives) || left.holds.iter().any(moves)
                }) {
                    return Err(left.error.clone());
                } else if !rendered.conflicts.is_empty() {
                    let mut said = "几份配置对同一个位置的要求不一样，什么都没写".to_owned();
                    let mut details = serde_json::json!({ "conflicts": rendered.conflicts });
                    if let Request::Decide { .. } = request {
                        let listed = |t: &str| pairs.iter().any(|(_, r)| r.id == t);
                        let known = |t: &str| listed(t) || !absent.contains_key(t);
                        let others = others(&rendered.conflicts, owned, &l, &moving, |k| {
                            match l.held(k) {
                                Some(_) if known(&k.target) => Some(desired.get(k)),
                                Some(_) => None,
                                None => Some(approved.get(k)),
                            }
                        });
                        if !others.is_empty() {
                            let mut next = "这几份配置用同一个位置，想放的内容却不一样：给它们同一个版本、同一种装法，或者先决定它们各自在等的改动".to_owned();
                            // Whoever said no is named, and how to take that back.
                            let kept = others.iter().filter(|o| o["state"] == "kept");
                            let kept: Vec<_> = kept.filter_map(|o| o["item"].as_str()).collect();
                            if !kept.is_empty() {
                                let back = follow_again(&kept);
                                let kept = kept.join("、");
                                said = format!("你在这台电脑上选过不要 {kept} 的改动，它和这一项用同一个位置，只能一起换。什么都没写");
                                next = format!(
                                    "先让 {kept} 重新跟着更新，同步一次，再接受这一项。{back}"
                                );
                            }
                            details["others"] = serde_json::json!(others);
                            details["next"] = next.into();
                        }
                    }
                    return Err(Code::Blocked.err(said).details(details));
                } else if !rendered.dropped.is_empty()
                    && rendered.dropped.iter().any(|(t, kind, id)| {
                        !keys_for(t, *kind, id, |k| moving_keys.contains(k)).is_empty()
                    })
                {
                    let details = serde_json::json!({ "next": transforms::BY_RECLAIM });
                    // A released value may still be in what the person edited.
                    let moves = |_: &Path, f: &Fragment| {
                        let server = grants::connection(f);
                        let mut keys = moving_keys.iter().filter(|k| k.slot == Slot::Mcp);
                        server.is_some_and(|server| keys.any(|k| k.id == server))
                    };
                    let released = self.released(&l);
                    let read = |path: &Path| verify::read_node(self.lock.guard(), path);
                    return Err(match released.unsure(&owned, &read, moves) {
                        Some(unsure) => unsure.refuses(details),
                        None => Code::ExternalChange
                            .err("agent 的文件被手工改过，先处理那处手改，再写入")
                            .details(details),
                    });
                } else if !rendered.blocked.is_empty()
                    && moving_keys
                        .iter()
                        .any(|k| rendered.blocked.contains(&k.target))
                {
                    return Err(Code::Blocked.err("这份配置的 agent 现在用不了，先停在这里"));
                } else {
                    let all = matches!(request, Request::Decide { .. });
                    for (k, list) in &beside {
                        let of = derived.entry(k.clone()).or_default();
                        // Known readers ask nothing again, nor do those that are written anyway,
                        // but where something asks, or the person decides anyway, they are named.
                        let asks = all
                            || !of.0.is_empty()
                            || content.get(k).is_some_and(|e| !e.0.is_empty());
                        of.0.extend(match asks {
                            true => list.iter().map(|n| n.effect.clone()).collect(),
                            false => news(list),
                        });
                    }
                }
                break Some((served, rendered, moving, derived, beside, copies));
            };
            let Some((served, mut rendered, moving, derived, beside, copies)) = result else {
                continue;
            };
            let mut then = approved.clone();
            follow(&mut then, &moving);
            // Those that would run other code there than they are approved with.
            let odd = match &w {
                Some(w) => self.unlike(&then, w)?,
                None => BTreeSet::new(),
            };
            let (own, others): (BTreeSet<_>, BTreeSet<_>) =
                odd.into_iter().partition(|k| moving.contains_key(k));
            if advance {
                holding.extend(Self::kept_by(&l, &others));
                let mut early = Vec::new();
                if let (Some(h), Some(c)) = (&head, &w) {
                    let files = self.staging.changed(h, c)?;
                    early = read_there(&mut onlookers, &then, &at_w, &files, c)?;
                    holding.extend(self.read_by(&l, &early));
                }
                if !own.is_empty() || !others.is_empty() || !early.is_empty() {
                    continue;
                }
                if let (Some(h), Some(c)) = (&head, &w) {
                    let copies = self.detach(h, c, &mut rendered, &owned, &idle)?;
                    if write && !copies.is_empty() {
                        self.write_copies(copies)?;
                    }
                    let kept = self.isolated(
                        h,
                        c,
                        &rendered,
                        &served,
                        &approved_rendered,
                        &by_hand,
                        &dropped,
                        &owned,
                        &mut unserved,
                    )?;
                    if !kept.is_empty() {
                        holding.extend(kept);
                        continue;
                    }
                }
            } else if let Some(first) = own.first().or(back.first()) {
                return Err(cannot_move(&holding, first, undo));
            }
            break (served, rendered, moving, derived, beside, copies, w, then);
        };
        let _ = copies;
        for wait in std::mem::take(&mut orders.0).into_values() {
            let d = desired.get(&wait.key);
            let version = d.map(Versioned::version).transpose()?;
            let candidate = Some(wait.candidate(version.as_deref())?);
            let k = wait.key;
            match l.pin(&k) {
                Some(pin) if pin.undone == candidate => continue,
                Some(_) => {
                    tiers.add(&k, Reason::Pinned);
                }
                None => {}
            }
            tiers.add(&k, Reason::Order);
            for e in &wait.effects.0 {
                tiers.add(&k, Reason::Effect { kind: e.kind });
            }
            let said = content.entry(k.clone()).or_default();
            said.extend(wait.effects);
            let base = approved.get(&k).map(Versioned::version).transpose()?;
            changed.insert(k, (base, candidate, d.cloned()));
        }
        if let Request::Round { .. } = request {
            // What waits for something else is not rendered above. Accepting it takes the place
            // as well, so that is said along with the rest.
            let waits = changed.keys().filter(|k| tiers.held(k)).cloned().collect();
            for (k, own) in self.waiting_places(&pairs, &waits, &owned, &asked.declined)? {
                if tiers.add(&k, own.reason()) {
                    let said = content.entry(k.clone()).or_default();
                    said.0.push(own.effect(&k.id));
                }
            }
        }

        if let (Request::Round { .. }, Some(c)) = (request, &commit) {
            // What waits is not kept from an agent that reads the library's folder by itself.
            let mut waiting: BTreeMap<String, Vec<(&EntryKey, bool)>> = BTreeMap::new();
            for (k, (_, _, to)) in changed.iter().filter(|(k, _)| tiers.held(k)) {
                let item = to.as_ref().or_else(|| approved.get(k)).map(|v| &v.item);
                if let Some(file) = item.and_then(Item::file) {
                    waiting.entry(file).or_default().push((k, to.is_none()));
                }
            }
            let held: BTreeSet<&EntryKey> = changed.keys().filter(|k| tiers.held(k)).collect();
            if !held.is_empty() {
                look(&mut onlookers)?;
                let known = onlookers.as_deref().unwrap_or_default();
                let there: BTreeSet<String> = self.staging.files(c)?.into_keys().collect();
                let files = waiting.keys().map(String::as_str);
                for (file, o, seen) in straight(known, &checkout, files) {
                    let below = format!("{file}/");
                    let there = there.iter().any(|p| p == file || p.starts_with(&below));
                    for (k, gone) in &waiting[file] {
                        let now = match (ahead(&w, k), gone, there) {
                            (Ahead::Reads, true, false) => Ahead::Lost,
                            (Ahead::Then, true, _) => Ahead::Then,
                            // Encrypted since: the folder has nothing they could read.
                            (_, _, false) => continue,
                            (now, _, true) => now,
                        };
                        if seen.how == How::Unsure && now != Ahead::Then {
                            continue;
                        }
                        let e = effect_straight(&agent_name(&o.agent), &seen, now);
                        let said = content.entry((*k).clone()).or_default();
                        if !said.0.contains(&e) {
                            said.0.push(e);
                        }
                    }
                }
                // Whatever it waits for: who would read it along with the landing it is for.
                for (i, t) in pairs.iter().chain(&approved_rendered) {
                    if !held.iter().any(|k| k.target == t.id) {
                        continue;
                    }
                    let Ok(rendered) = self.host.render(i, t) else {
                        continue;
                    };
                    for op in &rendered.plan.ops {
                        let along = along(op.op.path(), &i.agent, known, &checkout);
                        let its = op.sources.iter();
                        for k in
                            its.flat_map(|s| keys_for(&t.id, s.kind, &s.id, |k| held.contains(k)))
                        {
                            let said = &mut content.entry(k).or_default().0;
                            for e in &along {
                                if said.iter().all(|s| s.detail != e.detail) {
                                    said.push(e.clone());
                                }
                            }
                        }
                    }
                }
            }
        }

        // Whoever has it from the checkout, however the landings have it installed. What is taken
        // back they may keep, so that is said of text as well.
        if undo && !moving.is_empty() {
            look(&mut onlookers)?;
            for k in moving.keys() {
                let file = approved.get(k).and_then(|v| v.item.file());
                let known = onlookers.as_deref().unwrap_or_default();
                let found = straight(known, &checkout, file.as_deref());
                readers.extend(found.into_iter().map(|(_, o, seen)| Reader {
                    agent: agent_name(&o.agent),
                    seen,
                    keys: BTreeSet::from([k.clone()]),
                }));
            }
        }
        for r in &readers {
            for k in r.keys.iter().filter(|k| moving.contains_key(k)) {
                let e = effect_straight(&r.agent, &r.seen, ahead(&w, k));
                let of = &mut derived.entry(k.clone()).or_default().0;
                if !of.contains(&e) {
                    of.push(e);
                }
            }
        }

        // Effects of what moves (shown for a decide or an undo).
        let (mut said, mut rest) = (Effects::none(), Effects::none());
        for k in moving.keys() {
            said.extend(content.get(k).cloned().unwrap_or_default());
            rest.extend(derived.get(k).cloned().unwrap_or_default());
        }
        for s in super::standing(&rendered.native, &owned) {
            let mut more = s.shown(&confidential);
            let new = |e: &Effect| {
                !said
                    .0
                    .iter()
                    .any(|k| k.entry == e.entry && same_lines(k, e))
            };
            more.0.retain(new);
            said.extend(more);
        }
        let mut effects = super::joined(said, rest);
        for (path, _) in rendered.taken_back.keys() {
            effects.push(
                EffectKind::McpConnection,
                path.to_str().map(str::to_owned),
                "不再允许用密钥，文件里把密钥换回它的名字",
            );
        }
        for own in &rendered.claimed {
            if let Some(goes) = own.goes() {
                let path = own.place.0.to_str().map(str::to_owned);
                effects.push(EffectKind::Takeover, path, goes);
            }
        }
        confidential.screen(&mut effects);
        let owned = rendered.owned.as_ref().unwrap_or(&owned);

        // The next ledger.
        let mut next = l.clone();
        next.format = effective::FORMAT;
        let desired_ids: BTreeSet<&str> = pairs.iter().map(|(_, t)| t.id.as_str()).collect();
        let mut left = Vec::new();
        for s in &served {
            let empty = effective::items(&s.logical).is_empty();
            // An undo does not ask the layout: the landing stays the person's to have written,
            // and the next round lets it go when the layout did.
            let unknown = commit.is_none() && l.landings.contains_key(&s.id);
            let instance = match l.landings.get(&s.id) {
                Some(known) if stopped.contains_key(&s.id) => &known.instance,
                _ => &s.instance,
            };
            let landing = Landing {
                instance: instance.clone(),
                target: s.logical.clone(),
                commits: s.commits.clone(),
                bound: s.bound.clone(),
            };
            let wanted = desired_ids.contains(s.id.as_str()) && l.landings.contains_key(&s.id);
            if empty && !wanted && !unknown {
                if next.landings.remove(&s.id).is_some() {
                    left.push(landing);
                }
                continue;
            }
            if let Some(old) = next.landings.insert(s.id.clone(), landing) {
                if old.moved_to(instance) {
                    left.push(old.place());
                }
            }
        }
        // One nobody writes that the layout dropped goes; something is behind only when a
        // takeover was given back without it.
        next.landings.retain(|id, landing| {
            let stays = commit.is_none()
                || !by_hand.contains(id)
                || desired_ids.contains(id.as_str())
                || missing.contains(id);
            if !stays {
                left.push(landing.place());
            }
            stays
        });
        // Whoever was written here goes on being written, under the name and at the place it has
        // now; one that is only missing for the moment keeps its place. Nothing else starts one.
        let mut started: BTreeMap<String, Instance> = next
            .landings
            .iter()
            .filter(|(id, a)| l.started(id, &a.instance) || brought_back.contains(*id))
            .map(|(id, a)| (id.clone(), a.instance.clone()))
            .collect();
        for (id, at) in l.started.iter().flatten() {
            if missing.contains(id) {
                started.entry(id.clone()).or_insert_with(|| at.clone());
            }
        }
        next.started = Some(started);
        if let Some(onlookers) = onlookers.as_ref().filter(|_| looked) {
            next.told
                .retain(|told| onlookers.iter().any(|o| o.still(told)));
            next.told
                .extend(beside.values().flatten().filter_map(Noticed::tells));
        }
        let recorded = left::after(owned, &rendered.native);
        left::keep(&mut next, left.iter().cloned(), &recorded, self.host);
        // Connections that read the worktree follow it while they stay.
        if let Some(w) = &w {
            for landing in next.landings.values_mut() {
                for m in landing.target.mcp.clone() {
                    let key = effective::slot_key(Slot::Mcp, &m.id);
                    let approved_at = landing.commits.get(&key).cloned().unwrap_or_default();
                    if let Some(reads) = readers::reads(&m, self.worktree, self.home()) {
                        if !self.code_changed(&reads, &approved_at, w)? {
                            landing.commits.insert(key, w.clone());
                        }
                    }
                }
            }
        }
        // A credential's record goes with its connection, unless the credential stays behind in
        // what a person edited; then it goes once that is gone. Everybody who reads the file has
        // one, also without the connection.
        let released = self.released(&l);
        let readers = grants::Readers::live(self.host, &next);
        let read = |path: &Path| verify::read_node(self.lock.guard(), path);
        let moving_away: BTreeSet<String> = moving.keys().map(EntryKey::to_string).collect();
        next.released.retain(|key, _| {
            let here = |(target, id): (&str, &str)| {
                let mut all = recorded
                    .iter()
                    .flat_map(|(p, all)| all.iter().map(move |f| (p, f)));
                all.any(|(path, f)| {
                    f.sha256.is_some()
                        && grants::server(f) == Some(id)
                        && readers.of(path, Some(f)).contains(target)
                })
            };
            !moving_away.contains(key) && key.split_once(":mcp:").is_some_and(here)
                || released.lingers(key, &owned, &rendered.native, &read)
        });
        grants::follow(&mut next, &l, self.host);
        grants::settle(
            &mut next,
            self.host,
            self.lock.paths(),
            self.staging.env(),
            &rendered.native,
        );
        let mut moved = Vec::new();
        for (k, target) in &moving {
            let from = approved.get(k);
            let served_item = next
                .landings
                .get(&k.target)
                .and_then(|l| effective::items(&l.target).remove(&(k.slot, k.id.clone())));
            moved.push(Change {
                key: k.clone(),
                from: from.map(|v| v.item.clone()),
                to: served_item.or_else(|| target.as_ref().map(|v| v.item.clone())),
                from_commit: from.map(|v| v.commit.clone()),
                to_commit: target.as_ref().map(|v| v.commit.clone()),
                from_bound: from.map(|v| v.bound.clone()).unwrap_or_default(),
                to_bound: target.as_ref().map(|v| v.bound.clone()).unwrap_or_default(),
            });
            if let Some(Item::Mcp(m)) = target.as_ref().map(|v| &v.item).or(from.map(|v| &v.item)) {
                for s in fx::secret_ids(&m.fields) {
                    grants.insert((k.target.clone(), k.id.clone(), s));
                }
            }
        }
        // Places that cannot be read or written now. A landing that is left out is planned as it
        // was approved, so the same place may be known from both; one row says it.
        let mut places = match &commit {
            Some(c) => self.hooks.unreachable(c)?,
            None => Vec::new(),
        };
        for (id, o) in &rendered.barred {
            let path = self.host.shown(&o.at);
            if places.iter().any(|u| (&u.target, &u.path) == (id, &path)) {
                continue;
            }
            let its = served.iter().find(|s| &s.id == id);
            places.push(Unreachable {
                target: id.clone(),
                agent: its.map_or_else(String::new, |s| s.instance.agent.clone()),
                path,
                reason: o.why.clone(),
                library: false,
            });
        }
        if commit.is_some() && w != commit {
            let away = self.links_away(&approved_rendered, &by_hand, &owned)?;
            for place in &mut places {
                // A link that is still there, behind what stands in the place of its directory.
                let behind = |link: &PathBuf| {
                    let mut all = owned.get(link).into_iter().flatten();
                    all.any(|f| f.readers.contains(&place.target))
                        && link.ancestors().any(|at| self.host.shown(at) == place.path)
                };
                let then = match away.contains(&(place.target.clone(), place.path.clone())) {
                    true => "放回来",
                    false if unserved.iter().any(behind) => "处理好",
                    false => continue,
                };
                place.library = true;
                place.reason += &format!("。这里有指向知识库的技能链接，所以知识库也先停在这台电脑确认过的版本，{then}就一起继续");
            }
        }
        // Frozen entries: the first approved version stays the base, the candidate follows.
        let mut held_list = Vec::new();
        match request {
            Request::Round { commit: c, .. } => {
                for (k, (va, vd, _)) in &changed {
                    if !tiers.held(k) {
                        continue;
                    }
                    let previous = l.held(k);
                    let mut commits = previous.map(|h| h.commits.clone()).unwrap_or_default();
                    if commits.last() != Some(c) {
                        commits.push(c.clone());
                    }
                    // The ledger keeps them, and `sync.held` shows them.
                    let mut effects = content.get(k).cloned().unwrap_or_default();
                    confidential.screen(&mut effects);
                    for e in &mut effects.0 {
                        e.detail = bounded(&e.detail, DETAIL_LIMIT);
                    }
                    let reasons = tiers.reasons(k);
                    let judged = |r: &Reason| {
                        matches!(
                            r,
                            Reason::Effect { .. } | Reason::Off | Reason::Summary | Reason::Pinned
                        )
                    };
                    let paused = tiers.class(k) == Class::Pause;
                    let of = |id: &String| places.iter().find(|u| &u.target == id);
                    let place = || of(&k.target).or_else(|| of(waits_with.get(k)?));
                    held_list.push(Held {
                        key: k.clone(),
                        class: tiers.class(k),
                        only_code: matches!(tiers.class(k), Class::Confirm | Class::Ask)
                            && reasons.iter().all(judged)
                            && only_code(approved.get(k), desired.get(k)),
                        reasons,
                        base: previous.map_or_else(|| va.clone(), |h| h.base.clone()),
                        candidate: vd.clone(),
                        commits,
                        since: previous.map_or(self.now, |h| h.since),
                        effects,
                        loads: stand.asks(k),
                        unloads: stand.asks(k)
                            && (desired.get(k)).map_or(leaves(k), |v| reads(v).is_none()),
                        unreachable: paused.then(place).flatten().cloned(),
                    });
                }
                held_list.extend(
                    l.held
                        .iter()
                        .filter(|h| broken.contains(&h.key.target))
                        .cloned(),
                );
                next.held = held_list.clone();
                next.applied = Some(c.clone());
            }
            Request::Decide { .. } => {
                next.held.retain(|h| !moving.contains_key(&h.key));
                next.pins.retain(|p| !pins_removed.contains(&p.key));
                for (k, v) in &moving {
                    if let (Some(v), Some(c)) = (v, &commit) {
                        next.pins.extend(self.refused_too(&l, &stand, k, v, c)?);
                    }
                }
                held_list = next.held.clone();
            }
            Request::Undo { .. } => {
                held_list = next.held.clone();
            }
        }
        next.checkout = w.clone();
        // What the person already wrote by hand and reclaimed is not this round's to undo.
        let recorded: Vec<Change> = moved
            .iter()
            .filter(|c| !hand.reclaimed.contains(&c.key))
            .cloned()
            .collect();
        let record_id = (!recorded.is_empty()).then(|| uuid::Uuid::new_v4().to_string());
        if let Some(id) = &record_id {
            let kind = match request {
                Request::Round { .. } => RecordKind::Auto,
                Request::Decide { .. } => RecordKind::Confirmed,
                Request::Undo { .. } => RecordKind::Undo,
            };
            if let Some(undone) = &undo_of {
                if let Some(r) = next.records.iter_mut().find(|r| &r.id == undone) {
                    r.undo = Some(id.clone());
                }
                for mut pin in undo_pins {
                    pin.record = undone.clone();
                    next.pins.retain(|p| p.key != pin.key);
                    next.pins.push(pin);
                }
            }
            next.records.push(
                Record {
                    id: id.clone(),
                    kind,
                    at: self.now,
                    commit: commit.clone(),
                    changes: recorded,
                    files: rendered
                        .native
                        .effective()
                        .filter(|c| !transforms::swap::swept(c))
                        .map(|c| c.path.clone())
                        .collect(),
                    undo: undo_of.clone(),
                    left,
                    order: turned.clone(),
                    replaced: (rendered.claimed.iter())
                        .filter(|own| own.goes().is_some())
                        .map(|own| own.place.clone())
                        .collect(),
                }
                .into(),
            );
        }
        // One that is gone starts afresh if it ever comes back.
        for (id, at) in l.started.iter().flatten() {
            if !next.started(id, at) {
                next.close(id);
            }
        }
        next.expire(self.now, &confidential);
        next.prune(self.now);

        // Binding: everything the confirmation is about, without timestamps or record IDs.
        let versions = moved
            .iter()
            .map(|c| {
                Ok((
                    c.key.to_string(),
                    c.from.as_ref().map(Item::version).transpose()?,
                    c.to.as_ref().map(Item::version).transpose()?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let operations = digest_json(&(rendered.native.digest()?, &versions, &w, &inverse))?;
        let before = digest_json(&(
            node.as_ref().map(NodeState::sha256),
            &head,
            l.held
                .iter()
                .map(|h| (&h.key, &h.candidate))
                .collect::<Vec<_>>(),
        ))?;
        let target_version = match (&commit, &undo_of) {
            (Some(c), _) => c.clone(),
            (None, Some(r)) => r.clone(),
            _ => String::new(),
        };
        let scope: Vec<String> = moving.keys().map(EntryKey::to_string).collect();
        let binding =
            ConfirmationBinding::new(method, scope, before, target_version, operations.clone());
        let plan = digest_json(&(&commit, rendered.native.digest()?, &w, &versions))?;
        let (mut summary, mut details) = (Vec::new(), Vec::new());
        if undo_of.is_some() {
            summary.push("撤回一次写入，回到写入前的版本".to_owned());
        }
        if let Some(changes) = &inverse {
            effects.push(
                EffectKind::RepositoryRevert,
                None,
                "知识库里会多一个还原的提交，下次同步推送出去",
            );
            summary.push("知识库里的这些文件也一起还原，其余改动保留：".to_owned());
            summary.extend(changes.paths().map(str::to_owned));
            details.push(format!(
                "从这个提交还原 {}",
                changes.parent.as_deref().unwrap_or_default()
            ));
        }
        (rendered.native.changes.iter()).try_for_each(check_permissions)?;
        if let Request::Decide { keys } = request {
            let landings: BTreeSet<&str> = moved.iter().map(|c| c.key.target.as_str()).collect();
            if landings.iter().any(|t| keys.iter().all(|k| k.target != *t)) {
                let all: Vec<&str> = landings.into_iter().collect();
                summary.push(format!(
                    "这几份配置用的是同一处，一起接受：{}",
                    all.join("、")
                ));
            }
        }
        if !matches!(request, Request::Round { .. }) {
            let undo = matches!(request, Request::Undo { .. });
            summary.extend(self.runs_then(&then, &moving, &stand, [&head, &w], undo)?);
            // It is taken off the record while the agent may still have it.
            let gone = |k: &&EntryKey| moving[*k].is_none();
            let loads = |k: &EntryKey| approved.get(k).and_then(reads).is_some();
            for a in self.away(&l, &owned, moving.keys().filter(gone))? {
                summary.push(a.stays(loads));
            }
            summary.extend(self.not_here(&l, &owned, moving.keys().filter(gone), &then)?);
        }
        for t in turned.keys() {
            let landing = next.landings.get(t);
            let ids = landing.map_or_else(Vec::new, |l| order::notes(&l.target));
            let ids: Vec<&str> = ids.iter().map(|(_, id)| id.as_str()).collect();
            summary.push(format!("配置 {t} 里文字的先后改成：{}", ids.join("、")));
        }
        // Several that were chosen: one line for an entry, however many landings have it.
        let several = matches!(request, Request::Decide { keys } if keys.len() > 1);
        let mut said: Vec<(&str, &EntryKey, Vec<&str>, [Vec<String>; 2])> = Vec::new();
        for c in &moved {
            let state = match (&c.from, &c.to) {
                (from, to) if from == to => "重新写入",
                (None, Some(_)) => "新装",
                (Some(_), None) => "移除",
                (Some(from), Some(to))
                    if turned.contains_key(&c.key.target) && from.version()? == to.version()? =>
                {
                    "换个位置，内容不变："
                }
                _ => "更新",
            };
            fn mcp(item: Option<&Item>) -> Option<&crate::v2::contract::ResolvedMcp> {
                match item {
                    Some(Item::Mcp(m)) => Some(m),
                    _ => None,
                }
            }
            let [mut lines, mut more] = [Vec::new(), Vec::new()];
            crate::v2::secrets::grants::describe(
                &mut lines,
                &mut more,
                mcp(c.from.as_ref()),
                mcp(c.to.as_ref()),
            );
            let about = [lines, more];
            let same = said.iter_mut().find(|(how, key, _, what)| {
                let entry = (*how, key.slot, &key.id, what);
                several && entry == (state, c.key.slot, &c.key.id, &about)
            });
            match same {
                Some((_, _, targets, _)) => targets.push(&c.key.target),
                None => said.push((state, &c.key, vec![&c.key.target], about)),
            }
        }
        for (state, key, targets, [lines, more]) in said {
            summary.push(match several {
                true => format!("{state}{}", key.words_at(&targets)),
                false => format!("{state}{}", key.words()),
            });
            summary.extend(lines);
            details.extend(more);
        }
        for path in &next
            .records
            .last()
            .map(|r| r.files.clone())
            .unwrap_or_default()
        {
            if record_id.is_some() {
                let gone = rendered
                    .native
                    .changes
                    .iter()
                    .any(|c| &c.path == path && c.after.is_none());
                let verb = if gone { "移除" } else { "写入" };
                summary.push(format!("{verb} {}", path.display()));
            }
        }
        summary.extend(rendered.native.linked(self.host.user_home()));
        summary.extend(rendered.tightened.iter().cloned());
        summary.extend(rendered.steps.iter().cloned());
        let _ = sha256_hex;
        let readers = host::readers(&rendered.native, &owned);
        // A file with another name is read as before; it is in the way of a change only.
        let waits = |id: &str| {
            let mut all = held_list.iter();
            all.any(|h| h.key.target == id && h.class == Class::Pause)
        };
        places.retain(|u| u.reason != TWICE || waits(&u.target));
        for (at, t) in pairs.iter().filter(|(_, t)| abandoned.contains(&t.id)) {
            places.push(Unreachable {
                target: t.id.clone(),
                agent: at.agent.clone(),
                path: self.host.shown(&at.home),
                reason: Standing::ABANDONED.into(),
                library: false,
            });
        }
        for (id, reason) in l
            .unavailable()
            .filter(|(id, _)| !damaged.contains_key(*id))
            .chain(&damaged)
        {
            let at = l.started.as_ref().and_then(|s| s.get(id));
            let hint = if outside.contains(id) && l.available(id).is_err() && commit.is_some() {
                "配置已从这套配置中移除，请在本机放弃损坏记录（local.apply，action 填 abandon），文件不动"
            } else {
                "请在本机重新写入，已卸载的 agent 请先从这套配置中移除并同步，再放弃损坏记录"
            };
            places.push(Unreachable {
                target: id.clone(),
                agent: at.map(|i| i.agent.clone()).unwrap_or_default(),
                path: at.map(|i| self.host.shown(&i.home)).unwrap_or_default(),
                reason: format!("{reason}。{hint}"),
                library: true,
            });
        }
        Ok(Planned {
            inverse,
            method,
            whole: matches!(request, Request::Round { later, .. } if later.is_empty()),
            loaded: node,
            ledger: next,
            from: head,
            to: w,
            native: rendered.native,
            moved,
            effects,
            summary,
            details,
            manual_steps: rendered.steps,
            packages: rendered.packages,
            binding,
            plan,
            offline,
            fetched_at: match request {
                Request::Round { fetched_at, .. } => *fetched_at,
                _ => None,
            },
            record: record_id,
            grants,
            held: held_list,
            given_back,
            not_started,
            written_back,
            unreachable: places,
            readers,
            lost,
            brought_back,
        })
    }

    /// The agents' own places the entries `waits` would go to, as the library has the landings
    /// `pairs` now. One that cannot be judged says so by its other reasons.
    fn waiting_places(
        &self,
        pairs: &[(Instance, ResolvedTarget)],
        waits: &BTreeSet<EntryKey>,
        owned: &Ownership,
        declined: &BTreeSet<EntryKey>,
    ) -> Result<Vec<(EntryKey, Own)>> {
        let mut out = Vec::new();
        if waits.is_empty() {
            return Ok(out);
        }
        let returned = own::returned(&self.writer.receipts()?);
        for (instance, target) in pairs {
            let id = &target.id;
            let of = |src: &FragmentSource| keys_for(id, src.kind, &src.id, |k| waits.contains(k));
            if waits.iter().all(|k| &k.target != id) {
                continue;
            }
            let Ok(mut rendered) = self.host.render(instance, target) else {
                continue;
            };
            let ops = &mut rendered.plan.ops;
            ops.retain(|op| op.sources.iter().any(|src| !of(src).is_empty()));
            let found = HostView::open(&rendered.scope.write, &rendered.scope.fields);
            let found = found.and_then(|view| {
                let kept = |src: &FragmentSource| of(src).iter().any(|k| declined.contains(k));
                let view = view.materializer();
                let skills = &target.skills;
                own::find(&instance.agent, ops, skills, owned, &returned, kept, &view)
            });
            for own in found.unwrap_or_default() {
                let keys: BTreeSet<_> = own.sources.iter().flat_map(of).collect();
                out.extend(keys.into_iter().map(|k| (k, own.clone())));
            }
        }
        Ok(out)
    }

    /// The places record `r` took from the agent, with what the landings have there now.
    fn behind(
        &self,
        r: &Record,
        approved: &[(Instance, ResolvedTarget)],
    ) -> Result<Vec<(Place, FileOp)>> {
        let mut out: Vec<(Place, FileOp)> = Vec::new();
        if r.replaced.is_empty() {
            return Ok(out);
        }
        for (instance, target) in approved {
            for (place, want) in wants(&self.host.render(instance, target)?.plan)? {
                let known = out.iter().any(|(at, _)| at == &place);
                if r.replaced.contains(&place) && !known {
                    out.push((place, want.op));
                }
            }
        }
        // A package may have gone from the library since: its directory is still the agent's.
        for place in &r.replaced {
            if out.iter().all(|(at, _)| at != place) && place.1.is_none() {
                let path = place.0.clone();
                out.push((place.clone(), FileOp::Dir { path }));
            }
        }
        Ok(out)
    }

    fn next_targets(
        &self,
        l: &Ledger,
        pairs: &[(Instance, ResolvedTarget)],
        returning: &[Landing],
        approved: &Entries,
        moving: &BTreeMap<EntryKey, Option<Versioned>>,
        by_hand: &BTreeSet<String>,
        stays: impl Fn(&str) -> bool,
        earlier: &BTreeMap<String, Turned>,
    ) -> Vec<(String, Next)> {
        let mut ids: BTreeSet<String> = l.landings.keys().cloned().collect();
        ids.extend(moving.keys().map(|k| k.target.clone()));
        let mut out = Vec::new();
        for tid in ids {
            let landing = l.landings.get(&tid);
            let desired = pairs.iter().find(|(_, t)| t.id == tid);
            let moves = moving.keys().any(|k| k.target == tid);
            // Given back or never applied: left as it is, once nothing of it reads the active worktree or a copy
            // that is gone.
            let reads = |a: &Landing| {
                let skills = a.target.skills.iter().map(|s| &s.source);
                let notes = a.target.on_demand.iter().map(|n| &n.path);
                let mut sources = skills.chain(notes);
                sources.any(|path| path.starts_with(self.worktree) || !path.exists())
            };
            if by_hand.contains(&tid) && !moves && !landing.is_some_and(reads) {
                continue;
            }
            // Part of a layout change went along with another landing: the rest still waits as
            // one, so this landing is not taken for changed yet.
            let part = l
                .held
                .iter()
                .any(|h| layout(h) && h.key.target == tid && !moving.contains_key(&h.key));
            let back = returning.iter().find(|r| r.target.id == tid);
            let (instance, shape) = match (back.or(landing), desired) {
                (Some(r), _) if back.is_some() => (r.instance.clone(), r.target.clone()),
                (Some(a), Some((i, t))) => {
                    let same = effective::identity(&a.instance, &a.target).ok()
                        == effective::identity(i, t).ok();
                    if same || (moves && !part) {
                        (i.clone(), t.clone())
                    } else {
                        (a.instance.clone(), a.target.clone())
                    }
                }
                (Some(a), None) => (a.instance.clone(), a.target.clone()),
                (None, Some((i, t))) if moves => (i.clone(), t.clone()),
                _ => continue,
            };
            let mut items = BTreeMap::new();
            for (k, v) in approved.iter().filter(|(k, _)| k.target == tid) {
                items.insert((k.slot, k.id.clone()), v.clone());
            }
            for (k, v) in moving.iter().filter(|(k, _)| k.target == tid) {
                match v {
                    Some(v) => {
                        items.insert((k.slot, k.id.clone()), v.clone());
                    }
                    None => {
                        items.remove(&(k.slot, k.id.clone()));
                    }
                }
            }
            let mut order = Vec::new();
            if let Some((_, t)) = desired {
                order.push(match landing.filter(|_| stays(&tid)) {
                    Some(a) => order::kept(&a.target, t),
                    None => t.clone(),
                });
            }
            if let Some(a) = landing {
                order.push(match earlier.get(&tid) {
                    Some(turned) => order::arranged(&a.target, &turned.before),
                    None => a.target.clone(),
                });
            }
            out.push((
                tid,
                Next {
                    instance,
                    shape,
                    order,
                    items,
                },
            ));
        }
        out
    }

    /// Held copies are content-addressed and nothing reads them until a later switch points a
    /// reader there, so they are written ahead of the plan that uses them.
    fn write_copies(&self, changes: Vec<FileChange>) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        self.writer.apply(
            self.lock,
            &Changeset {
                changes,
                reverts: None,
                links: Vec::new(),
            },
        )?;
        Ok(())
    }
}
