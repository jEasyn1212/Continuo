//! A confirmed deletion belongs to the publication attempt. Never remove
//! plaintext on a failed or uncertain push. Replays use the identical node
//! digests and A3's before-image checks, not a fresh recursive deletion.
use super::super::{identity, invalid};
use crate::{
    v2::{
        contract::{digest_json, Changeset, FileChange, NodeState, TxLock},
        writer::Writer,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Cleanup {
    pub checkout: String,
    pub nodes: BTreeMap<String, String>,
}
fn mode(path: &Path) -> Result<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() {
            return Err(invalid());
        }
        Ok(meta.mode())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(invalid())
    }
}
impl Cleanup {
    pub fn checkout(root: &Path, active: &str) -> Result<String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::symlink_metadata(root)?;
            if !meta.is_dir() {
                return Err(invalid());
            }
            digest_json(&(root, active, meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        {
            let _ = (root, active);
            Err(invalid())
        }
    }
    pub fn file(&mut self, root: &Path, relative: String, bytes: &[u8]) -> Result<()> {
        let node = NodeState::file_mode(bytes, mode(&root.join(&relative))?);
        self.nodes.insert(relative, node.sha256());
        Ok(())
    }

    /// A false result means the owner edited the original after confirming.
    /// In this case the verified publication stands and the edit stays put.
    pub fn finish(&self, lock: &TxLock, root: &Path) -> Result<bool> {
        let mut changes = Changeset::default();
        for (relative, expected) in &self.nodes {
            if !crate::v2::git::control::safe_relative(relative)
                || !relative.starts_with("notes/") && !relative.starts_with("skills/")
            {
                return Err(invalid());
            }
            let path = root.join(relative);
            lock.guard().verify(&path)?;
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let before = if meta.is_dir() {
                for child in fs::read_dir(&path)? {
                    let name = child?.file_name();
                    let name = name.to_str().ok_or_else(invalid)?;
                    if !self.nodes.contains_key(&format!("{relative}/{name}")) {
                        return Ok(false);
                    }
                }
                NodeState::Dir
            } else if meta.is_file() {
                let bytes = identity::read(lock.guard(), &path, false)?.ok_or_else(invalid)?;
                NodeState::file_mode(bytes.to_vec(), mode(&path)?)
            } else {
                return Ok(false);
            };
            if before.sha256() != *expected {
                return Ok(false);
            }
            changes.changes.push(FileChange {
                path,
                before: Some(before),
                after: None,
                fragments: vec![],
            });
        }
        if changes.changes.is_empty() {
            return Ok(true);
        }
        if changes.changes.len() != self.nodes.len() {
            return Ok(false);
        }
        let writer = Writer::new(lock.paths());
        writer.apply(lock, &changes)?;
        Ok(true)
    }
}

#[test]
#[cfg(unix)]
fn cleanup_rechecks_edits_before_removing_any_file_and_is_replayable() {
    use crate::v2::{contract::LegacyDirs, service::ServiceEnv};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let lock = env.lock().unwrap();
    let repo = home.join("repo");
    fs::create_dir_all(repo.join("skills/paper")).unwrap();
    let mut intent = Cleanup::default();
    for name in ["skills/paper/SKILL.md", "skills/paper/run"] {
        fs::write(repo.join(name), b"original").unwrap();
        intent.file(&repo, name.to_owned(), b"original").unwrap();
    }
    fs::write(repo.join("skills/paper/run"), b"edited").unwrap();
    assert!(!intent.finish(&lock, &repo).unwrap());
    assert_eq!(
        fs::read(repo.join("skills/paper/SKILL.md")).unwrap(),
        b"original"
    );
    assert_eq!(fs::read(repo.join("skills/paper/run")).unwrap(), b"edited");
    fs::write(repo.join("skills/paper/run"), b"original").unwrap();
    assert!(intent.finish(&lock, &repo).unwrap());
    assert!(intent.finish(&lock, &repo).unwrap());
}
