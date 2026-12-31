//! What became of the secrets released on this machine, for whoever asks: `secret.list`,
//! `local.status` and `local.plan` say the same. IDs, paths and line numbers only.
use super::{
    handlers::with_grant_host,
    state::{active, trusted_staging},
    ServiceEnv,
};
use crate::{
    v2::{
        contract::{display::display_safe, paths::link_on_the_way},
        effective::Ledger,
        effects::Slot,
        secrets::grants::{self, Found, Status},
        takeover::verify,
        writer::Writer,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// (landing, connection, secret)
pub(super) type Use = (String, String, String);

pub(super) struct Releases {
    /// What is known about each use. One that is missing cannot be told right now; `None`: no
    /// use counts.
    uses: Option<grants::Uses>,
    /// (landing, connection) → what its file still has.
    found: BTreeMap<(String, String), There>,
    /// The same of a file the landing used before, while it has the connection somewhere else.
    behind: BTreeMap<(String, String), BTreeSet<String>>,
    /// Uses that are over, with something of them still in a file.
    over: BTreeSet<Use>,
    /// A write was cut off and nobody finished it yet: nothing on record is certain. What to do.
    unfinished: Option<String>,
    /// See [`edited`].
    edited: Option<String>,
    lapsed: Vec<grants::again::Lapsed>,
    sync_first: bool,
    /// See [`grants::State::behind`].
    library_behind: bool,
}

/// What a person does about a write that was cut off.
fn unfinished(env: &ServiceEnv, writer: &Writer) -> Option<String> {
    writer.settled().err()?;
    let halfway = writer.unfinished(env.guard()).ok().flatten();
    let stuck = halfway.map(|h| h.unknown).unwrap_or_default();
    let why = "现在说不准文件里有没有密钥";
    Some(match stuck.is_empty() {
        true => {
            format!("上一次写入中途停了，还没有恢复，{why}。运行一次同步，它会先把那次写入处理完")
        }
        false => format!(
            "上一次写入中途停了，后来 {} 又被改过，所以同步也处理不了，{why}。先在这台电脑上处理那次写入（命令行是 local.recover，交接的是 local.takeover_revert），或者把这些文件改回那次写入以前的样子，再运行一次同步",
            super::shown(env, &stuck).join("、"),
        ),
    })
}

/// Changes in the folder of the library that nobody took in, and what to do about them. A
/// release rests on the library, so nothing can be told about any before that.
fn edited(env: &ServiceEnv) -> Option<String> {
    let repo = active(env).ok()?.state;
    let (_, all) = trusted_staging(env, &repo)
        .external_paths(&repo.repo)
        .ok()?;
    // What Finder leaves behind is no change.
    let all = all.iter().filter(|p| !Path::new(p).ends_with(".DS_Store"));
    let all: Vec<String> = all.map(|p| display_safe(p)).collect();
    let named = all.iter().take(3).cloned().collect::<Vec<_>>().join("、");
    let named = match all.len() {
        0 => return None,
        1..=3 => named,
        n => format!("{named} 等 {n} 处"),
    };
    Some(format!(
        "知识库目录里有没经过确认的改动：{named}。现在看不出以前的许可还算不算，先处理这些改动：不要的改回原来的样子；要留的先把内容另存一份、改回去，再到 Continuo 里改。同步不会替你收进去"
    ))
}

/// A released value in a file, and what a person can do when its release does not count.
#[derive(Clone)]
enum There {
    Whole(String),
    /// As it was written, and the connection only waits for somebody to accept that it goes.
    Leaves(String),
    /// May be there, or is not where it was written.
    Unsure(String),
}

impl Releases {
    pub fn load(env: &ServiceEnv, ledger: &Ledger) -> Result<Self> {
        let writer = Writer::new(env.paths());
        let unfinished = unfinished(env, &writer);
        let owned = writer.ownership()?;
        let mut state = with_grant_host(env, "secret.grant", || grants::released(env))
            .and_then(|released| released)
            .unwrap_or_default();
        let edited = state.dirty.then(|| edited(env)).flatten();
        let uses = match edited {
            Some(_) => Some(grants::Uses::default()),
            None => state.uses.take(),
        };
        let host = env.adapters();
        let released = grants::Released::new(ledger, &host, env.paths(), Some(env));
        let leaves = |target: &String, entry: &String| {
            let mut held = ledger.held.iter().filter(|h| h.candidate.is_none());
            held.any(|h| (h.key.slot, &h.key.target, &h.key.id) == (Slot::Mcp, target, entry))
        };
        let takes = |target: &String, entry: &String| {
            let landing = ledger.landings.get(target);
            let mut all = landing.iter().flat_map(|l| &l.target.mcp);
            all.any(|m| &m.id == entry)
        };
        let (mut found, mut over) = (BTreeMap::new(), BTreeSet::new());
        let mut behind: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
        for (path, f) in released.places(&owned) {
            let Some(entry) = grants::connection(&f) else {
                continue;
            };
            let node = verify::read_node(env.guard(), &path);
            // The person let go of what nobody can see: it is told again once it can be seen.
            let link = || link_on_the_way(env.home(), &path).is_some_and(|link| link != path);
            if f.sha256.is_none() && (matches!(node, Ok(None)) || link()) {
                continue;
            }
            let (targets, there) = match released.found(&path, &f, &node) {
                Found::Nothing(_) => continue,
                Found::Standing(targets) if targets.iter().all(|t| leaves(t, &entry)) => {
                    let words = format!(
                        "连接「{entry}」写在 {}，这里已经用不到它了，允许使用的密钥还在里面。接受移除就一起拿掉（命令行是 sync.decide），也可以现在就取消密钥使用许可（secret.revoke）",
                        path.display()
                    );
                    (targets, There::Leaves(words))
                }
                Found::Standing(targets) => {
                    let node = node.as_ref().ok().and_then(Option::as_ref);
                    if let Some(words) = node.and_then(|node| released.left_behind(&path, &f, node))
                    {
                        for target in &targets {
                            let key = (target.clone(), entry.clone());
                            behind.entry(key).or_default().insert(words.clone());
                        }
                    }
                    // The person may have written the next value somewhere else meanwhile.
                    let lapsed = targets.iter().any(|t| {
                        let mut all = uses.iter().flat_map(|uses| &uses.by);
                        all.any(|((id, e, _), it)| {
                            id == t && e == &entry && it.status == Status::Pending
                        })
                    });
                    let beside = match (&node, lapsed || uses.is_none()) {
                        (Some(_), true) => released.beside(&path, &f, node),
                        _ => Vec::new(),
                    };
                    let beside: Vec<String> = beside.iter().map(usize::to_string).collect();
                    let beside = match beside.is_empty() {
                        true => String::new(),
                        false => format!(
                            "；第 {} 行另有一份，允许或取消许可都不动它，打开这个文件把那一份删掉",
                            beside.join("、")
                        ),
                    };
                    let words = format!(
                        "连接「{entry}」写在 {}，原来的许可已失效。可能是能打开密钥的电脑变了（例如加了或撤了电脑）、换了配置、密钥发布了新值、分组里关于它的写法变过，或连接、程序、读它的 agent 有了变化。再次允许前，原来的密钥还在里面{beside}。还要用就再允许一次，不用了就取消密钥使用许可（命令行是 secret.grant 和 secret.revoke）",
                        path.display()
                    );
                    (targets, There::Whole(words))
                }
                Found::Unsure(unsure) => {
                    let mut targets = f.readers.clone();
                    if unsure.left() {
                        targets.retain(|target| {
                            let elsewhere = takes(target, &entry);
                            if elsewhere {
                                let key = (target.clone(), entry.clone());
                                behind.entry(key).or_default().insert(unsure.words());
                            }
                            !elsewhere
                        });
                    }
                    (targets, There::Unsure(unsure.words()))
                }
            };
            for target in targets.iter().filter(|target| !takes(target, &entry)) {
                let ids = released.secrets(&path, &f).into_iter();
                over.extend(ids.map(|id| (target.clone(), entry.clone(), id)));
            }
            for target in targets {
                let key = (target, entry.clone());
                // Of two places the one nobody can be sure about says more.
                if matches!(there, There::Unsure(_)) || !found.contains_key(&key) {
                    found.insert(key, there.clone());
                }
            }
        }
        state.compare(&released);
        Ok(Self {
            uses,
            found,
            behind,
            over,
            unfinished,
            edited,
            lapsed: state.lapsed,
            sync_first: state.sync_first,
            library_behind: state.behind,
        })
    }

    /// What a person does about a write that was cut off, if one was.
    pub fn unfinished(&self) -> Option<&str> {
        self.unfinished.as_deref()
    }

    /// What is known about one use; `None`: it cannot be told now. A `frozen` connection takes
    /// nothing before it is accepted.
    pub fn about(&self, key: &Use, frozen: bool) -> Option<grants::Use> {
        match &self.uses {
            Some(uses) if !frozen => uses.by.get(key).cloned(),
            _ => Some(grants::Use::pending()),
        }
    }

    /// Whether `target` is not to be written yet.
    pub fn asleep(&self, target: &str) -> bool {
        self.uses
            .as_ref()
            .is_some_and(|u| u.asleep.contains(target))
    }

    /// What the landings that are not to be written yet take once they are applied.
    pub fn ahead(&self) -> impl Iterator<Item = &Use> {
        let all = self.uses.iter().flat_map(|uses| uses.by.keys());
        all.filter(|(target, _, _)| self.asleep(target))
    }

    /// Its landing left the layout, and there is nothing to take back either.
    pub fn gone(&self, (target, entry, _): &Use) -> bool {
        let here = self.uses.as_ref().and_then(|uses| uses.here.as_ref());
        let at = (target.clone(), entry.clone());
        self.unfinished.is_none()
            && here.is_some_and(|here| !here.contains(target))
            && !self.found.contains_key(&at)
            && !self.behind.contains_key(&at)
    }

    /// The status of one use in `secret.list`, and what to do about it.
    pub fn status(&self, key: &Use, frozen: bool) -> (&'static str, Vec<&str>) {
        if let Some(what) = &self.unfinished {
            return ("unknown", vec![what.as_str()]);
        }
        let at = (key.0.clone(), key.1.clone());
        let there = self.found.get(&at);
        let status = self.about(key, frozen).map(|it| it.status);
        let (status, mut words): (_, Vec<&str>) = match (status, there) {
            (Some(Status::Granted), _) => ("granted", vec![]),
            (Some(Status::Recorded), _) => ("recorded", vec![]),
            (_, Some(There::Unsure(words) | There::Leaves(words))) => ("unknown", vec![words]),
            (Some(Status::Pending), Some(There::Whole(words))) => ("lapsed", vec![words]),
            (Some(Status::Pending), None) => ("pending", vec![]),
            (None, _) => ("unknown", self.edited.as_deref().into_iter().collect()),
        };
        words.extend(
            self.behind
                .get(&at)
                .into_iter()
                .flatten()
                .map(String::as_str),
        );
        (status, words)
    }

    /// What can be released again together, what only alone, and what has no release yet.
    pub fn lapsed(&self) -> grants::again::Rows {
        match self.unfinished {
            Some(_) => Default::default(),
            None => grants::again::rows(&self.lapsed),
        }
    }

    /// Nothing can be told before the next sync, and nothing else is in the way.
    pub fn sync_first(&self) -> bool {
        self.sync_first && self.unfinished.is_none()
    }

    /// Nothing can be told before the folder of the library is at the published version.
    pub fn library_behind(&self) -> bool {
        self.library_behind && self.unfinished.is_none()
    }

    /// What was released for a landing that left or gave the connection up, until it is gone.
    pub fn over(&self) -> &BTreeSet<Use> {
        &self.over
    }

    /// What a person has to do about the connections of `target`: (connection, words).
    pub fn steps(&self, ledger: &Ledger, target: &str) -> BTreeSet<(&str, &str)> {
        let mine = self.found.iter().filter(|((id, _), _)| id == target);
        mine.filter_map(|((_, entry), there)| match there {
            There::Unsure(words) | There::Leaves(words) => Some((entry.as_str(), words.as_str())),
            There::Whole(words) => {
                let landing = ledger.landings.get(target)?;
                let m = landing.target.mcp.iter().find(|m| &m.id == entry)?;
                let ids = crate::v2::effects::secret_ids(&m.fields);
                let mut uses = ids.into_iter().map(|id| (target.into(), entry.clone(), id));
                let pending = |it: grants::Use| it.status == Status::Pending;
                let lapsed = uses.any(|key| self.about(&key, false).is_some_and(pending));
                lapsed.then_some((entry.as_str(), words.as_str()))
            }
        })
        .collect()
    }

    /// The same about the files `target` had them in before it went to another directory.
    pub fn behind(&self, target: &str) -> BTreeSet<(&str, &str)> {
        let mine = self.behind.iter().filter(|((id, _), _)| id == target);
        mine.flat_map(|((_, entry), all)| all.iter().map(|w| (entry.as_str(), w.as_str())))
            .collect()
    }
}
