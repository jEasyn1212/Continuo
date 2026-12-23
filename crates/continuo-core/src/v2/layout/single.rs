//! Layouts. A1 wrote the single-target part (`docs/m1-interfaces.md` § A1); B2 added the
//! full layout and the machine's own choices next to it.
//!
//! * `generate` and `resolve` (A1, unchanged): one `[[targets]]` binding plus the common set,
//!   refusing everything beyond batch 1. `service/` still calls them until D1 switches over.
//! * [`local`]: what `local.toml` chooses (layout, variables, disabled targets, persona and
//!   install overrides) and the comment-preserving edit that selects another layout.
//! * [`expand`]: every binding of the selected layout into its landings, with the three cases a
//!   machine meets: priorities, missing variables, a layout that was deleted.
//! * [`switch`]: preview of switching layouts (added, kept, removed) and the rule that a
//!   resource is only cleaned up when its last reader leaves.
//!
//! The submodules live below `single/` because `layout/mod.rs` belongs to the integrator; they
//! can move up one level when it is convenient.
use crate::{
    format_v1::{self, Install},
    v2::{
        contract::{
            redact, sha256_hex, Code, Layer, RepoBlob, RepoFileChange, ResolvedNote,
            ResolvedTarget, SkillInstall,
        },
        library::{check_id, Library},
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub mod expand;
pub mod local;
pub mod switch;

pub use expand::{
    expand, expand_layout, increment, list, Expansion, Landing, LayoutState, LayoutSummary, Notice,
    Role, Rules, Status,
};
pub use local::{select_in_local, Selection};
pub use switch::{
    can_release, preview_switch, preview_switch_with, readers, retire, retiring, select, Fate,
    Kept, Paused, Retire, SwitchPreview, TargetRef,
};

/// The one binding of a generated layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSpec {
    /// Binding ID (format-1 ID).
    pub id: String,
    /// Adapter ID, e.g. `claude-code`.
    pub agent: String,
    /// Portable root: `~/…` or `${var:name}/…`, never absolute.
    pub home: String,
}

/// Change that writes `layouts/<layout>.toml` with exactly one target.
pub fn generate(layout: &str, target: &TargetSpec) -> Result<RepoFileChange> {
    check_id(layout)?;
    check_id(&target.id)?;
    check_id(&target.agent)?;
    check_portable(&target.home, false)?;
    let text = format!(
        "[[targets]]\nid = \"{}\"\nagent = \"{}\"\nhome = {}\n",
        target.id,
        target.agent,
        toml_edit::Value::from(target.home.as_str())
    );
    Ok(RepoFileChange {
        path: format!("layouts/{layout}.toml"),
        before: None,
        after: Some(RepoBlob::text(text)),
    })
}

/// A root an import read, as a layout target: adapter ID, portable home and native profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedRoot {
    pub agent: String,
    /// Portable root: `~/…`, never absolute.
    pub home: String,
    pub native_profile: Option<String>,
}

/// Review B M1: `layouts/<layout>.toml` with one more `[[targets]]` per imported root the
/// layout does not bind yet (same agent, home and native profile), comments and order of the
/// existing text kept. A new target is named after its agent, then `<agent>-2`, `<agent>-3`, …
/// Returns the new text and the IDs added, or `None` when every root is bound already.
pub fn add_targets(
    layout: &str,
    existing: Option<&str>,
    roots: &[ImportedRoot],
) -> Result<Option<(String, Vec<String>)>> {
    check_id(layout)?;
    let path = format!("layouts/{layout}.toml");
    let mut ids = BTreeSet::new();
    let mut bound = BTreeSet::new();
    if let Some(text) = existing {
        let spec: format_v1::Layout = format_v1::parse(&path, text)?;
        for t in spec.targets {
            bound.insert((t.agent.clone(), t.home.clone(), t.native_profile.clone()));
            ids.insert(t.id);
        }
    }
    let mut doc: toml_edit::DocumentMut = existing
        .unwrap_or_default()
        .parse()
        .map_err(|_| Code::InvalidFormat.err(format!("{path}: invalid TOML")))?;
    let mut added = Vec::new();
    for root in roots {
        check_id(&root.agent)?;
        check_portable(&root.home, false)?;
        if let Some(profile) = &root.native_profile {
            check_id(profile)?;
        }
        let key = (
            root.agent.clone(),
            root.home.clone(),
            root.native_profile.clone(),
        );
        if !bound.insert(key) {
            continue;
        }
        let id = (1..)
            .map(|n| match n {
                1 => root.agent.clone(),
                n => format!("{}-{n}", root.agent),
            })
            .find(|id| !ids.contains(id))
            .expect("an unused ID");
        check_id(&id)?;
        ids.insert(id.clone());
        let mut table = toml_edit::Table::new();
        table.insert("id", toml_edit::value(id.as_str()));
        table.insert("agent", toml_edit::value(root.agent.as_str()));
        table.insert("home", toml_edit::value(root.home.as_str()));
        if let Some(profile) = &root.native_profile {
            table.insert("native_profile", toml_edit::value(profile.as_str()));
        }
        match doc.get_mut("targets") {
            None => {
                let mut array = toml_edit::ArrayOfTables::new();
                array.push(table);
                doc.insert("targets", toml_edit::Item::ArrayOfTables(array));
            }
            Some(toml_edit::Item::ArrayOfTables(array)) => array.push(table),
            Some(toml_edit::Item::Value(toml_edit::Value::Array(array))) => {
                array.push(table.into_inline_table());
            }
            Some(_) => return Err(Code::InvalidFormat.err(format!("{path}: targets"))),
        }
        added.push(id);
    }
    if added.is_empty() {
        return Ok(None);
    }
    let text = doc.to_string();
    let _: format_v1::Layout = format_v1::parse(&path, &text)?;
    Ok(Some((text, added)))
}

/// Expand the only target of `layouts/<layout>.toml` with the common set.
/// `home` expands `~/` and `${home}`; `vars` are `local.toml` overrides of layout `vars`.
/// The expanded root must not be a 0.7 data directory (callers check with `ServiceEnv`).
pub fn resolve(
    library: &Library,
    layout: &str,
    home: &Path,
    vars: &BTreeMap<String, String>,
) -> Result<ResolvedTarget> {
    library.check_identity()?;
    let spec = library.layout(layout)?;
    let [target] = spec.targets.as_slice() else {
        return Err(Code::Blocked.err("expected exactly one target"));
    };
    if target.native_profiles.is_some()
        || target.set.is_some()
        || !target.x.is_empty()
        || !spec.linked_skills.is_empty()
        || !spec.companions.is_empty()
    {
        return Err(Code::Blocked.err("unsupported layout features in single-target mode"));
    }
    check_id(&target.id)?;
    check_id(&target.agent)?;
    if let Some(profile) = &target.native_profile {
        check_id(profile)?;
    }
    let common = library
        .set(library.common())?
        .ok_or_else(|| Code::InvalidFormat.err("missing common set"))?;
    if !common.on_demand.is_empty()
        || !common.manual.is_empty()
        || !common.skills.is_empty()
        || !common.mcp.is_empty()
    {
        return Err(Code::Blocked.err("only resident notes are supported"));
    }
    let defaults = spec.skills.as_ref();
    let per_agent = defaults.and_then(|s| s.per_agent.as_ref());
    let install = target
        .install
        .as_ref()
        .or_else(|| per_agent?.get(&target.agent))
        .or_else(|| defaults?.install.as_ref());
    let home = expand_home(&target.home, home, spec.vars, vars)?;
    let mut always = Vec::new();
    let mut seen = BTreeSet::new();
    for id in &common.always {
        if !seen.insert(id) {
            continue;
        }
        let text = library
            .note(id)?
            .ok_or_else(|| Code::InvalidFormat.err(format!("missing note {id}")))?;
        // Host credential screen before anything reaches an adapter: batch 1 has no secret
        // handles, so a note that looks like it carries a credential is not rendered at all.
        if let Some(found) = redact::suspect(text.as_bytes()) {
            return Err(Code::Blocked
                .err("a note looks like it contains a credential; it is not rendered")
                .details(serde_json::json!({"note": id, "rule": found.rule})));
        }
        let (meta, body) = format_v1::split_note(&format!("notes/{id}.md"), id, &text)?;
        always.push(ResolvedNote {
            id: id.clone(),
            layer: Layer::Common,
            title: meta.title.unwrap_or_else(|| id.clone()),
            body: body.to_owned(),
            sha256: sha256_hex(text.as_bytes()),
        });
    }
    Ok(ResolvedTarget {
        layout: layout.into(),
        id: target.id.clone(),
        agent: target.agent.clone(),
        home,
        native_profile: target.native_profile.clone(),
        persona: None,
        install: match install {
            Some(Install::Copy) => SkillInstall::Copy,
            Some(Install::Symlink) | None => SkillInstall::Symlink,
        },
        always,
        on_demand: vec![],
        manual: vec![],
        skills: vec![],
        mcp: vec![],
        extension: Default::default(),
    })
}

pub(crate) fn variable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(crate) fn var_name(token: &str) -> Option<&str> {
    token
        .strip_prefix("${var:")?
        .strip_suffix('}')
        .filter(|name| variable(name))
}

fn check_portable(path: &str, allow_home: bool) -> Result<()> {
    let mut parts = path.split('/');
    let base = parts.next().unwrap_or_default();
    if !(base == "~" || (allow_home && base == "${home}") || var_name(base).is_some())
        || !path.contains('/')
        || path.contains(['\\', '\0', '\n', '\r'])
        || parts
            .any(|p| matches!(p, "" | "." | "..") || (p.contains("${") && var_name(p).is_none()))
    {
        return Err(Code::OutOfScope.err("expected a portable target home"));
    }
    Ok(())
}

/// Why a path could not be expanded. A variable without a value is not an error of the
/// layout: the target is "to set up" on this machine and nothing is written for it.
pub(crate) enum Fail {
    Missing(String),
    Other(crate::Error),
}

fn expand_home(
    path: &str,
    home: &Path,
    defaults: BTreeMap<String, String>,
    overrides: &BTreeMap<String, String>,
) -> Result<PathBuf> {
    expand_path(path, home, &defaults, overrides, true).map_err(|fail| match fail {
        Fail::Missing(_) => Code::Blocked.err("missing layout variable"),
        Fail::Other(err) => err,
    })
}

/// `absolute` is false only when a variable's own value is read: that value may be plain text.
pub(crate) fn expand_path(
    path: &str,
    home: &Path,
    defaults: &BTreeMap<String, String>,
    overrides: &BTreeMap<String, String>,
    absolute: bool,
) -> std::result::Result<PathBuf, Fail> {
    let other = Fail::Other;
    check_portable(path, true).map_err(other)?;
    if defaults.iter().any(|(name, value)| {
        !variable(name) || value.starts_with('/') || value.contains("${secret:")
    }) {
        return Err(other(Code::InvalidFormat.err("invalid layout variables")));
    }
    // Each frame is one variable being expanded. Only references still on the
    // stack form a cycle. The same value can be reused in other components.
    let mut stack = vec![(None, path.split('/'))];
    let mut resolved = PathBuf::new();
    while let Some((_, parts)) = stack.last_mut() {
        let Some(part) = parts.next() else {
            stack.pop();
            continue;
        };
        if let Some(name) = var_name(part) {
            if stack.iter().any(|(key, _)| *key == Some(name)) {
                return Err(other(Code::Blocked.err("cyclic layout variables")));
            }
            let value = overrides
                .get(name)
                .or_else(|| defaults.get(name))
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Fail::Missing(name.to_owned()))?;
            stack.push((Some(name), value.split('/')));
            continue;
        }
        let first = resolved.as_os_str().is_empty();
        match part {
            "~" | "${home}" if first => resolved.push(home),
            "" if first => resolved.push("/"), // absolute local override
            "" | "." | ".." => return Err(other(Code::OutOfScope.err("invalid path component"))),
            _ if part.contains("${") || part.contains(['\\', '\0', '\n', '\r', ':']) => {
                return Err(other(Code::OutOfScope.err("invalid target home")))
            }
            _ => resolved.push(part),
        }
        if resolved.as_os_str().len() > 65_536 {
            return Err(other(
                Code::TooLarge.err("expanded configuration path is too long"),
            ));
        }
    }
    if absolute && !resolved.is_absolute() {
        return Err(other(
            Code::OutOfScope.err("target home must expand to an absolute path"),
        ));
    }
    Ok(resolved)
}

#[cfg(test)]
mod import_targets {
    use super::*;

    fn root(agent: &str, home: &str) -> ImportedRoot {
        ImportedRoot {
            agent: agent.into(),
            home: home.into(),
            native_profile: None,
        }
    }

    #[test]
    fn imported_roots_become_targets_once_and_keep_the_existing_text() {
        let (text, ids) = add_targets(
            "default",
            None,
            &[root("claude-code", "~/.claude"), root("codex", "~/.codex")],
        )
        .unwrap()
        .unwrap();
        assert_eq!(ids, ["claude-code", "codex"]);
        let spec: format_v1::Layout = format_v1::parse("layouts/default.toml", &text).unwrap();
        assert_eq!(spec.targets.len(), 2);

        let existing = "# chosen by hand\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/work/.codex\" # work\n";
        let (text, ids) = add_targets(
            "default",
            Some(existing),
            &[
                root("codex", "~/work/.codex"),
                root("codex", "~/.codex"),
                root("hermes", "~/.hermes"),
                root("hermes", "~/.hermes"),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(ids, ["codex-2", "hermes"]);
        assert!(text.starts_with(existing), "{text}");
        assert!(
            add_targets("default", Some(&text), &[root("hermes", "~/.hermes")])
                .unwrap()
                .is_none()
        );
        assert!(add_targets("default", None, &[root("codex", "/abs/.codex")]).is_err());
    }
}
