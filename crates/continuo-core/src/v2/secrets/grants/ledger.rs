//! The only persistent grant data is, per place, a set of fingerprints bound to the
//! actual installed entry, and who was confirmed to read it. Digests only. Use A3 for the
//! ledger and native file together.
//! Restoring an old ledger file cannot grant access: the latest writer
//! receipt must match and must not be a rollback.
use super::*;

/// What was confirmed for one place (`Route`).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    /// Landing → how it was bound. One that leaves is forgotten: it is confirmed anew when it
    /// comes back.
    readers: BTreeMap<String, String>,
    /// Slot fingerprint → the entry that was there.
    grants: BTreeMap<String, String>,
}
type Records = BTreeMap<String, Record>;

fn place(r: &Route) -> Result<String> {
    digest_json(&(&r.path, &r.pointer))
}

impl Record {
    fn new(r: &Route) -> Result<Self> {
        let mut readers = BTreeMap::new();
        for id in r.readers() {
            // Taking the connection later is more than reading the file.
            let bound = match r.takers.get(id) {
                Some(Some(bound)) => bound.clone(),
                _ => digest_json(&"reads the file")?,
            };
            readers.insert(sha256_hex(id.as_bytes()), bound);
        }
        Ok(Self {
            readers,
            grants: BTreeMap::new(),
        })
    }

    /// Everybody who reads the place now was confirmed, as it is bound now. One that is switched
    /// off or leaves asks for nothing, so having been confirmed is enough.
    fn knows(&self, r: &Route) -> bool {
        r.readers().into_iter().all(|id| {
            let confirmed = self.readers.get(&sha256_hex(id.as_bytes()));
            match r.takers.get(id) {
                Some(Some(bound)) => confirmed == Some(bound),
                _ => confirmed.is_some(),
            }
        })
    }
}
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
                // Our own file, as the receipt says. What an earlier version wrote does not
                // say who reads a place, so nothing of it counts.
                let map: Records = serde_json::from_slice(content).unwrap_or_default();
                let digests = |m: &BTreeMap<String, String>| {
                    m.iter().all(|(k, v)| is_sha256(k) && is_sha256(v))
                };
                if map
                    .iter()
                    .any(|(k, r)| !is_sha256(k) || !digests(&r.readers) || !digests(&r.grants))
                {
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
    pub fn retain(&mut self, batch: &Batch) -> Result<()> {
        let mut live = Records::new();
        for r in &batch.routes {
            let at = place(r)?;
            let private = r.before.as_ref().and_then(NodeState::mode);
            let Some(mut record) = self.grants.remove(&at).filter(|record| {
                r.active() && private.is_none_or(|mode| mode == 0o600) && record.knows(r)
            }) else {
                continue;
            };
            let readers: BTreeSet<String> = r
                .readers()
                .into_iter()
                .map(|id| sha256_hex(id.as_bytes()))
                .collect();
            record.readers.retain(|id, _| readers.contains(id));
            let keys = (0..r.asks.slots.len())
                .map(|n| r.key(n))
                .collect::<Result<BTreeSet<_>>>()?;
            record
                .grants
                .retain(|key, now| keys.contains(key) && *now == r.current);
            if !record.grants.is_empty() {
                live.insert(at, record);
            }
        }
        // A place that says nothing right now loses nothing.
        for s in batch.stopped.iter().filter(|s| s.unsettled) {
            let reader = sha256_hex(s.target.as_bytes());
            let mut rest = Records::new();
            for (at, record) in std::mem::take(&mut self.grants) {
                match record.readers.contains_key(&reader) {
                    true => live.insert(at, record),
                    false => rest.insert(at, record),
                };
            }
            self.grants = rest;
        }
        self.grants = live;
        Ok(())
    }
    pub fn approve(&mut self, r: &Route, n: usize) -> Result<()> {
        let at = place(r)?;
        // What was confirmed for other readers does not count for these.
        let mut record = match self.grants.remove(&at).filter(|record| record.knows(r)) {
            Some(record) => record,
            None => Record::new(r)?,
        };
        record.grants.insert(r.key(n)?, r.current.clone());
        self.grants.insert(at, record);
        Ok(())
    }
    pub fn approved(&self, r: &Route, n: usize) -> Result<bool> {
        let record = self.grants.get(&place(r)?).filter(|record| record.knows(r));
        let key = r.key(n)?;
        Ok(record.is_some_and(|record| record.grants.get(&key) == Some(&r.current)))
    }
    pub fn ready(&self, r: &Route) -> Result<bool> {
        for n in 0..r.asks.slots.len() {
            if !self.approved(r, n)? {
                return Ok(false);
            }
        }
        Ok(!r.asks.slots.is_empty())
    }
    pub fn installed(&mut self, r: &Route, after: String) -> Result<()> {
        if let Some(record) = self.grants.get_mut(&place(r)?) {
            for n in 0..r.asks.slots.len() {
                record.grants.insert(r.key(n)?, after.clone());
            }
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
            let batch = batch.as_ref().ok_or_else(pending)?;
            let reads = |id: &String| previous.readers.contains(id);
            let route = batch.routes.iter().find(|r| {
                r.path == change.path
                    && Some(&r.pointer) == previous.locator.as_ref()
                    && r.asks.op.sources == previous.sources
                    && r.takers.keys().any(reads)
            });
            let Some(route) = route else {
                let silent = batch.stopped.iter().find(|s| reads(&s.target));
                return Err(match silent.map(|s| &s.error) {
                    Some(e) if Code::ProbeFailed.is(e) => e.clone(),
                    _ => pending(),
                });
            };
            let op = &route.asks.op.op;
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
    let lock = env.lock().unwrap();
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
