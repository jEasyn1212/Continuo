//! A backup or baseline names the file bytes. The receipt still authenticates
//! the complete node, including mode. The journal never depends on these files.
use super::{state::corrupt, NodeState, ReceiptEntry, Result, Writer};
use crate::v2::{
    contract::TxLock,
    effective::texts::{self, Kept, Lost, TextId},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
                    if mode != expected || crate::v2::contract::sha256_hex(content) != text.sha256()
                    {
                        return Err(corrupt());
                    }
                    if texts::read(&self.paths, text) == Err(Lost::Gone) {
                        lock.guard().create_dir_all(&texts::dir(&self.paths))?;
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
