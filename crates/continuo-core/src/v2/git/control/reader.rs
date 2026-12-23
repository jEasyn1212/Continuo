//! Reading objects without a process per question.
//!
//! One `git cat-file --batch-check` and one `--batch` answer everything a call asks about
//! commits, trees and blobs of a repository. Inside [`reading`] (one service call) they stay
//! open and what was read is kept: an object ID names the same bytes forever, so a tree or a
//! blob is read once. Names that move (`refs/heads/main`, a worktree's `HEAD`) are never kept;
//! Git looks them up again for every question. Outside [`reading`] a reader lives for one
//! question.
//!
//! Nothing is taken on trust: every reply has to name the object that was asked for, with the
//! expected type, a size within the limit, exactly that many bytes and nothing after them.
//! Anything else, a timeout or a cancelled call ends the process and is an error.
use super::{failure, plumbing::Entry, Git};
use crate::{v2::contract::Code, Result};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

/// Commits looked up one by one before the rest of a history is read with one `rev-list`.
const WALK: usize = 64;
/// `rev-list --parents` of a whole history: far more than a library ever has.
const HISTORY_LIMIT: usize = 64 * 1024 * 1024;
/// Blob bytes kept for the length of a call.
const KEPT: usize = 32 * 1024 * 1024;
/// Tree entries kept; past it they are forgotten and read again.
const ENTRIES: usize = 256 * 1024;
/// Names written before their replies are read. Always fits an empty pipe, so neither side can
/// wait for the other.
const ASK: usize = 4096;
/// Commands that neither remove objects nor change how they are found. Any other one ends the
/// open processes.
const HARMLESS: [&str; 21] = [
    "cat-file",
    "checkout",
    "commit-tree",
    "config",
    "diff-tree",
    "hash-object",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "merge-base",
    "merge-tree",
    "push",
    "read-tree",
    "rev-list",
    "rev-parse",
    "show-ref",
    "status",
    "update-index",
    "update-ref",
    "write-tree",
];

thread_local! {
    static OPEN: RefCell<Option<Vec<Reader>>> = const { RefCell::new(None) };
}

/// Keep the readers of `call` open until it returns. Nested calls share the outer ones.
pub(crate) fn reading<T>(call: impl FnOnce() -> T) -> T {
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            OPEN.set(None);
        }
    }
    if OPEN.with_borrow(Option::is_some) {
        return call();
    }
    OPEN.set(Some(Vec::new()));
    let _close = Close;
    call()
}

/// Ask about the repository at `dir`.
pub(crate) fn read<T>(
    git: &Git,
    dir: &Path,
    ask: impl FnOnce(&mut Reader) -> Result<T>,
) -> Result<T> {
    // Taken out while in use, so a question inside a question gets a reader of its own.
    let kept = OPEN.with_borrow_mut(|open| {
        let open = open.as_mut()?;
        let at = open.iter().position(|r| r.dir == dir)?;
        Some(open.swap_remove(at))
    });
    let mut reader = kept.unwrap_or_else(|| Reader::new(dir));
    reader.git = git.clone();
    let result = ask(&mut reader);
    OPEN.with_borrow_mut(|open| {
        if let Some(open) = open {
            open.push(reader);
        }
    });
    result
}

/// `command` is about to run somewhere: see [`HARMLESS`].
pub(super) fn before(command: &str) {
    if !HARMLESS.contains(&command) {
        OPEN.with_borrow_mut(|open| {
            for reader in open.iter_mut().flatten() {
                reader.end();
            }
        });
    }
}

fn unexpected() -> crate::Error {
    Code::GitFailed.err("unexpected cat-file output")
}

fn is_oid(name: &str) -> bool {
    matches!(name.len(), 40 | 64) && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A parsed commit object.
#[derive(Debug)]
pub(crate) struct Commit {
    pub tree: String,
    pub parents: Vec<String>,
    /// Committer date.
    pub time: u64,
    pub message: String,
}

impl Commit {
    fn parse(raw: &[u8]) -> Result<Self> {
        let raw = String::from_utf8_lossy(raw);
        let (header, message) = raw.split_once("\n\n").unwrap_or((&raw, ""));
        let field = |name| header.lines().filter_map(move |l| l.strip_prefix(name));
        let tree = field("tree ").next().unwrap_or_default().to_owned();
        let parents: Vec<String> = field("parent ").map(str::to_owned).collect();
        if !is_oid(&tree) || !parents.iter().all(|p| is_oid(p)) {
            return Err(Code::GitFailed.err("unexpected commit object"));
        }
        // `committer Name <mail> <seconds> <zone>`
        let time = field("committer ")
            .next()
            .and_then(|l| l.rsplit(' ').nth(1)?.parse().ok())
            .unwrap_or_default();
        Ok(Self {
            tree,
            parents,
            time,
            message: message.to_owned(),
        })
    }
}

/// `<oid> <type> <size>`, `None` for `<name> missing`.
#[derive(Debug, PartialEq, Eq)]
struct Header {
    oid: String,
    kind: String,
    size: u64,
}

impl Header {
    fn parse(line: &[u8]) -> Result<Option<Self>> {
        let line = std::str::from_utf8(line).map_err(|_| unexpected())?;
        if line.ends_with(" missing") || line.ends_with(" ambiguous") {
            return Ok(None);
        }
        let fields: Vec<&str> = line.split(' ').collect();
        let [oid, kind, size] = fields[..] else {
            return Err(unexpected());
        };
        if !is_oid(oid) {
            return Err(unexpected());
        }
        Ok(Some(Self {
            oid: oid.to_owned(),
            kind: kind.to_owned(),
            size: size.parse().map_err(|_| unexpected())?,
        }))
    }
}

/// The objects and the history of one repository.
pub(crate) struct Reader {
    git: Git,
    dir: PathBuf,
    info: Option<super::Batch>,
    contents: Option<super::Batch>,
    /// Commits seen in this repository. Forgotten with the processes: a command that can
    /// remove objects may have removed one.
    commits: HashMap<String, Rc<Commit>>,
    parents: HashMap<String, Rc<[String]>>,
    /// Entries below a tree object, with paths relative to it.
    trees: HashMap<String, Rc<Vec<Entry>>>,
    listed: usize,
    blobs: HashMap<String, Rc<Vec<u8>>>,
    kept: usize,
    /// Digests of whole checks that passed on immutable objects ([`Reader::passed`]).
    passed: HashSet<String>,
}

impl Reader {
    fn new(dir: &Path) -> Self {
        Self {
            git: Git::default(),
            dir: dir.to_owned(),
            info: None,
            contents: None,
            commits: HashMap::new(),
            parents: HashMap::new(),
            trees: HashMap::new(),
            listed: 0,
            blobs: HashMap::new(),
            kept: 0,
            passed: HashSet::new(),
        }
    }

    fn end(&mut self) {
        self.info = None;
        self.contents = None;
        self.commits.clear();
        self.parents.clear();
    }

    /// Whether the check named by `digest` already passed in this call. The digest has to cover
    /// everything the check reads: object IDs and the settings it was given.
    pub fn passed(&self, digest: &str) -> bool {
        self.passed.contains(digest)
    }

    pub fn pass(&mut self, digest: String) {
        self.passed.insert(digest);
    }

    /// Type and size of each name, `None` when there is no such object.
    fn info(&mut self, names: &[&str]) -> Result<Vec<Option<Header>>> {
        let mut found = Vec::with_capacity(names.len());
        for names in portions(names)? {
            let limit = names.iter().map(|n| n.len() + 128).sum();
            let replies = self.ask(false, names, limit, |bytes, count| {
                let mut at = 0;
                let mut replies = Vec::with_capacity(count);
                while replies.len() < count {
                    let Some(end) = bytes[at..].iter().position(|&b| b == b'\n') else {
                        return Ok(None);
                    };
                    replies.push(Header::parse(&bytes[at..at + end])?);
                    at += end + 1;
                }
                Ok(Some((replies, at)))
            })?;
            found.extend(replies);
        }
        Ok(found)
    }

    /// The bytes of `oids`, all of type `kind`, together at most `limit` bytes.
    fn contents(&mut self, oids: &[&str], kind: &str, limit: usize) -> Result<Vec<Vec<u8>>> {
        let mut found = Vec::with_capacity(oids.len());
        for oids in portions(oids)? {
            // Header lines are short; leave room for them on top of the content.
            let room = limit.saturating_add(oids.len() * 128);
            let replies = self.ask(true, oids, room, |bytes, count| {
                contents(bytes, &oids[..count], kind)
            })?;
            found.extend(replies);
        }
        Ok(found)
    }

    /// One exchange. `parse` gets everything received so far and answers `None` until the
    /// replies are complete.
    fn ask<T>(
        &mut self,
        content: bool,
        names: &[&str],
        limit: usize,
        parse: impl Fn(&[u8], usize) -> Result<Option<(T, usize)>>,
    ) -> Result<T> {
        let slot = match content {
            true => &mut self.contents,
            false => &mut self.info,
        };
        // Taken out: whatever goes wrong below, a process in an unknown state is not asked
        // again.
        let mut batch = match slot.take() {
            Some(batch) => batch,
            None => {
                let mode = if content { "--batch" } else { "--batch-check" };
                super::Batch::start(&self.dir, &["cat-file", mode])?
            }
        };
        let mut input = names.join("\n");
        input.push('\n');
        let replies = batch.exchange(&self.git, input.as_bytes(), limit, |bytes| {
            parse(bytes, names.len())
        })?;
        *slot = Some(batch);
        Ok(replies)
    }

    /// The commit `name` stands for now, `None` when there is none.
    pub fn commit_id(&mut self, name: &str) -> Result<Option<String>> {
        if self.commits.contains_key(name) {
            return Ok(Some(name.to_owned()));
        }
        let spec = format!("{name}^{{commit}}");
        let found = self.info(&[&spec])?.pop().flatten();
        Ok(found.filter(|h| h.kind == "commit").map(|h| h.oid))
    }

    pub fn commit(&mut self, oid: &str) -> Result<Rc<Commit>> {
        self.load(&[oid])?;
        Ok(self.commits[oid].clone())
    }

    fn load(&mut self, oids: &[&str]) -> Result<()> {
        let new: Vec<&str> = oids
            .iter()
            .copied()
            .filter(|o| !self.commits.contains_key(*o))
            .collect();
        if new.iter().any(|o| !is_oid(o)) {
            return Err(Code::GitFailed.err("a commit is named by its full ID"));
        }
        let limit = self.git.output_limit();
        for (oid, raw) in new.iter().zip(self.contents(&new, "commit", limit)?) {
            let commit = Commit::parse(&raw)?;
            self.parents
                .insert((*oid).to_owned(), commit.parents.clone().into());
            self.commits.insert((*oid).to_owned(), Rc::new(commit));
        }
        Ok(())
    }

    /// Tree ID of a commit or tree.
    pub fn tree_id(&mut self, treeish: &str) -> Result<String> {
        if let Some(commit) = self.commits.get(treeish) {
            return Ok(commit.tree.clone());
        }
        let spec = format!("{treeish}^{{tree}}");
        match self.info(&[&spec])?.pop().flatten() {
            Some(h) if h.kind == "tree" => Ok(h.oid),
            _ => Err(Code::GitFailed.err("the repository has no such tree")),
        }
    }

    /// Every non-tree entry of `treeish`, recursively, in Git's order.
    pub fn entries(&mut self, treeish: &str) -> Result<Rc<Vec<Entry>>> {
        let tree = self.tree_id(treeish)?;
        self.below(&tree, 0)
    }

    fn below(&mut self, tree: &str, depth: usize) -> Result<Rc<Vec<Entry>>> {
        if let Some(entries) = self.trees.get(tree) {
            return Ok(entries.clone());
        }
        if depth > 128 {
            return Err(Code::GitFailed.err("repository tree is nested too deeply"));
        }
        let limit = self.git.output_limit();
        let raw = self.contents(&[tree], "tree", limit)?.remove(0);
        let mut entries = Vec::new();
        // Bounds the listing like the output cap of `ls-tree`: a few small trees that contain
        // each other over and over can name any number of files.
        let mut listed = 0usize;
        let mut add = |entry: Entry| -> Result<()> {
            listed += entry.path.len() + entry.oid.len() + 16;
            if listed > limit {
                return Err(Code::GitFailed.err("git ls-tree exceeded the output limit"));
            }
            entries.push(entry);
            Ok(())
        };
        for (mode, name, oid) in tree_records(&raw, tree.len() / 2)? {
            if mode != "040000" {
                add(Entry {
                    mode: mode.to_owned(),
                    oid,
                    path: name,
                })?;
                continue;
            }
            for e in self.below(&oid, depth + 1)?.iter() {
                add(Entry {
                    mode: e.mode.clone(),
                    oid: e.oid.clone(),
                    path: format!("{name}/{}", e.path),
                })?;
            }
        }
        let entries = Rc::new(entries);
        if self.listed + entries.len() > ENTRIES {
            self.trees.clear();
            self.listed = 0;
        }
        self.listed += entries.len();
        self.trees.insert(tree.to_owned(), entries.clone());
        Ok(entries)
    }

    /// Blobs of at most `max` bytes; a larger one is not read and is absent.
    pub fn blobs(&mut self, oids: &[&str], max: u64) -> Result<HashMap<String, Rc<Vec<u8>>>> {
        let wanted: BTreeSet<&str> = oids.iter().copied().collect();
        let mut found = HashMap::with_capacity(wanted.len());
        let mut new = Vec::new();
        for oid in wanted {
            match self.blobs.get(oid) {
                Some(bytes) if bytes.len() as u64 <= max => {
                    found.insert(oid.to_owned(), bytes.clone());
                }
                Some(_) => {}
                None => new.push(oid),
            }
        }
        let mut batch: Vec<&str> = Vec::new();
        let mut total = 0u64;
        let budget = (self.git.output_limit() / 2).max(1) as u64;
        let sizes = self.info(&new)?;
        let mut turns: Vec<(Vec<&str>, u64)> = Vec::new();
        for (oid, info) in new.into_iter().zip(sizes) {
            let info = info
                .filter(|h| h.kind == "blob" && h.oid == oid)
                .ok_or_else(|| Code::GitFailed.err("object is missing or is not a blob"))?;
            if info.size > max {
                continue;
            }
            if total + info.size > budget && !batch.is_empty() {
                turns.push((std::mem::take(&mut batch), std::mem::take(&mut total)));
            }
            batch.push(oid);
            total += info.size;
        }
        turns.push((batch, total));
        for (oids, total) in turns {
            // The sizes just reported: more than that is refused.
            for (oid, bytes) in oids
                .iter()
                .zip(self.contents(&oids, "blob", total as usize)?)
            {
                let bytes = Rc::new(bytes);
                if self.kept + bytes.len() <= KEPT {
                    self.kept += bytes.len();
                    self.blobs.insert((*oid).to_owned(), bytes.clone());
                }
                found.insert((*oid).to_owned(), bytes);
            }
        }
        Ok(found)
    }

    /// Parents of `oid`. `looked` counts the commits a walk read one by one; a long history is
    /// read in one go instead.
    fn parents_of(&mut self, oid: &str, tip: &str, looked: &mut usize) -> Result<Rc<[String]>> {
        if let Some(parents) = self.parents.get(oid) {
            return Ok(parents.clone());
        }
        *looked += 1;
        if *looked > WALK {
            let args = ["rev-list", "--parents", tip, "--"];
            let git = self.git.with_output_limit(HISTORY_LIMIT);
            let out = git.output(&self.dir, &args, None, &[])?;
            if !out.status.success() {
                return Err(failure(&args, &out));
            }
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut ids = line.split(' ').map(str::to_owned);
                if let Some(commit) = ids.next() {
                    self.parents.insert(commit, ids.collect());
                }
            }
            return self
                .parents
                .get(oid)
                .cloned()
                .ok_or_else(|| Code::GitFailed.err("the history is incomplete"));
        }
        self.load(&[oid])?;
        Ok(self.parents[oid].clone())
    }

    /// Visit `tip` and everything below it until `visit` answers false. Fails when a commit is
    /// missing.
    fn walk(&mut self, tip: &str, mut visit: impl FnMut(&str, &[String]) -> bool) -> Result<()> {
        let mut seen: HashSet<String> = HashSet::from([tip.to_owned()]);
        let mut next = vec![tip.to_owned()];
        let mut looked = 0;
        while let Some(oid) = next.pop() {
            let parents = self.parents_of(&oid, tip, &mut looked)?;
            if !visit(&oid, &parents) {
                return Ok(());
            }
            for parent in parents.iter() {
                if seen.insert(parent.clone()) {
                    next.push(parent.clone());
                }
            }
        }
        Ok(())
    }

    fn reach(&mut self, tip: &str) -> Result<HashSet<String>> {
        let mut all = HashSet::new();
        self.walk(tip, |oid, _| all.insert(oid.to_owned()))?;
        Ok(all)
    }

    /// The commit `name` stands for now; it has to exist.
    pub fn known(&mut self, name: &str) -> Result<String> {
        self.commit_id(name)?
            .ok_or_else(|| Code::GitFailed.err("a commit is missing from the staging repository"))
    }

    /// `git merge-base --is-ancestor`.
    pub fn is_ancestor(&mut self, base: &str, tip: &str) -> Result<bool> {
        let (base, tip) = (self.known(base)?, self.known(tip)?);
        let mut found = false;
        self.walk(&tip, |oid, _| {
            found = oid == base;
            !found
        })?;
        Ok(found)
    }

    /// Commits without a parent below `tip`.
    pub fn roots(&mut self, tip: &str) -> Result<Vec<String>> {
        let tip = self.known(tip)?;
        let mut roots = Vec::new();
        self.walk(&tip, |oid, parents| {
            if parents.is_empty() {
                roots.push(oid.to_owned());
            }
            true
        })?;
        Ok(roots)
    }

    /// `git merge-base --all`: common ancestors that are not below another one.
    pub fn merge_bases(&mut self, one: &str, other: &str) -> Result<Vec<String>> {
        let (one, other) = (self.known(one)?, self.known(other)?);
        if one == other {
            return Ok(vec![one]);
        }
        let (left, right) = (self.reach(&one)?, self.reach(&other)?);
        let mut best: BTreeSet<String> = left.intersection(&right).cloned().collect();
        // Every proper ancestor of a common ancestor is one as well, and a parent of one.
        let below: Vec<String> = best
            .iter()
            .flat_map(|oid| self.parents[oid].iter().cloned())
            .collect();
        for oid in below {
            best.remove(&oid);
        }
        Ok(best.into_iter().collect())
    }

    /// Commits reachable from `tip` and not from `base`, parents before children.
    pub fn range(&mut self, base: Option<&str>, tip: &str) -> Result<Vec<String>> {
        let tip = self.known(tip)?;
        let known = match base {
            Some(base) => {
                let base = self.known(base)?;
                if base == tip {
                    return Ok(Vec::new());
                }
                self.reach(&base)?
            }
            None => HashSet::new(),
        };
        if known.contains(&tip) {
            return Ok(Vec::new());
        }
        let mut order = Vec::new();
        let mut seen = HashSet::from([tip.clone()]);
        let mut looked = 0;
        // Depth first; a commit is listed once its parents are.
        let mut path = vec![(tip.clone(), 0)];
        while let Some((oid, at)) = path.pop() {
            let parents = self.parents_of(&oid, &tip, &mut looked)?;
            match parents.get(at) {
                Some(parent) => {
                    path.push((oid, at + 1));
                    if !known.contains(parent) && seen.insert(parent.clone()) {
                        path.push((parent.clone(), 0));
                    }
                }
                None => order.push(oid),
            }
        }
        Ok(order)
    }
}

/// Split into portions of at most [`ASK`] bytes, one name per line.
fn portions<'a>(names: &'a [&'a str]) -> Result<Vec<&'a [&'a str]>> {
    let mut portions = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, name) in names.iter().enumerate() {
        if name.is_empty() || name.len() >= ASK || name.bytes().any(|b| b < b' ' || b == 0x7f) {
            return Err(Code::InvalidParams.err("invalid revision"));
        }
        if size + name.len() + 1 > ASK {
            portions.push(&names[start..i]);
            (start, size) = (i, 0);
        }
        size += name.len() + 1;
    }
    if start < names.len() {
        portions.push(&names[start..]);
    }
    Ok(portions)
}

/// Replies of `--batch` to `oids`: header, content and a line feed each.
fn contents(bytes: &[u8], oids: &[&str], kind: &str) -> Result<Option<(Vec<Vec<u8>>, usize)>> {
    let mut at = 0;
    let mut spans = Vec::with_capacity(oids.len());
    for oid in oids {
        let Some(end) = bytes[at..].iter().position(|&b| b == b'\n') else {
            return Ok(None);
        };
        let header = Header::parse(&bytes[at..at + end])?
            .filter(|h| h.oid == *oid && h.kind == kind)
            .ok_or_else(|| Code::GitFailed.err(format!("object is missing or is not a {kind}")))?;
        let start = at + end + 1;
        let size = usize::try_from(header.size).map_err(|_| unexpected())?;
        let Some(stop) = start.checked_add(size).filter(|stop| *stop < bytes.len()) else {
            return Ok(None);
        };
        if bytes[stop] != b'\n' {
            return Err(unexpected());
        }
        spans.push(start..stop);
        at = stop + 1;
    }
    let contents = spans.into_iter().map(|s| bytes[s].to_vec()).collect();
    Ok(Some((contents, at)))
}

/// Records of a tree object: `<mode> <name>\0<raw ID>`, with the mode as `ls-tree` prints it.
fn tree_records(raw: &[u8], id: usize) -> Result<Vec<(&'static str, String, String)>> {
    let bad = || Code::GitFailed.err("unexpected tree object");
    let mut records = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let nul = rest.iter().position(|&b| b == 0).ok_or_else(bad)?;
        let space = rest[..nul]
            .iter()
            .position(|&b| b == b' ')
            .ok_or_else(bad)?;
        let mode = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|m| u32::from_str_radix(m, 8).ok())
            .ok_or_else(bad)?;
        let name = std::str::from_utf8(&rest[space + 1..nul])
            .map_err(|_| Code::GitFailed.err("repository tree has a non-UTF-8 path"))?;
        let oid = rest.get(nul + 1..nul + 1 + id).ok_or_else(bad)?;
        // Git's own reading of a mode.
        let mode = match mode & 0o170000 {
            0o100000 if mode & 0o100 != 0 => "100755",
            0o100000 => "100644",
            0o120000 => "120000",
            0o040000 => "040000",
            _ => "160000",
        };
        records.push((
            mode,
            name.to_owned(),
            oid.iter().map(|b| format!("{b:02x}")).collect(),
        ));
        rest = &rest[nul + 1 + id..];
    }
    Ok(records)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::v2::contract::cancel::{scope, with_deadline, Cancel};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    struct Repo {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        git: Git,
    }

    impl Repo {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().canonicalize().unwrap().join("repo");
            fs::create_dir(&dir).unwrap();
            let git = Git::default();
            git.run(&dir, &["init", "-q", "--initial-branch=main"], None)
                .unwrap();
            Self {
                _tmp: tmp,
                dir,
                git,
            }
        }

        fn text(&self, args: &[&str]) -> String {
            let out = self.git.run(&self.dir, args, None).unwrap();
            String::from_utf8(out).unwrap().trim_end().to_owned()
        }

        /// A commit of the index with these parents.
        fn commit(&self, parents: &[&str], files: &[(&str, &str)]) -> String {
            for (path, text) in files {
                let path = self.dir.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            self.text(&["add", "-A"]);
            let tree = self.text(&["write-tree"]);
            let mut args = vec!["commit-tree", &tree, "-m", "paper"];
            for parent in parents {
                args.extend(["-p", parent]);
            }
            self.text(&args)
        }

        fn ask<T>(&self, ask: impl FnOnce(&mut Reader) -> Result<T>) -> Result<T> {
            read(&self.git, &self.dir, ask)
        }

        fn lines(&self, args: &[&str]) -> BTreeSet<String> {
            self.text(args).lines().map(str::to_owned).collect()
        }
    }

    /// Everything the reader answers is what the Git command it replaces prints.
    #[test]
    fn the_same_answers_as_git() {
        let repo = Repo::new();
        #[cfg(unix)]
        std::os::unix::fs::symlink("b.md", repo.dir.join("link")).unwrap();
        fs::write(repo.dir.join("run.sh"), "run\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(repo.dir.join("run.sh"), fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        // `a.md` sorts between the directory `a` and its files.
        let files = [
            ("a/x.md", "x"),
            ("a.md", "a"),
            ("a/b/c.md", ""),
            ("纸.md", "折\n"),
        ];
        let root = repo.commit(&[], &files);
        let left = repo.commit(&[&root], &[("left.md", "l")]);
        let right = repo.commit(&[&root], &[("right.md", "r")]);
        let one = repo.commit(&[&left, &right], &[("one.md", "1")]);
        let two = repo.commit(&[&right, &left], &[("two.md", "2")]);
        let tip = repo.commit(&[&one], &[("tip.md", "t")]);
        let alien = repo.commit(&[], &[("alien.md", "t")]);
        let all = [&root, &left, &right, &one, &two, &tip, &alien];
        reading(|| {
            for a in all {
                let listed = repo
                    .git
                    .run(&repo.dir, &["ls-tree", "-rz", a], None)
                    .unwrap();
                let listed: Vec<String> = String::from_utf8(listed)
                    .unwrap()
                    .split_terminator('\0')
                    .map(str::to_owned)
                    .collect();
                let entries = repo.ask(|r| r.entries(a)).unwrap();
                let entries: Vec<String> = entries
                    .iter()
                    .map(|e| format!("{} blob {}\t{}", e.mode, e.oid, e.path))
                    .collect();
                assert_eq!(entries, listed);
                let tree = repo.text(&["rev-parse", &format!("{a}^{{tree}}")]);
                assert_eq!(repo.ask(|r| r.tree_id(a)).unwrap(), tree);
                let roots: BTreeSet<String> =
                    repo.ask(|r| r.roots(a)).unwrap().into_iter().collect();
                assert_eq!(roots, repo.lines(&["rev-list", "--max-parents=0", a]));
                let time = repo.text(&["log", "-1", "--format=%ct", a]);
                assert_eq!(repo.ask(|r| r.commit(a)).unwrap().time.to_string(), time);
                for b in all {
                    let git = ["merge-base", "--all", a, b];
                    let out = repo.git.output(&repo.dir, &git, None, &[]).unwrap();
                    let bases: BTreeSet<String> = String::from_utf8(out.stdout)
                        .unwrap()
                        .lines()
                        .map(str::to_owned)
                        .collect();
                    let found = repo.ask(|r| r.merge_bases(a, b)).unwrap();
                    assert_eq!(found.into_iter().collect::<BTreeSet<_>>(), bases);
                    let git = ["merge-base", "--is-ancestor", a, b];
                    let out = repo.git.output(&repo.dir, &git, None, &[]).unwrap();
                    assert_eq!(
                        repo.ask(|r| r.is_ancestor(a, b)).unwrap(),
                        out.status.success()
                    );
                    let range = repo.ask(|r| r.range(Some(a), b)).unwrap();
                    let expected = repo.lines(&["rev-list", &format!("{a}..{b}")]);
                    assert_eq!(range.iter().cloned().collect::<BTreeSet<_>>(), expected);
                    for (i, oid) in range.iter().enumerate() {
                        let commit = repo.ask(|r| r.commit(oid)).unwrap();
                        assert!(commit.parents.iter().all(|p| !range[i..].contains(p)));
                    }
                }
            }
        });
        assert!(repo
            .ask(|r| r.merge_bases(&tip, &alien))
            .unwrap()
            .is_empty());
        assert_eq!(repo.ask(|r| r.merge_bases(&one, &two)).unwrap().len(), 2);
    }

    /// A long history is read in one go, with the same result.
    #[test]
    fn a_long_history() {
        let repo = Repo::new();
        let mut oids = vec![repo.commit(&[], &[("a.md", "a")])];
        let tree = repo.text(&["write-tree"]);
        for _ in 0..WALK + 5 {
            let parent = oids.last().unwrap();
            oids.push(repo.text(&["commit-tree", &tree, "-p", parent, "-m", "next"]));
        }
        let (first, last) = (&oids[0], &oids[oids.len() - 1]);
        assert_eq!(repo.ask(|r| r.range(Some(first), last)).unwrap(), oids[1..]);
        assert!(repo.ask(|r| r.is_ancestor(first, last)).unwrap());
        assert_eq!(repo.ask(|r| r.roots(last)).unwrap(), [first.clone()]);
    }

    /// Names that move are looked up again; what is gone or of another type is no answer.
    #[test]
    fn nothing_stale_and_nothing_else() {
        let repo = Repo::new();
        let first = repo.commit(&[], &[("a.md", "a")]);
        let second = repo.commit(&[&first], &[("a.md", "b")]);
        let blob = repo.text(&["rev-parse", &format!("{first}:a.md")]);
        reading(|| {
            let main = || repo.ask(|r| r.commit_id("refs/heads/main")).unwrap();
            assert_eq!(main(), None);
            for oid in [&first, &second] {
                repo.text(&["update-ref", "refs/heads/main", oid]);
                assert_eq!(main().as_ref(), Some(oid));
            }
            assert_eq!(repo.ask(|r| r.commit_id(&blob)).unwrap(), None);
            assert_eq!(repo.ask(|r| r.commit_id(&"0".repeat(40))).unwrap(), None);
            for wrong in [&first, &"0".repeat(40)] {
                assert!(repo.ask(|r| r.blobs(&[wrong], 100)).is_err());
            }
            for wrong in [&blob, &"0".repeat(40)] {
                assert!(repo.ask(|r| r.commit(wrong)).is_err());
                assert!(repo.ask(|r| r.entries(wrong)).is_err());
                assert!(repo.ask(|r| r.range(Some(wrong), &second)).is_err());
                assert!(repo.ask(|r| r.is_ancestor(wrong, &second)).is_err());
            }
            for name in ["a\nb", &"x".repeat(ASK)] {
                assert!(repo.ask(|r| r.commit_id(name)).is_err(), "{name:?}");
            }
            // The process is still usable after answers like these.
            assert_eq!(main().as_ref(), Some(&second));
        });
    }

    /// The size limit holds before anything is read, also for a blob that was read before.
    #[test]
    fn a_blob_over_the_limit_is_left_out() {
        let repo = Repo::new();
        let big = "x".repeat(200_000);
        let commit = repo.commit(&[], &[("big.md", &big), ("small.md", "s\n\0")]);
        let oid = |path: &str| repo.text(&["rev-parse", &format!("{commit}:{path}")]);
        let (big_id, small) = (oid("big.md"), oid("small.md"));
        let both = [big_id.as_str(), &small, &small];
        reading(|| {
            for _ in 0..2 {
                let found = repo.ask(|r| r.blobs(&both, 100)).unwrap();
                assert_eq!(found.len(), 1);
                assert_eq!(found[&small][..], *b"s\n\0");
                let found = repo.ask(|r| r.blobs(&both, 200_000)).unwrap();
                assert_eq!(found[&big_id][..], *big.as_bytes());
            }
        });
    }

    /// Replies are taken only when complete, for the right object and with nothing after them.
    #[test]
    fn replies_are_checked() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let ask = |bytes: &str| contents(bytes.as_bytes(), &[&a], "blob");
        let whole = format!("{a} blob 3\nabc\n");
        for end in 0..whole.len() {
            assert!(ask(&whole[..end]).unwrap().is_none(), "{end}");
        }
        let (found, used) = ask(&whole).unwrap().unwrap();
        assert_eq!((&found[0][..], used), (&b"abc"[..], whole.len()));
        for wrong in [
            format!("{b} blob 3\nabc\n"),
            format!("{a} tree 3\nabc\n"),
            format!("{a} blob 2\nabc\n"),
            format!("{a} blob -3\nabc\n"),
            format!("{a} missing\n"),
            "\n".into(),
        ] {
            assert!(ask(&wrong).is_err(), "{wrong}");
        }
        let id = [7u8; 20];
        let record = |mode: &str| [format!("{mode} a\0").as_bytes(), &id].concat();
        for (mode, shown) in [
            ("100664", "100644"),
            ("100755", "100755"),
            ("40000", "040000"),
        ] {
            assert_eq!(tree_records(&record(mode), 20).unwrap()[0].0, shown);
        }
        for wrong in [&record("100644")[..20], b"100644 a", b"x a\0", b"100644\0"] {
            assert!(tree_records(wrong, 20).is_err());
        }
    }

    /// Fake Git processes: one that answers too much, one that ends and one that hangs. None is
    /// asked a second time, and a deadline or a cancelled call ends the wait.
    #[test]
    fn a_process_that_misbehaves_is_replaced() {
        let repo = Repo::new();
        let oid = repo.commit(&[], &[("a.md", "a")]);
        let run = |script: &str, limit: usize| {
            let alias = format!("alias.fake=!{script}");
            let mut batch = super::super::Batch::start(&repo.dir, &["-c", &alias, "fake"]).unwrap();
            batch.exchange(&repo.git, b"x\n", limit, |bytes| {
                Ok(bytes.ends_with(b"\n").then_some(((), 2)))
            })
        };
        run("read x; echo 1; sleep 60", 10).unwrap();
        for (script, limit) in [
            ("read x; echo 123; sleep 60", 10),
            ("echo 1 >&2; exit 3", 10),
            ("read x; printf 12345; sleep 60", 4),
        ] {
            let start = Instant::now();
            let error = run(script, limit).unwrap_err();
            assert!(Code::GitFailed.is(&error), "{script}: {error}");
            assert!(start.elapsed() < Duration::from_secs(50), "{script}");
        }
        let start = Instant::now();
        let error = with_deadline(start + Duration::from_millis(300), || run("sleep 60", 10));
        assert!(error.unwrap_err().details.unwrap()["timeout_ms"].is_u64());
        let cancel = Cancel::new();
        reading(|| {
            repo.ask(|r| r.commit(&oid)).unwrap();
            cancel.cancel();
            let error = scope(&cancel, || repo.ask(|r| r.entries(&oid))).unwrap_err();
            assert!(Code::Cancelled.is(&error));
            repo.ask(|r| r.entries(&oid)).unwrap();
        });
        assert!(start.elapsed() < Duration::from_secs(50));
    }

    /// A command that may remove objects ends what was open and what was known to exist.
    #[test]
    fn known_commits_are_forgotten_when_objects_may_go() {
        let repo = Repo::new();
        let oid = repo.commit(&[], &[("a.md", "a")]);
        reading(|| {
            assert!(repo.ask(|r| r.commit(&oid)).is_ok());
            assert_eq!(
                repo.ask(|r| r.commit_id(&oid)).unwrap().as_ref(),
                Some(&oid)
            );
            repo.text(&["prune", "--expire=now"]);
            assert_eq!(repo.ask(|r| r.commit_id(&oid)).unwrap(), None);
        });
    }
}
