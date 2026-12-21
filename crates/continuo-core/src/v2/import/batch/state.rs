//! A3 refuses all of state/ (its own transaction state lives there). Keep this
//! durable, per-repository local record beside local.toml, never under out/.
use super::*;

fn read(lock: &TxLock, repo_id: &str) -> Result<(PathBuf, Option<NodeState>)> {
    let root = lock.paths().config_dir();
    let name = format!(
        "import-incomplete-{}.json",
        uuid::Uuid::parse_str(repo_id).map_err(|_| invalid())?
    );
    let path = root.join(&name);
    lock.guard().verify(&path)?;
    let view = ScopedView::new(&[PathScope::new(root).file(name)])?;
    let node = crate::v2::adapter::transforms::current_node(&view, &path)?;
    Ok((path, node))
}

pub fn incomplete(lock: &TxLock, repo_id: &str) -> Result<BTreeSet<String>> {
    decode(read(lock, repo_id)?.1.as_ref())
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
    let (path, before) = read(lock, repo_id)?;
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
    if before != after {
        let changes = Changeset {
            changes: vec![FileChange {
                path,
                before,
                after,
                fragments: vec![],
            }],
            reverts: None,
        };
        Writer::new(lock.paths()).apply(lock, &changes)?;
    }
    Ok(())
}
