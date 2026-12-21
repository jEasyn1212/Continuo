//! Legacy tool entry catalog, controllable-entry hooks, and legacy marker block handling.
//!
//! Per `docs/plan-m1.md`「C5 的接管演练」and `docs/proposals/core-model-v2.md` §8.2:
//! * Mini's legacy tools (`me sync`, my-hub sync button, `link-skills`, `link-rules`, `sync-all`)
//!   are manual entry points only. Continuo NEVER modifies old repositories, NEVER stops running
//!   services, and NEVER claims to have disabled manual commands.
//! * Controllable automatic entries (if any) are paused before takeover, waited until idle, and
//!   restored ONLY AFTER a full verified rollback or revert.
//! * Unverifiable automatic entries block takeover in preview (no partial takeover).
//! * Hermes automatic memory (`memories/`) is strictly zero-read, zero-write; legacy blocks
//!   left there are never touched and the wizard instructs the user to clean them manually.
use crate::{
    v2::{
        adapter::transforms::marked,
        contract::{error::Code, redact::redact},
    },
    Result,
};
use serde::{Deserialize, Serialize};

/// Legacy `my-hub` identity block markers (core-model-v2 §4, B7 `discover.rs`).
pub const MY_HUB_START: &str = "<!-- my-hub:identity:start -->";
pub const MY_HUB_END: &str = "<!-- my-hub:identity:end -->";

/// Legacy `my-skills` rules block markers (core-model-v2 §4, B7 `discover.rs`).
pub const MY_SKILLS_START: &str = "<!-- my-skills:rules:start -->";
pub const MY_SKILLS_END: &str = "<!-- my-skills:rules:end -->";

/// Marker files previously dropped in skill directories by `my-hub` (core-model-v2 §4).
pub const MY_HUB_SKILL_MARKERS: [&str; 2] = [".my-hub-generated", ".my-hub-refs"];

/// Whether a legacy entry is manual-only, a controllable automatic job, or unverifiable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyEntryKind {
    /// Manual CLI command or UI button. Continuo cannot disable it programmatically.
    Manual,
    /// Controllable automatic writer (e.g. scheduled job) that can be paused, drained, and
    /// restored cleanly on rollback.
    ControllableAuto,
    /// Automatic writer whose stopped state cannot be verified; blocks takeover in preview.
    UnverifiableAuto,
}

/// Observed runtime state of a legacy entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyEntryState {
    /// Manual entry only; Continuo never claims to disable it.
    ManualOnly,
    /// Controllable automatic writer currently active/enabled.
    Active,
    /// Automatic writer currently executing a write; must finish before re-verify.
    Writing,
    /// Controllable automatic writer verified paused/stopped.
    Paused,
    /// Automatic writer state cannot be determined; blocks takeover in preview.
    Unknown,
}

/// One legacy tool entry reported in the takeover preview and recorded in the takeover backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyEntry {
    pub id: String,
    pub name: String,
    pub kind: LegacyEntryKind,
    pub state: LegacyEntryState,
    /// Step-by-step instructions shown in the wizard for how to stop using this entry.
    pub stop_instructions: String,
    /// Always `false` for `LegacyEntryKind::Manual`.
    pub disabled_by_continuo: bool,
    /// Explicit scope/safety note (old repos untouched, services not stopped).
    pub note: String,
}

impl LegacyEntry {
    /// Whether this entry blocks takeover because stoppage cannot be verified.
    pub fn blocks_takeover(&self) -> bool {
        self.kind == LegacyEntryKind::UnverifiableAuto
            || (self.kind != LegacyEntryKind::Manual && self.state == LegacyEntryState::Unknown)
    }

    /// Normalize a manual entry so Continuo never falsely claims it was disabled.
    pub fn sanitized(mut self) -> Self {
        if self.kind == LegacyEntryKind::Manual {
            self.disabled_by_continuo = false;
            self.state = LegacyEntryState::ManualOnly;
        }
        self.name = redact(&self.name);
        self.stop_instructions = redact(&self.stop_instructions);
        self.note = redact(&self.note);
        self
    }
}

/// The five documented manual legacy entries verified on Mini (`docs/plan-m1.md` C5).
pub fn default_manual_entries() -> Vec<LegacyEntry> {
    vec![
        LegacyEntry {
            id: "me-sync".into(),
            name: "me sync".into(),
            kind: LegacyEntryKind::Manual,
            state: LegacyEntryState::ManualOnly,
            stop_instructions:
                "停止在终端手动运行 `me sync`。Continuo 不修改旧仓，也不宣称已禁用该手动命令。"
                    .into(),
            disabled_by_continuo: false,
            note: "手动入口：若接管后再次运行导致旧标记写回，Continuo 会报警并暂停相关落点。"
                .into(),
        },
        LegacyEntry {
            id: "my-hub-sync-button".into(),
            name: "my-hub 同步按钮".into(),
            kind: LegacyEntryKind::Manual,
            state: LegacyEntryState::ManualOnly,
            stop_instructions:
                "停止点击 my-hub App 中的「同步」按钮（其后端会调用 `me sync`）。Continuo 不停止正在运行的 my-hub 服务。"
                    .into(),
            disabled_by_continuo: false,
            note: "手动入口：仅记录原状态，不修改旧仓、不停服务。".into(),
        },
        LegacyEntry {
            id: "link-skills".into(),
            name: "link-skills".into(),
            kind: LegacyEntryKind::Manual,
            state: LegacyEntryState::ManualOnly,
            stop_instructions:
                "停止手动运行 `link-skills`（含 `--force`）。技能软链和副本接管后由 Continuo 统一维护。"
                    .into(),
            disabled_by_continuo: false,
            note: "手动入口：旧仓库保持原样不修改。".into(),
        },
        LegacyEntry {
            id: "link-rules".into(),
            name: "link-rules".into(),
            kind: LegacyEntryKind::Manual,
            state: LegacyEntryState::ManualOnly,
            stop_instructions:
                "停止手动运行 `link-rules`（含 `--force`）。若旧工具曾在 Hermes `memories/USER.md` 留下旧块，请自行手动清理（Continuo 对 Hermes 自动记忆零读零写）。"
                    .into(),
            disabled_by_continuo: false,
            note: "手动入口：不读写 Hermes 自动记忆，不修改旧仓。".into(),
        },
        LegacyEntry {
            id: "sync-all".into(),
            name: "sync-all".into(),
            kind: LegacyEntryKind::Manual,
            state: LegacyEntryState::ManualOnly,
            stop_instructions:
                "停止运行 `sync-all`（它会强制执行 `link-skills --force` 与 `link-rules --force`，覆盖已接管的软链和规则块）。"
                    .into(),
            disabled_by_continuo: false,
            note: "手动入口：不修改旧仓、不停服务、不宣称已禁用手动命令。".into(),
        },
    ]
}

/// Host/environment controller for legacy entries.
///
/// The default [`ManualOnlyLegacy`] reports Mini's five documented manual entries and performs
/// no process or repository mutations. Tests and future hosts with controllable scheduled jobs
/// can implement this trait to simulate pause, drain (`wait_idle`), and verified rollback restore.
pub trait LegacyController {
    /// Read-only inspection of all legacy entries and their current states.
    fn inspect(&self) -> Result<Vec<LegacyEntry>>;

    /// Pause all controllable automatic entries. Manual entries stay `disabled_by_continuo: false`.
    /// Must never modify old repositories or stop user-facing services.
    fn pause_controllable(&self) -> Result<Vec<LegacyEntry>>;

    /// Wait until any in-flight legacy automatic write has finished. Returns `Err(Code::Blocked)`
    /// if stoppage cannot be verified.
    fn wait_idle(&self) -> Result<()>;

    /// Restore controllable automatic entries back to their recorded pre-takeover states.
    /// Called ONLY AFTER batch rollback/revert and full verification succeed.
    fn restore_controllable(&self, original: &[LegacyEntry]) -> Result<()>;
}

/// Default controller when only manual legacy entries exist (Mini baseline).
#[derive(Debug, Default, Clone, Copy)]
pub struct ManualOnlyLegacy;

impl LegacyController for ManualOnlyLegacy {
    fn inspect(&self) -> Result<Vec<LegacyEntry>> {
        Ok(default_manual_entries())
    }

    fn pause_controllable(&self) -> Result<Vec<LegacyEntry>> {
        Ok(default_manual_entries())
    }

    fn wait_idle(&self) -> Result<()> {
        Ok(())
    }

    fn restore_controllable(&self, _original: &[LegacyEntry]) -> Result<()> {
        Ok(())
    }
}

/// One legacy marker block found in a native instruction file before takeover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyBlock {
    pub tool: String,
    pub start_marker: String,
    pub end_marker: String,
    /// SHA-256 of the body that was inside the legacy block (never exposes raw text).
    pub body_sha256: String,
}

const LEGACY_PAIRS: [(&str, &str, &str); 2] = [
    ("my-hub", MY_HUB_START, MY_HUB_END),
    ("my-skills", MY_SKILLS_START, MY_SKILLS_END),
];

/// Find balanced legacy blocks in `text`. Unbalanced/duplicate legacy markers return `Code::Blocked`.
pub fn find_legacy_blocks(text: &str) -> Result<Vec<LegacyBlock>> {
    let mut found = Vec::new();
    for (tool, start, end) in LEGACY_PAIRS {
        if let Some(body) = marked::extract(text, start, end)? {
            found.push(LegacyBlock {
                tool: tool.into(),
                start_marker: start.into(),
                end_marker: end.into(),
                body_sha256: crate::v2::contract::sha256_hex(body.as_bytes()),
            });
        }
    }
    Ok(found)
}

/// Strip legacy `my-hub` / `my-skills` blocks and exact verbatim copies of imported `always`
/// note bodies from `outside_text` so takeover replaces imported text cleanly without duplicating
/// it outside `<!-- continuo:start/end -->` while preserving all unrelated user-authored text.
pub fn strip_legacy_and_imported(
    outside_text: &str,
    imported_always_bodies: &[&str],
) -> Result<(String, Vec<LegacyBlock>, usize)> {
    let blocks = find_legacy_blocks(outside_text)?;
    let mut cleaned = outside_text.to_owned();
    for (_, start, end) in LEGACY_PAIRS {
        if marked::extract(&cleaned, start, end)?.is_some() {
            cleaned = marked::splice(Some(&cleaned), start, end, None)?;
        }
    }
    // Check no stray legacy marker lines remain (e.g. an unknown `<!-- my-hub:other -->`).
    if !scan_legacy_markers(&cleaned).is_empty() {
        return Err(Code::Blocked.err(
            "the instruction file contains an unsupported or malformed legacy marker; resolve it by hand before takeover",
        ));
    }
    // Remove exact verbatim occurrences of imported resident note bodies outside the managed block
    // (m1-interfaces §6: prevent duplicate reading after takeover). Only exact body matches are
    // removed; any unrelated user text outside stays intact.
    let mut deduped = 0usize;
    for body in imported_always_bodies {
        let needle = body.trim();
        if needle.is_empty() {
            continue;
        }
        if let Some(next) = remove_exact_paragraph(&cleaned, needle) {
            cleaned = next;
            deduped += 1;
        }
    }
    // Trim purely empty whitespace left after removing legacy/imported blocks, without altering
    // non-empty user content.
    if cleaned.trim().is_empty() {
        cleaned.clear();
    }
    Ok((cleaned, blocks, deduped))
}

fn remove_exact_paragraph(text: &str, needle: &str) -> Option<String> {
    let idx = text.find(needle)?;
    let before_ok = idx == 0 || text[..idx].ends_with('\n');
    let end = idx + needle.len();
    let after_ok =
        end == text.len() || text[end..].starts_with('\n') || text[end..].starts_with("\r\n");
    if !before_ok || !after_ok {
        return None;
    }
    let mut tail_start = end;
    if text[tail_start..].starts_with("\r\n") {
        tail_start += 2;
    } else if text[tail_start..].starts_with('\n') {
        tail_start += 1;
    }
    let head = &text[..idx];
    let tail = &text[tail_start..];
    let mut out = String::with_capacity(head.len() + tail.len());
    out.push_str(head);
    if head.ends_with("\n\n") && tail.starts_with('\n') {
        out.push_str(&tail[1..]);
    } else {
        out.push_str(tail);
    }
    Some(out)
}

/// Detect any legacy marker lines (`my-hub` / `my-skills`) in a managed file (used both during
/// takeover cleanup verification and for post-takeover writeback detection).
pub fn scan_legacy_markers(text: &str) -> Vec<String> {
    let mut markers = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == MY_HUB_START
            || trimmed == MY_HUB_END
            || trimmed == MY_SKILLS_START
            || trimmed == MY_SKILLS_END
            || (trimmed.starts_with("<!-- my-hub:") && trimmed.ends_with("-->"))
            || (trimmed.starts_with("<!-- my-skills:") && trimmed.ends_with("-->"))
        {
            if !markers.iter().any(|m| m == trimmed) {
                markers.push(trimmed.to_owned());
            }
        }
    }
    markers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_manual_entries_cover_all_five_and_never_claim_disabled() {
        let entries = default_manual_entries();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "me sync",
                "my-hub 同步按钮",
                "link-skills",
                "link-rules",
                "sync-all"
            ]
        );
        for entry in &entries {
            assert_eq!(entry.kind, LegacyEntryKind::Manual);
            assert_eq!(entry.state, LegacyEntryState::ManualOnly);
            assert!(!entry.disabled_by_continuo);
            assert!(!entry.blocks_takeover());
            assert!(!entry.stop_instructions.is_empty());
        }
    }

    #[test]
    fn strip_legacy_and_imported_preserves_user_text_and_removes_duplicates() {
        let raw = "User intro.\n\n<!-- my-hub:identity:start -->\nOld identity\n<!-- my-hub:identity:end -->\n\n<!-- my-skills:rules:start -->\nOld rules\n<!-- my-skills:rules:end -->\n\n# Rules\nKeep short.\n\nUser footer.\n";
        let (cleaned, blocks, deduped) =
            strip_legacy_and_imported(raw, &["# Rules\nKeep short."]).unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(deduped, 1);
        assert!(cleaned.contains("User intro."));
        assert!(cleaned.contains("User footer."));
        assert!(!cleaned.contains("my-hub"));
        assert!(!cleaned.contains("my-skills"));
        assert!(!cleaned.contains("Keep short."));
        assert!(scan_legacy_markers(&cleaned).is_empty());
    }
}
