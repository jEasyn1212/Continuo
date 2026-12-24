//! Rolling back one receipt when other landings read the same places (docs/m1-interfaces.md
//! §12.16).
//!
//! A receipt says how the files were before it, not who came to use them since. A place another
//! landing started to read later stays, and only the landings this rollback takes back stop
//! reading it. When the older content would have to come back under such a landing, or under one
//! that approved the newer content since, nothing can satisfy both and the rollback is refused.
use super::{leaving, Ctx};
use crate::{
    v2::{
        adapter::{
            host::HostView,
            planner::{
                retire::{removal, retire, Region, Users},
                PlanConflict,
            },
            transforms,
        },
        contract::{
            api::KeptPackage, Changeset, Code, Effects, EntryKind, FieldRule, FileChange, Fragment,
            NodeState, Ownership, PathScope, Receipt, ReceiptEntry, SkillInstall,
        },
        effective::{self, Item, Ledger},
        effects::{EntryKey, Slot},
        writer::Writer,
    },
    Result,
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// A file a rollback leaves as it is, and the landings that need it.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Kept {
    pub path: PathBuf,
    pub targets: BTreeSet<String>,
}

/// A rollback as it can be carried out now.
pub(super) struct Settled {
    pub changes: Changeset,
    pub kept: Vec<Kept>,
    /// Effects of what goes away because nobody is left to read it.
    pub effects: Effects,
    /// Skills nobody is left to read that stay as a whole, and what else does.
    pub packages: Vec<KeptPackage>,
    pub stays: Vec<String>,
}

type Names = BTreeSet<String>;
type Keys = BTreeSet<EntryKey>;

fn names(keys: &Keys) -> Vec<String> {
    keys.iter().map(EntryKey::to_string).collect()
}

/// A region that is there, as one record has it.
fn live<'a>(fragments: &'a [Fragment], locator: &Option<String>) -> Option<&'a Fragment> {
    fragments
        .iter()
        .find(|f| &f.locator == locator && f.sha256.is_some())
}

fn readers(fragment: Option<&Fragment>) -> Names {
    fragment
        .into_iter()
        .flat_map(|f| f.readers.iter().cloned())
        .collect()
}

/// `fragment` read by `names`, in the recorded order when nothing changes.
fn read_by(fragment: &Fragment, names: Names) -> Fragment {
    let mut out = fragment.clone();
    if readers(Some(fragment)) != names {
        out.readers = names.into_iter().collect();
    }
    out
}

/// One region before the receipt, after it, and as recorded now.
struct Seen<'a> {
    was: Option<&'a Fragment>,
    at: Option<&'a Fragment>,
    now: Option<&'a Fragment>,
}

impl Seen<'_> {
    /// Landings the receipt let in: they leave with the rollback.
    fn joined(&self) -> Names {
        &readers(self.at) - &readers(self.was)
    }

    /// Landings the receipt let go: they come back.
    fn left(&self) -> Names {
        &readers(self.was) - &readers(self.at)
    }

    /// The region as it is now, with only the receipt's own readers taken back.
    fn withdrawn(&self) -> Option<Fragment> {
        let names = &(&readers(self.now) | &self.left()) - &self.joined();
        self.now.map(|f| read_by(f, names))
    }

    /// The region as it was, without the landings that stopped reading it since.
    fn restored(&self) -> Option<Fragment> {
        let gone = &readers(self.at) - &readers(self.now);
        self.was.map(|f| read_by(f, &readers(self.was) - &gone))
    }

    /// Entries that are not the same version before and after the receipt, with the later one.
    fn moved(&self) -> Vec<(EntryKind, &str, Option<&str>)> {
        fn sources(f: Option<&Fragment>) -> BTreeMap<(EntryKind, &str), &str> {
            f.into_iter()
                .flat_map(|f| &f.sources)
                .map(|s| ((s.kind, s.id.as_str()), s.sha256.as_str()))
                .collect()
        }
        let (was, at) = (sources(self.was), sources(self.at));
        let keys: BTreeSet<_> = was.keys().chain(at.keys()).copied().collect();
        keys.into_iter()
            .filter(|k| was.get(k) != at.get(k))
            .map(|k| (k.0, k.1, at.get(&k).copied()))
            .collect()
    }
}

/// The version of an entry a landing is approved at.
fn version(ledger: &Ledger, target: &str, kind: EntryKind, id: &str) -> Option<String> {
    let items = effective::items(&ledger.landings.get(target)?.target);
    Slot::of(kind).iter().find_map(|slot| {
        items.get(&(*slot, id.to_owned())).map(|item| match item {
            Item::Always(n) => n.sha256.clone(),
            Item::OnDemand(n) => n.sha256.clone(),
            Item::Skill(s) => s.sha256.clone(),
            Item::Mcp(m) => m.sha256.clone(),
        })
    })
}

/// Whether taking `change` back alters the region. One whose format is not known counts.
fn altered(change: &FileChange, locator: &Option<String>, fields: &[FieldRule]) -> bool {
    let Some(op) = removal(&change.path, locator.as_deref(), fields) else {
        return true;
    };
    let digest = |node| transforms::fragment_sha256(&op, node);
    match (
        digest(change.before.as_ref()),
        digest(change.after.as_ref()),
    ) {
        (Ok(now), Ok(then)) => now != then,
        _ => true,
    }
}

/// What the landings of this machine use once the rollback is done, and where they write.
struct Uses {
    users: Users,
    write: Vec<PathScope>,
    fields: Vec<FieldRule>,
}

impl Uses {
    fn new(ctx: &Ctx, now: &Ledger, after: &Ledger, back: &Names) -> Result<Self> {
        let mut users = Users::new(&Writer::new(ctx.env.paths()).receipts()?);
        leaving::approved(ctx.env, after, &mut users, &BTreeSet::new());
        let host = ctx.env.adapters();
        let (mut write, mut fields) = (Vec::new(), Vec::new());
        for ledger in [now, after] {
            for (id, landing) in &ledger.landings {
                match host.scope(&landing.instance) {
                    Ok(scope) => {
                        write.extend(scope.write);
                        fields.extend(scope.fields);
                    }
                    Err(e) if back.contains(id) => return Err(e),
                    // Its files are then only known by the receipts.
                    Err(_) => {}
                }
            }
        }
        Ok(Self {
            users,
            write,
            fields,
        })
    }
}

/// Places where `changes` turn a link back into a copy, or the other way round, although landings
/// other than `back` approved the way it is installed now, and those entries of theirs.
fn reinstalled(
    changes: &Changeset,
    owned: &Ownership,
    now: &Ledger,
    back: &Names,
) -> (Vec<PlanConflict>, Keys) {
    let (mut out, mut items) = (Vec::new(), Keys::new());
    for c in changes.changes.iter().filter(|c| c.swaps_kind()) {
        let link = matches!(c.after, Some(NodeState::Symlink { .. }));
        let otherwise = |target: &str, id: &str| {
            let landing = now.landings.get(target);
            landing.is_some_and(|l| {
                let mut skills = l.target.skills.iter();
                skills.any(|s| s.id == id && (s.install == SkillInstall::Symlink) != link)
            })
        };
        let mut targets = Names::new();
        for f in owned.get(&c.path).into_iter().flatten() {
            for r in f.readers.iter().filter(|r| !back.contains(*r)) {
                for s in f.sources.iter().filter(|s| otherwise(r, &s.id)) {
                    targets.insert(r.clone());
                    items.insert(EntryKey::new(r, Slot::Skill, &s.id));
                }
            }
        }
        if !targets.is_empty() {
            out.push(PlanConflict::InstallMode {
                path: c.path.clone(),
                targets: targets.into_iter().collect(),
                detail: "these targets approved the way this is installed now; taking the \
                         receipt back would change it for them too"
                    .into(),
            });
        }
    }
    (out, items)
}

/// Holds the inverse `changes` of `receipt` against what was recorded since. `now` is the
/// effective ledger, `after` the one the rollback leaves, and `then` gives the one right after
/// the receipt.
pub(super) fn settle(
    ctx: &Ctx,
    receipt: &Receipt,
    changes: Changeset,
    owned: &Ownership,
    now: &Ledger,
    after: &Ledger,
    then: impl Fn() -> Result<Ledger>,
) -> Result<Settled> {
    let config = ctx.env.paths().config_dir();
    let entries: BTreeMap<&Path, &ReceiptEntry> = receipt
        .entries
        .iter()
        .map(|e| (e.path.as_path(), e))
        .collect();
    // The landings that go back with this rollback.
    let back: Names = now
        .landings
        .keys()
        .chain(after.landings.keys())
        .filter(|id| now.landings.get(*id) != after.landings.get(*id))
        .cloned()
        .collect();
    let mut uses = None;
    let mut later = None;
    let mut out = Changeset {
        changes: Vec::new(),
        reverts: changes.reverts.clone(),
        links: changes.links,
    };
    let mut kept = Vec::new();
    let mut refused: Vec<Kept> = Vec::new();
    // Their entries there.
    let mut items = Keys::new();
    // Readers that leave regions whose bytes this rollback does not restore.
    let mut leave: BTreeMap<Region, Names> = BTreeMap::new();
    for mut change in changes.changes {
        let recorded = owned.get(&change.path).map(Vec::as_slice).unwrap_or(&[]);
        let entry = entries
            .get(change.path.as_path())
            .filter(|_| !change.path.starts_with(config));
        let Some(entry) = entry else {
            out.changes.push(change);
            continue;
        };
        let was = std::mem::take(&mut change.fragments);
        let locators: BTreeSet<Option<String>> = was
            .iter()
            .chain(&entry.fragments)
            .chain(recorded)
            .map(|f| f.locator.clone())
            .collect();
        let seen: Vec<(Option<String>, Seen)> = locators
            .into_iter()
            .map(|at| {
                let seen = Seen {
                    was: live(&was, &at),
                    at: live(&entry.fragments, &at),
                    now: live(recorded, &at),
                };
                (at, seen)
            })
            .collect();
        // Landings that read the region before the receipt and approved its newer text since.
        let mut approved = vec![Names::new(); seen.len()];
        if entry.written {
            for (i, (_, s)) in seen.iter().enumerate() {
                let both = &(&readers(s.was) & &readers(s.now)) - &back;
                let moved = s.moved();
                if both.is_empty() || moved.is_empty() {
                    continue;
                }
                if later.is_none() {
                    later = Some(then()?);
                }
                let then = later.as_ref().expect("set above");
                approved[i].extend(both.into_iter().filter(|target| {
                    moved.iter().any(|(kind, id, newer)| {
                        version(now, target, *kind, id).as_deref() == *newer
                            && version(then, target, *kind, id).as_deref() != *newer
                    })
                }));
            }
        }
        if recorded == entry.fragments.as_slice() && approved.iter().all(BTreeSet::is_empty) {
            change.fragments = was;
            out.changes.push(change);
            continue;
        }
        if uses.is_none() {
            uses = Some(Uses::new(ctx, now, after, &back)?);
        }
        let uses = uses.as_ref().expect("set above");
        let mut stays = !entry.written;
        if entry.written {
            let (mut needs, mut theirs) = (Names::new(), Keys::new());
            let (mut all, mut fresh) = (true, true);
            let mut fragments = Vec::new();
            for ((at, s), approved) in seen.iter().zip(&approved) {
                if !altered(&change, at, &uses.fields) {
                    fragments.extend(s.withdrawn());
                    continue;
                }
                let mut need = &uses.users.of(&change.path, at) - &back;
                need.retain(|t| !readers(s.at).contains(t) || approved.contains(t));
                all &= !need.is_empty();
                fresh &= s.was.is_none();
                for source in s.at.into_iter().chain(s.now).flat_map(|f| &f.sources) {
                    for slot in Slot::of(source.kind) {
                        let keys = need.iter().map(|t| EntryKey::new(t, *slot, &source.id));
                        theirs.extend(keys.filter(|k| now.item(k).is_some()));
                    }
                }
                needs.append(&mut need);
                fragments.extend(s.restored());
            }
            if !needs.is_empty() {
                let found = Kept {
                    path: change.path.clone(),
                    targets: needs,
                };
                if !(all && fresh) {
                    refused.push(found);
                    items.append(&mut theirs);
                    continue;
                }
                kept.push(found);
                change.after.clone_from(&change.before);
                stays = true;
            } else {
                change.fragments = fragments;
            }
        }
        if stays {
            // Only who reads it changes. A region nobody is left to read goes away like one a
            // landing stops rendering.
            for (at, s) in &seen {
                let joined = s.joined();
                if joined.is_empty() || !s.left().is_empty() {
                    change.fragments.extend(s.withdrawn());
                } else {
                    leave.insert((change.path.clone(), at.clone()), joined);
                }
            }
            if change.fragments.is_empty() {
                continue;
            }
        }
        out.changes.push(change);
    }
    if !refused.is_empty() {
        let targets: Names = refused.iter().flat_map(|k| k.targets.clone()).collect();
        let paths: Vec<PathBuf> = refused.into_iter().map(|k| k.path).collect();
        return Err(Code::Blocked
            .err("other targets need what this receipt wrote; it cannot be taken back alone")
            .details(json!({
                "targets": targets,
                "paths": paths,
                "items": names(&items),
                "next": "roll back the later writes of these targets first, or change the \
                         library and apply it",
            })));
    }
    let (conflicts, items) = reinstalled(&out, owned, now, &back);
    if !conflicts.is_empty() {
        return Err(Code::Blocked
            .err("other targets changed how they install this since; the receipt cannot be taken back alone")
            .details(json!({
                "conflicts": conflicts,
                "items": names(&items),
                "next": "roll back the later writes of these targets first, or change the way all \
                         of them install skills and apply that instead",
            })));
    }
    let mut effects = Effects::none();
    let (mut packages, mut stays) = (Vec::new(), Vec::new());
    if let Some(uses) = uses.filter(|_| !leave.is_empty()) {
        let view = HostView::open(&uses.write, &uses.fields)?;
        // Apart from what is restored: regions it does not mention would keep their record.
        let (changes, restored) = out
            .changes
            .into_iter()
            .partition(|c| leave.keys().any(|(path, _)| path == &c.path));
        out.changes = changes;
        let retired = retire(
            &mut out,
            owned,
            &uses.users,
            view.materializer(),
            &uses.write,
            &uses.fields,
            ctx.env.home(),
            |reader, path, f| {
                leave
                    .get(&(path.to_path_buf(), f.locator.clone()))
                    .is_some_and(|names| names.contains(reader))
            },
        )?;
        stays = retired.stays();
        packages = retired.kept;
        let removed: BTreeSet<&PathBuf> = retired.removed.iter().map(|(path, _)| path).collect();
        let gone = Changeset {
            changes: out
                .changes
                .iter()
                .filter(|c| removed.contains(&c.path) && c.after.is_some())
                .cloned()
                .collect(),
            reverts: None,
            links: Vec::new(),
        };
        effects = transforms::fragment_effects(&gone, owned);
        out.changes.extend(restored);
    }
    Ok(Settled {
        changes: out,
        kept,
        effects,
        packages,
        stays,
    })
}
