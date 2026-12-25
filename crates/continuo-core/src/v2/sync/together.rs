//! What accepting a frozen entry accepts with it (`sync.decide`). `sync.held` says the same
//! before anyone is asked.
//!
//! * A layout change is accepted for the whole landing at once, and together with the landing
//!   on the other side of the same files: when one landing gives up a region that another one
//!   is about to write (a new ID for the same root, or for the same shared skills), it is
//!   rewritten in place, never removed and then installed again.
//! * Several landings can read one place (a skill directory, a shared text). It holds one
//!   thing, so an entry there is accepted for all of them that wait for the same version of
//!   it, also when none of them has it yet and it joins a text they all read, or is the first
//!   one in a file they all read. What else those landings wait for goes on waiting, unless
//!   the layout dropped them and their directory is not there: nothing is written for them,
//!   and with something left they could not be judged. One that wants something else there is
//!   not taken along, and the plan is refused.
//! * A place the agent has something of its own at is given up once, as a whole: every entry
//!   that waits for it is accepted together, whichever landing it is of.
//!
//! One change of library code can stop many entries that have nothing to do with each other: a
//! script the skills with it, and every connection that may load it, in each landing. As far
//! as they wait for nothing else, one decision may cover them ([`Engine::one_change`]), all or
//! some. Each of them still accepts what it accepts by itself. The connections that load it from
//! the checkout are in it whatever else they wait for: there it is one change for all of them
//! ([`super::checkout`]).
use super::{
    compute::{approved, Versioned},
    readers, Engine,
};
use crate::{
    v2::{
        adapter::{
            host::AdapterHost,
            planner::{
                retire::{Region, Users},
                PhysicalPaths,
            },
        },
        contract::{EntryKind, Instance, Ownership, Plan, ResolvedMcp, ResolvedTarget},
        effective::{Held, Item, Ledger},
        effects::{EntryKey, Reason, Slot},
        git::publish::Staging,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) fn layout(h: &Held) -> bool {
    h.reasons.contains(&Reason::Layout)
}

/// The parts of files `plan` writes each note to, by its ID.
fn places_of_texts(plan: &Plan) -> Result<BTreeSet<(String, Region)>> {
    let paths = PhysicalPaths::from_fs();
    let mut out = BTreeSet::new();
    for op in &plan.ops {
        for note in op.sources.iter().filter(|s| s.kind == EntryKind::Note) {
            let at = (paths.resolve(op.op.path())?, op.op.locator());
            out.insert((note.id.clone(), at));
        }
    }
    Ok(out)
}

pub(super) struct Together<'a> {
    held: &'a [Held],
    /// Landings on both sides of the same files.
    handed: BTreeSet<(&'a str, &'a str)>,
    /// Landings that change their directory, or that the layout dropped while theirs is not
    /// there: only accepted whole.
    elsewhere: BTreeSet<&'a str>,
    /// Entries at a place others read too, with those that wait for the same version there.
    shared: BTreeMap<&'a EntryKey, BTreeSet<&'a EntryKey>>,
}

impl<'a> Together<'a> {
    /// `pairs` are the landings as the library has them now.
    pub fn new(
        host: &AdapterHost,
        ledger: &'a Ledger,
        pairs: &'a [(Instance, ResolvedTarget)],
        owned: &Ownership,
    ) -> Result<Self> {
        let held = &ledger.held[..];
        // The others that have this entry already and wait for the version it waits for, or for
        // it to go.
        let twins = |h: &Held| -> Vec<&'a EntryKey> {
            held.iter()
                .filter(|o| {
                    o.key.target != h.key.target
                        && (o.key.slot, &o.key.id) == (h.key.slot, &h.key.id)
                        && o.candidate == h.candidate
                        && (o.candidate.is_some() || h.base.is_some())
                        && o.base.is_some()
                })
                .map(|o| &o.key)
                .collect()
        };
        let changing: BTreeSet<&str> = held
            .iter()
            .filter(|h| layout(h) && !pairs.is_empty())
            .map(|h| h.key.target.as_str())
            .collect();
        let arriving: BTreeSet<&str> = held
            .iter()
            .filter(|h| h.base.is_none() && !twins(h).is_empty())
            .map(|h| h.key.target.as_str())
            .collect();
        // A text none of them has yet joins the one they all read.
        let newcomers = |h: &Held| -> Vec<&'a EntryKey> {
            let new = |h: &Held| h.base.is_none() && h.candidate.is_some();
            held.iter()
                .filter(|o| new(h) && new(o) && h.key.slot.kind() == EntryKind::Note)
                .filter(|o| o.key.target != h.key.target && o.candidate == h.candidate)
                .filter(|o| (o.key.slot, &o.key.id) == (h.key.slot, &h.key.id))
                .map(|o| &o.key)
                .collect()
        };
        let joining: Vec<(&Held, Vec<&EntryKey>)> = held
            .iter()
            .map(|h| (h, newcomers(h)))
            .filter(|(_, others)| !others.is_empty())
            .collect();
        let joins: BTreeSet<&str> = (joining.iter())
            .map(|(h, _)| h.key.target.as_str())
            .collect();
        let mut users = Users::default();
        // Where the texts of those that get a new one go, also in a file that has none yet.
        let mut texts: BTreeMap<&str, BTreeSet<(String, Region)>> = BTreeMap::new();
        for (i, t) in pairs {
            let id = t.id.as_str();
            if changing.contains(id) || arriving.contains(id) {
                let plan = host.render(i, t)?.plan;
                users.add(id, Some(&plan), &t.skills);
            }
            if joins.contains(id) {
                // One that cannot be written now is not asked for its places either.
                if let Ok(rendered) = host.render(i, t) {
                    texts.insert(id, places_of_texts(&rendered.plan)?);
                }
            }
        }
        // (gives the region up, is about to write it)
        let mut handed = BTreeSet::new();
        let mut shared: BTreeMap<&EntryKey, BTreeSet<&EntryKey>> = BTreeMap::new();
        let waiting: Vec<(&Held, Vec<&EntryKey>)> = held
            .iter()
            .map(|h| (h, twins(h)))
            .filter(|(_, twins)| !twins.is_empty())
            .collect();
        for (h, others) in &joining {
            let Some(at) = texts.get(h.key.target.as_str()) else {
                continue;
            };
            let meets = |k: &&&EntryKey| {
                let there = texts.get(k.target.as_str());
                there.is_some_and(|there| at.intersection(there).any(|(id, _)| *id == h.key.id))
            };
            let there = others.iter().filter(meets);
            shared.entry(&h.key).or_default().extend(there);
        }
        for (path, fragments) in owned {
            for f in fragments.iter().filter(|f| f.sha256.is_some()) {
                let reads = |t: &str| f.readers.iter().any(|r| r == t);
                let renders = |t: &str| users.renders(t, path, &f.locator);
                for from in changing.iter().filter(|t| reads(t) && !renders(t)) {
                    for to in changing.iter().filter(|t| !reads(t) && renders(t)) {
                        handed.insert((*from, *to));
                    }
                }
                // A package goes with its last reader, so each landing can let go of it alone. A
                // text shares its region with the others there: without it, it is another text.
                let one_text =
                    |k: &EntryKey| f.locator.is_some() && k.slot.kind() == EntryKind::Note;
                let holds = |k: &EntryKey| {
                    f.sources
                        .iter()
                        .any(|s| s.id == k.id && Slot::of(s.kind).contains(&k.slot))
                };
                for (h, others) in joining.iter().filter(|_| f.locator.is_some()) {
                    if f.sources.iter().any(|s| s.kind == EntryKind::Note) && reads(&h.key.target) {
                        let there = others.iter().filter(|k| reads(&k.target));
                        shared.entry(&h.key).or_default().extend(there);
                    }
                }
                for (h, twins) in waiting.iter().filter(|(h, _)| holds(&h.key)) {
                    if h.candidate.is_none() && !one_text(&h.key) {
                        continue;
                    }
                    let target = h.key.target.as_str();
                    if reads(target) || (h.base.is_none() && renders(target)) {
                        let there = twins.iter().filter(|k| reads(&k.target));
                        shared.entry(&h.key).or_default().extend(there);
                    }
                }
            }
        }
        let gone = held
            .iter()
            .filter(|h| layout(h) && h.candidate.is_none())
            .map(|h| h.key.target.as_str())
            .filter(|id| !pairs.iter().any(|(_, t)| t.id == *id))
            .filter(|id| {
                let landing = ledger.landings.get(*id);
                landing.is_some_and(|l| host.root_away(&l.instance.home).is_some())
            });
        let elsewhere = pairs
            .iter()
            .filter(|(i, t)| ledger.landings.get(&t.id).is_some_and(|l| l.moved_to(i)))
            .map(|(_, t)| t.id.as_str())
            .chain(gone)
            .collect();
        Ok(Self {
            held,
            handed,
            elsewhere,
            shared,
        })
    }

    /// Everything accepting `keys` accepts, and the landings accepted whole.
    pub fn of(&self, keys: &BTreeSet<EntryKey>) -> (BTreeSet<EntryKey>, BTreeSet<&'a str>) {
        let mut whole: BTreeSet<&str> = self
            .held
            .iter()
            .filter(|h| layout(h) && keys.contains(&h.key))
            .map(|h| h.key.target.as_str())
            .collect();
        let mut out = keys.clone();
        loop {
            let before = (whole.len(), out.len());
            for (from, to) in &self.handed {
                if whole.contains(from) || whole.contains(to) {
                    whole.extend([from, to]);
                }
            }
            out.extend(
                self.held
                    .iter()
                    .filter(|h| layout(h) && whole.contains(h.key.target.as_str()))
                    .map(|h| h.key.clone()),
            );
            let along: BTreeSet<&EntryKey> = out
                .iter()
                .filter_map(|k| self.shared.get(k))
                .flatten()
                .copied()
                .collect();
            whole.extend(
                along
                    .iter()
                    .map(|k| k.target.as_str())
                    .filter(|t| self.elsewhere.contains(t)),
            );
            out.extend(along.into_iter().cloned());
            let given: BTreeSet<_> = (self.held.iter())
                .filter(|h| out.contains(&h.key))
                .flat_map(|h| h.reasons.iter().filter_map(Reason::place))
                .collect();
            for h in self.held {
                let mut places = h.reasons.iter().filter_map(Reason::place);
                if places.any(|p| given.contains(&p)) {
                    out.insert(h.key.clone());
                }
            }
            if (whole.len(), out.len()) == before {
                return (out, whole);
            }
        }
    }
}

/// What accepting each frozen entry accepts, itself included.
pub type With = BTreeMap<EntryKey, BTreeSet<EntryKey>>;

/// Entries that wait for one change of library code, and for nothing else unless they load it
/// from the checkout.
#[derive(Default)]
pub struct OneChange {
    /// Each with the library files that are other code to it now.
    pub entries: BTreeMap<EntryKey, BTreeSet<String>>,
    pub(super) mcps: Vec<ResolvedMcp>,
}

impl OneChange {
    /// The files of all of `keys`, those first that one of the connections names.
    pub fn files<'k>(&self, keys: impl IntoIterator<Item = &'k EntryKey>) -> Vec<String> {
        let files = keys.into_iter().filter_map(|k| self.entries.get(k));
        let files: BTreeSet<&String> = files.flatten().collect();
        readers::named_first(&self.mcps, files.into_iter().cloned())
    }
}

impl Engine<'_> {
    /// The changes of library code that stopped more than one question. An entry that cannot be
    /// accepted without something that waits for another reason as well is in none of them.
    pub fn one_change(&self, l: &Ledger, with: &With) -> Result<Vec<OneChange>> {
        let mut free: BTreeSet<&EntryKey> = l
            .held
            .iter()
            .filter(|h| h.only_code)
            .map(|h| &h.key)
            .collect();
        loop {
            let alone = |k: &&EntryKey| with[*k].iter().all(|k| free.contains(k));
            let rest: BTreeSet<&EntryKey> = free.iter().copied().filter(alone).collect();
            if rest.len() == free.len() {
                break;
            }
            free = rest;
        }
        let mut whole = Self::whole(l);
        if whole.len() < 2 {
            whole.clear();
        }
        free.extend(&whole);
        let Some(to) = l.applied.as_ref().filter(|_| free.len() > 1) else {
            return Ok(Vec::new());
        };
        let approved = approved(l);
        let mut between = BTreeMap::new();
        let mut out: Vec<OneChange> = Vec::new();
        for key in free {
            let Some(now) = approved.get(key) else {
                continue;
            };
            let files = other_code(
                self.staging,
                self.worktree,
                self.home(),
                now,
                to,
                &mut between,
            )?;
            let mut all = OneChange {
                entries: BTreeMap::from([(key.clone(), files.clone())]),
                mcps: Vec::new(),
            };
            if let Item::Mcp(m) = &now.item {
                all.mcps.push(m.clone());
            }
            let shares = |c: &OneChange| c.entries.values().any(|f| !f.is_disjoint(&files));
            let (same, others): (Vec<_>, Vec<_>) = out.into_iter().partition(shares);
            out = others;
            for change in same {
                all.entries.extend(change.entries);
                all.mcps.extend(change.mcps);
            }
            out.push(all);
        }
        // One of them alone may bring the others along already.
        let alone = |k: &EntryKey, all: &OneChange| with[k].len() >= all.entries.len();
        out.retain(|c| {
            let whole = c.entries.keys().any(|k| whole.contains(k));
            whole || !c.entries.keys().any(|k| alone(k, c))
        });
        out.sort_by(|a, b| a.entries.keys().cmp(b.entries.keys()));
        Ok(out)
    }

    /// What accepting each frozen entry of `l` accepts, itself included. The landings are only
    /// worked out when that can depend on them; if they cannot be now, the decision says so.
    pub fn accepted_with(&self, l: &Ledger) -> Result<With> {
        let owned = self.writer.ownership()?;
        let targets: BTreeSet<&str> = l.held.iter().map(|h| h.key.target.as_str()).collect();
        let changes = |h: &Held| layout(h) || h.base.is_none();
        let pairs = match &l.applied {
            Some(c) if targets.len() > 1 && l.held.iter().any(changes) => {
                self.hooks.landings(c).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let together = Together::new(self.host, l, &pairs, &owned)
            .or_else(|_| Together::new(self.host, l, &[], &owned))?;
        Ok(l.held
            .iter()
            .map(|h| {
                let (with, _) = together.of(&BTreeSet::from([h.key.clone()]));
                (h.key.clone(), with)
            })
            .collect())
    }
}

/// Library files that are other code to `now` at `to`. `between` keeps what differs between two
/// commits: most entries were approved at the same one.
pub(super) fn other_code(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    now: &Versioned,
    to: &str,
    between: &mut BTreeMap<String, BTreeSet<String>>,
) -> Result<BTreeSet<String>> {
    let mut differ = |from: &str| -> Result<BTreeSet<String>> {
        if let Some(known) = between.get(from) {
            return Ok(known.clone());
        }
        let files = staging.changed(from, to)?;
        between.insert(from.to_owned(), files.clone());
        Ok(files)
    };
    let inside = |root: &str, path: &str| {
        let rest = path.strip_prefix(root.trim_end_matches('/'));
        rest.is_some_and(|rest| rest.starts_with('/')) && readers::code_path(path)
    };
    let mut out = differ(&now.commit)?;
    match &now.item {
        Item::Skill(s) => out.retain(|path| inside(&s.root, path)),
        _ => match now.reads(worktree, home) {
            Some(reads) => out.retain(|path| reads.code(path)),
            None => out.clear(),
        },
    }
    for bound in &now.bound {
        let files = differ(&bound.commit)?.into_iter();
        out.extend(files.filter(|path| inside(&bound.skill.root, path)));
    }
    Ok(out)
}
