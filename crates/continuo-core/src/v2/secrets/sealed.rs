//! Whole-file encrypted entries (`notes/<id>.md.age`, `skills/<id>.tar.age`) on this machine.
//!
//! * [`Opener`] opens them in memory for composing, previewing and writing. It works only with
//!   the key of a device this machine confirmed on the recipient list. An entry it cannot open
//!   is refused by name with the step that fixes it, so only the landings that use it stop.
//! * [`Confidential`] decides what may be shown. Text that comes, or may come, from an
//!   encrypted entry is never returned by an operation, and a native file that holds it is
//!   readable by its owner only.
use super::{encrypt, publish::Reader, LIST};
use crate::{
    v2::{
        contract::{
            sha256_hex, Changeset, Code, Effect, EffectKind, Effects, EntryKind, FileChange,
            Fragment, FragmentSource, NodeState, Ownership, RepoBlob,
        },
        git::publish::Staging,
        service::ServiceEnv,
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

/// What an encrypted entry holds, in memory only.
pub enum Clear {
    /// Full Markdown of a note.
    Note(String),
    /// Files of a skill package.
    Skill(encrypt::Skill),
}

/// Another file of the tree the ciphertext came from (the recipient list explains a refusal).
pub type Tree<'a> = &'a dyn Fn(&str) -> Result<Option<Vec<u8>>>;

/// Opens encrypted entries for one call. Never prints what it holds.
pub struct Opener {
    env: ServiceEnv,
    reader: OnceLock<std::result::Result<Reader, Error>>,
    /// By kind (a package or a note) and ciphertext digest.
    open: Mutex<BTreeMap<(bool, String), Arc<Clear>>>,
}

impl std::fmt::Debug for Opener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Opener")
    }
}

/// `notes/<id>` or `skills/<id>` of a ciphertext path.
fn entry(path: &str) -> &str {
    path.strip_suffix(".md.age")
        .or_else(|| path.strip_suffix(".tar.age"))
        .unwrap_or(path)
}

fn named(path: &str) -> String {
    match entry(path).split_once('/') {
        Some(("skills", id)) => format!("加密技能 `{id}`"),
        Some((_, id)) => format!("加密文字 `{id}`"),
        None => "加密条目".into(),
    }
}

fn refusal(path: &str, reason: &str, why: &str, mut details: Value) -> Error {
    details["encrypted"] = json!(entry(path));
    details["reason"] = json!(reason);
    Code::Blocked
        .err(format!("{}在本机用不了：{why}", named(path)))
        .details(details)
}

/// An error this module raised: an encrypted entry this machine cannot use now. The version it
/// already approved stays; nothing may treat the entry as removed or as plain text.
pub fn refused(e: &Error) -> bool {
    e.details
        .as_ref()
        .is_some_and(|d| d.get("encrypted").is_some())
}

/// Refuse to render text that looks like it carries a credential (the same rule as for plain
/// notes, which no commit scan can apply to ciphertext).
pub fn credential(path: &str) -> Error {
    refusal(
        path,
        "credential",
        "内容里有看起来像凭据的文字，不会写进 agent。请改用密钥引用后重新加密发布。",
        json!({"next": "replace the credential with a secret reference and publish the entry again"}),
    )
}

/// The opened bytes are not a note or a skill this format knows.
pub fn malformed(path: &str) -> Error {
    refusal(
        path,
        "ciphertext_invalid",
        "解开后不是合法的文字或技能包，已停在本机原来的版本。请在有原文的可信设备上重新加密发布，再同步。",
        json!({"next": "publish the entry again from a trusted device, then sync.run"}),
    )
}

impl Opener {
    pub fn new(env: &ServiceEnv) -> Self {
        Self {
            env: env.clone(),
            reader: OnceLock::new(),
            open: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn env(&self) -> &ServiceEnv {
        &self.env
    }

    fn reader(&self, path: &str) -> Result<&Reader> {
        self.reader
            .get_or_init(|| Reader::open(&self.env))
            .as_ref()
            .map_err(|e| {
                let details = e.details.clone().filter(Value::is_object);
                match details.as_ref().and_then(|d| d["reason"].as_str()) {
                    Some(reason @ ("not_recipient" | "recipient_confirmation")) => {
                        let reason = reason.to_owned();
                        refusal(path, &reason, &e.message, details.unwrap_or_default())
                    }
                    cause => refusal(
                        path,
                        "key_unavailable",
                        "读不到本机的设备钥匙。请在本机解锁钥匙串或检查设备钥匙文件后重试；钥匙已丢失时，用恢复口令执行 recovery.create。",
                        json!({"cause": cause.unwrap_or(&e.code), "next": "unlock the device key on this machine and try again"}),
                    ),
                }
            })
    }

    /// Open the ciphertext at `path` of `tree`.
    pub fn open(&self, path: &str, cipher: &[u8], tree: Tree<'_>) -> Result<Arc<Clear>> {
        let package = path.ends_with(".tar.age");
        let digest = (package, sha256_hex(cipher));
        let cache = || self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(clear) = cache().get(&digest) {
            return Ok(clear.clone());
        }
        let reader = self.reader(path)?;
        let damaged = || {
            refusal(
                path,
                "ciphertext_invalid",
                "密文损坏或被换过，已停在本机原来的版本。请在有原文的可信设备上重新加密发布，再同步。",
                json!({"next": "publish the entry again from a trusted device, then sync.run"}),
            )
        };
        let Ok(plain) = reader.decrypt(cipher) else {
            // A listed device can open every current ciphertext, so this one is not genuine.
            return Err(match tree(LIST)? {
                Some(list) if reader.listed(&list) => damaged(),
                _ => refusal(
                    path,
                    "not_recipient",
                    super::publish::ENROLL,
                    super::publish::enrollment_steps(),
                ),
            });
        };
        let clear = Arc::new(Clear::of(package, &plain).ok_or_else(damaged)?);
        cache().insert(digest, clear.clone());
        Ok(clear)
    }

    /// Take `cipher` for `plain` in this call without the device key: a preview has just made
    /// one from the other.
    pub fn assume(&self, path: &str, cipher: &[u8], plain: &[u8]) -> Result<()> {
        let package = path.ends_with(".tar.age");
        let clear = Clear::of(package, plain).ok_or_else(|| malformed(path))?;
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        open.insert((package, sha256_hex(cipher)), Arc::new(clear));
        Ok(())
    }
}

impl Clear {
    fn of(package: bool, plain: &[u8]) -> Option<Self> {
        if package {
            return encrypt::unpack(plain).ok().map(Clear::Skill);
        }
        // A package put where a note belongs is valid text too, apart from its padding.
        let text = std::str::from_utf8(plain)
            .ok()
            .filter(|t| !t.contains('\0'))?;
        Some(Clear::Note(text.to_owned()))
    }
}

/// Where the ciphertext of a plain library path would be, and the path inside a package.
fn sealed_at(path: &str) -> Option<(String, Option<&str>)> {
    if path.starts_with("notes/") && path.ends_with(".md") {
        return Some((format!("{path}.age"), None));
    }
    let (id, file) = path.strip_prefix("skills/")?.split_once('/')?;
    Some((format!("skills/{id}.tar.age"), Some(file)))
}

/// A hand edit of an encrypted entry is never written back to the library as plain text.
pub fn refuse_reclaim(staging: &Staging, commit: &str, path: &str) -> Result<()> {
    match sealed_at(path) {
        Some((sealed, _)) if staging.show(commit, &sealed)?.is_some() => Err(Code::Blocked
            .err("这一条是整文件加密的，本机的手改不能以明文收回到 Git。可以恢复成资料库的版本（restore），或让本机不再管理它（unmanage）。")
            .details(json!({"item": entry(&sealed), "actions": ["restore", "unmanage"]}))),
        _ => Ok(()),
    }
}

/// Bytes of the plain library file `path` in `tree`, opening the encrypted entry that holds it
/// when the tree has no such file.
pub fn read(opener: Option<&Opener>, path: &str, tree: Tree<'_>) -> Result<Option<Vec<u8>>> {
    if let Some(bytes) = tree(path)? {
        return Ok(Some(bytes));
    }
    let (Some(opener), Some((sealed, file))) = (opener, sealed_at(path)) else {
        return Ok(None);
    };
    let Some(cipher) = tree(&sealed)? else {
        return Ok(None);
    };
    Ok(match (&*opener.open(&sealed, &cipher, tree)?, file) {
        (Clear::Note(text), None) => Some(text.clone().into_bytes()),
        (Clear::Skill(files), Some(file)) => files.get(file).map(|b: &RepoBlob| b.content.clone()),
        _ => None,
    })
}

/// Entries whose text stays on this machine: encrypted in any commit it has. When that cannot
/// be read, everything counts as encrypted.
#[derive(Debug, Default)]
pub struct Confidential {
    entries: BTreeSet<String>,
    unknown: bool,
}

/// Shown when a file holding encrypted content stops being readable by other users.
const TIGHTENED: &str = "因为含加密内容，权限会收紧为仅本人可读";

/// Kinds whose description quotes the text: a command, a file it refers to, or a setting in the
/// head of a skill.
fn quotes(kind: EffectKind) -> bool {
    matches!(
        kind,
        EffectKind::DynamicCommand | EffectKind::ExternalReference | EffectKind::ToolPermission
    )
}

/// Effects of native text that is not an entry yet. It may be about to be encrypted, or repeat
/// text that is, and nothing here can tell: what it says is never quoted.
pub fn unquoted(effects: &mut Effects) {
    for e in effects.0.iter_mut().filter(|e| quotes(e.kind)) {
        e.detail = match e.kind {
            EffectKind::DynamicCommand => "文字里有会运行的命令",
            EffectKind::ToolPermission => "SKILL.md 开头除了名字和说明，还有别的设置",
            _ => "文字里引用了外部文件",
        }
        .into();
    }
    *effects = std::mem::take(effects).dedup();
}

/// Permission bits of everyone but the owner.
pub(super) const OTHERS: u32 = 0o077;

/// Managed native files with text from a source `of` picks that other users have permissions on.
pub(super) fn open_to_others<'o>(
    owned: &'o Ownership,
    of: impl Fn(&FragmentSource) -> bool + 'o,
    read: impl Fn(&Path) -> Option<NodeState> + 'o,
) -> impl Iterator<Item = (&'o PathBuf, NodeState)> {
    let holds = move |fragments: &[Fragment]| {
        let mut live = fragments.iter().filter(|f| f.sha256.is_some());
        live.any(|f| f.sources.iter().any(&of))
    };
    owned
        .iter()
        .filter(move |(_, fragments)| holds(fragments))
        .filter_map(move |(path, _)| {
            let node = read(path)?;
            let open = matches!(node, NodeState::File { mode, .. } if mode & OTHERS != 0);
            open.then_some((path, node))
        })
}

/// `effect` without the text it may quote.
pub fn hide(effect: &mut Effect) {
    if quotes(effect.kind) {
        effect.detail = "来自整份加密的条目，内容不显示".into();
    }
}

impl Confidential {
    pub fn load(staging: &Staging) -> Self {
        match staging.ever_encrypted() {
            Ok(paths) => Self {
                entries: paths.iter().map(|p| entry(p).to_owned()).collect(),
                unknown: false,
            },
            Err(_) => Self {
                entries: BTreeSet::new(),
                unknown: true,
            },
        }
    }

    /// Also treat `entry` (`notes/<id>`, `skills/<id>`) as encrypted: a preview is about to.
    pub fn with(mut self, entry: Option<&str>) -> Self {
        self.entries.extend(entry.map(str::to_owned));
        self
    }

    #[cfg(test)]
    pub fn of(entries: &[&str]) -> Self {
        Self {
            entries: entries.iter().map(|e| e.to_string()).collect(),
            unknown: false,
        }
    }

    fn any(&self) -> bool {
        self.unknown || !self.entries.is_empty()
    }

    /// Whether `kind`/`id` is, or ever was, an encrypted entry.
    pub fn holds(&self, kind: EntryKind, id: &str) -> bool {
        self.covers(&format!("{}/{id}", kind.dir()))
    }

    /// The history could not be read: that every entry counts as encrypted is a precaution.
    pub fn unknown(&self) -> bool {
        self.unknown
    }

    /// [`Self::holds`] for the entry a plain library file belongs to.
    pub fn covers_file(&self, path: &str) -> bool {
        sealed_at(path).is_some_and(|(sealed, _)| self.covers(entry(&sealed)))
    }

    /// [`Self::holds`] for an entry by its logical name (`notes/<id>`, `skills/<id>`).
    pub fn covers(&self, entry: &str) -> bool {
        self.unknown || self.entries.contains(entry)
    }

    fn hides(&self, source: &FragmentSource) -> bool {
        self.holds(source.kind, &source.id)
    }

    /// Whether text rendered from `from` must not be shown: an encrypted entry is among them,
    /// or nothing says where it comes from while this library has encrypted entries.
    pub fn withholds<'s>(&self, from: impl IntoIterator<Item = &'s FragmentSource>) -> bool {
        let mut from = from.into_iter().peekable();
        self.any() && (from.peek().is_none() || from.any(|s| self.hides(s)))
    }

    /// Whether the text of `change` must not be shown: some of it comes from an encrypted
    /// entry, or its origin is unknown (text outside the managed regions, a region without a
    /// recorded source) while this library has encrypted entries. `recorded` is what this
    /// machine owned at that path before.
    pub fn conceals(&self, change: &FileChange, recorded: &[Fragment]) -> bool {
        use crate::v2::adapter::transforms::marked::{splice, END, START};
        if !self.any() {
            return false;
        }
        let regions = || {
            recorded
                .iter()
                .chain(&change.fragments)
                .filter(|f| f.sha256.is_some() || !f.sources.is_empty())
        };
        if regions().any(|f| f.sources.is_empty() || f.sources.iter().any(|s| self.hides(s))) {
            return true;
        }
        let whole = |fragments: &[Fragment], node: &NodeState| {
            fragments
                .iter()
                .any(|f| f.locator.is_none() && f.sha256.as_ref() == Some(&node.sha256()))
        };
        for (fragments, node) in [
            (recorded, &change.before),
            (&change.fragments, &change.after),
        ] {
            let Some(node) = node else { continue };
            if whole(fragments, node) {
                continue;
            }
            // Only the marked block has a known origin; the rest of the file is the person's.
            let outside = match node {
                NodeState::File { content, .. } => std::str::from_utf8(content)
                    .ok()
                    .and_then(|text| splice(Some(text), START, END, None).ok()),
                _ => None,
            };
            if outside.is_none_or(|text| !text.trim().is_empty()) {
                return true;
            }
        }
        false
    }

    /// Effects as they may be shown: what an encrypted entry runs, imports or sets is not quoted.
    /// Every preview and confirmation whose effects an adapter or a package file described comes
    /// through here first.
    pub fn screen(&self, effects: &mut Effects) {
        for e in &mut effects.0 {
            let hidden = e.entry.as_ref().is_some_and(|id| {
                [EntryKind::Note, EntryKind::Skill]
                    .iter()
                    .any(|kind| self.holds(*kind, id))
            });
            if hidden {
                hide(e);
            }
        }
    }

    /// Keep native files that hold encrypted content readable by their owner only. Only other
    /// users' permission bits are cleared: the owner keeps reading, writing and executing. A
    /// file that no longer holds such content keeps the permissions it has.
    ///
    /// `Reach::Written` leaves a file alone that is not written anyway, so another program that
    /// widens it again is neither fought nor taken for a hand edit. Returns a line per file
    /// whose permissions change, for the preview and the confirmation.
    pub fn tighten(&self, changes: &mut Changeset, owned: &Ownership, reach: Reach) -> Vec<String> {
        let mut lines = Vec::new();
        for c in &mut changes.changes {
            let recorded = owned.get(&c.path).map(Vec::as_slice).unwrap_or_default();
            let kept = recorded
                .iter()
                .filter(|r| !c.fragments.iter().any(|f| f.locator == r.locator));
            if !c
                .fragments
                .iter()
                .chain(kept)
                .filter(|f| f.sha256.is_some())
                .any(|f| f.sources.iter().any(|s| self.hides(s)))
            {
                continue;
            }
            let idle = c.is_noop() && matches!(reach, Reach::Written);
            let Some(NodeState::File { mode, .. }) = &mut c.after else {
                continue;
            };
            if *mode & OTHERS == 0 {
                continue;
            }
            if !idle {
                *mode &= !OTHERS;
                let before = c.before.as_ref().and_then(NodeState::mode);
                if before.is_some_and(|mode| mode & OTHERS != 0) {
                    lines.push(format!("{}：{TIGHTENED}", c.path.display()));
                }
            }
            let now = c.after.as_ref().map(NodeState::sha256);
            for f in c.fragments.iter_mut().filter(|f| f.locator.is_none()) {
                f.sha256 = if idle {
                    // Still the recorded file, apart from the permissions.
                    recorded
                        .iter()
                        .find(|r| r.locator.is_none())
                        .and_then(|r| r.sha256.clone())
                        .filter(|sha| c.after.as_ref().is_some_and(|n| widened(n, sha)))
                        .or_else(|| f.sha256.clone())
                } else {
                    now.clone()
                };
            }
        }
        lines
    }

    /// Managed native files that hold encrypted content and that other users may read (another
    /// program changed the permissions). They are tightened with the next write.
    pub fn exposed(&self, owned: &Ownership) -> Vec<PathBuf> {
        let read = |path: &Path| crate::v2::effective::held::read_node(path).ok().flatten();
        open_to_others(owned, |s| self.hides(s), read)
            .map(|(path, _)| path.clone())
            .collect()
    }
}

/// Which files of a change set [`Confidential::tighten`] touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Every file (a person applies or takes over).
    All,
    /// Only files this change set writes anyway (a sync round).
    Written,
}

/// `node` is the file recorded as `sha256`, except that other users got permissions on it.
pub fn widened(node: &NodeState, sha256: &str) -> bool {
    match node {
        NodeState::File { content, mode } => {
            mode & OTHERS != 0
                && NodeState::file_mode(content.clone(), mode & !OTHERS).sha256() == sha256
        }
        _ => false,
    }
}
