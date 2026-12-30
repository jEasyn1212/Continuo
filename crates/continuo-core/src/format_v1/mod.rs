//! Offline checks for an isolated format-1 tree. No Store, environment lookup,
//! adapter execution, decryption or writes. This isn't the sync admission check.
mod assets;
mod lists;
mod slips;

use crate::{Error, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub use assets::UnchunkedSnapshots;
pub(crate) use assets::{
    bearer_env, check_mcp, credential_prefix, git_branch, git_remote, setting_literal,
};
pub use lists::merge_list;
use slips::Slips;
pub(crate) use slips::{told, Fault, Slip};

/// A verified, logical vendor file, after reassembling any chunks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotFile {
    pub sha256: [u8; 32],
    pub executable: bool,
    pub len: u64,
}

/// Offline, read-only. Verify the *entire* vendor subtree, including correspondence
/// in both directions. Input and output paths are relative to the repository root.
/// Output excludes locks and storage parts. Do not resolve symlinks or fetch sources.
pub trait SnapshotVerifier {
    fn verify(
        &self,
        root: &Path,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, SnapshotFile>>;
}

/// Single integration point for B9, shared by Git, library and compose.
pub const SNAPSHOTS: &dyn SnapshotVerifier = &crate::v2::vendor::Verifier;

type Names = BTreeSet<String>;
type Map<T> = BTreeMap<String, T>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub format: u32,
    pub repo_id: String,
    pub common: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Note {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Set {
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub always: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub on_demand: Vec<Demand>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub manual: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<String>,
    /// Entries of this set that only the listed agents get. A whitelist: an agent connected
    /// later never receives them by default.
    #[serde(skip_serializing_if = "Only::is_empty")]
    pub only: Only,
}

/// Per kind, so that a note, a skill and a connection of the same name stay apart:
/// entry ID → agent IDs. An entry without a key goes to every agent.
#[derive(Default, Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Only {
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub notes: Map<Vec<String>>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub skills: Map<Vec<String>>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub mcp: Map<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Demand {
    pub note: String,
    pub when: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkillMetadata {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub variants: Map<String>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub binary_sha256: Map<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Install {
    Symlink,
    Copy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub vars: Map<String>,
    pub skills: Option<Installation>,
    pub targets: Vec<Target>,
    #[serde(default)]
    pub linked_skills: Vec<LinkedSkill>,
    #[serde(default)]
    pub companions: Vec<Companion>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkedSkill {
    pub path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Companion {
    pub id: String,
    pub path: String,
    pub remote: String,
    #[serde(default)]
    pub merge_drivers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub install: Option<Install>,
    pub per_agent: Option<Map<Install>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub agent: String,
    pub home: String,
    pub set: Option<String>,
    pub native_profile: Option<String>,
    pub native_profiles: Option<Map<String>>,
    #[serde(default)]
    pub x: Map<toml::Table>,
    pub install: Option<Install>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Local {
    pub repo: String,
    pub device: String,
    pub layout: String,
    pub key: String,
    pub auto_apply: Option<String>,
    #[serde(default)]
    pub disabled: Vec<String>,
    #[serde(default)]
    pub set_override: Map<String>,
    #[serde(default)]
    pub skills: LocalSkills,
    #[serde(default)]
    pub vars: Map<String>,
    pub merge_drivers: Option<toml::Table>,
    pub projects: Option<Vec<toml::Table>>,
    pub trusted_adapters: Option<Map<String>>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LocalSkills {
    pub per_target: Map<Install>,
}

fn invalid(path: &str, reason: impl std::fmt::Display) -> Error {
    Error::new("invalid_format_v1", format!("{path}: {reason}"))
}

/// Fixed `.gitattributes` template of format 1 (section 7). Order and trailing newline are part of it.
pub const GITATTRIBUTES: &str = concat!(
    "*.md merge=continuo\n",
    "*.toml merge=continuo\n",
    "skills/** -text\n",
    "vendor/** -text -merge\n",
    "*.age binary\n",
    "*.part-[0-9]* binary\n",
);

/// Format-1 ID rule (section 2): 1–64 ASCII characters matching `[a-z][a-z0-9]*(-[a-z0-9]+)*`.
pub fn is_id(name: &str) -> bool {
    id(name)
}

fn id(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.split('-').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

pub(crate) fn parse<T: DeserializeOwned>(path: &str, text: &str) -> Result<T> {
    toml::from_str(text).map_err(|err| {
        // Avoid quoting input lines, especially native secrets pasted into an MCP.
        let line = err
            .span()
            .map(|s| {
                text.as_bytes()[..s.start]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count()
                    + 1
            })
            .unwrap_or(1);
        // Only schema names are repeated: `missing field `x`` names a field of the schema, but
        // the name in `unknown field `…`` comes from the input and is never echoed.
        let detail = err.message();
        let missing = detail
            .strip_prefix("missing field `")
            .and_then(|rest| rest.split('`').next());
        let hint = if let Some(field) = missing {
            format!("缺少字段 {field}")
        } else if detail.starts_with("unknown field") {
            match detail.split_once(", expected ") {
                Some((_, allowed)) => {
                    let names: Vec<&str> = allowed.split('`').skip(1).step_by(2).collect();
                    format!("有不认识的字段，可以用的是 {}", names.join("、"))
                }
                None => "有不认识的字段".to_owned(),
            }
        } else {
            "不是有效的 TOML，或者字段的类型不对".to_owned()
        };
        let mut details = serde_json::json!({ "path": path, "line": line });
        if let Some(field) = missing {
            details["field"] = field.into();
        }
        invalid(path, format!("第 {line} 行{hint}")).details(details)
    })
}

/// Names no folder of a library holds: Git reads them itself, or Finder leaves them behind.
pub(crate) fn unlisted(name: &str) -> bool {
    git_metadata(name) || name == ".DS_Store"
}

fn git_metadata(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git" | ".gitattributes" | ".gitignore" | ".gitmodules" | ".lfsconfig"
    )
}

/// Repository names must have one portable spelling before touching a filesystem.
pub(crate) fn nfc(path: &str) -> std::borrow::Cow<'_, str> {
    icu_normalizer::ComposingNormalizer::new_nfc().normalize(path)
}

struct Tree<'a> {
    root: &'a Path,
    paths: Names,
}

impl<'a> Tree<'a> {
    fn open(root: &'a Path) -> Result<Self> {
        if root.symlink_metadata()?.is_symlink() {
            return Err(invalid("sample root", "unexpected symlink"));
        }
        let mut tree = Self {
            root,
            paths: Names::new(),
        };
        let mut dirs = vec![String::new()];
        let mut names = Names::new();
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(root.join(&dir))? {
                let entry = entry?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| invalid(&dir, "non-UTF-8 name"))?;
                let path = format!("{dir}{name}");
                if path == ".git" {
                    continue;
                }
                let kind = entry.file_type()?;
                // Finder metadata is never library content: not listed, read or committed, so
                // opening the folder does not block rendering (D1, A6 review item 13).
                if name == ".DS_Store" && kind.is_file() {
                    continue;
                }
                if !dir.is_empty() && git_metadata(&name) {
                    return Err(invalid(&path, "nested Git metadata is forbidden"));
                }
                if name.contains(['\\', ':']) || kind.is_symlink() {
                    return Err(invalid(&path, "invalid path or symlink"));
                }
                if nfc(&path) != path || !names.insert(path.to_lowercase()) {
                    return Err(invalid(&path, "non-NFC or colliding repository path"));
                }
                if kind.is_dir() {
                    dirs.push(format!("{path}/"));
                } else if kind.is_file() {
                    tree.paths.insert(path);
                } else {
                    return Err(invalid(&path, "expected regular file"));
                }
            }
        }
        Ok(tree)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>> {
        if !self.paths.contains(path) {
            return Err(invalid(path, "missing file"));
        }
        fs::read(self.root.join(path)).map_err(|e| invalid(path, e))
    }

    fn text(&self, path: &str) -> Result<String> {
        String::from_utf8(self.read(path)?).map_err(|_| invalid(path, "expected UTF-8"))
    }

    fn toml<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        parse(path, &self.text(path)?)
    }
}

/// Keep the original body slice, including CRLFs and any final newline.
pub(crate) fn split_note<'a>(name: &str, text: &'a str) -> Result<(Note, &'a str)> {
    read_note(name, text).map_err(|bad| bad.error(name))
}

/// [`split_note`], for whoever goes on without a note whose head cannot be read.
pub(crate) fn read_note<'a>(
    name: &str,
    text: &'a str,
) -> std::result::Result<(Note, &'a str), BadNote> {
    let mut lines = text.split_inclusive('\n');
    let delimiter = |line: &str| matches!(line, "---\n" | "---\r\n" | "---");
    let Some(open) = lines.next().filter(|line| delimiter(line)) else {
        // A head to whoever wrote it, and nobody sees why it is none: not text for the agents.
        let shown = text.trim_start_matches('\u{feff}');
        let why = match shown.split(['\n', '\r']).next() {
            Some("---") if shown.len() < text.len() => {
                "前面有一个看不见的标记（BOM），所以认不出 ---：把文件另存成不带 BOM 的 UTF-8 就行"
            }
            Some("---") => "用单独的回车（CR）换行，所以认不出 ---：把整个文件的换行改成 LF 就行",
            _ => return Ok((Note::default(), text)),
        };
        let line = Some(1);
        return Err(BadNote { line, why });
    };
    let mut offset = open.len();
    for line in lines {
        if delimiter(line) {
            let head = &text[open.len()..offset];
            let at = |key: &str| {
                let mut keys = head.lines().map(|l| l.split(':').next());
                keys.position(|k| k == Some(key)).map(|n| n + 2)
            };
            let note: Note = serde_yaml::from_str(head).map_err(|e| {
                let line = e.location().map(|at| at.line() + 1);
                let yaml = serde_yaml::from_str::<serde_yaml::Value>(head).is_ok();
                let why = match yaml {
                    true => "写法不对：这里只能有 name、title、description 和 paths",
                    false => "不合 YAML 的写法，有冒号的文字多半要加引号",
                };
                BadNote { line, why }
            })?;
            let blank = |text: &Option<String>| text.as_ref().is_some_and(|t| t.trim().is_empty());
            let why = if note.name.as_deref().is_some_and(|n| n != name) {
                ("name", "的 name 要和笔记的编号一样")
            } else if blank(&note.title) {
                ("title", "的标题（title）是空的")
            } else if blank(&note.description) {
                ("description", "的说明（description）是空的")
            } else if note.paths.iter().any(|p| {
                p.trim().is_empty()
                    || p.contains([':', '\\'])
                    || p.split('/').any(|s| matches!(s, "" | "." | ".."))
            }) {
                ("paths", "起的 paths 里有一项不对：要用相对的路径")
            } else {
                return Ok((note, &text[offset + line.len()..]));
            };
            return Err(BadNote {
                line: at(why.0),
                why: why.1,
            });
        }
        offset += line.len();
    }
    let why = "开始的开头没有结束：要再有一行 --- 把它括起来";
    let line = Some(1);
    Err(BadNote { line, why })
}

/// The head of a note cannot be read. Never quotes it: an encrypted note has one too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadNote {
    /// 1-based line of the file, where there is one to name.
    pub line: Option<usize>,
    why: &'static str,
}

impl BadNote {
    /// Where, and what is wrong there.
    pub fn words(&self) -> String {
        let at = self
            .line
            .map_or("开头".to_owned(), |line| format!("第 {line} 行"));
        format!("{at}{}", self.why)
    }

    pub(crate) fn error(&self, note: &str) -> Error {
        let line = self.line;
        Error::new(
            "invalid_format_v1",
            format!("笔记「{note}」{}", self.words()),
        )
        .details(serde_json::json!({ "reason": BAD_HEAD, "note": note, "line": line }))
    }
}
/// `details.reason` where the head of a note is what is wrong; `note` and `line` say where.
pub const BAD_HEAD: &str = "note_head";

impl Set {
    fn check(
        mut self,
        path: &str,
        notes: &Map<Head>,
        skills: &Names,
        connections: &Names,
    ) -> Result<()> {
        self.check_fields(path)?;
        for name in self
            .always
            .iter()
            .chain(&self.manual)
            .chain(self.on_demand.iter().map(|d| &d.note))
        {
            if !notes.contains_key(name) {
                return Err(invalid(path, format!("missing note {name}")));
            }
        }
        for demand in &mut self.on_demand {
            let head = &notes[&demand.note];
            if let (None, Head::Read(note)) = (&demand.when, head) {
                demand.when = note.description.clone();
            }
            if demand.when.is_none() {
                let reason = match head {
                    // What it says about that cannot be read either. Nothing uses the note.
                    Head::Bad => continue,
                    Head::Sealed => "encrypted note requires explicit when",
                    Head::Read(_) => "requires when or description",
                };
                return Err(invalid(path, format!("{} {reason}", demand.note)));
            }
        }
        self.check_modes()
            .map_err(|_| invalid(path, "conflicting note modes or triggers"))?;
        for (kind, refs, available) in [
            ("skill", &self.skills, skills),
            ("MCP", &self.mcp, connections),
        ] {
            for name in refs {
                if !available.contains(name) {
                    return Err(invalid(path, format!("missing {kind} {name}")));
                }
            }
        }
        Ok(())
    }
}

fn portable(path: &str) -> bool {
    (path.starts_with("~/")
        || path.starts_with("${home}/")
        || path.starts_with("${var:") && path.contains('}'))
        && !path.contains("${secret:")
        && !path.contains('\\')
        && !path.split('/').any(|s| s == "..")
}

impl Layout {
    fn expand(&self, path: &str, sets: &Names) -> Result<Names> {
        let mut expanded = Names::new();
        if self.linked_skills.iter().any(|s| !portable(&s.path))
            || self
                .companions
                .iter()
                .any(|c| !id(&c.id) || !portable(&c.path) || c.merge_drivers.iter().any(|d| !id(d)))
        {
            return Err(invalid(path, "invalid linked skill or companion"));
        }
        if self
            .companions
            .iter()
            .any(|c| !assets::git_remote(&c.remote))
        {
            return Err(invalid(
                path,
                "invalid companion remote or embedded credentials",
            ));
        }
        if self.targets.is_empty() {
            return Err(invalid(path, "empty targets"));
        }
        if self
            .vars
            .values()
            .any(|v| v.starts_with('/') || v.contains("${secret:"))
        {
            return Err(invalid(path, "invalid layout vars"));
        }
        for target in &self.targets {
            if !id(&target.id) || !expanded.insert(target.id.clone()) {
                return Err(invalid(
                    path,
                    format!("invalid or duplicate target {}", target.id),
                ));
            }
            if !id(&target.agent)
                || !portable(&target.home)
                || target.native_profile.as_deref().is_some_and(|p| !id(p))
            {
                return Err(invalid(
                    path,
                    format!("{}: invalid agent, home or native_profile", target.id),
                ));
            }
            if target.x.keys().any(|key| key != &target.agent) {
                return Err(invalid(path, "targets.x namespace must match agent"));
            }
            if let Some(profiles) = &target.native_profiles {
                if profiles.is_empty() || target.set.is_some() || target.native_profile.is_some() {
                    return Err(invalid(
                        path,
                        "native_profiles must be nonempty and exclusive",
                    ));
                }
                for profile in profiles.keys() {
                    if !id(profile) {
                        return Err(invalid(path, "invalid native_profiles key"));
                    }
                    expanded.insert(format!("{}/{profile}", target.id));
                }
            }
            for set in target
                .set
                .iter()
                .chain(target.native_profiles.iter().flat_map(|p| p.values()))
            {
                if !sets.contains(set) {
                    return Err(invalid(path, format!("missing persona set {set}")));
                }
            }
        }
        Ok(expanded)
    }
}

impl Local {
    fn check(&self, targets: &Map<Names>, sets: &Names) -> Result<()> {
        let path = "local.toml";
        let selected = targets
            .get(&self.layout)
            .ok_or_else(|| invalid(path, "missing layout (the selected layout does not exist)"))?;
        if !id(&self.device) || self.repo.is_empty() || self.key.is_empty() {
            return Err(invalid(path, "invalid device, repo or key"));
        }
        if !matches!(self.auto_apply.as_deref(), None | Some("text" | "off")) {
            return Err(invalid(path, "auto_apply must be text or off"));
        }
        for name in self
            .disabled
            .iter()
            .chain(self.set_override.keys())
            .chain(self.skills.per_target.keys())
        {
            if !selected.contains(name) {
                return Err(invalid(path, "unknown target (not in the selected layout)"));
            }
        }
        for (target, name) in &self.set_override {
            if selected
                .iter()
                .any(|other| other.starts_with(&format!("{target}/")))
            {
                return Err(invalid(
                    path,
                    "set_override cannot replace a shared profile root",
                ));
            }
            if !sets.contains(name) {
                return Err(invalid(
                    path,
                    "missing persona set (an override names none)",
                ));
            }
        }
        Ok(())
    }
}

pub(crate) fn parse_header(text: &str) -> Result<Header> {
    #[derive(Deserialize)]
    struct Version {
        format: i64,
    }
    let Version { format } = parse("continuo.toml", text)?;
    if format != 1 {
        return Err(invalid(
            "continuo.toml",
            format!("unsupported format {format}, this reader supports format 1 only"),
        ));
    }
    let header: Header = parse("continuo.toml", text)?;
    check_header(&header.repo_id, &header.common)?;
    Ok(header)
}

pub(crate) fn check_header(repo_id: &str, common: &str) -> Result<()> {
    if !id(common) {
        return Err(invalid("continuo.toml", "invalid common set ID"));
    }
    if !uuid::Uuid::parse_str(repo_id).is_ok_and(|v| {
        v.get_version() == Some(uuid::Version::Random)
            && v.get_variant() == uuid::Variant::RFC4122
            && v.to_string() == repo_id
    }) {
        return Err(invalid("continuo.toml", "expected a UUIDv4 repo_id"));
    }
    Ok(())
}

/// What a tree says about a note.
enum Head {
    Read(Note),
    Sealed,
    Bad,
}

/// Read a caller-supplied fixture and return expanded target IDs by layout.
/// Local settings are supplied separately and their paths are never opened.
pub fn validate(root: &Path, local: Option<&str>) -> Result<BTreeMap<String, BTreeSet<String>>> {
    validate_with(root, local, SNAPSHOTS)
}

/// [`validate_found`] for a commit that others built on since: what [`Fault`] lists is returned
/// too instead of refused, and the rest of the tree is checked all the same.
pub(crate) fn validate_past(root: &Path) -> Result<Vec<Slip>> {
    let mut found = Vec::new();
    inspect_with(root, None, SNAPSHOTS, &mut Slips(Some(&mut found)))?;
    Ok(found)
}

pub fn validate_with(
    root: &Path,
    local: Option<&str>,
    verifier: &dyn SnapshotVerifier,
) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let verified = inspect(root, local, verifier)?;
    match verified.bad_notes.first_key_value() {
        Some((note, bad)) => Err(bad.error(note)),
        None => Ok(verified.targets),
    }
}

/// [`validate`] for a tree that is there already, whoever wrote it. A note whose head cannot be
/// read stops only itself, so it is returned instead of refused; every other rule holds. Whoever
/// adds to such a tree checks what they write with [`read_note`].
pub(crate) fn validate_found(
    root: &Path,
    local: Option<&str>,
) -> Result<BTreeMap<String, BadNote>> {
    Ok(inspect(root, local, SNAPSHOTS)?.bad_notes)
}

pub(crate) fn inventory(root: &Path) -> Result<Names> {
    Ok(Tree::open(root)?.paths)
}

pub(crate) struct Verified {
    pub paths: Names,
    pub vendor: Map<SnapshotFile>,
    targets: Map<Names>,
    /// By ID, the plain notes whose head cannot be read.
    bad_notes: Map<BadNote>,
}

pub(crate) fn inspect(
    root: &Path,
    local: Option<&str>,
    verifier: &dyn SnapshotVerifier,
) -> Result<Verified> {
    inspect_with(root, local, verifier, &mut Slips(None))
}

fn inspect_with(
    root: &Path,
    local: Option<&str>,
    verifier: &dyn SnapshotVerifier,
    slips: &mut Slips,
) -> Result<Verified> {
    let tree = Tree::open(root)?;
    let mut deleted = Vec::new();
    let header = parse_header(&tree.text("continuo.toml")?)?;
    let mut notes = Map::new();
    let mut bad_notes = Map::new();
    let mut sets = Names::new();
    let mut layouts = Names::new();
    let mut connections = Names::new();
    let mut skills = Names::new();
    for path in &tree.paths {
        let (dir, file) = path.split_once('/').unwrap_or(("", path));
        let name = file.split('.').next().unwrap_or_default();
        match dir {
            "" if matches!(file, "continuo.toml" | ".gitattributes" | "README.md") => (),
            "notes" if id(name) && matches!(file.strip_prefix(name), Some(".md" | ".md.age")) => {
                let head = if file.ends_with(".age") {
                    Head::Sealed
                } else {
                    match read_note(name, &tree.text(path)?) {
                        Ok((note, _)) => Head::Read(note),
                        Err(bad) => {
                            bad_notes.insert(name.to_owned(), bad);
                            Head::Bad
                        }
                    }
                };
                if notes.insert(name.to_owned(), head).is_some() {
                    return Err(invalid(path, "duplicate note"));
                }
            }
            "skills" if file.contains('/') => {
                let skill = file.split('/').next().unwrap_or_default();
                if tree.paths.contains(&format!("skills/{skill}.tar.age")) {
                    return Err(invalid(path, "duplicate skill"));
                }
                if !id(skill) || !tree.paths.contains(&format!("skills/{skill}/SKILL.md")) {
                    return Err(invalid(path, "invalid skill or missing SKILL.md"));
                }
                skills.insert(skill.to_owned());
            }
            "skills" if id(name) && file.strip_prefix(name) == Some(".tar.age") => {
                skills.insert(name.to_owned());
            }
            "sets" | "layouts" | "mcp" if id(name) && file.strip_prefix(name) == Some(".toml") => {
                match dir {
                    "sets" => &mut sets,
                    "layouts" => &mut layouts,
                    _ => &mut connections,
                }
                .insert(name.to_owned());
            }
            "adapters" if file.strip_suffix(".toml").is_some_and(id) => {
                // The body belongs to the adapter API, not the data format.
                #[derive(Deserialize)]
                struct Envelope {
                    id: String,
                    name: String,
                    api: u32,
                }
                let adapter: Envelope = tree.toml(path)?;
                if adapter.id != name || adapter.name.trim().is_empty() || adapter.api == 0 {
                    return Err(invalid(path, "invalid adapter id, name or api"));
                }
            }
            "deleted" => {
                let Some((kind, leaf)) = file.split_once('/') else {
                    return Err(invalid(path, "invalid deletion path"));
                };
                if !matches!(
                    kind,
                    "notes" | "skills" | "mcp" | "sets" | "layouts" | "secrets" | "adapters"
                ) || !leaf.strip_suffix(".toml").is_some_and(id)
                {
                    return Err(invalid(path, "invalid deletion path"));
                }
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Deletion {
                    id: String,
                    previous: String,
                }
                let marker = tree.toml::<Deletion>(path).and_then(|marker| {
                    match leaf == format!("{}.toml", marker.id)
                        && assets::hex_digest(&marker.previous)
                    {
                        true => Ok(marker.id),
                        false => Err(invalid(path, "expected matching id and previous SHA-256")),
                    }
                });
                if let Some(id) = slips.past(path, Fault::Marker, marker)? {
                    deleted.push((path, kind, id));
                }
            }
            "skills.d" if file.strip_suffix(".toml").is_some_and(id) => (),
            "secrets" | "vendor" => (),
            _ => return Err(invalid(path, "unexpected repository path")),
        }
    }
    let (vendor, secrets) = assets::check(&tree, &mut skills, &connections, verifier, slips)?;
    for (path, kind, name) in deleted {
        let live = match kind {
            "skills" => skills.contains(&name),
            "notes" => notes.contains_key(&name),
            "secrets" => secrets.contains(&name),
            _ => tree.paths.contains(&format!("{kind}/{name}.toml")),
        };
        if live {
            let e = invalid(path, "deletion marker conflicts with live entry");
            slips.past::<()>(path, Fault::Marker, Err(e))?;
        }
    }
    for name in &sets {
        let path = format!("sets/{name}.toml");
        let read = tree.toml::<Set>(&path);
        let read = read.and_then(|set| set.check(&path, &notes, &skills, &connections));
        slips.past(&path, Fault::Set, read)?;
    }
    if !sets.remove(&header.common) {
        let e = invalid(
            "continuo.toml",
            format!("missing common set {}", header.common),
        );
        let path = format!("sets/{}.toml", header.common);
        slips.past::<()>(&path, Fault::Set, Err(e))?;
    }
    let mut targets = Map::new();
    for name in layouts {
        let path = format!("layouts/{name}.toml");
        targets.insert(name, tree.toml::<Layout>(&path)?.expand(&path, &sets)?);
    }
    if let Some(text) = local {
        parse::<Local>("local.toml", text)?.check(&targets, &sets)?;
    }
    Ok(Verified {
        paths: tree.paths,
        vendor,
        targets,
        bad_notes,
    })
}
