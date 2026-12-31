//! C4 · apply tiers (core-model 7.6, `docs/sync.md` 「拉取后怎么应用」).
//!
//! Tiers are decided per rendered entry of one target (`EntryKey`), from the difference between
//! what the effective ledger says is live and what `main` renders, never from file types:
//!
//! | class | when | what happens |
//! |---|---|---|
//! | `Auto` | plain text only, no hand edit, `auto_apply = "text"` | written, recorded, undoable |
//! | `Confirm` | any high-risk effect, `off` mode, new or changed target, secret not granted | frozen at the approved version until a local confirmation |
//! | `Ask` | hand edit on the native region, double edit, pinned after an undo | nothing written; three-way review first |
//! | `Pause` | the effect cannot be determined (missing plugin, read-only adapter, parse failure), or a reader cannot be isolated this round | frozen; cannot be confirmed |
//!
//! An effect only counts when it belongs to an entry that changed. Effects of entries that did
//! not change were approved with them. Notes and the Markdown files of a skill are judged by
//! what changed in them, by one rule for every agent: only what is certainly text to all of them
//! is text (`prose`, and `head` for the settings of a `SKILL.md`). Any other file of a skill and
//! an execute bit are high risk (`skill_effects`).
use crate::{
    v2::adapter::manifest::on_demand_head,
    v2::contract::{
        display::{bounded, DETAIL_LIMIT},
        redact::redact,
        sha256_hex, Code, Effect, EffectKind, Effects, EntryKind, ResolvedMcp, SkillFile,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

mod head;
mod prose;
use prose::Why;
#[cfg(test)]
#[path = "../../../tests/writings/mod.rs"]
mod writings;

/// `local.toml` `auto_apply`. There is no "everything automatic" mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoApply {
    /// Plain text applies automatically (default).
    #[default]
    Text,
    /// Everything is frozen until confirmed; Git still merges and pushes.
    Off,
}

impl AutoApply {
    /// `None` means the key is absent: `text`. `all` and anything else are refused.
    pub fn parse(value: Option<&str>) -> Result<Self> {
        match value {
            None | Some("text") => Ok(AutoApply::Text),
            Some("off") => Ok(AutoApply::Off),
            Some("all") => Err(Code::InvalidFormat
                .err("local.toml: auto_apply has no `all` mode; use `text` or `off`")),
            Some(_) => {
                Err(Code::InvalidFormat.err("local.toml: auto_apply must be `text` or `off`"))
            }
        }
    }

    /// Top-level `auto_apply` of a `local.toml` text (keys before the first table).
    pub fn from_local_toml(text: &str) -> Result<Self> {
        let table: toml::Table = toml::from_str(text)
            .map_err(|_| Code::InvalidFormat.err("local.toml is unreadable"))?;
        match table.get("auto_apply") {
            None => Ok(AutoApply::Text),
            Some(toml::Value::String(s)) => Self::parse(Some(s)),
            Some(_) => {
                Err(Code::InvalidFormat.err("local.toml: auto_apply must be `text` or `off`"))
            }
        }
    }
}

/// Shown the first time automatic text application is enabled (core-model 7.6).
pub const AUTO_APPLY_DISCLOSURE: [&str; 3] = [
    "能往仓库推送的人或设备写的文字，会自动生效",
    "已经开着的会话可能继续用旧内容",
    "撤回只能恢复配置，撤不回 agent 已经做过的事",
];

/// Where an entry lands in a resolved target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Always,
    OnDemand,
    Skill,
    Mcp,
}

impl Slot {
    pub fn kind(self) -> EntryKind {
        match self {
            Slot::Always | Slot::OnDemand => EntryKind::Note,
            Slot::Skill => EntryKind::Skill,
            Slot::Mcp => EntryKind::Mcp,
        }
    }

    pub fn of(kind: EntryKind) -> &'static [Slot] {
        match kind {
            EntryKind::Note => &[Slot::Always, Slot::OnDemand],
            EntryKind::Skill => &[Slot::Skill],
            EntryKind::Mcp => &[Slot::Mcp],
            EntryKind::Set | EntryKind::Layout => &[],
        }
    }
}

/// One entry as one target renders it. Tiers, freezes and pins are per key, so the same note
/// can auto-apply as an instruction for one agent and wait as a skill for another.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntryKey {
    pub target: String,
    pub slot: Slot,
    pub id: String,
}

impl EntryKey {
    pub fn new(target: &str, slot: Slot, id: &str) -> Self {
        Self {
            target: target.into(),
            slot,
            id: id.into(),
        }
    }

    /// Logical library entry (`kind/id`), shared by every target and slot.
    pub fn logical(&self) -> String {
        format!("{}/{}", self.slot.kind().dir(), self.id)
    }
}

impl std::fmt::Display for EntryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let slot = match self.slot {
            Slot::Always => "always",
            Slot::OnDemand => "on_demand",
            Slot::Skill => "skill",
            Slot::Mcp => "mcp",
        };
        write!(f, "{}:{slot}:{}", self.target, self.id)
    }
}

impl EntryKey {
    /// The entry alone: `技能「tidy」`.
    pub fn name(&self) -> String {
        let slot = match self.slot {
            Slot::Always => "每次对话都读的文字",
            Slot::OnDemand => "用到再读的文字",
            Slot::Skill => "技能",
            Slot::Mcp => " MCP 连接",
        };
        format!("{slot}「{}」", self.id)
    }

    /// The entry and where it lands, for a person: `落点 claude-code 的技能「tidy」`.
    pub fn words(&self) -> String {
        format!("配置 {} 的{}", self.target, self.name())
    }

    /// The same for an entry several landings have: `技能「tidy」，落点 2 个：claude-code、codex`.
    pub fn words_at(&self, targets: &[&str]) -> String {
        let all = targets.join("、");
        format!("{}，共 {} 份配置：{all}", self.name(), targets.len())
    }
}

/// Apply class, ordered by severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Auto,
    Confirm,
    Ask,
    Pause,
}

/// Why an entry is not applied automatically.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// A high-risk (or `unknown`) effect of the rendered change.
    Effect { kind: EffectKind },
    /// `auto_apply = "off"`.
    Off,
    /// Undone on this machine; a later change asks first.
    Pinned,
    /// The native region was edited, removed or replaced by hand (B8).
    HandEdit,
    /// Both devices changed the same logical entry (C1).
    DoubleEdit,
    /// The agent has something of its own where the entry goes: this machine has no record of
    /// having written it, or the person gave it back (`returned`). It stays until the person
    /// says the library's version goes there.
    Own {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locator: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        returned: bool,
        /// Something there has to change first; accepting the entry is refused until then.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        stuck: bool,
    },
    /// The target is new, gone, or its root, agent, profile, persona or install mode changed.
    Layout,
    /// A secret this connection references is not granted on this machine (C3, 待配置).
    NotGranted,
    /// The agent did not say its version this time, so nothing is written for it. The next round
    /// asks again.
    NoAnswer,
    /// It is still being asked. Only what a page shows says so: nothing that writes, and no
    /// entry that waits.
    Asking,
    /// Continuo cannot tell which version the agent of the target has, so nothing is written for
    /// it. Says nothing about the change itself.
    VersionUnknown,
    /// It is a version Continuo does not write for. The same as above.
    VersionUnsupported,
    /// The person gave the landing back with a takeover: only they write there. A preview says
    /// so; a round passes the landing over and holds nothing.
    GivenBack,
    /// An abandoned landing must be taken over before it can be written again.
    Abandoned,
    /// Nobody applied the landing or took it over on this machine yet. The same as above.
    NotStarted,
    /// A tool the landing was taken over from writes there again. The same as above.
    WrittenBack,
    /// The library's version of this skill or note has no head that can be read: only this entry
    /// waits, until the library's is corrected.
    Unreadable,
    /// The takeover record is gone, so nobody knows which landings were given back.
    TakeoverLost,
    /// A reader of the active worktree cannot be redirected to the approved copy this round.
    Unisolated,
    /// Another target reads the same physical resource and holds it.
    Shared,
    /// The notes of a file would change places, and something in one of them would start to act.
    Order,
    /// An offline or large-batch summary is waiting to be seen (sync.md 「长时间离线后的汇总」).
    Summary,
}

impl Reason {
    /// About the version of the agent, not about the change: once the agent says a version
    /// Continuo writes for, the next round goes on by itself.
    pub fn of_the_agent(&self) -> bool {
        matches!(
            self,
            Reason::NoAnswer | Reason::Asking | Reason::VersionUnknown | Reason::VersionUnsupported
        )
    }

    /// The place an entry waits for because it is the agent's own.
    pub fn place(&self) -> Option<(&PathBuf, &Option<String>)> {
        match self {
            Reason::Own { path, locator, .. } => Some((path, locator)),
            _ => None,
        }
    }

    pub fn class(&self) -> Class {
        match self {
            Reason::Effect {
                kind: EffectKind::Unknown,
            }
            | Reason::NoAnswer
            | Reason::Asking
            | Reason::VersionUnknown
            | Reason::VersionUnsupported
            | Reason::Abandoned
            | Reason::GivenBack
            | Reason::NotStarted
            | Reason::WrittenBack
            | Reason::Unreadable
            | Reason::TakeoverLost
            | Reason::Unisolated => Class::Pause,
            Reason::HandEdit | Reason::DoubleEdit | Reason::Pinned => Class::Ask,
            Reason::Effect { .. }
            | Reason::Off
            | Reason::Own { .. }
            | Reason::Layout
            | Reason::NotGranted
            | Reason::Shared
            | Reason::Order
            | Reason::Summary => Class::Confirm,
        }
    }
}

/// Most severe class of `reasons`; `Auto` when empty.
pub fn class_of<'a>(reasons: impl IntoIterator<Item = &'a Reason>) -> Class {
    reasons
        .into_iter()
        .map(Reason::class)
        .max()
        .unwrap_or(Class::Auto)
}

/// Reasons per key; adding to a key never lowers its class.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tiers(pub BTreeMap<EntryKey, BTreeSet<Reason>>);

impl Tiers {
    pub fn add(&mut self, key: &EntryKey, reason: Reason) -> bool {
        self.0.entry(key.clone()).or_default().insert(reason)
    }

    pub fn class(&self, key: &EntryKey) -> Class {
        self.0.get(key).map_or(Class::Auto, class_of)
    }

    pub fn held(&self, key: &EntryKey) -> bool {
        self.class(key) != Class::Auto
    }

    pub fn reasons(&self, key: &EntryKey) -> Vec<Reason> {
        self.0
            .get(key)
            .map(|r| r.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// What of `new` an agent may act on, as [`prose::found`] finds it. `place` names the text for
/// the person who confirms it.
fn live_effects(
    entry: &str,
    place: &str,
    path: Option<String>,
    (old, new): (Option<&str>, &str),
    followed: bool,
) -> Effects {
    let found = prose::found(old, new, followed).into_iter();
    Effects(
        found
            .map(|found| Effect {
                path: path.clone(),
                ..live_effect(Some(entry), place, found)
            })
            .collect(),
    )
    .dedup()
}

fn live_effect(entry: Option<&str>, place: &str, found: prose::Found) -> Effect {
    let does = match found.kind {
        EffectKind::DynamicCommand => "可能会运行命令",
        _ => "可能会读入别的文件",
    };
    let what = match found.why {
        Why::New if found.lines.contains('\n') => format!("新增或改动的这几行{does}"),
        Why::New => format!("新增或改动的这一行{does}"),
        Why::Moved => format!("有一处没改，但前后的写法变了，现在{does}"),
        Why::LeftOpen => "从这一行起没有收尾，排在后面的文字会换一种读法".to_owned(),
    };
    Effect {
        kind: found.kind,
        path: None,
        entry: entry.map(str::to_owned),
        detail: format!("{place}{what}：{}", quoted(&found.lines)),
    }
}

/// Effects of the whole text of a file changing, with notes from the library in it: what stands
/// before a note decides how it is read, whoever wrote that and whether the note changed or not.
/// `whose` names the note each line of the new text is from; a line without one is the file's.
pub(crate) fn file_effects(
    file: &str,
    (old, new): (&str, &str),
    whose: impl FnOnce(&[&str]) -> Vec<Option<String>>,
) -> Effects {
    let new = prose::unix(new);
    let whose = whose(&new.lines().collect::<Vec<_>>());
    let found = prose::found(Some(old), &new, false).into_iter();
    let effects = found.map(|found| match whose.get(found.at).cloned().flatten() {
        Some(id) => live_effect(Some(&id), &format!("文字「{id}」里"), found),
        None => live_effect(None, &format!("文字「{file}」里"), found),
    });
    Effects(effects.collect()).dedup()
}

/// A piece of an entry as an effect repeats it. Commands and settings can hold a credential.
fn quoted(text: &str) -> String {
    bounded(&redact(text), DETAIL_LIMIT)
}

/// Whether `a` and `b` are about the same lines, whatever text they were found in.
pub fn same_lines(a: &Effect, b: &Effect) -> bool {
    let lines = |e: &Effect| e.detail.split_once('：').map(|(_, lines)| lines.to_owned());
    use EffectKind::{DynamicCommand, ExternalReference, ToolPermission};
    a.kind == b.kind
        && matches!(a.kind, DynamicCommand | ExternalReference | ToolPermission)
        && lines(a) == lines(b)
}

/// Effects of a note's text changing: the lines it brings that an agent may act on, or the note
/// going away.
pub fn note_effects(id: &str, old: Option<&str>, new: Option<&str>) -> Effects {
    match (old, new) {
        (Some(_), None) => Effects(vec![Effect {
            kind: EffectKind::Deletion,
            path: None,
            entry: Some(id.to_owned()),
            detail: format!("移除文字「{id}」"),
        }]),
        (_, None) => Effects::none(),
        // The next note of the same file comes after it.
        (old, Some(new)) => live_effects(id, &format!("文字「{id}」里"), None, (old, new), true),
    }
}

/// Effects of changing when a note is read. For some agents that is the description of a skill,
/// so it counts like the head of one ([`on_demand_head`]).
pub fn when_effects(id: &str, old: Option<&str>, new: &str) -> Effects {
    let old = old.map(|when| on_demand_head(id, when));
    let changes = head::changes(old.as_deref(), &on_demand_head(id, new));
    let effects = changes.into_iter().map(|change| Effect {
        kind: EffectKind::ToolPermission,
        path: None,
        entry: Some(id.to_owned()),
        detail: format!("文字「{id}」什么时候读，{}", quoted(&change)),
    });
    Effects(effects.collect())
}

/// Effects of the text of a Markdown file in a skill changing. Every `SKILL.md` has settings at
/// its start, wherever it is: some agents list the ones further in as skills of their own.
pub fn skill_text_effects(id: &str, path: &str, old: Option<&str>, new: &str) -> Effects {
    let at = Some(format!("{id}/{path}"));
    let place = format!("技能「{id}」的 {path} ");
    let mut effects = live_effects(id, &format!("{place}里"), at.clone(), (old, new), false);
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.eq_ignore_ascii_case("SKILL.md") {
        let changes = head::changes(old, new).into_iter().map(|change| Effect {
            kind: EffectKind::ToolPermission,
            path: at.clone(),
            entry: Some(id.to_owned()),
            detail: format!("{place}开头的设置{}", quoted(&change)),
        });
        effects.0.extend(changes);
    }
    effects
}

/// Side of a package diff, for the byte reader of `skill_effects`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Approved,
    Desired,
}

fn markdown(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown")
}

/// Effects of changing a skill package from `old` to `new` (either may be absent). `read`
/// returns the bytes of a package file on one side; it is only asked for Markdown files.
pub fn skill_effects(
    id: &str,
    old: Option<&[SkillFile]>,
    new: Option<&[SkillFile]>,
    read: &mut dyn FnMut(Side, &str) -> Result<Option<Vec<u8>>>,
) -> Result<Effects> {
    let mut effects = Effects::none();
    let at = |path: &str| Some(format!("{id}/{path}"));
    let entry = |kind, path: &str, detail: String| Effect {
        kind,
        path: at(path),
        entry: Some(id.to_owned()),
        detail,
    };
    let Some(new) = new else {
        if old.is_some() {
            effects.0.push(Effect {
                kind: EffectKind::Deletion,
                path: None,
                entry: Some(id.to_owned()),
                detail: format!("移除装好的技能「{id}」"),
            });
        }
        return Ok(effects);
    };
    let old: BTreeMap<&str, &SkillFile> = old
        .unwrap_or_default()
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    let next: BTreeMap<&str, &SkillFile> = new.iter().map(|f| (f.path.as_str(), f)).collect();
    for (path, before) in &old {
        if !next.contains_key(path) && !markdown(path) {
            effects.0.push(entry(
                EffectKind::ExecutableContent,
                path,
                format!("从技能「{id}」里删掉脚本、程序或其他非文字文件 {path}"),
            ));
        }
        if !next.contains_key(path) && before.executable {
            effects.0.push(entry(
                EffectKind::ExecutableBit,
                path,
                format!("从技能「{id}」里删掉可执行文件 {path}"),
            ));
        }
    }
    for (path, file) in &next {
        let before = old.get(path);
        if before.is_some_and(|b| b.sha256 == file.sha256 && b.executable == file.executable) {
            continue;
        }
        let bit_changed = match before {
            None => file.executable,
            Some(b) => b.executable != file.executable,
        };
        if bit_changed {
            effects.0.push(entry(
                EffectKind::ExecutableBit,
                path,
                match file.executable {
                    true => format!("技能「{id}」的 {path} 变成可执行"),
                    false => format!("技能「{id}」的 {path} 不再是可执行文件"),
                },
            ));
        }
        let not_text = || {
            entry(
                EffectKind::ExecutableContent,
                path,
                format!("技能「{id}」新增或改动了脚本、程序或其他非文字文件 {path}"),
            )
        };
        let text = markdown(path);
        if file.executable || !text {
            effects.0.push(not_text());
        }
        if !text {
            continue;
        }
        let new_bytes = read(Side::Desired, path)?.unwrap_or_default();
        if sha256_hex(&new_bytes) != file.sha256 {
            return Err(Code::PlanChanged.err("a skill file changed while it was compared"));
        }
        let Ok(new_text) = std::str::from_utf8(&new_bytes) else {
            if !file.executable {
                effects.0.push(not_text());
            }
            continue;
        };
        let old_bytes = match before {
            Some(b) => {
                let bytes = read(Side::Approved, path)?.unwrap_or_default();
                if sha256_hex(&bytes) != b.sha256 {
                    return Err(Code::PlanChanged.err("the approved skill is unavailable"));
                }
                Some(bytes)
            }
            None => None,
        };
        let old_text = old_bytes.as_deref();
        let old_text = old_text.and_then(|bytes| std::str::from_utf8(bytes).ok());
        effects.extend(skill_text_effects(id, path, old_text, new_text));
    }
    Ok(effects)
}

/// Connection changes are always high risk: command, arguments, environment, URL, working
/// directory and authentication fields all live in `fields`.
pub fn mcp_effects(old: Option<&ResolvedMcp>, new: Option<&ResolvedMcp>) -> Effects {
    let mut effects = Effects::none();
    let id = new.or(old).map(|m| m.id.clone());
    match (old, new) {
        (Some(_), None) => effects.0.push(Effect {
            kind: EffectKind::Deletion,
            path: None,
            entry: id,
            detail: "移除一个 MCP 连接".into(),
        }),
        (None, Some(_)) => effects.0.push(Effect {
            kind: EffectKind::McpConnection,
            path: None,
            entry: id,
            detail: "新增一个 MCP 连接".into(),
        }),
        (Some(a), Some(b)) if a.fields != b.fields || a.transport != b.transport => {
            effects.0.push(Effect {
                kind: EffectKind::McpConnection,
                path: None,
                entry: id.clone(),
                detail: "改了 MCP 连接的命令、参数、环境变量、地址或认证".into(),
            });
            if secret_ids(&a.fields) != secret_ids(&b.fields) {
                effects.0.push(Effect {
                    kind: EffectKind::SecretDestination,
                    path: None,
                    entry: id,
                    detail: "连接用到的密钥变了".into(),
                });
            }
        }
        _ => {}
    }
    effects
}

/// `${secret:ID}` references anywhere in a value (format v1 handle syntax).
pub fn secret_ids(value: &serde_json::Value) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    walk_strings(value, &mut |s| {
        let mut rest = s;
        while let Some(start) = rest.find("${secret:") {
            let after = &rest[start + 9..];
            let Some(end) = after.find('}') else { break };
            ids.insert(after[..end].to_owned());
            rest = &after[end + 1..];
        }
    });
    ids
}

/// `${skill_dir:ID}` references anywhere in a value.
pub fn skill_dir_ids(value: &serde_json::Value) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    walk_strings(value, &mut |s| {
        let mut rest = s;
        while let Some(start) = rest.find("${skill_dir:") {
            let after = &rest[start + 12..];
            let Some(end) = after.find('}') else { break };
            ids.insert(after[..end].to_owned());
            rest = &after[end + 1..];
        }
    });
    ids
}

fn walk_strings(value: &serde_json::Value, f: &mut dyn FnMut(&str)) {
    match value {
        serde_json::Value::String(s) => f(s),
        serde_json::Value::Array(items) => items.iter().for_each(|v| walk_strings(v, f)),
        serde_json::Value::Object(map) => map.values().for_each(|v| walk_strings(v, f)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        writings::{Asks, Writing, BODIES, HEADS, ORDINARY, REFERENCES},
        *,
    };

    fn file(path: &str, text: &str, executable: bool) -> SkillFile {
        SkillFile {
            path: path.into(),
            sha256: sha256_hex(text.as_bytes()),
            executable,
            len: text.len() as u64,
        }
    }

    fn kinds(e: &Effects) -> Vec<EffectKind> {
        e.0.iter().map(|e| e.kind).collect()
    }

    #[test]
    fn auto_apply_has_only_text_and_off() {
        assert_eq!(AutoApply::parse(None).unwrap(), AutoApply::Text);
        assert_eq!(AutoApply::parse(Some("off")).unwrap(), AutoApply::Off);
        assert_eq!(
            AutoApply::parse(Some("all")).unwrap_err().code,
            "invalid_format_v1"
        );
        assert!(AutoApply::parse(Some("TEXT")).is_err());
        let local = "repo = '~/x'\nauto_apply = 'off'\n[vars]\nauto_apply = 'text'\n";
        assert_eq!(AutoApply::from_local_toml(local).unwrap(), AutoApply::Off);
        assert_eq!(
            AutoApply::from_local_toml("repo = '~/x'\n[vars]\nauto_apply = 'off'\n").unwrap(),
            AutoApply::Text
        );
    }

    #[test]
    fn severity_order_pause_ask_confirm_auto() {
        let mut t = Tiers::default();
        let k = EntryKey::new("t", Slot::Skill, "paper");
        assert_eq!(t.class(&k), Class::Auto);
        t.add(
            &k,
            Reason::Effect {
                kind: EffectKind::ExecutableContent,
            },
        );
        assert_eq!(t.class(&k), Class::Confirm);
        t.add(&k, Reason::HandEdit);
        assert_eq!(t.class(&k), Class::Ask);
        t.add(
            &k,
            Reason::Effect {
                kind: EffectKind::Unknown,
            },
        );
        assert_eq!(t.class(&k), Class::Pause);
    }

    fn said(old: &str, new: Option<&str>) -> Vec<String> {
        let effects = note_effects("paper", Some(old), new).0;
        effects.into_iter().map(|e| e.detail).collect()
    }

    /// Kinds of what replacing the text of a skill's Markdown file asks about, each once.
    fn text_kinds(path: &str, old: Option<&str>, new: &str) -> BTreeSet<EffectKind> {
        let effects = skill_text_effects("paper", path, old, new);
        kinds(&effects).into_iter().collect()
    }

    #[test]
    fn a_note_asks_about_the_whole_line_and_says_which() {
        assert_eq!(
            said("Mail a@b.c.", Some("Mail a@b.c, use foo@1.2!")),
            [""; 0]
        );
        assert_eq!(
            said("Keep !`date`.\n\nOld.", Some("Keep !`date`.\n\nNew.")),
            [""; 0]
        );
        assert_eq!(
            said("Keep.", Some("Keep.\nFirst !`date`.\nSee @~/a.md.")),
            [
                "文字「paper」里新增或改动的这一行可能会运行命令：First !`date`.",
                "文字「paper」里新增或改动的这一行可能会读入别的文件：See @~/a.md."
            ]
        );
        assert_eq!(
            said("", Some("```!\ndate\n```")),
            ["文字「paper」里新增或改动的这几行可能会运行命令：```!\\ndate\\n```"]
        );
        // One word of the line is enough; fewer of them are not asked about.
        assert_eq!(said("First !`date`.", Some("Then !`date`.")).len(), 1);
        assert_eq!(said("!`a`\n!`b`\n@~/c.md\n", Some("!`b`\n")), [""; 0]);
        assert_eq!(said("!`a`\n", Some("!`a`\n!`a`\n")).len(), 1);
        assert_eq!(said("!`a`", None), ["移除文字「paper」"]);
        // A command is shown as it is, a credential in it is not.
        let token = format!("ghp_{}", "a1".repeat(18));
        let shown = said("", Some(&format!("!`paper login {token}`")));
        assert!(shown[0].contains("paper login") && !shown[0].contains(&token));
    }

    #[test]
    fn a_line_that_starts_to_count_is_asked_about_though_it_is_the_same() {
        let moved = "文字「paper」里有一处没改，但前后的写法变了，现在可能会读入别的文件：";
        for (old, new) in [
            // Out of a code block, a comment, indented code, code that spans lines, a tag.
            ("```sh\n@~/a.md\n```", "@~/a.md\n"),
            ("```sh\n@~/a.md\n```", "```sh\n```\n@~/a.md\n"),
            ("````\n```\n@~/a.md\n````", "````\n```\n````\n@~/a.md\n"),
            ("<!--\n@~/a.md\n-->", "@~/a.md\n-->"),
            ("a\n\n    @~/a.md", "a\n    @~/a.md"),
            ("a\n\n    @~/a.md", "- a\n\n    @~/a.md"),
            ("Use `a\n@~/a.md\nb`.", "Use a\n@~/a.md\nb`."),
            ("<div>\n@~/a.md\n</div>", "\n@~/a.md\n</div>"),
            // The rest of the paragraph makes the line a cell, or bold.
            ("|a|b|\n|@~/a.md|c|", "|a|b|\n|-|-|\n|@~/a.md|c|"),
            ("*@~/a.md\nb", "*@~/a.md\nb*"),
            // Nothing is certain below this.
            (
                "- a\n  ```\n@~/a.md\n  ```",
                "- a\n  ```\n  ```\n@~/a.md\n  ```",
            ),
            ("a <!-- b\n\n@~/a.md\n", "a <!-- b -->\n\n@~/a.md\n"),
        ] {
            let said = said(old, Some(new));
            assert!(
                said.contains(&format!("{moved}{}", line(new))),
                "{new:?}: {said:?}"
            );
        }
        fn line(text: &str) -> &str {
            text.lines().find(|l| l.contains('@')).unwrap()
        }
        // The first command ends in the second, which only runs without it.
        assert_eq!(
            said("Use !` here.\n\n!`date`", Some("\n!`date`")),
            ["文字「paper」里新增或改动的这一行可能会运行命令：!`date`"]
        );
        // What comes after the note in the same file would be read as code.
        assert_eq!(
            said("a", Some("a\n```sh\nb")),
            ["文字「paper」里从这一行起没有收尾，排在后面的文字会换一种读法：```sh"]
        );
        // What is around it can change as long as everybody reads the line the same.
        for (old, new) in [
            (
                "a\n\n@~/a.md",
                "```sh\nb\n```\n\n- c `d`\n\n@~/a.md\n\n<!-- e -->",
            ),
            (
                "a\n```py\n@b.c\n```",
                "d `e`\n\n- f\n\n```py\ng\n@b.c\n```\n",
            ),
            ("a\n@~/a.md\nb", "c\n@~/a.md\nd, `e`"),
        ] {
            assert_eq!(said(old, Some(new)), [""; 0], "{new:?}");
        }
    }

    /// Every way of writing it in [`writings`], in a note and in each place of a skill.
    #[test]
    fn everything_an_agent_may_act_on_is_asked_about_however_it_is_written() {
        let kind = |w: &Writing| match w.asks {
            Asks::Nothing => None,
            Asks::Runs => Some(EffectKind::DynamicCommand),
            Asks::Reads => Some(EffectKind::ExternalReference),
            Asks::Settings => Some(EffectKind::ToolPermission),
        };
        let expected = |w: &Writing| kind(w).into_iter().collect::<BTreeSet<_>>();
        for w in REFERENCES.iter().chain(&BODIES) {
            assert!(!w.acts || w.asks != Asks::Nothing, "{}", w.name);
            let (one, two) = (w.with("paper.md"), w.with("other.md"));
            for path in ["SKILL.md", "more/notes.md"] {
                let asked = |old, new: &str| text_kinds(path, old, new);
                assert_eq!(asked(None, &one), expected(w), "{}", w.name);
                assert_eq!(asked(Some("Plain."), &one), expected(w), "{}", w.name);
                assert_eq!(asked(Some(&one), &two), expected(w), "{}", w.name);
                assert!(asked(Some(&one), "Plain.").is_empty(), "{}", w.name);
                let (once, twice) = (format!("Once.\n\n{one}"), format!("Twice.\n\n{one}"));
                assert!(asked(Some(&once), &twice).is_empty(), "{}", w.name);
            }
            let note = |old, new| kinds(&note_effects("paper", old, Some(new)));
            let asked: BTreeSet<_> = note(None, &one).into_iter().collect();
            assert_eq!(asked, expected(w), "{}", w.name);
            assert!(note(Some(&one), &one).is_empty());
        }
        for w in HEADS.iter().chain(&ORDINARY) {
            assert!(!w.acts || w.asks == Asks::Settings, "{}", w.name);
            let text = w.with("disable-model-invocation: true");
            for path in ["SKILL.md", "skill.md", "more/inner/SKILL.md"] {
                assert_eq!(text_kinds(path, None, &text), expected(w), "{}", w.name);
                let plain = "---\nname: w\ndescription: D.\n---\nB\n";
                let asked = text_kinds(path, Some(plain), &text);
                assert_eq!(asked, expected(w), "{}", w.name);
                let asked = text_kinds(path, Some(&text), plain);
                assert_eq!(asked, expected(w), "{}", w.name);
            }
            assert!(
                text_kinds("more/notes.md", None, &text).is_empty(),
                "{}",
                w.name
            );
        }
    }

    #[test]
    fn a_head_says_what_it_sets_and_which_line_is_in_doubt() {
        let said = |old: Option<&str>, new: &str| -> Vec<String> {
            let effects = skill_text_effects("paper", "SKILL.md", old, new).0;
            effects.into_iter().map(|e| e.detail).collect()
        };
        let head = |settings: &str| format!("---\nname: paper\n{settings}---\nFold.\n");
        let old = head("description: D.\nlicense: MIT\nallowed-tools: Read\n");
        let new = head("description: E.\nallowed-tools:\n  - Bash(*)\nmodel: x\n");
        assert_eq!(
            said(Some(&old), &new),
            [
                "技能「paper」的 SKILL.md 开头的设置新增或改成：allowed-tools:\\n  - Bash(*)",
                "技能「paper」的 SKILL.md 开头的设置新增或改成：model: x",
                "技能「paper」的 SKILL.md 开头的设置去掉了：license: MIT",
            ]
        );
        let odd = head("description: Use when: folding\nmodel: x\n");
        assert_eq!(
            said(Some(&new), &odd),
            [
                "技能「paper」的 SKILL.md 开头的设置写法各家可能读得不一样，按改了权限处理：description: Use when: folding",
                "技能「paper」的 SKILL.md 开头的设置去掉了：allowed-tools:\\n  - Bash(*)",
            ]
        );
        assert_eq!(
            said(Some(&head("description: a --- b\n")), &head("description: a\n")),
            ["技能「paper」的 SKILL.md 开头的设置原来的写法各家可能读得不一样，按改了权限处理：description: a --- b"]
        );
        // Other settings stay, only the words change.
        let more = "license: MIT\nmetadata:\n  a: b\n";
        let was = head(&format!("description: D.\n{more}"));
        let now = head(&format!("description: |\n  E: e\n  - f\n{more}# g\n\n"));
        assert_eq!(said(Some(&was), &now), [""; 0]);
        // Behind something else some see no head at all: what it sets is off.
        assert_eq!(said(Some(&was), &format!("\n{was}")).len(), 1);
        assert_eq!(
            said(
                Some(&head("description: D.\n")),
                &format!("\n{}", head("description: E.\n"))
            ),
            [""; 0]
        );
    }

    /// When a note is read is the description of a skill to some.
    #[test]
    fn when_a_note_is_read_counts_like_a_head() {
        assert!(when_effects("steps", None, "you \"fold\": a # b").is_empty());
        for odd in ["a --- b", "a\u{2028}b", "a\tb"] {
            assert_eq!(
                kinds(&when_effects("steps", Some("a"), odd)),
                [EffectKind::ToolPermission]
            );
        }
        assert_eq!(
            when_effects("steps", None, "a\nallowed-tools: Bash\n---\n")
                .0
                .len(),
            2
        );
    }

    /// Kinds of effects of replacing SKILL.md `old` with `new` (nothing else in the package).
    fn skill_md_effects(old: &str, new: &str) -> Vec<EffectKind> {
        let before = vec![file("SKILL.md", old, false)];
        let after = vec![file("SKILL.md", new, false)];
        let mut read = |side: Side, _: &str| -> Result<Option<Vec<u8>>> {
            Ok(Some(match side {
                Side::Approved => old.as_bytes().to_vec(),
                Side::Desired => new.as_bytes().to_vec(),
            }))
        };
        let effects = skill_effects("paper", Some(&before), Some(&after), &mut read).unwrap();
        let kinds: BTreeSet<_> = kinds(&effects).into_iter().collect();
        kinds.into_iter().collect()
    }

    /// Review B M6: a CRLF or BOM SKILL.md is read like any other, so a permission key added
    /// to it is not applied as text.
    #[test]
    fn crlf_and_bom_frontmatter_changes_are_permission_changes() {
        let crlf = "---\r\nname: paper\r\ndescription: fold\r\n---\r\nFold once.\r\n";
        let crlf_tools =
            "---\r\nname: paper\r\ndescription: fold\r\nallowed-tools: Bash\r\n---\r\nFold once.\r\n";
        assert_eq!(
            skill_md_effects(crlf, crlf_tools),
            [EffectKind::ToolPermission]
        );
        let bom = "\u{feff}---\nname: paper\ndescription: fold\n---\nFold once.\n";
        let bom_tools =
            "\u{feff}---\nname: paper\ndescription: fold\nallowed-tools: Bash\n---\nFold once.\n";
        assert_eq!(
            skill_md_effects(bom, bom_tools),
            [EffectKind::ToolPermission]
        );
        // The same keys under another line ending or a BOM are no change; body edits are text.
        let lf = "---\nname: paper\ndescription: fold\n---\nFold once.\n";
        assert!(skill_md_effects(lf, crlf).is_empty());
        assert!(skill_md_effects(crlf, bom).is_empty());
        assert!(skill_md_effects(
            crlf,
            "---\r\nname: paper\r\ndescription: fold\r\n---\r\nFold twice.\r\n"
        )
        .is_empty());
        // Adding a header with only name and description is not a permission change.
        assert!(skill_md_effects("Fold once.\n", lf).is_empty());
    }

    /// Review B M6: something that starts like frontmatter but cannot be read as one is high
    /// risk, whatever it holds.
    #[test]
    fn unreadable_frontmatter_is_a_permission_change() {
        let lf = "---\nname: paper\ndescription: fold\n---\nFold once.\n";
        for unreadable in [
            "---\nname: paper\nallowed-tools: Bash\nFold once.\n",
            "--- \tx\nname: paper\n---\nFold once.\n",
            "----\nallowed-tools: Bash\n----\n",
            "---",
        ] {
            assert_eq!(
                skill_md_effects(lf, unreadable),
                [EffectKind::ToolPermission],
                "{unreadable:?}"
            );
        }
        assert_eq!(
            skill_md_effects("Fold once.\n", "---\nallowed-tools: Bash\n"),
            [EffectKind::ToolPermission]
        );
    }

    /// A head that YAML readers disagree on, or cannot read, is a permission change whatever is
    /// edited: which settings it holds is not known.
    #[test]
    fn a_head_readers_disagree_on_is_always_a_permission_change() {
        let with = |settings: &str, body: &str| {
            format!("---\nname: paper\ndescription: fold\n{settings}---\nFold {body}.\n")
        };
        for odd in [
            // One line to most readers, two to YAML 1.1.
            "license: MIT\u{2028}allowed-tools: Bash\n",
            "license: MIT\u{2029}allowed-tools: Bash\n",
            "license: MIT\u{85}allowed-tools: Bash\n",
            // A key twice, here and further in.
            "allowed-tools: Read\nallowed-tools: Bash\n",
            "metadata:\n  a: 1\n  a: 2\n",
            "metadata: &m {a: 1}\n<<: *m\n",
            "base: &m {a: 1}\nmetadata:\n  <<: *m\n",
            "license: !mine MIT\n",
            "license: !!python/name:os.system MIT\n",
            "license: !<tag:example.org,2000:x> MIT\n",
            // Not YAML, two documents, not settings.
            "allowed-tools: [Bash\n",
            "...\nallowed-tools: Bash\n",
        ] {
            let (once, twice) = (with(odd, "once"), with(odd, "twice"));
            for (old, new) in [
                (with("", "once"), &once),
                (once.clone(), &twice),
                (once.clone(), &with("", "once")),
            ] {
                assert_eq!(
                    skill_md_effects(&old, new),
                    [EffectKind::ToolPermission],
                    "{odd:?}"
                );
            }
        }
        for hidden in ['\u{85}', '\u{2028}', '\u{2029}'] {
            for key in ["name", "description"] {
                let old = with("", "once");
                let new = old.replace(
                    &format!("{key}: "),
                    &format!("{key}: a{hidden}allowed-tools: Bash "),
                );
                assert_ne!(old, new);
                assert_eq!(skill_md_effects(&old, &new), [EffectKind::ToolPermission]);
                // Also when nothing that looks like a setting follows it.
                let new = old.replace(&format!("{key}: "), &format!("{key}: a{hidden}"));
                assert_eq!(skill_md_effects(&old, &new), [EffectKind::ToolPermission]);
            }
            // Under the head it is text like any other.
            let below = with("", &format!("once{hidden}allowed-tools: Bash"));
            assert!(skill_md_effects(&with("", "once"), &below).is_empty());
        }
        // The value of a setting that is an alias is on a line that may otherwise change.
        let alias = |tool: &str| {
            format!("---\nname: paper\ndescription: &d {tool}\nallowed-tools: *d\n---\nFold.\n")
        };
        assert_eq!(
            skill_md_effects(&alias("Read"), &alias("Bash")),
            [EffectKind::ToolPermission]
        );
    }

    /// What stands before the head does not hide it, and neither does how its lines end. Where
    /// readers take it the same nothing is asked.
    #[test]
    fn a_head_is_found_however_it_is_written() {
        let old = "---\nname: paper\ndescription: fold\n---\nFold.\n";
        let new = "---\nname: paper\ndescription: fold\nallowed-tools: Bash\n---\nFold.\n";
        for (from, to, same) in [
            ("\n", "\r\n", true),
            ("fold\n", "fold\r\n", true),
            ("\n", "\r", false),
            ("fold\n", "fold\r", false),
            ("---\n", "---  \t\n", false),
        ] {
            for before in ["", "\u{feff}", " ", "\n", "\u{feff}\n ", "\u{2028}"] {
                let written = |text: &str| format!("{before}{}", text.replace(from, to));
                assert_eq!(
                    skill_md_effects(old, &written(new)),
                    [EffectKind::ToolPermission],
                    "{before:?} {to:?}"
                );
                let asked = skill_md_effects(old, &written(old));
                assert_eq!(asked.is_empty(), same, "{before:?} {to:?}");
            }
        }
    }

    /// Where a head that never closes ends is up to the reader, so any line below it may be one
    /// of its settings.
    #[test]
    fn anything_under_an_unclosed_head_is_asked_about() {
        let open = "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold once.\n";
        for new in [
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold twice.\n",
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold once.\nmodel: x\n",
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n---\nFold once.\n",
            "Fold once.\n",
        ] {
            assert_eq!(
                skill_md_effects(open, new),
                [EffectKind::ToolPermission],
                "{new:?}"
            );
        }
    }

    #[test]
    fn skill_markdown_paragraph_is_text_but_scripts_bits_and_frontmatter_are_not() {
        let head = "---\nname: paper\ndescription: fold\n---\n";
        let old_md = format!("{head}Fold once.\n");
        let new_md = format!("{head}Fold twice.\n");
        let old = vec![
            file("SKILL.md", &old_md, false),
            file("tool.sh", "echo a\n", true),
        ];
        let text = vec![
            file("SKILL.md", &new_md, false),
            file("tool.sh", "echo a\n", true),
        ];
        let mut read = |side: Side, _: &str| -> Result<Option<Vec<u8>>> {
            Ok(Some(match side {
                Side::Approved => old_md.clone().into_bytes(),
                Side::Desired => new_md.clone().into_bytes(),
            }))
        };
        assert!(skill_effects("paper", Some(&old), Some(&text), &mut read)
            .unwrap()
            .is_empty());
        let script = vec![
            file("SKILL.md", &old_md, false),
            file("tool.sh", "echo b\n", true),
        ];
        let mut same =
            |_: Side, _: &str| -> Result<Option<Vec<u8>>> { Ok(Some(old_md.clone().into_bytes())) };
        assert_eq!(
            kinds(&skill_effects("paper", Some(&old), Some(&script), &mut same).unwrap()),
            [EffectKind::ExecutableContent]
        );
        let bit = vec![
            file("SKILL.md", &old_md, false),
            file("tool.sh", "echo a\n", false),
        ];
        assert!(
            kinds(&skill_effects("paper", Some(&old), Some(&bit), &mut same).unwrap())
                .contains(&EffectKind::ExecutableBit)
        );
        let tools =
            format!("---\nname: paper\ndescription: fold\nallowed-tools: Bash\n---\nFold once.\n");
        let perm = vec![
            file("SKILL.md", &tools, false),
            file("tool.sh", "echo a\n", true),
        ];
        let mut read_perm = |side: Side, _: &str| -> Result<Option<Vec<u8>>> {
            Ok(Some(match side {
                Side::Approved => old_md.clone().into_bytes(),
                Side::Desired => tools.clone().into_bytes(),
            }))
        };
        assert_eq!(
            kinds(&skill_effects("paper", Some(&old), Some(&perm), &mut read_perm).unwrap()),
            [EffectKind::ToolPermission]
        );
        // An execute bit does not keep quiet what else is in it.
        let runs = vec![
            file("SKILL.md", &tools, true),
            file("tool.sh", "echo a\n", true),
        ];
        assert_eq!(
            kinds(&skill_effects("paper", Some(&old), Some(&runs), &mut read_perm).unwrap()),
            [
                EffectKind::ExecutableBit,
                EffectKind::ExecutableContent,
                EffectKind::ToolPermission
            ]
        );
        let described = format!("---\nname: paper\ndescription: fold well\n---\nFold once.\n");
        let desc = vec![
            file("SKILL.md", &described, false),
            file("tool.sh", "echo a\n", true),
        ];
        let mut read_desc = |side: Side, _: &str| -> Result<Option<Vec<u8>>> {
            Ok(Some(match side {
                Side::Approved => old_md.clone().into_bytes(),
                Side::Desired => described.clone().into_bytes(),
            }))
        };
        assert!(
            skill_effects("paper", Some(&old), Some(&desc), &mut read_desc)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            kinds(&skill_effects("paper", Some(&old), None, &mut same).unwrap()),
            [EffectKind::Deletion]
        );
    }

    #[test]
    fn mcp_changes_and_handles() {
        let a = ResolvedMcp {
            id: "fold".into(),
            layer: crate::v2::contract::Layer::Common,
            transport: "stdio".into(),
            fields: serde_json::json!({"command": "python3", "args": ["${skill_dir:paper}/a.py"], "env": {"K": "${secret:key}"}}),
            sha256: "a".repeat(64),
        };
        let mut b = a.clone();
        b.fields["args"][0] = "${skill_dir:paper}/b.py".into();
        assert!(mcp_effects(Some(&a), Some(&a)).is_empty());
        assert_eq!(
            kinds(&mcp_effects(Some(&a), Some(&b))),
            [EffectKind::McpConnection]
        );
        assert_eq!(
            secret_ids(&a.fields).into_iter().collect::<Vec<_>>(),
            ["key"]
        );
        assert_eq!(
            skill_dir_ids(&a.fields).into_iter().collect::<Vec<_>>(),
            ["paper"]
        );
    }
}
