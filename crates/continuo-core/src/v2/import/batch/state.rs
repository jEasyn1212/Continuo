//! A3 refuses all of state/ (its own transaction state lives there). Keep this
//! durable, per-repository local record beside local.toml, never under out/.
use super::*;

fn read(lock: &TxLock, record: &str, repo_id: &str) -> Result<(PathBuf, Option<NodeState>)> {
    let root = lock.paths().config_dir();
    let name = format!(
        "import-{record}-{}.json",
        uuid::Uuid::parse_str(repo_id).map_err(|_| invalid())?
    );
    let path = root.join(&name);
    lock.guard().verify(&path)?;
    let view = ScopedView::new(&[PathScope::new(root).file(name)])?;
    let node = crate::v2::adapter::transforms::current_node(&view, &path)?;
    Ok((path, node))
}

pub fn incomplete(lock: &TxLock, repo_id: &str) -> Result<BTreeSet<String>> {
    decode(read(lock, "incomplete", repo_id)?.1.as_ref())
}

/// Folders the person let an import into `repo_id` read on this machine. A takeover may compare
/// what the agents' links lead to in them; nothing else is read because of this record.
pub fn sources(lock: &TxLock, repo_id: &str) -> Result<BTreeSet<PathBuf>> {
    folders(read(lock, "sources", repo_id)?.1.as_ref())
}

fn folders(node: Option<&NodeState>) -> Result<BTreeSet<PathBuf>> {
    let unreadable = || Code::Blocked.err("the record of approved import folders is unreadable");
    let content = match node {
        None => return Ok(BTreeSet::new()),
        Some(NodeState::File {
            content,
            mode: 0o600,
        }) => content,
        _ => return Err(unreadable()),
    };
    let folders: BTreeSet<PathBuf> = serde_json::from_slice(content).map_err(|_| unreadable())?;
    match folders.iter().all(|folder| folder.is_absolute()) {
        true => Ok(folders),
        false => Err(unreadable()),
    }
}

/// Add the folders of one confirmed import.
pub(super) fn approve(
    lock: &TxLock,
    repo_id: &str,
    named: impl Iterator<Item = PathBuf>,
) -> Result<()> {
    let (path, before) = read(lock, "sources", repo_id)?;
    let mut all = folders(before.as_ref())?;
    all.extend(named);
    let after = serde_json::to_vec(&all).map_err(|_| invalid())?;
    write(lock, path, before, Some(NodeState::file_mode(after, 0o600)))
}

fn decode(node: Option<&NodeState>) -> Result<BTreeSet<String>> {
    match node {
        None => Ok(BTreeSet::new()),
        Some(NodeState::File {
            content,
            mode: 0o600,
        }) => {
            let ids: BTreeSet<String> = serde_json::from_slice(content).map_err(|_| blocked())?;
            if ids.iter().all(|id| is_id(id)) {
                Ok(ids)
            } else {
                Err(blocked())
            }
        }
        _ => Err(blocked()),
    }
}

pub(super) fn save(
    lock: &TxLock,
    repo_id: &str,
    expected: &BTreeSet<String>,
    ids: &BTreeSet<String>,
) -> Result<()> {
    let (path, before) = read(lock, "incomplete", repo_id)?;
    if &decode(before.as_ref())? != expected {
        return Err(stale());
    }
    let after = if ids.is_empty() {
        None
    } else {
        Some(NodeState::file_mode(
            serde_json::to_vec(ids).map_err(|_| invalid())?,
            0o600,
        ))
    };
    write(lock, path, before, after)
}

fn write(
    lock: &TxLock,
    path: PathBuf,
    before: Option<NodeState>,
    after: Option<NodeState>,
) -> Result<()> {
    if before != after {
        let changes = Changeset {
            changes: vec![FileChange {
                path,
                before,
                after,
                fragments: vec![],
            }],
            reverts: None,
            links: Vec::new(),
        };
        Writer::new(lock.paths()).apply(lock, &changes)?;
    }
    Ok(())
}
