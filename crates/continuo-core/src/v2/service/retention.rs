//! Clearing the writer's stored copies when nothing needs them any more (`docs/sync.md`
//! 「写入、失败和撤回」, `docs/m1-interfaces.md` §12.46).
//!
//! A copy goes when it is 30 days old, 50 applies have followed it, and it is none of these:
//! * the backup of a write `local.rollback` can still undo, and the ledger copy that needs;
//! * what `local.takeover_revert` reads while its batch has not been given back;
//! * the copy a hand edit is compared with now.
//!
//! One with text of an encrypted entry, or of a file a secret was released in, goes after 30
//! days: neither the count nor a rollback keeps it, only the other two do. Which value to look for
//! in a file somebody edited is then known from the library (`secrets/grants/known.rs`).
//!
//! It runs after an operation that writes, after every sync round whatever came of it, and
//! after the first operation of an opened App. The operation is over by then: a failure, or
//! another holder of the lock, only means that the next one looks again.
use super::{
    effective_ops::{now, switch_owner},
    native_ops::{candidates, records, undoable},
    state::{trusted_staging, RepoState},
    ServiceEnv,
};
use crate::{
    v2::{
        contract::{
            receipt::tightened, Caller, Changeset, Fragment, FragmentSource, LocalPaths, Origin,
            Receipt,
        },
        effective::{self, held, Ledger, KEEP_RECORDS},
        secrets::{grants, sealed::Confidential},
        takeover::store,
        writer::{Side, Writer},
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// Copies removed after one operation; the rest waits for the next one.
const LIMIT: usize = 100;

/// Data directories an App of this process has already looked through.
static OPENED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Look for expired copies when `caller`'s operation, now over, is one that calls for it.
pub(super) fn after(env: &ServiceEnv, caller: &Caller, writes: bool) {
    let opened = || OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = env.paths().config_dir();
    let first = caller.origin() == Origin::App && !opened().contains(dir);
    if writes || first {
        match clear(env, now(), LIMIT) {
            Ok(_) if first => {
                opened().insert(dir.to_path_buf());
            }
            Err(e) if !crate::v2::contract::Code::Busy.is(&e) => {
                // The operation is already complete. Never copy a path or raw I/O
                // error from private storage into a status response.
                if let Ok(_lock) = env.clone().with_lock_wait(Duration::ZERO).lock() {
                    let path = env.paths().state().join("cleanup.txt");
                    let _ = super::state::write_private(env, &path,
                        "本机清理未完成，可能仍有过期的敏感内容。请检查本机记录、磁盘空间和权限后再同步。");
                }
            }
            _ => {}
        }
    }
}

/// Publishing a text precedes publishing its receipt. A crash may leave
/// the only old file here, including after the last manifest was discarded.
fn old_objects(env: &ServiceEnv, now: u64) -> Result<bool> {
    for name in ["texts", "applies"] {
        let dir = env.paths().state().join(name);
        env.guard().verify(&dir)?;
        let files = match std::fs::read_dir(dir) {
            Ok(files) => files,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for file in files {
            let file = file?;
            let ty = file.file_type()?;
            let archive =
                ty.is_dir() && file.file_name().to_string_lossy().starts_with(".damaged-");
            if !ty.is_file() && !archive {
                continue;
            }
            let at = file
                .metadata()?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            if now.saturating_sub(at.as_secs()) >= effective::KEEP_SECS {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Remove up to `limit` expired copies. Nothing is locked or read until one is old enough.
fn clear(env: &ServiceEnv, now: u64, limit: usize) -> Result<usize> {
    let paths = env.paths();
    let writer = Writer::new(paths);
    if !writer.any_aged(now)? && !old_objects(env, now)? {
        return Ok(0);
    }
    let Some(library) = RepoState::load(env)? else {
        return Ok(0);
    };
    // Whoever holds the lock comes first.
    let lock = env.clone().with_lock_wait(Duration::ZERO).lock()?;
    let takeovers = store::load_state(paths)?;
    // A takeover or revert that stopped is finished by the next operation, with everything it
    // may need still there.
    if takeovers.pending.is_some() {
        return Ok(0);
    }
    writer.settled()?;
    let mut receipts = writer.receipts()?;
    let aged = writer.aged(now)?;
    let mut batches = Vec::new();
    for batch in takeovers.batches.iter().filter(|b| b.revertible()) {
        let at = |id: &String| receipts.iter().position(|r| &r.id == id);
        match batch.receipt_id.as_ref().and_then(at) {
            Some(at) => batches.push(at),
            None => {
                return Err(
                    crate::v2::contract::Code::Io.err("缺少接管批次的写入回执，不能清理备份")
                )
            }
        }
    }
    let switches = writer.switch_receipts()?;
    let confidential = Confidential::load(&trusted_staging(env, &library));
    let mut current = Ledger::load_among(paths, &writer, &receipts)?;
    if current.ledger.expire(now, &confidential) {
        let change = current
            .ledger
            .change_with(&lock, &current.node, &confidential)?;
        current.node.clone_from(&change.after);
        if let Some(r) = writer.apply(
            &lock,
            &Changeset {
                changes: vec![change],
                ..Default::default()
            },
        )? {
            receipts.push(r);
        }
    }
    let left = writer.discard_leftovers(&lock, now, limit)?;
    let records = records(paths);
    let ordinary: BTreeSet<&str> = candidates(&receipts, &library.repo, paths.config_dir())
        .filter(|r| switch_owner(&switches, &r.changeset).is_none())
        .filter(|r| undoable(&writer, &receipts, r, &records))
        .map(|r| r.id.as_str())
        .collect();
    let stored = writer.copies()?;
    let history = History {
        receipts: &receipts,
        aged: &aged,
        stored: &stored,
        library: &library.repo,
        paths,
        ledger: effective::ledger_path(paths),
        records: &records,
    };
    let (mut out, old) = history.unneeded(&ordinary, &batches);
    // Classify both groups: even ordinary-age files may contain text
    // encrypted after they were written.
    let released = released(&receipts, &grants::record_path(paths));
    let (mut first, old): (Vec<_>, Vec<_>) = (old.into_iter())
        .partition(|(r, index, side)| released.contains(&(r.id.as_str(), *index, *side)));
    let mut retiring = BTreeSet::new();
    if !confidential.unknown() {
        first.extend(history.encrypted(&writer, old, &confidential));
        let mut sensitive = history.encrypted(&writer, out.clone(), &confidential);
        sensitive.extend(first.iter().copied());
        retiring = effective::retiring(paths, &writer, &sensitive, &confidential);
    }
    first.append(&mut out);
    let out = first;
    let gone = left + writer.discard_expired(&lock, out, limit - left)?;
    let warning = effective::collect(
        &lock,
        &writer,
        &receipts,
        current.node.as_ref(),
        now,
        &confidential,
        &retiring,
    )?;
    let path = paths.state().join("cleanup.txt");
    let prior = super::state::read_state(env, &path)?;
    if prior != warning {
        match warning {
            Some(message) => super::state::write_private(env, &path, &message)?,
            None => std::fs::remove_file(&path)?,
        }
    }
    Ok(gone)
}

pub(super) fn warning(env: &ServiceEnv) -> Option<String> {
    super::state::read_state(env, &env.paths().state().join("cleanup.txt"))
        .ok()
        .flatten()
}

/// Apply the same classification as retention before a copy gets a name.
/// A recovery with an unreadable history errs on the side of a separate copy.
pub(crate) fn apart(
    lock: &crate::v2::contract::TxLock,
    writer: &Writer,
    receipt: &Receipt,
    side: Side,
) -> Result<BTreeSet<PathBuf>> {
    let paths = lock.paths();
    let paths_of = || receipt.entries.iter().map(|e| e.path.clone()).collect();
    if !paths.staging().exists() {
        return Ok(BTreeSet::new());
    }
    let mut receipts = match writer.receipts() {
        Ok(r) => r,
        Err(_) => return Ok(paths_of()),
    };
    if receipts.last().is_none_or(|r| r.id != receipt.id) {
        receipts.push(receipt.clone());
    }
    let staged =
        crate::v2::git::publish::Staging::new(paths, crate::v2::git::control::Git::default())
            .with_guard(lock.guard().clone());
    let confidential = Confidential::load(&staged);
    let mut private = released(&receipts, &grants::record_path(paths));
    let none = BTreeSet::new();
    let ledger = effective::ledger_path(paths);
    let history = History {
        receipts: &receipts,
        aged: &none,
        stored: &none,
        library: Path::new(""),
        paths,
        ledger: ledger.clone(),
        records: &[],
    };
    private.extend(history.rendered(&confidential));
    Ok(receipt
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let hidden = private.contains(&(receipt.id.as_str(), i, side))
                || held::entry_of(paths, &e.path).is_some_and(|entry| confidential.covers(&entry))
                || e.path
                    .ancestors()
                    .filter_map(|root| e.path.strip_prefix(root).ok()?.to_str())
                    .any(|file| confidential.covers_file(file));
            hidden.then(|| e.path.clone())
        })
        .collect())
}

/// Copies of agents' files a released secret may be in: from the write that released one there
/// to the one that took it back, `grants` being the record both write. Only those two know what
/// they look for and leave nothing of it. After anything else (the connection changed, went, got
/// another name, or is nobody's any more) a person may have put the value elsewhere in the
/// file, and it counts as there until the file goes.
pub(super) fn released<'a>(
    receipts: &'a [Receipt],
    grants: &Path,
) -> BTreeSet<(&'a str, usize, Side)> {
    let mut last: BTreeMap<&Path, &[Fragment]> = BTreeMap::new();
    let mut there: BTreeMap<&Path, BTreeSet<Option<&str>>> = BTreeMap::new();
    // Digests of connections: any that is on record, and those with a value.
    let (mut known, mut values) = (BTreeSet::new(), BTreeSet::new());
    let mut out = BTreeSet::new();
    for r in receipts {
        let grant = r.entries.iter().any(|e| e.written && e.path == grants);
        for (index, e) in r.entries.iter().enumerate() {
            let was = last.insert(&e.path, &e.fragments).unwrap_or_default();
            let regions = there.entry(&e.path).or_default();
            if !regions.is_empty() {
                out.insert((r.id.as_str(), index, Side::Before));
            }
            for f in e.fragments.iter().filter(|f| grants::server(f).is_some()) {
                let Some(digest) = f.sha256.as_deref() else {
                    continue;
                };
                // Writes without that record have the name of a secret, or what was released.
                if known.insert(digest) && grant {
                    values.insert(digest);
                }
                let mut before = was.iter().filter(|w| w.locator == f.locator);
                let had = before.any(|w| w.sha256.as_deref().is_some_and(|d| values.contains(d)));
                if values.contains(digest) {
                    regions.insert(f.locator.as_deref());
                } else if grant && had {
                    regions.remove(&f.locator.as_deref());
                }
            }
            if e.after.is_none() {
                regions.clear();
            }
            if !regions.is_empty() {
                out.insert((r.id.as_str(), index, Side::After));
            }
        }
    }
    out
}

/// One stored copy: its receipt, the entry in it, and which of the two.
type Stored<'a> = (&'a Receipt, usize, Side);

struct History<'a> {
    /// Oldest first.
    receipts: &'a [Receipt],
    aged: &'a BTreeSet<String>,
    /// Names of the copies that are left.
    stored: &'a BTreeSet<String>,
    library: &'a Path,
    paths: &'a LocalPaths,
    ledger: PathBuf,
    /// The ledger and the other [`records`].
    records: &'a [PathBuf],
}

impl<'a> History<'a> {
    /// Past both limits. An apply is a receipt that wrote an agent's file. One that only moved
    /// Continuo's own records or the library on counts every receipt that followed it, or a
    /// machine whose agent files rarely change would keep every version of the effective ledger.
    fn expired(&self) -> Vec<bool> {
        let mut applies = 0;
        let config = self.paths.config_dir();
        let mut out: Vec<bool> = (self.receipts.iter().rev().enumerate())
            .map(|(later, r)| {
                let own = !r.entries.iter().any(|e| {
                    e.written && !e.path.starts_with(config) && !e.path.starts_with(self.library)
                });
                let followed = if own { later } else { applies };
                applies += usize::from(!own);
                followed >= KEEP_RECORDS && self.aged.contains(&r.id)
            })
            .collect();
        out.reverse();
        out
    }

    /// Copies nothing needs, oldest first, and those of receipts 30 days old that stay for now
    /// unless they hold encrypted text or a released secret. `ordinary` are the receipts
    /// `local.rollback` would undo from their own copies, `batches` the receipts of takeovers
    /// that can still be given back: what a revert reads is in neither list, and neither is what
    /// drift compares.
    fn unneeded(
        &self,
        ordinary: &BTreeSet<&str>,
        batches: &[usize],
    ) -> (Vec<Stored<'a>>, Vec<Stored<'a>>) {
        let expired = self.expired();
        // For each path, the newest receipt that lists it: its owner and what drift compares.
        let mut newest: BTreeMap<&Path, (usize, usize)> = BTreeMap::new();
        let mut written: BTreeMap<&Path, Vec<(usize, usize)>> = BTreeMap::new();
        for (at, r) in self.receipts.iter().enumerate() {
            for (index, e) in r.entries.iter().enumerate() {
                newest.insert(&e.path, (at, index));
                if e.written && self.records.contains(&e.path) {
                    written.entry(&e.path).or_default().push((at, index));
                }
            }
        }
        let entry = |(at, index): (usize, usize)| &self.receipts[at].entries[index];
        let config = self.paths.config_dir();
        // Receipts and single backups a rollback reads.
        let mut whole: BTreeSet<usize> = BTreeSet::new();
        let mut backups: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (at, r) in self.receipts.iter().enumerate() {
            // Its files are as it left them, whatever a later write that was undone did.
            let stands = || {
                let mut own = r.entries.iter();
                let later = &self.receipts[at + 1..];
                own.all(|e| {
                    let now = || &entry(newest[e.path.as_path()]).after;
                    let own = !e.written || e.path.starts_with(config);
                    own || *now() == e.after || *now() == tightened(later, &e.path, &e.after)
                })
            };
            if ordinary.contains(r.id.as_str()) && (!expired[at] || stands()) {
                whole.insert(at);
                // What it left in a record is read from the next write of that one.
                for writes in written.values() {
                    backups.extend(writes.iter().find(|l| l.0 > at));
                }
            }
        }
        // The same for the revert of a takeover.
        let mut taken: BTreeSet<(usize, usize)> = BTreeSet::new();
        let ledgers = written.remove(self.ledger.as_path()).unwrap_or_default();
        for &batch in batches {
            // The revert puts back what each file was when Continuo first wrote it after the
            // takeover, and the ledger from any write that replaced the same one.
            let mut seen = BTreeSet::new();
            for (at, r) in self.receipts.iter().enumerate().skip(batch + 1) {
                for (index, e) in r.entries.iter().enumerate() {
                    if seen.insert(e.path.as_path()) {
                        taken.insert((at, index));
                    }
                }
            }
            if let Some(own) = ledgers.iter().find(|l| l.0 == batch) {
                let replaced = &entry(*own).before;
                taken.extend(ledgers.iter().filter(|l| &entry(**l).before == replaced));
            }
        }
        let left = |name: &Option<String>| name.as_ref().is_some_and(|n| self.stored.contains(n));
        let (mut out, mut old) = (Vec::new(), Vec::new());
        for (at, r) in self.receipts.iter().enumerate() {
            if !self.aged.contains(&r.id) || batches.contains(&at) {
                continue;
            }
            let spent = expired[at] && !whole.contains(&at);
            for (index, e) in r.entries.iter().enumerate() {
                let here = (at, index);
                if left(&e.backup) && !taken.contains(&here) {
                    let list = match spent && !backups.contains(&here) {
                        true => &mut out,
                        false => &mut old,
                    };
                    list.push((r, index, Side::Before));
                }
                if left(&e.baseline) && newest[e.path.as_path()] != here {
                    let list = match spent {
                        true => &mut out,
                        false => &mut old,
                    };
                    list.push((r, index, Side::After));
                }
            }
        }
        (out, old)
    }

    /// Those of `copies` that hold text of an entry encrypted now or at any time before. A copy
    /// is one file: what else is in it goes with it.
    fn encrypted(
        &self,
        writer: &Writer,
        copies: Vec<Stored<'a>>,
        confidential: &Confidential,
    ) -> Vec<Stored<'a>> {
        let rendered = self.rendered(confidential);
        // The ledger one write left is the one the next replaced.
        let mut ledgers: BTreeMap<&str, bool> = BTreeMap::new();
        let mut holds = |(r, index, side): &Stored<'a>| {
            let e = &r.entries[*index];
            let digest = match side {
                Side::Before => &e.before,
                Side::After => &e.after,
            };
            if e.path == self.ledger {
                let key = digest.as_deref().unwrap_or_default();
                if let Some(&known) = ledgers.get(key) {
                    return known;
                }
                // A broken manifest tells us nothing about another copy with
                // the same digest. Only cache answers from a readable ledger.
                let Some(node) = writer.copy(r, *index, *side) else {
                    return false;
                };
                let Ok(l) = Ledger::current(self.paths, &Some(node)) else {
                    return false;
                };
                let encrypted = l.unavailable_private()
                    || l.landings.values().any(|landing| {
                        effective::store::landing_confidential(landing, confidential)
                    })
                    || l.quotes().iter().any(|(k, id)| confidential.holds(*k, id));
                ledgers.insert(key, encrypted);
                return encrypted;
            }
            if let Some(entry) = held::entry_of(self.paths, &e.path) {
                return confidential.covers(&entry);
            }
            // The first encryption of an entry removes its plain files from the library.
            if let Ok(file) = e.path.strip_prefix(self.library) {
                return file.to_str().is_none_or(|f| confidential.covers_file(f));
            }
            rendered.contains(&(r.id.as_str(), *index, *side))
        };
        copies.into_iter().filter(|copy| holds(copy)).collect()
    }

    /// Copies of agents' files with text Continuo wrote there from an encrypted entry. A region
    /// nobody manages any more still has its text until a write replaces it or the file goes.
    fn rendered(&self, confidential: &Confidential) -> BTreeSet<(&'a str, usize, Side)> {
        let mut there: BTreeMap<&Path, BTreeSet<Option<&str>>> = BTreeMap::new();
        let mut out = BTreeSet::new();
        for r in self.receipts {
            for (index, e) in r.entries.iter().enumerate() {
                let regions = there.entry(&e.path).or_default();
                if !regions.is_empty() {
                    out.insert((r.id.as_str(), index, Side::Before));
                }
                for f in &e.fragments {
                    let from = |s: &FragmentSource| confidential.holds(s.kind, &s.id);
                    match f.sha256.is_some() && f.sources.iter().any(from) {
                        true => regions.insert(f.locator.as_deref()),
                        false => regions.remove(&f.locator.as_deref()),
                    };
                }
                if e.after.is_none() {
                    regions.clear();
                }
                if !regions.is_empty() {
                    out.insert((r.id.as_str(), index, Side::After));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::{EntryKind, Fragment, Layer, ReceiptEntry};

    fn region(locator: Option<&str>, id: &str, there: bool) -> Fragment {
        Fragment {
            locator: locator.map(str::to_owned),
            sources: vec![FragmentSource {
                kind: EntryKind::Note,
                id: id.into(),
                layer: Layer::Common,
                sha256: String::new(),
            }],
            readers: vec![],
            sha256: there.then(String::new),
            mode: None,
        }
    }

    /// Which copies of one file hold encrypted text, write by write: `(before, after)`.
    fn marks(writes: Vec<(bool, Vec<Fragment>)>) -> Vec<(bool, bool)> {
        let receipts: Vec<Receipt> = (writes.into_iter().enumerate())
            .map(|(n, (there, fragments))| Receipt {
                id: n.to_string(),
                changeset: String::new(),
                writes: 1,
                entries: vec![ReceiptEntry {
                    path: "/agent/AGENTS.md".into(),
                    before: None,
                    after: there.then(String::new),
                    before_mode: None,
                    after_mode: None,
                    backup: None,
                    baseline: None,
                    written: true,
                    fragments,
                }],
                reverts: None,
                rebuilt: None,
                tightens: false,
            })
            .collect();
        let (none, paths) = (BTreeSet::new(), LocalPaths::for_home(Path::new("/home")));
        let history = History {
            receipts: &receipts,
            aged: &none,
            stored: &none,
            library: Path::new("/library"),
            paths: &paths,
            ledger: "/ledger".into(),
            records: &[],
        };
        let found = history.rendered(&Confidential::of(&["notes/lamp"]));
        let has = |r: &Receipt, side| found.contains(&(r.id.as_str(), 0, side));
        (receipts.iter())
            .map(|r| (has(r, Side::Before), has(r, Side::After)))
            .collect()
    }

    #[test]
    fn a_copy_counts_from_the_write_that_put_encrypted_text_there_to_the_one_that_took_it() {
        let (at, key) = (Some("block"), Some("/key"));
        let lamp = |there| region(at, "lamp", there);
        let open = || region(key, "open", true);
        // Put there, next to plain text, and removed.
        assert_eq!(
            marks(vec![
                (true, vec![open()]),
                (true, vec![open(), lamp(true)]),
                (true, vec![open(), lamp(false)]),
                (true, vec![open()]),
            ]),
            [(false, false), (false, true), (true, false), (false, false)]
        );
        // Not managed any more: the text is still in the file when another region is written.
        assert_eq!(
            marks(vec![
                (true, vec![lamp(true)]),
                (true, vec![]),
                (true, vec![open()]),
                (true, vec![open(), region(at, "open", true)]),
            ]),
            [(false, true), (true, true), (true, true), (true, false)]
        );
        // The file went.
        assert_eq!(
            marks(vec![
                (true, vec![region(None, "lamp", true)]),
                (false, vec![]),
                (true, vec![]),
            ]),
            [(false, true), (true, false), (false, false)]
        );
    }

    /// Which copies of one file may have a released secret in them, write by write. A write is
    /// what it recorded of each connection there (`-`: the connection went) and whether it wrote
    /// the record of grants; without connections: the file went.
    fn secret(writes: &[(&[(&str, &str)], bool)]) -> Vec<(bool, bool)> {
        let entry = |path: &str, fragments: Vec<Fragment>, there: bool| ReceiptEntry {
            path: path.into(),
            before: None,
            after: there.then(String::new),
            before_mode: None,
            after_mode: None,
            backup: None,
            baseline: None,
            written: true,
            fragments,
        };
        let connection = |(id, digest): &(&str, &str)| {
            let mut f = region(Some(&format!("/mcp/{id}")), id, false);
            f.sources[0].kind = EntryKind::Mcp;
            f.sha256 = (*digest != "-").then(|| (*digest).to_owned());
            f
        };
        let receipts: Vec<Receipt> = (writes.iter().enumerate())
            .map(|(n, (all, grant))| {
                let fragments = all.iter().map(connection).collect();
                let file = entry("/agent/config", fragments, !all.is_empty());
                let record = grant.then(|| entry("/grants", vec![], true));
                Receipt {
                    id: n.to_string(),
                    changeset: String::new(),
                    writes: 1,
                    entries: record.into_iter().chain([file]).collect(),
                    reverts: None,
                    rebuilt: None,
                    tightens: false,
                }
            })
            .collect();
        let found = released(&receipts, Path::new("/grants"));
        assert!(found.iter().all(|(id, index, _)| {
            let r: &Receipt = &receipts[id.parse::<usize>().unwrap()];
            r.entries[*index].path.ends_with("config")
        }));
        let has = |r: &Receipt, side| found.contains(&(r.id.as_str(), r.entries.len() - 1, side));
        (receipts.iter())
            .map(|r| (has(r, Side::Before), has(r, Side::After)))
            .collect()
    }

    #[test]
    fn a_copy_counts_from_the_release_to_the_write_that_took_it_back() {
        let (no, yes) = ((false, false), (true, true));
        let (put, took) = ((false, true), (true, false));
        let press = |digest: &'static str| [("press", digest), ("fold", "f")];
        // Nothing was released: whatever the connection becomes, no copy counts.
        let never: [&[_]; 3] = [&press("name"), &press("other"), &[("fold", "f")]];
        assert_eq!(secret(&never.map(|w| (w, false))), [no, no, no]);
        // One of two secrets of a connection was confirmed: nothing is in the file yet.
        assert_eq!(
            secret(&[
                (&press("name"), false),
                (&press("name"), true),
                (&press("value"), true),
                (&press("value"), false),
                (&press("name"), true),
                (&press("name"), false),
            ]),
            [no, no, put, yes, took, no]
        );
        // Another value, and another connection that keeps its own.
        assert_eq!(
            secret(&[
                (&[("press", "name"), ("fold", "f")], false),
                (&[("press", "value"), ("fold", "f")], true),
                (&[("press", "value"), ("fold", "g")], true),
                (&[("press", "next"), ("fold", "g")], true),
                (&[("press", "name"), ("fold", "g")], true),
                (&[("press", "name"), ("fold", "f")], true),
                (&[("press", "value"), ("fold", "f")], true),
            ]),
            [no, put, yes, yes, yes, took, put]
        );
        // Not taken back: the connection was written anew, went, or is no longer on record.
        // Only the file going ends that, or a release that was taken back since.
        let since: [&[_]; 4] = [&press("other"), &press("-"), &[("fold", "f")], &[]];
        for next in since {
            let writes = [
                (&press("name") as &[_], false),
                (&press("value"), true),
                (next, false),
                (&press("name"), false),
                (&press("name"), true),
            ];
            let left = match next.is_empty() {
                true => [no, put, took, no, no],
                false => [no, put, yes, yes, yes],
            };
            assert_eq!(secret(&writes), left, "{next:?}");
        }
        assert_eq!(
            secret(&[
                (&press("name"), false),
                (&press("value"), true),
                (&press("other"), false),
                (&press("again"), true),
                (&press("other"), true),
            ]),
            [no, put, yes, yes, took]
        );
    }

    /// Of `writes`, each the files it changed and whether it only took permissions, followed by
    /// enough applies: the backups that go. The first write can still be rolled back.
    fn gone(writes: &[(&[&str], bool)]) -> Vec<(usize, String)> {
        let mut left: BTreeMap<String, usize> = BTreeMap::new();
        let filler: &[&str] = &["/agent/other"];
        let later = std::iter::repeat_n((filler, false), KEEP_RECORDS);
        let mut version = 0;
        let mut node = |path: &str| {
            version += 1;
            let now = version;
            let was = left.insert(path.to_owned(), now);
            (was.map(|n| n.to_string()), Some(now.to_string()))
        };
        let receipts: Vec<Receipt> = (writes.iter().copied().chain(later).enumerate())
            .map(|(n, (paths, tightens))| Receipt {
                id: n.to_string(),
                changeset: String::new(),
                writes: 1,
                entries: (paths.iter().enumerate())
                    .map(|(index, path)| {
                        let (before, after) = node(path);
                        ReceiptEntry {
                            path: path.into(),
                            before,
                            after,
                            before_mode: None,
                            after_mode: None,
                            backup: Some(backup(n, index)),
                            baseline: None,
                            written: true,
                            fragments: vec![],
                        }
                    })
                    .collect(),
                reverts: None,
                rebuilt: None,
                tightens,
            })
            .collect();
        let aged = receipts.iter().map(|r| r.id.clone()).collect();
        let stored = (receipts.iter().enumerate())
            .flat_map(|(n, r)| (0..r.entries.len()).map(move |index| backup(n, index)))
            .collect();
        let paths = LocalPaths::for_home(Path::new("/home"));
        let history = History {
            receipts: &receipts,
            aged: &aged,
            stored: &stored,
            library: Path::new("/library"),
            paths: &paths,
            ledger: effective::ledger_path(&paths),
            records: &records(&paths),
        };
        let (out, _) = history.unneeded(&BTreeSet::from(["0"]), &[]);
        out.iter()
            .map(|(r, index, _)| {
                let path = &r.entries[*index].path;
                (r.id.parse().unwrap(), path.display().to_string())
            })
            .filter(|(n, _)| *n < writes.len())
            .collect()
    }

    fn backup(n: usize, index: usize) -> String {
        format!("backup-{n}-{index}")
    }

    #[test]
    fn what_a_rollback_reads_stays_however_the_file_and_the_records_went_on() {
        let at = |n: usize, path: &str| (n, path.to_owned());
        let (a, b) = ("/agent/a", "/agent/b");
        assert_eq!(gone(&[(&[a], false), (&[a], false)]), [at(0, a), at(1, a)]);
        // Only other accounts lost something: the write before is still the last one.
        assert_eq!(gone(&[(&[a], false), (&[a], true)]), [at(1, a)]);

        // What a write left in the ledger and in the record of grants is read from the next one
        // that wrote it, although nobody can take that one back any more.
        let paths = LocalPaths::for_home(Path::new("/home"));
        for record in ["effective.json", "grants.json"] {
            let record = paths.config_dir().join(record);
            let record = record.to_str().unwrap();
            let writes: [(&[&str], bool); 4] = [
                (&[a, record], false),
                (&[b, record], false),
                (&[b, record], false),
                (&[b], false),
            ];
            assert_eq!(gone(&writes), [at(1, b), at(2, b), at(2, record), at(3, b)]);
        }
    }
}
