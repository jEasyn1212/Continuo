use super::*;
use std::fs;

impl Vault<'_> {
    /// A fresh, private copy per encrypted version. Install never targets
    /// an existing native skill or points a symlink into the active tree.
    pub fn copy_binding(&self, id: &str, destination: &Path) -> Result<ConfirmationBinding> {
        checked(id)?;
        self.env.guard().verify(destination)?;
        if destination.starts_with(self.env.paths().config_dir())
            || destination.starts_with(&self.repo.repo)
            || destination.try_exists()?
            || !destination.parent().is_some_and(Path::is_dir)
            || !destination.starts_with(self.env.home())
        {
            return Err(Code::OutOfScope.err("install into a fresh local skill directory"));
        }
        let head = self.head()?;
        let path = format!("skills/{id}.tar.age");
        let cipher = sha256_hex(&self.bytes(&head, &path)?);
        Ok(ConfirmationBinding::new(
            "skill.install_copy",
            vec![path],
            digest_json(&(&self.original, &destination))?,
            head,
            digest_json(&(cipher, destination, "private copy"))?,
        ))
    }

    pub fn install_copy(
        &self,
        lock: &TxLock,
        id: &str,
        destination: &Path,
        proof: &Confirmation,
    ) -> Result<PathBuf> {
        let binding = self.copy_binding(id, destination)?;
        if proof.binding() != binding.digest()? {
            return Err(
                Code::ConfirmationStale.err("review this encrypted skill and destination again")
            );
        }
        let head = binding.target_version;
        self.fresh(lock, &head, None)?;
        let key = self.key(lock, false)?;
        self.require_trust(&head, &key)?;
        let path = format!("skills/{id}.tar.age");
        let item = self
            .manifest(&head)?
            .files
            .into_iter()
            .find(|f| f.path == path)
            .ok_or_else(invalid)?;
        let tar = self.plaintext(&head, &item, &key)?;
        let files = encrypt::unpack(&tar)?;
        let out = lock.paths().out();
        let root = out.join(format!("skill-{id}-{}", item.sha256));
        let mut changes = vec![];
        if !out.try_exists()? {
            changes.push(create(out, NodeState::Dir));
        }
        if !root.try_exists()? {
            copy(&mut changes, &root, &files);
        } else {
            verify(lock, &root, &files)?;
        }
        copy(&mut changes, destination, &files);
        if self.head()? != head {
            return Err(blocked());
        }
        Writer::new(lock.paths()).apply(
            lock,
            &Changeset {
                changes,
                reverts: None,
                links: Vec::new(),
            },
        )?;
        verify(lock, &root, &files)?;
        verify(lock, destination, &files)?;
        Ok(root)
    }
}

fn create(path: PathBuf, node: NodeState) -> FileChange {
    FileChange {
        path,
        before: None,
        after: Some(node),
        fragments: vec![],
    }
}
fn copy(changes: &mut Vec<FileChange>, root: &Path, files: &encrypt::Skill) {
    let mut dirs = BTreeSet::new();
    for (rel, file) in files {
        let path = root.join(rel);
        for parent in path.ancestors().skip(1).take_while(|p| p.starts_with(root)) {
            dirs.insert(parent.to_owned());
        }
        changes.push(create(
            path,
            NodeState::file_mode(
                file.content.clone(),
                if file.executable { 0o700 } else { 0o600 },
            ),
        ));
    }
    changes.extend(dirs.into_iter().map(|p| create(p, NodeState::Dir)));
}

fn verify(lock: &TxLock, root: &Path, files: &encrypt::Skill) -> Result<()> {
    let mut expected = vec![];
    copy(&mut expected, root, files);
    let mut count = 1;
    for item in &expected {
        let path = &item.path;
        lock.guard().verify(path)?;
        let meta = fs::symlink_metadata(path)?;
        let mode = match &item.after {
            Some(NodeState::Dir) if meta.is_dir() => {
                count += fs::read_dir(path)?.count();
                0o700
            }
            Some(NodeState::File { content, mode })
                if identity::read(lock.guard(), path, false)?.as_deref() == Some(content) =>
            {
                *mode
            }
            _ => return Err(blocked()),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.mode() & 0o7777 != mode {
                return Err(blocked());
            }
        }
    }
    if count != expected.len() {
        return Err(blocked());
    }
    Ok(())
}
