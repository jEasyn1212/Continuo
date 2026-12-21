use super::{pack, unpack, Cleanup, Skill};
use crate::{
    v2::{
        contract::{sha256_hex, Code, NodeState, PathGuard, RepoBlob},
        git::publish::Staging,
        secrets::{blocked, checked, identity, invalid, MAX},
    },
    Result,
};
use std::{collections::BTreeSet, fs, path::Path};
use zeroize::Zeroizing;

pub(crate) fn verify(path: &str, data: &[u8]) -> Result<()> {
    if path.starts_with("skills/") {
        unpack(data)?;
    } else if path.starts_with("notes/") {
        std::str::from_utf8(data).map_err(|_| invalid())?;
    }
    Ok(())
}

pub(crate) struct Source {
    pub path: String,
    pub bytes: Zeroizing<Vec<u8>>,
    pub tracked: BTreeSet<String>,
    pub cleanup: Cleanup,
}
impl Source {
    pub fn digest(&self) -> String {
        sha256_hex(&self.bytes)
    }
}
pub(crate) fn source(
    s: &Staging,
    guard: &PathGuard,
    repo: &Path,
    head: &str,
    kind: &str,
    id: &str,
) -> Result<Source> {
    checked(id)?;
    let (base, path) = match kind {
        "note" => (format!("notes/{id}.md"), format!("notes/{id}.md.age")),
        "skill" => (format!("skills/{id}/"), format!("skills/{id}.tar.age")),
        _ => return Err(invalid()),
    };
    let files = s.files(head)?;
    if files.contains_key(&path) || s.worktree_head(repo)?.is_none() {
        return Err(blocked());
    }
    let tracked: BTreeSet<_> = files
        .keys()
        .filter(|p| *p == &base || kind == "skill" && p.starts_with(&base))
        .cloned()
        .collect();
    let mut cleanup = Cleanup::default();
    if tracked.is_empty() {
        let active = s.worktree_head(repo)?.ok_or_else(blocked)?;
        cleanup.checkout = Cleanup::checkout(repo, &active)?;
        if active != head
            && s.files(&active)?
                .keys()
                .any(|p| p == &base || kind == "skill" && p.starts_with(&base))
        {
            return Err(blocked());
        }
    }
    let root = repo.join(base.trim_end_matches('/'));
    let mut actual = BTreeSet::new();
    let bytes = if kind == "note" {
        let bytes = identity::read(guard, &root, false)?.ok_or_else(blocked)?;
        if tracked.is_empty() {
            cleanup.file(repo, base.clone(), &bytes)?;
        }
        actual.insert(base);
        bytes
    } else {
        let mut dirs = vec![root.clone()];
        let mut skill = Skill::new();
        let mut total = 0;
        while let Some(dir) = dirs.pop() {
            guard.verify(&dir)?;
            if !fs::symlink_metadata(&dir)?.is_dir() {
                return Err(invalid());
            }
            if tracked.is_empty() {
                let relative = dir
                    .strip_prefix(repo)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or_else(invalid)?;
                cleanup
                    .nodes
                    .insert(relative.to_owned(), NodeState::Dir.sha256());
            }
            for e in fs::read_dir(dir)? {
                let e = e?;
                let ty = e.file_type()?;
                let p = e.path();
                if ty.is_dir() {
                    dirs.push(p);
                    continue;
                }
                if !ty.is_file() {
                    return Err(invalid());
                }
                let name = p
                    .strip_prefix(&root)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or_else(invalid)?;
                actual.insert(format!("{base}{name}"));
                let data = identity::read(guard, &p, false)?.ok_or_else(blocked)?;
                if tracked.is_empty() {
                    cleanup.file(repo, format!("{base}{name}"), &data)?;
                }
                total += data.len();
                if total > MAX || skill.len() >= 10_000 {
                    return Err(invalid());
                }
                #[cfg(unix)]
                let executable = {
                    use std::os::unix::fs::MetadataExt;
                    e.metadata()?.mode() & 0o111 != 0
                };
                #[cfg(not(unix))]
                let executable = false;
                skill.insert(
                    name.to_owned(),
                    RepoBlob {
                        content: data.to_vec(),
                        executable,
                    },
                );
            }
        }
        Zeroizing::new(pack(&skill)?)
    };
    if !tracked.is_empty()
        && (tracked != actual
            || !s
                .unreviewed(repo, head, &tracked.iter().cloned().collect::<Vec<_>>())?
                .is_empty())
    {
        return Err(
            Code::ExternalChange.err("source changed; review the local edit before encryption")
        );
    }
    verify(&path, &bytes)?;
    Ok(Source {
        path,
        bytes,
        tracked,
        cleanup,
    })
}
