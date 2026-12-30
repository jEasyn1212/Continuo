//! A backup or baseline names the file bytes. The receipt still authenticates
//! the complete node, including mode. The journal never depends on these files.
use super::{state::corrupt, NodeState, ReceiptEntry, Result, Writer};
use crate::v2::{
    contract::{sha256_hex, PathGuard, Receipt, TxLock},
    effective::texts::{self, Kept, TextId},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Copy {
    File { text: TextId, mode: u32 },
    Link { target: PathBuf },
    Directory { mode: Option<u32> },
}

impl Copy {
    fn of(node: &NodeState, pending: &mut texts::Pending, private: bool) -> Self {
        match node {
            NodeState::File { content, mode } => Self::File {
                text: pending.add(
                    content.clone(),
                    if private { Kept::Apart } else { Kept::Shared },
                ),
                mode: *mode,
            },
            NodeState::Symlink { target } => Self::Link {
                target: target.clone(),
            },
            NodeState::Dir | NodeState::DirMode { .. } => Self::Directory {
                mode: node.dir_mode(),
            },
        }
    }
    fn node(self, writer: &Writer) -> Result<NodeState> {
        Ok(match self {
            Self::File { text, mode } => NodeState::File {
                content: texts::read(&writer.paths, &text).map_err(|_| corrupt())?,
                mode,
            },
            Self::Link { target } => NodeState::Symlink { target },
            Self::Directory { mode: Some(mode) } => NodeState::DirMode { mode },
            Self::Directory { mode: None } => NodeState::Dir,
        })
    }
}

impl Writer {
    pub(super) fn load_copy(&self, name: &str) -> Result<Option<NodeState>> {
        self.load::<Copy>(name)?.map(|c| c.node(self)).transpose()
    }

    pub(crate) fn retained_text(&self, name: &str) -> Result<Option<TextId>> {
        Ok(match self.load::<Copy>(name)?.ok_or_else(corrupt)? {
            Copy::File { text, .. } => Some(text),
            _ => None,
        })
    }

    /// Check only the current receipt per path. A different file at the same path
    /// is never evidence of what was written. Reads (including status) do not repair.
    pub(crate) fn damaged_baselines(
        &self,
        receipts: &[Receipt],
        guard: &PathGuard,
        repair: Option<&TxLock>,
    ) -> BTreeMap<String, String> {
        let mut seen = BTreeSet::new();
        let mut missing = BTreeMap::<TextId, Vec<_>>::new();
        let ledger = crate::v2::effective::ledger_path(&self.paths);
        for e in receipts.iter().rev().flat_map(|r| &r.entries) {
            if !seen.insert(&e.path) || (e.path != ledger && e.fragments.is_empty()) {
                continue;
            }
            let Some(name) = &e.baseline else { continue };
            // Retention can legitimately have removed the copy descriptor.
            let Ok(Some(Copy::File { text, mode })) = self.load(name) else {
                continue;
            };
            if texts::read(&self.paths, &text).is_err() {
                missing.entry(text).or_default().push((e, mode));
            }
        }
        let mut damaged = BTreeMap::new();
        for (text, files) in missing {
            // Any verified source can restore this shared text for all its readers.
            let verified = |entry: &ReceiptEntry, mode| -> Option<Vec<u8>> {
                guard.verify_node(&entry.path).ok()?;
                let node = super::nodes::read(&entry.path).ok()??;
                if Some(node.sha256()) != entry.after {
                    return None;
                }
                match node {
                    NodeState::File {
                        content,
                        mode: actual,
                    } if mode == actual && sha256_hex(&content) == text.sha256() => Some(content),
                    _ => None,
                }
            };
            let source = files.iter().find_map(|(e, mode)| verified(e, *mode));
            if source
                .is_some_and(|b| repair.is_none_or(|lock| texts::restore(lock, &text, &b).is_ok()))
            {
                continue;
            }
            for (e, _) in files {
                let path = e.path.strip_prefix(guard.home()).unwrap_or(&e.path);
                for id in e
                    .fragments
                    .iter()
                    .filter(|f| f.sha256.is_some())
                    .flat_map(|f| &f.readers)
                {
                    damaged.entry(id.clone()).or_insert_with(|| {
                        let path = path.display();
                        format!("{path} 的留底损坏，当前文件也无法用来补回。请核对后在本机重新应用落点 {id}")
                    });
                }
            }
        }
        damaged
    }

    /// Resolve the human-facing backup only after checking the receipt.
    pub(crate) fn original(&self, e: &ReceiptEntry) -> Option<PathBuf> {
        let name = e.backup.as_ref()?;
        let copy: Copy = self.load(name).ok()??;
        let path = match &copy {
            Copy::File { text, .. } => text.path(&self.paths),
            _ => self.dir.join(name),
        };
        (Some(copy.node(self).ok()?.sha256()) == e.before).then_some(path)
    }

    pub(super) fn store_copies<'a>(
        &self,
        lock: &TxLock,
        phase: &str,
        nodes: impl Iterator<Item = (&'a str, &'a NodeState, bool)>,
    ) -> Result<()> {
        let mut pending = texts::Pending::default();
        let mut new = Vec::new();
        for (name, node, apart) in nodes {
            if let Some(known) = self.load::<Copy>(name)? {
                // Only the journal supplies the bytes of an interrupted write.
                if let (
                    Copy::File { text, mode },
                    NodeState::File {
                        content,
                        mode: expected,
                    },
                ) = (&known, node)
                {
                    if mode != expected || sha256_hex(content) != text.sha256() {
                        return Err(corrupt());
                    }
                    if texts::read(&self.paths, text).is_err() {
                        texts::restore(lock, text, content)?;
                    }
                }
                if known.node(self)? != *node {
                    return Err(corrupt());
                }
            } else {
                let copy = Copy::of(node, &mut pending, apart);
                new.push((name, copy));
            }
        }
        pending.write(lock)?;
        if !new.is_empty() {
            self.checkpoint(phase, "texts")?;
        }
        for (name, copy) in new {
            self.save(phase, name, &copy)?;
        }
        Ok(())
    }
}
