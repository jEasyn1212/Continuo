//! Invert only the single note whose replacement explains the whole fragment.
//! No guessed splitting, imported file wrappers or expanded index lines.
use super::*;
use crate::{
    format_v1,
    v2::{effects::note_effects, secrets::sealed},
};
use serde_json::Value;

pub(super) struct Edit {
    pub id: String,
    body: String,
    sha256: String,
}

pub(super) fn identify(
    recorded: &Fragment,
    desired: &PlanOp,
    target: &ResolvedTarget,
    current: &OwnedRegion,
    change: &FileChange,
) -> Option<Edit> {
    // A generated on-demand skill is reversible only below its untouched
    // generated header. Never import that header into the note.
    if let (
        FileOp::WholeFile { content, .. },
        [s],
        Some(NodeState::File {
            content: bytes,
            mode,
        }),
        Some(NodeState::File { mode: expected, .. }),
    ) = (
        &desired.op,
        desired.sources.as_slice(),
        &change.before,
        &change.after,
    ) {
        if s.kind != EntryKind::Note
            || !is_id(&s.id)
            || recorded.sources.len() != 1
            || recorded.sources[0].kind != s.kind
            || recorded.sources[0].id != s.id
            || mode != expected
        {
            return None;
        }
        let note = target.on_demand.iter().find(|n| n.id == s.id)?;
        let original = std::str::from_utf8(content).ok()?;
        let header = original.split_once("\n---\n")?.0.to_owned() + "\n---\n";
        let body = std::str::from_utf8(bytes).ok()?.strip_prefix(&header)?;
        if body.trim().is_empty()
            || body.contains("<!-- continuo:")
            || redact::suspect(bytes).is_some()
        {
            return None;
        }
        let body = if note.body.ends_with('\n') {
            body
        } else {
            body.strip_suffix('\n')?
        };
        return Some(Edit {
            id: s.id.clone(),
            body: body.to_owned(),
            sha256: s.sha256.clone(),
        });
    }
    let text = current.text.as_deref()?;
    let rendered = match &desired.op {
        FileOp::MarkedBlock { body: Some(s), .. }
        | FileOp::StructKey {
            value: Some(Value::String(s)),
            ..
        } => s,
        _ => return None,
    };
    if !recorded
        .sources
        .iter()
        .map(|s| (s.kind, &s.id, s.layer))
        .eq(desired.sources.iter().map(|s| (s.kind, &s.id, s.layer)))
    {
        return None;
    }
    let mut edits = vec![];
    for source in &desired.sources {
        if source.kind != EntryKind::Note || !is_id(&source.id) {
            continue;
        }
        let Some(note) = target.always.iter().find(|n| n.id == source.id) else {
            continue;
        };
        let marker = format!("<!-- continuo:note {} -->\n", note.id);
        let mut original = note.body.clone();
        if !original.is_empty() && !original.ends_with('\n') {
            original.push('\n')
        }
        let (prefix, rest) = rendered.split_once(&marker)?;
        let suffix = rest.strip_prefix(&original)?;
        let Some(body) = text
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix(&marker))
            .and_then(|s| s.strip_suffix(suffix))
        else {
            continue;
        };
        if body.trim().is_empty()
            || body.contains("<!-- continuo:")
            || body == original
            || !body.ends_with('\n')
            || redact::suspect(body.as_bytes()).is_some()
        {
            continue;
        }
        // The renderer adds a newline to an unterminated note.
        let body = if !note.body.ends_with('\n') {
            body.strip_suffix('\n')?
        } else {
            body
        };
        edits.push(Edit {
            id: note.id.clone(),
            body: body.to_owned(),
            sha256: note.sha256.clone(),
        });
    }
    if edits.len() == 1 {
        edits.pop()
    } else {
        None
    }
}

impl Drift<'_> {
    pub(super) fn check_portable(&self, updated: &str) -> Result<()> {
        // A5 scans all committed bytes again. Reject local expansions before
        // returning a candidate for approval, even for a temporary HOME.
        if updated.contains(self.host.user_home().to_string_lossy().as_ref())
            || self
                .targets
                .iter()
                .any(|(_, t)| updated.contains(t.home.to_string_lossy().as_ref()))
            || updated.split_whitespace().any(|part| {
                let token = part.trim_start_matches(['@', '(', '[', '<', '"', '\'', '`']);
                token.starts_with('/')
                    || token.starts_with("~/")
                    || token.starts_with("file:/")
                    || token.as_bytes().get(1..3) == Some(b":\\")
            })
        {
            return Err(Code::Blocked.err("a local path cannot be reclaimed as note text"));
        }
        Ok(())
    }

    pub(super) fn reclaim(
        &self,
        region: &Region,
        edit: &Edit,
        change: &FileChange,
    ) -> Result<(RepoChangeset, Effects)> {
        let parent = self.staging.head()?.ok_or_else(stale)?;
        let path = format!("notes/{}.md", edit.id);
        sealed::refuse_reclaim(self.staging, &parent, &path)?;
        let bytes = self.staging.show(&parent, &path)?.ok_or_else(stale)?;
        let before = RepoEntry::of(&bytes, false);
        if before.sha256 != edit.sha256 {
            return Err(stale());
        }
        let original = std::str::from_utf8(&bytes).map_err(|_| stale())?;
        let (_, body) = format_v1::split_note(&path, &edit.id, original)?;
        let updated = original[..original.len() - body.len()].to_owned() + &edit.body;
        if format_v1::split_note(&path, &edit.id, &updated)?.1 != edit.body || original == updated {
            return Err(stale());
        }
        self.check_portable(&updated)?;
        let mut effects = Effects::none();
        let mut matched = false;
        let sha = sha256_hex(updated.as_bytes());
        for (instance, target) in self.targets {
            let mut next = target.clone();
            let mut affected = false;
            for note in next.always.iter_mut().filter(|n| n.id == edit.id) {
                if note.sha256 != edit.sha256 || note.body != body {
                    return Err(stale());
                }
                note.body.clone_from(&edit.body);
                note.sha256.clone_from(&sha);
                affected = true;
            }
            for note in next.on_demand.iter_mut().filter(|n| n.id == edit.id) {
                if note.sha256 != edit.sha256 || note.body != body {
                    return Err(stale());
                }
                note.body.clone_from(&edit.body);
                note.sha256.clone_from(&sha);
                affected = true;
            }
            if !affected {
                continue;
            }
            let result = self.host.render(instance, &next)?;
            if result.plan.blocked() {
                return Err(stale());
            }
            // Only what this note renders is shown (review B L4): the rest of each target is
            // rendered unchanged.
            effects
                .0
                .extend(result.plan.effects.0.into_iter().filter(|e| {
                    e.entry.as_deref() == Some(edit.id.as_str())
                        || (e.entry.is_none() && e.kind == EffectKind::Unknown)
                }));
            if target.id == region.target {
                let op = result
                    .plan
                    .ops
                    .iter()
                    .find(|p| p.op.path() == region.path && p.op.locator() == region.locator)
                    .ok_or_else(stale)?;
                let after = transforms::materialize(&op.op, change.before.as_ref())?;
                if after != change.before {
                    return Err(stale());
                }
                matched = true;
            }
        }
        if !matched {
            return Err(stale());
        }
        Ok((
            RepoChangeset {
                parent: Some(parent),
                message: format!("reclaim: note {}", edit.id),
                changes: vec![RepoFileChange {
                    path,
                    before: Some(before),
                    after: Some(RepoBlob::text(updated)),
                }],
            },
            // What the edit adds goes to every landing and device that uses the note, also when
            // this agent makes nothing of it.
            joined(
                note_effects(&edit.id, Some(body), Some(&edit.body)),
                effects,
            ),
        ))
    }
}
