//! The ledger lists moves. Only undo needs the immutable record of a whole apply.
//! A version names its body or file list, so a note and its rendered copy can share bytes.
use super::{
    store::{self, StoredBound, StoredNote, StoredOnDemand, StoredSkill},
    texts::{self, Kept, Pending, TextId},
    Bound, Change, Item, Landing, Record, RecordKind, Turned,
};
use crate::{
    v2::{
        contract::{paths, sha256_hex, Code, EntryKind, LocalPaths, ResolvedMcp, TxLock},
        effects::EntryKey,
        secrets::sealed::Confidential,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub id: String,
    pub kind: RecordKind,
    pub at: u64,
    pub commit: Option<String>,
    pub changes: Vec<Move>,
    pub files: Vec<PathBuf>,
    pub undo: Option<String>,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub placed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confidential: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
    #[serde(skip)]
    pending: Option<Box<Record>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub key: EntryKey,
    pub from: Option<TextId>,
    pub to: Option<TextId>,
    pub from_commit: Option<String>,
    pub to_commit: Option<String>,
}

#[derive(Serialize, Deserialize)]
enum StoredItem {
    Always(StoredNote),
    OnDemand(StoredOnDemand),
    Skill(StoredSkill),
    Mcp(ResolvedMcp),
}

#[derive(Serialize, Deserialize)]
struct Version {
    item: StoredItem,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bound: Vec<StoredBound>,
}

#[derive(Serialize, Deserialize)]
struct Apply {
    id: String,
    commit: Option<String>,
    changes: Vec<Move>,
    files: Vec<PathBuf>,
    left: Vec<Landing>,
    order: BTreeMap<String, Turned>,
    replaced: Vec<(PathBuf, Option<String>)>,
}

fn lost() -> crate::Error {
    Code::Io.err("这次写入的记录或正文丢失、损坏，无法撤回，什么都没写")
}

pub(super) fn file(paths: &LocalPaths, id: &str) -> Result<PathBuf> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return Err(lost());
    }
    Ok(paths.state().join("applies").join(format!("{id}.json")))
}

impl Version {
    fn stage(
        item: &Item,
        bound: &[Bound],
        pending: &mut Pending,
        conf: &Confidential,
    ) -> Result<TextId> {
        let private = conf.holds(item.slot().kind(), item.id())
            || bound
                .iter()
                .any(|b| conf.holds(EntryKind::Skill, &b.skill.id));
        let item = match item {
            Item::Always(n) => StoredItem::Always(store::note(n, pending, conf)),
            Item::OnDemand(n) => StoredItem::OnDemand(store::on_demand(n, pending, conf)),
            Item::Skill(s) => StoredItem::Skill(store::store_skill(s, pending, conf)?),
            Item::Mcp(m) => StoredItem::Mcp(m.clone()),
        };
        let bound = bound
            .iter()
            .map(|b| {
                Ok(StoredBound {
                    skill: store::store_skill(&b.skill, pending, conf)?,
                    commit: b.commit.clone(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(pending.add(
            serde_json::to_vec(&Self { item, bound })?,
            if private { Kept::Apart } else { Kept::Shared },
        ))
    }

    fn load(paths: &LocalPaths, id: &TextId) -> Result<Self> {
        let bytes = texts::read(paths, id).map_err(|_| lost())?;
        serde_json::from_slice(&bytes).map_err(|_| lost())
    }

    fn resolve(self, paths: &LocalPaths) -> Result<(Item, Vec<Bound>)> {
        let item = match self.item {
            StoredItem::Always(n) => Item::Always(store::load_note(paths, n)?),
            StoredItem::OnDemand(n) => Item::OnDemand(store::load_on_demand(paths, n)?),
            StoredItem::Skill(s) => Item::Skill(store::load_skill(paths, s)?),
            StoredItem::Mcp(m) => Item::Mcp(m),
        };
        let bound = self
            .bound
            .into_iter()
            .map(|b| {
                Ok(Bound {
                    skill: store::load_skill(paths, b.skill)?,
                    commit: b.commit,
                })
            })
            .collect::<Result<_>>()?;
        Ok((item, bound))
    }
}

pub(super) fn dependencies(paths: &LocalPaths, id: &TextId) -> Result<Vec<TextId>> {
    let v = Version::load(paths, id)?;
    let mut out: Vec<_> = v.bound.into_iter().map(|b| b.skill.files).collect();
    match v.item {
        StoredItem::Always(n) => out.push(n.body),
        StoredItem::OnDemand(n) => out.push(n.body),
        StoredItem::Skill(s) => out.push(s.files),
        StoredItem::Mcp(_) => {}
    }
    Ok(out)
}

impl Move {
    pub(crate) fn resolve(&self, paths: &LocalPaths) -> Result<Change> {
        let side = |id: &Option<TextId>| -> Result<_> {
            match id {
                Some(id) => {
                    let (item, bound) = Version::load(paths, id)?.resolve(paths)?;
                    Ok((Some(item), bound))
                }
                None => Ok((None, vec![])),
            }
        };
        let (from, from_bound) = side(&self.from)?;
        let (to, to_bound) = side(&self.to)?;
        Ok(Change {
            key: self.key.clone(),
            from,
            to,
            from_bound,
            to_bound,
            from_commit: self.from_commit.clone(),
            to_commit: self.to_commit.clone(),
        })
    }
}

impl From<Record> for Index {
    fn from(record: Record) -> Self {
        Self {
            id: record.id.clone(),
            kind: record.kind,
            at: record.at,
            commit: record.commit.clone(),
            changes: vec![],
            files: record.files.clone(),
            undo: record.undo.clone(),
            sha256: String::new(),
            placed: !record.replaced.is_empty(),
            confidential: false,
            expired: false,
            pending: Some(Box::new(record)),
        }
    }
}

impl Index {
    pub(super) fn due(&self, now: u64, conf: &Confidential) -> bool {
        self.expired
            || (now.saturating_sub(self.at) >= super::KEEP_SECS
                && (self.confidential
                    || (!conf.unknown()
                        && self
                            .changes
                            .iter()
                            .any(|c| conf.holds(c.key.slot.kind(), &c.key.id)))))
    }

    pub(crate) fn check_time(&self, now: u64, conf: &Confidential) -> Result<()> {
        if self.due(now, conf) {
            return Err(expired());
        }
        Ok(())
    }

    pub(super) fn stage(
        &self,
        paths: &LocalPaths,
        pending: &mut Pending,
        conf: &Confidential,
    ) -> Result<Self> {
        let mut row = self.clone();
        let Some(record) = row.pending.take() else {
            return Ok(row);
        };
        let mut moves = Vec::new();
        for change in &record.changes {
            let mut side = |item: &Option<Item>, bound: &[Bound]| {
                item.as_ref()
                    .map(|i| Version::stage(i, bound, pending, conf))
                    .transpose()
            };
            let from = side(&change.from, &change.from_bound)?;
            let to = side(&change.to, &change.to_bound)?;
            row.confidential |= !conf.unknown() && from.iter().chain(&to).any(TextId::is_apart);
            moves.push(Move {
                key: change.key.clone(),
                from,
                to,
                from_commit: change.from_commit.clone(),
                to_commit: change.to_commit.clone(),
            });
        }
        let apply = Apply {
            id: row.id.clone(),
            commit: row.commit.clone(),
            changes: moves.clone(),
            files: row.files.clone(),
            left: record.left,
            order: record.order,
            replaced: record.replaced,
        };
        let bytes = serde_json::to_vec(&apply)?;
        row.sha256 = sha256_hex(&bytes);
        row.changes = moves;
        pending.apply(file(paths, &row.id)?, bytes)?;
        Ok(row)
    }

    pub(crate) fn verify(&self, paths: &LocalPaths) -> Result<()> {
        let path = file(paths, &self.id)?;
        texts::read_private(paths, &path, &self.sha256)
            .map(|_| ())
            .map_err(|_| lost())
    }

    pub fn read(&self, paths: &LocalPaths) -> Result<Record> {
        if self.expired {
            return Err(expired());
        }
        let path = file(paths, &self.id)?;
        let bytes = texts::read_private(paths, &path, &self.sha256).map_err(|_| lost())?;
        let apply: Apply = serde_json::from_slice(&bytes).map_err(|_| lost())?;
        if apply.id != self.id
            || apply.commit != self.commit
            || apply.changes != self.changes
            || apply.files != self.files
        {
            return Err(lost());
        }
        Ok(Record {
            id: apply.id,
            kind: self.kind,
            at: self.at,
            commit: apply.commit,
            undo: self.undo.clone(),
            changes: apply
                .changes
                .iter()
                .map(|c| c.resolve(paths))
                .collect::<Result<_>>()?,
            files: apply.files,
            left: apply.left,
            order: apply.order,
            replaced: apply.replaced,
        })
    }
}

pub(crate) fn expired() -> crate::Error {
    Code::NotFound
        .err("这次写入包含加密条目，已满 30 天，撤回记录已到期")
        .details(serde_json::json!({"reason":"record_expired"}))
}

pub(super) fn persist(
    lock: &TxLock,
    applies: &BTreeMap<PathBuf, Vec<u8>>,
    fault: &mut dyn FnMut(&str) -> bool,
) -> Result<()> {
    if applies.is_empty() {
        return Ok(());
    }
    let dir = lock.paths().state().join("applies");
    lock.guard().create_dir_all(&dir)?;
    for (path, bytes) in applies {
        if path.parent() != Some(dir.as_path()) {
            return Err(lost());
        }
        lock.guard().verify_node(path)?;
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                paths::write_file(path, bytes, ".apply-")?
            }
            Err(e) => return Err(e.into()),
            Ok(_) => {
                texts::read_private(lock.paths(), path, &sha256_hex(bytes)).map_err(|_| lost())?;
            }
        }
        if fault("apply_record") {
            return Err(Code::Io.err("injected record interruption"));
        }
    }
    fs::File::open(dir)?.sync_all()?;
    if fault("apply_sync") {
        return Err(Code::Io.err("injected record interruption"));
    }
    Ok(())
}
