//! The checkout of the library is one directory, so this machine has one version of its code at
//! a time. Every connection that loads code from there ([`super::readers`]) runs that version,
//! whatever was said about any of them alone. So this holds after every step: the code each of
//! them was approved with is the code that is there.
//!
//! * A change of that code is one question for all of them ([`Held::loads`]). Once accepted the
//!   checkout goes to it with all of them; when it cannot, nothing is accepted and what keeps it
//!   is named ([`Holding`]).
//! * One whose file is not there now is one of them all the same ([`Away`]): the file may be back
//!   at any moment, and with it the agent runs what is there. It leaves with its record only.
//! * Once refused ([`Pin::code`]) the checkout stays. What else becomes of such a connection, and
//!   a new one, is offered with the code that is there.
//! * Taken back, the checkout goes back with them, or nothing does.
//!
//! What has its own files is no part of it: skills, and connections that only start a program of
//! one (`${skill_dir:}`).
use super::{
    compute::{approved, links_into, Entries, Versioned},
    together::other_code,
    Engine, OneChange, With,
};
use crate::{
    format_v1::nfc,
    v2::{
        adapter::{host::Obstacle, onlookers::straight},
        contract::{
            paths::physical_path, view, Changeset, Code, Fragment, NodeState, Ownership, PlanOp,
            ReceiptEntry,
        },
        effective::{slot_key, Item, Ledger, Pin},
        effects::{EntryKey, Slot},
        git::publish::Staging,
    },
    Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

/// What keeps the checkout where it is: an entry, or a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Holding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub reason: String,
}

impl Holding {
    pub fn item(key: &EntryKey, reason: impl Into<String>) -> Self {
        Self {
            item: Some(key.to_string()),
            path: None,
            reason: reason.into(),
        }
    }

    /// A file on this machine, its home directory as `~`.
    pub(super) fn file(path: &Path, home: &Path, reason: &str) -> Self {
        let shown = match path.strip_prefix(home) {
            Ok(rest) => Path::new("~").join(rest),
            Err(_) => path.to_owned(),
        };
        Self {
            item: None,
            path: Some(shown.display().to_string()),
            reason: reason.to_owned(),
        }
    }
}

/// Connections or texts of a landing in a file that is not there now.
pub(crate) struct Away {
    pub keys: BTreeSet<EntryKey>,
    /// The name of the agent, and its file with the home directory as `~`.
    pub agent: String,
    pub file: String,
    /// What is not there, the file or a directory it is in, and the ways on.
    place: Obstacle,
    /// It is a directory: what is in there stays on record when a landing leaves it.
    pub directory: bool,
}

impl Away {
    /// Their names.
    pub fn ids(&self) -> String {
        let ids: Vec<&str> = self.keys.iter().map(|k| k.id.as_str()).collect();
        ids.join("、")
    }

    /// For who confirms that they leave: none of them can be taken out of the file, and which of
    /// them load code from the checkout.
    pub fn stays(&self, loads: impl Fn(&EntryKey) -> bool) -> String {
        let what = match self.keys.iter().all(|k| k.slot == Slot::Mcp) {
            true => "连接",
            false => "文字",
        };
        let after = match self.directory {
            true => "哪天放回来，它们还在里面，「本机应用」页会列出来，在那里拿掉",
            false => "哪天放回来，它们还在里面，Continuo 不再管，要你自己删",
        };
        let ids = self.keys.iter().filter(|k| loads(k)).map(|k| k.id.as_str());
        let ids: Vec<&str> = ids.collect();
        let runs = match ids.is_empty() {
            true => String::new(),
            false => format!(
                "；其中 {} 跑的是那时知识库目录里的代码，不会再问你",
                ids.join("、")
            ),
        };
        format!(
            "{} 的文件 {} 现在不在，里面的{what} {} 拿不掉。{after}{runs}",
            self.agent,
            self.file,
            self.ids()
        )
    }

    /// Why nothing may go on without the file, in the words of [`AdapterHost::words`].
    fn holds(&self, words: &str) -> Option<Holding> {
        let first = self.keys.first()?;
        Some(Holding::item(first, format!("{} 的 {words}", self.agent)))
    }
}

/// Of `entries`, the connections for which `at` has other library code than they were approved
/// with.
fn unlike(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    entries: &Entries,
    at: &str,
) -> Result<BTreeSet<EntryKey>> {
    // Most were approved at the same commit.
    let mut changed: BTreeMap<&str, Option<BTreeSet<String>>> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for (key, v) in entries {
        if key.slot != Slot::Mcp || v.commit.is_empty() || v.commit == at {
            continue;
        }
        let Some(reads) = v.reads(worktree, home) else {
            continue;
        };
        let files = changed
            .entry(&v.commit)
            .or_insert_with(|| staging.changed(&v.commit, at).ok());
        // A commit that cannot be compared may have had anything.
        let other = files
            .as_ref()
            .is_none_or(|all| all.iter().any(|path| reads.code(path)));
        if other {
            out.insert(key.clone());
        }
    }
    Ok(out)
}

/// The connections of `l` that would load other library code at `at` than they were approved
/// with: with the checkout there, the ledger would say something that is not so.
pub(crate) fn not_as_approved(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    l: &Ledger,
    at: &str,
) -> Result<BTreeSet<EntryKey>> {
    unlike(staging, worktree, home, &approved(l), at)
}

/// How the connections that load code from the checkout stand to the code the library has.
#[derive(Default)]
pub(super) struct Stand {
    /// Those for which it is other code.
    pub other: BTreeSet<EntryKey>,
    /// It is refused for every one of them: the commit whose code stays.
    pub stays: Option<String>,
    /// Those of them whose other changes were refused with it.
    pub refused: BTreeSet<EntryKey>,
}

impl Stand {
    /// Whether `key` waits for that code, with all the others.
    pub fn asks(&self, key: &EntryKey) -> bool {
        self.stays.is_none() && self.other.contains(key)
    }
}

/// `v` with the library code of `commit`.
pub(super) fn with_code(v: &Versioned, commit: &str) -> Versioned {
    Versioned {
        commit: commit.to_owned(),
        ..v.clone()
    }
}

impl Engine<'_> {
    pub(super) fn unlike(&self, entries: &Entries, at: &str) -> Result<BTreeSet<EntryKey>> {
        unlike(self.staging, self.worktree, self.home(), entries, at)
    }

    /// Those of `keys`, entries of `l`, that are a part of a file which is not there now, by that
    /// file.
    pub(crate) fn away<'k>(
        &self,
        l: &Ledger,
        owned: &Ownership,
        keys: impl IntoIterator<Item = &'k EntryKey>,
    ) -> Result<Vec<Away>> {
        let mut out: BTreeMap<(&str, &Path), Away> = BTreeMap::new();
        for key in keys {
            let Some(landing) = l.landings.get(&key.target) else {
                continue;
            };
            // Not where the landing was before it went to another root.
            let scope = self.host.scope(&landing.instance)?;
            let its = |f: &Fragment| {
                f.locator.is_some()
                    && f.readers.contains(&key.target)
                    && (f.sources.iter()).any(|s| s.kind == key.slot.kind() && s.id == key.id)
            };
            let files = owned.iter().filter(|(path, all)| {
                all.iter().any(its) && view::allowed(&scope.write, path.as_path())
            });
            for (path, _) in files {
                let Some(place) = self.host.not_there(owned, path) else {
                    continue;
                };
                let known = out.entry((&key.target, path)).or_insert_with(|| Away {
                    keys: BTreeSet::new(),
                    agent: self.host.name(&landing.instance.agent),
                    file: self.host.shown(path),
                    directory: &place.at != path,
                    place,
                });
                known.keys.insert(key.clone());
            }
        }
        Ok(out.into_values().collect())
    }

    /// The files `moving` goes into that are not there now although the landing has more in them.
    /// Anything that comes `back` also waits for one it has nothing in any more, unless that was
    /// left empty. A file of its own would only be in the way of the one that is somewhere else.
    /// `kept_out` is not in `changes`, with the landing it is of.
    pub(super) fn gone<'a>(
        &self,
        owned: &Ownership,
        changes: &Changeset,
        kept_out: &[(String, PlanOp)],
        moving: &BTreeSet<EntryKey>,
        back: bool,
        agent: impl Fn(&str) -> &'a str,
    ) -> Result<Vec<Away>> {
        let part = |f: &&Fragment| f.locator.is_some() && f.sha256.is_some();
        let new = (changes.changes.iter()).filter(|c| c.before.is_none() && c.after.is_some());
        let new = new.flat_map(|c| {
            c.fragments
                .iter()
                .filter(part)
                .map(|f| (c.path.as_path(), f))
        });
        let new = new.flat_map(|(path, f)| f.readers.iter().map(move |id| (id, path, &f.sources)));
        let kept_out = kept_out.iter().filter(|(_, p)| p.op.locator().is_some());
        let kept_out = kept_out.map(|(id, p)| (id, p.op.path(), &p.sources));
        let mut out: BTreeMap<(&String, &Path), Away> = BTreeMap::new();
        for (id, path, sources) in new.chain(kept_out) {
            let its = |k: &&EntryKey| {
                &k.target == id && (sources.iter()).any(|s| s.kind == k.slot.kind() && s.id == k.id)
            };
            let keys: BTreeSet<EntryKey> = moving.iter().filter(its).cloned().collect();
            let more = |f: &Fragment| part(&f) && f.readers.contains(id);
            let place = self.host.not_there(owned, path);
            let Some(place) = place.filter(|_| !keys.is_empty()) else {
                continue;
            };
            if !owned.get(path).is_some_and(|all| all.iter().any(more))
                && !(back && self.had_something(path)?)
            {
                continue;
            }
            let known = out.entry((id, path)).or_insert_with(|| Away {
                keys: BTreeSet::new(),
                agent: self.host.name(agent(id)),
                file: self.host.shown(path),
                directory: place.at != path,
                place,
            });
            known.keys.extend(keys);
        }
        Ok(out.into_values().collect())
    }

    /// Whether anything was in the file `path` when Continuo last had it.
    fn had_something(&self, path: &Path) -> Result<bool> {
        for receipt in self.writer.receipts()?.iter().rev() {
            // One that finds no file there only takes it off the record.
            let had = |e: &&ReceiptEntry| e.path == path && (&e.before, &e.after) != (&None, &None);
            let Some(entry) = receipt.entries.iter().find(had) else {
                continue;
            };
            let empty = |node: &NodeState| match node {
                NodeState::File { content, .. } => content.trim_ascii().is_empty(),
                _ => false,
            };
            let left = self.writer.baseline(&receipt.id, path).ok().flatten();
            return Ok(entry.after.is_some() && !left.as_ref().is_some_and(empty));
        }
        Ok(false)
    }

    /// For who confirms that `leaving` go, entries of `l`: those with a place of their own, a
    /// skill, that are not there now. They count as taken away by hand (§12.21), so whoever only
    /// put one somewhere else for a while has to know that it is theirs from then on. Not where
    /// one of `then` still has the same place.
    pub(super) fn not_here<'k>(
        &self,
        l: &Ledger,
        owned: &Ownership,
        leaving: impl IntoIterator<Item = &'k EntryKey>,
        then: &Entries,
    ) -> Result<Vec<String>> {
        let mut out: BTreeMap<&Path, String> = BTreeMap::new();
        for key in leaving {
            let Some(landing) = l.landings.get(&key.target) else {
                continue;
            };
            let scope = self.host.scope(&landing.instance)?;
            let its = |f: &Fragment| {
                f.locator.is_none()
                    && f.sha256.is_some()
                    && f.readers.contains(&key.target)
                    && (f.sources.iter()).any(|s| s.kind == key.slot.kind() && s.id == key.id)
            };
            let mut top: Option<&Path> = None;
            for (path, all) in owned {
                let Some(f) = all.iter().find(|f| its(f)) else {
                    continue;
                };
                // A folder comes before what is in it.
                if top.is_some_and(|top| path.starts_with(top))
                    || !view::allowed(&scope.write, path)
                {
                    continue;
                }
                top = Some(path);
                let stays = |id: &String| {
                    let same = |k: &EntryKey| (&k.target, k.slot, &k.id) == (id, key.slot, &key.id);
                    then.keys().any(same)
                };
                let place = self.host.not_there(owned, path);
                let Some(place) = place.filter(|_| !f.readers.iter().any(stays)) else {
                    continue;
                };
                let after = match &place.at == path {
                    true => "Continuo 不再管，要你自己删",
                    false => "「本机应用」页会列出来，在那里拿掉",
                };
                out.entry(path).or_insert_with(|| {
                    format!(
                        "{} 的{}现在不在（{}）。哪天放回来，它还在那里，{after}",
                        self.host.name(&landing.instance.agent),
                        key.name(),
                        self.host.shown(path)
                    )
                });
            }
        }
        Ok(out.into_values().collect())
    }

    /// What becomes of a hand edit where an entry waits to be decided: only what is approved can go
    /// back there ([`crate::v2::drift::Action::Restore`]).
    pub(super) fn edited(&self) -> String {
        format!(
            "它在 agent 的文件里被手改过。这时只能先恢复成批准的那份（local.reclaim 的 restore），你改的内容会被换掉；想留着，先自己另存一份。恢复以前的整个文件会备份在 {}，恢复以后再来接受",
            self.host.shown(&crate::v2::effective::texts::dir(self.lock.paths()))
        )
    }

    /// Refuses to change what connections are approved with while their file is not there.
    pub(super) fn without(&self, away: &[Away], undo: bool) -> crate::Error {
        let done = if undo { "撤回" } else { "接受" };
        let holds = |a: &Away| a.holds(&self.host.words(&a.place));
        let holding: Vec<Holding> = away.iter().filter_map(holds).collect();
        Code::Blocked
            .err(format!(
                "有 agent 的配置文件现在不在，所以这次没有{done}，什么都没改"
            ))
            .details(serde_json::json!({
                "item": away.iter().find_map(|a| a.keys.first()).map(EntryKey::to_string),
                "holding": holding,
                "next": "放回来再试一次；真的不用这个 agent 了，就把它的落点移出布局，同步一次，再接受移除（sync.held、sync.decide）；原来的文件已经没有了，用 local.reclaim 的 restore 新建一个，里面只有知识库的内容；里面本来就没有知识库的内容，就自己建一个空文件",
            }))
    }

    /// Whether the checkout may simply go to `to`: nothing this machine approved reads something
    /// else there, neither a connection nor a link to a skill or a note, no link that stayed
    /// where nobody writes any more, and no agent through a link of the person's.
    pub fn may_follow(&self, to: &str) -> Result<bool> {
        let l = Ledger::load(self.lock.paths(), self.writer)?.ledger;
        if l.unavailable().next().is_some() {
            return Ok(false);
        }
        let owned = self.writer.ownership()?;
        if !self.unlike(&approved(&l), to)?.is_empty() {
            return Ok(false);
        }
        let Some(from) = self.staging.worktree_head(self.worktree)? else {
            return Ok(true);
        };
        let linked = l.landings.values().flat_map(|a| {
            let skills = a.target.skills.iter().map(|s| &s.source);
            skills.chain(a.target.on_demand.iter().map(|n| &n.path))
        });
        let mut linked = linked.filter_map(|path| path.strip_prefix(self.worktree).ok());
        let changed = self.staging.changed(&from, to)?;
        if linked.any(|rel| changed.iter().any(|path| Path::new(path).starts_with(rel)))
            || !links_into(self.worktree, &changed, &owned, self.home()).is_empty()
        {
            return Ok(false);
        }
        // Without a landing there is no entry to ask about.
        if changed.is_empty() || l.landings.is_empty() {
            return Ok(true);
        }
        let looking = self.hooks.onlookers(Some(to), &l, &owned)?;
        let files = changed.iter().map(String::as_str);
        Ok(straight(&looking, &physical_path(self.worktree), files).is_empty())
    }

    /// The library code that `v`, a connection, would load at `to`, as [`Pin::code`] keeps it.
    fn code(&self, v: &Versioned, to: &str) -> Result<Option<String>> {
        self.offered(Some(v), Some(&with_code(v, to)))
    }

    /// The library code each connection waits for that loads some from the checkout.
    pub(super) fn codes(&self, l: &Ledger) -> Result<BTreeMap<EntryKey, String>> {
        let approved = approved(l);
        let mut out = BTreeMap::new();
        for key in Self::whole(l) {
            if let (Some(v), Some(to)) = (approved.get(&key), &l.applied) {
                out.extend(self.code(v, to)?.map(|code| (key, code)));
            }
        }
        Ok(out)
    }

    /// An earlier version let one connection accept newer code while the checkout stayed at
    /// `head` for others. It still runs what is there, as before, so that is what it is approved
    /// with, and the newer code waits for all of them.
    pub(super) fn as_it_runs(&self, l: &mut Ledger, head: &str) -> Result<()> {
        let all = approved(l);
        let ahead = self.unlike(&all, head)?;
        for key in &ahead {
            let commit = &all[key].commit;
            let kept = !self.unlike(&all, commit)?.is_subset(&ahead);
            if kept && self.staging.ancestor(head, commit)? {
                if let Some(landing) = l.landings.get_mut(&key.target) {
                    let entry = slot_key(key.slot, &key.id);
                    landing.commits.insert(entry, head.to_owned());
                }
            }
        }
        Ok(())
    }

    /// `head` is where the checkout is, `to` what the library has now.
    pub(super) fn stand(
        &self,
        l: &Ledger,
        desired: &Entries,
        head: Option<&str>,
        to: &str,
    ) -> Result<Stand> {
        let approved = approved(l);
        let mut out = Stand {
            other: self.unlike(&approved, to)?,
            ..Stand::default()
        };
        let mut all = !out.other.is_empty();
        for key in &out.other {
            let a = &approved[key];
            let code = self.code(a, to)?;
            match l.pin(key) {
                Some(pin) if pin.code == code || pin.code.is_none() && pin.undone == code => {
                    if pin.undone == self.offered(Some(a), desired.get(key))? {
                        out.refused.insert(key.clone());
                    }
                }
                _ => all = false,
            }
        }
        if let Some(first) = out.other.first().filter(|_| all) {
            // Where the checkout is, as long as that is what they were approved with.
            let head = match head {
                Some(head) if self.unlike(&approved, head)?.is_empty() => Some(head),
                _ => None,
            };
            let stays = head.unwrap_or(&approved[first].commit);
            out.stays = Some(stays.to_owned());
        }
        Ok(out)
    }

    /// The code at `to` was refused: that holds for the connection `v` as well, which is new or
    /// another one and got the code that stayed.
    pub(super) fn refused_too(
        &self,
        l: &Ledger,
        stand: &Stand,
        key: &EntryKey,
        v: &Versioned,
        to: &str,
    ) -> Result<Option<Pin>> {
        let mut refused = stand.other.iter().filter_map(|k| l.pin(k));
        let (Some(_), Some(pin)) = (&stand.stays, refused.next()) else {
            return Ok(None);
        };
        let code = self.code(v, to)?;
        Ok((code != Some(v.version()?)).then(|| Pin {
            key: key.clone(),
            undone: code.clone(),
            code,
            ..pin.clone()
        }))
    }

    /// What `v` ran before it was taken back from `from` is refused for it from now on, or else
    /// what was refused for all of them.
    pub(super) fn refused_with(
        &self,
        stand: &Stand,
        v: &Versioned,
        from: Option<&Versioned>,
        to: Option<&str>,
    ) -> Result<Option<String>> {
        if v.reads(self.worktree, self.home()).is_none() {
            return Ok(None);
        }
        let version = v.version()?;
        let taken = from.map(|from| self.code(v, &from.commit)).transpose()?;
        if let Some(code) = taken.flatten().filter(|code| code != &version) {
            return Ok(Some(code));
        }
        match to.filter(|_| stand.stays.is_some()) {
            Some(to) => Ok(self.code(v, to)?.filter(|code| code != &version)),
            None => Ok(None),
        }
    }

    /// Where the checkout may go, the best first and where it is last: to `commit`; to where the
    /// connections of `then` were approved, when it is somewhere else; and for an undo to where
    /// they were before. The same for `back`, entries of `then` that others read from there.
    pub(super) fn ways(
        &self,
        commit: &Option<String>,
        head: &Option<String>,
        then: &Entries,
        back: &BTreeSet<EntryKey>,
        undo: bool,
        holding: &mut Vec<Holding>,
    ) -> Result<VecDeque<Option<String>>> {
        let mut ways = VecDeque::new();
        if !undo {
            ways.push_back(commit.clone());
        }
        if let Some(head) = head {
            let connections = self.unlike(then, head)?;
            for key in connections.union(back) {
                let to = Some(then[key].commit.clone());
                if ways.contains(&to) {
                    continue;
                }
                match to.as_deref().is_some_and(|to| self.may_return(to)) {
                    true => ways.push_back(to),
                    false => holding.push(Holding::item(
                        key,
                        "它要用的那一版知识库，这台电脑上已经换不回去了",
                    )),
                }
            }
        }
        if ways.back() != Some(head) {
            ways.push_back(head.clone());
        }
        Ok(ways)
    }

    /// Which library code the connections run once `moving` is done and the checkout went from
    /// `from` to `to`, for the person who confirms it.
    pub(super) fn runs_then(
        &self,
        then: &Entries,
        moving: &BTreeMap<EntryKey, Option<Versioned>>,
        stand: &Stand,
        [from, to]: [&Option<String>; 2],
        undo: bool,
    ) -> Result<Option<String>> {
        let (Some(from), Some(to)) = (from, to) else {
            return Ok(None);
        };
        let short = |commit: &str| commit.chars().take(12).collect::<String>();
        if from != to {
            let how = if undo { "退回" } else { "换" };
            let other = !self.unlike(then, from)?.is_empty();
            return Ok(other.then(|| {
                format!(
                    "知识库目录从版本 {} {how}到 {}，从那里加载代码的连接都跑那一版的代码",
                    short(from),
                    short(to)
                )
            }));
        }
        if stand.other.is_empty() {
            return Ok(None);
        }
        let at = short(to);
        let loads = |v: &Versioned| v.reads(self.worktree, self.home()).is_some();
        Ok(if moving.values().flatten().any(loads) {
            Some(format!(
                "从知识库目录加载代码的连接跑那里现在的代码（版本 {at}），不是知识库里更新的那一版"
            ))
        } else if stand.stays.is_none() && moving.keys().any(|k| k.slot == Slot::Skill) {
            Some(format!(
                "从知识库目录加载代码的连接还没决定，继续跑那里现在的代码（版本 {at}）"
            ))
        } else {
            None
        })
    }

    /// Whether the checkout can go back to `commit`: `main` still has it, and no name in it is
    /// one that was repaired since (`git::history::normalize`).
    fn may_return(&self, commit: &str) -> bool {
        let kept = || -> Result<bool> {
            let Some(main) = self.staging.head()? else {
                return Ok(false);
            };
            let files = self.staging.files(commit)?;
            Ok(files.keys().all(|path| &nfc(path) == path)
                && self.staging.ancestor(commit, &main)?)
        };
        kept().unwrap_or(false)
    }

    /// Why each of `keys` keeps the checkout where it is.
    pub(super) fn kept_by(l: &Ledger, keys: &BTreeSet<EntryKey>) -> Vec<Holding> {
        let why = |key: &EntryKey| {
            if l.held(key).is_some_and(|h| h.loads) {
                "它也从知识库目录加载代码，那里的新代码还在等你决定"
            } else if l.pin(key).is_some_and(|p| p.code.is_some()) {
                "它也从知识库目录加载代码，那里的新代码你选了不要"
            } else {
                "它也从知识库目录加载代码，用的是另一份"
            }
        };
        keys.iter().map(|k| Holding::item(k, why(k))).collect()
    }

    /// The connections that can only be decided together: the library has other code for all of
    /// them, in the one checkout they load it from.
    pub fn whole(l: &Ledger) -> BTreeSet<EntryKey> {
        let held = l.held.iter().filter(|h| h.loads);
        held.map(|h| h.key.clone()).collect()
    }

    /// What a decision about `keys` leaves out although it can only be about all or none of it:
    /// connections that load the same code. `with` is what accepting takes along; `None` for a
    /// decision that takes nothing. One that loads no code any more once it is accepted can go
    /// alone.
    pub fn left_out(
        l: &Ledger,
        keys: &BTreeSet<EntryKey>,
        with: Option<&With>,
    ) -> BTreeSet<EntryKey> {
        let whole = Self::whole(l);
        let mut all = keys.clone();
        if let Some(with) = with {
            all.extend(keys.iter().filter_map(|k| with.get(k)).flatten().cloned());
        }
        let leaves = |k: &EntryKey| with.is_some() && l.held(k).is_some_and(|h| h.unloads);
        match whole.intersection(&all).all(leaves) {
            true => BTreeSet::new(),
            false => whole.difference(&all).cloned().collect(),
        }
    }
}

/// Entries that keep their version while the library has other code for them, because the
/// person refused it or took it back. The second are the connections among them that load it
/// from the checkout: they can only be asked about again together.
pub fn declined(
    staging: &Staging,
    worktree: &Path,
    home: &Path,
    l: &Ledger,
) -> Result<(OneChange, BTreeSet<EntryKey>)> {
    let (mut out, mut whole) = (OneChange::default(), BTreeSet::new());
    let Some(to) = l.applied.as_ref().filter(|_| !l.pins.is_empty()) else {
        return Ok((out, whole));
    };
    let approved = approved(l);
    let mut between = BTreeMap::new();
    for pin in &l.pins {
        let Some(now) = approved.get(&pin.key) else {
            continue;
        };
        let loads = now.reads(worktree, home).is_some();
        if l.held(&pin.key).is_some_and(|h| h.loads || !loads) {
            continue;
        }
        let files = other_code(staging, worktree, home, now, to, &mut between)?;
        if files.is_empty() {
            continue;
        }
        if let Item::Mcp(m) = &now.item {
            out.mcps.push(m.clone());
        }
        out.entries.insert(pin.key.clone(), files);
        if loads {
            whole.insert(pin.key.clone());
        }
    }
    Ok((out, whole))
}
