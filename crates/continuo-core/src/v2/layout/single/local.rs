//! What this machine chose in `local.toml` that shapes layout expansion (format v1 section 4):
//! the selected layout, variable overrides, disabled targets, persona overrides and install
//! overrides. Everything else in `local.toml` (adapter trust, merge drivers, projects, auto
//! apply) belongs to other packages and is ignored here.
//!
//! Keys are expanded target IDs. An ID that the layout does not expand to is reported by
//! [`super::expand`] as stale, never dropped silently.
use super::variable;
use crate::{
    format_v1::{self, Install, Local},
    v2::contract::{is_id, redact, Code, SkillInstall},
    Result,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Selection {
    /// The layout this machine follows. `None` on a machine that has not chosen one yet.
    pub layout: Option<String>,
    /// Overrides of the layout's variables. Highest priority.
    pub vars: BTreeMap<String, String>,
    /// Targets paused on this machine. They keep their ownership and are not written.
    pub disabled: BTreeSet<String>,
    /// Target ID → persona set, replacing the layout's choice for that target.
    pub set_override: BTreeMap<String, String>,
    /// Target ID → install mode. Highest priority for skills.
    pub install: BTreeMap<String, SkillInstall>,
}

impl Selection {
    /// A machine that has chosen nothing yet; every override is empty.
    pub fn none() -> Self {
        Self::default()
    }

    /// Follow `layout` with no overrides.
    pub fn new(layout: &str) -> Result<Self> {
        check(layout)?;
        Ok(Self {
            layout: Some(layout.into()),
            ..Self::default()
        })
    }

    /// The same machine choices, following another layout.
    pub fn with_layout(&self, layout: &str) -> Result<Self> {
        check(layout)?;
        Ok(Self {
            layout: Some(layout.into()),
            ..self.clone()
        })
    }

    /// Read the choices out of `local.toml` text. Parse errors never quote the input.
    pub fn from_local_toml(text: &str) -> Result<Self> {
        let local: Local = format_v1::parse("local.toml", text)?;
        Self::from_local(&local)
    }

    pub fn from_local(local: &Local) -> Result<Self> {
        check(&local.layout)?;
        let selection = Self {
            layout: Some(local.layout.clone()),
            vars: local.vars.clone(),
            disabled: local.disabled.iter().cloned().collect(),
            set_override: local.set_override.clone(),
            install: local
                .skills
                .per_target
                .iter()
                .map(|(id, install)| {
                    (
                        id.clone(),
                        match install {
                            Install::Copy => SkillInstall::Copy,
                            Install::Symlink => SkillInstall::Symlink,
                        },
                    )
                })
                .collect(),
        };
        selection.validate()?;
        Ok(selection)
    }

    /// Shapes only: IDs and variable names are format-1 names and no variable value looks like
    /// a credential. Whether an ID exists in a layout is [`super::expand`]'s to report.
    pub fn validate(&self) -> Result<()> {
        let bad = |what: &str| Code::InvalidFormat.err(format!("local.toml: invalid {what}"));
        if let Some(layout) = &self.layout {
            check(layout)?;
        }
        let all = |what: &str, ok: fn(&str) -> bool, mut ids: Vec<&String>| {
            ids.drain(..)
                .all(|id| ok(id))
                .then_some(())
                .ok_or_else(|| bad(what))
        };
        all("disabled target", target_id, self.disabled.iter().collect())?;
        all(
            "set_override target",
            target_id,
            self.set_override.keys().collect(),
        )?;
        all(
            "set_override persona",
            is_id,
            self.set_override.values().collect(),
        )?;
        all(
            "skills.per_target target",
            target_id,
            self.install.keys().collect(),
        )?;
        for (name, value) in &self.vars {
            if !variable(name) {
                return Err(bad("variable name"));
            }
            // Values are paths or plain settings; a credential never belongs here.
            if value.contains("${secret:") || redact::suspect(value.as_bytes()).is_some() {
                return Err(Code::Blocked
                    .err("a local variable looks like a credential; nothing is expanded")
                    .details(serde_json::json!({"variable": name})));
            }
        }
        Ok(())
    }
}

/// A binding ID, or `<binding>/<profile>` for one native profile of a binding.
fn target_id(id: &str) -> bool {
    match id.split_once('/') {
        Some((binding, profile)) => is_id(binding) && is_id(profile),
        None => is_id(id),
    }
}

fn check(layout: &str) -> Result<()> {
    if is_id(layout) {
        Ok(())
    } else {
        Err(Code::InvalidFormat.err("invalid layout ID"))
    }
}

/// `local.toml` text with its top-level `layout` replaced and everything else (comments,
/// order, other keys) kept byte for byte. The result must still read back as the same choices
/// with only the layout changed, or nothing is returned.
pub fn select_in_local(text: &str, layout: &str) -> Result<String> {
    check(layout)?;
    let before = Selection::from_local_toml(text)?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|_| Code::InvalidFormat.err("local.toml: invalid TOML"))?;
    let slot = doc
        .get_mut("layout")
        .filter(|item| item.is_str())
        .ok_or_else(|| Code::InvalidFormat.err("local.toml: missing layout"))?;
    // Keep the key's own spacing and trailing comment.
    let decor = slot.as_value().map(|v| v.decor().clone());
    *slot = toml_edit::value(layout);
    if let (Some(decor), Some(value)) = (decor, slot.as_value_mut()) {
        *value.decor_mut() = decor;
    }
    let out = doc.to_string();
    if Selection::from_local_toml(&out)? != before.with_layout(layout)? {
        return Err(Code::Internal.err("local.toml edit changed more than the layout"));
    }
    Ok(out)
}

/// `local.toml` text with these variables set, or removed (`None`: the layout's default counts
/// again), and everything else kept byte for byte. As with [`select_in_local`], the result must
/// read back as the same choices with only these variables changed.
pub fn set_vars_in_local(text: &str, changes: &BTreeMap<String, Option<String>>) -> Result<String> {
    let mut want = Selection::from_local_toml(text)?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|_| Code::InvalidFormat.err("local.toml: invalid TOML"))?;
    for (name, value) in changes {
        let known = want.vars.get(name);
        if known == value.as_ref() {
            continue;
        }
        let table = doc
            .entry("vars")
            .or_insert_with(toml_edit::table)
            .as_table_like_mut()
            .ok_or_else(|| Code::InvalidFormat.err("local.toml: invalid vars"))?;
        match value {
            None => {
                table.remove(name);
                want.vars.remove(name);
            }
            Some(value) => {
                let mut new = toml_edit::Value::from(value.as_str());
                match table.get_mut(name) {
                    // Keep the line's own spacing and trailing comment.
                    Some(slot) => {
                        if let Some(old) = slot.as_value() {
                            *new.decor_mut() = old.decor().clone();
                        }
                        *slot = toml_edit::Item::Value(new);
                    }
                    None => {
                        table.insert(name, toml_edit::Item::Value(new));
                    }
                }
                want.vars.insert(name.clone(), value.clone());
            }
        }
    }
    want.validate()?;
    let out = doc.to_string();
    if Selection::from_local_toml(&out)? != want {
        return Err(Code::Internal.err("local.toml edit changed more than the variables"));
    }
    Ok(out)
}
