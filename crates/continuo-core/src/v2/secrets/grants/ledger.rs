//! The only persistent grant data is, per place, a set of fingerprints bound to the
//! actual installed entry, and who was confirmed to read it. Digests only. Use A3 for the
//! ledger and native file together.
//! Restoring an old ledger file cannot grant access: the latest writer
//! receipt must match, and after a rollback only the records this module left for it count.
use super::{keep::remains, *};
use crate::v2::{contract::LocalPaths, takeover::verify::read_node};

/// What was confirmed for one place (`Route`).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    /// Landing → how it was bound. One that leaves is forgotten: it is confirmed anew when it
    /// comes back.
    readers: BTreeMap<String, String>,
    /// Slot fingerprint → the entry that was there.
    grants: BTreeMap<String, String>,
    /// The receipt whose rollback left this record alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<String>,
    /// How each landing comes to the connection is in `readers`. Without it the record is of an
    /// earlier version, which bound it to every change below `sets/` ([`Ledger::renew`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    by_set: bool,
    /// What the last release rested on. It stays when the release does not count any more, and
    /// allows nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    was: Option<Basis>,
}
type Records = BTreeMap<String, Record>;

fn place(r: &Route) -> Result<String> {
    at(&r.path, &r.pointer)
}
fn at(path: &Path, pointer: &str) -> Result<String> {
    digest_json(&(path, pointer))
}
fn parse(node: &Option<NodeState>) -> Records {
    match node {
        // Our own file, as the receipt says. What an earlier version wrote does not say who
        // reads a place, so nothing of it counts.
        Some(NodeState::File { content, .. }) => {
            serde_json::from_slice(content).unwrap_or_default()
        }
        _ => Records::new(),
    }
}

/// What a release rested on, one by one, for telling later why it does not count any more:
/// digests of the ciphertext, the list, the layout and the program, none of a value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Basis {
    /// This device with its key, and which library it has.
    pub device: String,
    /// The device list.
    pub list: String,
    /// The connection as it is written, secrets by name, and where in it they go.
    pub connection: String,
    pub program: String,
    /// The version the agent said.
    pub version: String,
    /// The commits that changed the connection or a script of it.
    pub edits: String,
    /// See [`Record::readers`].
    pub readers: BTreeMap<String, String>,
    /// What the layout says about each of them.
    pub layouts: BTreeMap<String, String>,
    /// How the connection comes to each of them through the sets.
    pub sets: BTreeMap<String, String>,
    /// Secret → its ciphertext.
    pub secrets: BTreeMap<String, String>,
}
impl Basis {
    fn digests(&self) -> bool {
        let one = [
            &self.device,
            &self.list,
            &self.connection,
            &self.program,
            &self.version,
            &self.edits,
        ];
        let all = [&self.readers, &self.layouts, &self.sets, &self.secrets];
        one.into_iter().all(|s| is_sha256(s)) && all.into_iter().all(digests)
    }
}
fn digests(m: &BTreeMap<String, String>) -> bool {
    m.iter().all(|(k, v)| is_sha256(k) && is_sha256(v))
}

/// How a landing that has no such connection is recorded: taking it later is more than reading
/// the file.
pub(super) fn only_reads() -> Result<String> {
    digest_json(&"reads the file")
}
/// Everybody who reads the place, each with how it is bound.
pub(super) fn readers(r: &Route) -> Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for id in r.readers() {
        let bound = match r.takers.get(id) {
            Some(Some(bound)) => bound.clone(),
            _ => only_reads()?,
        };
        out.insert(sha256_hex(id.as_bytes()), bound);
    }
    Ok(out)
}

impl Record {
    fn new(r: &Route, was: Option<Basis>) -> Result<Self> {
        Ok(Self {
            readers: readers(r)?,
            by_set: true,
            was,
            ..Self::default()
        })
    }

    /// It does not count any more. What it was is worth keeping while one of its landings is
    /// known on this machine (`here`, as in `readers`).
    fn lapse(mut self, here: &BTreeSet<String>) -> Option<Self> {
        self.grants.clear();
        let was = self.was.as_ref()?;
        was.readers
            .keys()
            .any(|id| here.contains(id))
            .then_some(self)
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

    /// A record of an earlier version, as this one writes it. Only one that still counts by its
    /// own rule, here and now: everybody confirmed as they were bound then, and what is there
    /// released with nothing changed since, not even in a set that has nothing to do with it.
    fn renewed(&self, r: &Route, batch: &Batch) -> Result<Option<Self>> {
        if self.by_set || self.grants.is_empty() {
            return Ok(None);
        }
        let mut readers = self.readers.clone();
        for id in r.readers() {
            let live = r.takers.get(id).is_some_and(Option::is_some);
            let now = readers.get_mut(&sha256_hex(id.as_bytes()));
            match (now, r.bound.get(id)) {
                (Some(now), Some(bound)) if *now == bound.earlier => now.clone_from(&bound.now),
                (Some(_), _) if !live => {}
                _ => return Ok(None),
            }
        }
        let earlier = batch.earlier(r)?;
        let mut grants = BTreeMap::new();
        for n in 0..r.asks.slots.len() {
            if self.grants.get(&digest_json(&(&earlier, n))?) == Some(&r.current) {
                grants.insert(r.key(n)?, r.current.clone());
            }
        }
        Ok((!grants.is_empty()).then(|| Self {
            readers,
            grants,
            kept: self.kept.clone(),
            by_set: true,
            was: self.was.clone(),
        }))
    }
}
#[derive(Clone)]
pub(super) struct Ledger {
    path: PathBuf,
    before: Option<NodeState>,
    revision: String,
    grants: Records,
    /// This one takes the place of a record that is lost ([`Self::or_afresh`]).
    afresh: bool,
}
fn path(env: &ServiceEnv) -> PathBuf {
    file(env.paths())
}
pub(super) fn file(paths: &LocalPaths) -> PathBuf {
    paths.config_dir().join("grants.json")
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
        let mut grants = parse(&before);
        if grants.iter().any(|(k, r)| {
            !is_sha256(k)
                || !digests(&r.readers)
                || !digests(&r.grants)
                || r.was.as_ref().is_some_and(|was| !was.digests())
        }) {
            return Err(pending());
        }
        // The bytes a rollback restores say what counted then, not now.
        if let Some(reverted) = latest.and_then(|(r, _)| r.reverts.as_ref()) {
            grants.retain(|_, r| r.kept.as_ref() == Some(reverted));
        }
        Ok(Self {
            path,
            before,
            revision,
            grants,
            afresh: false,
        })
    }

    /// For what a person confirms: the record, or an empty one where it is missing, damaged or
    /// not what this machine wrote last. What it says counts for nothing; it is kept under
    /// another name, and every connection is asked about again.
    pub fn or_afresh(env: &ServiceEnv) -> Result<Self> {
        if let Ok(ledger) = Self::load(env) {
            return Ok(ledger);
        }
        let path = path(env);
        let lost = |_| {
            Code::Blocked
                .err(format!(
                    "放行记录 {} 读不了：它不是普通文件，或者这个账户读不到它。先把它移走，再试一次",
                    path.display()
                ))
                .details(json!({"reason": "grant_ledger", "path": path}))
        };
        let before = read_node(env.guard(), &path).map_err(lost)?;
        if !matches!(before, None | Some(NodeState::File { .. })) {
            return Err(lost(pending()));
        }
        Ok(Self {
            revision: digest_json(&("afresh", node_sha256(&before)))?,
            before,
            grants: Records::new(),
            afresh: true,
            path,
        })
    }

    /// Where the lost record is kept.
    fn aside(&self) -> Option<PathBuf> {
        let Some(NodeState::File { content, .. }) = self.before.as_ref().filter(|_| self.afresh)
        else {
            return None;
        };
        let name = format!("grants.damaged-{}.json", &sha256_hex(content)[..12]);
        Some(self.path.with_file_name(name))
    }

    /// What a person is told about a record that is lost.
    pub fn lost(&self) -> Option<String> {
        let said = "放行记录丢了或者坏了，从这次起重新记；以前放行过的其他连接要各自重新放行一次";
        self.afresh.then(|| match self.aside() {
            Some(aside) => format!("{said}。坏的那份另存为 {}", aside.display()),
            None => said.to_owned(),
        })
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    /// Nothing counts any more.
    pub fn clear(&mut self) {
        self.grants.retain(|_, r| r.was.is_some());
        self.grants.values_mut().for_each(|r| r.grants.clear());
    }
    pub fn has(&self, path: &Path, pointer: &str) -> bool {
        let record = at(path, pointer).ok().and_then(|at| self.grants.get(&at));
        record.is_some_and(|r| !r.grants.is_empty())
    }
    /// What the last release of a place rested on.
    pub fn was(&self, r: &Route) -> Result<Option<&Basis>> {
        Ok(self.grants.get(&place(r)?).and_then(|r| r.was.as_ref()))
    }
    pub fn forget(&mut self, path: &Path, pointer: &str) -> Result<()> {
        self.grants.remove(&at(path, pointer)?);
        Ok(())
    }
    /// Without the places receipt `id` released something in. What was released elsewhere, and
    /// what was released since, has nothing to do with it.
    fn rolled_back(env: &ServiceEnv, writer: &Writer, id: &str) -> Result<Option<FileChange>> {
        let now = Self::load(env)?;
        let receipts = writer.receipts()?;
        let writes = |r: &&crate::v2::contract::Receipt| {
            let mut entries = r.entries.iter();
            entries.any(|e| e.written && e.path == now.path)
        };
        let mut later = receipts.iter().skip_while(|r| r.id != id).skip(1);
        let then = match later.find(writes) {
            Some(next) => parse(&writer.backed_up(&next.id, &now.path)?),
            None => parse(&now.before),
        };
        let was = parse(&writer.backed_up(id, &now.path)?);
        let mut left = now.grants;
        left.retain(|at, _| {
            let was = was.get(at).map(|r| &r.grants);
            let then = then.get(at).into_iter().flat_map(|r| &r.grants);
            then.into_iter()
                .all(|(key, entry)| was.and_then(|was| was.get(key)) == Some(entry))
        });
        for record in left.values_mut() {
            record.kept = Some(id.to_owned());
        }
        if now.before.is_none() {
            return Ok(None);
        }
        Ok(Some(FileChange {
            path: now.path,
            before: now.before,
            after: Some(NodeState::file_mode(serde_json::to_vec(&left)?, 0o600)),
            fragments: vec![],
        }))
    }
    /// Any record of an earlier version that may still count.
    pub fn earlier(&self) -> bool {
        let mut all = self.grants.values();
        all.any(|r| !r.by_set && !r.grants.is_empty())
    }
    /// Write the records of an earlier version the way this one does, as far as they count. The
    /// others stay what they are.
    pub fn renew(&mut self, batch: &Batch) -> Result<()> {
        for r in &batch.routes {
            if let Some(record) = self.grants.get_mut(&place(r)?) {
                if let Some(renewed) = record.renewed(r, batch)? {
                    *record = renewed;
                }
            }
        }
        Ok(())
    }
    pub fn retain(&mut self, batch: &Batch) -> Result<()> {
        self.renew(batch)?;
        let mut live = Records::new();
        let known = &batch.effective.ledger;
        let known = known.landings.values().chain(&known.left);
        let here = known.map(|l| sha256_hex(l.target.id.as_bytes())).collect();
        for r in &batch.routes {
            let at = place(r)?;
            let private = r.before.as_ref().and_then(NodeState::mode);
            let Some(mut record) = self.grants.remove(&at) else {
                continue;
            };
            if !r.active() || private.is_some_and(|mode| mode != 0o600) || !record.knows(r) {
                live.extend(record.lapse(&here).map(|record| (at, record)));
                continue;
            }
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
            let record = match record.grants.is_empty() {
                true => record.lapse(&here),
                false => Some(record),
            };
            live.extend(record.map(|record| (at, record)));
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
        for (at, record) in std::mem::take(&mut self.grants) {
            live.extend(record.lapse(&here).map(|record| (at, record)));
        }
        self.grants = live;
        Ok(())
    }
    pub fn approve(&mut self, r: &Route, n: usize) -> Result<()> {
        let at = place(r)?;
        // What was confirmed for other readers does not count for these.
        let mut record = match self.grants.remove(&at) {
            Some(record) if record.knows(r) => record,
            other => Record::new(r, other.and_then(|record| record.was))?,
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
    /// The connection was written: `after` is there now, and that rests on `basis`.
    pub fn installed(&mut self, r: &Route, after: String, basis: Basis) -> Result<()> {
        if let Some(record) = self.grants.get_mut(&place(r)?) {
            record.was = Some(basis);
            for n in 0..r.asks.slots.len() {
                record.grants.insert(r.key(n)?, after.clone());
            }
        }
        Ok(())
    }
    pub fn apply(
        mut self,
        env: &ServiceEnv,
        lock: &TxLock,
        writes: private::Writes,
    ) -> Result<Option<String>> {
        self.put(env, lock, writes)
    }

    /// `writes` and the record in one transaction. More may follow it.
    pub fn put(
        &mut self,
        env: &ServiceEnv,
        lock: &TxLock,
        mut writes: private::Writes,
    ) -> Result<Option<String>> {
        if lock.paths().config_dir() != env.paths().config_dir() {
            return Err(pending());
        }
        let changes = &mut writes.0.changes;
        if let Some(aside) = self.aside() {
            let there = read_node(env.guard(), &aside)?;
            let kept = self.before.as_ref().and_then(|node| match node {
                NodeState::File { content, .. } => {
                    Some(NodeState::file_mode(content.clone(), 0o600))
                }
                _ => None,
            });
            if there != kept {
                changes.push(FileChange {
                    path: aside,
                    before: there,
                    after: kept,
                    fragments: vec![],
                });
            }
        }
        let mut after = self.before.clone();
        if self.afresh || self.before.is_some() || !self.grants.is_empty() {
            after = Some(NodeState::file_mode(
                serde_json::to_vec(&self.grants)?,
                0o600,
            ));
            if after != self.before {
                changes.insert(
                    0,
                    FileChange {
                        path: self.path.clone(),
                        before: self.before.clone(),
                        after: after.clone(),
                        fragments: vec![],
                    },
                );
            }
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let receipt = install(&Writer::new(lock.paths()), lock, &writes.0)?;
        (self.before, self.afresh) = (after, false);
        Ok(receipt)
    }
}

pub(super) fn install(
    writer: &Writer,
    lock: &TxLock,
    changes: &Changeset,
) -> Result<Option<String>> {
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
/// writer's CAS checks. A previous grant is never a rollback payload, the
/// grants of other places are left alone ([`Ledger::rolled_back`]), and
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
    let ledger = path(env);
    let mut plan = writer.rollback_plan_except(id, &|p| p == ledger || skip(p))?;
    let receipt = writer.receipt(id)?.ok_or_else(pending)?;
    let writes = |e: &crate::v2::contract::ReceiptEntry| e.written && e.path == ledger;
    if !receipt.entries.iter().any(writes) {
        return Ok(plan);
    }
    let mut batch = None;
    let host_of = env.adapters();
    let live = effective::Ledger::load(env.paths(), &writer)?.ledger;
    let released = Released::new(&live, &host_of, env.paths(), Some(env));
    for change in &mut plan.changes {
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
            let backup = private::Node(change.after.take());
            change.after =
                transforms::materialize(op, backup.0.as_ref()).map_err(|e| theirs(e, pending))?;
            let (now, after) = (change.before.as_ref(), change.after.as_ref());
            let more = [(op, now), (op, backup.0.as_ref())];
            let rest = released.rest(&change.path, previous, now, after, &more);
            if !rest.lines.is_empty() {
                return Err(remains(&change.path, &route.server, &rest));
            }
            previous.sha256 =
                transforms::fragment_sha256(op, change.after.as_ref()).map_err(|_| pending())?;
        }
    }
    plan.changes.extend(Ledger::rolled_back(env, &writer, id)?);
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

/// Releases an earlier version recorded. It bound them to every change below `sets/`.
#[cfg(test)]
mod tests {
    #![cfg(unix)]
    use super::*;
    use crate::v2::{
        contract::{
            owner::testing::approve, Caller, ConfirmationRequest, Decision, LegacyDirs,
            LocalConfirmer, Policy,
        },
        git::control::Git,
        secrets::envelope::{LocalInput, Secret},
        service::Service,
    };
    use age::secrecy::SecretString;
    use std::{
        fs,
        sync::{Arc, Mutex},
    };

    const TOKEN: &str = "fictional-paper-token";
    const SET: &str = "sets/common.toml";
    /// The last two read one file.
    const LANDINGS: [(&str, &str); 3] = [
        ("claude-code", "2.1.143"),
        ("codex", "0.177.4"),
        ("codex/work", "0.177.4"),
    ];

    #[derive(Clone, Default)]
    struct Person(Arc<Mutex<Option<SecretString>>>);
    impl LocalConfirmer for Person {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            approve(request)
        }
        fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
            Some(Arc::new(self.clone()))
        }
    }
    impl LocalInput for Person {
        fn retype(&self, passphrase: &SecretString) -> Result<SecretString> {
            *self.0.lock().unwrap() = Some(passphrase.clone());
            Ok(passphrase.clone())
        }
        fn passphrase(&self) -> Result<SecretString> {
            Ok(self.0.lock().unwrap().clone().unwrap())
        }
        fn value(&self, _: &str) -> Result<Secret> {
            unreachable!()
        }
    }

    struct Lab {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        service: Service,
        person: Person,
        secret: String,
    }

    impl Lab {
        /// One connection with a secret in the set every landing has, released to all of them
        /// and recorded the way versions did that bound it to all of `sets/`.
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path().canonicalize().unwrap().join("home");
            let npm = ".local/lib/node_modules";
            let press = json!({"mcpServers": {"press": {"type": "http",
                "url": "https://press.paper.invalid/mcp",
                "headers": {"Authorization": format!("Bearer {TOKEN}")}}}});
            for (path, text) in [
                (
                    format!("{npm}/@anthropic-ai/claude-code/package.json"),
                    r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#.to_owned(),
                ),
                (
                    format!("{npm}/@openai/codex/package.json"),
                    r#"{"name":"@openai/codex","version":"0.177.4"}"#.to_owned(),
                ),
                (".claude/CLAUDE.md".into(), "Sort by size.\n".into()),
                (".claude.json".into(), press.to_string()),
                (".codex/AGENTS.md".into(), "Label every folder.\n".into()),
                (".codex/config.toml".into(), "model = \"paper\"\n".into()),
                (
                    ".codex/work.config.toml".into(),
                    "model = \"card\"\n".into(),
                ),
            ] {
                let path = home.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            let mut lab = Self {
                _tmp: tmp,
                home,
                service: Service::new(env),
                person: Person::default(),
                secret: String::new(),
            };
            let bare = [
                "init",
                "-q",
                "--bare",
                "--initial-branch=main",
                "origin.git",
            ];
            lab.git("", &bare);
            let origin = lab.home.join("origin.git");
            lab.ok(
                "repo.init",
                json!({"repo": "~/library", "device": "desk", "remote": origin}),
            );
            lab.ok("sync.run", json!({}));
            lab.ok("device.setup", json!({"backend": "file"}));
            lab.ok("recovery.create", json!({}));
            lab.import();
            let preview = lab.ok("local.takeover_preview", json!({}));
            assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
            lab.ok("local.takeover", json!({"plan": preview["plan"]}));
            let list = lab.ok("secret.list", json!({}));
            lab.secret = list["uses"][0]["id"].as_str().unwrap().to_owned();
            lab.release("claude-code");
            lab.release("codex");
            assert_eq!(lab.has(), ["claude-code", "codex", "codex/work"]);
            lab.as_before();
            assert_eq!(lab.has(), ["claude-code", "codex", "codex/work"]);
            lab
        }

        fn import(&self) {
            let mut params = json!({"sources": [
                {"agent": "claude-code", "root": "~/.claude"},
                {"agent": "codex", "root": "~/.codex"},
                {"agent": "codex", "root": "~/.codex", "native_profile": "work"}
            ]});
            let found = self.ok("import.batch_preview", params.clone());
            let mut choices = json!({});
            for (n, row) in found["items"].as_array().unwrap().iter().enumerate() {
                let id = match row["kind"] == "mcp" {
                    true => "press".to_owned(),
                    false => format!("note-{n}"),
                };
                let mut secrets = json!({});
                for field in row["secrets"].as_array().unwrap() {
                    secrets[field["key"].as_str().unwrap()] = json!("encrypted");
                }
                choices[row["key"].as_str().unwrap()] =
                    json!({"id": id, "set": "common", "encrypt": false, "secrets": secrets});
            }
            params["choices"] = choices;
            let preview = self.ok("import.batch_preview", params.clone());
            params["preview"] = preview["digest"].clone();
            self.ok("import.batch_commit", params);
        }

        fn ok(&self, method: &str, params: Value) -> Value {
            let caller = Caller::cli_interactive(Policy::FULL, Box::new(self.person.clone()));
            let result = self.service.call(&caller, method, params);
            assert!(!format!("{result:?}").contains(TOKEN), "{method}");
            result.unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
        }

        fn git(&self, dir: &str, args: &[&str]) -> String {
            let out = Git::default().run(&self.home.join(dir), args, None);
            String::from_utf8(out.unwrap()).unwrap().trim().to_owned()
        }

        fn release(&self, target: &str) {
            let params = json!({"target": target, "id": self.secret});
            let done = self.ok("secret.grant", params);
            assert_eq!(done["status"], "已放行", "{done}");
        }

        /// Landings the connection is released to.
        fn has(&self) -> Vec<String> {
            let list = self.ok("secret.list", json!({}));
            let uses = list["uses"].as_array().unwrap().iter();
            let released = uses.filter(|u| u["status"] == "granted");
            let target = |u: &Value| u["target"].as_str().unwrap().to_owned();
            released.map(target).collect()
        }

        /// The set with one more line, as text.
        fn set(&self, line: &str) -> String {
            let set = fs::read_to_string(self.home.join("library").join(SET)).unwrap();
            format!("{line}\n{set}")
        }

        /// Commit a file in `dir`, outside of the service.
        fn commit(&self, dir: &str, path: &str, text: &str) -> String {
            fs::write(self.home.join(dir).join(path), text).unwrap();
            self.git(dir, &["add", "--", path]);
            self.git(dir, &["commit", "-q", "-m", "edit: common"]);
            self.git(dir, &["rev-parse", "HEAD"])
        }

        /// Another device changes something in the set that is not about the connection.
        fn pushed(&self, text: &str) {
            if !self.home.join("other").exists() {
                self.git("", &["clone", "-q", "origin.git", "other"]);
            }
            self.commit("other", SET, text);
            self.git("other", &["push", "-q", "origin", "HEAD:main"]);
            self.ok("sync.run", json!({}));
            let taken = fs::read_to_string(self.home.join("library").join(SET)).unwrap();
            assert_eq!(taken, text);
        }

        fn record(&self) -> String {
            fs::read_to_string(path(self.service.env())).unwrap()
        }

        /// Write the record again the way an earlier version did.
        fn as_before(&self) {
            let env = self.service.env();
            let mut host = Host::new(env.adapters());
            for (id, version) in LANDINGS {
                host.versions.insert(id.into(), version.into());
            }
            let lock = env.lock().unwrap();
            let batch = Batch::read(env, Rc::new(host)).unwrap();
            let mut ledger = Ledger::load(env).unwrap();
            assert_eq!(batch.routes.len(), ledger.grants.len());
            for r in &batch.routes {
                let record = ledger.grants.get_mut(&place(r).unwrap()).unwrap();
                record.by_set = false;
                for (id, bound) in &r.bound {
                    let how = record.readers.get_mut(&sha256_hex(id.as_bytes())).unwrap();
                    assert_eq!(*how, bound.now);
                    how.clone_from(&bound.earlier);
                }
                let earlier = batch.earlier(r).unwrap();
                for n in 0..r.asks.slots.len() {
                    let entry = record.grants.remove(&r.key(n).unwrap()).unwrap();
                    let key = digest_json(&(&earlier, n)).unwrap();
                    record.grants.insert(key, entry);
                }
            }
            let writes = private::Writes::default();
            ledger.apply(env, &lock, writes).unwrap();
            assert!(!self.record().contains("by_set"));
        }
    }

    /// Those that count are recorded the new way before the next change arrives, from another
    /// device or from this one.
    #[test]
    fn one_that_counts_goes_on() {
        let lab = Lab::new();
        let all = lab.has();
        lab.pushed(&lab.set("title = \"Paper\""));
        assert_eq!(lab.has(), all);
        assert!(lab.record().contains("by_set"));

        lab.as_before();
        let note = json!({"kind": "note", "id": "scissors", "content": "Put them away.\n"});
        lab.ok("library.write", note);
        assert!(lab.record().contains("by_set"));
        lab.ok("sync.run", json!({}));
        assert_eq!(lab.has(), all);
    }

    /// One that had ended by its own rule stays ended, however often this version looks.
    #[test]
    fn one_that_had_ended_stays_ended() {
        let lab = Lab::new();
        // The set changed while the earlier version was there.
        let head = lab.commit("library", SET, &lab.set("title = \"Paper\""));
        let staging = lab.service.env().paths().staging();
        let staging = staging.to_str().unwrap();
        lab.git(staging, &["update-ref", "refs/heads/main", &head]);
        assert!(lab.has().is_empty());
        for _ in 0..2 {
            lab.ok("sync.run", json!({}));
            assert!(lab.has().is_empty());
        }
        lab.release("codex/work");
        assert_eq!(lab.has(), ["codex", "codex/work"]);
        // The one that had ended is still there, and still ended.
        lab.pushed(&lab.set("# scissors"));
        assert_eq!(lab.has(), ["codex", "codex/work"]);
    }
}
