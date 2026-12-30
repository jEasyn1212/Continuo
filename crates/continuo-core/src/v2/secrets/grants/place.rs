//! One member of one native file, for every landing that reads it. Several Codex profiles read
//! one `config.toml`: a value put there is there for all of them, so it is judged, released and
//! taken back once.
use super::*;
use crate::{
    format_v1::{parse_header, Set},
    v2::{contract::FieldRule, effects::skill_dir_ids, git::control::read_blobs},
};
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
    /// Presentation only. The original references are already bound in mcp.
    #[serde(skip)]
    pub references: Vec<String>,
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
    /// The same of all of them, live or not, with its parts.
    pub bound: BTreeMap<String, Bound>,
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
    pub fn writes(&self, slots: &[usize]) -> Vec<String> {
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

    /// In confirmation, include context that is separate from the write locations in lists.
    pub fn placed(&self, slots: &[usize]) -> Vec<String> {
        let mut lines = self.writes(slots);
        if let Some(program) = &self.asks.program.info {
            lines.extend(program.warnings.iter().cloned());
            if !program.fixed && program.selected.is_some() {
                lines.push(format!(
                    "这台电脑会为命令 {} 记住所选程序，同一落点的这个命令也会用它",
                    program.command
                ));
            }
        }
        if !self.asks.references.is_empty() {
            lines.push(format!(
                "普通变量只写名字，不读取变量值：{}",
                self.asks.references.join("、")
            ));
        }
        lines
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

/// How a landing is bound. A change needs a new release even when the connection is the same.
#[derive(Clone)]
pub(super) struct Bound {
    pub now: String,
    /// The part of the landing itself and of the layout.
    pub layout: String,
    /// The part of the sets.
    pub sets: String,
}

/// How `target` is bound, and which way connection `mcp` comes to it: which sets it goes
/// through, and every commit that changed what they say about this connection.
pub(super) fn bound(
    target: &ResolvedTarget,
    mcp: &ResolvedMcp,
    common: &str,
    history: &mut History,
) -> Result<Bound> {
    let layout = digest_json(&(
        &target.id,
        &target.layout,
        &target.agent,
        &target.home,
        &target.native_profile,
        &target.persona,
        &target.extension,
        history.layout(target)?,
    ))?;
    let sets = history.sets(target, mcp, common)?;
    Ok(Bound {
        now: digest_json(&("by set", &layout, common, &sets))?,
        layout,
        sets: digest_json(&(common, sets))?,
    })
}

/// The versions of a file, for telling which commits changed what it says about one landing or
/// one connection. A change that was taken back again counts; what it says about others does not.
pub(super) struct History<'a> {
    dir: &'a Path,
    head: &'a str,
    read: BTreeMap<String, Vec<Step>>,
}
struct Step {
    commit: String,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

impl<'a> History<'a> {
    pub fn new(dir: &'a Path, head: &'a str) -> Self {
        Self {
            dir,
            head,
            read: BTreeMap::new(),
        }
    }

    /// The commits that changed what the layout says about `target`.
    fn layout(&mut self, target: &ResolvedTarget) -> Result<BTreeSet<String>> {
        let path = format!("layouts/{}.toml", target.layout);
        self.changed(&path, |text| says(text, &target.id))
    }

    /// File → the commits that changed what it says about how `mcp` comes to `target`: the sets
    /// `target` is composed of, and the header, which names the common one.
    fn sets(
        &mut self,
        target: &ResolvedTarget,
        mcp: &ResolvedMcp,
        common: &str,
    ) -> Result<BTreeMap<String, BTreeSet<String>>> {
        let skills = !skill_dir_ids(&mcp.fields).is_empty();
        let mut out = BTreeMap::new();
        for set in [Some(common), target.persona.as_deref()]
            .into_iter()
            .flatten()
        {
            let path = format!("sets/{set}.toml");
            let changed = self.changed(&path, |text| lists(text, &mcp.id, skills))?;
            out.insert(path, changed);
        }
        let header = "continuo.toml";
        out.insert(header.into(), self.changed(header, names_common)?);
        Ok(out)
    }

    /// The commits after which `says` answers something else about the file at `path`.
    fn changed(
        &mut self,
        path: &str,
        says: impl Fn(&Option<Vec<u8>>) -> Result<Option<String>>,
    ) -> Result<BTreeSet<String>> {
        if !self.read.contains_key(path) {
            let steps = self.steps(path)?;
            self.read.insert(path.to_owned(), steps);
        }
        let mut out = BTreeSet::new();
        for step in &self.read[path] {
            if says(&step.before)? != says(&step.after)? {
                out.insert(step.commit.clone());
            }
        }
        Ok(out)
    }

    fn steps(&self, path: &str) -> Result<Vec<Step>> {
        let git = Git::default();
        let list = ["rev-list", "--full-history", self.head, "--", path];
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
            path,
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

/// What a set says about connection `id`: that it has it, and for which agents. A connection
/// that names the directory of a skill (none of those can be released yet) also depends on
/// `skills`: another skill may bring that one along, so all of them count. A set this version
/// cannot read counts as a whole.
fn lists(text: &Option<Vec<u8>>, id: &str, skills: bool) -> Result<Option<String>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let set = std::str::from_utf8(text).ok();
    let Some(set) = set.and_then(|text| toml::from_str::<Set>(text).ok()) else {
        return Ok(Some(sha256_hex(text)));
    };
    let times = set.mcp.iter().filter(|m| *m == id).count();
    let only = set.only.mcp.get(id);
    if times == 0 && only.is_none() && !skills {
        // Like a set that is not there: it says nothing about this connection.
        return Ok(None);
    }
    let skills = skills.then_some((&set.skills, &set.only.skills));
    Ok(Some(digest_json(&(times, only, skills))?))
}

/// Which set the header says every landing has.
fn names_common(text: &Option<Vec<u8>>) -> Result<Option<String>> {
    let header = text.as_ref().map(|text| {
        let header = std::str::from_utf8(text).ok();
        let header = header.and_then(|text| parse_header(text).ok());
        header.map_or_else(|| sha256_hex(text), |h| h.common)
    });
    Ok(header)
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

    #[test]
    fn what_a_set_says_about_other_entries_is_not_about_this_connection() {
        let set = |text: &str| Some(text.as_bytes().to_vec());
        let plain = |text: &str| lists(&set(text), "press", false).unwrap();
        let with_skills = |text: &str| lists(&set(text), "press", true).unwrap();
        let press = "mcp=['press']\n";
        for same in [
            "title='Desk'\nmcp=['press']\n",
            "always=['tidy']\nmanual=['desk']\nmcp=['fold','press']\n",
            "skills=['fold']\nmcp=['press','fold']\n",
            "mcp=['press']\n[[on_demand]]\nnote='desk'\nwhen='tidying'\n",
            "mcp=['fold','press']\n[only]\nmcp={fold=['codex']}\nnotes={press=['codex']}\n",
        ] {
            assert_eq!(plain(press), plain(same), "{same}");
        }
        for other in [
            "",
            "mcp=['fold']\n",
            "mcp=['press','press']\n",
            "mcp=['press']\n[only]\nmcp={press=['codex']}\n",
            "mcp=['press']\n[only]\nmcp={press=['codex','hermes']}\n",
            "mcp=['press']\nsomething=1\n",
            "mcp=['press'\n",
        ] {
            assert_ne!(plain(press), plain(other), "{other}");
        }
        // Nothing about it, whether the set is there or not.
        assert_eq!(plain("mcp=['fold']\n"), None);
        assert_eq!(lists(&None, "press", true).unwrap(), None);
        // The connection runs what a skill has: any of them may bring that one along.
        let more = "skills=['fold']\nmcp=['press']\n";
        assert_ne!(with_skills(press), with_skills(more));
        assert_ne!(
            with_skills(more),
            with_skills(&format!("{more}[only]\nskills={{fold=['codex']}}\n"))
        );
        let notes = format!("always=['tidy']\n{more}");
        assert_eq!(with_skills(more), with_skills(&notes));
    }

    #[test]
    fn the_header_only_says_which_set_everybody_has() {
        let header = |more: &str| {
            let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
            Some(format!("format = 1\nrepo_id = \"{id}\"\n{more}").into_bytes())
        };
        let named = |text: &Option<Vec<u8>>| names_common(text).unwrap();
        let common = named(&header("common = \"base\"\n"));
        assert_eq!(common.as_deref(), Some("base"));
        assert_ne!(common, named(&header("common = \"other\"\n")));
        assert_ne!(common, named(&Some(b"not a header".to_vec())));
        assert_eq!(named(&None), None);
    }
}
