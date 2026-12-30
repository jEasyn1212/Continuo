//! Approved held copies (format v1 section 8: `out/held/<resource>/<digest>/`).
//!
//! While an entry is frozen, or after an undo put an older version back, agents keep reading
//! the approved version even though the active worktree moved on. Worktree-backed entries
//! (on-demand notes read through a path, skill packages read through a link or copied from a
//! directory) are then served from a content-addressed copy built from the approved commit in
//! the staging repository, never from the worktree. Execution entries (`${skill_dir:ID}` in MCP
//! commands) always resolve to such a copy.
//!
//! Copies are written by the writer in the same transaction as the native files that point at
//! them, and are verified before use: a copy whose bytes changed is kept untouched and nothing
//! that reads it is applied (`external_change`).
use super::Item;
use crate::{
    v2::{
        adapter::transforms::swap::litter,
        contract::{
            digest_json, sha256_hex, Code, FileChange, LocalPaths, MemoryView, NodeState,
            ResolvedOnDemand, ResolvedSkill, SkillFile, SkillInstall,
        },
        git::publish::Staging,
        secrets::sealed,
    },
    Result,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub fn root(paths: &LocalPaths) -> PathBuf {
    paths.out().join("held")
}

fn safe_id(id: &str) -> Result<&str> {
    let ok = !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !id.starts_with('.');
    if ok {
        Ok(id)
    } else {
        Err(Code::InvalidFormat.err("an entry ID cannot name a held copy"))
    }
}

fn safe_rel(path: &str) -> Result<&str> {
    let ok = !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\0'));
    if ok {
        Ok(path)
    } else {
        Err(Code::OutOfScope.err("a skill file path is not a plain relative path"))
    }
}

/// Digest naming a skill package copy: its files with digests and executable bits.
pub fn skill_digest(files: &[SkillFile]) -> Result<String> {
    let mut list: Vec<(&str, &str, bool, u64)> = files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str(), f.executable, f.len))
        .collect();
    list.sort();
    digest_json(&list)
}

pub fn skill_dir(paths: &LocalPaths, id: &str, files: &[SkillFile]) -> Result<PathBuf> {
    Ok(root(paths)
        .join(format!("skills-{}", safe_id(id)?))
        .join(skill_digest(files)?))
}

pub fn note_path(paths: &LocalPaths, id: &str, sha256: &str) -> Result<PathBuf> {
    let id = safe_id(id)?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Code::InvalidFormat.err("a note digest is malformed"));
    }
    Ok(root(paths)
        .join(format!("notes-{id}"))
        .join(sha256)
        .join(format!("{id}.md")))
}

/// The entry (`notes/<id>`, `skills/<id>`) that a path below [`root`] is a copy of.
pub fn entry_of(paths: &LocalPaths, path: &Path) -> Option<String> {
    let copy = path.strip_prefix(root(paths)).ok()?.iter().next()?;
    let (kind, id) = copy.to_str()?.split_once('-')?;
    Some(format!("{kind}/{id}"))
}

/// Repository path of an on-demand note's file (format v1: `notes/<id>.md`).
pub fn note_repo_path(id: &str) -> Result<String> {
    Ok(format!("notes/{}.md", safe_id(id)?))
}

fn file_node(content: Vec<u8>, executable: bool) -> NodeState {
    NodeState::file_mode(content, if executable { 0o700 } else { 0o600 })
}

/// Current node without following a final link.
pub(crate) fn read_node(path: &Path) -> Result<Option<NodeState>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        // Below a file there is nothing either.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None)
        }
        Err(e) => return Err(unreadable(path)(e)),
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        return Ok(Some(NodeState::Symlink {
            target: fs::read_link(path)?,
        }));
    }
    if kind.is_dir() {
        return Ok(Some(NodeState::Dir));
    }
    if !kind.is_file() {
        return Err(Code::OutOfScope.err("a held copy holds a special file"));
    }
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    };
    #[cfg(not(unix))]
    let mode = 0o600;
    Ok(Some(NodeState::file_mode(
        fs::read(path).map_err(unreadable(path))?,
        mode,
    )))
}

fn tampered(path: &Path) -> crate::Error {
    Code::ExternalChange
        .err(format!(
            "确认过的那份内容在本机的副本被改过：{}。它留着没动，用到它的都没有写",
            path.display()
        ))
        .details(json!({ "path": path }))
}

/// Which place of a copy could not be read, for an error that does not say.
fn unreadable(path: &Path) -> impl FnOnce(std::io::Error) -> crate::Error + '_ {
    move |e| {
        Code::Io
            .err(format!(
                "确认过的那份内容在本机的副本读不了：{}（{e}）",
                path.display()
            ))
            .details(json!({ "path": path }))
    }
}

/// Repository path of the file `rel` of `skill`.
fn skill_repo_path(skill: &ResolvedSkill, rel: &str) -> String {
    format!("{}/{}", skill.root.trim_end_matches('/'), rel)
}

/// [`skill_repo_path`] of every file of `skill`.
pub fn skill_repo_paths(skill: &ResolvedSkill) -> Vec<String> {
    let files = skill.files.iter();
    files.map(|f| skill_repo_path(skill, &f.path)).collect()
}

/// Files of a copy as they must be on disk.
fn expected_skill(
    staging: &Staging,
    commit: &str,
    skill: &ResolvedSkill,
    dir: &Path,
) -> Result<Vec<(PathBuf, NodeState)>> {
    let mut out = Vec::new();
    let mut texts = staging.clear_all(commit, &skill_repo_paths(skill))?;
    for file in &skill.files {
        let rel = safe_rel(&file.path)?;
        let bytes = texts
            .remove(&skill_repo_path(skill, rel))
            .ok_or_else(|| Code::PlanChanged.err("an approved skill file is not in its commit"))?;
        if sha256_hex(&bytes) != file.sha256 || bytes.len() as u64 != file.len {
            return Err(Code::PlanChanged.err("an approved skill file does not match its digest"));
        }
        out.push((dir.join(rel), file_node(bytes, file.executable)));
    }
    Ok(out)
}

/// Verify an existing copy. `Ok(true)` when complete and intact, `Ok(false)` when absent,
/// `external_change` when anything there differs (extra, missing or changed files). Its
/// directories with no file in them are what a write that was taken back leaves: absent.
fn verify_dir(dir: &Path, expected: &[(PathBuf, NodeState)]) -> Result<bool> {
    match differing(dir, expected)?.as_deref() {
        None => Ok(false),
        Some([]) => Ok(true),
        Some([first, ..]) => Err(tampered(first)),
    }
}

/// What is not as `expected` in the copy at `dir`: extra, missing and changed files. `None` when
/// there is no copy. What Finder leaves counts for nothing ([`litter`]).
fn differing(dir: &Path, expected: &[(PathBuf, NodeState)]) -> Result<Option<Vec<PathBuf>>> {
    match read_node(dir)? {
        None => return Ok(None),
        Some(NodeState::Dir) => {}
        Some(_) => return Ok(Some(vec![dir.to_path_buf()])),
    }
    let wanted: BTreeSet<&Path> = expected.iter().map(|(p, _)| p.as_path()).collect();
    let mut found = BTreeMap::new();
    walk(dir, &mut found)?;
    let dirs: BTreeSet<PathBuf> = wanted
        .iter()
        .flat_map(|p| p.ancestors().skip(1).map(Path::to_path_buf))
        .filter(|p| p.starts_with(dir) && p != dir)
        .collect();
    let mut differ = Vec::new();
    for (path, is_dir) in &found {
        let known = match is_dir {
            true => dirs.contains(path),
            false => {
                wanted.contains(path.as_path())
                    || read_node(path)?.is_some_and(|node| litter(path, &node))
            }
        };
        if !known {
            differ.push(path.clone());
        }
    }
    if differ.is_empty() && !found.keys().any(|path| wanted.contains(path.as_path())) {
        return Ok(None);
    }
    for (path, node) in expected {
        if !found.contains_key(path) || read_node(path)?.as_ref() != Some(node) {
            differ.push(path.clone());
        }
    }
    differ.sort();
    Ok(Some(differ))
}

/// Everything below `dir`, and whether it is a directory.
fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, bool>) -> Result<()> {
    for entry in fs::read_dir(dir).map_err(unreadable(dir))? {
        let path = entry.map_err(unreadable(dir))?.path();
        let meta = fs::symlink_metadata(&path).map_err(unreadable(&path))?;
        out.insert(path.clone(), meta.is_dir());
        if meta.is_dir() {
            walk(&path, out)?;
        }
    }
    Ok(())
}

/// A copy to serve: where it is, and the writer changes still needed to create it.
#[derive(Debug, Clone, Default)]
pub struct Copy {
    pub path: PathBuf,
    pub changes: Vec<FileChange>,
}

fn create(expected: Vec<(PathBuf, NodeState)>) -> Vec<FileChange> {
    expected
        .into_iter()
        .map(|(path, node)| FileChange {
            path,
            before: None,
            after: Some(node),
            fragments: Vec::new(),
        })
        .collect()
}

/// Held copy of a skill version approved at `commit`.
pub fn skill(
    paths: &LocalPaths,
    staging: &Staging,
    commit: &str,
    skill: &ResolvedSkill,
) -> Result<Copy> {
    let dir = skill_dir(paths, &skill.id, &skill.files)?;
    let expected = match expected_skill(staging, commit, skill, &dir) {
        // An encrypted version this machine approved stays usable from its own copy when its
        // ciphertext cannot be opened now.
        Err(e) if sealed::refused(&e) && verify_skill(paths, skill).is_ok() => {
            return Ok(Copy {
                path: dir,
                changes: Vec::new(),
            })
        }
        expected => expected?,
    };
    let changes = if verify_dir(&dir, &expected)? {
        Vec::new()
    } else {
        create(expected)
    };
    Ok(Copy { path: dir, changes })
}

/// What a link of the person's own can be pointed at to keep its content ([`anything`]).
#[derive(Debug, Clone)]
pub struct Anything {
    /// The content as it was. Never the directory somebody edited.
    pub copy: Copy,
    pub edited: Option<Edited>,
}

/// An earlier copy of the same content that somebody changed since: through the link, it was
/// theirs to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    /// What the link led to.
    pub path: PathBuf,
    /// The files in it that are not as they were.
    pub files: Vec<PathBuf>,
}

/// What is not as `wrote` left it in the copy `path` belongs to (a directory or one file of it):
/// the digests of its files as they were written.
pub fn edited(
    paths: &LocalPaths,
    path: &Path,
    wrote: &BTreeMap<PathBuf, String>,
) -> Result<Vec<PathBuf>> {
    let root = root(paths);
    let Ok(rel) = path.strip_prefix(&root) else {
        return Ok(Vec::new());
    };
    let dir: PathBuf = root.join(rel.components().take(2).collect::<PathBuf>());
    let known: BTreeMap<&PathBuf, &String> =
        wrote.iter().filter(|(p, _)| p.starts_with(&dir)).collect();
    if known.is_empty() || !matches!(read_node(&dir)?, Some(NodeState::Dir)) {
        return Ok(Vec::new());
    }
    let mut found = BTreeMap::new();
    walk(&dir, &mut found)?;
    let mut there: BTreeSet<PathBuf> = found.into_keys().collect();
    there.extend(known.keys().map(|p| (*p).clone()));
    let mut differ = Vec::new();
    for path in there {
        let node = read_node(&path)?;
        let nobodys = (node.as_ref()).is_some_and(|node| node.is_dir() || litter(&path, node));
        if !nobodys && node.map(|n| n.sha256()).as_ref() != known.get(&path).copied() {
            differ.push(path);
        }
    }
    Ok(differ)
}

/// Held copy of what the library has at `path` in `commit`, a directory or one file: for a link
/// that led there and has to keep its content. `None` when the commit has nothing there. A copy
/// that was edited is left alone; another one is made next to it.
pub fn anything(
    paths: &LocalPaths,
    staging: &Staging,
    commit: &str,
    path: &str,
) -> Result<Option<Anything>> {
    let files = staging.files(commit)?;
    let (root, one) = match (files.contains_key(path), path.rsplit_once('/')) {
        (true, Some((root, name))) => (root, Some(name)),
        (true, None) => ("", Some(path)),
        (false, _) => (path, None),
    };
    let mut found = Vec::new();
    for (file, executable) in &files {
        let rel = match root {
            "" => Some(file.as_str()),
            root => file.strip_prefix(root).and_then(|r| r.strip_prefix('/')),
        };
        let Some(rel) = rel else {
            continue;
        };
        if one.is_some_and(|name| name != rel) {
            continue;
        }
        let bytes = staging
            .clear(commit, file)?
            .ok_or_else(|| Code::PlanChanged.err("a library file is not in its commit"))?;
        found.push(SkillFile {
            path: rel.to_owned(),
            sha256: sha256_hex(&bytes),
            executable: *executable,
            len: bytes.len() as u64,
        });
    }
    if found.is_empty() {
        return Ok(None);
    }
    let id: String = root
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    let mut package = ResolvedSkill {
        id: format!("link-{id}"),
        layer: crate::v2::contract::Layer::Common,
        root: root.to_owned(),
        install: SkillInstall::Symlink,
        sha256: String::new(),
        source: PathBuf::new(),
        files: found,
    };
    let at = |dir: PathBuf| match one {
        Some(name) => dir.join(name),
        None => dir,
    };
    let mut edited = None;
    let mut others = 2..;
    loop {
        let dir = skill_dir(paths, &package.id, &package.files)?;
        let mut expected = expected_skill(staging, commit, &package, &dir)?;
        if let Some(files) = differing(&dir, &expected)? {
            // One that lost files is completed again: nothing of anybody is there.
            let gone = |path: &PathBuf| matches!(read_node(path), Ok(None));
            if !files.iter().all(gone) {
                edited.get_or_insert(Edited {
                    path: at(dir),
                    files,
                });
                let other = others.next().unwrap_or(2);
                package.id = format!("link-{id}-{other}");
                continue;
            }
            expected.retain(|(path, _)| files.contains(path));
        }
        let copy = Copy {
            path: at(dir),
            changes: create(expected),
        };
        return Ok(Some(Anything { copy, edited }));
    }
}

/// Verify a skill copy that must already exist (an execution entry about to use it).
pub fn verify_skill(paths: &LocalPaths, skill: &ResolvedSkill) -> Result<PathBuf> {
    let dir = skill_dir(paths, &skill.id, &skill.files)?;
    for file in &skill.files {
        let path = dir.join(safe_rel(&file.path)?);
        match read_node(&path)? {
            Some(NodeState::File { content, mode })
                if sha256_hex(&content) == file.sha256
                    && (mode & 0o111 != 0) == file.executable => {}
            _ => return Err(tampered(&path)),
        }
    }
    Ok(dir)
}

/// Held copy of an on-demand note version approved at `commit`.
pub fn note(
    paths: &LocalPaths,
    staging: &Staging,
    commit: &str,
    note: &ResolvedOnDemand,
) -> Result<Copy> {
    let path = note_path(paths, &note.id, &note.sha256)?;
    let bytes = match staging.clear(commit, &note_repo_path(&note.id)?) {
        Err(e) if sealed::refused(&e) => match read_node(&path)? {
            Some(NodeState::File { content, .. }) if sha256_hex(&content) == note.sha256 => content,
            _ => return Err(e),
        },
        bytes => bytes?.ok_or_else(|| {
            Code::Blocked.err("这篇内容是加密的，不能另存成明文，所以知识库目录先停在原来的版本")
        })?,
    };
    if sha256_hex(&bytes) != note.sha256 {
        return Err(Code::PlanChanged.err("an approved note does not match its digest"));
    }
    let node = file_node(bytes, false);
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let changes = if verify_dir(&dir, &[(path.clone(), node.clone())])? {
        Vec::new()
    } else {
        create(vec![(path.clone(), node)])
    };
    Ok(Copy { path, changes })
}

/// Files of the copy-installed `skills`, for the planner to expand without writing anything:
/// from the copies still to be written (`pending`), or from the verified ones on disk.
pub fn sources(skills: &[ResolvedSkill], pending: &[FileChange]) -> Result<MemoryView> {
    let mut view = MemoryView::new();
    for skill in skills.iter().filter(|s| s.install == SkillInstall::Copy) {
        for file in &skill.files {
            let path = skill.source.join(safe_rel(&file.path)?);
            let node = match pending.iter().find(|c| c.path == path) {
                Some(c) => c.after.clone(),
                None => read_node(&path)?,
            };
            if let Some(NodeState::File { content, mode }) = node {
                view = view.file_mode(path, content, mode);
            }
        }
    }
    Ok(view)
}

/// Point a worktree-backed item at its held copy.
pub fn serve(item: &mut Item, copy: &Copy) {
    match item {
        Item::Skill(s) => s.source = copy.path.clone(),
        Item::OnDemand(n) => n.path = copy.path.clone(),
        _ => {}
    }
}

/// Sweep only copies the writer actually created. Capture all live readers,
/// including the skill version bound to a frozen MCP rather than the current
/// visible skill. Old records need only the Git objects to rebuild their copies.
pub(crate) fn collect(
    lock: &crate::v2::contract::TxLock,
    writer: &crate::v2::writer::Writer,
    ledger: &super::Ledger,
    drivers: &[super::exec::MergeDriver],
    mut keep: BTreeSet<PathBuf>,
) -> Result<()> {
    // An unreadable landing can still have a live command pinned to any of these copies.
    if ledger.unavailable().next().is_some() {
        return Ok(());
    }
    let paths = lock.paths();
    // A local driver can pin a script in a different version from the
    // installed skill. Keep its resource until the driver is unregistered.
    for driver in drivers {
        for id in driver.skills() {
            keep.insert(root(paths).join(format!("skills-{}", safe_id(&id)?)));
        }
        keep.extend(
            driver
                .command
                .iter()
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
        );
    }
    for l in ledger.landings.values() {
        keep.extend(l.target.skills.iter().map(|s| s.source.clone()));
        keep.extend(l.target.on_demand.iter().map(|n| n.path.clone()));
        for b in l.bound.values().flatten() {
            keep.insert(skill_dir(paths, &b.skill.id, &b.skill.files)?);
        }
    }
    // A link nobody writes any more may still be read.
    let on_record = writer.ownership()?;
    let links = on_record.keys().filter_map(|p| fs::read_link(p).ok());
    keep.extend(links.filter(|to| to.starts_with(root(paths))));
    sweep(lock, writer, &keep)
}

fn sweep(
    lock: &crate::v2::contract::TxLock,
    writer: &crate::v2::writer::Writer,
    keep: &BTreeSet<PathBuf>,
) -> Result<()> {
    use std::collections::BTreeMap;
    let root = root(lock.paths());
    lock.guard().verify(&root)?;
    if !root.is_dir() {
        return Ok(());
    }
    let mut copies: BTreeMap<PathBuf, BTreeMap<PathBuf, String>> = BTreeMap::new();
    for receipt in writer.receipts()? {
        for entry in receipt.entries {
            let Ok(rel) = entry.path.strip_prefix(&root) else {
                continue;
            };
            let mut parts = rel.iter().filter_map(|p| p.to_str());
            let (Some(name), Some(hash), Some(_)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if !name
                .strip_prefix("skills-")
                .or_else(|| name.strip_prefix("notes-"))
                .is_some_and(|id| safe_id(id).is_ok())
                || hash.len() != 64
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            let dir = root.join(name).join(hash);
            if keep.contains(&root.join(name)) || keep.iter().any(|p| p.starts_with(&dir)) {
                continue;
            }
            let files = copies.entry(dir).or_default();
            match entry.after {
                Some(digest) if entry.written => {
                    files.insert(entry.path, digest);
                }
                None => {
                    files.remove(&entry.path);
                }
                _ => {}
            }
        }
    }
    let mut changes = Vec::new();
    'copy: for (dir, files) in copies {
        if files.is_empty() {
            continue;
        }
        let mut nodes = Vec::new();
        let mut dirs = BTreeSet::new();
        for (path, digest) in files {
            // An edit, an extra file, or a redirected path preserves the whole package.
            if lock.guard().verify(&path).is_err()
                || !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            {
                continue 'copy;
            }
            let Some(node) = read_node(&path)? else {
                continue 'copy;
            };
            if node.sha256() != digest {
                continue 'copy;
            }
            dirs.extend(
                path.ancestors()
                    .skip(1)
                    .take_while(|p| p.starts_with(&dir))
                    .map(Path::to_owned),
            );
            nodes.push((path, node));
        }
        if !matches!(verify_dir(&dir, &nodes), Ok(true)) {
            continue;
        }
        nodes.extend(dirs.into_iter().map(|path| (path, NodeState::Dir)));
        changes.extend(nodes.into_iter().map(|(path, node)| FileChange {
            path,
            before: Some(node),
            after: None,
            fragments: vec![],
        }));
    }
    if !changes.is_empty() {
        writer.apply(
            lock,
            &crate::v2::contract::Changeset {
                changes,
                reverts: None,
                links: Vec::new(),
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn collect_only_unreferenced_receipted_unmodified_copies() {
        use crate::v2::{
            contract::{Changeset, LegacyDirs},
            service::ServiceEnv,
            writer::Writer,
        };
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = env.lock().unwrap();
        let writer = Writer::new(lock.paths());
        let path = |id: &str| note_path(lock.paths(), id, &sha256_hex(id.as_bytes())).unwrap();
        let script = root(lock.paths())
            .join("skills-merge")
            .join("a".repeat(64))
            .join("merge.sh");
        let files = ["keep", "old", "edit", "extra", "link"];
        let changes = create(
            files
                .iter()
                .map(|id| (path(id), file_node(id.as_bytes().to_vec(), false)))
                .chain([(script.clone(), file_node(b"approved".to_vec(), true))])
                .collect(),
        );
        writer
            .apply(
                &lock,
                &Changeset {
                    changes,
                    reverts: None,
                    links: Vec::new(),
                },
            )
            .unwrap();
        fs::write(path("edit"), b"manual").unwrap();
        fs::write(path("extra").with_file_name("other"), b"untouched").unwrap();
        fs::remove_file(path("link")).unwrap();
        std::os::unix::fs::symlink(path("edit"), path("link")).unwrap();
        let driver = crate::v2::effective::exec::MergeDriver {
            id: "local".into(),
            command: vec![
                path("keep").display().to_string(),
                "${skill_dir:merge}/merge.sh".into(),
            ],
            sha256: sha256_hex(b"approved"),
        };
        collect(
            &lock,
            &writer,
            &super::super::Ledger::default(),
            &[driver],
            BTreeSet::new(),
        )
        .unwrap();
        assert!(script.exists());
        let keep = BTreeSet::from([path("keep"), script]);
        assert!(!path("old").parent().unwrap().exists());
        assert_eq!(fs::read(path("keep")).unwrap(), b"keep");
        assert_eq!(fs::read(path("edit")).unwrap(), b"manual");
        assert!(path("extra").exists() && path("link").is_symlink());
        let count = writer.receipts().unwrap().len();
        sweep(&lock, &writer, &keep).unwrap();
        assert_eq!(writer.receipts().unwrap().len(), count);
    }

    #[test]
    fn ids_and_paths_never_escape_the_held_root() {
        assert!(safe_id("../x").is_err());
        assert!(safe_id(".hidden").is_err());
        assert!(safe_id("a/b").is_err());
        assert!(safe_id("paper-1").is_ok());
        assert!(safe_rel("../x").is_err());
        assert!(safe_rel("/abs").is_err());
        assert!(safe_rel("a//b").is_err());
        assert!(safe_rel("scripts/run.sh").is_ok());
        let paths = LocalPaths::new("/c");
        assert!(note_path(&paths, "n", "zz").is_err());
        let p = note_path(&paths, "n", &"a".repeat(64)).unwrap();
        assert!(p.starts_with("/c/out/held/notes-n"));
    }

    #[test]
    fn a_changed_copy_is_kept_and_refused() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("skills-x").join("d");
        fs::create_dir_all(&copy).unwrap();
        let file = copy.join("SKILL.md");
        let expected = vec![(file.clone(), file_node(b"hello".to_vec(), false))];
        assert!(!verify_dir(&dir.path().join("none"), &expected).unwrap());
        fs::write(&file, b"hello").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(verify_dir(&copy, &expected).unwrap());
        fs::write(&file, b"tampered").unwrap();
        let err = verify_dir(&copy, &expected).unwrap_err();
        assert!(Code::ExternalChange.is(&err));
        assert_eq!(fs::read(&file).unwrap(), b"tampered");
        fs::write(&file, b"hello").unwrap();
        fs::write(copy.join("extra.sh"), b"x").unwrap();
        assert!(Code::ExternalChange.is(&verify_dir(&copy, &expected).unwrap_err()));
        // Without its file, but not empty.
        fs::remove_file(&file).unwrap();
        assert!(Code::ExternalChange.is(&verify_dir(&copy, &expected).unwrap_err()));
        fs::remove_file(copy.join("extra.sh")).unwrap();
        assert!(!verify_dir(&copy, &expected).unwrap());
        // A directory it does not have is somebody else's.
        fs::create_dir(copy.join("theirs")).unwrap();
        assert!(Code::ExternalChange.is(&verify_dir(&copy, &expected).unwrap_err()));
    }

    /// What Finder leaves is nobody's change; anything else is, and the error says where.
    #[test]
    #[cfg(unix)]
    fn what_is_wrong_with_a_copy_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let copy = tmp.path().join("skills-x").join("d");
        let scripts = copy.join("scripts");
        let run = scripts.join("run.sh");
        let expected = vec![(run.clone(), file_node(b"echo".to_vec(), true))];
        fs::create_dir_all(&scripts).unwrap();
        for dir in [&copy, &scripts] {
            fs::write(dir.join(".DS_Store"), b"Bud1").unwrap();
        }
        assert!(
            !verify_dir(&copy, &expected).unwrap(),
            "only what Finder left"
        );
        fs::write(&run, b"echo").unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(verify_dir(&copy, &expected).unwrap());

        let names = |code: Code, path: &Path| {
            let e = verify_dir(&copy, &expected).unwrap_err();
            assert!(code.is(&e), "{e}");
            assert!(e.to_string().contains(path.to_str().unwrap()), "{e}");
            assert_eq!(e.details.unwrap()["path"], json!(path));
        };
        // Only a file of that name is what Finder left.
        let other = scripts.join(".DS_Store");
        fs::remove_file(&other).unwrap();
        std::os::unix::fs::symlink(&run, &other).unwrap();
        names(Code::ExternalChange, &other);
        fs::remove_file(&other).unwrap();
        fs::create_dir(&other).unwrap();
        names(Code::ExternalChange, &other);
        fs::remove_dir(&other).unwrap();

        let mode = |mode| fs::set_permissions(&scripts, fs::Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        names(Code::Io, &scripts);
        mode(0o700);
        assert!(verify_dir(&copy, &expected).unwrap());
        fs::remove_dir_all(&scripts).unwrap();
        fs::write(&scripts, b"echo").unwrap();
        names(Code::ExternalChange, &scripts);
    }
}
