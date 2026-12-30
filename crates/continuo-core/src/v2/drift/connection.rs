//! Literal connection changes only. A native server can contain credentials,
//! expanded variables or vendor options. Never copy a server object to the repo.
use super::*;
use crate::v2::{
    adapter::{manifest::DeclarativeAdapter, transforms::structured},
    compose::home,
    library::logical_digest,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) struct Edit {
    id: String,
    sha256: String,
    fields: Vec<(&'static str, Value, Value)>,
    current: String,
}

pub(super) fn identify(
    recorded: &Fragment,
    desired: &PlanOp,
    target: &ResolvedTarget,
    current: &OwnedRegion,
    adapter: &DeclarativeAdapter,
    instance: &Instance,
    warning: &mut Option<String>,
) -> Option<Edit> {
    use crate::v2::adapter::host::filter::{pasted_reference, PASTED_NAME};
    let (
        [s],
        [old],
        FileOp::StructKey {
            value: Some(value), ..
        },
    ) = (
        desired.sources.as_slice(),
        recorded.sources.as_slice(),
        &desired.op,
    )
    else {
        return None;
    };
    if s.kind != EntryKind::Mcp || !is_id(&s.id) || old.kind != s.kind || old.id != s.id {
        return None;
    }
    let mcp = target.mcp.iter().find(|m| m.id == s.id)?;
    let codec = adapter.mcp_codec(instance.version.as_deref())?;
    let actual: Value = serde_json::from_str(current.text.as_deref()?).ok()?;
    if let Some((key, _)) = actual
        .as_object()?
        .iter()
        .find(|(key, v)| pasted_reference(key, v, value.get(*key)))
    {
        *warning = Some(format!(
            "连接「{}」的 {key} 无法收回。{PASTED_NAME}。",
            s.id
        ));
        return None;
    }
    let mut trial = value.clone();
    let mut fields = vec![];
    for (key, native) in [
        ("url", Some(codec.http.url)),
        ("command", Some(codec.stdio.command)),
        ("args", Some(codec.stdio.args)),
        ("env", codec.stdio.env),
        ("cwd", codec.stdio.cwd),
    ] {
        let Some(native) = native else { continue };
        if actual.get(&native) == value.get(&native) {
            continue;
        }
        let before = mcp.fields.get(key)?;
        let after = actual.get(&native)?;
        if before != value.get(&native)? || before == after {
            return None;
        }
        let portable = |v: &Value| {
            v.as_str().is_some_and(|s| {
                (!s.contains('$') || crate::v2::adapter::host::filter::literal_ref(s))
                    && !s.starts_with('~')
                    && (key != "url"
                        || !(s.starts_with('/') || s.contains(":\\") || s.contains("file:/")))
                    && redact::suspect(s.as_bytes()).is_none()
            })
        };
        if key == "env" {
            let (before, after) = (before.as_object()?, after.as_object()?);
            if before.keys().ne(after.keys()) || !after.values().all(portable) {
                return None;
            }
        } else if !(portable(after) || (key == "args" && after.as_array()?.iter().all(portable))) {
            return None;
        }
        trial[&native] = after.clone();
        fields.push((key, before.clone(), after.clone()));
    }
    if fields.is_empty() || trial != actual {
        return None;
    }
    Some(Edit {
        id: s.id.clone(),
        sha256: s.sha256.clone(),
        fields,
        current: current.current.clone()?,
    })
}

/// `ResolvedMcp::sha256` of the connection file `path` with these bytes.
pub(crate) fn digest(path: &str, bytes: &[u8]) -> String {
    logical_digest(BTreeMap::from([(
        path,
        (false, Sha256::digest(bytes).into()),
    )]))
}

impl Drift<'_> {
    /// Only the host can distinguish a released credential from an ambiguous
    /// plaintext setting masked by read_owned. Use the approved landing for
    /// release evidence even when the proposed plan changes or removes it.
    pub(super) fn compare_connection(
        &self,
        op: &FileOp,
        fragment: &Fragment,
        scope: &InstanceScope,
        change: &FileChange,
        owned: &mut OwnedRegion,
    ) -> Result<()> {
        let FileOp::StructKey { path, pointer, .. } = op else {
            return Err(stale());
        };
        let paths = self.lock.paths();
        let live = crate::v2::effective::Ledger::load(paths, self.writer)?.ledger;
        let released = crate::v2::secrets::grants::Released::new(&live, self.host, paths, None);
        if released.evident(fragment) {
            let node = change.before.as_ref();
            if node.and_then(NodeState::mode) != Some(0o600)
                || transforms::fragment_sha256(op, node)? != owned.recorded
                || released.standing(path, fragment, node)?.is_empty()
            {
                return Err(stale());
            }
            // The original digest matches the approved release. Never pass
            // the unfiltered text into review or reclaim.
            owned.current.clone_from(&owned.recorded);
            return Ok(());
        }
        // Unreleased and revoked connections contain symbolic references.
        // Compare those as written, along with any approved plain settings.
        let rule = scope
            .fields
            .iter()
            .find(|r| r.path == *path)
            .ok_or_else(stale)?;
        let Some(NodeState::File { content, .. }) = &change.before else {
            return Err(stale());
        };
        let (digest, text) =
            crate::v2::adapter::host::filter::for_comparison(rule, content, pointer)?;
        owned.current = Some(digest);
        owned.text = text;
        Ok(())
    }

    pub(super) fn reclaim_connection(
        &self,
        region: &Region,
        edit: Edit,
    ) -> Result<(RepoChangeset, Effects)> {
        let home = self.host.user_home();
        let mut effects = Effects::none();
        let parent = self.staging.head()?.ok_or_else(stale)?;
        let path = format!("mcp/{}.toml", edit.id);
        let bytes = self.staging.show(&parent, &path)?.ok_or_else(stale)?;
        if digest(&path, &bytes) != edit.sha256 {
            return Err(stale());
        }
        let mut text = String::from_utf8(bytes).map_err(|_| stale())?;
        let before = RepoEntry::of(text.as_bytes(), false);
        for (key, old, new) in &edit.fields {
            let pointer = format!("/{key}");
            let mut prior =
                structured::extract(StructFormat::Toml, &text, &pointer)?.ok_or_else(stale)?;
            home::expand(key, &mut prior, home);
            if &prior != old {
                return Err(stale());
            }
            let mut stored = new.clone();
            for detail in home::fold(&edit.id, key, &mut stored, home)? {
                effects.push(EffectKind::McpConnection, Some(path.clone()), detail);
            }
            crate::v2::adapter::host::filter::review_edit(&edit.id, key, old, new, home)?;
            text = structured::apply(StructFormat::Toml, Some(&text), &pointer, Some(&stored))?
                .ok_or_else(stale)?;
        }
        if text.contains(self.host.user_home().to_string_lossy().as_ref()) {
            return Err(stale());
        }
        for (instance, target) in self.targets {
            let mut next = target.clone();
            let Some(mcp) = next.mcp.iter_mut().find(|m| m.id == edit.id) else {
                continue;
            };
            if mcp.sha256 != edit.sha256 {
                return Err(stale());
            }
            for (key, old, new) in &edit.fields {
                if mcp.fields.get(*key) != Some(old) {
                    return Err(stale());
                }
                mcp.fields[*key] = new.clone();
            }
            mcp.sha256 = digest(&path, text.as_bytes());
            let r = self.host.render(instance, &next)?;
            if r.plan.blocked() || !r.secrets.is_empty() {
                return Err(stale());
            }
            if target.id == region.target {
                let op = r
                    .plan
                    .ops
                    .iter()
                    .find(|p| p.op.path() == region.path && p.op.locator() == region.locator)
                    .ok_or_else(stale)?;
                let FileOp::StructKey {
                    value: Some(ref value),
                    ..
                } = op.op
                else {
                    return Err(stale());
                };
                if structured::canonical_digest(value)? != edit.current {
                    return Err(stale());
                }
            }
            // Only what this connection renders: the rest of each landing stays as it is.
            effects.extend(super::effects_of(r.plan.effects, &edit.id));
        }
        Ok((
            RepoChangeset {
                parent: Some(parent),
                message: format!("reclaim: connection {}", edit.id),
                changes: vec![RepoFileChange {
                    path,
                    before: Some(before),
                    after: Some(RepoBlob::text(text)),
                }],
            },
            effects,
        ))
    }
}
