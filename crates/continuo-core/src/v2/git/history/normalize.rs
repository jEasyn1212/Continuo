// Repair is deliberately separate from receive. A rejected tree must never
// become a baseline merely because its paths could be normalized.
pub(crate) struct PathRepair {
    pub binding: ConfirmationBinding,
    pub names: BTreeMap<String, String>,
    pub current: bool,
    pub backup: PathBuf,
    active: PathBuf,
    id: String,
    remote: String,
    parent: String,
}

impl Staging {
    /// `main`, or a fetched remote tip that is not merged yet, holds paths `normalize_paths`
    /// can fix.
    pub(crate) fn needs_path_repair(&self, main: &str) -> Result<bool> {
        let bad = |commit: &str| -> Result<bool> {
            let mut entries = ls_tree(&self.git, &self.dir, commit)?;
            let names = crate::v2::git::control::project_paths(&mut entries);
            Ok(names.is_ok_and(|names| !names.is_empty()))
        };
        if bad(main)? {
            return Ok(true);
        }
        match self.resolve(INCOMING) {
            Ok(tip) if tip != main && !self.ancestor(&tip, main)? => bad(&tip),
            _ => Ok(false),
        }
    }

    pub(crate) fn path_repair_plan(
        &self,
        lock: &TxLock,
        active: &Path,
        id: &str,
    ) -> Result<PathRepair> {
        self.check_lock(lock)?;
        lock.guard().verify(active)?;
        let pending = lock.paths().import_state().join("pending.toml");
        lock.guard().verify(&pending)?;
        if pending.try_exists()? {
            return Err(Code::Blocked.err("complete the pending import first"));
        }
        let stale = || Code::PlanChanged.err("review the remote tip with sync.run first");
        let main = self.head()?.ok_or_else(stale)?;
        let backup = active.with_file_name(format!(".continuo-before-nfc-{main}"));
        lock.guard().verify(&backup)?;
        let live = self.worktree_head(active)?;
        let moved = self.worktree_head(&backup)?.as_ref() == Some(&main);
        let url = self.remote_url()?.ok_or_else(stale)?;
        let (destination, anchor) = self.approved(lock, &url)?;
        let anchor = anchor.ok_or_else(stale)?;
        let remote = self.advertised(lock.round(), &url)?.ok_or_else(stale)?;
        // A previous release may already have accepted this tree. Otherwise
        // only consider the isolated, previously fetched remote object.
        let local_bad = ls_tree(&self.git, &self.dir, &main)?
            .iter()
            .any(|e| crate::format_v1::nfc(&e.path) != e.path);
        let parent = if local_bad && main == anchor {
            main.clone()
        } else {
            if self.resolve(INCOMING).ok().as_ref() != Some(&remote) {
                return Err(stale());
            }
            remote.clone()
        };
        if destination.repo_id != id
            || self.library_id(&parent)? != id
            || self.common_base(&anchor, &parent)? != anchor
            || (!moved && !self.ancestor(live.as_deref().ok_or_else(stale)?, &main)?)
        {
            return Err(Code::RepoMismatch
                .err("normalization requires the same trusted library and ancestry"));
        }
        let mut entries = ls_tree(&self.git, &self.dir, &parent)?;
        let names = crate::v2::git::control::project_paths(&mut entries)?;
        if names.is_empty() {
            return Err(Code::NotFound.err("no non-NFC skill paths to repair"));
        }
        if entries
            .iter()
            .any(|e| !e.regular() || !safe_relative(&e.path))
        {
            return Err(Code::ScanRejected.err("cannot repair a special or unsafe entry"));
        }
        let current = live.as_ref() == Some(&parent) || moved;
        if current && !moved {
            if backup.try_exists()? {
                return Err(Code::AlreadyExists.err("repair backup path is occupied"));
            }
            self.clean_legacy_tree(lock, active, &parent)?;
        }
        let binding = ConfirmationBinding::new(
            "sync.repair",
            vec![id.into(), "normalize_paths".into()],
            digest_json(&(&main, &live, &anchor, &destination, active, &backup, moved))?,
            &remote,
            digest_json(&(&parent, &names))?,
        );
        Ok(PathRepair {
            binding,
            names,
            current,
            backup,
            active: active.into(),
            id: id.into(),
            remote,
            parent,
        })
    }

    fn clean_legacy_tree(&self, lock: &TxLock, active: &Path, head: &str) -> Result<()> {
        Self::refuse_nested_metadata(active)?;
        let dirty =
            || Code::ExternalChange.err("preserve local edits before repairing skill paths");
        // The index must not contain staged changes. On APFS two Git
        // entries can legitimately have just one file on disk. That file
        // must match one of their exact blob and executable-mode pairs.
        if !self
            .git
            .run(
                active,
                &["diff-index", "--cached", "--name-only", head, "--"],
                None,
            )?
            .is_empty()
        {
            return Err(dirty());
        }
        let mut known: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        let mut directories = BTreeSet::new();
        for entry in ls_tree(&self.git, &self.dir, head)? {
            let name = crate::format_v1::nfc(&entry.path);
            directories.extend(
                Path::new(name.as_ref())
                    .ancestors()
                    .skip(1)
                    .map(Path::to_owned),
            );
            known.entry(name.into_owned()).or_default().push(entry);
        }
        let mut dirs = vec![active.to_owned()];
        let mut seen = BTreeSet::new();
        while let Some(dir) = dirs.pop() {
            for file in fs::read_dir(dir)? {
                let file = file?;
                let path = file.path();
                if path == active.join(".git") {
                    continue;
                }
                lock.guard().verify(&path)?;
                let meta = fs::symlink_metadata(&path)?;
                let relative = path
                    .strip_prefix(active)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or_else(dirty)?;
                let name = crate::format_v1::nfc(relative);
                if meta.is_dir() && directories.contains(Path::new(name.as_ref())) {
                    dirs.push(path);
                    continue;
                }
                if !meta.is_file() || meta.len() > MAX_BLOB {
                    return Err(dirty());
                }
                let possible = known.get(name.as_ref()).ok_or_else(dirty)?;
                let oid = trim(self.git.run(
                    active,
                    &["hash-object", "--no-filters", "--stdin"],
                    Some(&fs::read(&path)?),
                )?)?;
                use std::os::unix::fs::MetadataExt;
                if !possible.iter().any(|e| {
                    let same = fs::symlink_metadata(active.join(&e.path)).is_ok_and(|p| {
                        p.is_file() && p.dev() == meta.dev() && p.ino() == meta.ino()
                    });
                    same && oid == e.oid && (meta.mode() & 0o111 != 0) == (e.mode == "100755")
                }) {
                    return Err(dirty());
                }
                seen.insert(name.into_owned());
            }
        }
        if seen.len() != known.len()
            || known
                .values()
                .flatten()
                .any(|e| !active.join(&e.path).is_file())
        {
            return Err(dirty());
        }
        Ok(())
    }

    // A checkout in place may overwrite the only visible twin. Keep the
    // original linked tree intact next to the library, then install the
    // reviewed child. The deterministic backup permits resuming either step.
    fn replace_legacy_tree(&self, lock: &TxLock, plan: &PathRepair, child: &str) -> Result<()> {
        let invalid =
            || Code::ExternalChange.err("active or backup checkout changed during path repair");
        let active = plan.active.to_str().ok_or_else(invalid)?;
        let backup = plan.backup.to_str().ok_or_else(invalid)?;
        if !plan.backup.try_exists()? {
            self.clean_legacy_tree(lock, &plan.active, &plan.parent)?;
            self.run(&["worktree", "move", "--", active, backup], None)?;
        }
        if self.worktree_head(&plan.backup)?.as_ref() != Some(&plan.parent) {
            return Err(invalid());
        }
        if !plan.active.try_exists()? {
            if let Err(e) = self.run(&["worktree", "add", "--detach", "--", active, child], None) {
                if !plan.active.try_exists()? {
                    self.run(&["worktree", "move", "--", backup, active], None)?;
                }
                return Err(e);
            }
        }
        if self.worktree_head(&plan.active)?.as_deref() != Some(child) {
            return Err(invalid());
        }
        self.verify_worktree(&plan.active, child, None)
    }

    pub(crate) fn normalize_paths(
        &self,
        lock: &TxLock,
        plan: &PathRepair,
        proof: &Confirmation,
    ) -> Result<String> {
        let recheck = || {
            require_confirmation(
                &self.path_repair_plan(lock, &plan.active, &plan.id)?.binding,
                proof,
            )
        };
        require_confirmation(&plan.binding, proof)?;
        recheck()?;
        let parent = &plan.parent;
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::PlanChanged.err("missing remote"))?;
        let mut expected = ls_tree(&self.git, &self.dir, parent)?;
        crate::v2::git::control::project_paths(&mut expected)?;
        expected.sort_by(|a, b| a.path.cmp(&b.path));
        let stale = || Code::PlanChanged.err("the remote does not hold the exact path repair");
        let publish = &plan.remote == parent;
        let child = if publish {
            // Reuse the isolated pre-commit scan and index verification.
            // Build from an empty index to avoid importing aliased old paths.
            // The original tip remains the sole parent of the repair.
            let ids: Vec<_> = expected.iter().map(|e| e.oid.as_str()).collect();
            let blobs = read_blobs(&self.git, &self.dir, &ids, MAX_BLOB)?;
            let changes = expected
                .iter()
                .map(|e| {
                    Ok(RepoFileChange {
                        path: e.path.clone(),
                        before: None,
                        after: Some(RepoBlob {
                            content: blobs.get(&e.oid).ok_or_else(stale)?.clone(),
                            executable: e.mode == "100755",
                        }),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            self.build_commit(
                lock,
                &RepoChangeset {
                    parent: None,
                    message: scan::NORMALIZE.into(),
                    changes,
                },
                None,
                Some(parent),
            )?
        } else {
            // A lost push acknowledgement or another device's successful
            // repair must not create another child or move a newer remote.
            let tip = self.fetch_ref(lock, &url)?;
            if tip != plan.remote || !self.ancestor(parent, &tip)? {
                return Err(stale());
            }
            let range = format!("{parent}..{tip}");
            let history = trim(self.run(
                &["rev-list", "--ancestry-path", "--reverse", &range, "--"],
                None,
            )?)?;
            history.lines().next().ok_or_else(stale)?.to_string()
        };
        if self.parents(&child)? != [parent.as_str()]
            || ls_tree(&self.git, &self.dir, &child)? != expected
        {
            return Err(stale());
        }
        self.validate_history(lock, &plan.id, None, &child, Whose::Received)?;
        self.check_publication(&child, Some(parent), &pause_on_recipient_change)?;
        recheck()?;
        self.quarantine(parent)?;
        if publish {
            self.root_commit(&child)?;
            self.push_ref(lock.round(), &url, Some(&plan.remote), &child)?;
        }
        if self.head()?.as_ref() == Some(parent) {
            if plan.current {
                self.replace_legacy_tree(lock, plan, &child)?;
            }
            self.reviewed_update(parent, &child)?;
            self.record_trusted(lock, &url, &child)?;
        }
        // For a rejected incoming tree, leave all three local books alone.
        // Normal sync must still check recipients, conflicts and C4 effects.
        Ok(child)
    }
}

// Only Git-registered, detached backups of this library, never caller-supplied
// paths or a directory glob in HOME. Keep the quarantine ref after removal.
impl Staging {
    pub(crate) fn path_backups(&self, active: &Path) -> Result<BTreeMap<String, PathBuf>> {
        self.require()?;
        let mut backups = BTreeMap::new();
        let records = self.run(&["worktree", "list", "--porcelain", "-z"], None)?;
        let mut fields = records.split(|&b| b == 0);
        while let Some(field) = fields.next() {
            let Some(path) = field
                .strip_prefix(b"worktree ")
                .and_then(|b| std::str::from_utf8(b).ok())
            else {
                continue;
            };
            let Some(oid) = fields
                .next()
                .and_then(|b| b.strip_prefix(b"HEAD "))
                .and_then(|b| std::str::from_utf8(b).ok())
            else {
                continue;
            };
            if !full_oid(oid) || fields.next() != Some(b"detached") {
                continue;
            }
            let backup = active.with_file_name(format!(".continuo-before-nfc-{oid}"));
            if backup != active
                && backup == Path::new(path)
                && self
                    .resolve(&format!("refs/continuo/quarantine/{oid}"))
                    .ok()
                    .as_deref()
                    == Some(oid)
            {
                backups.insert(oid.into(), backup);
            }
        }
        Ok(backups)
    }

    pub(crate) fn backup_removal(
        &self,
        lock: &TxLock,
        active: &Path,
        oid: &str,
    ) -> Result<(PathBuf, ConfirmationBinding)> {
        self.check_lock(lock)?;
        let backup = self
            .path_backups(active)?
            .remove(oid)
            .ok_or_else(|| Code::NotFound.err("no matching path repair backup"))?;
        lock.guard().verify(active)?;
        lock.guard().verify(&backup)?;
        let blocked = || Code::Blocked.err("finish path repair before removing its backup");
        let live = self.worktree_head(active)?.ok_or_else(blocked)?;
        let main = self.head()?.ok_or_else(blocked)?;
        if self.worktree_head(&backup)?.as_deref() != Some(oid)
            || main == oid
            || live == oid
            || !self.ancestor(oid, &main)?
            || !self.ancestor(oid, &live)?
            || !ls_tree(&self.git, &self.dir, oid)?
                .iter()
                .any(|e| crate::format_v1::nfc(&e.path) != e.path)
        {
            return Err(blocked());
        }
        self.clean_legacy_tree(lock, &backup, oid)?;
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(&backup)?;
        let binding = ConfirmationBinding::new(
            "sync.remove_path_backup",
            vec![oid.to_owned()],
            digest_json(&(active, &live, &main, &backup, meta.dev(), meta.ino()))?,
            oid,
            digest_json(&("remove linked worktree", &backup))?,
        );
        Ok((backup, binding))
    }

    pub(crate) fn remove_path_backup(
        &self,
        lock: &TxLock,
        active: &Path,
        oid: &str,
        proof: &Confirmation,
    ) -> Result<()> {
        let (backup, binding) = self.backup_removal(lock, active, oid)?;
        require_confirmation(&binding, proof)?;
        let path = backup
            .to_str()
            .ok_or_else(|| Code::InvalidFormat.err("invalid backup path"))?;
        // APFS can show only one of two canonical twins, so even a
        // byte-verified checkout looks dirty to Git. backup_removal above
        // checked the exact index, files, modes, extra entries and identity.
        self.run(&["worktree", "remove", "--force", "--", path], None)?;
        Ok(())
    }
}
