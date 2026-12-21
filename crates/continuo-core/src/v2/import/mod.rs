//! A4 · read-only import and review (`docs/m1-interfaces.md` § A4).
//!
//! Scans the chosen root through the adapter and the host's `ReadOnlyView`, shows sources,
//! repository targets and content digests, and on commit hands over only a `RepoChangeset`
//! (for A5). Native files are never written. The preview digest covers the source bytes, the
//! library state, the selection and `parent`, so any change after the preview makes `commit`
//! fail with `plan_changed`. Items carry their effects; batch 1 imports none that have any.
pub mod batch;
use crate::{
    v2::{
        contract::{
            api::{ImportPreview, ImportPreviewItem, RepoFileSummary},
            digest_json, is_id, sha256_hex, Adapter, Code, Column, Effect, EffectKind, Effects,
            EntryKind, ImportClass, ImportContent, ImportItem, Instance, NodeKind, PathScope,
            ReadOnlyView, RepoChangeset, RepoFileChange, ScopedView, SkipReason, Skipped, Stat,
        },
        layout::single::{self, TargetSpec},
        library::Library,
    },
    Result,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

/// Everything one import reads. Built by the service (A6).
pub struct ImportRequest<'a> {
    pub library: &'a Library,
    pub adapter: &'a dyn Adapter,
    pub instance: &'a Instance,
    /// Built by the host from `adapter.scope(instance).read` (and its field rules).
    pub view: &'a dyn ReadOnlyView,
    /// Staging `main` at preview time; becomes `RepoChangeset::parent`.
    pub parent: Option<&'a str>,
    /// User home, to store the root as a portable `~/…` path in the generated layout.
    pub home: &'a Path,
    /// Layout to create when the library has none yet (batch 1: one target per layout).
    pub layout: &'a str,
    /// Limit to these proposed IDs; `None` means everything importable.
    pub select: Option<&'a [String]>,
    /// Layout IDs in the reviewed `parent` tree, as the host read them from the staging
    /// repository (A6). The selected layout is generated unless it is among them; an
    /// untracked file in the active worktree never counts. `None` falls back to the library
    /// directory (tests without Git).
    pub layouts: Option<&'a [String]>,
}

/// Build the review: items, skipped things and the exact repository change set.
pub fn preview(request: &ImportRequest) -> Result<ImportPreview> {
    Ok(review(request)?.0)
}

/// Recompute the preview, require `expected == preview.digest` (else `plan_changed`), and
/// return exactly its change set.
pub fn commit(request: &ImportRequest, expected: &str) -> Result<RepoChangeset> {
    let (preview, changes) = review(request)?;
    if preview.digest != expected {
        return Err(Code::PlanChanged.err("import changed since preview; preview again"));
    }
    // The batch-1 commit API returns only repository bytes, without the effect report.
    if !preview.effects.is_empty() {
        return Err(Code::Blocked.err("import contains unsupported effects"));
    }
    Ok(changes)
}

// A file may yield no item (e.g. whitespace only). Bind those bytes too, without
// reopening the path or reading anything the adapter didn't ask the host for. The node kind
// and permission bits are bound with the bytes: a chmod after the preview changes the digest.
struct ReviewView<'a> {
    inner: &'a dyn ReadOnlyView,
    reads: RefCell<Vec<(PathBuf, String, Option<NodeKind>, u32)>>,
}

impl ReadOnlyView for ReviewView<'_> {
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        let bytes = self.inner.read(path)?;
        if let Some(content) = &bytes {
            let stat = self.inner.stat(path)?;
            self.reads.borrow_mut().push((
                path.to_owned(),
                sha256_hex(content),
                stat.as_ref().map(|s| s.kind),
                stat.map_or(0, |s| s.mode),
            ));
        }
        Ok(bytes)
    }

    fn stat(&self, path: &Path) -> Result<Option<Stat>> {
        self.inner.stat(path)
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>> {
        self.inner.list(dir)
    }
}

fn review(request: &ImportRequest) -> Result<(ImportPreview, RepoChangeset)> {
    let root = &request.instance.home;
    let relative = PathScope::new(request.home)
        .relative(root)
        .filter(|s| !s.is_empty() && !s.contains("${"))
        .ok_or_else(|| Code::Blocked.err("configuration root must be under home"))?;
    let library = request.library;
    library.check_identity()?;
    let view = ReviewView {
        inner: request.view,
        reads: RefCell::default(),
    };
    let found = request.adapter.import(request.instance, &view)?;
    // Batch 1 imports no executable source: the execute bit is an effect of its own.
    let executable: Vec<PathBuf> = view
        .reads
        .borrow()
        .iter()
        .filter(|(_, _, kind, mode)| *kind == Some(NodeKind::File) && mode & 0o111 != 0)
        .map(|(path, ..)| path.clone())
        .collect();
    let mut preview = ImportPreview {
        digest: String::new(),
        agent: found.agent,
        root: found.home,
        parent: request.parent.map(str::to_owned),
        items: Vec::new(),
        effects: Effects::none(),
        skipped: found.skipped,
        changes: Vec::new(),
    };
    let mut notes = Vec::new();
    let mut sources = Vec::new();
    for mut item in found.items {
        if executable.contains(&item.source.path) {
            item.effects.0.push(Effect {
                kind: EffectKind::ExecutableBit,
                path: Some(item.source.path.display().to_string()),
                entry: Some(item.id.clone()),
                detail: "the source file is executable".into(),
            });
        }
        sources.push(item.source.clone());
        preview.effects.extend(item.effects.clone());
        let skip = match item.class {
            ImportClass::Managed => Some((SkipReason::Unsupported, "already managed by Continuo")),
            ImportClass::OtherTool => Some((SkipReason::OtherTool, "managed by another tool")),
            ImportClass::External => None,
        };
        if let Some((reason, detail)) = skip {
            preview.skipped.push(Skipped {
                path: item.source.path,
                reason,
                detail: detail.into(),
            });
            continue;
        }
        if request.select.is_some_and(|ids| !ids.contains(&item.id)) {
            continue;
        }
        if let Some(change) = review_note(library, item, &mut preview)? {
            notes.push(change);
        }
    }
    let changes = changeset(request, &preview.agent, &relative, notes)?;
    preview.changes = changes
        .changes
        .iter()
        .map(|file| RepoFileSummary {
            path: file.path.clone(),
            before: file.before.as_ref().map(|entry| entry.sha256.clone()),
            after: file.after.as_ref().map(|blob| sha256_hex(&blob.content)),
        })
        .collect();
    // Hash the review before filling its own digest. Include skipped and unselected
    // sources as well as the exact repository bytes, modes and staging parent.
    preview.digest = digest_json(&(
        library.repo_id(),
        library.common(),
        request.instance,
        request.home,
        request.layout,
        request.select,
        request.layouts,
        view.reads.into_inner(),
        sources,
        &preview,
        &changes,
    ))?;
    Ok((preview, changes))
}

fn review_note(
    library: &Library,
    item: ImportItem,
    preview: &mut ImportPreview,
) -> Result<Option<(String, RepoFileChange)>> {
    let (EntryKind::Note, ImportContent::Note { markdown }) = (item.kind, item.content) else {
        return Err(Code::Blocked.err("only note imports are supported"));
    };
    let mut row = ImportPreviewItem {
        kind: item.kind,
        target: format!("notes/{}.md", item.id),
        id: item.id,
        source: item.source,
        sha256: sha256_hex(markdown.as_bytes()),
        column: item.column,
    };
    if !item.secrets.is_empty() || !item.effects.is_empty() {
        if !matches!(row.column, Column::Attention { .. }) {
            row.column = Column::Attention {
                reason: "contains secrets or unsupported effects".into(),
            };
        }
        preview.items.push(row);
        return Ok(None);
    }
    let change = library.put_note(&row.id, &markdown)?;
    if let Some(existing) = &change.before {
        if existing.sha256 == row.sha256 {
            preview.skipped.push(Skipped {
                path: row.source.path,
                reason: SkipReason::Unsupported,
                detail: "identical note already present".into(),
            });
        } else {
            row.column = Column::Attention {
                reason: "note ID already has different content".into(),
            };
            preview.items.push(row);
        }
        return Ok(None);
    }
    let import = (row.column == Column::Common).then(|| (row.id.clone(), change));
    preview.items.push(row);
    Ok(import)
}

fn changeset(
    request: &ImportRequest,
    agent: &str,
    relative: &str,
    notes: Vec<(String, RepoFileChange)>,
) -> Result<RepoChangeset> {
    let count = notes.len();
    let mut changes = Vec::new();
    if count > 0 {
        let library = request.library;
        let mut common = library
            .set(library.common())?
            .ok_or_else(|| Code::InvalidFormat.err("missing common set"))?;
        for (id, note) in notes {
            if !common.always.contains(&id) {
                common.always.push(id);
            }
            changes.push(note);
        }
        changes.push(library.put_set(library.common(), &common)?);
        let has_layout = match request.layouts {
            Some(layouts) => layouts.iter().any(|l| l == request.layout),
            None => has_layout(library)?,
        };
        if !has_layout {
            changes.push(single::generate(
                request.layout,
                &TargetSpec {
                    id: agent.into(),
                    agent: agent.into(),
                    home: format!("~/{relative}"),
                },
            )?);
        }
    }
    let noun = if count == 1 { "note" } else { "notes" };
    Ok(RepoChangeset {
        message: format!("import: {agent} ({count} {noun})"),
        parent: request.parent.map(str::to_owned),
        changes,
    })
}

// Untracked neighbours (for example .DS_Store) are not layouts.
fn has_layout(library: &Library) -> Result<bool> {
    let view = ScopedView::new(&[PathScope::new(library.root()).tree("layouts")])?;
    let names = view.list(&library.root().join("layouts"))?;
    Ok(names
        .iter()
        .any(|name| name.strip_suffix(".toml").is_some_and(is_id)))
}
