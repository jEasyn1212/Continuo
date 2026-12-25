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
        secrets::grants::{self, Found},
        takeover::verify,
        writer::Writer,
    },
    Result,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// (landing, connection, secret)
pub(super) type Use = (String, String, String);

pub(super) struct Releases {
    /// Whether each live use counts as released. A use that is missing cannot be told right
    /// now; `None`: no use counts.
    counts: Option<BTreeMap<Use, bool>>,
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
}

/// What a person does about a write that was cut off.
fn unfinished(env: &ServiceEnv, writer: &Writer) -> Option<String> {
    writer.settled().err()?;
    let stuck = writer.stuck().unwrap_or_default();
    let why = "现在说不准文件里有没有密钥";
    Some(match stuck.is_empty() {
        true => {
            format!("上一次写入中途停了，还没有恢复，{why}。运行一次同步，它会先把那次写入处理完")
        }
        false => format!(
            "上一次写入中途停了，后来 {} 又被改过，所以同步也处理不了，{why}。{}，然后运行一次同步",
            super::shown(env, &stuck).join("、"),
            super::PUT_BACK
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
        "知识库目录里有没经过确认的改动：{named}。现在看不出以前的放行还算不算，先处理这些改动：不要的改回原来的样子；要留的先把内容另存一份、改回去，再到 Continuo 里改。同步不会替你收进去"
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
        let counts = match edited {
            Some(_) => Some(BTreeMap::new()),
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
                        "连接「{entry}」写在 {}，这里已经用不到它了，放行过的密钥还在里面。接受移除就一起拿掉（命令行是 sync.decide），也可以现在就收回放行（secret.revoke）",
                        path.display()
                    );
                    (targets, There::Leaves(words))
                }
                Found::Standing(targets) => {
                    // The person may have written the next value somewhere else meanwhile.
                    let lapsed = targets.iter().any(|t| {
                        let mut uses = counts.iter().flatten();
                        uses.any(|((id, e, _), counts)| id == t && e == &entry && !counts)
                    });
                    let beside = match (&node, lapsed || counts.is_none()) {
                        (Ok(node), true) => released.beside(&path, &f, node.as_ref()),
                        _ => Vec::new(),
                    };
                    let beside: Vec<String> = beside.iter().map(usize::to_string).collect();
                    let beside = match beside.is_empty() {
                        true => String::new(),
                        false => format!(
                            "；第 {} 行另有一份，放行和收回都不动它，打开这个文件把那一份删掉",
                            beside.join("、")
                        ),
                    };
                    let words = format!(
                        "连接「{entry}」写在 {}，以前的放行已经不算数：设备名单变了（例如加了或撤了设备）、换了布局、密钥发布了新值、组合里关于它的写法变过，或者连接、程序、读它的 agent 有了变化。重新放行之前，原来的密钥还在里面{beside}。还要用就重新放行一次，不用了就收回放行（命令行是 secret.grant 和 secret.revoke）",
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
            counts,
            found,
            behind,
            over,
            unfinished,
            edited,
            lapsed: state.lapsed,
        })
    }

    /// What a person does about a write that was cut off, if one was.
    pub fn unfinished(&self) -> Option<&str> {
        self.unfinished.as_deref()
    }

    /// Whether the use counts as released, as far as anybody can tell now.
    fn counts(&self, key: &Use) -> Option<bool> {
        match &self.counts {
            Some(counts) => counts.get(key).copied(),
            None => Some(false),
        }
    }

    /// The status of one use in `secret.list`, and what to do about it. A `frozen` connection
    /// takes nothing before it is accepted.
    pub fn status(&self, key: &Use, frozen: bool) -> (&'static str, Vec<&str>) {
        if let Some(what) = &self.unfinished {
            return ("unknown", vec![what.as_str()]);
        }
        let at = (key.0.clone(), key.1.clone());
        let there = self.found.get(&at);
        let counts = match frozen {
            true => Some(false),
            false => self.counts(key),
        };
        let (status, mut words): (_, Vec<&str>) = match (counts, there) {
            (Some(true), _) => ("granted", vec![]),
            (_, Some(There::Unsure(words) | There::Leaves(words))) => ("unknown", vec![words]),
            (Some(false), Some(There::Whole(words))) => ("lapsed", vec![words]),
            (Some(false), None) => ("pending", vec![]),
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

    /// What can be released again together, and what only alone.
    pub fn lapsed(&self) -> (Vec<Value>, Vec<Value>) {
        match self.unfinished {
            Some(_) => Default::default(),
            None => grants::again::rows(&self.lapsed),
        }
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
                let lapsed = uses.any(|key| self.counts(&key) == Some(false));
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
