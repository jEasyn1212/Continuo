//! C4 · the effective ledger (core-model 7.6 「本机分开记三本账」, format v1 section 8).
//!
//! Three books, kept apart:
//! * what Git received: `main` in the staging repository (C1);
//! * what the active worktree checked out: its detached HEAD (`Ledger::checkout` records what
//!   the last completed round put there);
//! * what is live on this machine: this ledger. For every landing it keeps the approved
//!   resolved target (each entry at its approved version, plus the commit worktree-backed
//!   entries were approved at), the frozen entries with their first approved base and latest
//!   candidate, the pins left by an undo, and the apply records. It only changes together with
//!   the native bytes it describes: the file is one more node of the round's `Writer::apply`.
//!
//! The writer refuses nodes under `state/`, so the ledger lives at
//! `<config>/effective.json` (0600), next to C3's `grants.json`. A copy restored by hand is not
//! trusted: its bytes must be what the newest writer receipt for that path wrote.
//!
//! `held`: content-addressed approved copies under `out/held/<resource>/<digest>/`;
//! `status`: volatile sync bookkeeping (last remote check, offline summary, failure count,
//! notices) under `state/effective/`; `exec`: execution entries (`${skill_dir:}` in MCP
//! commands and merge drivers) and the reader inventory used before freezing;
//! `texts`: whole texts under `state/texts/`, each kept once, for records that name them.
mod collect;
pub mod exec;
pub(crate) use collect::{collect, retiring};
mod records;
mod repair;
pub use records::Index as RecordIndex;
pub mod held;
pub mod standing;
pub mod status;
pub(crate) mod store;
pub mod texts;

use crate::{
    v2::{
        adapter::{host::AdapterHost, onlookers::Told, transforms},
        contract::{
            digest_json, limits, paths::physical_path, plan::file_sha256, Code, Effects, EntryKind,
            FileChange, Instance, LocalPaths, NodeState, Ownership, Receipt, ResolvedMcp,
            ResolvedNote, ResolvedOnDemand, ResolvedSkill, ResolvedTarget, TxLock,
        },
        drift::left,
        effects::{Class, EntryKey, Reason, Slot},
        secrets::{grants::Traces, sealed::Confidential},
        writer::Writer,
    },
    Error, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub const FORMAT: u32 = 2;
const NAME: &str = "effective.json";

pub fn ledger_path(paths: &LocalPaths) -> PathBuf {
    paths.config_dir().join(NAME)
}

/// One resolved entry of a target, at one version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "item", rename_all = "snake_case")]
pub enum Item {
    Always(ResolvedNote),
    OnDemand(ResolvedOnDemand),
    Skill(ResolvedSkill),
    Mcp(ResolvedMcp),
}

impl Item {
    pub fn slot(&self) -> Slot {
        match self {
            Item::Always(_) => Slot::Always,
            Item::OnDemand(_) => Slot::OnDemand,
            Item::Skill(_) => Slot::Skill,
            Item::Mcp(_) => Slot::Mcp,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Item::Always(n) => &n.id,
            Item::OnDemand(n) => &n.id,
            Item::Skill(s) => &s.id,
            Item::Mcp(m) => &m.id,
        }
    }

    /// Version identity without local paths (`source`, `path`): the same version renders the
    /// same, whether it is read from the worktree or from a held copy.
    pub fn version(&self) -> Result<String> {
        let mut plain = self.clone();
        match &mut plain {
            Item::OnDemand(n) => n.path = PathBuf::new(),
            Item::Skill(s) => s.source = PathBuf::new(),
            _ => {}
        }
        digest_json(&plain)
    }

    /// The file or directory of the library a note or a skill is, relative to its root.
    pub fn file(&self) -> Option<String> {
        match self {
            Item::Always(n) => Some(format!("notes/{}.md", n.id)),
            Item::OnDemand(n) => Some(format!("notes/{}.md", n.id)),
            Item::Skill(s) => Some(s.root.clone()),
            Item::Mcp(_) => None,
        }
    }

    /// Backed by a file or directory of the active worktree (read through a path).
    pub fn worktree_backed(&self) -> bool {
        matches!(self, Item::OnDemand(_) | Item::Skill(_))
    }

    /// What agents read of a note: an on-demand one is announced by its title and by when to
    /// read it.
    pub fn text(&self) -> Option<Cow<'_, str>> {
        match self {
            Item::Always(n) => Some(Cow::Borrowed(&n.body)),
            Item::OnDemand(n) => Some(Cow::Owned(format!("{}\n{}\n{}", n.title, n.when, n.body))),
            _ => None,
        }
    }
}

pub type Items = BTreeMap<(Slot, String), Item>;

/// Entries of a resolved target by slot and ID.
pub fn items(target: &ResolvedTarget) -> Items {
    let mut out = Items::new();
    for n in &target.always {
        out.insert((Slot::Always, n.id.clone()), Item::Always(n.clone()));
    }
    for n in &target.on_demand {
        out.insert((Slot::OnDemand, n.id.clone()), Item::OnDemand(n.clone()));
    }
    for s in &target.skills {
        out.insert((Slot::Skill, s.id.clone()), Item::Skill(s.clone()));
    }
    for m in &target.mcp {
        out.insert((Slot::Mcp, m.id.clone()), Item::Mcp(m.clone()));
    }
    out
}

/// `shape` with its entries replaced by `chosen`, in the order of the first of `order`. An entry
/// only a later one has keeps its place: right after the one it followed there. So a file whose
/// only change waits is not rewritten.
pub fn with_items(
    shape: &ResolvedTarget,
    order: &[ResolvedTarget],
    chosen: &Items,
) -> ResolvedTarget {
    let mut t = shape.clone();
    t.always.clear();
    t.on_demand.clear();
    t.skills.clear();
    t.mcp.clear();
    let mut placed = std::collections::BTreeSet::new();
    let mut push = |key: &(Slot, String), t: &mut ResolvedTarget| {
        if placed.contains(key) {
            return;
        }
        if let Some(item) = chosen.get(key) {
            placed.insert(key.clone());
            match item {
                Item::Always(n) => t.always.push(n.clone()),
                Item::OnDemand(n) => t.on_demand.push(n.clone()),
                Item::Skill(s) => t.skills.push(s.clone()),
                Item::Mcp(m) => t.mcp.push(m.clone()),
            }
        }
    };
    let mut keys: Vec<(Slot, String)> = Vec::new();
    for source in order {
        let mut at = 0;
        for key in ordered_keys(source) {
            match keys.iter().position(|k| *k == key) {
                Some(there) => at = there + 1,
                None => {
                    keys.insert(at, key);
                    at += 1;
                }
            }
        }
    }
    for key in &keys {
        push(key, &mut t);
    }
    for key in chosen.keys() {
        push(key, &mut t);
    }
    t
}

fn ordered_keys(t: &ResolvedTarget) -> Vec<(Slot, String)> {
    let mut keys = Vec::new();
    keys.extend(t.always.iter().map(|n| (Slot::Always, n.id.clone())));
    keys.extend(t.on_demand.iter().map(|n| (Slot::OnDemand, n.id.clone())));
    keys.extend(t.skills.iter().map(|s| (Slot::Skill, s.id.clone())));
    keys.extend(t.mcp.iter().map(|m| (Slot::Mcp, m.id.clone())));
    keys
}

/// Identity of a landing apart from its entries: a change here is a layout change. Which layout
/// lists it is no part of it, so one that stays when the person follows another is the same.
pub fn identity(instance: &Instance, target: &ResolvedTarget) -> Result<String> {
    let mut shape = target.clone();
    shape.layout.clear();
    shape.home = physical_path(&target.home);
    shape.always.clear();
    shape.on_demand.clear();
    shape.skills.clear();
    shape.mcp.clear();
    digest_json(&(
        &instance.agent,
        physical_path(&instance.home),
        &instance.native_profile,
        &shape,
    ))
}

/// The same root of the same agent, whatever the layout calls it.
pub fn same_place(a: &Instance, b: &Instance) -> bool {
    a.agent == b.agent
        && a.native_profile == b.native_profile
        && physical_path(&a.home) == physical_path(&b.home)
}

/// Live state of one entry on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Effective,
    NotInstalled,
    Pending,
    HandEdited,
    Reverted,
}

/// One approved landing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Landing {
    pub instance: Instance,
    /// Approved entries at their approved versions (logical: `${skill_dir:}` unexpanded,
    /// sources as resolved for the worktree).
    pub target: ResolvedTarget,
    /// Commit each entry was approved at (`slot:id`): held copies are rebuilt from it.
    #[serde(default)]
    pub commits: BTreeMap<String, String>,
    /// For each MCP ID, the approved skill copies its `${skill_dir:}` references run.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bound: BTreeMap<String, Vec<Bound>>,
}

/// A skill version an execution entry is bound to, and the commit its copy is built from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bound {
    pub skill: ResolvedSkill,
    pub commit: String,
}

pub fn slot_key(slot: Slot, id: &str) -> String {
    EntryKey::new("", slot, id).to_string()[1..].to_owned()
}

impl Landing {
    pub fn commit_of(&self, slot: Slot, id: &str) -> Option<&str> {
        self.commits.get(&slot_key(slot, id)).map(String::as_str)
    }

    /// Whether `now` is this landing at another directory, or with its skills in another one: its
    /// entries may be the same, but files are written there and removed here.
    pub fn moved_to(&self, now: &Instance) -> bool {
        let at = |i: &Instance| {
            (
                i.agent.clone(),
                i.home.clone(),
                i.native_profile.clone(),
                i.skills_home.clone(),
            )
        };
        at(&self.instance) != at(now)
    }

    /// The same landing at the same directory.
    pub fn same_place(&self, other: &Landing) -> bool {
        self.target.id == other.target.id && !self.moved_to(&other.instance)
    }

    /// See [`Ledger::rendered`].
    pub fn rendered(&self, paths: &LocalPaths) -> Result<ResolvedTarget> {
        let mut t = self.target.clone();
        for m in &mut t.mcp {
            let bound = self.bound.get(&m.id).cloned().unwrap_or_default();
            exec::expand(&mut m.fields, &mut |id| {
                let b = bound
                    .iter()
                    .find(|b| b.skill.id == id)
                    .ok_or_else(|| Code::Blocked.err("确认过的一个连接要用的技能副本不见了"))?;
                held::verify_skill(paths, &b.skill)
            })?;
        }
        Ok(t)
    }

    /// The connection `id` stays what it was in `old`, or away when it was not there.
    pub fn keep_connection(&mut self, id: &str, old: Option<&Landing>) {
        let key = slot_key(Slot::Mcp, id);
        self.target.mcp.retain(|m| m.id != id);
        self.commits.remove(&key);
        self.bound.remove(id);
        let Some(old) = old else {
            return;
        };
        let was = old.target.mcp.iter().filter(|m| m.id == id);
        self.target.mcp.extend(was.cloned());
        let commit = old.commits.get(&key).cloned();
        self.commits.extend(commit.map(|c| (key, c)));
        let bound = old.bound.get(id).cloned();
        self.bound.extend(bound.map(|b| (id.to_owned(), b)));
    }

    /// This landing without its entries: where it is, for [`Record::left`] and [`Ledger::left`].
    pub fn place(&self) -> Landing {
        let mut target = self.target.clone();
        target.always.clear();
        target.on_demand.clear();
        target.skills.clear();
        target.mcp.clear();
        Landing {
            instance: self.instance.clone(),
            target,
            commits: BTreeMap::new(),
            bound: BTreeMap::new(),
        }
    }
}

/// A frozen entry. `base` is what was live when it was first frozen (A); `candidate` follows
/// every later arrival (B, then C), so a confirmation always shows A→C.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub key: EntryKey,
    pub class: Class,
    pub reasons: Vec<Reason>,
    /// Approved version when first frozen; `None` when not installed.
    pub base: Option<String>,
    /// Latest candidate version; `None` when the candidate removes the entry.
    pub candidate: Option<String>,
    /// Commits seen while frozen, oldest first.
    pub commits: Vec<String>,
    /// Seconds since the epoch when first frozen.
    pub since: u64,
    /// Effects that hold it (details redacted when shown).
    #[serde(default)]
    pub effects: Effects,
    /// Nothing but library code is another one: what one change of it stopped can be decided
    /// at once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_code: bool,
    /// A connection that loads code from the library checkout, for which the library has other
    /// code. There is one checkout, so all of these are decided together.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loads: bool,
    /// One of these that loads nothing from there any more once it is accepted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unloads: bool,
    /// It only waits for this place to be mended: nobody has to decide. `target` is another
    /// landing when that one has the place and this entry is shared with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<status::Unreachable>,
}

impl Held {
    /// All it waits for is a place the agent has something of its own at ([`Reason::Own`]).
    pub fn only_own(&self) -> bool {
        self.reasons.iter().all(|r| r.place().is_some())
    }

    /// The library's version of this entry cannot be read ([`Reason::Unreadable`]).
    pub fn unreadable(&self) -> bool {
        self.reasons.contains(&Reason::Unreadable)
    }
}

/// An entry undone on this machine: it stays at the restored version until it is unpinned,
/// and any newer candidate asks first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub key: EntryKey,
    /// The version that was undone; arriving again it is not re-applied.
    pub undone: Option<String>,
    pub record: String,
    pub at: u64,
    /// For a connection that loads code from the library checkout, the code that was refused or
    /// taken back. It goes on being refused when the connection changes in another way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// One entry moved by a record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub key: EntryKey,
    pub from: Option<Item>,
    pub to: Option<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from_bound: Vec<Bound>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to_bound: Vec<Bound>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    /// Plain text applied automatically.
    Auto,
    /// Frozen entries applied after a local confirmation.
    Confirmed,
    /// A local undo of an earlier record (no commit).
    Undo,
}

/// Apply record: when, which commit, which entries and files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub kind: RecordKind,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub changes: Vec<Change>,
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// For `Undo`, the record it undid; for others, the undo that undid them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<String>,
    /// Landings that left this machine or their directory with it, as they were and without
    /// entries: an undo finds here where their entries go back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Landing>,
    /// Landings that got their notes in another order: an undo puts the old one back.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub order: BTreeMap<String, Turned>,
    /// Places that held something of the agent's own until the person had the library's version
    /// go there: an undo puts back what was there ([`own`]).
    ///
    /// [`own`]: crate::v2::adapter::planner::own
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaced: Vec<(PathBuf, Option<String>)>,
}

/// A new order of the notes of a landing that was accepted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turned {
    /// Its notes in the order before.
    pub before: Vec<(Slot, String)>,
    /// What was accepted, as [`Held::candidate`].
    pub candidate: Option<String>,
}

/// Records and backups are kept for at least the 50 newest and at least 30 days.
pub const KEEP_RECORDS: usize = 50;
pub const KEEP_SECS: u64 = 30 * 24 * 3600;

/// Text names of the landings already on disk when this ledger was loaded. Excluded from equality
/// so two ledgers with the same logical content compare equal.
#[derive(Debug, Clone, Default)]
pub(crate) struct Kept {
    landings: BTreeMap<String, (Landing, texts::TextId)>,
    unavailable: BTreeMap<String, (texts::TextId, String)>,
    private_texts: BTreeMap<texts::TextId, Vec<texts::TextId>>,
}

impl PartialEq for Kept {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A ledger planned to be written: the `effective.json` change plus the new texts that must be on
/// disk before the writer transaction runs. Staging touches nothing on disk.
#[derive(Debug, Clone)]
pub struct Staged {
    pub change: FileChange,
    pub texts: texts::Pending,
}

impl Staged {
    /// Persist the planned texts under `lock` and return the `effective.json` change for the
    /// writer.
    pub fn commit(self, lock: &TxLock) -> Result<FileChange> {
        self.texts.write(lock)?;
        Ok(self.change)
    }

    #[doc(hidden)]
    pub fn commit_with_fault(
        self,
        lock: &TxLock,
        fault: &mut dyn FnMut(&str) -> bool,
    ) -> Result<FileChange> {
        self.texts.write_with_fault(lock, fault)?;
        Ok(self.change)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Ledger {
    pub format: u32,
    /// Commit whose rendering is live, apart from `held` entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<String>,
    /// Commit the last completed round checked out in the active worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    #[serde(default)]
    pub landings: BTreeMap<String, Landing>,
    /// Landings the person applied or took over on this machine, and where: only these are
    /// written without them ([`standing`]). An import records a landing above before anyone does,
    /// so this is its own record. It is missing only from a ledger older than the record, which
    /// [`Self::parse`] completes once: the next write of the ledger keeps the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<BTreeMap<String, Instance>>,
    /// Takeovers given back whose landing the person had written again since: target → batch.
    /// The takeover state says what was given back ([`standing::Standing::of`] reads both). The
    /// end of it is kept here, so it is written, and rolled back, with the apply that ended it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resumed: BTreeMap<String, String>,
    /// The owner released these damaged landings without changing their files.
    /// Only a takeover can identify and claim the unmanaged fragments again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub abandoned: BTreeSet<String>,
    /// Hashes only. Maps an approved symbolic MCP operation to its exact
    /// materialized fragment. This is evidence of installation, never authority
    /// to release a value. C3 still requires a fresh destination grant.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub released: BTreeMap<String, String>,
    /// The secrets that were released into each file and not seen gone since, by name alone
    /// (`secrets::grants::traces`). Missing only from a ledger older than this record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_secrets: Option<Traces>,
    #[serde(default)]
    pub held: Vec<Held>,
    #[serde(default)]
    pub pins: Vec<Pin>,
    #[serde(default)]
    pub records: Vec<RecordIndex>,
    /// Places a landing left while something of it stayed there, oldest first and without
    /// entries (`drift::left`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Landing>,
    /// Agents that read through a link of their own what is written for another one, as the
    /// person was told and went on (`adapter::onlookers`). Only what is new is asked about.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub told: BTreeSet<Told>,
    #[serde(skip)]
    pub(crate) kept: Kept,
}

/// The ledger as loaded, with the node it was read from (the writer's `before`).
#[derive(Debug, Clone)]
pub struct Loaded {
    pub ledger: Ledger,
    pub node: Option<NodeState>,
}

fn untrusted() -> crate::Error {
    Code::ExternalChange.err("生效记录和这台电脑上次写的不一样，什么都没写")
}

/// The directory a landing goes to may be the one it comes from under another name: both, as the
/// person is told them.
struct Renamed {
    old: String,
    /// What there is under the old name now.
    now: &'static str,
    new: String,
    /// What has to go there first.
    first: String,
}

impl Renamed {
    fn way(&self) -> String {
        let Self { old, first, .. } = self;
        format!("如果只是给目录改了名字，{first}把目录名和这套配置里的路径都改回 {old} 就能继续")
    }

    fn details(&self, mut details: serde_json::Value) -> serde_json::Value {
        details["old_home"] = json!(self.old);
        details["new_home"] = json!(self.new);
        details
    }
}

impl Ledger {
    /// `None` when what landing `id` had is still at its directory, or it does not go to another.
    /// `within` is a path the new one has.
    fn moves(
        &self,
        host: &AdapterHost,
        owned: &Ownership,
        (id, new): (&String, &Instance),
        within: Option<&Path>,
    ) -> Option<Renamed> {
        let landing = self.landings.get(id)?;
        let (old, new) = (&landing.instance.home, &new.home);
        let found = |p: &Path| fs::canonicalize(p).ok();
        // Where a disk does not tell upper case from lower, the old name still finds it.
        let spelled = found(new).filter(|at| {
            let [at, new] = [at.as_path(), new.as_path()].map(Path::as_os_str);
            at.eq_ignore_ascii_case(new)
        });
        let mut all = [Some(new.clone()), spelled].into_iter().flatten();
        let new = all.find(|at| at != old && within.is_none_or(|path| path.starts_with(at)))?;
        let shown = host.shown(old);
        let link = fs::symlink_metadata(old).is_ok_and(|m| m.is_symlink());
        let mut first = match link {
            true => format!("先删掉 {shown} 这个链接，再"),
            false => String::new(),
        };
        let now = match host.root_away(old) {
            Some(_) => "现在不在",
            None if found(old) == found(&new) => "和新的是同一处",
            None if left::emptied(landing, owned, host) => {
                first = format!("先把现在的 {shown} 挪开，再");
                "里已经没有 Continuo 写的内容"
            }
            None => return None,
        };
        Some(Renamed {
            new: host.shown(&new),
            old: shown,
            now,
            first,
        })
    }

    /// `e` refuses what somebody changed at the directory landing `id` comes from. When nothing
    /// of it is there at all, the person may have given the directory another name.
    pub(in crate::v2) fn emptied(
        &self,
        host: &AdapterHost,
        owned: &Ownership,
        now: (&String, &Instance),
        e: Error,
    ) -> Error {
        let Some(it) = self.moves(host, owned, now, None) else {
            return e;
        };
        let details = it.details(e.details.clone().unwrap_or_default());
        let (Renamed { old, now, new, .. }, way) = (&it, it.way());
        Code::ExternalChange
            .err(format!(
                "原来的目录 {old} {now}，这份配置改用 {new}。{way}；里面的内容是你删掉的，就先处理那处手改，再接受"
            ))
            .details(details)
    }

    /// `e` refuses what stands in the directory a landing goes to (`now`) and has no record here.
    /// That may be the directory it comes from under another name: when that one is not there, is
    /// the same one or has nothing any more, the person is told both, and the way back. Nothing
    /// is guessed from it.
    pub(in crate::v2) fn renamed<'a>(
        &self,
        host: &AdapterHost,
        owned: &Ownership,
        now: impl IntoIterator<Item = (&'a String, &'a Instance)>,
        e: Error,
    ) -> Error {
        let details = e.details.clone().unwrap_or_default();
        let Some(path) = details["path"]
            .as_str()
            .filter(|_| details["reason"] == transforms::NO_RECORD)
        else {
            return e;
        };
        let path = Some(Path::new(path));
        let mut now = now.into_iter();
        let Some(it) = now.find_map(|now| self.moves(host, owned, now, path)) else {
            return e;
        };
        let (Renamed { old, now, new, .. }, way) = (&it, it.way());
        Code::Blocked
            .err(format!(
                "原来的目录 {old} {now}；新的目录 {new} 里有 Continuo 以前写的、这台电脑没有记录的内容，所以没有写。{way}"
            ))
            .details(it.details(details.clone()))
    }

    pub fn path(paths: &LocalPaths) -> PathBuf {
        ledger_path(paths)
    }

    /// Read and verify against the newest writer receipt for the ledger path. One of ours is read
    /// whatever its size: earlier versions wrote ones that are too large ([`Self::change`]).
    pub fn load(paths: &LocalPaths, writer: &Writer) -> Result<Loaded> {
        Self::load_among(
            paths,
            writer,
            &writer.current_receipts(None, Some(&ledger_path(paths)))?,
        )
    }

    /// [`Self::load`] with all receipts (oldest first) read already.
    pub fn load_among(paths: &LocalPaths, writer: &Writer, receipts: &[Receipt]) -> Result<Loaded> {
        let first = Self::read_among(paths, writer, receipts)?;
        // An unlocked reader may have opened the old ledger just as its last reference went.
        if !first.ledger.kept.unavailable.is_empty()
            && read_private(&ledger_path(paths), None)? != first.node
        {
            return Self::read_among(paths, writer, &writer.receipts()?);
        }
        Ok(first)
    }

    fn read_among(paths: &LocalPaths, writer: &Writer, receipts: &[Receipt]) -> Result<Loaded> {
        let path = ledger_path(paths);
        let latest = receipts
            .iter()
            .rev()
            .find_map(|r| r.entries.iter().find(|e| e.path == path));
        let trusted = |node: &Option<NodeState>| {
            let actual = node.as_ref().map(NodeState::sha256);
            latest.map_or(actual.is_none(), |e| e.after == actual)
        };
        let known = latest.and_then(|e| e.after.as_deref());
        let mut node = read_private(&path, known)?;
        if !trusted(&node) {
            // An interrupted transaction got as far as the ledger: until it is finished, the
            // one before is in force.
            node = writer.before_interruption(&path)?.ok_or_else(untrusted)?;
            if !trusted(&node) {
                return Err(untrusted());
            }
        }
        let ledger = Self::current(paths, &node)?;
        Ok(Loaded { ledger, node })
    }

    /// What the file says while a write is unfinished, for a read that says so: nothing in it
    /// counts.
    pub fn unfinished(paths: &LocalPaths) -> Result<Ledger> {
        let file = ledger_path(paths);
        let node = read_private(&file, None)?;
        Self::parse(paths, &node).or_else(|_| Self::parse(paths, &read_private(&file, None)?))
    }

    /// The ledger a node holds (an empty one when there is none). Callers verify the node
    /// first: [`Self::load`] against the newest receipt, a rollback against its own backup.
    pub fn parse(paths: &LocalPaths, node: &Option<NodeState>) -> Result<Ledger> {
        let ledger = Self::current(paths, node)?;
        if let Some((target, (_, reason))) = ledger.kept.unavailable.first_key_value() {
            return Err(Code::Io.err(format!("配置 {target} 无法退回，{reason}")));
        }
        Ok(ledger)
    }

    pub(crate) fn unavailable(&self) -> impl Iterator<Item = (&String, &String)> {
        self.kept.unavailable.iter().map(|(id, (_, e))| (id, e))
    }

    pub(crate) fn unavailable_private(&self) -> bool {
        self.kept.unavailable.values().any(|(id, _)| id.is_apart())
    }

    pub(crate) fn available(&self, id: &str) -> Result<()> {
        if let Some((_, why)) = self.kept.unavailable.get(id) {
            return Err(Code::Blocked.err(format!(
                "配置 {id} 暂停写入，{why}。请在本机重新预览并写入这份配置"
            )));
        }
        Ok(())
    }

    /// The unavailable reference stays on disk until the owner confirms the
    /// replacement. Only the draft for that landing may forget it.
    pub(crate) fn rebuilding(&mut self, target: &str) {
        self.kept.unavailable.remove(target);
    }

    /// An inverse may carry an opaque reference unchanged, never replace, add
    /// or drop one when we cannot tell what it would restore.
    pub(crate) fn check_unavailable(&self, other: &Self) -> Result<()> {
        let a = &self.kept.unavailable;
        let b = &other.kept.unavailable;
        if let Some(id) = a.keys().chain(b.keys()).find(|id| a.get(*id) != b.get(*id)) {
            return Err(Code::Blocked.err(format!(
                "这次写入所需的配置 {id} 记录丢失或损坏，不能退回这次写入。"
            )));
        }
        Ok(())
    }

    pub(crate) fn current(paths: &LocalPaths, node: &Option<NodeState>) -> Result<Ledger> {
        Ok(match node {
            Some(NodeState::File { content, .. }) => {
                // Reject an unrecognized format before requiring the new shape of its fields.
                let value: serde_json::Value =
                    serde_json::from_slice(content).map_err(|_| untrusted())?;
                let format = value
                    .get("format")
                    .and_then(|v| v.as_u64())
                    .ok_or_else(untrusted)?;
                if format < u64::from(FORMAT) {
                    return Err(Code::InvalidFormat.err("生效记录是旧格式，这一版不支持直接读"));
                }
                if format > u64::from(FORMAT) {
                    return Err(Code::InvalidFormat.err("生效记录的格式不认识，请升级 Continuo"));
                }
                let wire: store::WireLedger =
                    serde_json::from_value(value).map_err(|_| untrusted())?;
                let mut landings = BTreeMap::new();
                let mut kept = Kept {
                    private_texts: wire.private_texts,
                    ..Default::default()
                };
                for (id, text_id) in wire.landings {
                    let landing = match store::load_landing(paths, &text_id) {
                        Ok(l) => l,
                        Err(e) => {
                            kept.unavailable.insert(id, (text_id, e.message));
                            continue;
                        }
                    };
                    kept.landings.insert(id.clone(), (landing.clone(), text_id));
                    landings.insert(id, landing);
                }
                let mut ledger = Ledger {
                    format: wire.format,
                    applied: wire.applied,
                    checkout: wire.checkout,
                    landings,
                    started: wire.started,
                    resumed: wire.resumed,
                    abandoned: wire.abandoned,
                    released: wire.released,
                    released_secrets: wire.released_secrets,
                    held: wire.held,
                    pins: wire.pins,
                    records: wire.records,
                    left: wire.left,
                    told: wire.told,
                    kept,
                };
                ledger.share_skills();
                // Before the record existed only an apply, a takeover or a round put approved
                // entries in a landing.
                if ledger.started.is_none() {
                    let written = (ledger.landings.iter())
                        .filter(|(_, l)| !items(&l.target).is_empty())
                        .map(|(id, l)| (id.clone(), l.instance.clone()));
                    ledger.started = Some(written.collect());
                    let closed: Vec<String> = (ledger.landings.iter())
                        .filter(|(id, l)| !ledger.started(id, &l.instance))
                        .map(|(id, _)| id.clone())
                        .collect();
                    closed.iter().for_each(|id| ledger.close(id));
                }
                ledger
            }
            Some(_) => return Err(untrusted()),
            None => Ledger {
                format: FORMAT,
                started: Some(BTreeMap::new()),
                released_secrets: Some(Traces::new()),
                ..Ledger::default()
            },
        })
    }

    /// Remember the on-disk text name of landing `id` from `other` (e.g. when rebasing a landing
    /// back from a backed-up ledger), so writing does not store a duplicate copy.
    pub(crate) fn keep_landing_from(&mut self, id: &str, other: &Ledger) {
        if let Some(entry) = other.kept.landings.get(id) {
            self.kept.landings.insert(id.to_owned(), entry.clone());
            if let Some(children) = other.kept.private_texts.get(&entry.1) {
                self.kept
                    .private_texts
                    .insert(entry.1.clone(), children.clone());
            }
        } else {
            self.kept.landings.remove(id);
        }
    }

    /// Text names of the landings currently on disk (for tests and cleanup).
    pub fn landing_text_ids(&self) -> BTreeMap<String, texts::TextId> {
        self.kept
            .landings
            .iter()
            .map(|(id, (_, text_id))| (id.clone(), text_id.clone()))
            .collect()
    }

    /// A landing that reads its skills in the directory of another one has there what is approved
    /// for that one. While its link was away the other was written without it, and it finds that
    /// when the link is back.
    fn share_skills(&mut self) {
        let shares = |l: &&Landing| l.instance.skills_home.is_some();
        if !self.landings.values().any(|l| shares(&l)) {
            return;
        }
        let all: Vec<Landing> = self.landings.values().cloned().collect();
        for landing in self.landings.values_mut().filter(|l| shares(&&**l)) {
            let its = |o: &&Landing| {
                o.instance.agent == landing.instance.agent
                    && Some(&o.instance.home) == landing.instance.skills_home.as_ref()
            };
            let Some(owner) = all.iter().find(its) else {
                continue;
            };
            for skill in &mut landing.target.skills {
                let Some(there) = owner.target.skills.iter().find(|s| s.id == skill.id) else {
                    continue;
                };
                skill.clone_from(there);
                let key = slot_key(Slot::Skill, &skill.id);
                if let Some(commit) = owner.commits.get(&key) {
                    landing.commits.insert(key, commit.clone());
                }
            }
        }
    }

    /// Giving back a takeover changes only the traces of files still holding a release.
    /// Preserve the exact old references, even when the ledger is over the write limit.
    pub(crate) fn with_traces(
        &self,
        paths: &LocalPaths,
        before: &Option<NodeState>,
    ) -> Result<Option<NodeState>> {
        let Some(NodeState::File { content, .. }) = before else {
            return Ok(self
                .stage(paths, before, &Confidential::default())?
                .change
                .after);
        };
        let mut wire: store::WireLedger =
            serde_json::from_slice(content).map_err(|_| untrusted())?;
        wire.released_secrets.clone_from(&self.released_secrets);
        Ok(Some(NodeState::file_mode(
            serde_json::to_vec(&wire)?,
            0o600,
        )))
    }

    /// Nothing was released, or all of it is gone again.
    pub fn nothing_released(&self) -> bool {
        self.released.is_empty() && self.released_secrets.iter().flatten().next().is_none()
    }

    /// Plan the ledger write without touching the disk: chooses names for any new or changed
    /// landings and their texts, and checks size limits for every text and for `effective.json`.
    pub fn stage(
        &self,
        paths: &LocalPaths,
        before: &Option<NodeState>,
        confidential: &Confidential,
    ) -> Result<Staged> {
        let mut pending = texts::Pending::default();
        let mut private_texts = BTreeMap::new();
        let mut landing_ids: BTreeMap<_, _> = self
            .kept
            .unavailable
            .iter()
            .map(|(id, (name, _))| (id.clone(), name.clone()))
            .collect();
        for (id, landing) in &self.landings {
            self.available(id)?;
            let needs_apart = store::landing_confidential(landing, confidential);
            let reused = self
                .kept
                .landings
                .get(id)
                .filter(|(was, text_id)| was == landing && (!needs_apart || text_id.is_apart()))
                .map(|(_, text_id)| text_id.clone());
            let text_id = match reused {
                Some(text_id) => text_id,
                None => {
                    store::stage_landing(landing, &mut private_texts, &mut pending, confidential)?
                }
            };
            landing_ids.insert(id.clone(), text_id);
        }
        let records = self
            .records
            .iter()
            .map(|r| r.stage(paths, &mut pending, confidential))
            .collect::<Result<_>>()?;
        pending.check(paths)?;
        for name in landing_ids.values() {
            if let Some(deps) = self.kept.private_texts.get(name) {
                private_texts.insert(name.clone(), deps.clone());
            }
        }
        let wire = store::WireLedger {
            format: FORMAT,
            applied: self.applied.clone(),
            checkout: self.checkout.clone(),
            landings: landing_ids,
            private_texts,
            started: self.started.clone(),
            resumed: self.resumed.clone(),
            abandoned: self.abandoned.clone(),
            released: self.released.clone(),
            released_secrets: self.released_secrets.clone(),
            held: self.held.clone(),
            pins: self.pins.clone(),
            records,
            left: self.left.clone(),
            told: self.told.clone(),
        };
        let bytes = serde_json::to_vec(&wire)?;
        let change = FileChange {
            path: ledger_path(paths),
            before: before.clone(),
            after: Some(NodeState::file_mode(bytes, 0o600)),
            fragments: Vec::new(),
        };
        limits::LEDGER.change(&change)?;
        Ok(Staged {
            change,
            texts: pending,
        })
    }

    /// Persist any new landing texts under `lock` and return the `effective.json` write as one
    /// node of a writer change set. Refused before any write when a text or the ledger is too
    /// large.
    pub fn change(&self, lock: &TxLock, before: &Option<NodeState>) -> Result<FileChange> {
        self.change_with(lock, before, &Confidential::default())
    }

    /// [`Self::change`] with the library's confidentiality set, keeping encrypted entries apart.
    pub fn change_with(
        &self,
        lock: &TxLock,
        before: &Option<NodeState>,
        confidential: &Confidential,
    ) -> Result<FileChange> {
        self.stage(lock.paths(), before, confidential)?.commit(lock)
    }

    /// Entries whose words this ledger carries: notes it has the text of, approved or moved by
    /// a record, and whatever the effects of a waiting entry may quote.
    pub fn quotes(&self) -> BTreeSet<(EntryKind, &str)> {
        let notes = self.landings.values().flat_map(|l| {
            let always = l.target.always.iter().map(|n| n.id.as_str());
            always.chain(l.target.on_demand.iter().map(|n| n.id.as_str()))
        });
        let moved = self.records.iter().flat_map(|r| &r.changes);
        (notes.map(|id| (EntryKind::Note, id)))
            .chain(moved.map(|c| (c.key.slot.kind(), c.key.id.as_str())))
            .filter(|(kind, _)| *kind == EntryKind::Note)
            .chain((self.held.iter()).map(|h| (h.key.slot.kind(), h.key.id.as_str())))
            .collect()
    }

    /// Whether the person has the landing `target` at `instance` written on this machine. The
    /// same place under another name in the layout counts.
    pub fn started(&self, target: &str, instance: &Instance) -> bool {
        let mut starts = self.started.iter().flatten();
        starts.any(|(id, at)| id == target || same_place(at, instance))
    }

    pub fn held(&self, key: &EntryKey) -> Option<&Held> {
        self.held.iter().find(|h| &h.key == key)
    }

    pub fn pin(&self, key: &EntryKey) -> Option<&Pin> {
        self.pins.iter().find(|p| &p.key == key)
    }

    pub fn record(&self, id: &str) -> Option<&RecordIndex> {
        self.records.iter().find(|r| r.id == id)
    }

    /// Approved landings as last rendered: sources served, `${skill_dir:}` expanded to the
    /// verified held copies each connection is bound to. What is live on this machine, and what
    /// hand edits are judged against.
    pub fn rendered(&self, paths: &LocalPaths) -> Result<Vec<(Instance, ResolvedTarget)>> {
        let landings = self.landings.values();
        landings
            .map(|l| Ok((l.instance.clone(), l.rendered(paths)?)))
            .collect()
    }

    /// Entries of `target` that wait for a decision on this machine or that it undid: C4
    /// keeps them at their approved version, and nothing else may overwrite them. One that does
    /// both is named once.
    pub fn waiting(&self, target: Option<&str>) -> Vec<String> {
        let held = self.held.iter().map(|h| &h.key);
        let mut seen = BTreeSet::new();
        held.chain(self.pins.iter().map(|p| &p.key))
            .filter(|k| target.is_none_or(|t| k.target == t))
            .map(|k| k.to_string())
            .filter(|k| seen.insert(k.clone()))
            .collect()
    }

    /// What the person does about the entries `waiting` lists. One they kept at its old version
    /// has its decision already: nothing is left to accept, it follows the library again.
    pub fn settle(&self, target: Option<&str>) -> &'static str {
        let here = |k: &EntryKey| target.is_none_or(|t| k.target == t);
        let held = self.held.iter().any(|h| here(&h.key));
        let kept = self.pins.iter().any(|p| here(&p.key));
        match (held, kept) {
            (true, true) => "先看等着决定的改动（sync.held）：`held` 里的逐条接受或拒绝（sync.decide），`pins` 里你让它停在旧版本的，重新跟着更新（sync.unpin）",
            (false, true) => "这些是你让它停在旧版本的（sync.held 的 `pins`），先重新跟着更新（sync.unpin）",
            _ => "先看等着决定的改动（sync.held），逐条接受或拒绝（sync.decide）",
        }
    }

    /// Approved item of a key.
    pub fn item(&self, key: &EntryKey) -> Option<Item> {
        self.landings
            .get(&key.target)
            .and_then(|l| items(&l.target).remove(&(key.slot, key.id.clone())))
    }

    /// Live state of an entry on this machine.
    pub fn state(&self, key: &EntryKey) -> State {
        if let Some(h) = self.held(key) {
            return if h.reasons.contains(&Reason::HandEdit) {
                State::HandEdited
            } else if h.base.is_none() {
                State::NotInstalled
            } else {
                State::Pending
            };
        }
        if self.pin(key).is_some() {
            return State::Reverted;
        }
        if self.item(key).is_some() {
            State::Effective
        } else {
            State::NotInstalled
        }
    }

    /// Forget the versions and the apply file, retaining enough to explain why undo stopped.
    /// A pin names an entry in the current landing and needs no old text.
    pub(crate) fn expire(&mut self, now: u64, confidential: &Confidential) -> bool {
        let mut changed = false;
        for row in &mut self.records {
            if !row.expired && row.due(now, confidential) {
                row.expired = true;
                row.sha256.clear();
                for m in &mut row.changes {
                    m.from = None;
                    m.to = None;
                }
                changed = true;
            }
        }
        changed
    }

    /// Keep the 50 newest records and every record younger than 30 days, plus anything a pin
    /// still depends on.
    pub fn prune(&mut self, now: u64) {
        let keep_from = self.records.len().saturating_sub(KEEP_RECORDS);
        let pinned: std::collections::BTreeSet<String> =
            self.pins.iter().map(|p| p.record.clone()).collect();
        let mut index = 0;
        self.records.retain(|r| {
            let keep = index >= keep_from
                || now.saturating_sub(r.at) < KEEP_SECS
                || pinned.contains(&r.id);
            index += 1;
            keep
        });
    }
}

/// Read the ledger's node without following a final link. One larger than the limit is read when
/// its digest is `known`; nothing else gets that much memory.
fn read_private(path: &Path, known: Option<&str>) -> Result<Option<NodeState>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() {
        return Err(untrusted());
    }
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    };
    #[cfg(not(unix))]
    let mode = 0o600;
    if meta.len() > limits::LEDGER.most && Some(file_sha256(path, mode)?.as_str()) != known {
        return Err(untrusted());
    }
    Ok(Some(NodeState::file_mode(fs::read(path)?, mode)))
}
