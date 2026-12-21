//! Rendered effects (core-model 7.6). Adapters report what their rendered output does; the apply
//! tier is computed from these reports, never guessed from file types. A plan with no effects is
//! plain text. The "ask first" tier (hand edits, double edits) comes from drift and merge, not
//! from effects, and is added by later packages (B8, C1, C4).
//!
//! Adapters must report effects completely (`Plan::effects` and `ImportItem::effects` are
//! required fields). The host adds what it can derive from the final byte diff: deletions,
//! mode and link changes, and reader changes (`adapter::transforms::derive_effects`). C4 later
//! tiers per resource (`Effect::path`), so one risky item never blocks unrelated ones.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    /// Commands run when content loads, e.g. Claude Code `` !`cmd` `` in a skill body.
    DynamicCommand,
    /// New or changed external reference, e.g. `@path` imports in `CLAUDE.md`.
    ExternalReference,
    /// Tool permission fields, hooks, or `SKILL.md` frontmatter beyond `name` and `description`.
    ToolPermission,
    /// New or changed executable bit.
    ExecutableBit,
    /// New or changed scripts, binaries or other executable content.
    ExecutableContent,
    /// New MCP server, or changed command, args, env, URL, cwd or auth fields.
    McpConnection,
    /// Credential destination or recipient change.
    SecretDestination,
    /// Removes an entry or the last in-use installed resource.
    Deletion,
    /// Layout switch, or a change to targets, set assignment, install mode, vars or companions.
    LayoutChange,
    /// Persona-only content placed on a resource that more readers see (core-model 6.4), a
    /// fragment gaining readers, or file permissions widened.
    VisibilityExpansion,
    /// Content leaves this machine for a remote that is new, changed or not verified private
    /// (first push, `remote` change). Batch 1 accepts only local bare repositories.
    RemoteChange,
    /// An explicit local undo also changes the shared source history.
    RepositoryRevert,
    /// The effect could not be determined: read-only adapter, missing plugin, parse failure.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    /// Native path or repository path the effect comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Library entry ID, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Short human description. Never includes secret values.
    pub detail: String,
}

/// Apply tier derived from effects alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Plain text only: may auto-apply under `auto_apply = "text"`.
    Auto,
    /// At least one high-risk effect: needs local confirmation.
    Confirm,
    /// At least one undetermined effect: paused, cannot be confirmed (`Code::Blocked`).
    Pause,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Effects(pub Vec<Effect>);

impl Effects {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn push(&mut self, kind: EffectKind, path: Option<String>, detail: impl Into<String>) {
        self.0.push(Effect {
            kind,
            path,
            entry: None,
            detail: detail.into(),
        });
    }

    pub fn extend(&mut self, other: Effects) {
        self.0.extend(other.0);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The same effects with exact repeats dropped (several landings or regions rendering the
    /// same thing report it once).
    pub fn dedup(self) -> Self {
        let mut out: Vec<Effect> = Vec::with_capacity(self.0.len());
        for e in self.0 {
            if !out.contains(&e) {
                out.push(e);
            }
        }
        Self(out)
    }

    /// Every reported effect except `Unknown` is high risk; `Unknown` pauses.
    pub fn tier(&self) -> Tier {
        if self.0.iter().any(|e| e.kind == EffectKind::Unknown) {
            Tier::Pause
        } else if self.0.is_empty() {
            Tier::Auto
        } else {
            Tier::Confirm
        }
    }
}
