//! B9: offline vendor snapshots, local Git import, and plans for private reconstructed copies.
//! Only the host may publish the returned repo plan, or apply a copy plan through A3.
//! A lock records storage approval, never device trust or permission to execute.
//!
//! Import all variants of a skill together with prepare_import. For a chunked
//! variant, build copy_plan from the effective Reviewed inventory, authorize
//! its effects and use Writer::apply under the host lock, then bind_copy.
//! No path, source credential or Git diagnostic belongs in a portable lock.
mod fetch;
mod look;

pub(crate) use fetch::{branches, fetch, named_host, Isolated, Named, Want, PATIENCE};
pub(crate) use look::{committed, no_news, skills, unpack, FileKind, Skill, ADD_LIMIT};

use crate::{
    format_v1::{self, is_id, SnapshotFile, SnapshotVerifier},
    v2::{
        contract::{
            is_sha256, redact, sha256_hex, Changeset, Code, EffectKind, Effects, EntryKind,
            FileChange, LocalPaths, NodeKind, NodeState, PathGuard, PathScope, ReadOnlyView,
            RepoBlob, RepoChangeset, RepoFileChange, ScopedView,
        },
        git::control::{read_blobs, Git},
        library::{head, Reviewed},
        programs,
    },
    Error, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Map<T> = BTreeMap<String, T>;
type Names = BTreeSet<String>;
pub const PART_BYTES: u64 = 50_000_000;
pub const SNAPSHOT_WARNING: u64 = 10_000_000;
pub const TOTAL_WARNING: u64 = 200_000_000;
const WINDOW: usize = 64 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    snapshot: Vec<Snapshot>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    id: String,
    variant: String,
    repo: String,
    /// The branch a newer version is looked for on; absent: whatever the source calls its default.
    /// Only a starting point for the person's next look. `commit` alone says what is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    commit: String,
    subdir: String,
    root: String,
    sha256: String,
    license: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    binary_sha256: Map<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    chunks: Vec<Chunks>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Chunks {
    path: String,
    size: u64,
    executable: bool,
    sha256: String,
    parts: Vec<Part>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Part {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Warning {
    UnknownLicense { root: String },
    LargeSnapshot { root: String, bytes: u64 },
    LargeCollection { bytes: u64 },
    CopyRequired { root: String },
}

#[derive(Debug)]
pub struct Report {
    pub files: Map<SnapshotFile>,
    pub warnings: Vec<Warning>,
    pub bytes: u64,
}

/// Something the person can put right: what is wrong, and what to do about it.
pub(crate) fn told(code: Code, what: impl Into<String>, next: &str) -> Error {
    code.err(what)
        .details(json!({"reason": "link", "next": next}))
}
fn invalid(path: &str, hint: &str) -> Error {
    Code::InvalidFormat.err(format!("{path}: {hint}"))
}
fn bad(hint: &str) -> Error {
    invalid("vendor", hint)
}
fn relative(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|p| {
            !matches!(
                p.to_ascii_lowercase().as_str(),
                "" | "."
                    | ".."
                    | ".git"
                    | ".gitattributes"
                    | ".gitignore"
                    | ".gitmodules"
                    | ".lfsconfig"
            )
        })
}
fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn metadata(s: &Snapshot, id: &str) -> bool {
    s.id == id
        && is_id(id)
        && is_id(&s.variant)
        && s.root == format!("vendor/{id}/{}", s.variant)
        && oid(&s.commit)
        && is_sha256(&s.sha256)
        && format_v1::git_remote(&s.repo)
        && s.branch.as_deref().is_none_or(format_v1::git_branch)
        && (s.subdir == "." || relative(&s.subdir))
        && !s.license.trim().is_empty()
        && !s.license.chars().any(char::is_control)
        && s.binary_sha256
            .iter()
            .all(|(p, d)| relative(p) && is_sha256(d))
}
pub(crate) fn hex(bytes: &[u8; 32]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(64);
    for b in bytes {
        let _ = write!(text, "{b:02x}");
    }
    text
}
fn part_path(name: &str, index: usize) -> String {
    format!("{name}.part-{:02}", index + 1)
}
fn part_name(path: &str) -> bool {
    path.rsplit_once(".part-")
        .is_some_and(|(_, n)| n.len() >= 2 && n.bytes().all(|b| b.is_ascii_digit()))
}

impl Chunks {
    fn valid(&self) -> bool {
        relative(&self.path)
            && self.size > PART_BYTES
            && is_sha256(&self.sha256)
            && self.parts.len() as u64 == self.size.div_ceil(PART_BYTES)
            && self.parts.iter().enumerate().all(|(i, p)| {
                p.path == part_path(&self.path, i)
                    && is_sha256(&p.sha256)
                    && p.size == (self.size - i as u64 * PART_BYTES).min(PART_BYTES)
            })
    }
}

/// A5's per-blob check. The whole-tree verifier additionally checks every
/// sibling part, reassembled digest, executable bit and matching lock.
pub(crate) fn reviewed_blob(lock: &str, path: &str, bytes: &[u8], digest: &str) -> bool {
    let fields: Vec<_> = path.splitn(4, '/').collect();
    let ["vendor", id, variant, name] = fields.as_slice() else {
        return false;
    };
    let Ok(lock) = toml::from_str::<Lock>(lock) else {
        return false;
    };
    lock.snapshot.iter().any(|s| {
        if !metadata(s, id) || s.variant != *variant {
            return false;
        }
        if !part_name(name) {
            return s.binary_sha256.get(*name).is_some_and(|d| d == digest);
        }
        s.chunks.iter().any(|c| {
            c.valid()
                && c.parts.iter().enumerate().any(|(i, p)| {
                    p.path == *name
                        && p.size == bytes.len() as u64
                        && p.sha256 == digest
                        && match s.binary_sha256.get(&c.path) {
                            Some(review) => review == &c.sha256,
                            None => text_boundary(bytes, i > 0, i + 1 < c.parts.len()),
                        }
                })
        })
    })
}

// A5 classifies physical blobs independently. A cut inside a UTF-8 scalar
// can make a text part look binary. Only an incomplete scalar at an actual
// join can defer this verdict to the mandatory whole-file Stream check.
fn text_boundary(bytes: &[u8], has_previous: bool, has_next: bool) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    let leading = if has_previous {
        bytes
            .iter()
            .take(3)
            .take_while(|b| **b & 0xc0 == 0x80)
            .count()
    } else {
        0
    };
    match std::str::from_utf8(&bytes[leading..]) {
        Ok(_) => leading != 0,
        Err(error) => has_next && error.error_len().is_none(),
    }
}

// Isolated roots are provided by the host. Pin each intermediate directory,
// never implicitly follow symlinks or block on special files.
#[cfg(unix)]
fn open(root: &Path, path: &str) -> Result<(File, bool, u64)> {
    use std::os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    if !relative(path) {
        return Err(bad("unsafe snapshot path"));
    }
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)?;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let component = std::ffi::CString::new(part).map_err(|_| bad("invalid path"))?;
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | if parts.peek().is_some() {
                libc::O_DIRECTORY
            } else {
                0
            };
        // SAFETY: file and the NUL-terminated name remain alive for the call.
        let fd = unsafe { libc::openat(file.as_raw_fd(), component.as_ptr(), flags) };
        if fd < 0 {
            return Err(bad("missing file or unsafe link"));
        }
        // SAFETY: successful openat transfers a fresh descriptor to File.
        file = unsafe { File::from_raw_fd(fd) };
    }
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(bad("expected a regular file"));
    }
    Ok((file, meta.permissions().mode() & 0o111 != 0, meta.len()))
}
#[cfg(not(unix))]
fn open(_: &Path, _: &str) -> Result<(File, bool, u64)> {
    Err(Code::Blocked.err("vendor reads require no-follow directory handles"))
}

// Carry both incomplete UTF-8 and a look-behind window across read and part
// boundaries. Never include the matched bytes in diagnostics.
#[derive(Default)]
struct Stream {
    hash: Sha256,
    len: u64,
    binary: bool,
    utf8: Vec<u8>,
    prior: Vec<u8>,
    header: Option<Vec<u8>>,
}
impl Stream {
    fn new(path: &str) -> Self {
        Self {
            header: (path == "SKILL.md").then(Vec::new),
            ..Self::default()
        }
    }
    fn feed(&mut self, bytes: &[u8], roots: &[&str]) -> Result<()> {
        self.hash.update(bytes);
        self.len += bytes.len() as u64;
        if !self.binary {
            self.utf8.extend_from_slice(bytes);
            self.binary = bytes.contains(&0);
            if let Err(e) = std::str::from_utf8(&self.utf8) {
                self.binary |= e.error_len().is_some();
                self.utf8.drain(..e.valid_up_to());
            } else {
                self.utf8.clear();
            }
        }
        if let Some(header) = &mut self.header {
            let limit = ScopedView::DEFAULT_LIMIT as usize;
            header.extend_from_slice(&bytes[..bytes.len().min(limit - header.len())]);
        }
        self.prior.extend_from_slice(bytes);
        screen(&self.prior, roots)?;
        let overlap = roots
            .iter()
            .map(|p| p.len())
            .max()
            .unwrap_or_default()
            .max(192);
        self.prior.drain(..self.prior.len().saturating_sub(overlap));
        Ok(())
    }
    /// Digest of what was read when it is not text.
    fn binary_digest(&self) -> Option<String> {
        (self.binary || !self.utf8.is_empty())
            .then(|| format!("{:x}", self.hash.clone().finalize()))
    }
    fn finish(self, executable: bool, approval: Option<&String>) -> Result<SnapshotFile> {
        if let Some(header) = self.header {
            check_skill(&header)?;
        }
        let binary = self.binary || !self.utf8.is_empty();
        let sha256 = self.hash.finalize().into();
        if approval.is_some_and(|d| d != &hex(&sha256)) || (approval.is_none() && binary) {
            return Err(bad("missing or stale binary approval digest"));
        }
        Ok(SnapshotFile {
            sha256,
            executable,
            len: self.len,
        })
    }
}

fn screen(bytes: &[u8], roots: &[&str]) -> Result<()> {
    // Cheap marker pass avoids applying every credential rule at every byte
    // of large binary data where none of the relevant prefixes occur.
    if !bytes.iter().any(|b| b.is_ascii_graphic()) {
        return Ok(());
    }
    let text = String::from_utf8_lossy(bytes);
    let markers = [
        "gh",
        "glpat-",
        "github_pat_",
        "xox",
        "sk-",
        "AIza",
        "npm_",
        "AKIA",
        "Bearer ",
        "-----BEGIN",
    ];
    if (markers.iter().any(|p| text.contains(p)) && redact::suspect(bytes).is_some())
        || text.contains("AGE-SECRET-KEY-")
        || text.contains("/Users/")
        || text.contains("/home/")
        || text.contains(":\\Users\\")
        || roots
            .iter()
            .any(|root| !root.is_empty() && text.contains(root))
    {
        return Err(Code::ScanRejected.err("sensitive or machine-specific snapshot content"));
    }
    Ok(())
}

/// The text of a `SKILL.md`, or as much of it as was read.
fn header(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default(),
    }
}

fn check_skill(bytes: &[u8]) -> Result<()> {
    match head::read(header(bytes)) {
        Ok(_) => Ok(()),
        Err(why) => Err(bad(&why.words())),
    }
}

fn digest(files: &Map<SnapshotFile>) -> String {
    let mut h = Sha256::new();
    for (path, file) in files {
        h.update(path.as_bytes());
        h.update([0, u8::from(file.executable)]);
        h.update(file.sha256);
    }
    format!("{:x}", h.finalize())
}

fn read_lock(root: &Path, path: &str) -> Result<Lock> {
    let (file, exec, len) = open(root, path)?;
    if exec || len > ScopedView::DEFAULT_LIMIT {
        return Err(invalid(path, "invalid lock size or mode"));
    }
    let mut text = String::new();
    file.take(ScopedView::DEFAULT_LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| invalid(path, "invalid lock text"))?;
    if text.len() as u64 != len {
        return Err(invalid(path, "lock changed"));
    }
    screen(text.as_bytes(), &[])?;
    format_v1::parse(path, &text)
}

fn check_names<'a>(paths: impl Iterator<Item = &'a String>) -> Result<()> {
    let mut names = Names::new();
    let mut directories = Names::new();
    for path in paths {
        if !relative(path)
            || crate::format_v1::nfc(path) != path.as_str()
            || directories.contains(&path.to_lowercase())
            || !names.insert(path.to_lowercase())
        {
            return Err(bad("unsafe or colliding file name"));
        }
        let mut parent = Path::new(path).parent();
        while let Some(p) = parent {
            if names.contains(&p.to_string_lossy().to_lowercase()) {
                return Err(bad("file and directory collide"));
            }
            directories.insert(p.to_string_lossy().to_lowercase());
            parent = p.parent();
        }
    }
    Ok(())
}

/// Verify one variant and optionally collect the logical files for an A3 copy.
fn variant(
    root: &Path,
    remaining: &mut Names,
    s: &Snapshot,
    lock: &str,
    mut copy: Option<&mut Map<Vec<u8>>>,
) -> Result<Map<SnapshotFile>> {
    let prefix = format!("{}/", s.root);
    let mut files = Map::new();
    for c in &s.chunks {
        if !c.valid()
            || remaining.contains(&format!("{prefix}{}", c.path))
            || files.contains_key(&c.path)
        {
            return Err(invalid(lock, "invalid or duplicate chunks"));
        }
        let mut stream = Stream::new(&c.path);
        let mut buffer = copy
            .as_mut()
            .map(|output| output.entry(c.path.clone()).or_default());
        for part in &c.parts {
            let path = format!("{prefix}{}", part.path);
            if !remaining.remove(&path) {
                return Err(invalid(lock, "missing or duplicate part"));
            }
            let (file, exec, size) = open(root, &path)?;
            if exec || size != part.size {
                return Err(invalid(lock, "part size or mode differs"));
            }
            let mut hash = Sha256::new();
            consume(file, size, |data| {
                stream.feed(data, &[])?;
                hash.update(data);
                if let Some(output) = &mut buffer {
                    output.extend_from_slice(data);
                }
                Ok(())
            })?;
            if format!("{:x}", hash.finalize()) != part.sha256 {
                return Err(invalid(lock, "part digest mismatch"));
            }
        }
        let file = stream.finish(c.executable, s.binary_sha256.get(&c.path))?;
        if file.len != c.size || hex(&file.sha256) != c.sha256 {
            return Err(invalid(lock, "reassembled digest mismatch"));
        }
        files.insert(c.path.clone(), file);
    }
    let direct: Vec<_> = remaining
        .range(prefix.clone()..)
        .take_while(|p| p.starts_with(&prefix))
        .cloned()
        .collect();
    for path in direct {
        let name = &path[prefix.len()..];
        if part_name(name) || files.contains_key(name) {
            return Err(invalid(lock, "extra part or duplicate file"));
        }
        remaining.remove(&path);
        let (file, exec, len) = open(root, &path)?;
        if len > PART_BYTES {
            return Err(invalid(lock, "oversize file must be chunked"));
        }
        let mut stream = Stream::new(name);
        let mut buffer = copy
            .as_mut()
            .map(|output| output.entry(name.into()).or_default());
        consume(file, len, |data| {
            stream.feed(data, &[])?;
            if let Some(output) = &mut buffer {
                output.extend_from_slice(data);
            }
            Ok(())
        })?;
        files.insert(name.into(), stream.finish(exec, s.binary_sha256.get(name))?);
    }
    check_names(files.keys())?;
    if !files.contains_key("SKILL.md") {
        return Err(invalid(lock, "missing SKILL.md"));
    }
    if s.binary_sha256.keys().any(|p| !files.contains_key(p)) || digest(&files) != s.sha256 {
        return Err(invalid(
            lock,
            "snapshot digest mismatch or unknown approval",
        ));
    }
    Ok(files)
}

/// Recheck a physical vendor blob against the approved inventory without
/// allocating another full part on each pass through the composition layer.
pub(crate) fn physical_entry(root: &Path, path: &str) -> Result<crate::v2::contract::RepoEntry> {
    let (file, executable, len) = open(root, path)?;
    if len > PART_BYTES {
        return Err(Code::TooLarge.err("stored part exceeds 50 MB"));
    }
    let mut hash = Sha256::new();
    consume(file, len, |bytes| {
        hash.update(bytes);
        Ok(())
    })?;
    Ok(crate::v2::contract::RepoEntry {
        sha256: format!("{:x}", hash.finalize()),
        executable,
    })
}

fn consume(mut file: File, len: u64, mut visit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let mut buf = vec![0; WINDOW];
    let mut left = len;
    while left > 0 {
        let size = left.min(WINDOW as u64) as usize;
        file.read_exact(&mut buf[..size])
            .map_err(|_| bad("snapshot changed while reading"))?;
        visit(&buf[..size])?;
        left -= size as u64;
    }
    if file.read(&mut buf[..1])? != 0 {
        return Err(bad("snapshot grew while reading"));
    }
    Ok(())
}

pub struct Verifier;

impl SnapshotVerifier for Verifier {
    fn verify(&self, root: &Path, paths: &Names) -> Result<Map<SnapshotFile>> {
        Ok(inspect(root, paths)?.files)
    }
}

pub fn inspect(root: &Path, paths: &Names) -> Result<Report> {
    let mut remaining = paths.clone();
    let mut report = Report {
        files: Map::new(),
        warnings: vec![],
        bytes: 0,
    };
    check_names(paths.iter())?;
    for path in paths
        .iter()
        .filter(|p| p.matches('/').count() == 2 && p.ends_with("/lock.toml"))
    {
        let id = path.split('/').nth(1).unwrap_or_default();
        if !is_id(id) || !path.starts_with("vendor/") {
            return Err(bad("invalid lock path"));
        }
        remaining.remove(path);
        let lock = read_lock(root, path)?;
        if lock.snapshot.is_empty() {
            return Err(invalid(path, "empty snapshot lock"));
        }
        let mut variants = Names::new();
        for s in lock.snapshot {
            if !metadata(&s, id) || !variants.insert(s.variant.clone()) {
                return Err(invalid(path, "invalid snapshot or duplicate variant"));
            }
            let files = variant(root, &mut remaining, &s, path, None)?;
            let size = files.values().map(|f| f.len).sum();
            warnings(&mut report.warnings, &s, size);
            report.bytes += size;
            for (name, file) in files {
                report.files.insert(format!("{}/{name}", s.root), file);
            }
        }
    }
    if let Some(p) = remaining.first() {
        return Err(invalid(p, "missing matching vendor lock entry"));
    }
    collection_warning(&mut report.warnings, report.bytes);
    Ok(report)
}

fn collection_warning(warnings: &mut Vec<Warning>, bytes: u64) {
    if bytes >= TOTAL_WARNING {
        warnings.push(Warning::LargeCollection { bytes });
    }
}
fn warnings(warnings: &mut Vec<Warning>, s: &Snapshot, size: u64) {
    if s.license.trim().eq_ignore_ascii_case("UNKNOWN") {
        warnings.push(Warning::UnknownLicense {
            root: s.root.clone(),
        });
    }
    if size >= SNAPSHOT_WARNING {
        warnings.push(Warning::LargeSnapshot {
            root: s.root.clone(),
            bytes: size,
        });
    }
    if !s.chunks.is_empty() {
        warnings.push(Warning::CopyRequired {
            root: s.root.clone(),
        });
    }
}

/// Where one stored variant comes from, as the lock records it.
#[derive(Debug, Clone, Serialize)]
pub struct Pin {
    pub variant: String,
    pub repo: String,
    /// `None`: the default branch of the source.
    pub branch: Option<String>,
    pub commit: String,
    pub subdir: String,
    pub license: String,
}

/// The recorded sources of a stored third-party skill, by variant.
pub(crate) fn pins(view: &Reviewed<'_>, id: &str) -> Result<Vec<Pin>> {
    let path = format!("vendor/{id}/lock.toml");
    if !is_id(id) || !view.contains(&path) {
        return Err(Code::NotFound.err("the library stores no third-party skill of this name"));
    }
    let lock: Lock = view.parse(&path)?;
    Ok(lock
        .snapshot
        .into_iter()
        .map(|s| Pin {
            variant: s.variant,
            repo: s.repo,
            branch: s.branch,
            commit: s.commit,
            subdir: s.subdir,
            license: s.license,
        })
        .collect())
}

/// Local input only. The checkout location is never serialized into the lock.
#[derive(Clone)]
pub struct Checkout {
    pub checkout: PathBuf,
    pub variant: String,
    pub repo: String,
    /// What the person named or confirmed, never read off the checkout.
    pub branch: Option<String>,
    pub commit: String,
    pub subdir: String,
    pub license: String,
    /// Host's prior review, indexed by expanded installation-relative path.
    pub binary_sha256: Map<String>,
    /// The person or their source list names `repo`, because the checkout itself names no
    /// usable one. Otherwise its origin has to be exactly `repo`.
    pub declared: bool,
}

/// Binary files the snapshot of this checkout would hold, by installed path, with the digest
/// the person approves by confirming the import that lists them.
pub(crate) fn binaries(guard: &PathGuard, c: &Checkout) -> Result<Map<String>> {
    let mut found = Map::new();
    let entries = capture(c, guard, u64::MAX, Some(&mut found))?;
    Ok(expand_links(&entries, Source::link)?
        .into_iter()
        .filter_map(|(name, source)| Some((name, found.get(&source)?.clone())))
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportStatus {
    Stored,
    Incomplete { id: String },
}

/// A capacity failure exposes no partial plan. A storage callback must commit
/// atomically in staging and leave active files and old links alone.
pub enum Import {
    Ready {
        plan: RepoChangeset,
        warnings: Vec<Warning>,
        id: String,
    },
    Incomplete {
        id: String,
    },
}
impl Import {
    pub fn store(self, publish: impl FnOnce(&RepoChangeset) -> Result<()>) -> Result<ImportStatus> {
        match self {
            Self::Incomplete { id } => Ok(ImportStatus::Incomplete { id }),
            Self::Ready { plan, id, .. } => match publish(&plan) {
                Ok(()) => Ok(ImportStatus::Stored),
                Err(e)
                    if e.code == Code::Io.as_str()
                        || e.code == Code::TooLarge.as_str()
                        || e.code == Code::PushRejected.as_str() =>
                {
                    Ok(ImportStatus::Incomplete { id })
                }
                Err(e) => Err(e),
            },
        }
    }
}

fn dirty() -> Error {
    Code::ExternalChange.err("upstream checkout differs from locked commit")
}

fn git(checkout: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut command = vec!["--literal-pathspecs"];
    command.extend(args);
    Git::default()
        .run_env(
            checkout,
            &command,
            None,
            &[
                ("GIT_NO_LAZY_FETCH", "1".as_ref()),
                ("GIT_ALLOW_PROTOCOL", "".as_ref()),
            ],
        )
        .map_err(|_| Code::Blocked.err("cannot verify local source checkout"))
}
/// The one origin a checkout records; `None` without one, or with several.
pub(crate) fn origin(checkout: &Path) -> Result<Option<String>> {
    let config = git(
        checkout,
        &["config", "--local", "--no-includes", "--null", "--list"],
    )?;
    let config = String::from_utf8(config).map_err(|_| bad("unreadable origin"))?;
    let mut urls = config
        .split('\0')
        .filter_map(|entry| entry.strip_prefix("remote.origin.url\n"));
    Ok(match (urls.next(), urls.next()) {
        (Some(url), None) => Some(url.to_owned()),
        _ => None,
    })
}

pub(crate) fn checked_out(checkout: &Path) -> Result<String> {
    let commit = git(checkout, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    Ok(String::from_utf8_lossy(&commit).trim().to_owned())
}

fn source_identity(c: &Checkout) -> Result<()> {
    let repo = &c.checkout;
    if !c.declared && origin(repo)?.as_deref() != Some(c.repo.as_str()) {
        return Err(Code::Blocked.err("upstream origin mismatch"));
    }
    if git(repo, &["rev-parse", "--verify", "HEAD^{commit}"])?
        != format!("{}\n", c.commit).as_bytes()
    {
        return Err(dirty());
    }
    if !git(
        repo,
        &[
            "diff-index",
            "--cached",
            "--no-ext-diff",
            "--name-only",
            "-z",
            &c.commit,
            "--",
            &c.subdir,
        ],
    )?
    .is_empty()
    {
        return Err(dirty());
    }
    Ok(())
}

// Hash exactly the bytes captured for the plan. Large files are fed a part
// at a time; never re-open a pathname or run an upstream clean filter.
fn check_object(repo: &Path, expected: &str, parts: &[RepoBlob]) -> Result<()> {
    let mut child = Command::new(programs::git()?)
        .current_dir(repo)
        .env_clear()
        .env("PATH", programs::path())
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.autocrlf=false",
            "hash-object",
            "--no-filters",
            "--stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let sent = child.stdin.take().ok_or_else(dirty).and_then(|mut pipe| {
        for part in parts {
            pipe.write_all(&part.content)?;
        }
        Ok(())
    });
    let result = child.wait_with_output()?;
    sent?;
    if !result.status.success() || result.stdout != format!("{expected}\n").as_bytes() {
        return Err(dirty());
    }
    Ok(())
}

enum Source {
    File(Vec<RepoBlob>, SnapshotFile),
    Link(String),
}

/// Resolve links inside a virtual map of verified entries. Never dereference a
/// filesystem link, even briefly when checking if its destination is outside.
fn link_target(path: &str, link: &Path) -> Result<String> {
    use std::path::Component;
    let mut target = PathBuf::from(path);
    target.pop();
    for part in link.components() {
        match part {
            Component::Normal(s) => target.push(s),
            Component::CurDir => (),
            Component::ParentDir if target.pop() => (),
            _ => return Err(bad("link escapes installation root")),
        }
    }
    let target = target
        .to_str()
        .filter(|s| relative(s))
        .ok_or_else(|| bad("unsafe link target"))?;
    Ok(target.into())
}

impl Source {
    fn link(&self) -> Option<&str> {
        match self {
            Self::File(..) => None,
            Self::Link(target) => Some(target),
        }
    }
}

/// Every file as it is stored, by name, and the entry it is: where there is a link, what `link`
/// says it leads to.
fn expand_links<'a, T>(
    entries: &'a Map<T>,
    link: impl Fn(&'a T) -> Option<&'a str>,
) -> Result<Map<String>> {
    let mut out = Map::new();
    let mut stack: Vec<_> = entries
        .keys()
        .map(|k| (k.clone(), k.clone(), Names::new()))
        .collect();
    while let Some((name, src, mut seen)) = stack.pop() {
        if !seen.insert(src.clone()) {
            return Err(bad("cyclic snapshot link"));
        }
        match entries.get(&src).map(&link) {
            Some(None) => {
                if out.insert(name, src).is_some() {
                    return Err(bad("duplicate expanded file"));
                }
            }
            Some(Some(target)) => stack.push((name, target.to_owned(), seen)),
            None => {
                let prefix = format!("{src}/");
                let mut found = false;
                for key in entries
                    .range(prefix.clone()..)
                    .map(|(k, _)| k)
                    .take_while(|k| k.starts_with(&prefix))
                {
                    found = true;
                    stack.push((
                        format!("{name}/{}", &key[prefix.len()..]),
                        key.clone(),
                        seen.clone(),
                    ));
                }
                if !found {
                    return Err(bad("missing link target"));
                }
            }
        }
        if out.len() + stack.len() > ScopedView::MAX_ENTRIES {
            return Err(Code::TooLarge.err("expanded snapshot has too many entries"));
        }
    }
    check_names(out.keys())?;
    Ok(out)
}

fn capacity_error() -> Error {
    Code::TooLarge.err("snapshot exceeds available storage")
}
/// With `review`, binary files are collected there instead of having to be approved already.
fn capture(
    c: &Checkout,
    guard: &PathGuard,
    mut available: u64,
    mut review: Option<&mut Map<String>>,
) -> Result<Map<Source>> {
    guard.verify(&c.checkout)?;
    if !c
        .checkout
        .join(".git")
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
    {
        return Err(bad("expected a local checkout root"));
    }
    let base = if c.subdir == "." {
        c.checkout.clone()
    } else {
        c.checkout.join(&c.subdir)
    };
    guard.verify(&base)?;
    source_identity(c)?;
    let prefix = if c.subdir == "." {
        String::new()
    } else {
        format!("{}/", c.subdir)
    };
    let tree = git(
        &c.checkout,
        &[
            "ls-tree",
            "-r",
            "-z",
            "--full-tree",
            &c.commit,
            "--",
            &c.subdir,
        ],
    )?;
    let mut expected = Map::new();
    let mut left_out = Names::new();
    for record in tree.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        let (head, path) = std::str::from_utf8(record)
            .ok()
            .and_then(|s| s.split_once('\t'))
            .ok_or_else(dirty)?;
        let (mode, hash) = head
            .split_once(" blob ")
            .ok_or_else(|| bad("nested Git repository or unsupported object"))?;
        if let Some(name) = path
            .strip_prefix(&prefix)
            .filter(|name| look::left_out(name, mode))
        {
            left_out.insert(name.to_owned());
            continue;
        }
        let name = path
            .strip_prefix(&prefix)
            .filter(|s| relative(s) && !part_name(s))
            .ok_or_else(|| bad("nested Git metadata or reserved path"))?;
        expected.insert(name.to_owned(), (mode, hash));
    }
    let view = ScopedView::new(&[PathScope::new(&base).tree("")])?;
    let mut dirs = vec![String::new()];
    let mut entries = Map::new();
    let roots = [
        guard.home().to_str().unwrap_or_default(),
        c.checkout.to_str().unwrap_or_default(),
    ];
    while let Some(dir) = dirs.pop() {
        for leaf in view.list(&base.join(&dir))? {
            if dir.is_empty() && c.subdir == "." && leaf == ".git" {
                continue;
            }
            let path = format!("{dir}{leaf}");
            if left_out.contains(&path) {
                continue;
            }
            if !relative(&path) {
                return Err(bad("nested Git metadata or unsafe source path"));
            }
            screen(path.as_bytes(), &roots)?;
            let stat = view.stat(&base.join(&path))?.ok_or_else(dirty)?;
            if stat.kind == NodeKind::Dir {
                dirs.push(format!("{path}/"));
                continue;
            }
            let (mode, hash) = expected.remove(&path).ok_or_else(dirty)?;
            let source = match stat.link {
                Some(link) if mode == "120000" => {
                    let target = link_target(&path, &link)?;
                    check_object(
                        &c.checkout,
                        hash,
                        &[RepoBlob {
                            content: link.as_os_str().as_encoded_bytes().to_vec(),
                            executable: false,
                        }],
                    )?;
                    Source::Link(target)
                }
                None if matches!(mode, "100644" | "100755") => {
                    let (file, exec, len) = open(&base, &path)?;
                    if exec != (mode == "100755") {
                        return Err(dirty());
                    }
                    available = available.checked_sub(len).ok_or_else(capacity_error)?;
                    let mut stream = Stream::new(&path);
                    let mut parts = Vec::new();
                    let mut current = Vec::new();
                    consume(file, len, |mut data| {
                        stream.feed(data, &roots)?;
                        while !data.is_empty() {
                            let n = data.len().min(PART_BYTES as usize - current.len());
                            current.extend_from_slice(&data[..n]);
                            data = &data[n..];
                            if current.len() == PART_BYTES as usize {
                                parts.push(RepoBlob {
                                    content: std::mem::take(&mut current),
                                    executable: exec && len <= PART_BYTES,
                                });
                            }
                        }
                        Ok(())
                    })?;
                    if len == 0 || !current.is_empty() {
                        parts.push(RepoBlob {
                            content: current,
                            executable: exec && len <= PART_BYTES,
                        });
                    }
                    let info = match review.as_mut().zip(stream.binary_digest()) {
                        Some((review, digest)) => {
                            let info = stream.finish(exec, Some(&digest))?;
                            review.insert(path.clone(), digest);
                            info
                        }
                        None => stream.finish(exec, c.binary_sha256.get(&path))?,
                    };
                    check_object(&c.checkout, hash, &parts)?;
                    Source::File(parts, info)
                }
                _ => return Err(dirty()),
            };
            entries.insert(path, source);
        }
    }
    if !expected.is_empty() {
        return Err(dirty());
    }
    source_identity(c)?;
    Ok(entries)
}

fn insert(blobs: &mut Map<RepoBlob>, path: String, blob: RepoBlob) -> Result<()> {
    if blobs.insert(path, blob).is_some() {
        return Err(bad("snapshot part name collision"));
    }
    Ok(())
}

fn build(
    guard: &PathGuard,
    id: &str,
    c: &Checkout,
    blobs: &mut Map<RepoBlob>,
    capacity: u64,
) -> Result<(Snapshot, u64)> {
    let mut s = Snapshot {
        id: id.into(),
        root: format!("vendor/{id}/{}", c.variant),
        variant: c.variant.clone(),
        repo: c.repo.clone(),
        branch: c.branch.clone(),
        commit: c.commit.clone(),
        subdir: c.subdir.clone(),
        license: c.license.clone(),
        binary_sha256: c.binary_sha256.clone(),
        sha256: "0".repeat(64),
        chunks: vec![],
    };
    if !metadata(&s, id) {
        return Err(bad("invalid snapshot source"));
    }
    let mut entries = capture(c, guard, capacity, None)?;
    let expanded = expand_links(&entries, Source::link)?;
    if !expanded.contains_key("SKILL.md") {
        return Err(bad("missing SKILL.md"));
    }
    let mut files = Map::new();
    let mut size = 0;
    // Collect aliases first so the original buffers can be moved without cloning.
    let mut aliases: Map<Vec<String>> = Map::new();
    for (name, source) in expanded {
        aliases.entry(source).or_default().push(name);
    }
    for (source, names) in aliases {
        let Some(Source::File(mut parts, file)) = entries.remove(&source) else {
            return Err(dirty());
        };
        let digest = hex(&file.sha256);
        let approved = c.binary_sha256.contains_key(&source);
        let mut names = names.into_iter().peekable();
        while let Some(name) = names.next() {
            if name == "SKILL.md" {
                check_skill(&parts.first().ok_or_else(dirty)?.content)?;
            }
            if approved && c.binary_sha256.get(&name) != Some(&digest) {
                return Err(bad("missing expanded binary approval"));
            }
            if file.len > capacity - size {
                return Err(capacity_error());
            }
            let data = if names.peek().is_some() {
                parts.clone()
            } else {
                std::mem::take(&mut parts)
            };
            if data.len() > 1 {
                let mut records = vec![];
                for (i, blob) in data.into_iter().enumerate() {
                    let path = part_path(&name, i);
                    records.push(Part {
                        path: path.clone(),
                        size: blob.content.len() as u64,
                        sha256: sha256_hex(&blob.content),
                    });
                    insert(blobs, format!("{}/{path}", s.root), blob)?;
                }
                s.chunks.push(Chunks {
                    path: name.clone(),
                    size: file.len,
                    executable: file.executable,
                    sha256: digest.clone(),
                    parts: records,
                });
            } else {
                insert(
                    blobs,
                    format!("{}/{name}", s.root),
                    data.into_iter().next().ok_or_else(dirty)?,
                )?;
            }
            size += file.len;
            files.insert(name, file.clone());
        }
    }
    if s.binary_sha256
        .iter()
        .any(|(path, d)| files.get(path).is_none_or(|f| &hex(&f.sha256) != d))
    {
        return Err(bad("invalid binary approval"));
    }
    s.sha256 = digest(&files);
    Ok((s, size))
}

/// All variants and the lock are one change. Capacity is the storage available
/// for a new snapshot, including the lock. Do not stage or activate partial data.
pub fn prepare_import(
    guard: &PathGuard,
    view: &Reviewed<'_>,
    parent: &str,
    id: &str,
    sources: &[Checkout],
    capacity: u64,
) -> Result<Import> {
    if !is_id(id) || sources.is_empty() {
        return Err(bad("missing skill or variants"));
    }
    if view.contains(&format!("skills/{id}/SKILL.md"))
        || view.contains(&format!("skills/{id}.tar.age"))
        || view.contains(&format!("deleted/skills/{id}.toml"))
    {
        return Err(Code::AlreadyExists.err("skill ID is occupied or deleted"));
    }
    view.recheck()?;
    let prefix = format!("vendor/{id}/");
    let mut lock = Lock { snapshot: vec![] };
    let mut notes = vec![];
    let mut blobs = Map::new();
    let mut stored = 0;
    let mut variants = Names::new();
    for source in sources {
        if !variants.insert(source.variant.clone()) {
            return Err(bad("duplicate variant"));
        }
        let (snapshot, size) = match build(guard, id, source, &mut blobs, capacity - stored) {
            Ok(result) => result,
            Err(e) if e.code == Code::TooLarge.as_str() => {
                return Ok(Import::Incomplete { id: id.into() })
            }
            Err(e) => return Err(e),
        };
        stored += size;
        warnings(&mut notes, &snapshot, size);
        lock.snapshot.push(snapshot);
    }
    let (mut previous, other) = view.vendor_inventory(&prefix);
    let total = stored + other;
    collection_warning(&mut notes, total);
    let text = toml_edit::ser::to_string(&lock).map_err(|_| bad("invalid snapshot lock"))?;
    if text.len() as u64 > ScopedView::DEFAULT_LIMIT || stored + text.len() as u64 > capacity {
        return Ok(Import::Incomplete { id: id.into() });
    }
    screen(
        text.as_bytes(),
        &[guard.home().to_str().unwrap_or_default()],
    )?;
    insert(
        &mut blobs,
        format!("{prefix}lock.toml"),
        RepoBlob::text(text),
    )?;
    check_names(blobs.keys())?;
    let mut changes = vec![];
    for (path, blob) in blobs {
        let before = previous.remove(&path);
        if before.as_ref() != Some(&blob.entry()) {
            changes.push(RepoFileChange {
                path,
                before,
                after: Some(blob),
            });
        }
    }
    for (path, entry) in previous {
        changes.push(RepoFileChange {
            path,
            before: Some(entry),
            after: None,
        });
    }
    let plan = RepoChangeset {
        parent: Some(parent.into()),
        changes,
        message: format!("import: vendor/{id}"),
    };
    Ok(Import::Ready {
        plan,
        warnings: notes,
        id: id.into(),
    })
}

/// This is a plan, not an authorization. Only bind a copy after the write
/// has been locally authorized and durably completed by Writer.
pub struct CopyPlan {
    pub source: PathBuf,
    pub changes: Changeset,
    pub effects: Effects,
}

fn destination(
    view: &Reviewed<'_>,
    guard: &PathGuard,
    paths: &LocalPaths,
    id: &str,
    variant: &str,
) -> Result<(String, PathBuf)> {
    if !is_id(id) || !is_id(variant) {
        return Err(bad("invalid copy identity"));
    }
    let root = format!("vendor/{id}/{variant}");
    let digest = view.previous(EntryKind::Skill, id)?;
    let path = paths.out().join(&root).join(digest);
    guard.verify(&path)?;
    if path.starts_with(view.library().root()) || view.library().root().starts_with(&path) {
        return Err(Code::OutOfScope.err("copy overlaps library"));
    }
    Ok((root, path))
}

pub fn copy_plan(
    view: &Reviewed<'_>,
    guard: &PathGuard,
    paths: &LocalPaths,
    id: &str,
    variant_id: &str,
) -> Result<CopyPlan> {
    view.recheck()?;
    let (root, source) = destination(view, guard, paths, id, variant_id)?;
    let lock_path = format!("vendor/{id}/lock.toml");
    let lock: Lock = view.parse(&lock_path)?;
    let s = lock
        .snapshot
        .iter()
        .find(|s| s.variant == variant_id && s.root == root)
        .ok_or_else(|| bad("missing variant"))?;
    let mut changes = Changeset::default();
    let mut effects = Effects::none();
    let expected = view.vendor_files(&root);
    if source.try_exists()? {
        verify_copy(&source, &expected)?;
    } else {
        let mut contents = Map::new();
        let (entries, _) = view.vendor_inventory(&format!("{root}/"));
        let mut remaining = entries.into_keys().collect();
        let actual = variant(
            view.library().root(),
            &mut remaining,
            s,
            &lock_path,
            Some(&mut contents),
        )?;
        if actual != expected || !remaining.is_empty() {
            return Err(Code::PlanChanged.err("approved snapshot changed"));
        }
        for (name, bytes) in contents {
            let file = actual
                .get(&name)
                .ok_or_else(|| bad("missing logical file"))?;
            let mode = if file.executable { 0o700 } else { 0o600 };
            changes.changes.push(FileChange {
                path: source.join(&name),
                before: None,
                after: Some(NodeState::file_mode(bytes, mode)),
                fragments: vec![],
            });
        }
        effects.push(
            EffectKind::ExecutableContent,
            Some(root),
            "别人写的技能，要先在这台电脑上看过",
        );
    }
    view.recheck()?;
    Ok(CopyPlan {
        source,
        changes,
        effects,
    })
}

/// Derive the destination again from the approved version. Never trust a
/// caller-supplied path or an apply-success flag.
pub fn bind_copy(
    view: &mut Reviewed<'_>,
    guard: &PathGuard,
    paths: &LocalPaths,
    id: &str,
    variant: &str,
) -> Result<()> {
    view.recheck()?;
    let (root, path) = destination(view, guard, paths, id, variant)?;
    verify_copy(&path, &view.vendor_files(&root))?;
    view.copies.insert(root, path);
    Ok(())
}

pub(crate) fn copy_header(root: &Path) -> Result<String> {
    let (file, _, _) = open(root, "SKILL.md")?;
    let mut bytes = vec![];
    file.take(ScopedView::DEFAULT_LIMIT)
        .read_to_end(&mut bytes)?;
    Ok(header(&bytes).to_owned())
}

pub(crate) fn verify_copy(root: &Path, expected: &Map<SnapshotFile>) -> Result<()> {
    let changed = || Code::ExternalChange.err("reconstructed copy differs from approved snapshot");
    if expected.is_empty() || !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(changed());
    }
    let mut dirs = vec![String::new()];
    let mut seen = Names::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(root.join(&dir))? {
            let entry = entry?;
            let path = format!("{dir}{}", entry.file_name().to_str().ok_or_else(changed)?);
            if !relative(&path) {
                return Err(changed());
            }
            let ty = entry.file_type()?;
            if ty.is_dir() {
                dirs.push(format!("{path}/"));
                continue;
            }
            if !ty.is_file() {
                return Err(changed());
            }
            let record = expected.get(&path).ok_or_else(changed)?;
            let (file, exec, len) = open(root, &path)?;
            if record.len != len || exec != record.executable {
                return Err(changed());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if file.metadata()?.permissions().mode() & 0o7777
                    != if exec { 0o700 } else { 0o600 }
                {
                    return Err(changed());
                }
            }
            let mut hash = Sha256::new();
            consume(file, len, |bytes| {
                hash.update(bytes);
                Ok(())
            })?;
            if hash.finalize().as_slice() != record.sha256 {
                return Err(changed());
            }
            seen.insert(path);
        }
    }
    if !seen.iter().eq(expected.keys()) {
        return Err(changed());
    }
    Ok(())
}

#[test]
fn size_warnings_start_at_decimal_thresholds() {
    let snapshot = Snapshot {
        id: "paint".into(),
        variant: "default".into(),
        repo: "https://example.invalid/a.git".into(),
        branch: None,
        commit: "1".repeat(40),
        subdir: ".".into(),
        root: "vendor/paint/default".into(),
        sha256: "a".repeat(64),
        license: "MIT".into(),
        binary_sha256: Map::new(),
        chunks: vec![],
    };
    let mut notes = vec![];
    warnings(&mut notes, &snapshot, 9_999_999);
    collection_warning(&mut notes, 199_999_999);
    assert!(notes.is_empty());
    warnings(&mut notes, &snapshot, 10_000_000);
    collection_warning(&mut notes, 200_000_000);
    assert_eq!(
        notes,
        [
            Warning::LargeSnapshot {
                root: snapshot.root,
                bytes: 10_000_000
            },
            Warning::LargeCollection { bytes: 200_000_000 }
        ]
    );
}

#[test]
fn stream_keeps_utf8_and_screening_state_between_parts() {
    assert!(text_boundary(&[0xe7, 0xba], false, true));
    assert!(text_boundary(&[0xa2], true, false));
    assert!(!text_boundary(&[0xa2], false, true));
    assert!(!text_boundary(&[0xe7, 0xba], true, false));
    assert!(!text_boundary(&[0xa2, 0], true, false));
    assert!(!text_boundary(&[0xff], true, true));
    let mut stream = Stream::new("body");
    stream.feed(&[0xe7, 0xba], &[]).unwrap();
    stream.feed(&[0xa2], &[]).unwrap();
    assert_eq!(
        stream.finish(false, None).unwrap().sha256.as_slice(),
        Sha256::digest("红").as_slice()
    );
    let mut stream = Stream::new("body");
    stream.feed(b"ghp_", &[]).unwrap();
    assert_eq!(
        stream.feed(&[b'x'; 36], &[]).unwrap_err().code,
        "scan_rejected"
    );
}

#[test]
fn chunk_numbering_and_sizes_are_canonical_even_past_ninety_nine() {
    let mut c = Chunks {
        path: "asset".into(),
        size: 100 * PART_BYTES,
        executable: false,
        sha256: "a".repeat(64),
        parts: (0..100)
            .map(|i| Part {
                path: part_path("asset", i),
                size: PART_BYTES,
                sha256: "a".repeat(64),
            })
            .collect(),
    };
    assert!(c.valid());
    assert_eq!(c.parts[99].path, "asset.part-100");
    c.parts.swap(0, 1);
    assert!(!c.valid());
    c.parts.swap(0, 1);
    c.parts[99].size = 0;
    assert!(!c.valid());
}
