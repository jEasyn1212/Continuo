//! A1 · minimal library read and write over a format-1 tree (`docs/m1-interfaces.md` § A1).
//!
//! Reads come from a checked-out tree (the active worktree); writes are returned as
//! `RepoFileChange`s for A5 to commit, never written into the active worktree directly.
//! `materialize` writes a change set into a plain directory for tests and fresh trees.
//! Reuse `crate::format_v1` for parsing and validation (A1 owns `format_v1/` in batch 1).
use crate::{
    format_v1::{self, Set},
    v2::contract::{is_id, Code, RepoBlob, RepoChangeset, RepoEntry, RepoFileChange},
    Result,
};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// An opened format-1 library. Private fields are A1's to change.
#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    repo_id: String,
    common: String,
}

impl Library {
    /// Open a tree: read `continuo.toml`, require `format = 1` and a UUIDv4 `repo_id`.
    /// Errors: `invalid_format_v1`, `not_found`, `legacy_path_refused` is checked by the caller.
    pub fn open(root: &Path) -> Result<Self> {
        let text = read_text(root, "continuo.toml")?
            .ok_or_else(|| Code::NotFound.err("missing continuo.toml"))?;
        let header = format_v1::parse_header(&text)?;
        Ok(Self {
            root: root.to_owned(),
            repo_id: header.repo_id,
            common: header.common,
        })
    }

    /// Change set of a new empty library: `continuo.toml` (format 1, `repo_id`, `common`),
    /// an empty `sets/<common>.toml` and the fixed `.gitattributes` (`format_v1::GITATTRIBUTES`).
    pub fn init_changeset(repo_id: &str, common: &str) -> Result<RepoChangeset> {
        format_v1::check_header(repo_id, common)?;
        let header = format!("format = 1\nrepo_id = \"{repo_id}\"\ncommon = \"{common}\"\n");
        Ok(RepoChangeset {
            message: "init: create format-1 library".into(),
            parent: None,
            changes: vec![
                change("continuo.toml".into(), None, header),
                change(
                    format!("sets/{common}.toml"),
                    None,
                    Set::default().canonical_toml()?,
                ),
                change(".gitattributes".into(), None, format_v1::GITATTRIBUTES),
            ],
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn repo_id(&self) -> &str {
        &self.repo_id
    }

    /// ID of the common set.
    pub fn common(&self) -> &str {
        &self.common
    }

    /// Full Markdown of `notes/<id>.md`, `None` when absent. Encrypted notes → `blocked` in M1 batch 1.
    pub fn note(&self, id: &str) -> Result<Option<String>> {
        check_id(id)?;
        let path = format!("notes/{id}.md");
        if checked_file(&self.root, &format!("{path}.age"))?.is_some() {
            return Err(Code::Blocked.err("encrypted notes require decryption support"));
        }
        read_text(&self.root, &path)
    }

    /// Parsed `sets/<id>.toml`, `None` when absent. Order of every array is kept.
    pub fn set(&self, id: &str) -> Result<Option<Set>> {
        check_id(id)?;
        let path = format!("sets/{id}.toml");
        read_text(&self.root, &path)?
            .map(|text| format_v1::parse(&path, &text))
            .transpose()
    }

    /// Change that writes `notes/<id>.md` with exactly `markdown`; `before` is the current
    /// entry (bytes and executable bit).
    pub fn put_note(&self, id: &str, markdown: &str) -> Result<RepoFileChange> {
        self.note(id)?;
        let path = format!("notes/{id}.md");
        let before = entry(&self.root, &path)?;
        Ok(change(path, before, markdown))
    }

    /// Change that writes `sets/<id>.toml` in the canonical form of format v1 section 3.
    pub fn put_set(&self, id: &str, set: &Set) -> Result<RepoFileChange> {
        check_id(id)?;
        let path = format!("sets/{id}.toml");
        read_text(&self.root, &path)?;
        let before = entry(&self.root, &path)?;
        Ok(change(path, before, set.canonical_toml()?))
    }

    /// Whole-tree format-1 validation (`format_v1::validate`).
    pub fn validate(&self) -> Result<()> {
        self.check_identity()?;
        format_v1::validate(&self.root, None)?;
        Ok(())
    }

    pub(super) fn check_identity(&self) -> Result<()> {
        let current = Self::open(&self.root)?;
        if current.repo_id != self.repo_id || current.common != self.common {
            return Err(Code::InvalidFormat.err("library header changed since open"));
        }
        Ok(())
    }

    pub(super) fn layout(&self, id: &str) -> Result<format_v1::Layout> {
        check_id(id)?;
        let path = format!("layouts/{id}.toml");
        let text = read_text(&self.root, &path)?
            .ok_or_else(|| Code::InvalidFormat.err("missing layout"))?;
        format_v1::parse(&path, &text)
    }
}

pub(super) fn check_id(id: &str) -> Result<()> {
    if !is_id(id) {
        return Err(Code::InvalidFormat.err("invalid format-1 ID"));
    }
    Ok(())
}

fn change(path: String, before: Option<RepoEntry>, text: impl Into<String>) -> RepoFileChange {
    RepoFileChange {
        path,
        before,
        after: Some(RepoBlob::text(text)),
    }
}

/// Current entry of a library file (bytes and executable bit), `None` when absent.
fn entry(root: &Path, path: &str) -> Result<Option<RepoEntry>> {
    let Some(file) = checked_file(root, path)? else {
        return Ok(None);
    };
    let meta = file.metadata()?;
    if meta.len() > 50_000_000 {
        return Err(Code::TooLarge.err("library file exceeds 50 MB"));
    }
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    Ok(Some(RepoEntry::of(&fs::read(file)?, executable)))
}

// Both readers and materialize must refuse symlinks, including a dangling link
// at a path that would otherwise be treated as a new file.
fn checked_file(root: &Path, path: &str) -> Result<Option<PathBuf>> {
    let outside = || Code::OutOfScope.err("expected a regular file within the library");
    if path.contains(['\\', ':', '\0'])
        || path
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git"))
    {
        return Err(outside());
    }
    let mut current = root.to_owned();
    for part in path.split('/') {
        match current.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return Err(outside()),
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        current.push(part);
    }
    match current.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(Some(current)),
        Ok(_) => Err(outside()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn read_text(root: &Path, path: &str) -> Result<Option<String>> {
    let Some(file) = checked_file(root, path)? else {
        return Ok(None);
    };
    if file.metadata()?.len() > 50_000_000 {
        return Err(Code::TooLarge.err("library file exceeds 50 MB"));
    }
    String::from_utf8(fs::read(file)?)
        .map(Some)
        .map_err(|_| Code::InvalidFormat.err("expected UTF-8 in library file"))
}

/// Write a change set into a plain directory (tests, fresh trees). Verifies each `before`
/// entry (bytes and executable bit), refuses paths that are absolute, contain `..` or leave `root`.
pub fn materialize(root: &Path, changes: &RepoChangeset) -> Result<()> {
    // Preflight the whole batch so a stale later entry cannot leave a partial import.
    let mut paths = BTreeSet::new();
    for change in &changes.changes {
        if !paths.insert(&change.path) {
            return Err(Code::InvalidFormat.err("duplicate change path"));
        }
        let before = entry(root, &change.path)?;
        if before != change.before {
            return Err(Code::PlanChanged.err("library file differs from preview"));
        }
    }
    for change in &changes.changes {
        let file = root.join(&change.path);
        if let Some(blob) = &change.after {
            let parent = file
                .parent()
                .ok_or_else(|| Code::OutOfScope.err("missing parent"))?;
            fs::create_dir_all(parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            temp.write_all(&blob.content)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if blob.executable { 0o755 } else { 0o644 };
                temp.as_file()
                    .set_permissions(fs::Permissions::from_mode(mode))?;
            }
            temp.persist(file).map_err(|e| e.error)?;
        } else if change.before.is_some() {
            fs::remove_file(file)?;
        }
    }
    Ok(())
}
