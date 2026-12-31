//! Three-agent takeover planner & read-only preview builder.
//!
//! Computes a complete, single-page takeover plan covering all landings across Claude Code,
//! Codex, and Hermes, including instructions, skills (own & verified third-party snapshots),
//! MCP connections, original link targets, legacy entries, ownership, and merge drivers.
//!
//! Pure read-only: `build_plan` NEVER writes to disk, NEVER mutates native files or Git,
//! NEVER touches Hermes `memories/`, and NEVER leaks raw secrets in any output.
use super::{
    legacy::{strip_legacy_and_imported, Imported, LegacyBlock, LegacyEntry, Repeat, Stripped},
    store::{load_state, root, BackedNode, DriverSnapshot, TakeoverState},
    verify::{is_link, read_node, snapshot_drivers},
    Takeover,
};
use crate::{
    format_v1,
    v2::{
        adapter::{
            host::{read_by, AdapterStatus, HostView},
            onlookers::{alters, effect, How, Seen, Told},
            planner::{self, PhysicalPaths, PlanConflict, TargetPlan},
            transforms::{self, marked, swap},
        },
        contract::{
            digest_json, is_id, node_sha256, redact::redact, view, Changeset, Code,
            ConfirmationBinding, Degradation, Effect, EffectKind, Effects, EntryKind, FieldRule,
            FileChange, FileOp, Fragment, Instance, MemoryView, NodeState, Ownership, PathScope,
            ReadOnlyView, ResolvedSkill, ResolvedTarget, ScopedView, SkillInstall, Tier, TxLock,
        },
        diff::Differ,
        drift::left,
        effective::{
            self, exec, held, standing::Standing, Bound, Change, Landing, Ledger, Record,
            RecordKind,
        },
        effects::{self as fx, EntryKey, Reason, Slot},
        import::batch as import_batch,
        secrets::{
            grants,
            sealed::{Confidential, Reach},
        },
        sync::{between, graded},
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Status of one landing as supplied by layout expansion (B2) or the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LandingReadiness {
    Ready,
    Disabled,
    PendingVariable { missing: Vec<String> },
    Blocked { reason: String },
}

/// One landing handed to takeover by the host (from B2 layout expansion + B1 composition).
#[derive(Debug, Clone)]
pub struct TakeoverLanding {
    pub instance: Instance,
    pub target: ResolvedTarget,
    pub readiness: LandingReadiness,
    /// Entries of the library left out of `target` because their head cannot be read, in words.
    /// What the agent has of them stays.
    pub unreadable: Vec<String>,
    /// Those of them this machine installed at an earlier commit: they are in `target`.
    pub kept: BTreeMap<(Slot, String), String>,
}

impl TakeoverLanding {
    pub fn ready(instance: Instance, target: ResolvedTarget) -> Self {
        Self {
            instance,
            target,
            readiness: LandingReadiness::Ready,
            unreadable: Vec::new(),
            kept: BTreeMap::new(),
        }
    }
}

/// Category of precondition failure that stops the entire takeover batch in preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    PendingTransaction,
    RevertIncomplete,
    UnreviewedWorktree,
    InvalidLibrary,
    IncompleteSnapshot,
    MissingRequiredResource,
    AdapterUnavailable,
    AdapterReadOnly,
    /// The agent did not say its version this time; previewing again is all it takes.
    AgentSilent,
    RenderFailed,
    BlockedPlan,
    UnknownEffect,
    PlannerConflict,
    HandEdit,
    /// A link with the name of a skill or note of the library that could not be checked, or
    /// that leads to something else. It may be named in `replace_links`.
    UnverifiedLink,
    LegacyWriterUnverified,
    MergeDriverMismatch,
    AutoMemoryForbidden,
}

/// Why nobody can say that a link leads to what the library has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkBehind {
    /// Nobody let Continuo read there, or there is nothing to read.
    Unread,
    /// It was read, and it is something else.
    Different,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocker {
    pub kind: BlockerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Where the link at `path` points, as it is written: what it leads to was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PathBuf>,
    /// Only with `link`: whether what it leads to was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<LinkBehind>,
    /// The agent this is about, where the person may leave it out of this takeover instead
    /// ([`super::Hooks::skip`]): its program is gone, says no version Continuo can write for,
    /// or does not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub may_skip: Option<String>,
    pub detail: String,
}

/// Why a takeover has no landing for a required agent ([`super::Hooks::without`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Without {
    /// It is not on this machine. `targets`: the landings the layout has for it. `away`: their
    /// directories that are not there, as shown to the person; it may have been there before.
    NotInstalled {
        targets: Vec<String>,
        away: Vec<String>,
    },
    /// It is, or nobody can tell: the takeover waits until this is dealt with.
    Blocked {
        target: Option<String>,
        detail: String,
        /// The landings the layout has for it, where only its configuration is left here and
        /// the person may choose to pass it over.
        leftover: Option<Vec<String>>,
    },
}

/// A required agent this takeover passes over: it is not on this machine, or the person chose
/// to go on without it. Once it is there and works, a further takeover includes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub agent: String,
    /// The landings the layout has for it; without one it has to be added to the layout too.
    pub targets: Vec<String>,
    /// The person chose it for this takeover; nothing of the agent is written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chosen: bool,
    pub detail: String,
}

impl Skipped {
    fn chosen(agent: &str, targets: Vec<String>, why: &str) -> Self {
        let next = match targets.is_empty() {
            true => "以后能用了，先在 Agent 页选「接上新装的 agent」，接进这套配置后再换过去",
            false => "以后能用了，再交给 Continuo",
        };
        Self {
            agent: agent.to_owned(),
            detail: format!(
                "按你的选择这次先跳过 {}（{why}）：它的文件一个字不动，知识库也不写它；{next}",
                agent_name(agent)
            ),
            targets,
            chosen: true,
        }
    }
}

/// The name people know a built-in agent by.
pub(crate) fn agent_name(agent: &str) -> String {
    match crate::v2::adapter::builtin_manifest(agent) {
        Ok(manifest) => manifest.info.name,
        Err(_) => agent.to_owned(),
    }
}

/// Native capability that has not been verified against live external agent binaries
/// (must be listed separately; never claimed taken over from simulation alone).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnverifiedCapability {
    pub agent: String,
    pub capability: String,
    pub reason: String,
}

/// One landing summarized on the single-page preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetPreview {
    pub id: String,
    pub agent: String,
    pub home: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    pub install: SkillInstall,
    pub readiness: LandingReadiness,
    pub always_notes: Vec<String>,
    pub on_demand_notes: Vec<String>,
    pub skills: Vec<String>,
    pub vendor_skills: Vec<String>,
    pub mcp: Vec<String>,
    pub degradations: Vec<Degradation>,
}

/// One managed file/symlink/dir in the takeover batch (digests only, never raw bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcePreview {
    pub path: PathBuf,
    pub targets: Vec<String>,
    pub before_sha256: Option<String>,
    pub after_sha256: Option<String>,
    pub before_mode: Option<u32>,
    pub after_mode: Option<u32>,
    pub legacy_blocks_replaced: Vec<LegacyBlock>,
    pub imported_duplicates_removed: usize,
    /// The texts these were, and in how many places each stood.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_duplicates: Vec<Repeat>,
    pub fragments: Vec<Fragment>,
    /// Screened diff (`v2::diff`): a structured file lists the keys that change; `None` for a
    /// link, a directory and binary content.
    #[serde(default)]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

/// One existing or newly managed symlink recorded in the preview with its original target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPreview {
    pub path: PathBuf,
    pub targets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_target: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_target: Option<PathBuf>,
}

/// One ownership transition previewed for a managed physical path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnershipPreview {
    pub path: PathBuf,
    pub before: Vec<Fragment>,
    pub after: Vec<Fragment>,
}

/// Complete single-page preview of taking over all the agents of this machine together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverPreview {
    /// True ONLY when every precondition passed and the entire batch can execute atomically.
    pub ready: bool,
    pub blockers: Vec<Blocker>,
    pub layout: String,
    pub commit: String,
    /// `ConfirmationBinding::digest()` when `ready` is true; empty when blocked.
    pub plan: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<ConfirmationBinding>,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub targets: Vec<TargetPreview>,
    /// Required agents that are not on this machine, or that the person passes over.
    #[serde(default)]
    pub skipped: Vec<Skipped>,
    pub resources: Vec<ResourcePreview>,
    pub links: Vec<LinkPreview>,
    /// Links of `replace_links` that go although nobody could check them.
    #[serde(default)]
    pub replaced_links: Vec<LinkPreview>,
    /// Links that stay: only the folder or file they lead to has a name of the library.
    #[serde(default)]
    pub kept_links: Vec<LinkPreview>,
    pub ownership: Vec<OwnershipPreview>,
    pub legacy_entries: Vec<LegacyEntry>,
    pub drivers: Vec<DriverSnapshot>,
    pub manual_steps: Vec<String>,
    pub reload_required: Vec<String>,
    pub unverified_native_capabilities: Vec<UnverifiedCapability>,
    /// Where the permanent backup of every batch is kept.
    #[serde(default)]
    pub backup_root: PathBuf,
}

impl TakeoverPreview {
    /// `what`, and each blocker in the words of the person.
    pub(in crate::v2) fn refused(&self, what: &str) -> crate::Error {
        let why: Vec<&str> = self.blockers.iter().map(|b| b.detail.as_str()).collect();
        Code::Blocked
            .err(format!("{what}：{}", why.join("；")))
            .details(serde_json::json!({ "blockers": self.blockers }))
    }
}

/// Internal computed plan ready for execution under `TxLock`. Never serialized or debug-dumped
/// with raw bytes.
pub(super) struct Computed {
    pub preview: TakeoverPreview,
    pub repo_id: String,
    pub worktree_before: Option<String>,
    pub ledger_before_node: Option<NodeState>,
    pub next_ledger: Option<Ledger>,
    pub native_changeset: Changeset,
    pub held_copy_changes: Vec<FileChange>,
    pub backed_nodes: Vec<BackedNode>,
    pub original_links: BTreeMap<PathBuf, PathBuf>,
    pub ownership_before: Ownership,
    pub drivers: Vec<DriverSnapshot>,
    /// Secrets to put into the files once it is confirmed.
    pub due: Option<grants::Due>,
}

pub(super) fn blocker(
    kind: BlockerKind,
    target: Option<&str>,
    path: Option<PathBuf>,
    detail: impl Into<String>,
) -> Blocker {
    Blocker {
        kind,
        target: target.map(str::to_owned),
        path,
        link: None,
        behind: None,
        may_skip: None,
        detail: redact(&detail.into()),
    }
}

fn is_auto_memory_path(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str().to_str().is_some_and(|s| {
            s.eq_ignore_ascii_case("memories") || s.eq_ignore_ascii_case("memories_1.sqlite")
        })
    })
}

fn read_incomplete_readonly(
    paths: &crate::v2::contract::LocalPaths,
    guard: &crate::v2::contract::PathGuard,
    repo_id: &str,
) -> Result<BTreeSet<String>> {
    let root = paths.config_dir();
    let parsed = uuid::Uuid::parse_str(repo_id)
        .map_err(|_| Code::InvalidFormat.err("invalid repo_id in continuo.toml"))?;
    let name = format!("import-incomplete-{parsed}.json");
    let path = root.join(&name);
    guard.verify(&path)?;
    if !root.exists() {
        return Ok(BTreeSet::new());
    }
    let view = ScopedView::new(&[PathScope::new(root).file(name)])?;
    match transforms::current_node(&view, &path)? {
        None => Ok(BTreeSet::new()),
        Some(NodeState::File {
            content,
            mode: 0o600,
        }) => {
            let ids: BTreeSet<String> = serde_json::from_slice(&content)
                .map_err(|_| Code::Blocked.err("incomplete import record is unreadable"))?;
            if ids.iter().all(|id| is_id(id)) {
                Ok(ids)
            } else {
                Err(Code::Blocked.err("incomplete import record contains invalid ID"))
            }
        }
        _ => Err(Code::Blocked.err("incomplete import record has unexpected file type or mode")),
    }
}

fn redact_effects(effects: &Effects) -> Effects {
    Effects(
        effects
            .0
            .iter()
            .map(|e| Effect {
                kind: e.kind,
                path: e.path.as_deref().map(redact),
                entry: e.entry.as_deref().map(redact),
                detail: redact(&e.detail),
            })
            .collect(),
    )
}

fn default_unverified_capabilities(landings: &[TakeoverLanding]) -> Vec<UnverifiedCapability> {
    let mut out = Vec::new();
    let agents: BTreeSet<&str> = landings.iter().map(|l| l.instance.agent.as_str()).collect();
    if agents.contains("claude-code") {
        out.push(UnverifiedCapability {
            agent: "claude-code".into(),
            capability: "live-session-reload-and-custom-root-claude-json".into(),
            reason: "还没在运行中的 Claude Code 会话里实测热重载，也没验证自定义 CLAUDE_CONFIG_DIR 时 .claude.json 的行为。交接后请重启会话验证。".into(),
        });
    }
    if agents.contains("codex") {
        out.push(UnverifiedCapability {
            agent: "codex".into(),
            capability: "live-codex-version-and-shared-skills-runtime".into(),
            reason: "真实 Codex 进程加载 ~/.agents/skills 与 profile 配置需在目标机器手工复核。"
                .into(),
        });
    }
    if agents.contains("hermes") {
        out.push(UnverifiedCapability {
            agent: "hermes".into(),
            capability: "hermes-skills-external-dirs-and-live-profile-reload".into(),
            reason: "Hermes 自动记忆零读零写；若使用 skills.external_dirs 或运行中 profile，未在实机进程中验证热重载。".into(),
        });
    }
    out.push(UnverifiedCapability {
        agent: "legacy-tools".into(),
        capability: "manual-command-disabling".into(),
        reason: "me sync、my-hub 同步按钮、link-skills、link-rules、sync-all 为手动入口，Continuo 无法代为禁用，仅在写回时报警并暂停受影响配置。".into(),
    });
    out
}

impl Takeover<'_> {
    /// Compute the complete takeover plan.
    ///
    /// When `lock` is `None`, runs in strict read-only preview mode (ZERO disk writes).
    /// When `lock` is `Some`, uses `import::batch::incomplete(lock, repo_id)` and accepts
    /// `pre_pause_legacy` (captured before `pause_controllable`) for binding comparison.
    pub(super) fn compute(
        &self,
        lock: Option<&TxLock>,
        pre_pause_legacy: Option<&[LegacyEntry]>,
        active_batch_id: Option<&str>,
    ) -> Result<Computed> {
        let mut blockers: Vec<Blocker> = Vec::new();
        let state: TakeoverState = load_state(self.paths)?;

        if let Some(inc) = &state.revert_incomplete {
            blockers.push(blocker(
                BlockerKind::RevertIncomplete,
                None,
                inc.paths.first().cloned(),
                format!(
                    "上一次退回未完成（{}），两边自动写入均保持暂停，请先用 local.takeover_revert 完成退回",
                    inc.batch_id
                ),
            ));
        }
        let foreign_pending = state
            .pending
            .as_ref()
            .is_some_and(|j| Some(j.batch_id.as_str()) != active_batch_id);
        if foreign_pending || self.writer.switch_pending()?.is_some() {
            blockers.push(blocker(
                BlockerKind::PendingTransaction,
                None,
                None,
                "上一次交接或切换还没完成，请先恢复",
            ));
        }

        let legacy_entries: Vec<LegacyEntry> = match pre_pause_legacy {
            Some(list) => list.iter().cloned().map(LegacyEntry::sanitized).collect(),
            None => self
                .hooks
                .legacy()
                .inspect()?
                .into_iter()
                .map(LegacyEntry::sanitized)
                .collect(),
        };
        for entry in &legacy_entries {
            if entry.blocks_takeover() {
                blockers.push(blocker(
                    BlockerKind::LegacyWriterUnverified,
                    None,
                    None,
                    format!(
                        "无法核实旧自动写入入口「{}」已停止，整体停在预览",
                        entry.name
                    ),
                ));
            }
        }

        let commit = self.hooks.commit()?;
        let layout = self.hooks.layout()?;
        let head = self.staging.head()?;
        if head.as_deref() != Some(commit.as_str()) {
            blockers.push(blocker(
                BlockerKind::UnreviewedWorktree,
                None,
                None,
                "要交接的提交和最近审核的提交不一致，不能交给 Continuo",
            ));
        }

        // Verify continuo.toml in the reviewed commit.
        let repo_id = match self.staging.show(&commit, "continuo.toml")? {
            Some(bytes) => match std::str::from_utf8(&bytes)
                .ok()
                .and_then(|s| format_v1::parse_header(s).ok())
            {
                Some(h) => h.repo_id,
                None => {
                    blockers.push(blocker(
                        BlockerKind::InvalidLibrary,
                        None,
                        None,
                        "审核提交中的 continuo.toml 不合格式 v1",
                    ));
                    String::new()
                }
            },
            None => {
                blockers.push(blocker(
                    BlockerKind::InvalidLibrary,
                    None,
                    None,
                    "审核提交缺少 continuo.toml",
                ));
                String::new()
            }
        };

        // Check active worktree for unreviewed edits or conflicts.
        let worktree_before = self.staging.worktree_head(self.worktree)?;
        if let Some(wt_head) = &worktree_before {
            let wt_files = self.staging.files(wt_head)?;
            let paths_list: Vec<String> = wt_files.keys().cloned().collect();
            let unreviewed = self
                .staging
                .unreviewed(self.worktree, wt_head, &paths_list)?;
            if !unreviewed.is_empty() {
                blockers.push(blocker(
                    BlockerKind::UnreviewedWorktree,
                    None,
                    None,
                    format!(
                        "库里有 {} 处改动还没审核，请先审核并提交，再换过去",
                        unreviewed.len()
                    ),
                ));
            }
            let conflicts = self.staging.conflicts(self.worktree, &paths_list)?;
            if !conflicts.is_empty() {
                blockers.push(blocker(
                    BlockerKind::UnreviewedWorktree,
                    None,
                    None,
                    format!(
                        "库里还有 {} 处文件没跟踪或有冲突，不能交接",
                        conflicts.len()
                    ),
                ));
            }
            // If worktree is already at `commit` and clean, run full format_v1::validate_found
            // (which runs B9's vendor::Verifier over all vendor locks, snapshots, and chunks).
            if wt_head == &commit && unreviewed.is_empty() && conflicts.is_empty() {
                if let Err(err) = format_v1::validate_found(self.worktree, None) {
                    blockers.push(blocker(
                        BlockerKind::InvalidLibrary,
                        None,
                        None,
                        format!("格式 v1 或别人写的技能副本没有通过检查：{}", err.message),
                    ));
                }
            }
        }

        // Check B7 incomplete vendor imports.
        if !repo_id.is_empty() {
            let incomplete = match lock {
                Some(l) => import_batch::incomplete(l, &repo_id),
                None => read_incomplete_readonly(self.paths, self.guard, &repo_id),
            };
            match incomplete {
                Ok(ids) if !ids.is_empty() => {
                    let list: Vec<String> = ids.into_iter().collect();
                    blockers.push(blocker(
                        BlockerKind::IncompleteSnapshot,
                        None,
                        None,
                        format!(
                            "别人写的技能还没收完（{}），不能只保留来源。这批先停在预览",
                            list.join(", ")
                        ),
                    ));
                }
                Ok(_) => {}
                Err(err) => {
                    blockers.push(blocker(
                        BlockerKind::IncompleteSnapshot,
                        None,
                        None,
                        format!("无法核对上次没收完的内容：{}", err.message),
                    ));
                }
            }
        }

        let mut landings = self.hooks.landings(&commit)?;
        let required_agents = self.hooks.required_agents();
        let chosen = self.hooks.skip();
        let mut skipped = Vec::new();
        // Landings the person passes over. Only what stops the takeover for a reason of its own
        // can be: an agent that works again since is part of it, and that is another plan.
        let mut passed: Vec<TakeoverLanding> = Vec::new();
        for agent in &chosen {
            let mut own = landings.iter().filter(|l| l.instance.agent == *agent);
            let Some(stop) = own.find_map(|l| self.host.stopped(&l.instance)) else {
                continue;
            };
            let from = passed.len();
            passed.extend(landings.extract_if(.., |l| l.instance.agent == *agent));
            let targets = passed[from..].iter().map(|l| l.target.id.clone()).collect();
            skipped.push(Skipped::chosen(agent, targets, &stop.what));
        }
        for agent in &required_agents {
            // A landing that is not ready names its own reason below.
            if landings.iter().any(|l| l.instance.agent == *agent)
                || skipped.iter().any(|s| s.agent == *agent)
            {
                continue;
            }
            match self.hooks.without(agent)? {
                Without::NotInstalled { targets, away } => {
                    let name = agent_name(agent);
                    let detail = if !away.is_empty() {
                        format!(
                            "{name} 的目录 {} 现在不在，这次不交接它。移走了的，放回来再交接。还没用过的，等它在这台电脑上能用以后再交接",
                            away.join("、")
                        )
                    } else if targets.is_empty() {
                        format!("没找到 {name}，这次跳过。以后能用了，先在 Agent 页选「接上新装的 agent」，接进这套配置后再交接")
                    } else {
                        format!("没找到 {name}，这次跳过。等它在这台电脑上能用以后再交接")
                    };
                    skipped.push(Skipped {
                        agent: agent.clone(),
                        targets,
                        chosen: false,
                        detail,
                    });
                }
                Without::Blocked {
                    leftover: Some(targets),
                    ..
                } if chosen.contains(agent) => {
                    skipped.push(Skipped::chosen(agent, targets, "找不到它的程序"));
                }
                Without::Blocked {
                    target,
                    detail,
                    leftover,
                } => blockers.push(Blocker {
                    may_skip: leftover.map(|_| agent.clone()),
                    ..blocker(
                        BlockerKind::MissingRequiredResource,
                        target.as_deref(),
                        None,
                        detail,
                    )
                }),
            }
        }
        if landings.is_empty() {
            blockers.push(blocker(
                BlockerKind::MissingRequiredResource,
                None,
                None,
                "没有可以交给 Continuo 的配置",
            ));
        }

        let mut target_previews = Vec::with_capacity(landings.len());
        let mut all_degradations: Vec<Degradation> = Vec::new();
        let mut all_manual_steps: Vec<String> = Vec::new();
        let mut reload_required: Vec<String> = Vec::new();
        let mut target_plans: Vec<TargetPlan> = Vec::new();
        let mut write_scopes: Vec<PathScope> = Vec::new();
        let mut field_rules: Vec<FieldRule> = Vec::new();
        let mut mem_sources = MemoryView::new();
        let mut held_copy_changes: BTreeMap<PathBuf, FileChange> = BTreeMap::new();
        let mut always_by_path: BTreeMap<PathBuf, BTreeMap<String, String>> = BTreeMap::new();
        let mut symlink_marked_ops: Vec<(
            String,
            PathBuf,
            FileOp,
            Vec<crate::v2::contract::FragmentSource>,
            PathBuf,
        )> = Vec::new();
        let mut adapter_effects = Effects::none();
        let mut logical_landings: BTreeMap<String, Landing> = BTreeMap::new();
        let mut resolved_skills_index: BTreeMap<String, ResolvedSkill> = BTreeMap::new();

        let commit_files = self.staging.approved_entries(&commit)?;
        // Several landings of one agent install the same copy: it is read once.
        let mut copies: BTreeSet<PathBuf> = BTreeSet::new();

        // The commit an entry is taken from.
        let from = |slot, id: &str| {
            let key = (slot, id.to_owned());
            let kept = landings.iter().find_map(|l| l.kept.get(&key));
            kept.unwrap_or(&commit)
        };
        let commit_of = |id: &str| from(Slot::Skill, id);

        // First collect all skills across landings so `${skill_dir:ID}` can resolve them.
        for l in &landings {
            for s in &l.target.skills {
                resolved_skills_index
                    .entry(s.id.clone())
                    .or_insert_with(|| s.clone());
            }
        }

        // Verify merge drivers and monitored driver files (e.g. fake task repo merge driver).
        let configured_drivers = self.hooks.drivers()?;
        let driver_checks = self.hooks.driver_checks()?;
        let mut driver_snapshots = Vec::new();
        let driver_res = snapshot_drivers(
            self.guard,
            &configured_drivers,
            &driver_checks,
            |skill_id| {
                let skill = resolved_skills_index.get(skill_id).ok_or_else(|| {
                    Code::Blocked.err("merge driver references a skill not present in commit")
                })?;
                let from = commit_of(skill_id);
                let copy = held::skill(self.paths, self.staging, from, skill)?;
                for c in copy.changes {
                    held_copy_changes.insert(c.path.clone(), c);
                }
                Ok(copy.path)
            },
        );
        match driver_res {
            Ok(snaps) => driver_snapshots = snaps,
            Err(err) => {
                blockers.push(blocker(
                    BlockerKind::MergeDriverMismatch,
                    None,
                    None,
                    format!("merge driver 核验失败：{}", err.message),
                ));
            }
        }

        let real_owned = self.writer.ownership()?;
        let mut resolver = PhysicalPaths::from_fs();

        // Validate and render every landing.
        for landing in &landings {
            let tid = landing.target.id.clone();
            let vendor_skills: Vec<String> = landing
                .target
                .skills
                .iter()
                .filter(|s| s.root.starts_with("vendor/"))
                .map(|s| s.id.clone())
                .collect();
            let mut preview_entry = TargetPreview {
                id: tid.clone(),
                agent: landing.instance.agent.clone(),
                home: landing.instance.home.clone(),
                native_profile: landing.instance.native_profile.clone(),
                persona: landing.target.persona.clone(),
                install: landing.target.install,
                readiness: landing.readiness.clone(),
                always_notes: landing.target.always.iter().map(|n| n.id.clone()).collect(),
                on_demand_notes: landing
                    .target
                    .on_demand
                    .iter()
                    .map(|n| n.id.clone())
                    .collect(),
                skills: landing.target.skills.iter().map(|s| s.id.clone()).collect(),
                vendor_skills: vendor_skills.clone(),
                mcp: landing.target.mcp.iter().map(|m| m.id.clone()).collect(),
                degradations: Vec::new(),
            };

            match &landing.readiness {
                LandingReadiness::Ready => {}
                LandingReadiness::Disabled => {
                    blockers.push(blocker(
                        BlockerKind::MissingRequiredResource,
                        Some(&tid),
                        None,
                        format!("配置 `{tid}` 已在这台电脑上停用，不能整批交接"),
                    ));
                    target_previews.push(preview_entry);
                    continue;
                }
                LandingReadiness::PendingVariable { missing } => {
                    blockers.push(blocker(
                        BlockerKind::MissingRequiredResource,
                        Some(&tid),
                        None,
                        format!("配置 `{tid}` 还没填这些文件夹：{}", missing.join(", ")),
                    ));
                    target_previews.push(preview_entry);
                    continue;
                }
                LandingReadiness::Blocked { reason } => {
                    blockers.push(blocker(
                        BlockerKind::MissingRequiredResource,
                        Some(&tid),
                        None,
                        format!("配置 `{tid}` 无法交接：{reason}"),
                    ));
                    target_previews.push(preview_entry);
                    continue;
                }
            }

            if let Err(err) = self.guard.verify(&landing.instance.home) {
                blockers.push(blocker(
                    BlockerKind::MissingRequiredResource,
                    Some(&tid),
                    Some(landing.instance.home.clone()),
                    format!("配置目录检查没通过：{}", err.message),
                ));
                target_previews.push(preview_entry);
                continue;
            }
            if is_auto_memory_path(&landing.instance.home) {
                blockers.push(blocker(
                    BlockerKind::AutoMemoryForbidden,
                    Some(&tid),
                    Some(landing.instance.home.clone()),
                    "不能把自动记忆目录交给 Continuo 管理",
                ));
                target_previews.push(preview_entry);
                continue;
            }

            // Verify adapter availability and non-read-only version.
            match self.host.resolve(&landing.instance.agent) {
                AdapterStatus::Available(_) => {}
                AdapterStatus::Missing { reason, .. } => {
                    blockers.push(blocker(
                        BlockerKind::AdapterUnavailable,
                        Some(&tid),
                        None,
                        reason,
                    ));
                    target_previews.push(preview_entry);
                    continue;
                }
            }
            if let Some(stopped) = self.host.stopped(&landing.instance) {
                let (kind, then) = match stopped.reason {
                    Reason::NoAnswer | Reason::Asking => (BlockerKind::AgentSilent, ""),
                    _ => (BlockerKind::AdapterReadOnly, "改好以后重新预览。"),
                };
                let (what, next) = (stopped.what, stopped.next);
                let detail = format!("{what}，整批停在预览。{next}{then}");
                blockers.push(Blocker {
                    may_skip: Some(stopped.agent),
                    ..blocker(kind, Some(&tid), None, detail)
                });
                target_previews.push(preview_entry);
                continue;
            }

            let prepared_instance = self.host.prepare_instance(&landing.instance);

            // Verify every third-party skill keeps BOTH lock.toml AND verified snapshot in `commit`
            // (never downgrade to source-only).
            let mut rendered_target = landing.target.clone();
            let mut logical_target = landing.target.clone();
            let mut target_commits = BTreeMap::new();
            let mut target_bound: BTreeMap<String, Vec<Bound>> = BTreeMap::new();

            for n in &logical_target.always {
                let at = from(Slot::Always, &n.id).clone();
                target_commits.insert(effective::slot_key(Slot::Always, &n.id), at);
            }
            for n in &logical_target.on_demand {
                let at = from(Slot::OnDemand, &n.id).clone();
                target_commits.insert(effective::slot_key(Slot::OnDemand, &n.id), at);
            }
            for s in &logical_target.skills {
                target_commits.insert(
                    effective::slot_key(Slot::Skill, &s.id),
                    commit_of(&s.id).clone(),
                );
            }
            all_manual_steps.extend(landing.unreadable.iter().cloned());
            for m in &logical_target.mcp {
                target_commits.insert(effective::slot_key(Slot::Mcp, &m.id), commit.clone());
            }

            let mut skill_ok = true;
            for (r_skill, l_skill) in rendered_target
                .skills
                .iter_mut()
                .zip(logical_target.skills.iter_mut())
            {
                let kept = landing
                    .kept
                    .contains_key(&(Slot::Skill, r_skill.id.clone()));
                if r_skill.root.starts_with("vendor/") && !kept {
                    let lock_path = format!("vendor/{}/lock.toml", r_skill.id);
                    if !commit_files.contains_key(&lock_path) {
                        blockers.push(blocker(
                            BlockerKind::IncompleteSnapshot,
                            Some(&tid),
                            None,
                            format!(
                                "别人写的技能 `{}` 缺少锁定来源的文件 `{lock_path}`",
                                r_skill.id
                            ),
                        ));
                        skill_ok = false;
                        continue;
                    }
                    if r_skill.files.is_empty() {
                        blockers.push(blocker(
                            BlockerKind::IncompleteSnapshot,
                            Some(&tid),
                            None,
                            format!("别人写的技能 `{}` 缺少完整副本，不能只保留来源", r_skill.id),
                        ));
                        skill_ok = false;
                        continue;
                    }
                    // Verify every declared file exists in the commit with matching digest.
                    for sf in &r_skill.files {
                        let repo_path =
                            format!("{}/{}", r_skill.root.trim_end_matches('/'), sf.path);
                        match commit_files.get(&repo_path) {
                            Some(entry) if entry.sha256 == sf.sha256 => {}
                            _ => {
                                blockers.push(blocker(
                                    BlockerKind::IncompleteSnapshot,
                                    Some(&tid),
                                    None,
                                    format!(
                                        "别人写的技能 `{}` 的副本里缺少 `{}`，或文件摘要不符",
                                        r_skill.id, sf.path
                                    ),
                                ));
                                skill_ok = false;
                            }
                        }
                    }
                }
                if !skill_ok {
                    continue;
                }
                if r_skill.install == SkillInstall::Copy || kept {
                    // Populate MemoryView with verified files from `commit` so pure read-only
                    // preview can expand Copy skills without writing to disk!
                    let dir = held::skill_dir(self.paths, &r_skill.id, &r_skill.files)?;
                    if copies.contains(&dir) {
                        r_skill.source = dir.clone();
                        l_skill.source = dir;
                        continue;
                    }
                    let from = commit_of(&r_skill.id);
                    match held::skill(self.paths, self.staging, from, r_skill) {
                        Ok(copy) => {
                            copies.insert(dir);
                            for c in &copy.changes {
                                held_copy_changes.insert(c.path.clone(), c.clone());
                            }
                            let repo_paths = held::skill_repo_paths(r_skill);
                            let mut texts = self.staging.clear_all(from, &repo_paths)?;
                            for (f, repo_path) in r_skill.files.iter().zip(&repo_paths) {
                                if let Some(bytes) = texts.remove(repo_path) {
                                    let mode = if f.executable { 0o755 } else { 0o644 };
                                    mem_sources =
                                        mem_sources.file_mode(copy.path.join(&f.path), bytes, mode);
                                }
                            }
                            r_skill.source = copy.path.clone();
                            l_skill.source = copy.path;
                        }
                        Err(err) => {
                            blockers.push(blocker(
                                BlockerKind::IncompleteSnapshot,
                                Some(&tid),
                                None,
                                format!("技能 `{}` 副本校验失败：{}", r_skill.id, err.message),
                            ));
                            skill_ok = false;
                        }
                    }
                } else {
                    // Symlink install points to `<worktree>/<skill.root>`.
                    let expected_source = self.worktree.join(&r_skill.root);
                    r_skill.source = expected_source.clone();
                    l_skill.source = expected_source;
                }
            }
            // The text of an encrypted on-demand note exists on disk only as a private held copy,
            // and so does an older version that stays.
            for (r_note, l_note) in rendered_target
                .on_demand
                .iter_mut()
                .zip(logical_target.on_demand.iter_mut())
                .filter(|(n, _)| {
                    n.path.starts_with(held::root(self.paths))
                        || landing.kept.contains_key(&(Slot::OnDemand, n.id.clone()))
                })
            {
                let at = from(Slot::OnDemand, &r_note.id);
                match held::note(self.paths, self.staging, at, r_note) {
                    Ok(copy) => {
                        for c in copy.changes {
                            held_copy_changes.insert(c.path.clone(), c);
                        }
                        r_note.path = copy.path.clone();
                        l_note.path = copy.path;
                    }
                    Err(err) => {
                        blockers.push(blocker(
                            BlockerKind::IncompleteSnapshot,
                            Some(&tid),
                            None,
                            format!("文字 `{}` 副本校验失败：{}", r_note.id, err.message),
                        ));
                        skill_ok = false;
                    }
                }
            }
            if !skill_ok {
                target_previews.push(preview_entry);
                continue;
            }

            // Expand `${skill_dir:ID}` in MCP commands to verified held copies (C4 exec reuse).
            for mcp in &mut rendered_target.mcp {
                let ids = fx::skill_dir_ids(&mcp.fields);
                let mut bound_list = Vec::new();
                for sid in ids {
                    let Some(skill) = resolved_skills_index.get(&sid) else {
                        blockers.push(blocker(
                            BlockerKind::MissingRequiredResource,
                            Some(&tid),
                            None,
                            format!("MCP `{}` 引用的技能 `${{skill_dir:{sid}}}` 不存在", mcp.id),
                        ));
                        continue;
                    };
                    bound_list.push(Bound {
                        skill: skill.clone(),
                        commit: commit_of(&sid).clone(),
                    });
                }
                if !bound_list.is_empty() {
                    let mut expand_err = None;
                    let _ = exec::expand(&mut mcp.fields, &mut |sid| {
                        let b = bound_list
                            .iter()
                            .find(|b| b.skill.id == sid)
                            .ok_or_else(|| Code::Blocked.err("unbound skill_dir"))?;
                        let copy = held::skill(self.paths, self.staging, &b.commit, &b.skill)?;
                        for c in copy.changes {
                            held_copy_changes.insert(c.path.clone(), c);
                        }
                        Ok(copy.path)
                    })
                    .map_err(|e| expand_err = Some(e));
                    if let Some(err) = expand_err {
                        blockers.push(blocker(
                            BlockerKind::RenderFailed,
                            Some(&tid),
                            None,
                            format!("展开 MCP `{}` 技能副本失败：{}", mcp.id, err.message),
                        ));
                    } else {
                        target_bound.insert(mcp.id.clone(), bound_list);
                    }
                }
            }

            // Render via AdapterHost (enforces field filtering, secret handle substitution,
            // extension validation, and raw-credential refusal!).
            let rendered = match self.host.render(&prepared_instance, &rendered_target) {
                Ok(r) => r,
                Err(err) => {
                    blockers.push(blocker(
                        BlockerKind::RenderFailed,
                        Some(&tid),
                        None,
                        format!("无法生成配置 `{tid}` 的内容：{}", err.message),
                    ));
                    target_previews.push(preview_entry);
                    continue;
                }
            };
            preview_entry.degradations = rendered.plan.degradations.clone();
            all_degradations.extend(rendered.plan.degradations.clone());
            all_manual_steps.extend(rendered.plan.manual_steps.iter().map(|s| redact(s)));

            if rendered.plan.blocked() {
                for d in rendered
                    .plan
                    .degradations
                    .iter()
                    .filter(|d| d.support == crate::v2::contract::Support::Blocked)
                {
                    blockers.push(blocker(
                        BlockerKind::BlockedPlan,
                        Some(&tid),
                        None,
                        format!("配置 `{tid}` 中的 `{}` 无法写入：{}", d.item, d.reason),
                    ));
                }
                target_previews.push(preview_entry);
                continue;
            }
            if rendered.plan.effects.tier() == Tier::Pause {
                blockers.push(blocker(
                    BlockerKind::UnknownEffect,
                    Some(&tid),
                    None,
                    format!("配置 `{tid}` 有些影响还不清楚，这批先停在预览"),
                ));
                target_previews.push(preview_entry);
                continue;
            }

            // Hard guard: no planned op may ever touch auto-memory paths (e.g. Hermes `memories/`).
            let mut plan = rendered.plan;
            let mut bad_mem = false;
            for op in &plan.ops {
                if is_auto_memory_path(op.op.path()) {
                    blockers.push(blocker(
                        BlockerKind::AutoMemoryForbidden,
                        Some(&tid),
                        Some(op.op.path().to_path_buf()),
                        "交接要改到自动记忆目录，已拒绝",
                    ));
                    bad_mem = true;
                }
            }
            if bad_mem {
                target_previews.push(preview_entry);
                continue;
            }

            adapter_effects.extend(plan.effects.clone());

            // Record always-note bodies for duplicate-text cleanup outside managed blocks,
            // and separate any MarkedBlock whose current on-disk node is a legacy symlink!
            let mut kept_ops = Vec::with_capacity(plan.ops.len());
            for planned_op in plan.ops {
                if let FileOp::MarkedBlock { path, .. } = &planned_op.op {
                    let phys = resolver.resolve(path)?;
                    let notes = always_by_path.entry(phys.clone()).or_default();
                    for note in &rendered_target.always {
                        notes.insert(note.id.clone(), note.body.clone());
                    }
                    if let Some(NodeState::Symlink {
                        target: link_target,
                    }) = read_node(self.guard, &phys)?
                    {
                        if !view::allowed(&rendered.scope.write, &phys)
                            && !view::allowed(&rendered.scope.write, path)
                        {
                            blockers.push(blocker(
                                BlockerKind::BlockedPlan,
                                Some(&tid),
                                Some(phys),
                                "指令软链路径超出适配器写范围",
                            ));
                            continue;
                        }
                        symlink_marked_ops.push((
                            tid.clone(),
                            phys,
                            planned_op.op,
                            planned_op.sources,
                            link_target,
                        ));
                        continue;
                    }
                }
                kept_ops.push(planned_op);
            }
            plan.ops = kept_ops;

            // Collect read paths so planner detects shared-root visibility expansion.
            let mut read_paths: Vec<PathBuf> = rendered
                .scope
                .read
                .iter()
                .flat_map(|s| {
                    s.files.iter().chain(s.trees.iter()).map(move |rel| {
                        if rel.is_empty() {
                            s.root.clone()
                        } else {
                            s.root.join(rel)
                        }
                    })
                })
                .collect();
            read_paths.sort();
            read_paths.dedup();

            write_scopes.extend(rendered.scope.write.iter().cloned());
            field_rules.extend(rendered.scope.fields.iter().cloned());
            target_plans.push(TargetPlan {
                target_id: tid.clone(),
                plan,
                write_scope: rendered.scope.write,
                read_paths,
                skills: rendered_target.skills.clone(),
            });

            logical_landings.insert(
                tid.clone(),
                Landing {
                    instance: prepared_instance,
                    target: logical_target,
                    commits: target_commits,
                    bound: target_bound,
                },
            );
            reload_required.push(format!("{tid}（{}）", landing.instance.agent));
            target_previews.push(preview_entry);
        }

        // Add wizard manual steps for all five legacy manual entries + Hermes auto-memory note.
        for entry in &legacy_entries {
            all_manual_steps.push(format!("{}：{}", entry.name, entry.stop_instructions));
        }
        all_manual_steps.push(
            "建议交接前关闭正在运行的 agent 会话；交接完成后请在各家 agent 中重新加载配置。".into(),
        );
        all_manual_steps.push(
            "Hermes 自动记忆目录（memories/）全程零读零写；如旧工具曾在 memories/USER.md 留有旧块，请自行手动清理。"
                .into(),
        );
        let mut dedup_steps = Vec::new();
        for s in all_manual_steps {
            let s = redact(&s);
            if !dedup_steps.contains(&s) {
                dedup_steps.push(s);
            }
        }
        let manual_steps = dedup_steps;
        let unverified = default_unverified_capabilities(&landings);

        // If any precondition already failed, stop here in preview (no partial takeover!).
        if !blockers.is_empty() {
            return Ok(self.blocked_computed(
                layout,
                commit,
                repo_id,
                worktree_before,
                real_owned,
                legacy_entries,
                driver_snapshots,
                target_previews,
                skipped,
                manual_steps,
                reload_required,
                unverified,
                blockers,
            ));
        }

        // Build `takeover_owned`:
        // * Preserve ALL existing Continuo ownership records intact so `check_owned` blocks any
        //   hand-edited Continuo-managed region with `Code::ExternalChange`.
        // * Pre-claim explicitly previewed pre-takeover legacy nodes (legacy skill symlinks/files,
        //   legacy MCP keys, legacy Codex `developer_instructions` keys) that have NO prior
        //   Continuo ownership record, and an unrecorded `<!-- continuo:start -->` block, which the
        //   summary names.
        // * Pre-claim an existing skill directory only when every node in it is what the library
        //   holds for that skill (`takeover::skills`); the same package elsewhere goes away.
        let view = match HostView::open(&write_scopes, &field_rules) {
            Ok(v) => v,
            Err(err) => {
                blockers.push(blocker(
                    BlockerKind::BlockedPlan,
                    None,
                    None,
                    format!("打开受限写视图失败：{}", err.message),
                ));
                return Ok(self.blocked_computed(
                    layout,
                    commit,
                    repo_id,
                    worktree_before,
                    real_owned,
                    legacy_entries,
                    driver_snapshots,
                    target_previews,
                    skipped,
                    manual_steps,
                    reload_required,
                    unverified,
                    blockers,
                ));
            }
        };
        let found = self.find_skills(
            &mut target_plans,
            &logical_landings,
            &mut resolver,
            &real_owned,
            &commit,
            &repo_id,
        )?;
        let kept_links: Vec<LinkPreview> = found.kept.into_values().collect();
        let mut replaced_links = found.replaced;
        if !found.blockers.is_empty() {
            blockers.extend(found.blockers);
            let mut blocked = self.blocked_computed(
                layout,
                commit,
                repo_id,
                worktree_before,
                real_owned,
                legacy_entries,
                driver_snapshots,
                target_previews,
                skipped,
                manual_steps,
                reload_required,
                unverified,
                blockers,
            );
            blocked.preview.replaced_links = replaced_links.into_values().collect();
            blocked.preview.kept_links = kept_links;
            return Ok(blocked);
        }
        let mut takeover_owned = real_owned.clone();
        for (path, claim) in found.claimed {
            let list = takeover_owned.entry(path).or_default();
            if !list.iter().any(|f| f.locator.is_none()) {
                list.push(claim);
            }
        }
        // Text between Continuo's markers that this machine did not write: an old tool's, another
        // machine's or a backup's. It goes for the library's like everything else that was there.
        let mut old_marks: BTreeSet<PathBuf> = BTreeSet::new();
        for tp in &target_plans {
            for planned_op in &tp.plan.ops {
                let phys = resolver.resolve(planned_op.op.path())?;
                let loc = planned_op.op.locator();
                let already_recorded = real_owned.get(&phys).is_some_and(|frags| {
                    frags.iter().any(|f| f.locator == loc && f.sha256.is_some())
                });
                if already_recorded {
                    continue;
                }
                // Inspect current node on disk; if a legacy node/key exists at this exact path
                // & locator, record its current digest in `takeover_owned` so `planner::inspect`
                // allows taking it over (and records its exact `before` for backup & rollback).
                // Nothing is below a link that a directory replaces.
                let current_node = match phys.parent().is_some_and(is_link) {
                    true => None,
                    false => read_node(self.guard, &phys)?,
                };
                let curr_sha =
                    match transforms::fragment_sha256(&planned_op.op, current_node.as_ref()) {
                        Ok(sha) => sha,
                        Err(err) => {
                            blockers.push(blocker(
                                BlockerKind::BlockedPlan,
                                Some(&tp.target_id),
                                Some(phys.clone()),
                                format!("读不懂 agent 原来的配置：{}", err.message),
                            ));
                            continue;
                        }
                    };
                if let Some(curr_sha) = curr_sha {
                    if loc.as_deref() == Some(marked::START) {
                        old_marks.insert(phys.clone());
                    }
                    let list = takeover_owned.entry(phys.clone()).or_default();
                    if !list.iter().any(|f| f.locator == loc) {
                        list.push(Fragment {
                            locator: loc,
                            sources: Vec::new(),
                            readers: vec![tp.target_id.clone()],
                            sha256: Some(curr_sha),
                            mode: None,
                        });
                    }
                }
            }
        }

        // Run shared-resource planner (B3) across all landings at once.
        let outcome = match planner::inspect(
            &target_plans,
            &self.hooks.known_readers(),
            &resolver,
            view.materializer(),
            Some(&mem_sources as &dyn ReadOnlyView),
            &takeover_owned,
        ) {
            Ok(outcome) => outcome,
            Err(err) => {
                let ledger = Ledger::load(self.paths, self.writer)?.ledger;
                let now = landings.iter().map(|l| (&l.target.id, &l.instance));
                let err = ledger.renamed(self.host, &real_owned, now, err);
                let released =
                    grants::Released::new(&ledger, self.host, self.paths, self.staging.env());
                let read = |path: &Path| read_node(self.guard, path);
                let err = released.edited(&real_owned, &read, err);
                let kind = if Code::ExternalChange.is(&err) {
                    BlockerKind::HandEdit
                } else {
                    BlockerKind::PlannerConflict
                };
                let path = err.details.as_ref().and_then(|d| d["path"].as_str());
                blockers.push(blocker(kind, None, path.map(PathBuf::from), err.message));
                return Ok(self.blocked_computed(
                    layout,
                    commit,
                    repo_id,
                    worktree_before,
                    real_owned,
                    legacy_entries,
                    driver_snapshots,
                    target_previews,
                    skipped,
                    manual_steps,
                    reload_required,
                    unverified,
                    blockers,
                ));
            }
        };

        if !outcome.conflicts.is_empty() {
            for conflict in &outcome.conflicts {
                let detail = match conflict {
                    PlanConflict::InstallMode { path, detail, .. } => {
                        format!("{}: {detail}", path.display())
                    }
                    PlanConflict::Content { path, detail, .. } => {
                        format!("{}: {detail}", path.display())
                    }
                    PlanConflict::NodeKind { path, detail, .. } => {
                        format!("{}: {detail}", path.display())
                    }
                    PlanConflict::UnownedRemoval { path, detail, .. } => {
                        format!("{}: {detail}", path.display())
                    }
                    PlanConflict::BlockedPlan {
                        target,
                        item,
                        reason,
                    } => format!("{target}/{item}: {reason}"),
                };
                blockers.push(blocker(BlockerKind::PlannerConflict, None, None, detail));
            }
            return Ok(self.blocked_computed(
                layout,
                commit,
                repo_id,
                worktree_before,
                real_owned,
                legacy_entries,
                driver_snapshots,
                target_previews,
                skipped,
                manual_steps,
                reload_required,
                unverified,
                blockers,
            ));
        }

        let merged = outcome.merged.unwrap_or_else(|| planner::MergedPlan {
            changeset: Changeset::default(),
            effects: Effects::none(),
            degradations: Vec::new(),
            manual_steps: Vec::new(),
            known_readers: BTreeMap::new(),
        });

        let mut changes = merged.changeset.changes;
        let mut effects = adapter_effects;
        effects.extend(merged.effects);

        // Append any symlinked instruction replacements (e.g. `CLAUDE.md -> ~/fake-my-core/CLAUDE.md`).
        // Group by physical path so multiple readers of the same symlink merge cleanly.
        let mut sym_groups: BTreeMap<
            PathBuf,
            (
                FileOp,
                Vec<crate::v2::contract::FragmentSource>,
                BTreeSet<String>,
                PathBuf,
            ),
        > = BTreeMap::new();
        for (tid, phys, op, sources, link_target) in symlink_marked_ops {
            if let Some((first_op, merged_sources, readers, _)) = sym_groups.get_mut(&phys) {
                if first_op != &op {
                    blockers.push(blocker(
                        BlockerKind::PlannerConflict,
                        Some(&tid),
                        Some(phys.clone()),
                        "多份配置对同一软链指令文件生成了不同内容",
                    ));
                    continue;
                }
                readers.insert(tid);
                for s in sources {
                    if !merged_sources.contains(&s) {
                        merged_sources.push(s);
                    }
                }
            } else {
                let mut readers = BTreeSet::new();
                readers.insert(tid);
                sym_groups.insert(phys, (op, sources, readers, link_target));
            }
        }
        for (phys, (op, sources, readers, link_target)) in sym_groups {
            if changes.iter().any(|c| c.path == phys) {
                blockers.push(blocker(
                    BlockerKind::PlannerConflict,
                    None,
                    Some(phys),
                    "软链指令文件与其他写入操作冲突",
                ));
                continue;
            }
            let after = transforms::materialize(&op, None)?;
            let sha = transforms::fragment_sha256(&op, after.as_ref())?;
            let before = Some(NodeState::Symlink {
                target: link_target,
            });
            changes.push(FileChange {
                path: phys.clone(),
                before,
                after,
                fragments: vec![Fragment {
                    locator: op.locator(),
                    sources,
                    readers: readers.into_iter().collect(),
                    sha256: sha,
                    mode: None,
                }],
            });
            effects.push(
                EffectKind::ExternalReference,
                phys.to_str().map(str::to_owned),
                "把旧工具的链接换成 Continuo 管理的文件",
            );
        }

        // Import sources that would stay next to what is installed now.
        changes.extend(found.removed.into_values());

        // Post-process MarkedBlock regular files: strip legacy `my-hub` / `my-skills` blocks and
        // exact verbatim duplicates of imported always notes outside the managed block, as they
        // are now or were when they were imported: the library goes on before a takeover (so the
        // agent never reads imported content twice and no legacy markers remain after takeover!).
        let mut legacy_blocks_by_path: BTreeMap<PathBuf, Vec<LegacyBlock>> = BTreeMap::new();
        let mut repeats_by_path: BTreeMap<PathBuf, (Vec<Repeat>, Vec<Repeat>)> = BTreeMap::new();
        for change in &mut changes {
            let has_continuo_block = change
                .fragments
                .iter()
                .any(|f| f.locator.as_deref() == Some(marked::START));
            if !has_continuo_block {
                continue;
            }
            let (
                Some(NodeState::File {
                    content: before_bytes,
                    mode,
                }),
                Some(NodeState::File {
                    content: after_bytes,
                    ..
                }),
            ) = (&change.before, &change.after)
            else {
                continue;
            };
            let before_text = match std::str::from_utf8(before_bytes) {
                Ok(s) => s,
                Err(_) => {
                    blockers.push(blocker(
                        BlockerKind::BlockedPlan,
                        None,
                        Some(change.path.clone()),
                        "指令文件不是有效 UTF-8 文本",
                    ));
                    continue;
                }
            };
            let after_text = match std::str::from_utf8(after_bytes) {
                Ok(s) => s,
                Err(_) => {
                    blockers.push(blocker(
                        BlockerKind::BlockedPlan,
                        None,
                        Some(change.path.clone()),
                        "渲染后的指令文件不是有效 UTF-8 文本",
                    ));
                    continue;
                }
            };
            let managed_body = match marked::extract(after_text, marked::START, marked::END) {
                Ok(Some(body)) => body,
                Ok(None) => continue,
                Err(err) => {
                    blockers.push(blocker(
                        BlockerKind::BlockedPlan,
                        None,
                        Some(change.path.clone()),
                        err.message,
                    ));
                    continue;
                }
            };
            // Extract text outside any existing Continuo block in `before_text`.
            let outside_before =
                match marked::splice(Some(before_text), marked::START, marked::END, None) {
                    Ok(text) => text,
                    Err(err) => {
                        blockers.push(blocker(
                            BlockerKind::BlockedPlan,
                            None,
                            Some(change.path.clone()),
                            err.message,
                        ));
                        continue;
                    }
                };
            let mut imported = Vec::new();
            for (id, body) in always_by_path.get(&change.path).into_iter().flatten() {
                let text = |text: String, current| Imported {
                    note: id.clone(),
                    text,
                    current,
                };
                imported.push(text(body.clone(), true));
                if !outside_before.trim().is_empty() {
                    let past = self.staging.past_notes(&commit, id)?;
                    imported.extend(past.into_iter().map(|old| text(old, false)));
                }
            }
            match strip_legacy_and_imported(&outside_before, &imported) {
                Ok(Stripped {
                    text: cleaned_outside,
                    blocks: legacy_blocks,
                    removed,
                    left,
                }) => {
                    let strips = !legacy_blocks.is_empty() || !removed.is_empty();
                    repeats_by_path.insert(change.path.clone(), (removed, left));
                    if strips {
                        let base = if cleaned_outside.is_empty() {
                            None
                        } else {
                            Some(cleaned_outside.as_str())
                        };
                        match marked::splice(base, marked::START, marked::END, Some(&managed_body))
                        {
                            Ok(final_text) => {
                                change.after = Some(NodeState::File {
                                    content: final_text.into_bytes(),
                                    mode: *mode,
                                });
                                legacy_blocks_by_path.insert(change.path.clone(), legacy_blocks);
                            }
                            Err(err) => {
                                blockers.push(blocker(
                                    BlockerKind::BlockedPlan,
                                    None,
                                    Some(change.path.clone()),
                                    err.message,
                                ));
                            }
                        }
                    }
                }
                Err(err) => {
                    blockers.push(blocker(
                        BlockerKind::BlockedPlan,
                        None,
                        Some(change.path.clone()),
                        err.message,
                    ));
                }
            }
        }

        // Include any missing parent directories created inside the write scope as explicit
        // `NodeState::Dir` changes so A3 creates them before children AND cleanly removes them
        // on rollback/revert (no orphaned empty directories left behind).
        let existing_paths: BTreeSet<PathBuf> = changes.iter().map(|c| c.path.clone()).collect();
        let mut missing_dirs: BTreeSet<PathBuf> = BTreeSet::new();
        for c in &changes {
            if c.after.is_some() {
                let mut cur = c.path.parent();
                while let Some(dir) = cur {
                    if dir.exists()
                        || existing_paths.contains(dir)
                        || !write_scopes.iter().any(|s| s.reaches(dir))
                    {
                        break;
                    }
                    missing_dirs.insert(dir.to_path_buf());
                    cur = dir.parent();
                }
            }
        }
        for dir in missing_dirs {
            changes.push(FileChange {
                path: dir,
                before: None,
                after: Some(NodeState::Dir),
                fragments: Vec::new(),
            });
        }

        // Verify final changeset has no Unknown effects (e.g. Dir <-> Symlink swap) and obeys
        // read-back size limits (`ScopedView::DEFAULT_LIMIT`).
        let mut native_changeset = Changeset {
            changes,
            reverts: None,
            links: Vec::new(),
        };
        // What an earlier takeover wrote and was released since stays released.
        let loaded_ledger = Ledger::load(self.paths, self.writer)?;
        let live = &loaded_ledger.ledger;
        let mut there: BTreeMap<_, _> = (live.landings.iter())
            .map(|(id, l)| (id, &l.instance))
            .collect();
        there.extend(logical_landings.iter().map(|(id, l)| (id, &l.instance)));
        let keep = grants::Keep {
            released: grants::Released::new(live, self.host, self.paths, self.staging.env()),
            owned: &real_owned,
            readers: grants::Readers::new(self.host, there),
            pins: live.pins.iter().map(|p| p.key.clone()).collect(),
            read: &|path| read_node(self.guard, path),
        };
        let all: Vec<_> = target_plans.iter().map(|p| &p.plan).collect();
        let mut kept = keep.run(&all, &mut native_changeset, &|_| false)?;
        keep.settle(&mut native_changeset, &mut kept, &[])?;
        let taken_before = load_state(self.paths)?;
        let opening = logical_landings
            .iter()
            .filter(|(id, l)| Standing::of(live, &taken_before, id, &l.instance) != Standing::Open);
        let mut due = self
            .hooks
            .due(&opening.map(|(id, _)| id.clone()).collect())?;
        if let Some(due) = &mut due {
            due.settle(&all, &keep.readers)?;
            kept.refilled(&due.places());
        }
        kept.say_left();
        for left in &kept.left {
            if left.remains {
                blockers.push(blocker(
                    BlockerKind::HandEdit,
                    None,
                    Some(left.path.clone()),
                    left.error.message.clone(),
                ));
            }
            // What this file holds stays the approved version; everything else is taken over.
            for (id, _, server) in left.holds.iter().filter(|h| h.1 == EntryKind::Mcp) {
                if let Some(landing) = logical_landings.get_mut(id) {
                    landing.keep_connection(server, live.landings.get(id));
                }
            }
        }
        let confidential = Confidential::load(self.staging);
        let tightened = confidential.tighten(&mut native_changeset, &real_owned, Reach::All);
        let mut manual_steps = manual_steps;
        manual_steps.extend(kept.steps());
        manual_steps.extend(due.iter().flat_map(grants::Due::steps));
        manual_steps.extend(tightened.iter().cloned());
        for (path, (removed, left)) in &mut repeats_by_path {
            for r in removed.iter_mut().chain(left.iter_mut()) {
                let sealed = confidential.holds(EntryKind::Note, &r.note);
                r.text = r.text.take().filter(|_| !sealed).map(|text| redact(&text));
            }
            manual_steps.extend(left.iter().map(|r| {
                format!(
                    "{} 里有 {} 处和笔记「{}」以前的版本一样的文字{}。太短，分不清是不是你自己写的，没有删；不要的话自己删",
                    path.display(),
                    r.places,
                    r.note,
                    r.text.as_ref().map(|text| format!("：「{text}」")).unwrap_or_default()
                )
            }));
        }
        effects.extend(transforms::derive_effects(&native_changeset, &real_owned));
        effects.extend(transforms::fragment_effects(&native_changeset, &real_owned));
        let instances = logical_landings.values().map(|l| &l.instance);
        native_changeset.links = self.host.links(instances, &native_changeset)?;
        let mut taken = loaded_ledger.ledger.clone();
        taken.landings.extend(logical_landings.clone());
        let entries = between(
            self.staging,
            self.worktree,
            self.guard.home(),
            self.paths,
            &loaded_ledger.ledger,
            &taken,
        )?;
        let mut effects = graded(
            &native_changeset,
            &real_owned,
            entries,
            effects,
            &confidential,
        )?;
        // The batch hands every agent's native configuration to Continuo at once (review B M3):
        // whatever it renders, macOS verifies the device owner before it is confirmed.
        effects.push(
            EffectKind::Takeover,
            None,
            "这台电脑上的 agent 配置以后由 Continuo 写",
        );
        if let Some(due) = &due {
            due.effects(&mut effects);
        }
        let moves = worktree_before.as_deref() != Some(&commit);
        let told = self.leave_alone(
            &passed,
            &skipped,
            &landings,
            &real_owned,
            &native_changeset,
            moves.then_some((worktree_before.as_deref(), &commit)),
            &loaded_ledger.ledger,
            &mut effects,
            &mut blockers,
        )?;
        if effects.tier() == Tier::Pause {
            blockers.push(blocker(
                BlockerKind::UnknownEffect,
                None,
                None,
                "展开后的写入计划包含无法安全处理的变更（例如目录与文件/软链互换），整体停在预览",
            ));
        }
        for c in &native_changeset.changes {
            if let Some(NodeState::File { content, .. }) = &c.after {
                if content.len() as u64 > ScopedView::DEFAULT_LIMIT {
                    blockers.push(blocker(
                        BlockerKind::BlockedPlan,
                        None,
                        Some(c.path.clone()),
                        "生成的 agent 配置文件太大，写完后无法完整读回",
                    ));
                }
            }
            // The writer never writes set-ID and sticky bits, nor a directory its owner cannot
            // write into: what has them now could not come back.
            let stuck = match c.before {
                Some(NodeState::File { mode, .. }) => mode & 0o7000 != 0,
                Some(NodeState::DirMode { mode }) => {
                    !c.is_noop() && (mode & 0o700 != 0o700 || mode & 0o7000 != 0)
                }
                _ => false,
            };
            if stuck {
                blockers.push(blocker(
                    BlockerKind::HandEdit,
                    None,
                    Some(c.path.clone()),
                    format!(
                        "{}：带特殊权限位（setuid、setgid 或 sticky），或不允许属主写入，交接后没法原样恢复，请先改权限",
                        c.path.display()
                    ),
                ));
            }
        }
        // What the writer would refuse is said now, not after the person confirmed.
        for (change, o) in self.host.unwritable(&native_changeset) {
            if blockers.iter().any(|b| b.path.as_ref() == Some(&o.at)) {
                continue;
            }
            let readers = read_by(change, &real_owned);
            let only = readers.first().filter(|_| readers.len() == 1);
            blockers.push(blocker(
                BlockerKind::HandEdit,
                only.map(String::as_str),
                Some(o.at.clone()),
                format!("{}：{}", o.at.display(), o.why),
            ));
        }

        if !blockers.is_empty() {
            return Ok(self.blocked_computed(
                layout,
                commit,
                repo_id,
                worktree_before,
                real_owned,
                legacy_entries,
                driver_snapshots,
                target_previews,
                skipped,
                manual_steps,
                reload_required,
                unverified,
                blockers,
            ));
        }

        // Load and compute next C4 `effective::Ledger`.
        let mut next_ledger = loaded_ledger.ledger.clone();
        next_ledger.format = effective::FORMAT;
        next_ledger.applied = Some(commit.clone());
        next_ledger.checkout = Some(commit.clone());
        next_ledger.told.extend(told);

        let takeover = load_state(self.paths)?;
        let mut ledger_changes = Vec::new();
        let mut moved = Vec::new();
        for (tid, landing) in &logical_landings {
            let prev_items = loaded_ledger
                .ledger
                .landings
                .get(tid)
                .map(|l| effective::items(&l.target))
                .unwrap_or_default();
            let next_items = effective::items(&landing.target);
            for ((slot, id), item) in &next_items {
                let prev = prev_items.get(&(*slot, id.clone())).cloned();
                ledger_changes.push(Change {
                    key: EntryKey::new(tid, *slot, id),
                    from: prev,
                    to: Some(item.clone()),
                    from_commit: loaded_ledger.ledger.applied.clone(),
                    to_commit: Some(commit.clone()),
                    from_bound: Vec::new(),
                    to_bound: if *slot == Slot::Mcp {
                        landing.bound.get(id).cloned().unwrap_or_default()
                    } else {
                        Vec::new()
                    },
                });
            }
            next_ledger.abandoned.remove(tid);
            next_ledger.open(tid, &landing.instance, &takeover);
            let old = next_ledger.landings.insert(tid.clone(), landing.clone());
            let old = old.filter(|old| old.moved_to(&landing.instance));
            moved.extend(old.map(|old| old.place()));
        }
        let recorded = left::after(&real_owned, &native_changeset);
        grants::follow(&mut next_ledger, &loaded_ledger.ledger, self.host);
        let env = self.staging.env();
        grants::settle(
            &mut next_ledger,
            self.host,
            self.paths,
            env,
            &native_changeset,
        );
        left::keep(&mut next_ledger, moved, &recorded, self.host);
        next_ledger.records.push(
            Record {
                // The batch by name: an apply in the same second looks the same otherwise.
                id: active_batch_id
                    .map_or_else(|| uuid::Uuid::new_v4().to_string(), ToOwned::to_owned),
                kind: RecordKind::Confirmed,
                at: self.now,
                commit: Some(commit.clone()),
                changes: ledger_changes,
                files: native_changeset
                    .changes
                    .iter()
                    .map(|c| c.path.clone())
                    .collect(),
                undo: None,
                left: Vec::new(),
                order: BTreeMap::new(),
                replaced: Vec::new(),
            }
            .into(),
        );
        next_ledger.expire(self.now, &confidential);
        next_ledger.prune(self.now);
        // Said before anything is paused or backed up.
        next_ledger.stage(self.paths, &loaded_ledger.node, &confidential)?;

        // Build preview summaries, links, ownership, and backed nodes.
        let mut resources = Vec::with_capacity(native_changeset.changes.len());
        let mut links = Vec::new();
        let mut ownership_preview = Vec::new();
        let mut backed_nodes = Vec::with_capacity(native_changeset.changes.len());
        let mut original_links = BTreeMap::new();
        let differ = Differ::new(self.host.user_home(), confidential);

        for c in &native_changeset.changes {
            let targets: Vec<String> = c
                .fragments
                .iter()
                .flat_map(|f| f.readers.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let before_sha = node_sha256(&c.before);
            let after_sha = node_sha256(&c.after);

            let orig_link = match &c.before {
                Some(NodeState::Symlink { target }) => Some(target.clone()),
                _ => None,
            };
            let new_link = match &c.after {
                Some(NodeState::Symlink { target }) => Some(target.clone()),
                _ => None,
            };
            if let Some(orig) = &orig_link {
                original_links.insert(c.path.clone(), orig.clone());
            }
            if let Some(replaced) = replaced_links.get_mut(&c.path) {
                replaced.new_target = new_link.clone();
            }
            if orig_link.is_some() || new_link.is_some() {
                links.push(LinkPreview {
                    path: c.path.clone(),
                    targets: targets.clone(),
                    original_target: orig_link,
                    new_target: new_link,
                });
            }

            ownership_preview.push(OwnershipPreview {
                path: c.path.clone(),
                before: real_owned.get(&c.path).cloned().unwrap_or_default(),
                after: c.fragments.clone(),
            });

            backed_nodes.push(BackedNode {
                path: c.path.clone(),
                before: c.before.clone(),
                after_sha256: after_sha.clone(),
                after_mode: c.dir_mode(),
                targets: targets.clone(),
            });

            if swap::swept(c) {
                continue;
            }
            let shown = differ.file(c, &real_owned);
            let imported_duplicates = repeats_by_path
                .remove(&c.path)
                .map_or_else(Vec::new, |(removed, _)| removed);
            resources.push(ResourcePreview {
                path: c.path.clone(),
                targets,
                before_sha256: before_sha,
                after_sha256: after_sha,
                before_mode: c.before.as_ref().and_then(NodeState::mode),
                after_mode: c.after.as_ref().and_then(NodeState::mode),
                legacy_blocks_replaced: legacy_blocks_by_path.remove(&c.path).unwrap_or_default(),
                imported_duplicates_removed: imported_duplicates.iter().map(|r| r.places).sum(),
                imported_duplicates,
                fragments: c.fragments.clone(),
                diff: shown.diff,
                truncated: shown.truncated,
            });
        }

        // Build deterministic ConfirmationBinding (excludes timestamps and random UUIDs!).
        let mut scope: Vec<String> = target_previews.iter().map(|t| t.id.clone()).collect();
        scope.extend(
            native_changeset
                .changes
                .iter()
                .filter_map(|c| c.path.to_str().map(str::to_owned)),
        );
        scope.extend(skipped.iter().map(|s| match s.chosen {
            // For which reason, too: another one is another choice.
            true => format!("skipped:{}:{}", s.agent, s.detail),
            false => format!("skipped:{}", s.agent),
        }));
        scope.extend(legacy_entries.iter().map(|e| format!("legacy:{}", e.id)));
        scope.extend(
            replaced_links
                .keys()
                .map(|path| format!("replace_link:{}", path.display())),
        );

        let before_nodes: Vec<(&Path, Option<String>)> = native_changeset
            .changes
            .iter()
            .map(|c| (c.path.as_path(), node_sha256(&c.before)))
            .collect();
        let before_digest = digest_json(&(
            before_nodes,
            &real_owned,
            node_sha256(&loaded_ledger.node),
            &worktree_before,
            &legacy_entries,
            &driver_snapshots,
        ))?;
        let target_version = digest_json(&(&layout, &commit))?;
        let mut held_changes_vec: Vec<FileChange> = held_copy_changes.into_values().collect();
        // Include missing parent directories under `out/held/` as explicit `NodeState::Dir`
        // changes so A3 removes them cleanly on rollback/revert (otherwise empty held
        // directories stay behind).
        let held_root = held::root(self.paths);
        let held_existing: BTreeSet<PathBuf> =
            held_changes_vec.iter().map(|c| c.path.clone()).collect();
        let mut held_missing_dirs: BTreeSet<PathBuf> = BTreeSet::new();
        for c in &held_changes_vec {
            if c.after.is_some() {
                let mut cur = c.path.parent();
                while let Some(dir) = cur {
                    if !dir.starts_with(&held_root) || dir.exists() || held_existing.contains(dir) {
                        break;
                    }
                    held_missing_dirs.insert(dir.to_path_buf());
                    cur = dir.parent();
                }
            }
        }
        for dir in held_missing_dirs {
            held_changes_vec.push(FileChange {
                path: dir,
                before: None,
                after: Some(NodeState::Dir),
                fragments: Vec::new(),
            });
        }
        let held_digest = digest_json(
            &held_changes_vec
                .iter()
                .map(|c| (&c.path, node_sha256(&c.after)))
                .collect::<Vec<_>>(),
        )?;
        let ops_digest = digest_json(&(
            native_changeset.digest()?,
            held_digest,
            &logical_landings,
            &commit,
            due.as_ref().map(grants::Due::digest).transpose()?,
        ))?;
        let binding = ConfirmationBinding::new(
            "local.takeover",
            scope,
            before_digest,
            target_version,
            ops_digest,
        );
        let plan_digest = binding.digest()?;

        let mut summary = vec![
            format!(
                "把这台电脑上的 agent 配置一次交给 Continuo 管理：「{layout}」这套有 {} 份配置、{} 处内容、{} 条链接",
                target_previews.len(),
                resources.len(),
                links.len()
            ),
            format!("涉及的配置：{}", {
                let ids: Vec<&str> = target_previews.iter().map(|t| t.id.as_str()).collect();
                ids.join("、")
            }),
            format!(
                "旧工具的入口有 {} 项：不改旧仓库，不停旧服务，要手动停用的照步骤自己来",
                legacy_entries.len()
            ),
        ];
        summary.extend(skipped.iter().map(|s| s.detail.clone()));
        if !driver_snapshots.is_empty() {
            summary.push(format!("核对过 {} 个合并程序", driver_snapshots.len()));
        }
        if !replaced_links.is_empty() {
            summary.push(format!(
                "按你的选择移走 {} 个没法核对的软链，用库里的；只移软链，它们指向的东西不动",
                replaced_links.len()
            ));
        }
        for (path, link) in &replaced_links {
            let to = link.original_target.as_deref().unwrap_or(Path::new(""));
            summary.push(redact(&format!(
                "移走软链 {}（指向 {}）",
                path.display(),
                to.display()
            )));
        }
        for r in &resources {
            summary.push(redact(&format!(
                "把 {} 交给 Continuo（配置 {}）",
                r.path.display(),
                r.targets.join("、")
            )));
            if old_marks.contains(&r.path) {
                summary.push(redact(&format!(
                    "{} 里已有一段带 Continuo 标记的内容，不是这台电脑写的（可能来自旧工具、别的电脑或备份），换成知识库的，原来的会备份",
                    r.path.display()
                )));
            }
            if r.imported_duplicates_removed > 0 {
                summary.push(redact(&format!(
                    "在 {} 里删掉 {} 处已经收进库的原文，全文在详情里",
                    r.path.display(),
                    r.imported_duplicates_removed
                )));
            }
        }
        summary.extend(native_changeset.linked(self.host.user_home()));
        summary.extend(due.iter().flat_map(grants::Due::summary));
        summary.extend(due.iter().flat_map(grants::Due::steps));
        summary.extend(tightened);

        let preview = TakeoverPreview {
            ready: true,
            blockers: Vec::new(),
            layout,
            commit,
            plan: plan_digest,
            binding: Some(binding),
            effects: redact_effects(&effects),
            summary,
            targets: target_previews,
            skipped,
            resources,
            links,
            replaced_links: replaced_links.into_values().collect(),
            kept_links,
            ownership: ownership_preview,
            legacy_entries: legacy_entries.clone(),
            drivers: driver_snapshots.clone(),
            manual_steps,
            reload_required,
            unverified_native_capabilities: unverified,
            backup_root: root(self.paths),
        };

        Ok(Computed {
            preview,
            repo_id,
            worktree_before,
            ledger_before_node: loaded_ledger.node,
            next_ledger: Some(next_ledger),
            native_changeset,
            held_copy_changes: held_changes_vec,
            backed_nodes,
            original_links,
            ownership_before: real_owned,
            drivers: driver_snapshots,
            due,
        })
    }

    /// Who reads what this writes without being taken over. What was passed over by choice stays
    /// byte for byte: nothing it reads is written for another agent, through whatever link it
    /// reads it, and what it has from an earlier takeover is not swapped by moving the library's
    /// folder on. For anyone else it is part of what is confirmed: an effect, and what the
    /// person is told of from now on.
    #[allow(clippy::too_many_arguments)]
    fn leave_alone(
        &self,
        passed: &[TakeoverLanding],
        skipped: &[Skipped],
        landings: &[TakeoverLanding],
        owned: &Ownership,
        changes: &Changeset,
        moves: Option<(Option<&str>, &str)>,
        ledger: &Ledger,
        effects: &mut Effects,
        blockers: &mut Vec<Blocker>,
    ) -> Result<BTreeSet<Told>> {
        let left: BTreeMap<&str, Option<&str>> = (skipped.iter())
            .filter(|s| s.chosen)
            .map(|s| (s.agent.as_str(), s.targets.first().map(String::as_str)))
            .collect();
        // The files of the library's folder that become others with this.
        let mut moved = Vec::new();
        if let Some((Some(from), to)) = moves {
            let changed = self.staging.changed(from, to)?.into_iter();
            moved.extend(changed.map(|rel| self.worktree.join(rel)));
        }
        let agent_of = |id: &String| {
            let mut own = landings.iter().filter(|l| &l.target.id == id);
            own.next().map(|l| l.instance.agent.as_str())
        };
        let mut places: Vec<(&Path, BTreeSet<&str>)> = Vec::new();
        for c in &changes.changes {
            let shows = |target: &Path| moved.iter().any(|path| path.starts_with(target));
            let other = match &c.after {
                Some(NodeState::Symlink { target }) => alters(c) || shows(target),
                _ => alters(c),
            };
            if other {
                let readers = c.fragments.iter().flat_map(|f| &f.readers);
                places.push((&c.path, readers.filter_map(agent_of).collect()));
            }
        }
        places.extend(moved.iter().map(|path| (path.as_path(), BTreeSet::new())));

        let mut told = BTreeSet::new();
        let taken = landings.iter().map(|l| l.target.id.clone()).collect();
        // Two landings of one agent may read the same file: it is told once.
        let mut said = BTreeSet::new();
        for o in self.hooks.onlookers(&taken, ledger, owned)? {
            let name = agent_name(&o.agent);
            let skipped = left.get(o.agent.as_str());
            for (path, writers) in &places {
                let own = || {
                    let home = skipped.is_some() && path.starts_with(&o.home);
                    home.then(|| Seen {
                        through: path.to_path_buf(),
                        place: path.to_path_buf(),
                        how: How::Direct,
                    })
                };
                let Some(seen) = o.meets(path, writers).or_else(own) else {
                    continue;
                };
                // What it reads through now may be replaced by its own with this very takeover.
                let replaced = |c: &FileChange| alters(c) && seen.through.starts_with(&c.path);
                if o.written && changes.changes.iter().any(replaced) {
                    continue;
                }
                let known = o.told(seen.clone());
                if !said.insert(known.clone()) {
                    continue;
                }
                let Some(target) = skipped else {
                    effects.0.push(effect(path, &name, &seen, None));
                    if !o.written {
                        told.insert(known);
                    }
                    continue;
                };
                let with: Vec<String> = writers.iter().map(|agent| agent_name(agent)).collect();
                let with = match with.is_empty() {
                    true => "知识库的文件夹".into(),
                    false => with.join("、"),
                };
                let (through, place) = (seen.through.display(), seen.place.display());
                let detail = match seen.how {
                    How::Direct => format!("{name} 也读这里，和 {with} 共用，要改它就不能跳过 {name}"),
                    How::Link => format!(
                        "{name} 读的 {through} 经链接指到 {place}，和 {with} 共用。这次要改这里，所以不能跳过 {name}。先把链接换成单独的一份，或者等 {name} 能用以后一起交接"
                    ),
                    How::SameFile => format!(
                        "{name} 读的 {through} 和 {} 是同一个文件（硬链接），和 {with} 共用。这次要改它，所以不能跳过 {name}。先把其中一个换成单独的一份，再重新预览",
                        path.display()
                    ),
                    How::Unsure => format!(
                        "{name} 读的 {through} 里内容太多，没有看完，说不准它和 {with} 有没有共用的文件，所以不能跳过 {name}。把这个目录移出去，或者清掉里面的依赖包，再重新预览"
                    ),
                };
                // It may read the same from its usual place and from the one in the layout.
                if blockers.iter().all(|b| b.detail != detail) {
                    blockers.push(blocker(
                        BlockerKind::PlannerConflict,
                        *target,
                        Some(path.to_path_buf()),
                        detail,
                    ));
                }
            }
        }

        let own = (ledger.landings.iter()).filter(|(_, l)| left.contains_key(&*l.instance.agent));
        for (id, old) in own.filter(|_| moves.is_some()) {
            let name = agent_name(&old.instance.agent);
            let now = passed.iter().find(|l| &l.target.id == id);
            let now = now.map_or_else(BTreeMap::new, |l| effective::items(&l.target));
            for (key, item) in effective::items(&old.target) {
                let linked = match &item {
                    effective::Item::Skill(s) => s.install == SkillInstall::Symlink,
                    item => item.worktree_backed(),
                };
                let same = match now.get(&key) {
                    Some(new) => new.version()? == item.version()?,
                    None => false,
                };
                if linked && !same {
                    blockers.push(blocker(
                        BlockerKind::PlannerConflict,
                        Some(id),
                        None,
                        format!(
                            "{name} 直接读着库里的「{}」，现在交接会把它换成新版本。先在「待处理」里决定要不要这次改动，再跳过 {name}",
                            key.1
                        ),
                    ));
                }
            }
        }
        Ok(told)
    }

    #[allow(clippy::too_many_arguments)]
    fn blocked_computed(
        &self,
        layout: String,
        commit: String,
        repo_id: String,
        worktree_before: Option<String>,
        ownership_before: Ownership,
        legacy_entries: Vec<LegacyEntry>,
        drivers: Vec<DriverSnapshot>,
        targets: Vec<TargetPreview>,
        skipped: Vec<Skipped>,
        manual_steps: Vec<String>,
        reload_required: Vec<String>,
        unverified_native_capabilities: Vec<UnverifiedCapability>,
        blockers: Vec<Blocker>,
    ) -> Computed {
        let summary = blockers
            .iter()
            .map(|b| redact(&format!("阻断：{}", b.detail)))
            .collect();
        let preview = TakeoverPreview {
            ready: false,
            blockers,
            layout,
            commit,
            plan: String::new(),
            binding: None,
            effects: Effects::none(),
            summary,
            targets,
            skipped,
            resources: Vec::new(),
            links: Vec::new(),
            replaced_links: Vec::new(),
            kept_links: Vec::new(),
            ownership: Vec::new(),
            legacy_entries,
            drivers: drivers.clone(),
            manual_steps,
            reload_required,
            unverified_native_capabilities,
            backup_root: root(self.paths),
        };
        Computed {
            preview,
            repo_id,
            worktree_before,
            ledger_before_node: None,
            next_ledger: None,
            native_changeset: Changeset::default(),
            held_copy_changes: Vec::new(),
            backed_nodes: Vec::new(),
            original_links: BTreeMap::new(),
            ownership_before,
            drivers,
            due: None,
        }
    }
}
