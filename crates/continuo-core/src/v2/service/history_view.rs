//! What changed between two versions of library entries, read from the repository history: the
//! files behind `sync.held`'s `changes` and `conflicts`, and behind the summary of an
//! acceptance.
//!
//! Nothing here quotes an encrypted entry. An entry that is encrypted in any version this
//! machine has gives file names only: its older plain text is just as private.
use super::file_view::{self, compared, readable, FileView, Unavailable, TEXT_LIMIT};
use crate::{
    v2::{
        contract::error::Code,
        diff::Differ,
        drift::connection_digest,
        effective::{self, status::SourceStop, Held, Item, Ledger, RecordIndex as Record},
        effects::{self as fx, EntryKey, Slot},
        git::publish::{logical_entry, Kept, SetName, Staging},
        secrets::sealed::Confidential,
        sync::readers::{self, Reads},
    },
    Result,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Text of conflicting files one response carries, next to the diffs `Differ` limits. What
/// comes after is marked, not shown.
const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;

type Tree = BTreeMap<String, String>;

/// One entry between two commits, as one landing sees it. `None`: not there on that side.
pub(super) struct Move {
    entry: String,
    /// Skills whose files belong to the change too: the ones a connection runs.
    runs: BTreeSet<String>,
    from: Option<String>,
    to: Option<String>,
    /// File and blob the approved version of a connection came from. Its commit does not say:
    /// that one follows the worktree its program reads, where the file may be newer already.
    live: Option<(String, String)>,
    /// What the approved version of a connection may load out of the library.
    reads: Option<Reads>,
}

/// One file that differs, by blob ID.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Differs {
    path: String,
    before: Option<String>,
    after: Option<String>,
    sealed: bool,
}

impl Differs {
    pub fn line(&self) -> String {
        let verb = match (&self.before, &self.after) {
            (None, _) => "新建",
            (_, None) => "删除",
            _ => "修改",
        };
        format!("{verb} {}", self.path)
    }
}

/// One side of a source conflict.
#[derive(Serialize)]
pub(super) struct Side {
    deleted: bool,
    files: Vec<SideFile>,
    /// The sets that name the entry on this side.
    sets: Vec<SetName>,
}

#[derive(Serialize)]
struct SideFile {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<Unavailable>,
}

#[derive(Serialize)]
pub(super) struct Conflict {
    entry: String,
    /// The same for every conflict of one stop: they are resolved together.
    version: String,
    local: Side,
    remote: Side,
    /// What keeping it does to the sets, when one side deleted it.
    keep: Option<Kept>,
}

/// Files of one logical entry, without its deletion marker.
fn files_of<'t>(
    tree: &'t Tree,
    entry: &'t str,
) -> impl Iterator<Item = (&'t String, &'t String)> + 't {
    tree.iter().filter(move |(path, _)| {
        !path.starts_with("deleted/") && logical_entry(path).as_deref() == Some(entry)
    })
}

pub(super) struct History<'a> {
    staging: &'a Staging,
    differ: Differ,
    confidential: Confidential,
    worktree: PathBuf,
    home: PathBuf,
    main: String,
    trees: BTreeMap<String, Tree>,
    /// Blob of every version of every connection file, by path and entry digest.
    connections: Option<BTreeMap<(String, String), String>>,
    left: usize,
}

impl<'a> History<'a> {
    pub fn new(staging: &'a Staging, home: &Path, worktree: &Path) -> Result<Self> {
        Ok(Self {
            staging,
            // Library files are judged entry by entry here, before any text reaches it.
            differ: Differ::new(home, Confidential::default()),
            confidential: Confidential::load(staging),
            worktree: worktree.to_path_buf(),
            home: home.to_path_buf(),
            main: staging
                .head()?
                .ok_or_else(|| Code::NotFound.err("no library commit"))?,
            trees: BTreeMap::new(),
            connections: None,
            left: RESPONSE_LIMIT,
        })
    }

    /// Where an approved connection was read from; `not_found` when this machine's history no
    /// longer has it. Other entries are exactly what their commit holds.
    fn definition(&mut self, item: Option<&Item>) -> Result<Option<(String, String)>> {
        let Some(Item::Mcp(m)) = item else {
            return Ok(None);
        };
        let known = match &mut self.connections {
            Some(known) => known,
            none => {
                let past = self.staging.past_blobs(&self.main, "mcp")?;
                let ids: Vec<&str> = past.iter().map(|(_, id)| id.as_str()).collect();
                let blobs = self.staging.blobs(&ids, TEXT_LIMIT as u64)?;
                none.insert(
                    past.into_iter()
                        .filter_map(|(path, id)| {
                            let digest = connection_digest(&path, blobs.get(&id)?);
                            Some(((path, digest), id))
                        })
                        .collect(),
                )
            }
        };
        let path = format!("mcp/{}.toml", m.id);
        let id = known
            .get(&(path.clone(), m.sha256.clone()))
            .ok_or_else(|| Code::NotFound.err("the approved connection is not in the history"))?;
        Ok(Some((path, id.clone())))
    }

    fn reads(&self, item: Option<&Item>) -> Option<Reads> {
        match item {
            Some(Item::Mcp(m)) => readers::reads(m, &self.worktree, &self.home),
            _ => None,
        }
    }

    fn load(&mut self, commit: &str) -> Result<()> {
        if !self.trees.contains_key(commit) {
            let tree = self.staging.blob_ids(commit)?;
            self.trees.insert(commit.to_owned(), tree);
        }
        Ok(())
    }

    /// A frozen entry, from what is live here to its newest candidate.
    pub fn held(&mut self, ledger: &Ledger, held: &Held) -> Result<Move> {
        let key = &held.key;
        let landing = ledger.landings.get(&key.target);
        let item =
            landing.and_then(|l| effective::items(&l.target).remove(&(key.slot, key.id.clone())));
        let live = landing.filter(|_| item.is_some()).and_then(|l| {
            l.commit_of(key.slot, &key.id)
                .map(str::to_owned)
                .or_else(|| ledger.applied.clone())
        });
        let to = held.candidate.as_ref().and(ledger.applied.clone());
        let mut runs = BTreeSet::new();
        if key.slot == Slot::Mcp {
            let bound = landing.and_then(|l| l.bound.get(&key.id));
            runs.extend(bound.into_iter().flatten().map(|b| b.skill.id.clone()));
            if let Some(commit) = &to {
                runs.extend(fx::skill_dir_ids(&connection(
                    self.staging,
                    commit,
                    &key.id,
                )?));
            }
        }
        let mut moved = Move::new(key, runs, live, to);
        moved.live = self.definition(item.as_ref())?;
        moved.reads = self.reads(item.as_ref());
        Ok(moved)
    }

    /// Entries one apply record moved. `None` when a version it names has no commit, or is not
    /// in the history any more: nothing says then what its text was.
    pub fn of_record(
        &mut self,
        paths: &crate::v2::contract::LocalPaths,
        record: &Record,
    ) -> Result<Option<Vec<Move>>> {
        let mut out = Vec::new();
        for c in &record.changes {
            if (c.from.is_some() && c.from_commit.is_none())
                || (c.to.is_some() && c.to_commit.is_none())
            {
                return Ok(None);
            }
            if c.key.slot != Slot::Mcp {
                out.push(Move::new(
                    &c.key,
                    BTreeSet::new(),
                    c.from.as_ref().and(c.from_commit.clone()),
                    c.to.as_ref().and(c.to_commit.clone()),
                ));
                continue;
            }
            let Ok(c) = c.resolve(paths) else {
                return Ok(None);
            };
            let bound = c.from_bound.iter().chain(&c.to_bound);
            let mut moved = Move::new(
                &c.key,
                bound.map(|b| b.skill.id.clone()).collect(),
                c.from.as_ref().and(c.from_commit.clone()),
                c.to.as_ref().and(c.to_commit.clone()),
            );
            match self.definition(c.from.as_ref()) {
                Ok(live) => moved.live = live,
                Err(e) if Code::NotFound.is(&e) => return Ok(None),
                Err(e) => return Err(e),
            }
            moved.reads = self.reads(c.from.as_ref());
            out.push(moved);
        }
        Ok(Some(out))
    }

    /// Every file that differs, entry by entry. When none of an entry's own files does, the
    /// sets, layouts or code that moved it are named instead.
    pub fn differs(&mut self, m: &Move) -> Result<Vec<Differs>> {
        let main = self.main.clone();
        for commit in [Some(&main), m.from.as_ref(), m.to.as_ref()]
            .into_iter()
            .flatten()
        {
            self.load(commit)?;
        }
        let none = Tree::new();
        let tree = |c: &Option<String>| c.as_ref().and_then(|c| self.trees.get(c)).unwrap_or(&none);
        let mut from = tree(&m.from).clone();
        if let Some((path, id)) = &m.live {
            from.insert(path.clone(), id.clone());
        }
        let (from, to) = (&from, tree(&m.to));
        let hidden = |entry: &str| self.confidential.covers(entry);
        // `among` decides per path whether its text stays hidden; `None` leaves the path out.
        let differing = |among: &dyn Fn(&str) -> Option<bool>| -> Vec<Differs> {
            let paths: BTreeSet<&String> = from.keys().chain(to.keys()).collect();
            paths
                .into_iter()
                .filter(|path| from.get(*path) != to.get(*path))
                .filter_map(|path| {
                    Some(Differs {
                        path: path.clone(),
                        before: from.get(path).cloned(),
                        after: to.get(path).cloned(),
                        sealed: among(path)?,
                    })
                })
                .collect()
        };
        let skills = m.runs.iter().map(|id| format!("skills/{id}"));
        let entries: BTreeSet<String> = std::iter::once(m.entry.clone()).chain(skills).collect();
        let own = differing(&|path| {
            let entry = logical_entry(path).filter(|e| entries.contains(e))?;
            (!path.starts_with("deleted/")).then(|| hidden(&entry))
        });
        if !own.is_empty() || m.from.is_none() || m.to.is_none() {
            return Ok(own);
        }
        Ok(differing(&|path| {
            let cause = path.starts_with("sets/")
                || path.starts_with("layouts/")
                || (m.reads.as_ref().is_some_and(|r| r.code(path))
                    && !path.starts_with("secrets/"));
            cause.then(|| logical_entry(path).is_none_or(|e| hidden(&e)))
        }))
    }

    /// The differences as the pages show them. Every blob is read at once.
    pub fn views(&self, all: Vec<Vec<Differs>>) -> Result<Vec<Vec<FileView>>> {
        let wanted: BTreeSet<&str> = all
            .iter()
            .flatten()
            .filter(|d| !d.sealed && !file_view::encrypted(&d.path))
            .flat_map(|d| [&d.before, &d.after])
            .flatten()
            .map(String::as_str)
            .collect();
        let blobs = self.read(wanted)?;
        Ok(all
            .iter()
            .map(|files| files.iter().map(|d| self.view(d, &blobs)).collect())
            .collect())
    }

    fn read(&self, wanted: BTreeSet<&str>) -> Result<BTreeMap<String, Vec<u8>>> {
        let ids: Vec<&str> = wanted.into_iter().collect();
        self.staging.blobs(&ids, TEXT_LIMIT as u64)
    }

    fn view(&self, d: &Differs, blobs: &BTreeMap<String, Vec<u8>>) -> FileView {
        let side = |id: &Option<String>| {
            id.as_ref()
                .map(|id| text_of(&d.path, id, d.sealed, blobs).map(str::to_owned))
        };
        compared(&d.path, side(&d.before), side(&d.after), &self.differ)
    }

    /// Both sides of every stopped source conflict, only the files that differ.
    pub fn conflicts(&mut self, stop: &SourceStop) -> Result<Vec<Conflict>> {
        let (local, remote) = (stop.local.as_str(), stop.remote.as_str());
        let main = self.main.clone();
        for commit in [main.as_str(), local, remote] {
            self.load(commit)?;
        }
        let (ours, theirs) = (&self.trees[local], &self.trees[remote]);
        let differing = |tree: &Tree, other: &Tree, entry: &str| -> Vec<(String, String)> {
            files_of(tree, entry)
                .filter(|(path, id)| other.get(*path) != Some(id))
                .map(|(path, id)| (path.clone(), id.clone()))
                .collect()
        };
        let mut rows = Vec::new();
        for entry in &stop.conflicts {
            rows.push((
                entry,
                self.confidential.covers(entry),
                [(ours, theirs), (theirs, ours)].map(|(tree, other)| {
                    (
                        files_of(tree, entry).next().is_none(),
                        differing(tree, other, entry),
                    )
                }),
            ));
        }
        let wanted = rows
            .iter()
            .filter(|(_, sealed, _)| !sealed)
            .flat_map(|(_, _, sides)| sides.iter().flat_map(|(_, files)| files))
            .filter(|(path, _)| !file_view::encrypted(path))
            .map(|(_, id)| id.as_str())
            .collect();
        let blobs = self.read(wanted)?;
        let (differ, left) = (&self.differ, &mut self.left);
        let mut rows = rows
            .iter()
            .map(|(entry, sealed, sides)| {
                let [local, remote] = sides.each_ref().map(|(deleted, files)| Side {
                    sets: Vec::new(),
                    deleted: *deleted,
                    files: files
                        .iter()
                        .map(|(path, id)| {
                            let text = text_of(path, id, *sealed, &blobs)
                                .map(|t| differ.screen(t))
                                .and_then(|t| match t.len() <= *left {
                                    true => {
                                        *left -= t.len();
                                        Ok(t)
                                    }
                                    false => Err(Unavailable::TooLarge),
                                });
                            SideFile {
                                path: path.clone(),
                                unavailable: text.as_ref().err().copied(),
                                text: text.ok(),
                            }
                        })
                        .collect(),
                });
                Conflict {
                    entry: (*entry).clone(),
                    version: stop.stamp.clone(),
                    local,
                    remote,
                    keep: None,
                }
            })
            .collect::<Vec<_>>();
        for row in &mut rows {
            let staging = self.staging;
            row.local.sets = staging.sets_naming(local, &row.entry)?;
            row.remote.sets = staging.sets_naming(remote, &row.entry)?;
            row.keep = (staging.kept(local, remote, &row.entry)?).map(|(_, kept)| kept);
        }
        Ok(rows)
    }
}

/// Fields of a connection as its file has them at `commit`.
pub(super) fn connection(staging: &Staging, commit: &str, id: &str) -> Result<serde_json::Value> {
    let bytes = staging.show(commit, &format!("mcp/{id}.toml"))?;
    Ok(bytes
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default())
}

/// Text of a blob; one that was left out of the read is too large.
fn text_of<'b>(
    path: &str,
    id: &str,
    sealed: bool,
    blobs: &'b BTreeMap<String, Vec<u8>>,
) -> std::result::Result<&'b str, Unavailable> {
    if sealed || file_view::encrypted(path) {
        return Err(Unavailable::Encrypted);
    }
    match blobs.get(id) {
        Some(bytes) => readable(path, bytes),
        None => Err(Unavailable::TooLarge),
    }
}

impl Move {
    fn new(
        key: &EntryKey,
        runs: BTreeSet<String>,
        from: Option<String>,
        to: Option<String>,
    ) -> Self {
        Self {
            entry: key.logical(),
            runs,
            from,
            to,
            live: None,
            reads: None,
        }
    }
}

/// What a decision is about: everything accepting an entry would accept
/// (`Engine::accepted_with`), each with its approved version, its candidate and whether the
/// candidate removes it.
pub(super) fn version(ledger: &Ledger, accepted: &BTreeSet<EntryKey>) -> Result<String> {
    let rows: Vec<_> = accepted
        .iter()
        .filter_map(|k| ledger.held(k))
        .map(|h| (&h.key, &h.base, &h.candidate, h.candidate.is_none()))
        .collect();
    crate::v2::contract::digest_json(&rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::{
        contract::LegacyDirs, git::control::Git, library::Library, service::ServiceEnv,
    };
    use serde_json::{json, Value};

    struct Lab {
        _tmp: tempfile::TempDir,
        home: std::path::PathBuf,
        staging: Staging,
    }

    impl Lab {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().canonicalize().unwrap().join("home");
            std::fs::create_dir(&home).unwrap();
            let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
            let lock = env.lock().unwrap();
            staging.init(&lock).unwrap();
            let id = uuid::Uuid::new_v4().to_string();
            staging
                .commit(&lock, &Library::init_changeset(&id, "common").unwrap())
                .unwrap();
            Self {
                _tmp: tmp,
                home,
                staging,
            }
        }

        fn git(&self, args: &[&str], input: Option<&[u8]>) -> String {
            let out = Git::default().run(self.staging.dir(), args, input).unwrap();
            String::from_utf8(out).unwrap().trim().to_owned()
        }

        /// Moves `main` by one commit; `None` removes the file.
        fn commit(&self, files: &[(&str, Option<&[u8]>)]) -> String {
            let parent = self.git(&["rev-parse", "main"], None);
            self.git(&["read-tree", &parent], None);
            for (path, bytes) in files {
                match bytes {
                    Some(bytes) => {
                        let oid = self.git(
                            &["hash-object", "-w", "--stdin", "--no-filters"],
                            Some(bytes),
                        );
                        self.git(
                            &["update-index", "--add", "--cacheinfo", "100644", &oid, path],
                            None,
                        );
                    }
                    // `--force-remove` wants a worktree; `--index-info` does not.
                    None => {
                        let row = format!("0 {}\t{path}\n", "0".repeat(40));
                        self.git(&["update-index", "--index-info"], Some(row.as_bytes()));
                    }
                }
            }
            let tree = self.git(&["write-tree"], None);
            let next = self.git(
                &["commit-tree", &tree, "-p", &parent, "-m", "edit: fixture"],
                None,
            );
            self.git(&["update-ref", "refs/heads/main", &next, &parent], None);
            next
        }

        fn history(&self) -> History<'_> {
            History::new(&self.staging, &self.home, &self.home.join("library")).unwrap()
        }
    }

    fn moved(id: &str, from: &str, to: &str) -> Move {
        Move::new(
            &EntryKey::new("claude-code", Slot::Always, id),
            BTreeSet::new(),
            Some(from.to_owned()),
            Some(to.to_owned()),
        )
    }

    fn stop(entry: &str, local: &str, remote: &str) -> SourceStop {
        SourceStop {
            local: local.to_owned(),
            remote: remote.to_owned(),
            stamp: "seen".into(),
            conflicts: BTreeSet::from([entry.to_owned()]),
            drafts: BTreeSet::new(),
        }
    }

    fn shown(history: &mut History<'_>, m: &Move) -> Value {
        let files = history.differs(m).unwrap();
        json!(history.views(vec![files]).unwrap()[0])
    }

    /// Encrypting an entry does not make its older plain text public: whichever two versions
    /// are compared, an entry encrypted in one of them or in `main` gives names only.
    #[test]
    fn an_entry_encrypted_in_any_version_gives_names_only() {
        let lab = Lab::new();
        let one = lab.commit(&[("notes/a.md", Some(b"first private words\n"))]);
        let two = lab.commit(&[("notes/a.md", Some(b"second private words\n"))]);

        let mut history = lab.history();
        let open = shown(&mut history, &moved("a", &one, &two));
        let diff = open[0]["diff"].as_str().unwrap();
        assert!(
            diff.contains("-first private words") && diff.contains("+second private words"),
            "{diff}"
        );
        let conflict = json!(history.conflicts(&stop("notes/a", &one, &two)).unwrap());
        assert_eq!(
            conflict[0]["local"]["files"][0]["text"],
            "first private words\n"
        );
        assert_eq!(conflict[0]["version"], "seen");

        // Credentials and this machine's home are left out of both sides.
        let token = format!("ghp_{}", "a".repeat(36));
        let own = |word: &str| format!("{word} {token} in {}/work\n", lab.home.display());
        let (three, four) = (own("three"), own("four"));
        let three = lab.commit(&[("notes/a.md", Some(three.as_bytes()))]);
        let four = lab.commit(&[("notes/a.md", Some(four.as_bytes()))]);
        let mut history = lab.history();
        let conflict = json!(history.conflicts(&stop("notes/a", &three, &four)).unwrap());
        let diff = shown(&mut history, &moved("a", &three, &four));
        assert_eq!(
            conflict[0]["remote"]["files"][0]["text"],
            "four [redacted] in ~/work\n"
        );
        for shown in [conflict.to_string(), diff.to_string()] {
            assert!(!shown.contains(&token), "{shown}");
            assert!(!shown.contains(lab.home.to_str().unwrap()), "{shown}");
        }

        let sealed = lab.commit(&[
            ("notes/a.md", None),
            ("notes/a.md.age", Some(b"ciphertext")),
        ]);
        let mut history = lab.history();
        let m = moved("a", &one, &sealed);
        let lines: Vec<String> = history
            .differs(&m)
            .unwrap()
            .iter()
            .map(Differs::line)
            .collect();
        assert_eq!(lines, ["删除 notes/a.md", "新建 notes/a.md.age"]);
        for m in [m, moved("a", &one, &two)] {
            let hidden = shown(&mut history, &m);
            assert!(!hidden.to_string().contains("private words"), "{hidden}");
            for file in hidden.as_array().unwrap() {
                assert_eq!(file["unavailable"], "encrypted", "{hidden}");
                assert!(file.get("diff").is_none(), "{hidden}");
            }
        }
        for remote in [&two, &sealed] {
            let conflict = json!(history.conflicts(&stop("notes/a", &one, remote)).unwrap());
            assert!(
                !conflict.to_string().contains("private words"),
                "{conflict}"
            );
            for side in ["local", "remote"] {
                for file in conflict[0][side]["files"].as_array().unwrap() {
                    assert_eq!(file["unavailable"], "encrypted", "{conflict}");
                }
            }
        }
    }

    #[test]
    fn a_response_stops_carrying_text_at_its_limit_and_says_so() {
        let lab = Lab::new();
        let big = "x\n".repeat(TEXT_LIMIT);
        let one = lab.commit(&[
            ("skills/a/SKILL.md", Some(b"one\n")),
            ("skills/a/icon", Some(&[0xff, 0xfe, 0])),
        ]);
        let two = lab.commit(&[
            ("skills/a/SKILL.md", Some(b"two\n")),
            ("skills/a/icon", Some(&[0xff, 0xfe, 1])),
            ("skills/a/table", Some(big.as_bytes())),
        ]);
        let m = Move::new(
            &EntryKey::new("claude-code", Slot::Skill, "a"),
            BTreeSet::new(),
            Some(one.clone()),
            Some(two.clone()),
        );
        let mut history = lab.history();
        let all = shown(&mut history, &m);
        assert!(all[0]["diff"].as_str().unwrap().contains("+two"), "{all}");
        assert_eq!(all[1]["unavailable"], "binary", "{all}");
        assert_eq!(all[2]["change"], "create", "{all}");
        assert_eq!(all[2]["unavailable"], "too_large", "{all}");

        history.left = 3;
        let sides = json!(history.conflicts(&stop("skills/a", &one, &two)).unwrap());
        assert_eq!(sides[0]["local"]["files"][0]["unavailable"], "too_large");
        assert_eq!(sides[0]["remote"]["files"].as_array().unwrap().len(), 3);
    }

    /// When nothing in the entry itself moved, the list that dropped or added it is named.
    #[test]
    fn a_change_made_only_by_a_set_names_the_set() {
        let lab = Lab::new();
        let one = lab.commit(&[("notes/a.md", Some(b"same\n"))]);
        let two = lab.commit(&[("sets/common.toml", Some(b"always = [\"a\"]\n"))]);
        let files = shown(&mut lab.history(), &moved("a", &one, &two));
        assert_eq!(files.as_array().unwrap().len(), 1, "{files}");
        assert_eq!(files[0]["path"], "sets/common.toml", "{files}");
    }
}
