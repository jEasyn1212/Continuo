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
        contract::{
            digest_json, sha256_hex, Code, FileChange, LocalPaths, NodeState, ResolvedOnDemand,
            ResolvedSkill, SkillFile,
        },
        git::publish::Staging,
    },
    Result,
};
use std::{
    collections::BTreeSet,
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
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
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
    Ok(Some(NodeState::file_mode(fs::read(path)?, mode)))
}

fn tampered() -> crate::Error {
    Code::ExternalChange.err(
        "an approved held copy changed on disk; it was kept and nothing that reads it was applied",
    )
}

/// Files of a copy as they must be on disk.
fn expected_skill(
    staging: &Staging,
    commit: &str,
    skill: &ResolvedSkill,
    dir: &Path,
) -> Result<Vec<(PathBuf, NodeState)>> {
    let mut out = Vec::new();
    for file in &skill.files {
        let rel = safe_rel(&file.path)?;
        let repo = format!("{}/{}", skill.root.trim_end_matches('/'), rel);
        let bytes = staging
            .show(commit, &repo)?
            .ok_or_else(|| Code::PlanChanged.err("an approved skill file is not in its commit"))?;
        if sha256_hex(&bytes) != file.sha256 || bytes.len() as u64 != file.len {
            return Err(Code::PlanChanged.err("an approved skill file does not match its digest"));
        }
        out.push((dir.join(rel), file_node(bytes, file.executable)));
    }
    Ok(out)
}

/// Verify an existing copy. `Ok(true)` when complete and intact, `Ok(false)` when absent,
/// `external_change` when anything there differs (extra, missing or changed files).
fn verify_dir(dir: &Path, expected: &[(PathBuf, NodeState)]) -> Result<bool> {
    match read_node(dir)? {
        None => return Ok(false),
        Some(NodeState::Dir) => {}
        Some(_) => return Err(tampered()),
    }
    let wanted: BTreeSet<&Path> = expected.iter().map(|(p, _)| p.as_path()).collect();
    let mut found = BTreeSet::new();
    walk(dir, &mut found)?;
    let dirs: BTreeSet<PathBuf> = wanted
        .iter()
        .flat_map(|p| p.ancestors().skip(1).map(Path::to_path_buf))
        .filter(|p| p.starts_with(dir) && p != dir)
        .collect();
    for path in &found {
        if !wanted.contains(path.as_path()) && !dirs.contains(path) {
            return Err(tampered());
        }
    }
    for (path, node) in expected {
        if read_node(path)?.as_ref() != Some(node) {
            return Err(tampered());
        }
    }
    Ok(true)
}

fn walk(dir: &Path, out: &mut BTreeSet<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        out.insert(path.clone());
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
    let expected = expected_skill(staging, commit, skill, &dir)?;
    let changes = if verify_dir(&dir, &expected)? {
        Vec::new()
    } else {
        create(expected)
    };
    Ok(Copy { path: dir, changes })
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
            _ => return Err(tampered()),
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
    let bytes = staging
        .show(commit, &note_repo_path(&note.id)?)?
        .ok_or_else(|| {
            Code::Blocked
                .err("this note cannot be held as plain text; the worktree stays where it is")
        })?;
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

/// Point a worktree-backed item at its held copy.
pub fn serve(item: &mut Item, copy: &Copy) {
    match item {
        Item::Skill(s) => s.source = copy.path.clone(),
        Item::OnDemand(n) => n.path = copy.path.clone(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
