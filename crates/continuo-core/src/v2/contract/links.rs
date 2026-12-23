//! Directories a landing reads through a link (docs/m1-interfaces.md §12.34).
//!
//! What a change set writes for such a landing it writes in the directory itself, and the writer
//! never goes through the link. But whether it leads there is what makes the plan right, so the
//! plan says so, the confirmation is bound to it, and the writer looks again right before the
//! first write and when it finds an unfinished transaction.
use super::{error::Code, Changeset};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirLink {
    pub link: PathBuf,
    /// As the link has it.
    pub target: PathBuf,
    /// The real directory it leads to, and which one that is.
    pub dir: PathBuf,
    pub dev: u64,
    pub ino: u64,
}

/// `path`, or `None` when nothing is there.
pub(in crate::v2) fn node(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(unix)]
fn identity(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
fn identity(_: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

impl DirLink {
    /// `link` as it leads to the real directory `dir` now, or `None` when it does not.
    fn look(link: &Path, dir: &Path) -> Result<Option<Self>> {
        if !node(link)?.is_some_and(|m| m.file_type().is_symlink()) {
            return Ok(None);
        }
        let Some(meta) = node(dir)?.filter(fs::Metadata::is_dir) else {
            return Ok(None);
        };
        if fs::canonicalize(link).ok() != Some(fs::canonicalize(dir)?) {
            return Ok(None);
        }
        let (dev, ino) = identity(&meta);
        Ok(Some(Self {
            link: link.to_path_buf(),
            target: fs::read_link(link)?,
            dir: dir.to_path_buf(),
            dev,
            ino,
        }))
    }

    /// What a plan relies on: `plan_changed` when `link` no longer leads to `dir`.
    pub fn of(link: &Path, dir: &Path) -> Result<Self> {
        Self::look(link, dir)?.ok_or_else(|| changed(link))
    }

    /// Everything about it is as recorded.
    pub fn verify(&self) -> Result<()> {
        match Self::look(&self.link, &self.dir)? {
            Some(now) if now == *self => Ok(()),
            _ => Err(changed(&self.link)),
        }
    }

    /// The link is as recorded. Whether the directory is the same one is for a caller that knows
    /// what number its volume has by now.
    pub fn leads(&self) -> bool {
        matches!(Self::look(&self.link, &self.dir), Ok(Some(now)) if now.target == self.target)
    }
}

impl Changeset {
    /// What the person is told about each link this change set writes behind.
    pub(in crate::v2) fn linked(&self, home: &Path) -> Vec<String> {
        let shown = |path: &Path| match path.strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        };
        let written = |l: &&DirLink| self.effective().any(|c| c.path.starts_with(&l.dir));
        (self.links.iter().filter(written))
            .map(|l| {
                let (link, dir) = (shown(&l.link), shown(&l.dir));
                format!("{link} 是指向 {dir} 的链接：技能写在 {dir} 里，两边都会读到，链接本身不动")
            })
            .collect()
    }
}

fn changed(link: &Path) -> Error {
    Code::PlanChanged
        .err("a link this plan relies on changed; preview again, nothing was written")
        .details(json!({ "path": link }))
}
