//! `local.receipts`: the writes on this machine that can still be taken back.
//!
//! The list says only what the records and the files themselves tell. What taking a write back
//! would do, and whether something else stands in its way, is worked out for the one write
//! somebody opens (`local.rollback_preview`) or takes back.
//!
//! It is read without the transaction lock, so nobody waits for it. Everything that writes
//! leaves a trace in [`Moment`]; a list that was read across one is dropped and read again.
use super::{
    effective_ops::{switch_owner, SwitchOwner},
    native_ops::{applied, candidates, cleared, inverse, live_record, newest, records},
    repo_ops::text,
    state::active,
    unchanged::identity,
    Ctx,
};
use crate::{
    v2::{
        adapter::transforms::{self, marked},
        contract::{
            api::Change, error::Code, receipt::tightened, FileOp, Fragment, Receipt, ReceiptEntry,
            StructFormat, TxLock,
        },
        diff::format_of,
        effective::{standing::Standing, Ledger, Loaded, RecordIndex as Record},
        secrets::grants,
        sync::Back,
        takeover::{store, verify},
        writer::{is_lost, Writer},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::{Duration, Instant},
};

/// Before looking again while somebody writes.
const PAUSE: Duration = Duration::from_millis(50);

pub(super) fn receipts(ctx: &Ctx, params: &Value) -> Result<Value> {
    let until = Instant::now() + ctx.env.lock_wait;
    let writer = Writer::new(ctx.env.paths());
    loop {
        grants::refresh();
        let before = Moment::now(ctx)?;
        if !at_work(ctx, &writer)? {
            let list = listed(ctx, &writer, text(params, "target"));
            if Moment::now(ctx)? == before {
                return list;
            }
        }
        if Instant::now() >= until {
            return Err(Code::Busy.err("这台电脑上的文件一直在变，这次没读完，请稍后再试"));
        }
        ctx.caller.cancel().check()?;
        std::thread::sleep(PAUSE);
    }
}

/// Somebody is in the middle of a write or a takeover. What an operation that was killed left
/// behind looks the same, but then nobody holds the lock, and the list says what it finds.
fn at_work(ctx: &Ctx, writer: &Writer) -> Result<bool> {
    let (guard, paths) = (ctx.env.guard(), ctx.env.paths());
    if writer.settled().is_ok() && store::load_state(paths)?.pending.is_none() {
        return Ok(false);
    }
    match TxLock::acquire_within(guard, paths, Duration::ZERO) {
        Ok(_) => Ok(false),
        Err(e) if Code::Busy.is(&e) => Ok(true),
        Err(e) => Err(e),
    }
}

/// What tells that something was written here: the directory of journals and receipts, where
/// every write to the agents' files, the effective ledger and an apply round adds a file, and
/// the state of takeovers, which is replaced as a whole.
#[derive(PartialEq)]
struct Moment([Option<String>; 2]);

impl Moment {
    fn now(ctx: &Ctx) -> Result<Self> {
        let paths = ctx.env.paths();
        let of = |path: &Path| match fs::symlink_metadata(path) {
            Ok(meta) => Ok(identity(&meta)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(crate::Error::from(e)),
        };
        Ok(Self([
            of(&paths.writer_state())?,
            of(&store::state_file(paths))?,
        ]))
    }
}

/// Newest first. An apply whose files changed since, a round already undone or whose entries
/// were edited by hand or approved on the same lines again, and a takeover already reverted are
/// not listed. `latest` marks what
/// `local.rollback` picks when no receipt is named.
fn listed(ctx: &Ctx, writer: &Writer, target: Option<&str>) -> Result<Value> {
    writer.settled()?;
    let repo = active(ctx.env)?.state.repo;
    let config = ctx.env.paths().config_dir();
    let all = writer.receipts()?;
    let switches = writer.switch_receipts()?;
    let Loaded { ledger, node } = Ledger::load_among(ctx.env.paths(), writer, &all)?;
    let takeover = store::load_state(ctx.env.paths())?;
    let back = Back::new(&ledger)?;
    // Only what is open is written, and that goes for taking a write back as well: a landing
    // the person gave back is theirs. `None` for one that is not on this machine any more.
    let open = |target: &str| {
        let at = &ledger.landings.get(target)?.instance;
        Some(Standing::of(&ledger, &takeover, target, at) == Standing::Open)
    };
    let stored = writer.stored_at()?;
    let kept = records(ctx.env.paths());
    let cleared = |r: &Receipt| cleared(writer, &all, r, &kept, &stored);
    let latest = newest(&all, &switches, &ledger, target, &repo, config, &cleared);
    let latest = latest.as_ref().map(|chosen| chosen.receipt());
    let live: BTreeSet<&str> = candidates(&all, &repo, config)
        .map(|r| r.id.as_str())
        .collect();
    let records = Records::new(ctx, writer, &all, config);
    let mut rows = Vec::new();
    for (i, r) in all.iter().enumerate().rev() {
        // A takeover's own record says whether it is live: an attempt to give it back that
        // failed and was undone leaves a receipt that reverts it.
        let batch = takeover
            .batches
            .iter()
            .find(|b| b.receipt_id.as_ref() == Some(&r.id) && b.revertible());
        if batch.is_none() && !live.contains(r.id.as_str()) {
            continue;
        }
        let native = || {
            let native = |e: &&ReceiptEntry| written(e, config);
            r.entries.iter().filter(native)
        };
        let readers: BTreeSet<String> = r
            .entries
            .iter()
            .flat_map(|e| &e.fragments)
            .flat_map(|f| f.readers.iter().cloned())
            .collect();
        let targets: BTreeSet<String>;
        let mut row = json!({
            "id": r.id,
            "files": native()
                .map(|e| json!({
                    "path": e.path,
                    "change": Change::between(e.before.is_some(), e.after.is_some(), false),
                }))
                .collect::<Vec<_>>(),
            "latest": latest == Some(r.id.as_str()),
        });
        match switch_owner(&switches, &r.changeset) {
            Some(SwitchOwner::Takeover) => {
                // Only the batch as a whole can be given back (`local.takeover_revert`).
                let Some(batch) = batch else {
                    continue;
                };
                targets = batch.targets.iter().cloned().collect();
                row["kind"] = json!("takeover");
                row["batch"] = json!(batch.batch_id);
                row["at"] = json!(batch.created_at);
            }
            Some(SwitchOwner::Round(id)) => {
                let Some(record) = ledger
                    .record(&id)
                    .filter(|_| live_record(&ledger, &id, target))
                    .filter(|record| records.untouched(record))
                else {
                    continue;
                };
                let changes = record.changes.iter();
                targets = changes.map(|c| c.key.target.clone()).collect();
                if targets.iter().any(|t| open(t) == Some(false)) {
                    continue;
                }
                // A paused target is absent from Back's approved set. That
                // alone does not mean the round was superseded.
                if targets.iter().all(|id| ledger.available(id).is_ok()) {
                    match back.allows(ctx.env.paths(), record) {
                        Ok(false) => continue,
                        Err(e) => row["unavailable"] = json!(e.message),
                        Ok(true) => {}
                    }
                }
                row["kind"] = json!("round");
                row["at"] = json!(record.at);
                row["record"] = json!(id);
            }
            None => {
                let managed = r.entries.iter().map(|e| e.path.as_path()).collect();
                let intact = native().all(|e| {
                    writer.digest_among(&managed, &e.path).is_ok_and(|now| {
                        now == e.after || now == tightened(&all[i + 1..], &e.path, &e.after)
                    })
                });
                if !intact || cleared(r) {
                    continue;
                }
                // An unusable inverse belongs to this row, not the list. Use
                // the authenticated receipt's readers when its ledger is gone.
                let wrote = match applied(ctx, writer, &all, i, &node) {
                    Err(e) => {
                        row["unavailable"] = json!(e.message);
                        None
                    }
                    Ok(of) => of,
                };
                if let Some(e) =
                    native().find(|e| e.backup.is_some() && writer.original(e).is_none())
                {
                    row["unavailable"] = json!(format!(
                        "{} 的备份丢失或损坏，不能退回这次写入。",
                        super::below_home(ctx.env.home(), &e.path)
                    ));
                }
                let closed = match &wrote {
                    Some(of) => of.iter().any(|t| open(t) != Some(true)),
                    None => {
                        let mut known = readers.iter().filter_map(|t| open(t)).peekable();
                        known.peek().is_some() && !known.any(|open| open)
                    }
                };
                // Where only secrets went in or out the record names the same sources after it.
                // A release that was taken back does not come back, so these few are worked out.
                let stays = || inverse(ctx, writer, &r.id).is_err_and(|e| !is_lost(&e));
                if row["unavailable"].is_null()
                    && (closed || (records.silent.contains(&i) && stays()))
                {
                    continue;
                }
                targets = wrote.unwrap_or_else(|| readers.clone());
                row["kind"] = json!("apply");
                if let Some(at) = stored.get(&r.id) {
                    row["at"] = json!(at);
                }
            }
        }
        let reads = |t: &str| row["kind"] == "apply" && readers.contains(t);
        if target.is_some_and(|t| !targets.contains(t) && !reads(t)) {
            continue;
        }
        // Takeover revert has its own complete backup and eligibility check.
        if batch.is_none() {
            if let Some(t) = targets.iter().find(|id| ledger.available(id).is_err()) {
                row["unavailable"] =
                    json!(format!("配置 {t} 的记录损坏或丢失，不能退回这次写入。"));
            }
        }
        row["targets"] = json!(targets);
        rows.push(row);
    }
    Ok(json!({ "receipts": rows }))
}

/// A file of an agent that receipt entry `e` wrote; the rest is Continuo's own bookkeeping.
fn written(e: &ReceiptEntry, config: &Path) -> bool {
    e.written && !e.path.starts_with(config)
}

/// What is on record about the regions of the agents' files.
struct Records<'a> {
    ctx: &'a Ctx<'a>,
    writer: &'a Writer,
    /// The regions of each file as the newest receipt that lists it says.
    owned: BTreeMap<&'a Path, &'a [Fragment]>,
    /// Receipts that wrote to the agents' files nothing but secrets, as far as the record says.
    silent: BTreeSet<usize>,
    /// Whether a region still holds what was written there last.
    seen: RefCell<BTreeMap<(&'a Path, Option<&'a str>), bool>>,
}

impl<'a> Records<'a> {
    fn new(ctx: &'a Ctx<'a>, writer: &'a Writer, all: &'a [Receipt], config: &Path) -> Self {
        fn said(all: &[Fragment]) -> impl Iterator<Item = impl PartialEq + '_> {
            all.iter().map(|f| {
                // The digest of a connection moves with the secret in it, its sources do not.
                let (sha256, sources) = match grants::server(f) {
                    Some(_) => (None, Some(&f.sources)),
                    None => (Some(&f.sha256), None),
                };
                (&f.locator, sha256, sources, &f.readers)
            })
        }
        let mut owned: BTreeMap<&Path, &[Fragment]> = BTreeMap::new();
        let mut silent = BTreeSet::new();
        for (i, r) in all.iter().enumerate() {
            let same = |e: &ReceiptEntry| {
                let before = owned.get(e.path.as_path()).copied().unwrap_or_default();
                said(before).eq(said(&e.fragments))
            };
            if r.entries.iter().filter(|e| written(e, config)).all(same) {
                silent.insert(i);
            }
            let entries = r.entries.iter();
            owned.extend(entries.map(|e| (e.path.as_path(), e.fragments.as_slice())));
        }
        Self {
            ctx,
            writer,
            owned,
            silent,
            seen: RefCell::default(),
        }
    }

    /// Nobody edited what the round `record` wrote about, whichever write put it there. The
    /// connections are left out: a file may hold a released secret where the record has its name.
    fn untouched(&self, record: &Record) -> bool {
        let about = |f: &Fragment| {
            f.sha256.is_some()
                && grants::server(f).is_none()
                && record.changes.iter().any(|c| {
                    f.readers.contains(&c.key.target) && f.sources.iter().any(|s| s.id == c.key.id)
                })
        };
        self.owned.iter().all(|(path, fragments)| {
            let mut mine = fragments.iter().filter(|f| about(f));
            mine.all(|f| self.holds(path, f))
        })
    }

    fn holds(&self, path: &'a Path, f: &'a Fragment) -> bool {
        let key = (path, f.locator.as_deref());
        if let Some(known) = self.seen.borrow().get(&key) {
            return *known;
        }
        let now = match &f.locator {
            None => {
                let managed = self.owned.keys().copied().collect();
                self.writer.digest_among(&managed, path)
            }
            Some(locator) => region(path, locator).and_then(|op| {
                let node = verify::read_node(self.ctx.env.guard(), path)?;
                transforms::fragment_sha256(&op, node.as_ref())
            }),
        };
        let holds = now.is_ok_and(|now| now == f.sha256);
        self.seen.borrow_mut().insert(key, holds);
        holds
    }
}

/// The operation that wrote the region `locator` of a file, as far as finding it again needs it.
fn region(path: &Path, locator: &str) -> Result<FileOp> {
    let path = path.to_path_buf();
    if !locator.starts_with('/') {
        return Ok(FileOp::MarkedBlock {
            path,
            start: locator.to_owned(),
            end: marked::END.to_owned(),
            body: None,
        });
    }
    Ok(FileOp::StructKey {
        // Without an extension it is read as YAML.
        format: format_of(&path).unwrap_or(StructFormat::Yaml),
        path,
        pointer: locator.to_owned(),
        value: None,
    })
}
