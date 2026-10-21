//! Complete immutable Skill packages. Files are source; SQL is only an index.
use crate::{
    capability,
    model::Event,
    store::{private_permissions, Store},
    Error, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_PACKAGE: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 2048;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub relative: String,
    pub hash: String,
    pub size: u64,
    #[serde(rename = "executable_bit")]
    pub executable: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub digest: String,
    pub name: String,
    pub description: String,
    pub files: Vec<File>,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Local,
    Github {
        owner: String,
        repo: String,
        reference: String,
        directory: String,
        commit: String,
    },
}
#[derive(Serialize, Deserialize)]
struct Candidate {
    package: Package,
    source: Source,
}
#[derive(Serialize, Deserialize)]
struct Stage {
    candidates: Vec<Candidate>,
    local_source: Option<PathBuf>,
}
fn invalid(message: impl Into<String>) -> Error {
    Error::new("invalid_skill_package", message)
}
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn normal(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && !s.contains(['\\', '\0'])
        && !s.chars().any(char::is_control)
        && Path::new(s)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && Path::new(s)
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
            == s
}
fn name_valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn package_digest(p: &Package) -> Result<String> {
    Ok(hash(&serde_json::to_vec(&(
        &p.name,
        &p.description,
        &p.files,
    ))?))
}
impl Package {
    pub fn validate(&self) -> Result<()> {
        if !name_valid(&self.name)
            || self.description.is_empty()
            || self.description.len() > 1024
            || self.files.is_empty()
            || self.files.len() > MAX_FILES
            || !valid_hash(&self.digest)
        {
            return Err(invalid(
                "Skill needs valid name, description and a bounded file tree",
            ));
        }
        let mut names = BTreeSet::new();
        let mut folded = BTreeSet::new();
        let mut total = 0u64;
        for f in &self.files {
            if !normal(&f.relative)
                || !valid_hash(&f.hash)
                || f.size > MAX_FILE
                || !names.insert(&f.relative)
                || !folded.insert(f.relative.to_lowercase())
                || f.relative.split('/').any(|s| s == ".git")
            {
                return Err(invalid("Invalid, duplicate or oversized package entry"));
            }
            total = total.saturating_add(f.size);
        }
        if total > MAX_PACKAGE
            || !names.contains(&"SKILL.md".to_string())
            || package_digest(self)? != self.digest
        {
            return Err(invalid("Skill tree checksum, size or SKILL.md is invalid"));
        }
        for path in &names {
            let mut parent = Path::new(path).parent();
            while let Some(p) = parent {
                if names.contains(&p.to_string_lossy().to_string()) {
                    return Err(invalid("A package file is also used as a directory"));
                }
                parent = p.parent();
            }
        }
        Ok(())
    }
}
impl Source {
    pub fn validate(&self) -> Result<()> {
        if let Source::Github {
            owner,
            repo,
            reference,
            directory,
            commit,
        } = self
        {
            if !coordinate(owner)
                || !coordinate(repo)
                || !valid_ref(reference)
                || (!directory.is_empty() && !normal(directory))
                || commit.len() != 40
                || !commit.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err(invalid("Invalid GitHub provenance"));
            }
        }
        Ok(())
    }
}
fn coordinate(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_ .".contains(&b))
        && !s.contains(' ')
}
fn valid_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && !s.starts_with('-')
        && !s.contains("..")
        && !s.contains(['~', '^', ':', '?', '*', '[', '\\', ' '])
        && !s.chars().any(char::is_control)
}
fn guarded(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(invalid("Choose an absolute, non-traversing path"));
    }
    let mut cursor = PathBuf::new();
    for c in path.components() {
        cursor.push(c);
        match fs::symlink_metadata(&cursor) {
            Ok(m) if m.file_type().is_symlink() || (!m.is_file() && !m.is_dir()) => {
                return Err(invalid(
                    "Package paths must not contain symlinks or special files",
                ))
            }
            Ok(m) if m.is_file() => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if m.nlink() != 1 {
                        return Err(invalid("Hard-linked package files are unsupported"));
                    }
                }
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
fn root(store: &Store) -> Result<PathBuf> {
    Ok(fs::canonicalize(&store.data_dir)?)
}
fn private_dir(path: &Path) -> Result<()> {
    guarded(path)?;
    fs::create_dir_all(path)?;
    private_permissions(path, true)
}
fn blob_path(store: &Store, h: &str) -> Result<PathBuf> {
    if !valid_hash(h) {
        return Err(invalid("Invalid blob hash"));
    }
    Ok(root(store)?.join(".continuo/skill-blobs").join(h))
}
pub fn read_blob(store: &Store, h: &str) -> Result<Vec<u8>> {
    let p = blob_path(store, h)?;
    guarded(&p)?;
    if fs::metadata(&p)
        .map_err(|_| {
            Error::new(
                "skill_content_missing",
                "Skill files are missing; restore complete package contents",
            )
        })?
        .len()
        > MAX_FILE
    {
        return Err(invalid("Blob too large"));
    }
    let bytes = fs::read(p)?;
    if hash(&bytes) != h {
        return Err(Error::new(
            "skill_content_changed",
            "Stored Skill content was modified",
        ));
    }
    Ok(bytes)
}
pub fn store_blob(store: &Store, h: &str, bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 > MAX_FILE || hash(bytes) != h {
        return Err(invalid("Invalid package blob"));
    }
    let p = blob_path(store, h)?;
    private_dir(p.parent().unwrap())?;
    if p.exists() {
        read_blob(store, h)?;
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(p.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    private_permissions(tmp.path(), false)?;
    match tmp.persist_noclobber(&p) {
        Ok(_) => (),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            read_blob(store, h)?;
        }
        Err(e) => return Err(e.error.into()),
    }
    Ok(())
}
pub fn package_of(event: &Event) -> Result<Option<Package>> {
    if event.kind != "capability" {
        return Ok(None);
    }
    Ok(capability::Profile::parse(&event.data)?.package)
}
pub fn required_blobs(events: &[Event]) -> Result<BTreeMap<String, u64>> {
    let mut out = BTreeMap::new();
    for e in events {
        if let Some(p) = package_of(e)? {
            p.validate()?;
            for f in p.files {
                if out
                    .insert(f.hash.clone(), f.size)
                    .is_some_and(|old| old != f.size)
                {
                    return Err(invalid("Blob sizes disagree"));
                }
            }
        }
    }
    Ok(out)
}
pub fn package_path(store: &Store, p: &Package) -> Result<PathBuf> {
    p.validate()?;
    Ok(root(store)?
        .join(".continuo/skill-packages")
        .join(&p.digest)
        .join(&p.name))
}
pub fn ensure_package(store: &Store, p: &Package) -> Result<PathBuf> {
    p.validate()?;
    let destination = package_path(store, p)?;
    guarded(&destination)?;
    if destination.exists() {
        for f in &p.files {
            let path = destination.join(&f.relative);
            guarded(&path)?;
            if !path.is_file()
                || fs::metadata(&path)?.len() != f.size
                || hash(&fs::read(&path)?) != f.hash
            {
                return Err(Error::new(
                    "skill_content_changed",
                    "Skill snapshot was changed externally; restore it before applying",
                ));
            }
        }
        let mut actual = vec![];
        collect_files(&destination, &destination, &mut actual)?;
        if actual.len() != p.files.len() {
            return Err(Error::new(
                "skill_content_changed",
                "Skill snapshot contains external files",
            ));
        }
        return Ok(destination);
    }
    let parent = destination.parent().unwrap().parent().unwrap();
    private_dir(parent)?;
    let tmp = tempfile::tempdir_in(parent)?;
    let source = tmp.path().join(&p.name);
    private_dir(&source)?;
    for f in &p.files {
        let bytes = read_blob(store, &f.hash)?;
        if bytes.len() as u64 != f.size {
            return Err(invalid("Blob size does not match manifest"));
        }
        let path = source.join(&f.relative);
        private_dir(path.parent().unwrap())?;
        fs::write(&path, bytes)?;
        set_mode(&path, f.executable)?;
    }
    let full = tmp.path();
    match crate::workspace::projects::rename_new(full, destination.parent().unwrap()) {
        Ok(()) => {}
        Err(e) if destination.exists() => {
            ensure_package(store, p)?;
            let _ = e;
        }
        Err(e) => return Err(e),
    }
    Ok(destination)
}
fn set_mode(path: &Path, executable: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if executable { 0o700 } else { 0o600 }),
        )?;
    }
    #[cfg(not(unix))]
    private_permissions(path, false)?;
    Ok(())
}
fn collect_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    guarded(dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_name() == ".git" || entry.file_name() == ".DS_Store" {
            continue;
        }
        guarded(&path)?;
        let m = fs::metadata(&path)?;
        if m.is_dir() {
            collect_files(root, &path, out)?;
        } else {
            if m.len() > MAX_FILE || out.len() >= MAX_FILES {
                return Err(invalid("Skill exceeds file/count limits"));
            }
            out.push(path.strip_prefix(root).unwrap().to_owned());
        }
    }
    Ok(())
}
#[derive(Deserialize)]
struct SkillMetadata {
    name: String,
    description: String,
}
fn inspect_dir(store: &Store, dir: &Path) -> Result<Package> {
    guarded(dir)?;
    let entry = dir.join("SKILL.md");
    guarded(&entry)?;
    if fs::metadata(&entry)?.len() > 65536 {
        return Err(invalid("SKILL.md exceeds 64 KiB"));
    }
    let text = fs::read_to_string(&entry)?;
    let text = text.trim_start_matches('\u{feff}');
    let text = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or_else(|| invalid("SKILL.md needs YAML front matter"))?;
    let end = text
        .lines()
        .scan(0usize, |offset, line| {
            let old = *offset;
            *offset += line.len() + 1;
            Some((old, line))
        })
        .find(|(_, l)| l.trim() == "---")
        .map(|(i, _)| i)
        .ok_or_else(|| invalid("SKILL.md front matter is incomplete"))?;
    let meta: SkillMetadata = serde_yaml::from_str(&text[..end])
        .map_err(|_| invalid("SKILL.md needs valid name and description"))?;
    let mut paths = vec![];
    collect_files(dir, dir, &mut paths)?;
    paths.sort();
    let mut files = vec![];
    let mut total = 0;
    for relative in paths {
        let path = dir.join(&relative);
        let bytes = fs::read(&path)?;
        total += bytes.len() as u64;
        if total > MAX_PACKAGE {
            return Err(invalid("Skill exceeds 64 MiB"));
        }
        let hash = hash(&bytes);
        store_blob(store, &hash, &bytes)?;
        let executable = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::metadata(&path)?.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                false
            }
        };
        files.push(File {
            relative: relative.to_string_lossy().replace('\\', "/"),
            hash,
            size: bytes.len() as u64,
            executable,
        });
    }
    let mut p = Package {
        digest: String::new(),
        name: meta.name,
        description: meta.description,
        files,
    };
    p.digest = package_digest(&p)?;
    p.validate()?;
    ensure_package(store, &p)?;
    Ok(p)
}
fn scan(
    store: &Store,
    dir: &Path,
    relative: &str,
    candidates: &mut Vec<(Package, String)>,
    depth: usize,
    visited: &mut usize,
) -> Result<()> {
    *visited += 1;
    if *visited > 4096 || depth > 10 {
        return Err(invalid("Selected source tree exceeds discovery limits"));
    }
    guarded(dir)?;
    if dir.join("SKILL.md").is_file() {
        candidates.push((inspect_dir(store, dir)?, relative.into()));
        if candidates.len() > 128 {
            return Err(invalid("At most 128 Skill candidates per import"));
        }
        return Ok(());
    }
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || ["node_modules", "target", "vendor"].contains(&name.as_str()) {
            continue;
        }
        if e.file_type()?.is_dir() {
            scan(
                store,
                &e.path(),
                &if relative.is_empty() {
                    name
                } else {
                    format!("{relative}/{name}")
                },
                candidates,
                depth + 1,
                visited,
            )?
        }
    }
    Ok(())
}
fn extract_zip(path: &Path) -> Result<tempfile::TempDir> {
    guarded(path)?;
    if fs::metadata(path)?.len() > 128 * 1024 * 1024 {
        return Err(invalid("ZIP exceeds 128 MiB"));
    }
    let mut zip =
        zip::ZipArchive::new(fs::File::open(path)?).map_err(|_| invalid("Invalid ZIP"))?;
    if zip.len() > 10000 {
        return Err(invalid("ZIP has too many entries"));
    }
    let tmp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir())?)?;
    let mut total = 0u64;
    let mut names = BTreeSet::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|_| invalid("Invalid ZIP entry"))?;
        let name = f.name().trim_end_matches('/').to_string();
        if !normal(&name) || !names.insert(name.clone()) {
            return Err(invalid("Unsafe or duplicate ZIP entry"));
        }
        let mode = f.unix_mode().unwrap_or(0);
        if mode & 0o170000 == 0o120000 {
            return Err(invalid("ZIP symlinks are unsupported"));
        }
        let path = tmp.path().join(&name);
        if f.is_dir() {
            private_dir(&path)?;
            continue;
        }
        if f.size() > MAX_FILE {
            return Err(invalid("ZIP file exceeds 8 MiB"));
        }
        private_dir(path.parent().unwrap())?;
        let mut bytes = vec![];
        (&mut f).take(MAX_FILE + 1).read_to_end(&mut bytes)?;
        total += bytes.len() as u64;
        if bytes.len() as u64 > MAX_FILE || total > 256 * 1024 * 1024 {
            return Err(invalid("ZIP expanded size exceeds limit"));
        }
        fs::write(&path, bytes)?;
        set_mode(&path, mode & 0o111 != 0)?;
    }
    Ok(tmp)
}
fn save_stage(store: &Store, stage: Stage) -> Result<Value> {
    if stage.candidates.is_empty() {
        return Err(invalid(
            "No complete Skill directory containing SKILL.md was found",
        ));
    }
    let serialized = serde_json::to_vec(&stage)?;
    if serialized.len() > 2 * 1024 * 1024 {
        return Err(invalid("Selected source contains too many files for one preview; select a specific Skill directory"));
    }
    let ticket = Uuid::new_v4().to_string();
    let dir = root(store)?.join(".continuo/skill-staging");
    private_dir(&dir)?;
    let file = dir.join(format!("{ticket}.json"));
    fs::write(&file, serialized)?;
    private_permissions(&file, false)?;
    Ok(json!({"ticket":ticket,"candidates":stage.candidates,"automatic_installation":false}))
}
fn load_stage(store: &Store, ticket: &str) -> Result<Stage> {
    if Uuid::parse_str(ticket)
        .ok()
        .map(|u| u.to_string())
        .as_deref()
        != Some(ticket)
    {
        return Err(invalid("Invalid import ticket"));
    }
    let file = root(store)?
        .join(".continuo/skill-staging")
        .join(format!("{ticket}.json"));
    guarded(&file)?;
    if fs::metadata(&file)?.len() > 2 * 1024 * 1024 {
        return Err(invalid("Import ticket too large"));
    }
    Ok(serde_json::from_slice(&fs::read(file)?)?)
}
pub fn preview_local(store: &Store, path: &str) -> Result<Value> {
    let path = PathBuf::from(path);
    guarded(&path)?;
    let vault = root(store)?;
    if path.starts_with(&vault) {
        return Err(invalid("Select a source outside the Continuo vault"));
    }
    let zip = if path.is_file() {
        Some(extract_zip(&path)?)
    } else {
        None
    };
    let source = zip.as_ref().map(|z| z.path()).unwrap_or(&path);
    let mut entries = vec![];
    scan(store, source, "", &mut entries, 0, &mut 0)?;
    save_stage(
        store,
        Stage {
            candidates: entries
                .into_iter()
                .map(|(package, _)| Candidate {
                    package,
                    source: Source::Local,
                })
                .collect(),
            local_source: Some(path),
        },
    )
}
fn github_coordinates(url: &str) -> Result<(String, String)> {
    let u = url::Url::parse(url).map_err(|_| invalid("Use a GitHub HTTPS repository URL"))?;
    let parts: Vec<_> = u.path().trim_matches('/').split('/').collect();
    if u.scheme() != "https"
        || u.host_str() != Some("github.com")
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || (parts.len() != 2 && (parts.len() < 4 || !["tree", "blob"].contains(&parts[2])))
        || !coordinate(parts[0])
        || !coordinate(parts[1])
    {
        return Err(invalid(
            "Use https://github.com/owner/repo; provide branch and Skill directory separately",
        ));
    }
    Ok((parts[0].into(), parts[1].trim_end_matches(".git").into()))
}
pub fn preview_github(
    store: &Store,
    url: &str,
    reference: Option<&str>,
    directory: Option<&str>,
) -> Result<Value> {
    let (owner, repo) = github_coordinates(url)?;
    let parsed = url::Url::parse(url).map_err(|_| invalid("Invalid GitHub URL"))?;
    let parts: Vec<_> = parsed.path().trim_matches('/').split('/').collect();
    let inferred_ref = if parts.len() > 3 { parts[3] } else { "HEAD" };
    let mut inferred_directory = if parts.len() > 4 {
        parts[4..].join("/")
    } else {
        String::new()
    };
    if parts.get(2) == Some(&"blob") {
        inferred_directory = inferred_directory
            .strip_suffix("/SKILL.md")
            .unwrap_or(if inferred_directory == "SKILL.md" {
                ""
            } else {
                &inferred_directory
            })
            .to_string();
    }
    let reference = reference.unwrap_or(inferred_ref);
    let directory = directory.unwrap_or(&inferred_directory);
    if !valid_ref(reference) || (!directory.is_empty() && !normal(directory)) {
        return Err(invalid(
            "Invalid branch/tag/commit or repository-relative directory",
        ));
    }
    let remote = format!("https://github.com/{owner}/{repo}.git");
    preview_git_source(store, &owner, &repo, reference, directory, &remote)
}
fn preview_git_source(
    store: &Store,
    owner: &str,
    repo: &str,
    reference: &str,
    directory: &str,
    remote: &str,
) -> Result<Value> {
    let tmp = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir())?)?;
    let budget = Duration::from_secs(90);
    let start = std::time::Instant::now();
    let run = |args: &[&str], limit| -> Result<Vec<u8>> {
        let remaining = budget
            .checked_sub(start.elapsed())
            .ok_or_else(|| Error::new("skill_download_timeout", "Skill download timed out"))?;
        let mut cmd = crate::workspace::projects::vcs_command("git", tmp.path());
        cmd.env("GIT_LFS_SKIP_SMUDGE", "1").args(args);
        crate::workspace::projects::bounded_output(cmd, remaining, limit)
    };
    run(&["init", "--quiet"], 1024)?;
    run(&["remote", "add", "origin", &remote], 1024)?;
    run(
        &[
            "fetch",
            "--quiet",
            "--depth=1",
            "--no-tags",
            "origin",
            reference,
        ],
        1024,
    )?;
    let commit = String::from_utf8(run(&["rev-parse", "FETCH_HEAD"], 1024)?)
        .map_err(|_| invalid("Invalid Git commit"))?
        .trim()
        .to_string();
    // Preserve original bytes despite source export attributes.
    fs::create_dir_all(tmp.path().join(".git/info"))?;
    fs::write(
        tmp.path().join(".git/info/attributes"),
        "* -export-ignore -export-subst\n",
    )?;
    let bytes = run(
        &["archive", "--format=zip", "FETCH_HEAD"],
        128 * 1024 * 1024,
    )?;
    let archive = tmp.path().join("source.zip");
    fs::write(&archive, bytes)?;
    let unpack = extract_zip(&archive)?;
    let selected = unpack.path().join(directory);
    let mut entries = vec![];
    scan(store, &selected, directory, &mut entries, 0, &mut 0)?;
    save_stage(
        store,
        Stage {
            candidates: entries
                .into_iter()
                .map(|(package, directory)| Candidate {
                    package,
                    source: Source::Github {
                        owner: owner.into(),
                        repo: repo.into(),
                        reference: reference.into(),
                        directory,
                        commit: commit.clone(),
                    },
                })
                .collect(),
            local_source: None,
        },
    )
}
fn live(store: &Store, id: &str) -> Result<Event> {
    let view = store.get(id)?;
    if view.kind != "capability" || view.conflicted || view.heads[0].deleted {
        return Err(Error::new(
            "skill_unavailable",
            "Resolve the Skill conflict or restore it first",
        ));
    }
    if package_of(&view.heads[0])?.is_none() {
        return Err(Error::new(
            "skill_legacy_text",
            "This is a text capability; import an original complete Skill directory",
        ));
    }
    Ok(view.heads[0].clone())
}
pub fn inspect(store: &Store, id: &str) -> Result<Value> {
    let view = store.get(id)?;
    let event = live(store, id)?;
    let p = capability::Profile::parse(&event.data)?;
    let package = p.package.unwrap();
    let directory = ensure_package(store, &package)?;
    let key = format!("skill_local:{id}");
    let local = store
        .metadata(&key)?
        .map(|s| serde_json::from_str::<Value>(&s))
        .transpose()?;
    Ok(
        json!({"record":view,"package":package,"source":p.skill_source,"directory":directory,"local_source":local,"scripts_executed":false,"editable":false}),
    )
}
pub fn read_file(
    store: &Store,
    id: Option<&str>,
    ticket: Option<&str>,
    digest: Option<&str>,
    revision: Option<&str>,
    relative: &str,
) -> Result<Value> {
    let package = if let Some(id) = id {
        let event = if let Some(revision) = revision {
            store.history_version(id, revision)?
        } else {
            live(store, id)?
        };
        package_of(&event)?.ok_or_else(|| invalid("Version is not a complete Skill package"))?
    } else {
        let stage = load_stage(
            store,
            ticket.ok_or_else(|| invalid("Provide Skill ID or import ticket"))?,
        )?;
        stage
            .candidates
            .into_iter()
            .find(|c| Some(c.package.digest.as_str()) == digest)
            .ok_or_else(|| invalid("Candidate not in ticket"))?
            .package
    };
    let f = package
        .files
        .iter()
        .find(|f| f.relative == relative)
        .ok_or_else(|| invalid("File not in Skill package"))?;
    let bytes = read_blob(store, &f.hash)?;
    let content = if bytes.len() <= 256 * 1024 {
        String::from_utf8(bytes).ok()
    } else {
        None
    };
    Ok(
        json!({"relative":relative,"size":f.size,"hash":f.hash,"content":content,"binary_or_large":content.is_none()}),
    )
}
pub fn import(
    store: &Store,
    ticket: &str,
    digest: &str,
    id: Option<&str>,
    expected: Option<&str>,
    confirmed: bool,
) -> Result<Value> {
    if !confirmed {
        return Err(Error::new(
            "skill_confirmation_required",
            "Preview the package before confirming import",
        ));
    }
    let stage = load_stage(store, ticket)?;
    let candidate = stage
        .candidates
        .into_iter()
        .find(|c| c.package.digest == digest)
        .ok_or_else(|| invalid("Candidate not in exact import ticket"))?;
    candidate.source.validate()?;
    ensure_package(store, &candidate.package)?;
    let previous = if let Some(id) = id {
        Some(live(store, id)?)
    } else {
        None
    };
    if previous
        .as_ref()
        .is_some_and(|e| Some(e.revision.as_str()) != expected)
    {
        return Err(Error::new(
            "revision_conflict",
            "Skill changed since update preview",
        ));
    }
    let mut profile = capability::Profile {
        capability_type: "skill".into(),
        description: candidate.package.description.clone(),
        version: candidate.package.digest[..12].into(),
        package: Some(candidate.package.clone()),
        skill_source: Some(candidate.source),
        ..Default::default()
    };
    if let Some(e) = &previous {
        let old = capability::Profile::parse(&e.data)?;
        profile.agent_targets = old.agent_targets;
        profile.requires = old.requires;
        profile.tags = old.tags;
    }
    let mut data = serde_json::to_value(&profile)?;
    let dummy = Event {
        schema_version: 1,
        revision: Uuid::new_v4().to_string(),
        entity_id: Uuid::new_v4().to_string(),
        kind: "capability".into(),
        name: candidate.package.name.clone(),
        data: data.clone(),
        deleted: false,
        parents: vec![],
        device_id: store.device_id()?,
        timestamp_ms: 0,
    };
    data["reviewed_digest"] = json!(capability::digest(&dummy)?);
    let result = if let Some(e) = previous {
        store.update(
            &e.entity_id,
            &e.revision,
            Some(&candidate.package.name),
            Some(data),
            false,
        )?
    } else {
        store.create("capability", &candidate.package.name, data)?
    };
    if let Some(path) = stage.local_source {
        store.set_metadata(
            &format!("skill_local:{}", result.id),
            &json!({"source_directory":path}).to_string(),
        )?;
    }
    Ok(serde_json::to_value(result)?)
}
pub fn update_preview(store: &Store, id: &str) -> Result<Value> {
    let e = live(store, id)?;
    let p = capability::Profile::parse(&e.data)?;
    let mut preview = match p.skill_source.unwrap_or(Source::Local) {
        Source::Github {
            owner,
            repo,
            reference,
            directory,
            ..
        } => preview_github(
            store,
            &format!("https://github.com/{owner}/{repo}"),
            Some(&reference),
            Some(&directory),
        )?,
        Source::Local => {
            return Err(Error::new(
                "skill_local_update_required",
                "Select a new directory or ZIP to update this local Skill",
            ))
        }
    };
    preview = compare_preview(
        store,
        id,
        &e.revision,
        preview["ticket"].as_str().unwrap(),
        None,
    )?;
    Ok(preview)
}
pub fn compare_preview(
    store: &Store,
    id: &str,
    expected: &str,
    ticket: &str,
    digest: Option<&str>,
) -> Result<Value> {
    let e = live(store, id)?;
    if e.revision != expected {
        return Err(Error::new(
            "revision_conflict",
            "Skill changed before package comparison",
        ));
    }
    let old = package_of(&e)?.unwrap();
    let stage = load_stage(store, ticket)?;
    let new = stage
        .candidates
        .iter()
        .find(|c| digest.is_none_or(|d| d == c.package.digest))
        .ok_or_else(|| invalid("Skill candidate missing from preview"))?;
    let previous: BTreeMap<_, _> = old.files.iter().map(|f| (&f.relative, f)).collect();
    let current: BTreeMap<_, _> = new.package.files.iter().map(|f| (&f.relative, f)).collect();
    let mut changes = vec![];
    for f in &new.package.files {
        let status = match previous.get(&f.relative) {
            None => "added",
            Some(old) if *old != f => "modified",
            _ => continue,
        };
        changes.push(json!({"relative":f.relative,"status":status}));
    }
    for f in &old.files {
        if !current.contains_key(&f.relative) {
            changes.push(json!({"relative":f.relative,"status":"removed"}));
        }
    }
    Ok(
        json!({"ticket":ticket,"candidates":stage.candidates,"expected_revision":expected,"update_id":id,"current_digest":old.digest,"changes":changes}),
    )
}
pub fn versions(store: &Store, id: &str) -> Result<Value> {
    let events:Vec<_>=store.events()?.into_iter().filter(|e|e.entity_id==id).map(|e|json!({"revision":e.revision,"deleted":e.deleted,"parents":e.parents,"package":e.data.get("package"),"source":e.data.get("skill_source")})).collect();
    Ok(json!({"versions":events}))
}
pub fn restore_version(store: &Store, id: &str, expected: &str, revision: &str) -> Result<Value> {
    let current = live(store, id)?;
    let old = store.history_version(id, revision)?;
    let p =
        package_of(&old)?.ok_or_else(|| invalid("History version is not a complete package"))?;
    ensure_package(store, &p)?;
    if current.revision != expected {
        return Err(Error::new(
            "revision_conflict",
            "Skill changed; refresh before rollback",
        ));
    }
    let mut data = old.data;
    // Restoring package contents does not roll back the user's organization.
    let tags = capability::Profile::parse(&current.data)?.tags;
    if tags.is_empty() {
        data.as_object_mut().unwrap().remove("tags");
    } else {
        data["tags"] = json!(tags);
    }
    Ok(serde_json::to_value(store.update(
        id,
        expected,
        Some(&old.name),
        Some(data),
        false,
    )?)?)
}

pub fn set_tags(store: &Store, id: &str, expected: &str, tags: &[String]) -> Result<Value> {
    let current = live(store, id)?;
    if current.revision != expected {
        return Err(Error::new(
            "revision_conflict",
            "Skill changed; reload before editing tags",
        ));
    }
    let tags = capability::normalize_tags(tags)?;
    let mut data = current.data;
    if tags.is_empty() {
        data.as_object_mut().unwrap().remove("tags");
    } else {
        data["tags"] = json!(tags);
    }
    Ok(serde_json::to_value(store.update(
        id,
        expected,
        None,
        Some(data),
        false,
    )?)?)
}

pub fn choose_source(kind: &str) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        let script=match kind {"directory"=>"activate\ntry\nreturn POSIX path of (choose folder with prompt \"选择完整 Skill 目录\")\non error number -128\nreturn \"__CONTINUO_CANCEL__\"\nend try", "zip"=>"activate\ntry\nreturn POSIX path of (choose file with prompt \"选择 Skill ZIP 包\" of type {\"public.zip-archive\"})\non error number -128\nreturn \"__CONTINUO_CANCEL__\"\nend try",_=>return Err(invalid("Select directory or zip"))};
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.args(["-e", script]);
        let result =
            crate::workspace::projects::bounded_output(cmd, Duration::from_secs(90), 4096)?;
        let path = String::from_utf8(result).map_err(|_| invalid("Invalid source selection"))?;
        if path.trim() == "__CONTINUO_CANCEL__" {
            return Ok(json!({"cancelled":true}));
        }
        Ok(json!({"cancelled":false,"path":path.trim()}))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Err(Error::new(
            "directory_picker_unsupported",
            "Enter a local absolute path",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn github_transport_resolves_exact_commit_and_selected_subdirectory_without_executing_source() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let repo = root.join("repository");
        fs::create_dir_all(repo.join("skills/research/references")).unwrap();
        fs::write(repo.join("skills/research/SKILL.md"),"---\nname: research\ndescription: Research workflow\n---\n# Original\n$Format:%H$\nRead references/guide.md\n").unwrap();
        fs::write(
            repo.join("skills/research/references/guide.md"),
            "Complete resource",
        )
        .unwrap();
        let git = |args: &[&str]| {
            let result = std::process::Command::new("git")
                .current_dir(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            result.stdout
        };
        fs::write(repo.join(".gitattributes"),"skills/research/references/guide.md export-ignore\nskills/research/SKILL.md export-subst\n").unwrap();
        git(&["init", "--quiet", "-b", "main"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "Initial",
        ]);
        let sha = String::from_utf8(git(&["rev-parse", "HEAD"]))
            .unwrap()
            .trim()
            .to_string();
        let store = Store::open(&root.join("vault")).unwrap();
        let p = preview_git_source(
            &store,
            "fixture",
            "skills",
            "main",
            "skills/research",
            repo.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(p["candidates"][0]["source"]["commit"], sha);
        assert_eq!(p["candidates"][0]["source"]["directory"], "skills/research");
        assert_eq!(
            p["candidates"][0]["package"]["files"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let pkg: Package = serde_json::from_value(p["candidates"][0]["package"].clone()).unwrap();
        assert!(String::from_utf8(
            read_blob(
                &store,
                &pkg.files
                    .iter()
                    .find(|f| f.relative == "SKILL.md")
                    .unwrap()
                    .hash
            )
            .unwrap()
        )
        .unwrap()
        .contains("$Format:%H$"));
        assert!(preview_git_source(
            &store,
            "fixture",
            "skills",
            "missing-branch",
            "skills/research",
            repo.to_str().unwrap()
        )
        .is_err());
        assert!(
            github_coordinates("https://github.com/team/repo/tree/main/skills/research").is_ok()
        );
        assert!(github_coordinates(
            "https://github.com/team/repo/blob/main/skills/research/SKILL.md"
        )
        .is_ok());
    }
}
