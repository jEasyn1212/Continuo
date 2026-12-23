//! Switching layouts (core-model 5.3): what is added, kept and removed, and which resources may
//! be cleaned up.
//!
//! The old side comes from the writer's ownership records, not from the old layout: the old
//! layout may be gone, and a record says exactly what this machine owns. A reader is an
//! expanded target ID (`Fragment::readers`). A resource whose readers are all leaving is
//! released; one that keeps a reader only loses the leaving ones and is rewritten for the
//! rest. Targets of the new layout that are paused (disabled, to set up, blocked) stay readers:
//! pausing is not leaving.
//!
//! Nothing here reads or writes native files or `local.toml`. The service turns the preview
//! into a confirmation ([`SwitchPreview::binding`]), re-checks it under the lock ([`select`])
//! and writes the choice with [`super::local::select_in_local`].
use super::{
    expand::{expand_layout, Expansion, LayoutState, Notice, Role, Rules, Status},
    local::Selection,
};
use crate::{
    v2::{
        contract::{
            api::KeptPackage, digest_json, Code, ConfirmationBinding, EffectKind, Effects,
            Fragment, Ownership,
        },
        library::Reviewed,
    },
    Result,
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SwitchPreview {
    pub from: Option<String>,
    pub to: String,
    /// Targets of the new layout that will be written and this machine does not own yet.
    pub added: Vec<TargetRef>,
    /// Targets owned now that the new layout writes too.
    pub kept: Vec<Kept>,
    /// Owned targets the new layout does not have at all.
    pub removed: Vec<String>,
    /// Targets of the new layout that are not written: disabled, to set up or blocked.
    pub paused: Vec<Paused>,
    /// What happens to the owned resources of the leaving targets.
    pub retire: Vec<Retire>,
    /// Skills of the leaving targets whose folder stays as a whole, and what keeps it.
    pub kept_packages: Vec<KeptPackage>,
    /// Local choices that name targets the new layout does not have.
    pub stale: Vec<Notice>,
    pub effects: Effects,
    pub binding: ConfirmationBinding,
    /// `binding.digest()`: the `plan` parameter of `layout.select`.
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetRef {
    pub id: String,
    pub agent: String,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    #[serde(flatten)]
    pub target: TargetRef,
    /// What differs from the target of the layout followed now: `agent`, `home`,
    /// `native_profile`, `persona`, `install`, `options`. Empty when the old layout cannot be
    /// expanded any more.
    pub changes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Paused {
    pub id: String,
    pub status: Status,
    /// This machine owns resources of it; they stay as they are.
    pub owned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    /// The last reader leaves: the managed region may be removed.
    Release,
    /// Other readers remain, or a landing of the new layout writes it: the resource stays and
    /// is rewritten for them.
    DropReader,
    /// Nobody uses it any more, but it stays: edited by hand, a folder that holds other files,
    /// or a landing that cannot be judged now (adapter missing, another one on the same root is
    /// not ready).
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Retire {
    pub path: PathBuf,
    pub locator: Option<String>,
    pub fate: Fate,
    pub leaving: Vec<String>,
    pub remaining: Vec<String>,
    /// Digest the writer recorded for the region, for drift checks before anything is removed.
    pub recorded: Option<String>,
    /// Library entries the region renders.
    pub entries: Vec<String>,
}

/// A resource may only be cleaned up when every reader of it is leaving.
pub fn can_release(readers: &[String], leaving: &BTreeSet<String>) -> bool {
    !readers.is_empty() && readers.iter().all(|r| leaving.contains(r))
}

/// What happens to every owned region that a leaving target reads. Order follows the ownership
/// record (path, then fragment).
pub fn retire(ownership: &Ownership, leaving: &BTreeSet<String>) -> Vec<Retire> {
    let mut out = Vec::new();
    for (path, fragments) in ownership {
        for fragment in fragments {
            let going = readers(fragment, |r| leaving.contains(r));
            if going.is_empty() {
                continue;
            }
            let fate = if can_release(&fragment.readers, leaving) {
                Fate::Release
            } else {
                Fate::DropReader
            };
            let remaining = readers(fragment, |r| !leaving.contains(r));
            out.push(retiring(path, fragment, fate, going, remaining));
        }
    }
    out
}

pub fn retiring(
    path: &Path,
    fragment: &Fragment,
    fate: Fate,
    leaving: Vec<String>,
    remaining: impl IntoIterator<Item = String>,
) -> Retire {
    let mut entries: Vec<String> = fragment.sources.iter().map(|s| s.id.clone()).collect();
    entries.sort();
    entries.dedup();
    Retire {
        path: path.to_path_buf(),
        locator: fragment.locator.clone(),
        fate,
        leaving,
        remaining: remaining.into_iter().collect(),
        recorded: fragment.sha256.clone(),
        entries,
    }
}

/// Recorded readers of a region, sorted.
pub fn readers(fragment: &Fragment, keep: impl Fn(&String) -> bool) -> Vec<String> {
    let mut ids: Vec<String> = fragment
        .readers
        .iter()
        .filter(|r| keep(r))
        .cloned()
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

impl SwitchPreview {
    /// True only for a region this preview released: the last reader leaves. The service
    /// checks every deletion of the switch's change set against this.
    pub fn permits_deletion(&self, path: &Path, locator: Option<&str>) -> bool {
        self.retire
            .iter()
            .any(|r| r.fate == Fate::Release && r.path == path && r.locator.as_deref() == locator)
    }
}

/// Preview following `selection`'s machine choices (variables, disabled targets, overrides)
/// onto layout `to`. `ownership` is what the writer records now.
pub fn preview_switch(
    view: &Reviewed<'_>,
    home: &Path,
    selection: &Selection,
    to: &str,
    ownership: &Ownership,
    rules: &Rules,
) -> Result<SwitchPreview> {
    let by_id = |leaving: &BTreeSet<String>| Ok((retire(ownership, leaving), Vec::new()));
    preview_switch_with(view, home, selection, to, ownership, rules, by_id)
}

/// [`preview_switch`] with the fate of the leaving landings' resources decided by the caller,
/// who can render the new layout and compare files and keys instead of target IDs.
pub fn preview_switch_with(
    view: &Reviewed<'_>,
    home: &Path,
    selection: &Selection,
    to: &str,
    ownership: &Ownership,
    rules: &Rules,
    fates: impl FnOnce(&BTreeSet<String>) -> Result<(Vec<Retire>, Vec<KeptPackage>)>,
) -> Result<SwitchPreview> {
    let new = expand_layout(view, to, home, selection, rules)?;
    if let LayoutState::Missing { available } = &new.state {
        return Err(Code::NotFound
            .err("there is no such layout")
            .details(serde_json::json!({"layout": to, "available": available})));
    }
    // The layout followed now, when it can still be expanded: only used to say what changes
    // for a target that stays. A deleted or broken old layout does not stop the switch.
    let current: Option<Expansion> = selection
        .layout
        .as_deref()
        .and_then(|from| expand_layout(view, from, home, selection, rules).ok())
        .filter(|e| e.state == LayoutState::Active);

    let owned: BTreeSet<&String> = ownership
        .values()
        .flatten()
        .filter(|f| f.sha256.is_some())
        .flat_map(|f| f.readers.iter())
        .collect();
    let mut added = Vec::new();
    let mut kept = Vec::new();
    let mut paused = Vec::new();
    for landing in &new.landings {
        let reference = TargetRef {
            id: landing.id.clone(),
            agent: landing.agent.clone(),
            role: landing.role.clone(),
        };
        let is_owned = owned.contains(&landing.id);
        match (&landing.status, is_owned) {
            (Status::Ready, true) => kept.push(Kept {
                changes: current
                    .as_ref()
                    .and_then(|c| c.get(&landing.id))
                    .map(|old| differences(old.target.as_ref(), landing.target.as_ref()))
                    .unwrap_or_default(),
                target: reference,
            }),
            (Status::Ready, false) => added.push(reference),
            (status, owned) => paused.push(Paused {
                id: landing.id.clone(),
                status: status.clone(),
                owned,
            }),
        }
    }
    let in_new: BTreeSet<&str> = new.landings.iter().map(|l| l.id.as_str()).collect();
    let removed: Vec<String> = owned
        .iter()
        .filter(|id| !in_new.contains(id.as_str()))
        .map(|id| (*id).clone())
        .collect();
    let leaving: BTreeSet<String> = removed.iter().cloned().collect();
    let (retire, kept_packages) = fates(&leaving)?;

    let from = selection.layout.clone();
    let mut effects = Effects::none();
    if from.as_deref() != Some(to) {
        effects.push(
            EffectKind::LayoutChange,
            None,
            format!(
                "换布局：新增 {} 个落点，保留 {} 个，移除 {} 个",
                added.len(),
                kept.len(),
                removed.len()
            ),
        );
    }
    for item in retire.iter().filter(|r| r.fate == Fate::Release) {
        let path = item.path.to_str().map(str::to_owned);
        effects.push(
            EffectKind::Deletion,
            path,
            "不再有落点用到它，Continuo 以后不管这一份",
        );
        if let Some(entry) = item.entries.first() {
            if let Some(last) = effects.0.last_mut() {
                last.entry = Some(entry.clone());
            }
        }
    }

    let mut scope: Vec<String> = vec![to.to_owned()];
    scope.extend(added.iter().map(|t| t.id.clone()));
    scope.extend(removed.iter().cloned());
    scope.extend(
        kept.iter()
            .filter(|k| !k.changes.is_empty())
            .map(|k| k.target.id.clone()),
    );
    let before = digest_json(&(&from, owned.iter().collect::<Vec<_>>(), &retire))?;
    let operations = digest_json(&(&added, &kept, &removed, &paused, &retire, &new.notices))?;
    let binding =
        ConfirmationBinding::new("layout.select", scope, before, new.digest()?, operations);
    Ok(SwitchPreview {
        from,
        to: to.to_owned(),
        added,
        kept,
        removed,
        paused,
        retire,
        kept_packages,
        stale: new.notices.clone(),
        effects,
        digest: binding.digest()?,
        binding,
    })
}

fn differences(
    old: Option<&crate::v2::contract::ResolvedTarget>,
    new: Option<&crate::v2::contract::ResolvedTarget>,
) -> Vec<String> {
    let (Some(old), Some(new)) = (old, new) else {
        return vec![];
    };
    let mut changes = Vec::new();
    let mut note = |same: bool, name: &str| {
        if !same {
            changes.push(name.to_owned());
        }
    };
    note(old.agent == new.agent, "agent");
    note(old.home == new.home, "home");
    note(old.native_profile == new.native_profile, "native_profile");
    note(old.persona == new.persona, "persona");
    note(old.install == new.install, "install");
    note(old.extension == new.extension, "options");
    changes
}

/// The choices of this machine after switching, once the preview the person confirmed is still
/// exactly what a fresh preview gives. Write them with `select_in_local`.
pub fn select(
    view: &Reviewed<'_>,
    home: &Path,
    selection: &Selection,
    to: &str,
    ownership: &Ownership,
    rules: &Rules,
    expected: &str,
) -> Result<Selection> {
    let preview = preview_switch(view, home, selection, to, ownership, rules)?;
    if preview.digest != expected {
        return Err(Code::PlanChanged.err("the layout preview is stale; preview the switch again"));
    }
    selection.with_layout(to)
}
