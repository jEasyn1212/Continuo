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
        adapter::transforms::{marked, structured, swap},
        contract::{error::Code, redact::redact, sha256_hex, NodeState, Ownership},
        diff::format_of,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, ops::Range, path::Path};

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

/// A text of a resident note, as the library has it now or had it before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub note: String,
    pub text: String,
    /// The library's present version of the note.
    pub current: bool,
}

/// The same text outside the managed block, in one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repeat {
    pub note: String,
    /// `None`: the note is encrypted in the library, its text is not shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub places: usize,
}

/// What a file has outside the managed block once a takeover has cleaned it.
#[derive(Debug, Default)]
pub struct Stripped {
    pub text: String,
    pub blocks: Vec<LegacyBlock>,
    /// Imported text that goes, everywhere it stood.
    pub removed: Vec<Repeat>,
    /// Earlier versions that are too short to say whose they are: they stay, and are named.
    pub left: Vec<Repeat>,
}

/// One line, or a few words: somebody may as well have written it themselves.
pub fn too_short(text: &str) -> bool {
    let text = text.trim();
    !text.contains('\n') || text.chars().count() < 40
}

/// Where `text` has `body` on lines of its own, with nothing else on them.
pub fn places(text: &str, body: &str) -> Vec<Range<usize>> {
    let body = body.trim();
    let mut found = Vec::new();
    let Some(first) = body.chars().next() else {
        return found;
    };
    let mut from = 0;
    while let Some(at) = text[from..].find(body) {
        let (start, end) = (from + at, from + at + body.len());
        let rest = &text[end..];
        let alone = (start == 0 || text[..start].ends_with('\n'))
            && (rest.is_empty() || rest.starts_with('\n') || rest.starts_with("\r\n"));
        if alone {
            found.push(start..end);
            from = end;
        } else {
            from = start + first.len_utf8();
        }
    }
    found
}

/// Strip legacy `my-hub` / `my-skills` blocks and every verbatim copy of an imported resident
/// note from `outside`, the text around `<!-- continuo:start/end -->`, so that no agent reads
/// it twice after a takeover (m1-interfaces §6). Only whole lines go, and an earlier version
/// that is [`too_short`] stays; everything else the person wrote is kept as it is.
pub fn strip_legacy_and_imported(outside: &str, imported: &[Imported]) -> Result<Stripped> {
    let blocks = find_legacy_blocks(outside)?;
    let mut text = outside.to_owned();
    for (_, start, end) in LEGACY_PAIRS {
        if marked::extract(&text, start, end)?.is_some() {
            text = marked::splice(Some(&text), start, end, None)?;
        }
    }
    // Check no stray legacy marker lines remain (e.g. an unknown `<!-- my-hub:other -->`).
    if !scan_legacy_markers(&text).is_empty() {
        return Err(Code::Blocked.err(
            "the instruction file contains an unsupported or malformed legacy marker; resolve it by hand before takeover",
        ));
    }
    // A version may be the beginning of a longer one.
    let mut imported: Vec<&Imported> = imported.iter().collect();
    imported.sort_by_key(|i| (Reverse(i.text.trim().len()), !i.current));
    let (short, whole): (Vec<_>, Vec<_>) = imported
        .into_iter()
        .partition(|i| !i.current && too_short(&i.text));
    let repeat = |i: &Imported, places: usize| Repeat {
        note: i.note.clone(),
        text: Some(i.text.trim().to_owned()),
        places,
    };
    let mut removed = Vec::new();
    for i in whole {
        let at = places(&text, &i.text);
        if !at.is_empty() {
            removed.push(repeat(i, at.len()));
        }
        for at in at.into_iter().rev() {
            cut(&mut text, at);
        }
    }
    let mut left: Vec<Repeat> = Vec::new();
    for i in short {
        let at = places(&text, &i.text).len();
        let told = |l: &Repeat| l.text.as_deref() == Some(i.text.trim());
        if at > 0 && !left.iter().any(told) {
            left.push(repeat(i, at));
        }
    }
    // Nothing but the space left between what went: no text of anybody.
    if text.trim().is_empty() {
        text.clear();
    }
    Ok(Stripped {
        text,
        blocks,
        removed,
        left,
    })
}

/// Take the lines at `at` out of `text`, and the empty line that would then follow another.
fn cut(text: &mut String, at: Range<usize>) {
    let mut end = at.end;
    for newline in ["\r\n", "\n"] {
        if text[end..].starts_with(newline) {
            end += newline.len();
            break;
        }
    }
    if text[..at.start].ends_with("\n\n") && text[end..].starts_with('\n') {
        end += 1;
    }
    text.replace_range(at.start..end, "");
}

/// The tool that leaves `marker` ([`super::WritebackAlert::marker`]), and what a person stops
/// doing so that it does not come back.
pub fn tool_of(marker: &str) -> (&'static str, &'static str) {
    if marker.starts_with("<!-- my-skills:") {
        ("link-rules", "不要再运行 link-rules 和 sync-all")
    } else if marker.starts_with(RELINKED) {
        ("link-skills", "不要再运行 link-skills 和 sync-all")
    } else {
        (
            "me sync",
            "不要再运行 me sync，也不要点 my-hub 里的「同步」",
        )
    }
}

/// Starts the marker of a link that leads where it did before the takeover.
pub const RELINKED: &str = "legacy-symlink-restored:";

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

/// `text`, which `node` at `path` holds, without what Continuo wrote there and nobody changed
/// since: marks in that came with a note, a skill or a connection. A part somebody changed stays
/// in, as an earlier tool may have been the one.
pub(super) fn beside_ours(owned: &Ownership, path: &Path, node: &NodeState, text: &str) -> String {
    if swap::intact(owned, path, node) {
        return String::new();
    }
    let mut rest = text.to_owned();
    for f in owned.get(path).into_iter().flatten() {
        if let (Some(at), Some(sha)) = (&f.locator, &f.sha256) {
            if let Ok(Some(without)) = cut_part(path, &rest, at, sha) {
                rest = without;
            }
        }
    }
    rest
}

/// `text` without the block or the key `at`, when that is as recorded.
fn cut_part(path: &Path, text: &str, at: &str, sha256: &str) -> Result<Option<String>> {
    if !at.starts_with('/') {
        let body = marked::extract(text, at, marked::END)?;
        let same = body.is_some_and(|body| sha256_hex(body.as_bytes()) == sha256);
        return same
            .then(|| marked::splice(Some(text), at, marked::END, None))
            .transpose();
    }
    let Some(format) = format_of(path) else {
        return Ok(None);
    };
    match structured::extract(format, text, at)? {
        Some(value) if structured::canonical_digest(&value)? == sha256 => {
            structured::apply(format, Some(text), at, None)
        }
        _ => Ok(None),
    }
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
        let stripped =
            strip_legacy_and_imported(raw, &[imported("# Rules\nKeep short.", true)]).unwrap();
        let cleaned = stripped.text;
        assert_eq!(stripped.blocks.len(), 2);
        assert_eq!(stripped.removed.len(), 1);
        assert!(cleaned.contains("User intro."));
        assert!(cleaned.contains("User footer."));
        assert!(!cleaned.contains("my-hub"));
        assert!(!cleaned.contains("my-skills"));
        assert!(!cleaned.contains("Keep short."));
        assert!(scan_legacy_markers(&cleaned).is_empty());
    }

    fn imported(text: &str, current: bool) -> Imported {
        Imported {
            note: "house".into(),
            text: text.into(),
            current,
        }
    }

    /// Every copy goes, also behind one in the middle of a line, which is not a copy.
    #[test]
    fn every_copy_on_lines_of_its_own_goes() {
        let old = "# Rules\nKeep every answer to the point, please.\n";
        let raw = "I quote # Rules\nKeep every answer to the point, please.\n\nMine.\n\n# Rules\nKeep every answer to the point, please.\n\nMine too.\r\n# Rules\nKeep every answer to the point, please.";
        let stripped = strip_legacy_and_imported(raw, &[imported(old, false)]).unwrap();
        assert_eq!(
            stripped.text,
            "I quote # Rules\nKeep every answer to the point, please.\n\nMine.\n\nMine too.\r\n"
        );
        let [gone] = &stripped.removed[..] else {
            panic!("{:?}", stripped.removed);
        };
        assert_eq!((gone.places, gone.text.as_deref()), (2, Some(old.trim())));
        assert!(stripped.left.is_empty());
    }

    /// A line the person may have written themselves stays, unless it is the note as it is now.
    #[test]
    fn a_short_earlier_version_stays_and_is_named() {
        let raw = "Mine.\nBe brief.\nMine too.\nBe brief.\n";
        for short in ["Be brief.", "Be brief.\nMine too."] {
            let stripped = strip_legacy_and_imported(raw, &[imported(short, false)]).unwrap();
            assert_eq!(stripped.text, raw);
            assert!(stripped.removed.is_empty());
            assert_eq!(stripped.left[0].places, raw.matches(short).count());
            let stripped = strip_legacy_and_imported(raw, &[imported(short, true)]).unwrap();
            assert!(!stripped.text.contains(short) && stripped.left.is_empty());
        }
        assert!(places("x Be brief.\nBe brief. x\n", "Be brief.").is_empty());
        assert!(places("anything", " \n").is_empty());
    }
}
