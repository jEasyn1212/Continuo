//! Library read and change planning over a format-1 tree (`docs/m1-interfaces.md` § A1).
//!
//! Reads come from a checked-out tree (the active worktree); writes are returned as
//! `RepoFileChange`s for A5 to commit, never written into the active worktree directly.
//! `materialize` writes a change set into a plain directory for tests and fresh trees.
//! Reuse `crate::format_v1` for parsing and validation (A1 owns `format_v1/` in batch 1).
use crate::{
    format_v1::{self, Set, SkillMetadata, SnapshotFile, SnapshotVerifier},
    v2::contract::{
        is_id, redact, sha256_hex, Code, EntryKind, RepoBlob, RepoChangeset, RepoEntry,
        RepoFileChange, SkillFile, SkillInstall,
    },
    v2::{
        effective::held,
        secrets::{
            encrypt::Skill,
            sealed::{self, Clear, Opener},
        },
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Arc,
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

    pub fn skill_metadata(&self, id: &str) -> Result<Option<SkillMetadata>> {
        check_id(id)?;
        let path = format!("skills.d/{id}.toml");
        read_text(&self.root, &path)?
            .map(|text| {
                let meta: SkillMetadata = format_v1::parse(&path, &text)?;
                meta.check_fields(&path)?;
                Ok(meta)
            })
            .transpose()
    }

    /// Like put_set, this may be batched with creation of the referenced files.
    pub fn put_skill_metadata(&self, id: &str, meta: &SkillMetadata) -> Result<RepoFileChange> {
        check_id(id)?;
        let path = format!("skills.d/{id}.toml");
        meta.check_fields(&path)?;
        if meta.requires.iter().any(|name| name == id) {
            return Err(Code::InvalidFormat.err("skill requires itself"));
        }
        let before = entry(&self.root, &path)?;
        Ok(change(path, before, meta.canonical_toml()?))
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
    if path.starts_with("vendor/") {
        return checked_file(root, path)?
            .map(|_| crate::v2::vendor::physical_entry(root, path))
            .transpose();
    }
    Ok(read_blob(root, path)?.map(|blob| blob.entry()))
}

fn read_blob(root: &Path, path: &str) -> Result<Option<RepoBlob>> {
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
    Ok(Some(RepoBlob {
        content: fs::read(file)?,
        executable,
    }))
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

/// How an entry is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage {
    Plain,
    /// Whole-file ciphertext (`.md.age`, `.tar.age`).
    Encrypted,
    /// A locked snapshot under `vendor/<id>/`.
    ThirdParty,
}

/// One file `Reviewed::write` puts into an entry.
#[derive(Debug, Clone, Copy)]
pub struct Edit<'a> {
    pub content: &'a str,
    /// Package-relative file of a skill; `SKILL.md` when absent. Other kinds are one file.
    pub path: Option<&'a str>,
    /// Execute bit of a skill file; an existing file keeps its own when absent.
    pub executable: Option<bool>,
}

/// Pinned to a host-provided approved inventory. Never derive this inventory
/// from the active checkout. Recheck bytes again at use time.
pub struct Reviewed<'a> {
    library: &'a Library,
    entries: &'a BTreeMap<String, RepoEntry>,
    vendor: BTreeMap<String, SnapshotFile>,
    pub(crate) copies: BTreeMap<String, PathBuf>,
    /// Set only where the text is rendered on this machine (`Reviewed::opened`).
    opener: Option<Arc<Opener>>,
}

impl Library {
    pub fn reviewed<'a>(
        &'a self,
        entries: &'a BTreeMap<String, RepoEntry>,
    ) -> Result<Reviewed<'a>> {
        self.reviewed_with(entries, format_v1::SNAPSHOTS)
    }

    pub fn reviewed_with<'a>(
        &'a self,
        entries: &'a BTreeMap<String, RepoEntry>,
        verifier: &dyn SnapshotVerifier,
    ) -> Result<Reviewed<'a>> {
        let mut reviewed = Reviewed {
            library: self,
            entries,
            vendor: BTreeMap::new(),
            copies: BTreeMap::new(),
            opener: None,
        };
        reviewed.recheck()?;
        self.check_identity()?;
        let verified = format_v1::inspect(&self.root, None, verifier).map_err(|mut e| {
            e.message = redact::redact(&e.message);
            e
        })?;
        if !verified.paths.iter().eq(entries.keys()) {
            return Err(Code::Blocked.err("library inventory differs from approved version"));
        }
        reviewed.vendor = verified.vendor;
        Ok(reviewed)
    }
}

impl Reviewed<'_> {
    pub fn library(&self) -> &Library {
        self.library
    }

    /// Repository paths of the approved inventory (B2), in order. (`paths(kind, id)` is the
    /// private membership helper of one entry.)
    pub fn approved_paths(&self) -> impl Iterator<Item = &str> + '_ {
        self.entries.keys().map(String::as_str)
    }

    pub fn recheck(&self) -> Result<()> {
        if !format_v1::inventory(&self.library.root)?
            .iter()
            .eq(self.entries.keys())
        {
            return Err(Code::ExternalChange.err("library inventory changed"));
        }
        for (root, path) in &self.copies {
            crate::v2::vendor::verify_copy(path, &self.vendor_files(root))?;
        }
        self.check_bytes()
    }

    fn check_bytes(&self) -> Result<()> {
        for (path, expected) in self.entries {
            if entry(&self.library.root, path)?.as_ref() != Some(expected) {
                return Err(Code::ExternalChange.err("library differs from approved version"));
            }
        }
        Ok(())
    }

    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(path)
    }

    pub(crate) fn read(&self, path: &str) -> Result<RepoBlob> {
        let expected = self
            .entries
            .get(path)
            .ok_or_else(|| Code::NotFound.err("missing library file"))?;
        let changed = || Code::ExternalChange.err("library file changed");
        let blob = read_blob(&self.library.root, path)?.ok_or_else(changed)?;
        if blob.entry() != *expected {
            return Err(changed());
        }
        Ok(blob)
    }

    fn text(&self, path: &str) -> Result<String> {
        let bytes = self.read(path)?.content;
        if redact::suspect(&bytes).is_some() {
            return Err(Code::Blocked.err("credential-like content in library"));
        }
        String::from_utf8(bytes).map_err(|_| Code::InvalidFormat.err("invalid text"))
    }

    pub fn parse<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        format_v1::parse(path, &self.text(path)?)
    }

    /// Read encrypted entries too, opened in memory with this device's key: for composing what
    /// is written on this machine. Without it an encrypted entry is refused, so an operation
    /// that returns library text never holds it.
    pub(crate) fn opened(mut self, opener: Arc<Opener>) -> Self {
        self.opener = Some(opener);
        self
    }

    /// The approved ciphertext at `path`, opened. `None` when the library has no such file.
    fn open(&self, path: &str) -> Result<Option<Arc<Clear>>> {
        if !self.contains(path) {
            return Ok(None);
        }
        let opener = self
            .opener
            .as_ref()
            .ok_or_else(|| Code::Blocked.err("an encrypted entry is not shown"))?;
        let tree = |p: &str| {
            self.contains(p)
                .then(|| self.read(p).map(|blob| blob.content))
                .transpose()
        };
        opener
            .open(path, &self.read(path)?.content, &tree)
            .map(Some)
    }

    /// Files of the encrypted skill that owns `root` (`skills/<id>` or a variant below it), and
    /// the prefix of `root` inside the package.
    fn sealed_package(&self, root: &str) -> Result<Option<(String, Arc<Clear>, String)>> {
        let Some(rest) = root.strip_prefix("skills/") else {
            return Ok(None);
        };
        let (id, variant) = rest.split_once('/').unwrap_or((rest, ""));
        let path = format!("skills/{id}.tar.age");
        let prefix = if variant.is_empty() {
            String::new()
        } else {
            format!("{variant}/")
        };
        Ok(self.open(&path)?.map(|clear| (path, clear, prefix)))
    }

    /// Version of a skill as composed. For an encrypted one it is the digest its files would
    /// have in plain text, so encrypting them again for a new recipient list changes nothing.
    pub(crate) fn version(&self, id: &str) -> Result<String> {
        let Some((path, clear, _)) = self.sealed_package(&format!("skills/{id}"))? else {
            return self.previous(EntryKind::Skill, id);
        };
        let files = package_files(&path, &clear)?;
        let mut paths: Vec<(String, bool, String)> = files
            .iter()
            .map(|(name, blob)| {
                (
                    format!("skills/{id}/{name}"),
                    blob.executable,
                    sha256_hex(&blob.content),
                )
            })
            .collect();
        let metadata = format!("skills.d/{id}.toml");
        if let Some(entry) = self.entries.get(&metadata) {
            paths.push((metadata, entry.executable, entry.sha256.clone()));
        }
        Ok(logical_digest(
            paths
                .iter()
                .map(|(path, exec, sha)| Ok((path.as_str(), (*exec, decode_digest(sha)?))))
                .collect::<Result<_>>()?,
        ))
    }

    /// Where agents read an on-demand note: the worktree, or this machine's private copy of an
    /// encrypted one.
    pub(crate) fn note_source(&self, id: &str, sha256: &str) -> Result<PathBuf> {
        match &self.opener {
            Some(opener) if self.contains(&format!("notes/{id}.md.age")) => {
                held::note_path(opener.env().paths(), id, sha256)
            }
            _ => Ok(self.library.root.join(format!("notes/{id}.md"))),
        }
    }

    /// Where a skill is installed from. A verified vendor copy and an encrypted skill's private
    /// copy (0700) are only ever copied, never linked to.
    pub(crate) fn skill_source(
        &self,
        id: &str,
        root: &str,
        files: &[SkillFile],
        requested: SkillInstall,
    ) -> Result<(PathBuf, SkillInstall)> {
        if let Some(copy) = self.vendor_copy(root) {
            return Ok((copy.to_owned(), SkillInstall::Copy));
        }
        match &self.opener {
            Some(opener) if self.contains(&format!("skills/{id}.tar.age")) => Ok((
                held::skill_dir(opener.env().paths(), id, files)?,
                SkillInstall::Copy,
            )),
            _ => Ok((self.library.root.join(root), requested)),
        }
    }

    pub fn note(&self, id: &str) -> Result<(format_v1::Note, String, String)> {
        check_id(id)?;
        let path = format!("notes/{id}.md");
        let sealed = format!("{path}.age");
        if let Some(clear) = self.open(&sealed)? {
            let Clear::Note(text) = &*clear else {
                return Err(sealed::malformed(&sealed));
            };
            if redact::suspect(text.as_bytes()).is_some() {
                return Err(sealed::credential(&sealed));
            }
            let (meta, body) =
                format_v1::split_note(&path, id, text).map_err(|_| sealed::malformed(&sealed))?;
            return Ok((meta, body.to_owned(), sha256_hex(text.as_bytes())));
        }
        let text = self.text(&path)?;
        let (meta, body) = format_v1::split_note(&path, id, &text)?;
        Ok((meta, body.to_owned(), self.entries[&path].sha256.clone()))
    }

    /// Local-only secrets have a virtual record; never read a keychain value.
    pub fn previous_secret(&self, id: &str) -> Result<String> {
        use sha2::{Digest, Sha256};
        check_id(id)?;
        if id == "recovery-key" {
            return Err(Code::InvalidFormat.err("reserved secret ID"));
        }
        let path = format!("secrets/{id}.age");
        let digest = if let Some(entry) = self.entries.get(&path) {
            decode_digest(&entry.sha256)?
        } else {
            let manifest: toml::Table = self.parse("secrets/manifest.toml")?;
            if !manifest
                .get("local_only")
                .and_then(|v| v.as_array())
                .is_some_and(|a| a.iter().any(|n| n.as_str() == Some(id)))
            {
                return Err(Code::NotFound.err("missing secret"));
            }
            Sha256::digest(b"local_only").into()
        };
        Ok(logical_digest(BTreeMap::from([(
            path.as_str(),
            (false, digest),
        )])))
    }

    /// Every entry of the approved inventory with how it is stored: notes, skills (written here,
    /// encrypted or third-party), connections, sets and layouts.
    pub fn stored(&self) -> BTreeMap<(EntryKind, String), Storage> {
        let mut out = BTreeMap::new();
        for path in self.entries.keys() {
            let Some((dir, rest)) = path.split_once('/') else {
                continue;
            };
            let single = |suffix: &str| rest.strip_suffix(suffix).map(str::to_owned);
            let found = match dir {
                "notes" => match single(".md.age") {
                    Some(id) => Some((EntryKind::Note, id, Storage::Encrypted)),
                    None => single(".md").map(|id| (EntryKind::Note, id, Storage::Plain)),
                },
                "skills" => match (single(".tar.age"), rest.split_once('/')) {
                    (_, Some((id, _))) => Some((EntryKind::Skill, id.to_owned(), Storage::Plain)),
                    (Some(id), None) => Some((EntryKind::Skill, id, Storage::Encrypted)),
                    _ => None,
                },
                "vendor" => rest
                    .split_once('/')
                    .map(|(id, _)| (EntryKind::Skill, id.to_owned(), Storage::ThirdParty)),
                "mcp" => single(".toml").map(|id| (EntryKind::Mcp, id, Storage::Plain)),
                "sets" => single(".toml").map(|id| (EntryKind::Set, id, Storage::Plain)),
                "layouts" => single(".toml").map(|id| (EntryKind::Layout, id, Storage::Plain)),
                _ => None,
            };
            if let Some((kind, id, storage)) = found.filter(|(_, id, _)| is_id(id)) {
                out.insert((kind, id), storage);
            }
        }
        out
    }

    /// Every file of an entry as the library sees it, relative to the entry: a package's own
    /// files, a snapshot's files as `<variant>/<path>`. `None` for the kinds that are one file.
    pub fn package(&self, id: &str) -> Vec<SkillFile> {
        let own = format!("skills/{id}/");
        let snapshot = format!("vendor/{id}/");
        let mut files: Vec<SkillFile> = self
            .entries
            .iter()
            .filter_map(|(path, entry)| {
                Some(SkillFile {
                    path: path.strip_prefix(&own)?.to_owned(),
                    sha256: entry.sha256.clone(),
                    len: self
                        .library
                        .root
                        .join(path)
                        .metadata()
                        .map_or(0, |m| m.len()),
                    executable: entry.executable,
                })
            })
            .collect();
        files.extend(self.vendor.iter().filter_map(|(path, file)| {
            Some(SkillFile {
                path: path.strip_prefix(&snapshot)?.to_owned(),
                sha256: crate::v2::vendor::hex(&file.sha256),
                len: file.len,
                executable: file.executable,
            })
        }));
        files
    }

    /// Physical membership for rename/delete. Stored parts and locks move together.
    fn paths(&self, kind: EntryKind, id: &str) -> Vec<&str> {
        let stem = format!("{}/{id}", kind.dir());
        let single = format!("{stem}.toml");
        let note = format!("{stem}.md");
        let encrypted = format!("{note}.age");
        let package = format!("{stem}/");
        let vendor = format!("vendor/{id}/");
        let archive = format!("{stem}.tar.age");
        let metadata = format!("skills.d/{id}.toml");
        self.entries
            .keys()
            .map(String::as_str)
            .filter(|&path| match kind {
                EntryKind::Note => path == note || path == encrypted,
                EntryKind::Skill => {
                    path.starts_with(&package)
                        || path.starts_with(&vendor)
                        || path == archive
                        || path == metadata
                }
                _ => path == single,
            })
            .collect()
    }

    /// Include the lock and skills.d, but never storage parts.
    pub fn previous(&self, kind: EntryKind, id: &str) -> Result<String> {
        check_id(id)?;
        let mut records = BTreeMap::new();
        for path in self.paths(kind, id) {
            if path.starts_with("vendor/") && path != format!("vendor/{id}/lock.toml") {
                continue;
            }
            let file = &self.entries[path];
            records.insert(path, (file.executable, decode_digest(&file.sha256)?));
        }
        if kind == EntryKind::Skill {
            let prefix = format!("vendor/{id}/");
            for (path, file) in &self.vendor {
                if path.starts_with(&prefix) {
                    records.insert(path, (file.executable, file.sha256));
                }
            }
        }
        if records.is_empty() {
            return Err(Code::NotFound.err("missing library entry"));
        }
        Ok(logical_digest(records))
    }

    pub(crate) fn vendor_files(&self, root: &str) -> BTreeMap<String, SnapshotFile> {
        let prefix = format!("{root}/");
        self.vendor
            .iter()
            .filter_map(|(path, file)| Some((path.strip_prefix(&prefix)?.to_owned(), file.clone())))
            .collect()
    }

    pub fn vendor_copy(&self, root: &str) -> Option<&Path> {
        self.copies.get(root).map(PathBuf::as_path)
    }

    pub fn skill_files(&self, root: &str) -> Result<Vec<SkillFile>> {
        let prefix = format!("{root}/");
        let mut files = Vec::new();
        if let Some((path, clear, prefix)) = self.sealed_package(root)? {
            for (name, blob) in package_files(&path, &clear)? {
                if let Some(relative) = name.strip_prefix(&prefix) {
                    files.push(SkillFile {
                        path: relative.into(),
                        sha256: sha256_hex(&blob.content),
                        len: blob.content.len() as u64,
                        executable: blob.executable,
                    });
                }
            }
            if !files.iter().any(|f| f.path == "SKILL.md") {
                return Err(sealed::malformed(&path));
            }
            return Ok(files);
        }
        if let Some(copy) = self.vendor_copy(root) {
            let expected = self.vendor_files(root);
            crate::v2::vendor::verify_copy(copy, &expected)?;
            files.extend(expected.into_iter().map(|(path, file)| SkillFile {
                path,
                sha256: crate::v2::vendor::hex(&file.sha256),
                len: file.len,
                executable: file.executable,
            }));
        } else if root.starts_with("vendor/") {
            for (path, file) in &self.vendor {
                if let Some(relative) = path.strip_prefix(&prefix) {
                    let Some(entry) = self.entries.get(path) else {
                        return Err(Code::Blocked
                            .err("chunked skill requires a verified reconstructed copy"));
                    };
                    if decode_digest(&entry.sha256)? != file.sha256
                        || entry.executable != file.executable
                    {
                        return Err(Code::Blocked.err("snapshot differs from verified copy"));
                    }
                    files.push(SkillFile {
                        path: relative.into(),
                        len: file.len,
                        sha256: entry.sha256.clone(),
                        executable: file.executable,
                    });
                }
            }
        } else {
            for (path, entry) in self.entries {
                if let Some(relative) = path.strip_prefix(&prefix) {
                    let len = self.read(path)?.content.len() as u64;
                    files.push(SkillFile {
                        path: relative.into(),
                        len,
                        sha256: entry.sha256.clone(),
                        executable: entry.executable,
                    });
                }
            }
        }
        if !files.iter().any(|f| f.path == "SKILL.md") {
            return Err(Code::Blocked.err("missing applicable skill variant"));
        }
        Ok(files)
    }

    pub fn skill_name(&self, root: &str) -> Result<String> {
        if let Some(copy) = self.vendor_copy(root) {
            return crate::v2::vendor::copy_name(copy);
        }
        if let Some((path, clear, prefix)) = self.sealed_package(root)? {
            let text = package_files(&path, &clear)?
                .get(&format!("{prefix}SKILL.md"))
                .and_then(|blob| std::str::from_utf8(&blob.content).ok())
                .ok_or_else(|| sealed::malformed(&path))?;
            if redact::suspect(text.as_bytes()).is_some() {
                return Err(sealed::credential(&path));
            }
            return Ok(header(text).map_err(|_| sealed::malformed(&path))?.0);
        }
        Ok(self.skill_header(root)?.0)
    }

    /// `name` and `description` of a plain package's `SKILL.md`; both are required.
    pub fn skill_header(&self, root: &str) -> Result<(String, String)> {
        header(&self.text(&format!("{root}/SKILL.md"))?)
    }
}

fn package_files<'a>(path: &str, clear: &'a Clear) -> Result<&'a Skill> {
    match clear {
        Clear::Skill(files) => Ok(files),
        Clear::Note(_) => Err(sealed::malformed(path)),
    }
}

/// `name` and `description` in the frontmatter of a `SKILL.md`.
fn header(text: &str) -> Result<(String, String)> {
    let mut lines = text.lines();
    let malformed = || Code::InvalidFormat.err("invalid SKILL.md frontmatter");
    if lines.next() != Some("---") {
        return Err(malformed());
    }
    let mut header = String::new();
    for line in lines {
        if line == "---" {
            let fields: serde_yaml::Mapping =
                serde_yaml::from_str(&header).map_err(|_| malformed())?;
            let field = |key: &str| {
                fields
                    .get(key)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
                    .ok_or_else(malformed)
            };
            let description = field("description")?;
            return Ok((field("name")?, description));
        }
        header.push_str(line);
        header.push('\n');
    }
    Err(malformed())
}

fn decode_digest(hex: &str) -> Result<[u8; 32]> {
    if !crate::v2::contract::is_sha256(hex) {
        return Err(Code::InvalidFormat.err("invalid digest"));
    }
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|_| Code::InvalidFormat.err("invalid digest"))?;
    }
    Ok(out)
}

/// Format v1 §7. Keys are repository-relative logical paths in UTF-8 order.
pub fn logical_digest(records: BTreeMap<&str, (bool, [u8; 32])>) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for (path, (executable, digest)) in records {
        hash.update(path.as_bytes());
        hash.update([0, u8::from(executable)]);
        hash.update(digest);
    }
    format!("{:x}", hash.finalize())
}

impl Reviewed<'_> {
    /// Return a single plan for A5. The service supplies the approved parent,
    /// authorizes the resulting effects and re-plans under the transaction lock.
    pub fn rename_id(
        &self,
        parent: &str,
        kind: EntryKind,
        id: &str,
        new_id: &str,
    ) -> Result<RepoChangeset> {
        check_id(new_id)?;
        if !self.paths(kind, new_id).is_empty()
            || self.contains(&format!("deleted/{}/{new_id}.toml", kind.dir()))
        {
            return Err(Code::AlreadyExists.err("destination ID already used or deleted"));
        }
        self.edit(parent, kind, id, Some(new_id))
    }

    pub fn delete(
        &self,
        parent: &str,
        kind: EntryKind,
        id: &str,
        expected: &str,
    ) -> Result<RepoChangeset> {
        if self.previous(kind, id)? != expected {
            return Err(Code::PlanChanged.err("entry changed since preview"));
        }
        self.edit(parent, kind, id, None)
    }

    /// Write one file of an entry. A set is written in its canonical form (format v1 §3), every
    /// other file byte for byte. `expected` is `previous` as the caller read it: an existing
    /// entry is never replaced without it, and a changed one is `plan_changed`. Ciphertext goes
    /// through the secrets transaction and a snapshot through its source.
    pub fn write(
        &self,
        parent: &str,
        kind: EntryKind,
        id: &str,
        edit: Edit<'_>,
        expected: Option<&str>,
    ) -> Result<RepoChangeset> {
        check_id(id)?;
        let dir = kind.dir();
        match self.stored().get(&(kind, id.to_owned())) {
            None if self.contains(&format!("deleted/{dir}/{id}.toml")) => {
                return Err(Code::AlreadyExists
                    .err("this ID was deleted and is never reused; choose another ID"))
            }
            None if expected.is_some() => {
                return Err(Code::PlanChanged.err("the entry no longer exists; read it again"))
            }
            None => {}
            Some(Storage::Encrypted) => {
                return Err(Code::Blocked.err(
                    "this entry is encrypted; ciphertext edits require the secrets transaction",
                ))
            }
            Some(Storage::ThirdParty) => return Err(Code::Blocked.err(
                "this skill is a locked third-party snapshot; update it from its source instead",
            )),
            Some(Storage::Plain) => match expected {
                None => {
                    return Err(Code::AlreadyExists.err(
                        "this entry already exists; read it and pass its version as expected",
                    ))
                }
                Some(e) if e != self.previous(kind, id)? => {
                    return Err(
                        Code::PlanChanged.err("the entry changed since it was read; read it again")
                    )
                }
                Some(_) => {}
            },
        }
        if kind != EntryKind::Skill && (edit.path.is_some() || edit.executable.is_some()) {
            return Err(Code::InvalidParams.err("path and executable only address skill files"));
        }
        let path = match kind {
            EntryKind::Note => format!("notes/{id}.md"),
            EntryKind::Skill => format!("skills/{id}/{}", edit.path.unwrap_or("SKILL.md")),
            _ => format!("{dir}/{id}.toml"),
        };
        // Refuses `..`, `.git`, links and a file used as a directory.
        checked_file(&self.library.root, &path)?;
        let before = self.entries.get(&path).cloned();
        let content = match kind {
            EntryKind::Set => self.set_text(id, &path, edit.content)?,
            _ => edit.content.to_owned(),
        };
        let blob = RepoBlob {
            content: content.into_bytes(),
            executable: edit
                .executable
                .unwrap_or_else(|| before.as_ref().is_some_and(|b| b.executable)),
        };
        Ok(RepoChangeset {
            message: format!("library: write {dir}/{id}"),
            parent: Some(parent.to_owned()),
            changes: vec![RepoFileChange {
                path,
                before,
                after: Some(blob),
            }],
        })
    }

    /// The canonical form of a written set. An entry taken out of the set takes its limit with
    /// it; a limit on something the set never used is a mistake and refused.
    fn set_text(&self, id: &str, path: &str, content: &str) -> Result<String> {
        let mut set: Set = format_v1::parse(path, content)?;
        if self.contains(path) {
            let prior = self.library.set(id)?.unwrap_or_default();
            let now = set.clone();
            for kind in [EntryKind::Note, EntryKind::Skill, EntryKind::Mcp] {
                if let Some(only) = set.only.of_mut(kind) {
                    only.retain(|id, _| now.references(kind, id) || !prior.references(kind, id));
                }
            }
        }
        set.canonical_toml()
    }

    fn move_file(&self, kind: EntryKind, id: &str, path: &str, to: &str) -> Result<RepoFileChange> {
        let (root, tail) = path
            .split_once('/')
            .ok_or_else(|| Code::InvalidFormat.err("invalid entry path"))?;
        let suffix = tail
            .strip_prefix(id)
            .ok_or_else(|| Code::InvalidFormat.err("wrong entry ID"))?;
        let mut blob = self.read(path)?;
        if kind == EntryKind::Note {
            let text = self.text(path)?;
            let (mut header, body) = format_v1::split_note(path, id, &text)?;
            if header.name.is_some() {
                header.name = Some(to.into());
                let yaml = serde_yaml::to_string(&header)
                    .map_err(|_| Code::InvalidFormat.err("invalid note header"))?;
                blob = RepoBlob::text(format!("---\n{yaml}---\n{body}"));
            }
        } else if root == "vendor" && suffix == "/lock.toml" {
            let mut lock: toml::Table = self.parse(path)?;
            let snapshots = lock
                .get_mut("snapshot")
                .and_then(|v| v.as_array_mut())
                .ok_or_else(|| Code::InvalidFormat.err("invalid lock"))?;
            for item in snapshots {
                let variant = item
                    .get("variant")
                    .and_then(|v| v.as_str())
                    .filter(|s| is_id(s))
                    .ok_or_else(|| Code::InvalidFormat.err("invalid snapshot"))?;
                let new_root = format!("vendor/{to}/{variant}");
                item["id"] = to.into();
                item["root"] = new_root.into();
            }
            blob = RepoBlob::text(encode_table(&lock)?);
        }
        Ok(RepoFileChange {
            path: format!("{root}/{to}{suffix}"),
            before: None,
            after: Some(blob),
        })
    }

    fn edit(
        &self,
        parent: &str,
        kind: EntryKind,
        id: &str,
        new: Option<&str>,
    ) -> Result<RepoChangeset> {
        let previous = self.previous(kind, id)?;
        self.recheck()?;
        let dir = kind.dir();
        let owned: BTreeSet<_> = self.paths(kind, id).into_iter().collect();
        let mut changes = Vec::new();
        for path in &owned {
            if *path == format!("notes/{id}.md.age") || *path == format!("skills/{id}.tar.age") {
                return Err(Code::Blocked.err("ciphertext edits require the secrets transaction"));
            }
            changes.push(RepoFileChange {
                path: path.to_string(),
                before: Some(self.entries[*path].clone()),
                after: None,
            });
            if let Some(to) = new {
                changes.push(self.move_file(kind, id, path, to)?);
            }
        }
        for path in self.entries.keys() {
            if owned.contains(&path.as_str()) {
                continue;
            }
            let edited = if path.starts_with("sets/")
                && matches!(kind, EntryKind::Note | EntryKind::Skill | EntryKind::Mcp)
            {
                let mut set: Set = self.parse(path)?;
                let initial = set.clone();
                match kind {
                    EntryKind::Note => {
                        rewrite_ids(&mut set.always, id, new);
                        rewrite_ids(&mut set.manual, id, new);
                        set.on_demand.retain_mut(|d| rewrite(&mut d.note, id, new));
                    }
                    EntryKind::Skill => rewrite_ids(&mut set.skills, id, new),
                    EntryKind::Mcp => rewrite_ids(&mut set.mcp, id, new),
                    _ => continue,
                }
                if let Some(only) = set.only.of_mut(kind) {
                    if let (Some(agents), Some(to)) = (only.remove(id), new) {
                        only.insert(to.to_owned(), agents);
                    }
                }
                (set != initial).then(|| set.canonical_toml()).transpose()?
            } else if kind == EntryKind::Skill && path.starts_with("skills.d/") {
                let mut meta: SkillMetadata = self.parse(path)?;
                if meta.requires.iter().any(|r| r == id) {
                    if new.is_none() {
                        return Err(Code::Blocked.err("skill still required by another skill"));
                    }
                    rewrite_ids(&mut meta.requires, id, new);
                    Some(meta.canonical_toml()?)
                } else {
                    None
                }
            } else if kind == EntryKind::Set
                && path == "continuo.toml"
                && id == self.library.common()
            {
                let to = new.ok_or_else(|| Code::Blocked.err("cannot remove common set"))?;
                let mut header: toml::Table = self.parse(path)?;
                header.insert("common".into(), to.into());
                Some(encode_table(&header)?)
            } else if kind == EntryKind::Set && path.starts_with("layouts/") {
                rewrite_layout(self.parse(path)?, id, new)?
            } else if kind == EntryKind::Skill && path.starts_with("mcp/") {
                let mut mcp: toml::Table = self.parse(path)?;
                let mut changed = false;
                for (key, value) in &mut mcp {
                    if matches!(key.as_str(), "command" | "cwd" | "args" | "env" | "x") {
                        changed |= rewrite_skill_dir(value, id, new)?;
                    }
                }
                changed.then(|| encode_table(&mcp)).transpose()?
            } else {
                None
            };
            if let Some(text) = edited {
                changes.push(change(path.clone(), Some(self.entries[path].clone()), text));
            }
        }
        changes.push(change(
            format!("deleted/{dir}/{id}.toml"),
            None,
            format!("id = \"{id}\"\nprevious = \"{previous}\"\n"),
        ));
        let action = if new.is_some() { "rename" } else { "delete" };
        Ok(RepoChangeset {
            message: format!("library: {action} {dir}/{id}"),
            parent: Some(parent.to_owned()),
            changes,
        })
    }
}

fn rewrite_layout(mut layout: toml::Table, id: &str, new: Option<&str>) -> Result<Option<String>> {
    let mut changed = false;
    let mut update = |value: &mut toml::Value| -> Result<()> {
        if value.as_str() == Some(id) {
            *value = new
                .ok_or_else(|| Code::Blocked.err("persona still selected by layout"))?
                .into();
            changed = true;
        }
        Ok(())
    };
    for target in layout
        .get_mut("targets")
        .and_then(|v| v.as_array_mut())
        .into_iter()
        .flatten()
    {
        if let Some(value) = target.get_mut("set") {
            update(value)?;
        }
        if let Some(profiles) = target
            .get_mut("native_profiles")
            .and_then(|v| v.as_table_mut())
        {
            for (_, value) in profiles {
                update(value)?;
            }
        }
    }
    changed.then(|| encode_table(&layout)).transpose()
}

fn encode_table(table: &toml::Table) -> Result<String> {
    toml_edit::ser::to_string(table).map_err(|_| Code::InvalidFormat.err("invalid structured file"))
}

fn rewrite(value: &mut String, id: &str, new: Option<&str>) -> bool {
    if value != id {
        return true;
    }
    if let Some(to) = new {
        *value = to.to_owned();
        true
    } else {
        false
    }
}

fn rewrite_ids(values: &mut Vec<String>, id: &str, new: Option<&str>) {
    values.retain_mut(|v| rewrite(v, id, new));
}

fn rewrite_skill_dir(value: &mut toml::Value, id: &str, new: Option<&str>) -> Result<bool> {
    let mut changed = false;
    match value {
        toml::Value::String(s) => {
            let token = format!("${{skill_dir:{id}}}");
            if s.contains(&token) {
                let to =
                    new.ok_or_else(|| Code::Blocked.err("skill still used by a connection"))?;
                *s = s.replace(&token, &format!("${{skill_dir:{to}}}"));
                changed = true;
            }
        }
        toml::Value::Array(a) => {
            for v in a {
                changed |= rewrite_skill_dir(v, id, new)?;
            }
        }
        toml::Value::Table(t) => {
            for (_, v) in t {
                changed |= rewrite_skill_dir(v, id, new)?;
            }
        }
        _ => (),
    }
    Ok(changed)
}

impl Reviewed<'_> {
    pub(crate) fn vendor_inventory(&self, prefix: &str) -> (BTreeMap<String, RepoEntry>, u64) {
        let existing = self
            .entries
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(path, entry)| (path.clone(), entry.clone()))
            .collect();
        let other = self
            .vendor
            .iter()
            .filter(|(path, _)| !path.starts_with(prefix))
            .map(|(_, file)| file.len)
            .sum();
        (existing, other)
    }
}
