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
//! not change were approved with them. Notes are judged by the adapter's report for each reader
//! (the same body is plain text in one agent and a dynamic command in another), filtered by
//! whether the commands and imports in the body actually changed. Skills are judged by the
//! package diff (`skill_effects`): Markdown paragraphs are text; any other file, execute bit,
//! dynamic command or frontmatter key beyond `name` and `description` is high risk.
use crate::{
    v2::contract::{
        sha256_hex, Code, Effect, EffectKind, Effects, EntryKind, ResolvedMcp, SkillFile,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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
    /// The entry and where it lands, for a person: `落点 claude-code 的技能「tidy」`.
    pub fn words(&self) -> String {
        let slot = match self.slot {
            Slot::Always => "常驻文字",
            Slot::OnDemand => "按需文字",
            Slot::Skill => "技能",
            Slot::Mcp => " MCP 连接",
        };
        format!("落点 {} 的{slot}「{}」", self.target, self.id)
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
    /// The target is new, gone, or its root, agent, profile, persona or install mode changed.
    Layout,
    /// A secret this connection references is not granted on this machine (C3, 待配置).
    NotGranted,
    /// The agent did not say its version this time, so nothing is written for it. The next round
    /// asks again.
    NoAnswer,
    /// The person gave the landing back with a takeover: only they write there. A preview says
    /// so; a round passes the landing over and holds nothing.
    GivenBack,
    /// Nobody applied the landing or took it over on this machine yet. The same as above.
    NotStarted,
    /// A reader of the active worktree cannot be redirected to the approved copy this round.
    Unisolated,
    /// Another target reads the same physical resource and holds it.
    Shared,
    /// An offline or large-batch summary is waiting to be seen (sync.md 「长时间离线后的汇总」).
    Summary,
}

impl Reason {
    pub fn class(&self) -> Class {
        match self {
            Reason::Effect {
                kind: EffectKind::Unknown,
            }
            | Reason::NoAnswer
            | Reason::GivenBack
            | Reason::NotStarted
            | Reason::Unisolated => Class::Pause,
            Reason::HandEdit | Reason::DoubleEdit | Reason::Pinned => Class::Ask,
            Reason::Effect { .. }
            | Reason::Off
            | Reason::Layout
            | Reason::NotGranted
            | Reason::Shared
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

/// `` !`…` `` spans and word-initial `@…` tokens of a text: what makes a note body executable
/// or widen what the agent reads. Same recognition rules as the adapter detectors.
pub fn note_tokens(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find("!`") {
        let after = &rest[start + 2..];
        match after.find('`') {
            Some(end) => {
                found.insert(format!("!`{}`", &after[..end]));
                rest = &after[end + 1..];
            }
            None => {
                found.insert(format!("!`{after}"));
                break;
            }
        }
    }
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        let word_start = prev.is_none_or(|p| {
            p.is_whitespace() || matches!(p, '(' | '[' | '{' | '"' | '\'' | '`' | '<')
        });
        if c == '@' && word_start {
            let token: String = text[i + 1..]
                .chars()
                .take_while(|c| {
                    !c.is_whitespace()
                        && !matches!(
                            c,
                            ')' | ']' | '}' | '"' | '\'' | '`' | ',' | ';' | '<' | '>'
                        )
                })
                .collect();
            if !token.is_empty() {
                found.insert(format!("@{token}"));
            }
        }
        prev = Some(c);
    }
    found
}

/// Whether the dynamic commands and imports of a note changed between two bodies.
pub fn note_tokens_changed(old: Option<&str>, new: Option<&str>) -> bool {
    old.map(note_tokens) != new.map(note_tokens)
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

/// The frontmatter of a SKILL.md as far as it matters for risk.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Head {
    /// No frontmatter, or one with nothing beyond `name` and `description`.
    Plain,
    /// Every other line of the frontmatter, in order.
    Keys(String),
    /// Opens frontmatter that never closes. Readers differ on what that means, so moving to
    /// or from it is a permission change; between two unclosed heads only the key lines count
    /// (top-level `key:` lines other than `name` and `description`, with their nested lines),
    /// so editing the prose under it is not (review B N4).
    Unclosed(String),
    /// Starts like frontmatter but cannot be read as one: treated as a permission change.
    Unreadable,
}

/// Frontmatter lines except `name` and `description`. A byte order mark is dropped and line
/// endings are normalized first, so a CRLF or BOM file is read like any other (an agent that
/// accepts them would honour its keys).
fn skill_head(text: &str) -> Head {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if !text.starts_with("---") {
        return Head::Plain;
    }
    let mut lines = text.split('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return Head::Unreadable;
    }
    let mut kept: Vec<&str> = Vec::new();
    // Only key blocks: what a reader that takes an unclosed head to the end of the file sees.
    let mut keys: Vec<&str> = Vec::new();
    let mut skipping = false;
    let mut block = false;
    let mut closed = false;
    for line in lines {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        let nested = line.starts_with([' ', '\t', '-']);
        if !nested && line.contains(':') {
            let key = line.split(':').next().unwrap_or_default().trim();
            skipping = key == "name" || key == "description";
            block = true;
        } else if !nested && !line.trim().is_empty() {
            block = false;
        }
        if !skipping {
            kept.push(line);
            if block {
                keys.push(line);
            }
        }
    }
    if !closed {
        return Head::Unclosed(keys.join("\n"));
    }
    let kept = kept.join("\n");
    if kept.trim().is_empty() {
        Head::Plain
    } else {
        Head::Keys(kept)
    }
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
    let entry = |kind, path: &str, detail: &str| Effect {
        kind,
        path: at(path),
        entry: Some(id.to_owned()),
        detail: detail.to_owned(),
    };
    let Some(new) = new else {
        if old.is_some() {
            effects.0.push(Effect {
                kind: EffectKind::Deletion,
                path: None,
                entry: Some(id.to_owned()),
                detail: "移除装好的技能".into(),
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
                "从技能里删掉脚本、程序或其他非文字文件",
            ));
        }
        if !next.contains_key(path) && before.executable {
            effects
                .0
                .push(entry(EffectKind::ExecutableBit, path, "删掉一个可执行文件"));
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
                "可执行标记是新加的或变了",
            ));
        }
        if file.executable || !markdown(path) {
            effects.0.push(entry(
                EffectKind::ExecutableContent,
                path,
                "新增或改动了脚本、程序或其他非文字文件",
            ));
            continue;
        }
        let new_text = read(Side::Desired, path)?
            .and_then(|b| String::from_utf8(b).ok())
            .ok_or_else(|| Code::PlanChanged.err("a skill file changed while it was compared"))?;
        if sha256_hex(new_text.as_bytes()) != file.sha256 {
            return Err(Code::PlanChanged.err("a skill file changed while it was compared"));
        }
        let old_text = match before {
            Some(b) => {
                let text = read(Side::Approved, path)?
                    .and_then(|b| String::from_utf8(b).ok())
                    .ok_or_else(|| Code::PlanChanged.err("the approved skill is unavailable"))?;
                if sha256_hex(text.as_bytes()) != b.sha256 {
                    return Err(Code::PlanChanged.err("the approved skill is unavailable"));
                }
                Some(text)
            }
            None => None,
        };
        if note_tokens_changed(old_text.as_deref(), Some(&new_text))
            && !note_tokens(&new_text).is_empty()
        {
            effects.0.push(entry(
                EffectKind::DynamicCommand,
                path,
                "技能文字里新增或改动了会运行的命令、引用的文件",
            ));
        }
        if path.eq_ignore_ascii_case("SKILL.md") {
            let old_head = old_text.as_deref().map(skill_head);
            let new_head = skill_head(&new_text);
            let changed = match (&old_head, &new_head) {
                (_, Head::Unreadable) => true,
                (None, head) => *head != Head::Plain,
                (Some(old), new) => old != new,
            };
            if changed {
                effects.0.push(entry(
                    EffectKind::ToolPermission,
                    path,
                    "SKILL.md 开头除名字和说明外的设置变了",
                ));
            }
        }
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
    use super::*;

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

    #[test]
    fn note_tokens_only_change_when_commands_or_imports_change() {
        assert!(note_tokens("plain text, mail a@b.c").is_empty());
        assert_eq!(
            note_tokens("run !`date` then read @docs/a.md"),
            ["!`date`", "@docs/a.md"]
                .into_iter()
                .map(String::from)
                .collect()
        );
        assert!(!note_tokens_changed(
            Some("Keep !`date`.\nOld para."),
            Some("Keep !`date`.\nNew para.")
        ));
        assert!(note_tokens_changed(Some("Keep."), Some("Keep !`id`.")));
        assert!(note_tokens_changed(Some("!`a`"), Some("!`b`")));
    }

    /// Effects of replacing SKILL.md `old` with `new` (nothing else in the package).
    fn skill_md_effects(old: &str, new: &str) -> Vec<EffectKind> {
        let before = vec![file("SKILL.md", old, false)];
        let after = vec![file("SKILL.md", new, false)];
        let mut read = |side: Side, _: &str| -> Result<Option<Vec<u8>>> {
            Ok(Some(match side {
                Side::Approved => old.as_bytes().to_vec(),
                Side::Desired => new.as_bytes().to_vec(),
            }))
        };
        kinds(&skill_effects("paper", Some(&before), Some(&after), &mut read).unwrap())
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

    /// Review B N4: under a head that never closes, editing the prose is text; a key line
    /// added, changed or moved anywhere below it, and closing or opening the head, is not.
    #[test]
    fn prose_under_an_unclosed_head_is_text_but_its_keys_are_not() {
        let open = "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold once.\n";
        for prose in [
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold twice.\n",
            "---\nname: paper\ndescription: fold it\nallowed-tools: Read\n\nFold once.\n",
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold once.\nThen crease.\n",
        ] {
            assert_eq!(skill_md_effects(open, prose), [], "{prose:?}");
        }
        for keys in [
            "---\nname: paper\ndescription: fold\nallowed-tools: Bash\n\nFold once.\n",
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n\nFold once.\nmodel: x\n",
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n  - Bash\n\nFold once.\n",
            "---\nname: paper\ndescription: fold\nallowed-tools: Read\n---\nFold once.\n",
            "Fold once.\n",
        ] {
            assert_eq!(
                skill_md_effects(open, keys),
                [EffectKind::ToolPermission],
                "{keys:?}"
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
