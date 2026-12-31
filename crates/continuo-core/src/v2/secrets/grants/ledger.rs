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
    /// Those who read the file through a link of their own (`Route::beside`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    beside: BTreeSet<String>,
    /// Slot fingerprint → the entry that was there.
    grants: BTreeMap<String, String>,
    /// The receipt whose rollback left this record alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<String>,
    /// Nothing is written yet: which connection it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ahead: Option<Ahead>,
    /// What the last release rested on. It stays when the release does not count any more, and
    /// allows nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    was: Option<Basis>,
}
/// A recorded release that waits for its landings to be applied ([`super::ahead`]).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ahead {
    place: String,
    entry: String,
    secrets: BTreeSet<String>,
}
type Records = BTreeMap<String, Record>;

fn place(r: &Route) -> Result<String> {
    match r.ahead {
        // What was recorded for another content is another record.
        true => digest_json(&("ahead", &r.path, &r.pointer, &r.fingerprint)),
        false => at(&r.path, &r.pointer),
    }
}
pub(super) fn hashed(id: &str) -> String {
    sha256_hex(id.as_bytes())
}
fn at(path: &Path, pointer: &str) -> Result<String> {
    digest_json(&(path, pointer))
}
fn parse(node: &Option<NodeState>) -> Records {
    match node {
        // Our own file, as the receipt says. What earlier versions wrote does not count: the
        // first did not say who reads a place, the next bound it to every change below `sets/`,
        // with digests that match none of this version.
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
        out.insert(hashed(id), bound);
    }
    Ok(out)
}

impl Record {
    fn new(r: &Route, was: Option<Basis>) -> Result<Self> {
        let ahead = match r.ahead {
            true => Some(Ahead {
                place: at(&r.path, &r.pointer)?,
                entry: hashed(&r.server),
                secrets: r.asks.slots.iter().map(|s| hashed(&s.id)).collect(),
            }),
            false => None,
        };
        Ok(Self {
            readers: readers(r)?,
            beside: r.beside.keys().cloned().collect(),
            ahead,
            was,
            ..Self::default()
        })
    }

    /// It does not count any more. What it was is worth keeping while one of its landings is
    /// known on this machine or in a layout of the library (`here`, as in `readers`).
    fn lapse(mut self, here: &BTreeSet<String>) -> Option<Self> {
        self.grants.clear();
        let was = self.was.as_ref()?;
        was.readers
            .keys()
            .any(|id| here.contains(id))
            .then_some(self)
    }

    /// Who reads the file through a link now and was not there when this was confirmed: nothing
    /// here counts until the person says so again, or the link is gone.
    fn newcomers<'a>(&self, r: &'a Route) -> Vec<&'a str> {
        let all = r.beside.iter().filter(|(id, _)| !self.beside.contains(*id));
        all.map(|(_, words)| words.as_str()).collect()
    }

    /// Every landing that reads the place now was confirmed, as it is bound now. One that is
    /// switched off or leaves asks for nothing, so having been confirmed is enough.
    fn knows(&self, r: &Route) -> bool {
        r.readers().into_iter().all(|id| {
            let confirmed = self.readers.get(&hashed(id));
            match r.takers.get(id) {
                Some(Some(bound)) => confirmed == Some(bound),
                _ => confirmed.is_some(),
            }
        })
    }

    fn counts(&self, r: &Route) -> bool {
        self.knows(r) && self.newcomers(r).is_empty()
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
/// The record of what is released where.
pub fn record_path(paths: &LocalPaths) -> PathBuf {
    paths.config_dir().join("grants.json")
}
fn path(env: &ServiceEnv) -> PathBuf {
    record_path(env.paths())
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
                    "密钥使用许可记录 {} 读不了：它不是普通文件，或者这个账户读不到它。先把它移走，再试一次",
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
        let said =
            "密钥使用许可记录丢了或坏了，从这次起重新记。以前允许过的其他连接要各自再允许一次";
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
    /// Also what is recorded for landings that are not written there yet.
    pub fn forget(&mut self, path: &Path, pointer: &str) -> Result<()> {
        let at = at(path, pointer)?;
        self.grants.remove(&at);
        self.grants
            .retain(|_, r| r.ahead.as_ref().is_none_or(|a| a.place != at));
        Ok(())
    }

    /// The recorded releases one of whose landings is `target`.
    fn waiting<'a>(
        &'a self,
        target: &str,
    ) -> impl Iterator<Item = (&'a String, &'a Record, &'a Ahead)> {
        let target = hashed(target);
        let all = self.grants.iter();
        all.filter(move |(_, r)| r.readers.contains_key(&target))
            .filter_map(|(at, r)| Some((at, r, r.ahead.as_ref()?)))
    }
    pub fn is_recorded(&self, target: &str) -> bool {
        self.waiting(target).next().is_some()
    }
    pub fn recorded(&self, target: &str, server: &str) -> bool {
        let entry = hashed(server);
        self.waiting(target).any(|(_, _, a)| a.entry == entry)
    }
    /// Those of `target` that have secret `id`, for `entry` or for any connection: where each is
    /// on record, for how many landings, and the connection ([`hashed`]).
    pub fn recorded_with(
        &self,
        target: &str,
        id: &str,
        entry: Option<&str>,
    ) -> Vec<(String, usize, String)> {
        let (id, entry) = (hashed(id), entry.map(hashed));
        self.waiting(target)
            .filter(|(_, _, a)| a.secrets.contains(&id))
            .filter(|(_, _, a)| entry.as_ref().is_none_or(|e| e == &a.entry))
            .map(|(at, r, a)| (at.clone(), r.readers.len(), a.entry.clone()))
            .collect()
    }
    pub fn drop_recorded(&mut self, at: &str) {
        self.grants.remove(at);
    }

    /// Whether `readers` are among those who were confirmed to read `r`.
    pub fn confirmed(&self, r: &Route, readers: &BTreeSet<String>) -> Result<bool> {
        let record = self
            .grants
            .get(&place(r)?)
            .filter(|record| record.counts(r));
        Ok(record.is_some_and(|record| {
            let mut all = readers.iter();
            all.all(|id| record.readers.contains_key(&hashed(id)))
        }))
    }

    /// What was recorded for `r` is written: `readers` read it from now on. It stays on record
    /// for landings of `asleep` that are not among `opened`.
    pub fn written(
        &mut self,
        r: &Route,
        readers: &BTreeSet<String>,
        opened: &BTreeSet<String>,
        asleep: &BTreeSet<String>,
        installed: &str,
        mut basis: Basis,
    ) -> Result<()> {
        let key = place(r)?;
        let mut record = self.grants.get(&key).cloned().ok_or_else(pending)?;
        if !(r.takers.keys()).any(|id| asleep.contains(id) && !opened.contains(id)) {
            self.grants.remove(&key);
        }
        let readers: BTreeSet<String> = readers.iter().map(|id| hashed(id)).collect();
        record.readers.retain(|id, _| readers.contains(id));
        record.ahead = None;
        // One it stays on record for reads nothing yet.
        basis.readers.clone_from(&record.readers);
        record.was = Some(basis);
        for n in 0..r.asks.slots.len() {
            record.grants.insert(r.key(n)?, installed.to_owned());
        }
        self.grants.insert(at(&r.path, &r.pointer)?, record);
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
    pub fn retain(&mut self, batch: &Batch) -> Result<()> {
        let mut live = Records::new();
        let known = &batch.effective.ledger;
        let known = known.landings.values().chain(&known.left);
        let known = known.map(|l| &l.target.id);
        // One that was given back, or that another layout has, may come back.
        let here = known.chain(&batch.laid_out).map(|id| hashed(id)).collect();
        for r in batch.routes.iter().chain(&batch.ahead) {
            let at = place(r)?;
            let private = r.before.as_ref().and_then(NodeState::mode);
            let Some(mut record) = self.grants.remove(&at) else {
                continue;
            };
            if !r.active() || private.is_some_and(|mode| mode != 0o600) || !record.knows(r) {
                live.extend(record.lapse(&here).map(|record| (at, record)));
                continue;
            }
            let readers: BTreeSet<String> = r.readers().into_iter().map(hashed).collect();
            record.readers.retain(|id, _| readers.contains(id));
            record.beside.retain(|id| r.beside.contains_key(id));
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
            let reader = hashed(&s.target);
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
        // What was confirmed for other readers does not count for these. A release that ended
        // only says what it was: who reads the place is what was confirmed this time.
        let mut record = match self.grants.remove(&at) {
            Some(record) if !record.grants.is_empty() && record.counts(r) => record,
            other => Record::new(r, other.and_then(|record| record.was))?,
        };
        record.grants.insert(r.key(n)?, r.current.clone());
        self.grants.insert(at, record);
        Ok(())
    }
    pub fn approved(&self, r: &Route, n: usize) -> Result<bool> {
        let record = self
            .grants
            .get(&place(r)?)
            .filter(|record| record.counts(r));
        let key = r.key(n)?;
        Ok(record.is_some_and(|record| record.grants.get(&key) == Some(&r.current)))
    }
    /// In words, who has come to read `r` through a link since it was released.
    pub fn newcomers<'a>(&self, r: &'a Route) -> Result<Vec<&'a str>> {
        let record = self.grants.get(&place(r)?).filter(|record| record.knows(r));
        Ok(record.map_or_else(Vec::new, |record| record.newcomers(r)))
    }
    /// The same whatever else became another one since then.
    pub fn came<'a>(&self, r: &'a Route) -> Result<Vec<&'a str>> {
        let record = self.grants.get(&place(r)?);
        Ok(record.map_or_else(Vec::new, |record| record.newcomers(r)))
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
        if let Some(aside) = self.aside() {
            let there = read_node(env.guard(), &aside)?;
            let kept = self.before.as_ref().and_then(|node| match node {
                NodeState::File { content, .. } => {
                    Some(NodeState::file_mode(content.clone(), 0o600))
                }
                _ => None,
            });
            if there != kept {
                writes.0.changes.push(FileChange {
                    path: aside,
                    before: there,
                    after: kept,
                    fragments: vec![],
                });
            }
        }
        let mut after = self.before.clone();
        if let Some(change) = self.change()? {
            after.clone_from(&change.after);
            writes.0.changes.insert(0, change);
        }
        if writes.0.changes.is_empty() {
            return Ok(None);
        }
        let receipt = install(&Writer::new(lock.paths()), lock, &writes.0)?;
        (self.before, self.afresh) = (after, false);
        Ok(receipt)
    }
    pub fn change(&self) -> Result<Option<FileChange>> {
        if !self.afresh && self.before.is_none() && self.grants.is_empty() {
            return Ok(None);
        }
        let after = Some(NodeState::file_mode(
            serde_json::to_vec(&self.grants)?,
            0o600,
        ));
        Ok((after != self.before).then_some(FileChange {
            path: self.path.clone(),
            before: self.before.clone(),
            after,
            fragments: vec![],
        }))
    }
}

/// `plan` takes back a takeover that failed, receipt `id`, before anything else happened: what
/// was released before it counts as it did.
pub fn undone(env: &ServiceEnv, id: &str, plan: &mut Changeset) -> Result<()> {
    let path = path(env);
    for c in plan.changes.iter_mut().filter(|c| c.path == path) {
        if c.after.is_none() {
            continue;
        }
        let mut records = parse(&c.after);
        for record in records.values_mut() {
            record.kept = Some(id.to_owned());
        }
        c.after = Some(NodeState::file_mode(serde_json::to_vec(&records)?, 0o600));
    }
    Ok(())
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

/// The write touched what was released, so a connection goes back only as the library has it
/// now. Releasing the secret again does not help: the content has to be there first.
fn unlike(path: &Path, was: &Fragment, why: &str) -> crate::Error {
    let at = was.locator.as_deref().unwrap_or_default();
    let shown = path.display();
    Code::Blocked
        .err(format!(
            "撤回要把 {shown} 里的 {at} 放回当时的样子。那次写入动过密钥使用许可，所以要照知识库现在的内容核对，{why}，没有撤回，什么都没改。先把知识库里这一处改回当时的内容，再撤回；只想用知识库现在的内容，就重新写入这份配置"
        ))
        .details(json!({"reason": "source_changed", "path": path, "at": at}))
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
                        false => unlike(&change.path, previous, "现在读不出知识库里的内容来核对"),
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
                    _ => unlike(&change.path, previous, "这一处现在和当时不一样"),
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

#[cfg(test)]
#[test]
fn a_takeover_that_fails_leaves_every_release_as_it_was() {
    use crate::v2::contract::LegacyDirs;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let lock = env.lock().unwrap();
    let writer = Writer::new(env.paths());
    let records = |ids: &[&str]| {
        let record = |id: &&str| {
            let one = BTreeMap::from([(hashed(id), hashed("x"))]);
            let ahead = Some(Ahead {
                place: hashed("place"),
                entry: hashed("press"),
                secrets: BTreeSet::new(),
            });
            let record = Record {
                readers: one.clone(),
                beside: BTreeSet::new(),
                grants: one,
                kept: None,
                ahead: ahead.filter(|_| id.starts_with("waits")),
                was: None,
            };
            (hashed(id), record)
        };
        let all: Records = ids.iter().map(record).collect();
        NodeState::file_mode(serde_json::to_vec(&all).unwrap(), 0o600)
    };
    let (before, after) = (records(&["has", "waits"]), records(&["has", "written"]));
    let mut last = None;
    let mut receipt = String::new();
    for node in [before, after] {
        let changes = Changeset {
            changes: vec![FileChange {
                path: path(&env),
                before: last.replace(node.clone()),
                after: Some(node),
                fragments: vec![],
            }],
            ..Default::default()
        };
        receipt = writer.apply(&lock, &changes).unwrap().unwrap().id;
    }
    let mut back = writer.rollback_plan(&receipt).unwrap();
    undone(&env, &receipt, &mut back).unwrap();
    writer.apply(&lock, &back).unwrap();
    let now = Ledger::load(&env).unwrap();
    let all: Vec<&String> = now.grants.keys().collect();
    let mut wanted = [hashed("has"), hashed("waits")];
    wanted.sort();
    assert_eq!(all, wanted.iter().collect::<Vec<_>>());
    assert!(now.recorded("waits", "press") && !now.is_recorded("has"));
}
