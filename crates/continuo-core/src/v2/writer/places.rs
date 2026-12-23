//! Which directories a transaction writes in.
//!
//! A directory that is open stays the same one when somebody moves it, and what is written into
//! it goes along, out of the agent's files; an empty one in its place then looks as if nothing
//! had been written. The journal therefore keeps the device and inode number of each directory,
//! every step that changes something compares them before and after, and recovery does so before
//! it says anything about the files.
//!
//! Directories the transaction itself creates or removes have no lasting number: the one above
//! them counts.
use super::{is_dir, nodes, Result};
use crate::v2::contract::{Changeset, DirLink};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// A directory, whatever path leads to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct DirId {
    pub dev: u64,
    pub ino: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Places {
    /// Device of the writer's own state. A volume may get another number each time it is
    /// mounted, and this one tells which.
    device: u64,
    dirs: BTreeMap<PathBuf, DirId>,
}

/// The directory at `path` now; `None` when nothing or something else is there.
fn now(path: &Path) -> Option<DirId> {
    nodes::dir_id(path).ok().flatten()
}

impl Places {
    /// The directories `changes` writes in, as they are now.
    pub fn of(state: &Path, changes: &Changeset) -> Result<Self> {
        let passing: BTreeSet<&Path> = changes
            .changes
            .iter()
            .filter(|c| is_dir(&c.before) != is_dir(&c.after))
            .map(|c| c.path.as_path())
            .collect();
        let mut dirs = BTreeMap::new();
        for DirLink { dir, dev, ino, .. } in &changes.links {
            let (dev, ino) = (*dev, *ino);
            dirs.insert(dir.clone(), DirId { dev, ino });
        }
        for change in changes.effective() {
            for dir in change.path.ancestors().skip(1) {
                if passing.contains(dir) {
                    continue;
                }
                if dirs.contains_key(dir) {
                    break;
                }
                // One that is missing is made on the way.
                if let Some(id) = nodes::dir_id(dir)? {
                    dirs.insert(dir.to_path_buf(), id);
                    break;
                }
            }
        }
        Ok(Self {
            device: now(state).map_or(0, |id| id.dev),
            dirs,
        })
    }

    /// `path` still leads into `dir`, the open directory its node is in, and that is where this
    /// transaction found it.
    pub fn hold(&self, path: &Path, dir: DirId) -> bool {
        let parent = path.parent();
        let found = path
            .ancestors()
            .skip(1)
            .find_map(|above| self.dirs.get_key_value(above));
        parent.and_then(now) == Some(dir)
            && found.is_none_or(|(above, id)| match Some(above.as_path()) == parent {
                true => *id == dir,
                false => now(above) == Some(*id),
            })
    }

    /// The same directories as another process recorded them: with their numbers now, and those
    /// that are not where they were.
    pub fn resume(&self, state: &Path) -> (Self, Vec<PathBuf>) {
        let device = now(state).map_or(0, |id| id.dev);
        let mut dirs = BTreeMap::new();
        let mut displaced = Vec::new();
        for (path, was) in &self.dirs {
            let same =
                |id: &DirId| id.ino == was.ino && (id.dev == device) == (was.dev == self.device);
            match now(path).filter(same) {
                Some(id) => {
                    dirs.insert(path.clone(), id);
                }
                None => displaced.push(path.clone()),
            }
        }
        (Self { device, dirs }, displaced)
    }
}
