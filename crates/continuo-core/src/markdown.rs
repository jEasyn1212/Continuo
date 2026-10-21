//! Markdown source files and immutable causal versions; SQLite is a rebuildable content index.
use crate::{
    model::{Event, KINDS},
    store::{private_permissions, Store},
    Error, Result,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

const FORMAT: &str = "continuo-markdown/v1";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    event: Event,
    body_field: Option<String>,
}
#[derive(Default, Serialize, Deserialize)]
struct History {
    format: String,
    versions: BTreeMap<String, String>,
}
#[derive(Default, Serialize, Deserialize)]
struct Working {
    files: BTreeMap<String, String>,
}
pub(crate) fn directory(kind: &str) -> Result<&'static str> {
    Ok(match kind {
        "identity" => "identities",
        "prompt" => "prompts",
        "reference" => "references",
        "preset" => "presets",
        "workspace" => "workspaces",
        "capability" => "capabilities",
        "task" => "tasks",
        "mcp" => "mcps",
        "session" => "sessions",
        "device" => "devices",
        _ => return Err(Error::new("invalid_kind", "Unknown Markdown kind")),
    })
}
fn body_key(kind: &str) -> &'static str {
    match kind {
        "identity" | "workspace" => "instructions",
        "prompt" | "reference" | "capability" => "body",
        "task" => "goal",
        "session" => "summary",
        _ => "description",
    }
}
fn hash(text: &[u8]) -> String {
    format!("{:x}", Sha256::digest(text))
}
fn root(store: &Store) -> Result<PathBuf> {
    Ok(fs::canonicalize(&store.data_dir)?)
}
fn internal(store: &Store, name: &str) -> Result<PathBuf> {
    Ok(root(store)?.join(".continuo").join(name))
}
fn safe(root: &Path, path: &Path) -> Result<()> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| Error::new("unsafe_markdown_path", "Path must be inside this vault"))?;
    let mut current = root.to_path_buf();
    for part in rel.components() {
        if !matches!(part, std::path::Component::Normal(_)) {
            return Err(Error::new("unsafe_markdown_path", "No path traversal"));
        }
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(m) => {
                if m.file_type().is_symlink()
                    || (!m.is_dir() && !m.is_file())
                    || (!m.is_dir() && current != path)
                {
                    return Err(Error::new(
                        "unsafe_markdown_path",
                        "Markdown paths must not contain symlinks or special files",
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if m.is_file() && m.nlink() != 1 {
                        return Err(Error::new(
                            "unsafe_markdown_path",
                            "Hard-linked files are not supported",
                        ));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
fn read(root: &Path, path: &Path) -> Result<Option<String>> {
    safe(root, path)?;
    match fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(m)
            if !m.is_file()
                || m.len()
                    > if matches!(
                        path.file_name().and_then(|n| n.to_str()),
                        Some("history.json" | "working.json" | "local-state.json")
                    ) {
                        64 * 1024 * 1024
                    } else {
                        2 * 1024 * 1024
                    } =>
        {
            Err(Error::new(
                "invalid_markdown_file",
                "Expected a UTF-8 file up to 2 MiB",
            ))
        }
        Ok(_) => Ok(Some(fs::read_to_string(path)?)),
    }
}
fn atomic(root: &Path, path: &Path, text: &str) -> Result<()> {
    safe(root, path)?;
    let parent = path
        .parent()
        .ok_or_else(|| Error::new("unsafe_markdown_path", "Missing parent"))?;
    fs::create_dir_all(parent)?;
    private_permissions(parent, true)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    private_permissions(file.path(), false)?;
    safe(root, path)?;
    file.persist(path)
        .map_err(|e| Error::new("markdown_write_failed", e.to_string()))?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}
pub(crate) fn lock(store: &Store) -> Result<fs::File> {
    let r = root(store)?;
    let path = r.join("markdown.lock");
    safe(&r, &path)?;
    let f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    private_permissions(&path, false)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match f.try_lock_exclusive() {
            Ok(()) => return Ok(f),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                return Err(Error::new(
                    "markdown_busy",
                    "Another file operation is active; retry shortly",
                ))
            }
            Err(e) => return Err(e.into()),
        }
    }
}
pub fn encode(event: &Event) -> Result<String> {
    let mut e = event.clone();
    let key = body_key(&e.kind);
    let body = e.data.get(key).and_then(Value::as_str).map(str::to_owned);
    if body.is_some() {
        e.data.as_object_mut().unwrap().remove(key);
    }
    let d = Document {
        format: FORMAT.into(),
        event: e,
        body_field: body.as_ref().map(|_| key.into()),
    };
    // JSON is a YAML subset. Keep a precisely parseable front matter without
    // reinterpreting dates, implicit booleans, custom tags or arbitrary YAML.
    Ok(format!(
        "---\n{}\n---\n{}",
        serde_json::to_string_pretty(&d)?,
        body.unwrap_or_default()
    ))
}
pub fn decode(text: &str) -> Result<Event> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (text, delimiter) = if let Some(text) = text.strip_prefix("---\r\n") {
        (text, "\r\n---\r\n")
    } else {
        (
            text.strip_prefix("---\n").ok_or_else(|| {
                Error::new(
                    "invalid_markdown",
                    "Continuo Markdown requires JSON-compatible front matter",
                )
            })?,
            "\n---\n",
        )
    };
    let (header, body) = text
        .split_once(delimiter)
        .ok_or_else(|| Error::new("invalid_markdown", "Front matter terminator is missing"))?;
    let mut d: Document = serde_json::from_str(header)
        .map_err(|e| Error::new("invalid_markdown", format!("Invalid front matter: {e}")))?;
    if d.format != FORMAT {
        return Err(Error::new(
            "unsupported_markdown",
            "Unsupported Markdown format",
        ));
    }
    if let Some(key) = d.body_field {
        if key != body_key(&d.event.kind) || d.event.data.get(&key).is_some() {
            return Err(Error::new(
                "invalid_markdown",
                "Unexpected or duplicate body field",
            ));
        }
        d.event
            .data
            .as_object_mut()
            .ok_or_else(|| Error::new("invalid_markdown", "Data must be an object"))?
            .insert(key, json!(body));
    } else if !body.is_empty() {
        return Err(Error::new(
            "invalid_markdown",
            "Specify the body field before adding Markdown text",
        ));
    }
    d.event.validate()?;
    Ok(d.event)
}
fn history(store: &Store) -> Result<History> {
    let r = root(store)?;
    let text = read(&r, &internal(store, "history.json")?)?.ok_or_else(|| {
        Error::new(
            "markdown_history_missing",
            "Markdown history manifest is missing",
        )
    })?;
    let h: History = serde_json::from_str(&text)?;
    if h.format != FORMAT {
        return Err(Error::new(
            "unsupported_markdown",
            "Unsupported Markdown vault",
        ));
    }
    Ok(h)
}
pub(crate) fn publish(store: &Store, events: &[Event]) -> Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    let r = root(store)?;
    let mut h = if internal(store, "history.json")?.exists() {
        history(store)?
    } else {
        History {
            format: FORMAT.into(),
            versions: BTreeMap::new(),
        }
    };
    for e in events {
        e.validate()?;
        let text = encode(e)?;
        let checksum = hash(text.as_bytes());
        if let Some(old) = h.versions.get(&e.revision) {
            if old != &checksum {
                return Err(Error::new(
                    "event_collision",
                    "Markdown revision has different content",
                ));
            }
        } else {
            let p = internal(store, &format!("history/{}.md", e.revision))?;
            if let Some(old) = read(&r, &p)? {
                if old != text {
                    return Err(Error::new(
                        "event_collision",
                        "Uncommitted Markdown version has different content",
                    ));
                }
            } else {
                atomic(&r, &p, &text)?;
            }
            h.versions.insert(e.revision.clone(), checksum);
        }
    }
    // The atomic manifest is the commit point for the entire causal batch.
    atomic(
        &r,
        &internal(store, "history.json")?,
        &serde_json::to_string_pretty(&h)?,
    )
}
fn versions(store: &Store) -> Result<Vec<Event>> {
    let r = root(store)?;
    let mut result = vec![];
    for (revision, checksum) in history(store)?.versions {
        if Uuid::parse_str(&revision)
            .ok()
            .map(|v| v.to_string())
            .as_ref()
            != Some(&revision)
        {
            return Err(Error::new(
                "invalid_markdown_history",
                "Invalid revision key",
            ));
        }
        let path = internal(store, &format!("history/{revision}.md"))?;
        let text = read(&r, &path)?.ok_or_else(|| {
            Error::new(
                "markdown_history_missing",
                format!("Missing immutable version {revision}"),
            )
        })?;
        if hash(text.as_bytes()) != checksum {
            return Err(Error::new(
                "markdown_history_modified",
                format!("Immutable version {revision} changed; edit the working .md instead"),
            ));
        }
        let e = decode(&text)?;
        if e.revision != revision {
            return Err(Error::new(
                "invalid_markdown_history",
                "Revision filename and contents differ",
            ));
        }
        result.push(e);
    }
    Ok(result)
}
fn working(store: &Store) -> Result<Working> {
    let r = root(store)?;
    Ok(read(&r, &internal(store, "working.json")?)?
        .map(|v| serde_json::from_str(&v))
        .transpose()?
        .unwrap_or_default())
}
fn scan(store: &Store) -> Result<BTreeMap<String, (String, Event)>> {
    let r = root(store)?;
    let mut files = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for kind in KINDS {
        let dir = r.join(directory(kind)?);
        safe(&r, &dir)?;
        if !dir.exists() {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let text = read(&r, &path)?.ok_or_else(|| {
                Error::new(
                    "markdown_changed",
                    "A source file disappeared during reading",
                )
            })?;
            let e = decode(&text)
                .map_err(|e| Error::new(&e.code, format!("{}: {}", path.display(), e.message)))?;
            if e.kind != kind {
                return Err(Error::new(
                    "markdown_kind_mismatch",
                    "Move the file into its matching kind directory",
                ));
            }
            if !seen.insert((e.entity_id.clone(), e.revision.clone())) {
                return Err(Error::new(
                    "markdown_duplicate",
                    "Duplicate source ID/version; keep backup copies outside source directories",
                ));
            }
            let relative = path
                .strip_prefix(&r)
                .unwrap()
                .to_str()
                .ok_or_else(|| Error::new("invalid_markdown_path", "UTF-8 filenames are required"))?
                .to_owned();
            files.insert(relative, (text, e));
        }
    }
    Ok(files)
}
fn unchanged_identity(a: &Event, b: &Event) -> bool {
    a.schema_version == b.schema_version
        && a.revision == b.revision
        && a.entity_id == b.entity_id
        && a.kind == b.kind
        && a.parents == b.parents
        && a.device_id == b.device_id
        && a.timestamp_ms == b.timestamp_ms
}
pub(crate) fn initialize_locked(store: &Store) -> Result<()> {
    let r = root(store)?;
    let path = internal(store, "history.json")?;
    if !path.exists() {
        // Only an existing Continuo data directory is upgraded. No agent home
        // or reference project is inspected or imported.
        for kind in KINDS {
            let d = r.join(directory(kind)?);
            safe(&r, &d)?;
            if d.exists() && fs::read_dir(&d)?.next().is_some() {
                return Err(Error::new(
                    "markdown_migration_collision",
                    "Existing source files need an explicit import, not an automatic overwrite",
                ));
            }
        }
        let legacy = store.events()?;
        store.validate_import(&[])?;
        if legacy.is_empty() {
            atomic(
                &r,
                &path,
                &serde_json::to_string_pretty(&History {
                    format: FORMAT.into(),
                    versions: BTreeMap::new(),
                })?,
            )?;
        } else {
            publish(store, &legacy)?;
        }
    }
    refresh_locked(store)?;
    flush_metadata_locked(store)
}
pub(crate) fn refresh_locked(store: &Store) -> Result<()> {
    let events = versions(store)?;
    // Validate from an empty graph, independently of any cached SQLite payload.
    store.rebuild_markdown_index(&events)?;
    let base: BTreeMap<_, _> = events.iter().map(|e| (e.revision.clone(), e)).collect();
    let heads = store.list(None, true)?;
    let active: BTreeSet<_> = heads
        .iter()
        .flat_map(|e| {
            e.heads
                .iter()
                .filter(|h| !h.deleted)
                .map(|h| h.revision.clone())
        })
        .collect();
    let old_working = working(store)?;
    let files = scan(store)?;
    let mut incoming = vec![];
    for (path, (_, edited)) in &files {
        if let Some(original) = base.get(&edited.revision) {
            if !unchanged_identity(original, edited) {
                return Err(Error::new("markdown_identity_changed","Keep ID, kind, revision and causal fields unchanged; edit name, data or Markdown body"));
            }
            if *original != edited {
                incoming.push(store.markdown_event(edited, vec![original.revision.clone()])?);
            } else if !edited.deleted && !old_working.files.contains_key(path) {
                if let Some(view) = heads
                    .iter()
                    .find(|v| v.id == edited.entity_id && !v.conflicted && v.heads[0].deleted)
                {
                    incoming
                        .push(store.markdown_event(edited, vec![view.heads[0].revision.clone()])?);
                }
            }
        } else {
            if !edited.parents.is_empty() {
                return Err(Error::new(
                    "markdown_history_missing",
                    "An imported file with parents requires its complete vault history",
                ));
            }
            if heads.iter().any(|h| h.id == edited.entity_id) {
                return Err(Error::new(
                    "markdown_duplicate",
                    "Unknown revision for an existing ID",
                ));
            }
            incoming.push(store.markdown_event(edited, vec![])?);
        }
    }
    for (path, revision) in &old_working.files {
        if !files.contains_key(path)
            && active.contains(revision)
            && !files.values().any(|(_, e)| e.revision == *revision)
        {
            let mut e = (*base.get(revision).ok_or_else(|| {
                Error::new("markdown_history_missing", "Working baseline is missing")
            })?)
            .clone();
            e.deleted = true;
            incoming.push(store.markdown_event(&e, vec![revision.clone()])?);
        }
    }
    // Reject editor races before publishing a new history batch.
    for (path, (text, _)) in &files {
        if read(&root(store)?, &root(store)?.join(path))?.as_deref() != Some(text.as_str()) {
            return Err(Error::new(
                "markdown_changed",
                "Source changed during reconciliation; retry",
            ));
        }
    }
    if !incoming.is_empty() {
        store.import_markdown_edits(&incoming)?;
    }
    materialize_locked(store, &files, &old_working)
}
pub(crate) fn finish_locked(store: &Store) -> Result<()> {
    let files = scan(store)?;
    let old = working(store)?;
    // An external edit after the initial reconciliation is retained as a
    // concurrent child, never overwritten by a late API save.
    let base: BTreeMap<_, _> = versions(store)?
        .into_iter()
        .map(|e| (e.revision.clone(), e))
        .collect();
    let mut edited = vec![];
    for (_, e) in files.values() {
        if let Some(b) = base.get(&e.revision) {
            if !unchanged_identity(b, e) {
                return Err(Error::new(
                    "markdown_identity_changed",
                    "Source metadata changed during save",
                ));
            }
            if b != e {
                edited.push(store.markdown_event(e, vec![b.revision.clone()])?);
            }
        }
    }
    if !edited.is_empty() {
        store.import_markdown_edits(&edited)?;
    }
    materialize_locked(store, &files, &old)?;
    flush_metadata_locked(store)
}
fn materialize_locked(
    store: &Store,
    files: &BTreeMap<String, (String, Event)>,
    old: &Working,
) -> Result<()> {
    let r = root(store)?;
    let mut next = Working::default();
    for entity in store.list(None, true)? {
        for e in entity.heads.iter().filter(|e| !e.deleted) {
            let existing = files
                .iter()
                .find(|(_, (_, v))| v.entity_id == e.entity_id && v.revision == e.revision)
                .map(|(p, _)| p.clone());
            let sole_existing = if entity.conflicted {
                None
            } else {
                files
                    .iter()
                    .filter(|(_, (_, v))| v.entity_id == e.entity_id)
                    .map(|(p, _)| p.clone())
                    .next()
            };
            let path = existing.or(sole_existing).unwrap_or_else(|| {
                format!(
                    "{}/{}{}.md",
                    directory(&e.kind).unwrap(),
                    e.entity_id,
                    if entity.conflicted {
                        format!("--{}", e.revision)
                    } else {
                        String::new()
                    }
                )
            });
            let current = read(&r, &r.join(&path))?;
            if current.as_ref() != files.get(&path).map(|(s, _)| s) {
                return Err(Error::new("markdown_changed","Source changed during publication; the new causal version is preserved, retry to reconcile"));
            }
            let text = encode(e)?;
            if current.as_deref() != Some(text.as_str()) {
                atomic(&r, &r.join(&path), &text)?;
            }
            next.files.insert(path, e.revision.clone());
        }
    }
    // Remove only owned/successfully parsed obsolete source projections.
    for path in old
        .files
        .keys()
        .chain(files.keys())
        .collect::<BTreeSet<_>>()
    {
        if next.files.contains_key(path) {
            continue;
        }
        let current = read(&r, &r.join(path))?;
        if current.as_ref() != files.get(path).map(|(s, _)| s) {
            return Err(Error::new(
                "markdown_changed",
                "Obsolete source changed; retaining it for reconciliation",
            ));
        }
        if current.is_some() {
            fs::remove_file(r.join(path))?;
            fs::File::open(r.join(path).parent().unwrap())?.sync_all()?;
        }
    }
    atomic(
        &r,
        &internal(store, "working.json")?,
        &serde_json::to_string_pretty(&next)?,
    )
}
pub fn refresh(store: &Store) -> Result<()> {
    let _lock = lock(store)?;
    refresh_locked(store)
}
pub fn info(store: &Store, id: &str) -> Result<Value> {
    let entity = store.get(id)?;
    let w = working(store)?;
    let r = root(store)?;
    let paths = w
        .files
        .iter()
        .filter(|(_, rev)| entity.heads.iter().any(|h| &h.revision == *rev))
        .map(|(p, _)| r.join(p))
        .collect::<Vec<_>>();
    Ok(
        json!({"id":id,"format":FORMAT,"paths":paths,"source_of_truth":"markdown","sqlite_role":"rebuildable_content_index","body_field":body_key(&entity.kind),"conflicted":entity.conflicted,"history_required_for_migration":true}),
    )
}
pub(crate) fn restore_metadata(store: &Store) -> Result<()> {
    let r = root(store)?;
    if let Some(text) = read(&r, &internal(store, "local-state.json")?)? {
        let fields: BTreeMap<String, String> = serde_json::from_str(&text)?;
        for (key, value) in fields {
            store.conn.execute(
                "INSERT OR IGNORE INTO metadata(key,value) VALUES (?1,?2)",
                rusqlite::params![key, value],
            )?;
        }
    }
    Ok(())
}
pub(crate) fn flush_metadata_locked(store: &Store) -> Result<()> {
    if !store.conn.is_autocommit() {
        return Ok(());
    }
    let mut query = store
        .conn
        .prepare("SELECT key,value FROM metadata ORDER BY key")?;
    let fields = query
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<std::result::Result<BTreeMap<_, _>, _>>()?;
    let text = serde_json::to_string_pretty(&fields)?;
    let r = root(store)?;
    let path = internal(store, "local-state.json")?;
    if read(&r, &path)?.as_deref() != Some(text.as_str()) {
        atomic(&r, &path, &text)?;
    }
    Ok(())
}
pub(crate) fn flush_metadata(store: &Store) -> Result<()> {
    let _lock = lock(store)?;
    flush_metadata_locked(store)
}
