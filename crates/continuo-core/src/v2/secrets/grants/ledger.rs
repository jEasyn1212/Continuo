//! The only persistent grant data is a set of fingerprints bound to the
//! actual installed entry. Use A3 for the ledger and native file together.
//! Restoring an old ledger file cannot grant access: the latest writer
//! receipt must match and must not be a rollback.
use super::*;
type Records = BTreeMap<String, String>;
pub(super) struct Ledger {
    path: PathBuf,
    before: Option<NodeState>,
    revision: String,
    grants: Records,
}
fn path(env: &ServiceEnv) -> PathBuf {
    env.paths().config_dir().join("grants.json")
}
impl Ledger {
    pub fn load(env: &ServiceEnv) -> Result<Self> {
        let path = path(env);
        let before = identity::read(env.guard(), &path, true)?
            .map(|b| NodeState::file_mode(b.to_vec(), 0o600));
        let receipts = Writer::new(env.paths()).receipts()?;
        let latest = receipts
            .iter()
            .rev()
            .find_map(|r| r.entries.iter().find(|e| e.path == path).map(|e| (r, e)));
        let actual = node_sha256(&before);
        if latest.and_then(|(_, e)| e.after.as_ref()) != actual.as_ref() {
            return Err(pending());
        }
        let revision = digest_json(&(latest.map(|(r, _)| &r.id), actual))?;
        let grants = match (&before, latest) {
            (Some(NodeState::File { content, .. }), Some((r, _))) if r.reverts.is_none() => {
                let map: Records = serde_json::from_slice(content).map_err(|_| pending())?;
                if map.iter().any(|(k, v)| !is_sha256(k) || !is_sha256(v)) {
                    return Err(pending());
                }
                map
            }
            _ => Records::new(),
        };
        Ok(Self {
            path,
            before,
            revision,
            grants,
        })
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn clear(&mut self) {
        self.grants.clear();
    }
    pub fn retain(&mut self, routes: &[Route]) -> Result<()> {
        let mut live = Records::new();
        for r in routes {
            if !r.active
                || r.before
                    .as_ref()
                    .and_then(NodeState::mode)
                    .is_some_and(|m| m != 0o600)
            {
                continue;
            }
            for n in 0..r.slots.len() {
                let key = r.key(n)?;
                if self.grants.get(&key) == Some(&r.current) {
                    live.insert(key, r.current.clone());
                }
            }
        }
        self.grants = live;
        Ok(())
    }
    pub fn approve(&mut self, r: &Route, n: usize) -> Result<()> {
        self.grants.insert(r.key(n)?, r.current.clone());
        Ok(())
    }
    pub fn approved(&self, r: &Route, n: usize) -> Result<bool> {
        Ok(self.grants.get(&r.key(n)?) == Some(&r.current))
    }
    pub fn ready(&self, r: &Route) -> Result<bool> {
        for n in 0..r.slots.len() {
            if !self.approved(r, n)? {
                return Ok(false);
            }
        }
        Ok(!r.slots.is_empty())
    }
    pub fn installed(&mut self, r: &Route, after: String) -> Result<()> {
        for n in 0..r.slots.len() {
            self.grants.insert(r.key(n)?, after.clone());
        }
        Ok(())
    }
    pub fn apply(
        self,
        env: &ServiceEnv,
        lock: &TxLock,
        mut writes: private::Writes,
    ) -> Result<Option<String>> {
        if lock.paths().config_dir() != env.paths().config_dir() {
            return Err(pending());
        }
        let changes = &mut writes.0.changes;
        if self.before.is_some() || !self.grants.is_empty() {
            let after = Some(NodeState::file_mode(
                serde_json::to_vec(&self.grants)?,
                0o600,
            ));
            if after != self.before {
                changes.insert(
                    0,
                    FileChange {
                        path: self.path,
                        before: self.before,
                        after,
                        fragments: vec![],
                    },
                );
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        install(&Writer::new(lock.paths()), lock, &writes.0)
    }
}

fn install(writer: &Writer, lock: &TxLock, changes: &Changeset) -> Result<Option<String>> {
    match writer.apply(lock, changes) {
        Ok(receipt) => Ok(receipt.map(|r| r.id)),
        Err(error) => {
            // A partial batch must not survive the failed call. Journal
            // recovery never overwrites an unknown (hand-edited) state.
            match writer.recover(lock)?.action {
                crate::v2::contract::Recovery::Completed { receipt } => Ok(Some(receipt)),
                _ => Err(error),
            }
        }
    }
}

/// Use this in place of Writer::rollback_plan in the service. Keep the
/// writer's CAS checks. A previous grant is never a rollback payload, and
/// neither a raw credential nor a live environment reference may return
/// from backup. Only restore a changed server from its reviewed handle-only
/// plan. If the former source isn't available for verification, freeze.
pub fn rollback_plan(env: &ServiceEnv, id: &str) -> Result<Changeset> {
    rollback_plan_except(env, id, &|_| false)
}

/// [`rollback_plan`] without the nodes `skip` names (see `Writer::rollback_plan_except`).
pub fn rollback_plan_except(
    env: &ServiceEnv,
    id: &str,
    skip: &dyn Fn(&std::path::Path) -> bool,
) -> Result<Changeset> {
    let writer = Writer::new(env.paths());
    let mut plan = writer.rollback_plan_except(id, skip)?;
    let ledger = path(env);
    if !plan.changes.iter().any(|c| c.path == ledger) {
        return Ok(plan);
    }
    let receipt = writer.receipt(id)?.ok_or_else(pending)?;
    let mut batch = None;
    for change in &mut plan.changes {
        if change.path == ledger {
            change.after = change
                .after
                .as_ref()
                .map(|_| NodeState::file_mode(b"{}".to_vec(), 0o600));
            continue;
        }
        let entry = receipt
            .entries
            .iter()
            .find(|e| e.path == change.path)
            .ok_or_else(pending)?;
        for previous in &mut change.fragments {
            if previous.sha256.is_none() || entry.fragments.contains(previous) {
                continue;
            }
            if batch.is_none() {
                let host = host(env)?;
                batch = Some(Batch::read(env, host).map_err(
                    |e| match Code::ProbeFailed.is(&e) {
                        true => e,
                        false => pending(),
                    },
                )?);
            }
            let route = batch
                .as_ref()
                .ok_or_else(pending)?
                .routes
                .iter()
                .find(|r| {
                    r.op.op.path() == change.path
                        && Some(&r.pointer) == previous.locator.as_ref()
                        && r.op.sources == previous.sources
                        && previous.readers == [r.target.as_str()]
                })
                .ok_or_else(pending)?;
            let op = &route.op.op;
            change.after =
                transforms::materialize(op, change.after.as_ref()).map_err(|_| pending())?;
            previous.sha256 =
                transforms::fragment_sha256(op, change.after.as_ref()).map_err(|_| pending())?;
        }
    }
    Ok(plan)
}

#[cfg(test)]
#[test]
fn failed_release_reverts_both_ledgers_and_native_file_before_returning() {
    use crate::v2::contract::LegacyDirs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RENAMES: AtomicUsize = AtomicUsize::new(0);
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    // Made up: no landing is on record of it, as a write of the service would have to have.
    let lock = TxLock::acquire(env.guard(), env.paths()).unwrap();
    let changes = Changeset {
        changes: [
            path(&env),
            home.join("native.json"),
            effective::Ledger::path(env.paths()),
        ]
        .into_iter()
        .map(|path| FileChange {
            path,
            before: None,
            after: Some(NodeState::file_mode(b"{}".to_vec(), 0o600)),
            fragments: vec![],
        })
        .collect(),
        ..Default::default()
    };
    let writer = Writer::new(env.paths()).with_fault(|phase, step| {
        phase == "node" && step == "rename" && RENAMES.fetch_add(1, Ordering::SeqCst) == 1
    });
    assert!(install(&writer, &lock, &changes).is_err());
    assert_eq!(RENAMES.load(Ordering::SeqCst), 2);
    assert!(changes.changes.iter().all(|c| !c.path.exists()));
    assert!(writer.receipts().unwrap().is_empty());
}
