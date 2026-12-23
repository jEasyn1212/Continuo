//! A5 · pre-commit and pre-push checks (`docs/m1-interfaces.md` § A5).
//!
//! Refuse secret values, absolute local paths, symlinks, unreviewed binaries and paths outside
//! the format-1 whitelist (`format_v1::validate` covers the whole-tree rules). Findings name the
//! path, rule and commit only, never the matched bytes.
//!
//! Rules (`rules.rs`): `secret_value` (private key headers, `AGE-SECRET-KEY-`, common token
//! prefixes, `Bearer` and query-string tokens, URL passwords, JWTs, long high-entropy runs),
//! `absolute_path` (`/Users/…`, `/home/…`, `C:\Users\…`, …), `symlink`, `submodule`,
//! `unreviewed_binary` (NUL or non-UTF-8 without a `binary_sha256` review record),
//! `unknown_path`, `git_metadata`, `too_large` (over 50 MB), `unexpected_executable` (outside skill
//! packages), `invalid_ciphertext` (`.age` without an age header) and `gitattributes` (anything
//! but `format_v1::GITATTRIBUTES`). Commit messages are checked for secrets and local paths too.
mod rules;
pub(crate) use rules::mask_local_paths;

use crate::{
    format_v1::{self, SkillMetadata},
    v2::{
        contract::{sha256_hex, Code, RepoChangeset},
        git::control::{export_entries, ls_tree, project_paths, read_blobs, Entry, Git},
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

/// One reason a commit or push was refused (`scan_rejected` details carry a list of these).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub path: String,
    /// `secret_value`, `absolute_path`, `symlink`, `unreviewed_binary`, `unknown_path`, …
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// `Finding::path` used for a commit message.
const MESSAGE: &str = "(commit message)";

/// What the host knows about this machine and library, added to the fixed rules (A6).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Host {
    /// This machine's own directories (home, configuration root, active worktree), each in its
    /// lexical and physical form. A file or message naming one is `absolute_path`.
    pub roots: Vec<String>,
    /// `repo_id` this machine trusts. Every outgoing commit must carry it in `continuo.toml`
    /// (`repo_mismatch` otherwise).
    pub repo_id: Option<String>,
}

impl Host {
    /// `roots` as given plus their physical forms, without duplicates, the root directory or
    /// relative paths.
    pub fn with_roots(roots: &[&Path], repo_id: Option<&str>) -> Self {
        let mut out: Vec<String> = Vec::new();
        for root in roots {
            let physical = fs::canonicalize(root).ok();
            for path in std::iter::once(root.to_path_buf()).chain(physical) {
                let Some(text) = path.to_str() else { continue };
                let text = text.trim_end_matches('/');
                if path.is_absolute() && !text.is_empty() && !out.iter().any(|r| r == text) {
                    out.push(text.to_owned());
                }
            }
        }
        Self {
            roots: out,
            repo_id: repo_id.map(str::to_owned),
        }
    }
}

#[derive(Default)]
struct Findings(BTreeSet<(Option<String>, String, String)>);

impl Findings {
    fn add(&mut self, path: &str, rule: &str, commit: Option<&str>) {
        self.0
            .insert((commit.map(str::to_owned), path.to_owned(), rule.to_owned()));
    }

    fn check(self, what: &str) -> Result<()> {
        rejected(
            self.0
                .into_iter()
                .map(|(commit, path, rule)| Finding { path, rule, commit })
                .collect(),
            what,
        )
    }
}

/// `scan_rejected` carrying `findings`, or `Ok` when there are none. `what` is `commit` or
/// `push`.
pub(crate) fn rejected(findings: Vec<Finding>, what: &str) -> Result<()> {
    if findings.is_empty() {
        return Ok(());
    }
    Err(Code::ScanRejected
        .err(format!(
            "{what} refused: {} finding(s); use a ${{secret:…}} reference or a variable instead",
            findings.len()
        ))
        .details(json!({ "findings": findings })))
}

/// Is this binary file covered by a review record in the same tree? `read` returns a repository
/// file of that tree. Skill packages use `skills.d/<id>.toml`, snapshots their lock entry.
fn reviewed(path: &str, bytes: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> bool {
    let digest = sha256_hex(bytes);
    let parts: Vec<&str> = path.splitn(4, '/').collect();
    let text = |p: &str| read(p).and_then(|b| String::from_utf8(b).ok());
    match parts.as_slice() {
        ["skills", skill, rest @ ..] if !rest.is_empty() => {
            let relative = rest.join("/");
            text(&format!("skills.d/{skill}.toml"))
                .and_then(|t| toml::from_str::<SkillMetadata>(&t).ok())
                .is_some_and(|m| m.binary_sha256.get(&relative) == Some(&digest))
        }
        ["vendor", skill, _, _] => text(&format!("vendor/{skill}/lock.toml"))
            .is_some_and(|lock| crate::v2::vendor::reviewed_blob(&lock, path, bytes, &digest)),
        _ => false,
    }
}

/// All rules for one file about to leave this machine (new content only).
fn file_rules(
    findings: &mut Findings,
    path: &str,
    executable: bool,
    bytes: &[u8],
    commit: Option<&str>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    host: &Host,
) {
    if let Some(rule) = rules::shape(path) {
        findings.add(path, rule, commit);
        return;
    }
    if !rules::known(path) {
        findings.add(path, rules::UNKNOWN, commit);
    }
    if executable && !rules::may_execute(path) {
        findings.add(path, rules::EXECUTABLE, commit);
    }
    let verdict = rules::content(path, bytes, &host.roots);
    for rule in verdict.rules {
        findings.add(path, rule, commit);
    }
    if verdict.binary && !reviewed(path, bytes, read) {
        findings.add(path, rules::BINARY, commit);
    }
}

fn message_rules(findings: &mut Findings, message: &str, commit: Option<&str>, host: &Host) {
    for rule in rules::text_rules(message, true, &host.roots) {
        findings.add(MESSAGE, rule, commit);
    }
}

/// Copy the base tree (minus a root `.git`) into `into`, reporting what may not be in a tree.
fn copy_base(base: &Path, into: &Path, findings: &mut Findings) -> Result<()> {
    let mut dirs = vec![String::new()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(base.join(&dir))? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                findings.add(&format!("{dir}?"), rules::UNKNOWN, None);
                continue;
            };
            let path = format!("{dir}{name}");
            if path == ".git" {
                continue;
            }
            let kind = entry.file_type()?;
            if let Some(rule) = rules::shape(&path) {
                findings.add(&path, rule, None);
            } else if kind.is_symlink() {
                findings.add(&path, rules::SYMLINK, None);
            } else if kind.is_dir() {
                fs::create_dir_all(into.join(&path))?;
                dirs.push(format!("{path}/"));
            } else if kind.is_file() {
                fs::copy(entry.path(), into.join(&path))?;
            } else {
                findings.add(&path, rules::UNKNOWN, None);
            }
        }
    }
    Ok(())
}

/// Check the exact bytes about to be committed on top of `base` (a directory holding the base
/// tree's files, a root `.git` is ignored; `None` for the first commit). Content rules run on
/// the change set in memory first; only a clean change set is laid over a scratch copy of the
/// base for `format_v1::validate`, whose error is returned as is (`invalid_format_v1`).
/// Err `scan_rejected` with `details.findings`.
pub fn precommit(changes: &RepoChangeset, base: Option<&Path>) -> Result<()> {
    precommit_with(changes, base, &Host::default(), None)
}

/// `precommit` with this machine's roots, and `local`, the `local.toml` the commit must
/// satisfy (validated against the resulting tree in isolation, never the active worktree).
pub fn precommit_with(
    changes: &RepoChangeset,
    base: Option<&Path>,
    host: &Host,
    local: Option<&str>,
) -> Result<()> {
    let mut by_path = BTreeMap::new();
    for change in &changes.changes {
        if format_v1::nfc(&change.path) != change.path {
            return Err(Code::ScanRejected.err("repository paths require NFC"));
        }
        if by_path.insert(change.path.as_str(), change).is_some() {
            return Err(Code::Internal.err(format!("change set lists {} twice", change.path)));
        }
    }
    let read = |path: &str| -> Option<Vec<u8>> {
        match by_path.get(path) {
            Some(change) => change.after.as_ref().map(|b| b.content.clone()),
            None => fs::read(base?.join(path)).ok(),
        }
    };
    let mut findings = Findings::default();
    if changes.message.trim().is_empty() || changes.message.contains('\0') {
        return Err(Code::Internal.err("change set needs a commit message"));
    }
    message_rules(&mut findings, &changes.message, None, host);
    for change in &changes.changes {
        match &change.after {
            Some(blob) => file_rules(
                &mut findings,
                &change.path,
                blob.executable,
                &blob.content,
                None,
                &read,
                host,
            ),
            None => {
                if let Some(rule) = rules::shape(&change.path) {
                    findings.add(&change.path, rule, None);
                }
            }
        }
    }
    let scratch = tempfile::tempdir()?;
    if let Some(base) = base {
        copy_base(base, scratch.path(), &mut findings)?;
    }
    findings.check("commit")?;
    for change in &changes.changes {
        let target = scratch.path().join(&change.path);
        match &change.after {
            Some(blob) => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&target, &blob.content)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if blob.executable { 0o755 } else { 0o644 };
                    fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
                }
            }
            None => match fs::remove_file(&target) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            },
        }
    }
    format_v1::validate(scratch.path(), local)?;
    if let Some(expected) = &host.repo_id {
        repo_id_of(scratch.path(), expected, None)?;
    }
    Ok(())
}

/// The `continuo.toml` of an exported tree must carry `expected`.
fn repo_id_of(tree: &Path, expected: &str, commit: Option<&str>) -> Result<()> {
    let text = fs::read_to_string(tree.join("continuo.toml"))
        .map_err(|_| Code::InvalidFormat.err("continuo.toml: missing file"))?;
    let header = format_v1::parse_header(&text)?;
    if header.repo_id != expected {
        return Err(Code::RepoMismatch
            .err("a commit holds a different library than the one this machine trusts")
            .details(json!({ "commit": commit })));
    }
    Ok(())
}

/// A ref or object name safe to pass as a revision argument.
fn revision(name: &str) -> Result<&str> {
    if name.is_empty()
        || name.starts_with('-')
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Code::InvalidParams.err("invalid revision"));
    }
    Ok(name)
}

/// New-side entries of `commit` against `parent` (added or modified, not deleted).
fn changed(git: &Git, repo: &Path, parent: &str, commit: &str) -> Result<Vec<Entry>> {
    let out = git.run(
        repo,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--raw",
            parent,
            commit,
        ],
        None,
    )?;
    let mut entries = Vec::new();
    let mut records = out.split(|&b| b == 0).filter(|r| !r.is_empty());
    while let Some(meta) = records.next() {
        let meta = String::from_utf8_lossy(meta);
        let path = records
            .next()
            .ok_or_else(|| Code::GitFailed.err("unexpected diff-tree output"))?;
        let path = std::str::from_utf8(path)
            .map_err(|_| Code::GitFailed.err("repository tree has a non-UTF-8 path"))?;
        // `:old_mode new_mode old_oid new_oid status`
        let fields: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let [_, mode, _, oid, _status] = fields.as_slice() else {
            return Err(Code::GitFailed.err("unexpected diff-tree output"));
        };
        if *mode != "000000" {
            entries.push(Entry {
                mode: (*mode).to_owned(),
                oid: (*oid).to_owned(),
                path: path.to_owned(),
            });
        }
    }
    Ok(entries)
}

/// Content a commit introduced: its whole tree for a root commit; for a merge, only entries
/// that differ from every parent, so files that came unchanged from either side are not
/// charged to the merge.
fn introduced(git: &Git, repo: &Path, commit: &str, parents: &[String]) -> Result<Vec<Entry>> {
    let Some((first, rest)) = parents.split_first() else {
        return ls_tree(git, repo, commit);
    };
    let mut entries = changed(git, repo, first, commit)?;
    for parent in rest {
        let other: BTreeSet<(String, String)> = changed(git, repo, parent, commit)?
            .into_iter()
            .map(|e| (e.path, e.oid))
            .collect();
        entries.retain(|e| other.contains(&(e.path.clone(), e.oid.clone())));
    }
    Ok(entries)
}

/// Parents and message of a commit, from its raw object.
fn commit_object(git: &Git, repo: &Path, commit: &str) -> Result<(Vec<String>, String)> {
    let raw = git.run(repo, &["cat-file", "commit", commit], None)?;
    let raw = String::from_utf8_lossy(&raw);
    let (header, message) = raw.split_once("\n\n").unwrap_or((&raw, ""));
    let parents = header
        .lines()
        .filter_map(|l| l.strip_prefix("parent "))
        .map(str::to_owned)
        .collect();
    Ok((parents, message.to_owned()))
}

pub(crate) const NORMALIZE: &str = "sync: normalize skill paths to NFC";

/// Check every commit reachable from `head` and not from `remote` (all outgoing history): the
/// content each commit introduced, its modes and its message, so a secret added and deleted
/// again in unpushed history is still refused. Then the final tree of `head` must pass
/// `format_v1::validate`. `remote` is the last commit known to be on the remote, `None` before
/// the first push (the whole history is outgoing).
pub fn outgoing(git: &Git, repo: &Path, remote: Option<&str>, head: &str) -> Result<()> {
    outgoing_with(git, repo, remote, head, &Host::default())
}

/// `outgoing` with this machine's roots and trusted `repo_id`. Every outgoing commit's whole
/// tree, not only the head's, must pass `format_v1::validate` (a path that needs a related
/// record, such as a vendor snapshot file, is judged against the same commit) and carry the
/// trusted `repo_id`.
pub fn outgoing_with(
    git: &Git,
    repo: &Path,
    remote: Option<&str>,
    head: &str,
    host: &Host,
) -> Result<()> {
    let head = revision(head)?;
    let exclude = remote.map(revision).transpose()?.map(|r| format!("^{r}"));
    let mut args = vec!["rev-list", "--topo-order", "--reverse", head];
    if let Some(exclude) = &exclude {
        args.push(exclude);
    }
    args.push("--");
    let list = git.run(repo, &args, None)?;
    let commits: Vec<String> = String::from_utf8_lossy(&list)
        .lines()
        .map(str::to_owned)
        .collect();
    let mut findings = Findings::default();
    // (commit, path, oid) of every regular file to read, after the cheap checks.
    let mut queue: Vec<(String, Entry)> = Vec::new();
    let mut corrected = BTreeSet::new();
    for commit in &commits {
        let (parents, message) = commit_object(git, repo, commit)?;
        message_rules(&mut findings, &message, Some(commit), host);
        // An old tree is safe to audit under its projected names only when
        // a single-parent child proves that precise lossless correction.
        // Never accept an uncorrected tip, or trust a commit message alone.
        if message.trim() == NORMALIZE {
            if let [parent] = parents.as_slice() {
                let mut old = ls_tree(git, repo, parent)?;
                if !project_paths(&mut old)?.is_empty() {
                    old.sort_by(|a, b| a.path.cmp(&b.path));
                    if old == ls_tree(git, repo, commit)? {
                        corrected.insert(parent.clone());
                    }
                }
            }
        }
        for entry in introduced(git, repo, commit, &parents)? {
            match entry.mode.as_str() {
                "120000" => findings.add(&entry.path, rules::SYMLINK, Some(commit)),
                "160000" => findings.add(&entry.path, rules::SUBMODULE, Some(commit)),
                "100644" | "100755" => queue.push((commit.clone(), entry)),
                _ => findings.add(&entry.path, rules::UNKNOWN, Some(commit)),
            }
        }
    }
    let oids: Vec<&str> = queue.iter().map(|(_, e)| e.oid.as_str()).collect();
    let blobs = read_blobs(git, repo, &oids, rules::MAX_FILE)?;
    let mut done = BTreeSet::new();
    for (commit, entry) in &queue {
        if !done.insert((entry.path.as_str(), entry.oid.as_str(), entry.mode.as_str())) {
            continue;
        }
        let Some(bytes) = blobs.get(&entry.oid) else {
            findings.add(&entry.path, rules::TOO_LARGE, Some(commit));
            continue;
        };
        // Review records are read from the same commit's tree.
        let read = |path: &str| -> Option<Vec<u8>> {
            git.run(
                repo,
                &["cat-file", "blob", &format!("{commit}:{path}")],
                None,
            )
            .ok()
        };
        file_rules(
            &mut findings,
            &entry.path,
            entry.mode == "100755",
            bytes,
            Some(commit),
            &read,
            host,
        );
    }
    findings.check("push")?;
    // Whole-tree rules for every outgoing commit, the head last. Trees already seen are not
    // exported twice.
    let mut trees = BTreeSet::new();
    let mut order: Vec<&str> = commits.iter().map(String::as_str).collect();
    if !order.contains(&head) {
        order.push(head);
    }
    for commit in order {
        let tree = git.run(repo, &["rev-parse", &format!("{commit}^{{tree}}")], None)?;
        let repair = commit != head && corrected.contains(commit);
        if !trees.insert((tree, repair)) {
            continue;
        }
        whole_tree(git, repo, commit, host, repair)?;
    }
    Ok(())
}

/// Export one commit's tree and run the whole-tree rules on it: no special entries,
/// `format_v1::validate`, and the trusted `repo_id`.
fn whole_tree(git: &Git, repo: &Path, commit: &str, host: &Host, repair: bool) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let mut entries = ls_tree(git, repo, commit)?;
    if repair {
        project_paths(&mut entries)?;
    }
    let skipped = export_entries(git, repo, entries, scratch.path(), rules::MAX_FILE)?;
    let mut findings = Findings::default();
    for entry in skipped {
        let rule = match entry.mode.as_str() {
            "120000" => rules::SYMLINK,
            "160000" => rules::SUBMODULE,
            _ => rules::shape(&entry.path).unwrap_or(rules::UNKNOWN),
        };
        findings.add(&entry.path, rule, Some(commit));
    }
    findings.check("push")?;
    if let Err(e) = format_v1::validate(scratch.path(), None) {
        // Name the commit and the repository path only; the reason is a fixed string.
        let path = e
            .message
            .split_once(": ")
            .map_or("(tree)", |(path, _)| path)
            .to_owned();
        let mut findings = Findings::default();
        findings.add(&path, FORMAT, Some(commit));
        return findings.check("push");
    }
    if let Some(expected) = &host.repo_id {
        repo_id_of(scratch.path(), expected, Some(commit))?;
    }
    Ok(())
}

/// Rule name of a commit whose whole tree fails format-1 validation.
const FORMAT: &str = "invalid_format_v1";
