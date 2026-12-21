//! A1 · single-target layout (`docs/m1-interfaces.md` § A1).
//!
//! Generates a layout with one `[[targets]]` binding and expands it with the common set into one
//! `ResolvedTarget` for A2 (render), A4 (import) and A6 (plan/apply). Anything beyond batch 1 is
//! refused, not guessed: a missing entry, a wrong repository, several targets, `native_profiles`,
//! a persona set, skills, MCP or encrypted notes → `blocked` or `invalid_format_v1`.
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

fn variable(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn var_name(token: &str) -> Option<&str> {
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

fn expand_home(
    path: &str,
    home: &Path,
    defaults: BTreeMap<String, String>,
    overrides: &BTreeMap<String, String>,
) -> Result<PathBuf> {
    check_portable(path, true)?;
    if defaults.iter().any(|(name, value)| {
        !variable(name) || value.starts_with('/') || value.contains("${secret:")
    }) {
        return Err(Code::InvalidFormat.err("invalid layout variables"));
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
                return Err(Code::Blocked.err("cyclic layout variables"));
            }
            let value = overrides
                .get(name)
                .or_else(|| defaults.get(name))
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Code::Blocked.err("missing layout variable"))?;
            stack.push((Some(name), value.split('/')));
            continue;
        }
        let first = resolved.as_os_str().is_empty();
        match part {
            "~" | "${home}" if first => resolved.push(home),
            "" if first => resolved.push("/"), // absolute local override
            "" | "." | ".." => return Err(Code::OutOfScope.err("invalid path component")),
            _ if part.contains("${") || part.contains(['\\', '\0', '\n', '\r', ':']) => {
                return Err(Code::OutOfScope.err("invalid target home"))
            }
            _ => resolved.push(part),
        }
        if resolved.as_os_str().len() > 65_536 {
            return Err(Code::TooLarge.err("expanded configuration path is too long"));
        }
    }
    if !resolved.is_absolute() {
        return Err(Code::OutOfScope.err("target home must expand to an absolute path"));
    }
    Ok(resolved)
}
