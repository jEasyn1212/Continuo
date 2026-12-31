//! Agents that read the checkout of the library itself, through a link of the person's
//! ([`onlookers::straight`]). They have whatever is there at once, and no copy can be put in
//! between. So code there that nobody confirmed on this machine, because it waits or was refused,
//! keeps the checkout where it is, as that of a connection does ([`super::checkout`]), and taken
//! back it goes back for them too. Text goes on without a question, as it does everywhere.
//!
//! Only what an entry of a landing that is written here holds can be asked about. What no such
//! landing has is the affair of whoever made the link.
use super::{checkout::Holding, compute::Entries, readers::code_path, Engine};
use crate::{
    v2::{
        adapter::onlookers::{self, How, Onlooker, Seen},
        contract::{paths::physical_path, Code},
        effective::Ledger,
        effects::{self as fx, EntryKey, Slot},
        takeover::agent_name,
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// More of one text than anybody confirms is not looked into.
const MAX_TEXT: u64 = 4 << 20;

/// Library files with code nobody confirmed, by the entries they belong to.
type Files = BTreeMap<String, BTreeSet<EntryKey>>;

/// Someone who would read such code from the checkout.
pub(super) struct Reader {
    /// What the person calls the agent.
    pub agent: String,
    pub seen: Seen,
    pub keys: BTreeSet<EntryKey>,
}

/// The mode and blob of each file.
type Tree = BTreeMap<String, (String, String)>;

fn inside(root: &str, path: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Engine<'_> {
    /// Of the files `changed` names, those that hold other code at `to` than any entry of `then`
    /// has it confirmed with. `there` is what the landings have there.
    pub(super) fn unconfirmed(
        &self,
        (then, there): (&Entries, &Entries),
        changed: &BTreeSet<String>,
        to: &str,
    ) -> Result<Files> {
        // The commit each entry has a file confirmed at, if it has.
        let mut files: BTreeMap<&str, BTreeMap<&EntryKey, Option<&str>>> = BTreeMap::new();
        let confirmed = then.iter().map(|(k, v)| (k, v, Some(v.commit.as_str())));
        for (key, v, commit) in confirmed.chain(there.iter().map(|(k, v)| (k, v, None))) {
            let Some(root) = v.item.file() else {
                continue;
            };
            let its = changed
                .range(root.clone()..)
                .take_while(|f| f.starts_with(&root));
            for file in its.filter(|f| inside(&root, f)) {
                files.entry(file).or_default().entry(key).or_insert(commit);
            }
        }
        let tree = |commit: &str| -> Result<Tree> {
            let all = self.staging.picked(commit, |p| files.contains_key(p))?;
            Ok(all
                .into_iter()
                .map(|(p, mode, id)| (p, (mode, id)))
                .collect())
        };
        if files.is_empty() {
            return Ok(Files::new());
        }
        let now = tree(to)?;
        let mut trees: BTreeMap<&str, Option<Tree>> = BTreeMap::new();
        let mut out = Files::new();
        for (file, keys) in &files {
            let mut all = true;
            for (key, commit) in keys {
                let was = match commit {
                    Some(commit) => {
                        let tree = trees.entry(commit).or_insert_with(|| tree(commit).ok());
                        let Some(tree) = tree else {
                            // Whatever is there cannot be compared any more.
                            continue;
                        };
                        tree.get(*file)
                    }
                    None => None,
                };
                all &= self.other_code(file, key.slot, was, now.get(*file))?;
            }
            if all {
                let keys = keys.keys().map(|k| (*k).clone()).collect();
                out.insert((*file).to_owned(), keys);
            }
        }
        Ok(out)
    }

    /// Whether `now` runs or loads something `was` does not, or the other way round.
    fn other_code(
        &self,
        file: &str,
        slot: Slot,
        was: Option<&(String, String)>,
        now: Option<&(String, String)>,
    ) -> Result<bool> {
        let runs = |f: Option<&(String, String)>| f.is_some_and(|(mode, _)| mode == "100755");
        if was == now {
            return Ok(false);
        }
        if code_path(file) || runs(was) || runs(now) {
            return Ok(true);
        }
        let Some((_, now)) = now else {
            return Ok(false);
        };
        let was = was.map(|(_, id)| id.as_str());
        let ids: Vec<&str> = was.into_iter().chain([now.as_str()]).collect();
        let blobs = self.staging.blobs(&ids, MAX_TEXT)?;
        let text = |id: &str| blobs.get(id).and_then(|b| std::str::from_utf8(b).ok());
        let Some(new) = text(now) else {
            return Ok(true);
        };
        let old = was.and_then(text);
        let effects = match slot {
            Slot::Skill => fx::skill_text_effects("", file, old, new),
            _ => fx::note_effects("", old, Some(new)),
        };
        Ok(!effects.0.is_empty())
    }

    /// Who of `looking` reads one of `files` from the checkout, really at `root`.
    pub(super) fn read_there(files: &Files, looking: &[Onlooker], root: &Path) -> Vec<Reader> {
        let mut out: Vec<Reader> = Vec::new();
        for (file, o, seen) in onlookers::straight(looking, root, files.keys().map(String::as_str))
        {
            let keys = files[file].iter().cloned();
            match out.iter_mut().find(|r| r.seen == seen) {
                Some(known) => known.keys.extend(keys),
                None => out.push(Reader {
                    agent: agent_name(&o.agent),
                    seen,
                    keys: keys.collect(),
                }),
            }
        }
        out
    }

    /// Why each of `readers` keeps the checkout where it is.
    pub(super) fn read_by(&self, l: &Ledger, readers: &[Reader]) -> Vec<Holding> {
        let why = |r: &Reader, key: &EntryKey| {
            let through = self.host.shown(&r.seen.through);
            let how = match r.seen.how {
                How::Unsure => format!(
                    "{through} 里的内容太多，没有看完，说不准 {} 读不读这里",
                    r.agent
                ),
                _ => format!("{} 经 {through} 直接读着知识库目录里的这一份", r.agent),
            };
            let waits = if l.held(key).is_some() {
                "那里的新代码还在等你决定"
            } else if l.pin(key).is_some() {
                "那里的新代码你选了不要"
            } else {
                "那里的代码和你确认过的不是同一份"
            };
            format!("{how}，{waits}。不想让它跟着，就把那条链接移开")
        };
        let each = readers
            .iter()
            .flat_map(|r| r.keys.iter().map(move |k| (r, k)));
        each.map(|(r, k)| Holding::item(k, why(r, k))).collect()
    }

    /// Accepting `keys` was refused with `e`. When that is because the agent still has a folder
    /// of its own there, as after an import, a takeover would help, but that waits for this very
    /// decision as long as somebody reads the checkout itself: say what does go on.
    pub(super) fn way_out(&self, keys: &[EntryKey], e: Error) -> Error {
        match self.own_folder(keys, &e) {
            Ok(Some((place, links))) => {
                let mut details = e.details.unwrap_or_default();
                let ways = format!(
                    "先把 {place} 移到别处，再接受。也可以先移开链接 {links}，同步一次，再到设置的「交接和还原」里换过去"
                );
                details["holding"] = json!([{
                    "path": place,
                    "reason": format!("这里还是 agent 自己的一份。两条路选一条：{ways}"),
                }]);
                details["next"] = json!(ways);
                Code::Blocked
                    .err("要写的位置已经有 agent 自己的一份，没有做任何改动")
                    .details(details)
            }
            _ => e,
        }
    }

    /// The folder in the way, and the links through which others read what is accepted.
    fn own_folder(&self, keys: &[EntryKey], e: &Error) -> Result<Option<(String, String)>> {
        let details = e.details.as_ref().filter(|_| Code::Blocked.is(e));
        let place = details.filter(|d| d.get("locator").is_some_and(Value::is_null));
        let Some(place) = place.and_then(|d| d["path"].as_str()).map(Path::new) else {
            return Ok(None);
        };
        let (from, to) = (
            self.staging.worktree_head(self.worktree)?,
            self.staging.head()?,
        );
        let (Some(from), Some(to)) = (from, to) else {
            return Ok(None);
        };
        let l = Ledger::load(self.lock.paths(), self.writer)?.ledger;
        let owned = self.writer.ownership()?;
        let landings = self.hooks.landings(&to)?;
        let skills = landings.iter().flat_map(|(_, t)| {
            let chosen = |id: &str| keys.contains(&EntryKey::new(&t.id, Slot::Skill, id));
            t.skills.iter().filter(move |s| chosen(&s.id))
        });
        let roots: Vec<&str> = skills.map(|s| s.root.as_str()).collect();
        let mut changed = self.staging.changed(&from, &to)?;
        changed.retain(|file| roots.iter().any(|root| inside(root, file)));
        let looking = self.hooks.onlookers(Some(&to), &l, &owned)?;
        let root = physical_path(self.worktree);
        let readers = onlookers::straight(&looking, &root, changed.iter().map(String::as_str));
        let links = readers
            .iter()
            .map(|(_, _, seen)| self.host.shown(&seen.through));
        let links = Vec::from_iter(links.collect::<BTreeSet<_>>()).join("、");
        Ok((!links.is_empty()).then(|| (self.host.shown(place), links)))
    }
}
