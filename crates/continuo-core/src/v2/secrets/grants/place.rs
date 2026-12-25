//! One member of one native file, for every landing that reads it. Several Codex profiles read
//! one `config.toml`: a value put there is there for all of them, so it is judged, released and
//! taken back once.
use super::*;
use crate::v2::{contract::FieldRule, git::control::read_blobs};
use destination::Slot;
use program::Program;

/// Where a connection goes: the file and the member in it.
pub(super) type At = (PathBuf, String);

/// Everything a landing wants there. It holds one thing, so all of them have to want the same.
#[derive(Serialize)]
pub(super) struct Asks {
    pub mcp: ResolvedMcp,
    pub op: PlanOp,
    pub codec: McpCodec,
    pub rule: FieldRule,
    pub slots: Vec<Slot>,
    pub program: Program,
    /// The connection as it is written, secrets by name.
    pub entry: Value,
    pub version: Option<String>,
}

/// A landing that takes the connection.
pub(super) struct Taker {
    pub target: ResolvedTarget,
    /// This is its live version on this machine.
    pub active: bool,
    pub display: String,
    pub asks: Asks,
}

/// What nothing can be decided about now, for one landing. The others do not wait for it.
pub(super) struct Stopped {
    pub target: String,
    /// `None`: none of its connections can be judged.
    pub server: Option<String>,
    /// (connection, secret ID)
    pub uses: Vec<(String, String)>,
    pub error: crate::Error,
    /// It says nothing about what is released already ([`unsettled`]).
    pub unsettled: bool,
}

pub(super) struct Route {
    pub server: String,
    /// Landings that take the connection here, with how each is bound. `None`: its live
    /// version is another one, or it has none yet.
    pub takers: BTreeMap<String, Option<String>>,
    /// Who reads the file too: a landing that is switched off or leaves, waits for a decision,
    /// or has no such connection.
    pub others: BTreeSet<String>,
    /// Agents that read the file through a link of their own, whether Continuo writes them or not:
    /// which one and how (its digest) → in words.
    pub beside: BTreeMap<String, String>,
    pub path: PathBuf,
    pub pointer: String,
    pub asks: Asks,
    pub display: String,
    pub fingerprint: String,
    pub before: Option<NodeState>,
    /// The lines in which somebody wrote another value of the secret over the released one.
    pub by_hand: Vec<usize>,
    /// One of them is not published yet, so a release writes another one.
    pub draft: bool,
    /// The lines outside the connection that have a value of the secret, too.
    pub elsewhere: Vec<usize>,
    pub owners: Vec<Fragment>,
    pub current: String,
    /// For landings that are not to be written yet ([`super::ahead`]): nothing is known, or
    /// asked, about what is in the file now.
    pub ahead: bool,
}

impl Route {
    pub fn key(&self, n: usize) -> Result<String> {
        digest_json(&(&self.fingerprint, n))
    }

    pub fn active(&self) -> bool {
        self.takers.values().any(Option::is_some)
    }

    /// Landings whose agent has the value once it is written.
    pub fn readers(&self) -> BTreeSet<&str> {
        self.takers
            .iter()
            .filter(|(_, bound)| bound.is_some())
            .map(|(id, _)| id)
            .chain(&self.others)
            .map(String::as_str)
            .collect()
    }

    /// Where the secret in `slots` goes. Not every place can hold the name of a variable: each
    /// says what is written there.
    pub fn placed(&self, slots: &[usize]) -> Vec<String> {
        let config = self.path.display();
        let mut places: BTreeMap<Option<&String>, Vec<String>> = BTreeMap::new();
        for slot in slots.iter().map(|n| &self.asks.slots[*n]) {
            let found = places.entry(slot.variable.as_ref()).or_default();
            found.push(slot.words());
        }
        let lines = places.iter().map(|(variable, places)| {
            let how = match variable {
                Some(name) => format!("{config} 里只写环境变量名 {name}，不写密钥"),
                None => format!("密钥写进 {config}，这个文件只有你的账户能读"),
            };
            format!("放在{}；{how}", places.join("、"))
        });
        lines.collect()
    }

    /// Who else has the secret once it is written, one line for each.
    pub fn looking_on(&self) -> impl Iterator<Item = String> + '_ {
        let config = self.path.display();
        let all = self.beside.values();
        all.map(move |who| format!("它也读 {config}，同样读得到密钥：{who}"))
    }

    /// Landings the member is recorded for, with those that take it now.
    pub fn recorded(&self) -> Vec<String> {
        let mut out: BTreeSet<String> = recorded(&self.owners, &self.pointer)
            .into_iter()
            .flat_map(|f| f.readers.iter().cloned())
            .collect();
        out.extend(
            self.takers
                .iter()
                .filter(|(_, bound)| bound.is_some())
                .map(|(id, _)| id.clone()),
        );
        out.into_iter().collect()
    }
}

/// The record of a member that is there.
pub(super) fn recorded<'a>(owners: &'a [Fragment], pointer: &str) -> Option<&'a Fragment> {
    owners
        .iter()
        .find(|f| f.locator.as_deref() == Some(pointer) && f.sha256.is_some())
}

/// `None` when they all want the same, otherwise what differs, in words.
pub(super) fn differences(takers: &[&Taker]) -> Result<Option<Vec<String>>> {
    let digests = takers
        .iter()
        .map(|t| digest_json(&t.asks))
        .collect::<Result<BTreeSet<_>>>()?;
    if digests.len() < 2 {
        return Ok(None);
    }
    let says: Vec<BTreeMap<String, String>> = takers
        .iter()
        .map(|t| settings(&t.asks.entry).into_iter().collect())
        .collect();
    let names: BTreeSet<&String> = says.iter().flat_map(BTreeMap::keys).collect();
    let mut out = Vec::new();
    for name in names {
        let values: BTreeSet<_> = says.iter().map(|s| s.get(name)).collect();
        if values.len() > 1 {
            let each: Vec<String> = takers
                .iter()
                .zip(&says)
                .map(|(t, s)| match s.get(name) {
                    Some(value) => format!("{} 是 {value}", t.target.id),
                    None => format!("{} 没有", t.target.id),
                })
                .collect();
            out.push(format!("{name}：{}", each.join("，")));
        }
    }
    if out.is_empty() {
        out.push("写进文件的设置一样，来源、程序内容或 agent 版本不一样".into());
    }
    Ok(Some(out))
}

/// How `target` is bound. A change needs a new release even when the connection is the same.
pub(super) fn bound(target: &ResolvedTarget, layouts: &mut Layouts) -> Result<String> {
    digest_json(&(
        &target.id,
        &target.layout,
        &target.agent,
        &target.home,
        &target.native_profile,
        &target.persona,
        &target.extension,
        layouts.touched(target)?,
    ))
}

/// The versions of a layout file, for telling which commits changed what it says about one
/// landing. A change that was taken back again counts; a change to another landing does not.
pub(super) struct Layouts<'a> {
    dir: &'a Path,
    head: &'a str,
    read: BTreeMap<String, Vec<Step>>,
}
struct Step {
    commit: String,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

impl<'a> Layouts<'a> {
    pub fn new(dir: &'a Path, head: &'a str) -> Self {
        Self {
            dir,
            head,
            read: BTreeMap::new(),
        }
    }

    fn touched(&mut self, target: &ResolvedTarget) -> Result<BTreeSet<String>> {
        if !self.read.contains_key(&target.layout) {
            let steps = self.steps(&target.layout)?;
            self.read.insert(target.layout.clone(), steps);
        }
        let mut out = BTreeSet::new();
        for step in &self.read[&target.layout] {
            if says(&step.before, &target.id)? != says(&step.after, &target.id)? {
                out.insert(step.commit.clone());
            }
        }
        Ok(out)
    }

    fn steps(&self, layout: &str) -> Result<Vec<Step>> {
        let git = Git::default();
        let path = format!("layouts/{layout}.toml");
        let list = ["rev-list", "--full-history", self.head, "--", &path];
        let commits = git.run(self.dir, &list, None)?;
        let differ = [
            "diff-tree",
            "--stdin",
            "--root",
            "-m",
            "-r",
            "--no-renames",
            "--no-abbrev",
            "--",
            &path,
        ];
        let raw = git.run(self.dir, &differ, Some(&commits))?;
        let raw = std::str::from_utf8(&raw).map_err(|_| pending())?;
        let mut commit = "";
        let mut found = Vec::new();
        for line in raw.lines() {
            // `:<mode> <mode> <blob> <blob> <status>\t<path>` below the commit it belongs to.
            match line.strip_prefix(':') {
                None => commit = line,
                Some(change) => {
                    let mut fields = change.split(' ').skip(2);
                    let (Some(before), Some(after)) = (fields.next(), fields.next()) else {
                        return Err(pending());
                    };
                    found.push((commit, before, after));
                }
            }
        }
        let blobs: Vec<&str> = found
            .iter()
            .flat_map(|(_, before, after)| [*before, *after])
            .filter(|id| !absent(id))
            .collect();
        let blobs = read_blobs(&git, self.dir, &blobs, super::super::MAX as u64)?;
        let text = |id: &str| match absent(id) {
            true => Ok(None),
            false => blobs.get(id).cloned().map(Some).ok_or_else(pending),
        };
        found
            .into_iter()
            .map(|(commit, before, after)| {
                Ok(Step {
                    commit: commit.to_owned(),
                    before: text(before)?,
                    after: text(after)?,
                })
            })
            .collect()
    }
}

/// The ID Git writes for a side that has no such file.
fn absent(id: &str) -> bool {
    id.bytes().all(|b| b == b'0')
}

/// Everything a layout says that reaches `target`: all of it but the other landings.
fn says(text: &Option<Vec<u8>>, target: &str) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let table = std::str::from_utf8(text)
        .ok()
        .and_then(|text| toml::from_str::<toml::Table>(text).ok());
    let Some(mut layout) = table else {
        return Ok(Some(sha256_hex(text)));
    };
    let (binding, profile) = match target.split_once('/') {
        Some((binding, profile)) => (binding, Some(profile)),
        None => (target, None),
    };
    let targets = layout.remove("targets");
    let mut own = targets
        .as_ref()
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .find(|t| t.get("id").and_then(toml::Value::as_str) == Some(binding))
        .cloned();
    let profiles = own.as_mut().and_then(|t| t.get_mut("native_profiles"));
    if let Some(profiles) = profiles.and_then(toml::Value::as_table_mut) {
        profiles.retain(|name, _| profile.is_some_and(|p| name == p));
    }
    Ok(Some(digest_json(&(layout, own))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_layout_says_about_other_landings_is_not_about_this_one() {
        let says = |text: &str, target: &str| says(&Some(text.into()), target).unwrap();
        let desk = "[[targets]]\nid='desk'\nagent='codex'\nhome='~/desk'\n";
        let cx = |profiles: &str| {
            format!(
                "[[targets]]\nid='cx'\nagent='codex'\nhome='~/cx'\nnative_profiles={profiles}\n"
            )
        };
        let both = cx("{work='w',home='h'}");
        let same = |a: &str, b: &str, targets: &[&str]| {
            for target in targets {
                assert_eq!(says(a, target), says(b, target), "{target}");
            }
        };
        let differ = |a: &str, b: &str, targets: &[&str]| {
            for target in targets {
                assert_ne!(says(a, target), says(b, target), "{target}");
            }
        };
        let one = cx("{work='w'}");
        same(&both, &one, &["cx", "cx/work", "desk"]);
        differ(&both, &one, &["cx/home"]);
        same(
            &both,
            &format!("{desk}{both}"),
            &["cx", "cx/work", "cx/home"],
        );
        differ(&both, &format!("{desk}{both}"), &["desk"]);
        differ(&both, &cx("{work='h',home='h'}"), &["cx/work"]);
        let moved = both.replace("~/cx", "~/elsewhere");
        differ(&both, &moved, &["cx", "cx/work", "cx/home"]);
        // Variables and defaults may reach every landing.
        let vars = format!("{both}[vars]\nroot='x'\n");
        differ(&both, &vars, &["cx", "cx/work", "cx/home"]);
        assert_eq!(super::says(&None, "cx").unwrap(), None);
        differ("not toml", "nor this", &["cx"]);
    }
}
