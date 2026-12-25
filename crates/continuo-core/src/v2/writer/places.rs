//! Which directories a transaction writes in.
//!
//! A directory that is open stays the same one when somebody moves it, and what is written into
//! it goes along, out of the agent's files; an empty one in its place then looks as if nothing
//! had been written. The device and inode number of each directory are therefore recorded next to
//! the journal, before it; every step that changes something compares them before and after, and
//! recovery does so before it says anything about the files.
//!
//! Directories the transaction creates are not there yet then. They are all made before anything
//! goes into one and recorded as well ([`Places::with_made`]), until recovery removes them again.
//! Those it removes have no lasting number: the one above them counts.
//!
//! The record is a file of its own because a directory may be gone for good. Whoever knows that
//! moves the file away, and recovery then goes by what is at each path.
use super::{is_dir, nodes, state::Journal, Result, Writer};
use crate::v2::contract::{Changeset, DirLink};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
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

/// The file of the record.
pub(super) const FILE: &str = "places.json";

#[derive(Serialize, Deserialize)]
struct Recorded {
    /// About the write of another journal it says nothing.
    journal: String,
    places: Places,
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

    /// These and the directories the transaction made since, before anything is in them.
    pub fn with_made(&self, changes: &Changeset) -> Result<Self> {
        if let Some((dir, _)) = self.dirs.iter().find(|(dir, id)| now(dir) != Some(**id)) {
            return Err(nodes::displaced(dir));
        }
        let leaving: BTreeSet<&Path> = changes
            .changes
            .iter()
            .filter(|c| is_dir(&c.before) && !is_dir(&c.after))
            .map(|c| c.path.as_path())
            .collect();
        let mut dirs = self.dirs.clone();
        for change in changes.effective() {
            for dir in change.path.ancestors().skip(1) {
                if self.dirs.contains_key(dir) {
                    break;
                }
                if leaving.contains(dir) || dirs.contains_key(dir) {
                    continue;
                }
                if let Some(id) = nodes::dir_id(dir)? {
                    dirs.insert(dir.to_path_buf(), id);
                }
            }
        }
        Ok(Self {
            device: self.device,
            dirs,
        })
    }

    /// `dir` is about to be removed again. Whether it was one of these.
    pub fn forget(&mut self, dir: &Path) -> bool {
        self.dirs.remove(dir).is_some()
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
        let mut displaced: Vec<PathBuf> = Vec::new();
        for (path, was) in &self.dirs {
            let same =
                |id: &DirId| id.ino == was.ino && (id.dev == device) == (was.dev == self.device);
            match now(path).filter(same) {
                Some(id) => {
                    dirs.insert(path.clone(), id);
                }
                // What is in one that is gone went along.
                None if displaced.iter().any(|above| path.starts_with(above)) => {}
                None => displaced.push(path.clone()),
            }
        }
        (Self { device, dirs }, displaced)
    }
}

impl Writer {
    pub(super) fn save_places(&self, j: &Journal, places: &Places) -> Result<()> {
        let recorded = Recorded {
            journal: j.receipt.id.clone(),
            places: places.clone(),
        };
        self.save_over("places", FILE, &recorded)
    }

    pub(super) fn saved_places(&self, j: &Journal) -> Result<Option<Places>> {
        let recorded: Option<Recorded> = self.load(FILE)?;
        Ok(recorded
            .filter(|r| r.journal == j.receipt.id)
            .map(|r| r.places))
    }

    /// The directories of an unfinished transaction, and those that are not where they were.
    pub(super) fn places(&self, j: &Journal) -> Result<(Places, Vec<PathBuf>)> {
        let saved = self.saved_places(j)?;
        let places = saved.as_ref().or(j.places.as_ref());
        Ok(places.map(|p| p.resume(&self.dir)).unwrap_or_default())
    }

    /// Directories an unfinished transaction wrote in that were moved or replaced since. What it
    /// wrote may be wherever they went, so it can be neither finished nor taken back.
    pub fn displaced(&self) -> Result<Vec<PathBuf>> {
        match self.journal()? {
            Some(j) => Ok(self.places(&j)?.1),
            None => Ok(Vec::new()),
        }
    }

    /// The file to move away when one of [`Self::displaced`] is gone for good: recovery then goes
    /// by what is at each path now. An earlier version kept no such file.
    pub fn places_file(&self) -> Result<Option<PathBuf>> {
        let saved = match self.journal()? {
            Some(j) => self.saved_places(&j)?,
            None => None,
        };
        Ok(saved.map(|_| self.dir.join(FILE)))
    }

    /// After the journal is gone. One that stays says nothing about the next transaction.
    pub(super) fn end_places(&self) {
        let _ = fs::remove_file(self.dir.join(FILE));
    }
}
