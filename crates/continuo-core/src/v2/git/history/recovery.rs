// Recoveries are host operations. The service owns repo.toml and pending.toml;
// this layer owns only Git, and never fabricates either record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Repair {
    /// Restore main to the commit verified against the pending import.
    ResumeImport,
    /// Keep main and validate the candidate for a separate C4 activation.
    ReviewMain,
    /// Return main to the detached checkout, keeping the discarded tip locally.
    Abandon,
}

#[derive(Debug)]
pub struct RepairPlan {
    binding: ConfirmationBinding,
    action: Repair,
    active: PathBuf,
    repo_id: String,
    current: String,
    target: String,
    pending_digest: Option<String>,
}

impl RepairPlan {
    pub fn binding(&self) -> &ConfirmationBinding {
        &self.binding
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    /// Only clear the service-owned pending record matching this digest after
    /// an explicit abandonment. ResumeImport re-enters normal import recovery.
    pub fn abandoned_record(&self) -> Option<&str> {
        self.pending_digest
            .as_deref()
            .filter(|_| self.action == Repair::Abandon)
    }
}

impl Staging {
    fn quarantine(&self, head: &str) -> Result<String> {
        let name = format!("refs/continuo/quarantine/{head}");
        if self.resolve(&name).ok().as_deref() != Some(head) {
            self.run(&["update-ref", &name, head, ""], None)?;
        }
        Ok(name)
    }

    pub(crate) fn trusted_base(&self, lock: &TxLock) -> Result<Option<String>> {
        let Some(url) = self.remote_url()? else {
            if self.remote_record()?.is_some() {
                return Err(Code::Blocked.err("approved remote is missing"));
            }
            return Ok(None);
        };
        let (_, base) = self.approved(lock, &url)?;
        if self.advertised(lock.round(), &url)? != base {
            return Err(
                Code::PushRejected.err("verify remote history before rebuilding local commits")
            );
        }
        Ok(base)
    }

    /// Bind the exact sanitized replacement to the polluted tip and trusted
    /// baseline. A replacement is a reviewed delta, never an automatic replay.
    pub fn rebuild_binding(
        &self,
        lock: &TxLock,
        changes: &RepoChangeset,
    ) -> Result<ConfirmationBinding> {
        self.check_lock(lock)?;
        let head = self
            .head()?
            .ok_or_else(|| Code::NotFound.err("no history to rebuild"))?;
        let base = self
            .trusted_base(lock)?
            .ok_or_else(|| Code::Blocked.err("no trusted remote baseline"))?;
        if changes.parent.as_ref() != Some(&base) || head == base || !self.ancestor(&base, &head)? {
            return Err(Code::PlanChanged.err("rebuild must start at the trusted remote commit"));
        }
        Ok(ConfirmationBinding::new(
            "sync.rebuild",
            changes.paths().map(str::to_owned).collect(),
            head,
            base,
            digest_json(&(self.remote_record()?, changes.digest()?))?,
        ))
    }

    pub fn rebuild(
        &self,
        lock: &TxLock,
        changes: &RepoChangeset,
        proof: &Confirmation,
    ) -> Result<String> {
        let binding = self.rebuild_binding(lock, changes)?;
        require_confirmation(&binding, proof)?;
        let base = &binding.target_version;
        let old = &binding.before;
        let id = self.library_id(base)?;
        let host = self.scan_host(lock, &id);
        self.quarantine(old)?;
        let clean = self
            .clone()
            .with_host(host)
            .build_commit(lock, changes, None, None)?;
        self.validate_history(lock, &id, Some(base), &clean, Whose::Own)?;
        self.check_publication(&clean, Some(base), &pause_on_recipient_change)?;
        require_confirmation(&self.rebuild_binding(lock, changes)?, proof)?;
        self.reviewed_update(old, &clean)?;
        Ok(clean)
    }

    /// What the approved remote has as `main` right now, with its history here, however that
    /// fits what this device trusts. It decides nothing and moves no baseline. `None`: the
    /// remote answered that there is none.
    pub(crate) fn remote_tip(&self, lock: &TxLock) -> Result<Option<String>> {
        self.check_lock(lock)?;
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::NotFound.err("configure a remote first"))?;
        self.approved(lock, &url)?;
        let tip = self.advertised(lock.round(), &url)?;
        if let Some(tip) = tip.as_ref().filter(|t| self.resolve(t).ok().as_ref() != Some(t)) {
            self.fetch_into(lock.round(), &url, FETCHED, tip)?;
        }
        Ok(tip)
    }

    /// The person accepts that the remote went back to `to`, from commits this device saw there.
    pub(crate) fn accept_rewind(&self, lock: &TxLock, to: &str) -> Result<()> {
        self.check_lock(lock)?;
        let mut state = self.remote_record()?.ok_or_else(unapproved)?;
        if state.commit == to {
            return Ok(());
        }
        if state.commit.is_empty() || !self.ancestor(to, &state.commit)? {
            return Err(Code::PlanChanged.err("the remote record changed; look again"));
        }
        state.commit = to.into();
        self.save_remote(lock, &state)
    }

    /// What was saved after `base` up to `tip`, as one change of `base`: without what belongs
    /// to `out`, and without every commit that touches ciphertext or recipients, which is made
    /// for a list and a history that no longer hold. `plain`: the ordinary files `out` brought
    /// stay, because later commits may use them. Second: the paths of other commits that are
    /// left out.
    pub(crate) fn saved_since(
        &self,
        base: &str,
        tip: &str,
        out: Option<&str>,
        plain: bool,
    ) -> Result<(RepoChangeset, BTreeSet<String>)> {
        let private = |path: &str| {
            path.starts_with("secrets/")
                || path.starts_with("deleted/secrets/")
                || path.ends_with(".age")
        };
        let range = format!("{base}..{tip}");
        let chain = trim(self.run(&["rev-list", "--first-parent", "--reverse", &range], None)?)?;
        let mut after: BTreeMap<String, String> = BTreeMap::new();
        let mut left = BTreeSet::new();
        let mut previous = base.to_owned();
        for commit in chain.lines() {
            let paths = self.changed(&previous, commit)?;
            previous = commit.to_owned();
            let given_up = out == Some(commit);
            if given_up || paths.iter().any(|p| private(p)) {
                if given_up && plain {
                    let files = self.files(commit)?;
                    let brought = paths.iter().filter(|p| !private(p) && files.contains_key(*p));
                    after.extend(brought.map(|p| (p.clone(), commit.to_owned())));
                } else if !given_up {
                    left.extend(paths);
                }
                continue;
            }
            after.extend(paths.into_iter().map(|p| (p, commit.to_owned())));
        }
        let before = self.approved_entries(base)?;
        let mut changes = Vec::new();
        for (path, commit) in after {
            let entry = self.entries(&commit)?.remove(&path);
            let blob = entry.map(|e| self.blob(&e)).transpose()?;
            let change = RepoFileChange {
                before: before.get(&path).cloned(),
                after: blob,
                path,
            };
            if change.before != change.after.as_ref().map(RepoBlob::entry) {
                changes.push(change);
            }
        }
        let changes = RepoChangeset {
            parent: Some(base.to_owned()),
            message: "sync: keep what was saved after an unfinished operation".into(),
            changes,
        };
        Ok((changes, left))
    }

    /// The commit of [`saved_since`](Self::saved_since), checked like every candidate. `main`
    /// does not move.
    pub(crate) fn save_on_base(&self, lock: &TxLock, changes: &RepoChangeset) -> Result<String> {
        self.check_lock(lock)?;
        let base = changes.parent.as_deref().unwrap_or_default();
        let id = self.library_id(base)?;
        let host = self.scan_host(lock, &id);
        let commit = self
            .clone()
            .with_host(host)
            .build_commit(lock, changes, None, None)?;
        self.validate_history(lock, &id, Some(base), &commit, Whose::Own)?;
        Ok(commit)
    }

    /// `main` from `old` to `new`; what is only in `old` stays on this machine.
    pub(crate) fn step_back(&self, lock: &TxLock, old: &str, new: &str) -> Result<()> {
        self.check_lock(lock)?;
        if old == new {
            return Ok(());
        }
        self.quarantine(old)?;
        self.reviewed_update(old, new)
    }

    /// Read the identity for the service's interrupted-init preview. A header
    /// by itself is not proof that the initialization may be resumed.
    pub fn staged_repo_id(&self) -> Result<Option<String>> {
        self.head()?.map(|head| self.library_id(&head)).transpose()
    }

    /// Resume the Git half of repo.init. The service supplies the approved
    /// repo_id (or adopts the verified initial header in a fresh confirmation).
    /// Only the exact empty-library root may be used without a repo.toml.
    pub fn resume_init(
        &self,
        lock: &TxLock,
        active: &Path,
        repo_id: &str,
        remote: Option<&str>,
    ) -> Result<String> {
        self.check_lock(lock)?;
        lock.guard().verify(active)?;
        lock.guard().verify(&lock.paths().repo_state())?;
        if lock.paths().repo_state().try_exists()? {
            return Err(Code::AlreadyExists.err("this device already has a library"));
        }
        let initial = crate::v2::library::Library::init_changeset(repo_id, "common")?;
        self.init(lock)?;
        let configured = self.remote_url()?;
        if configured.is_some() && configured.as_deref() != remote {
            return Err(Code::Blocked.err("resume with the approved remote"));
        }
        if let Some(url) = remote {
            let (approval, _) = self.approved(lock, url)?;
            if approval.repo_id != repo_id {
                return Err(Code::RepoMismatch.err("remote approval belongs to another library"));
            }
        } else if self.remote_record()?.is_some() {
            return Err(Code::Blocked.err("restore the approved remote first"));
        }
        let head = match self.head()? {
            None => self.commit(lock, &initial)?,
            Some(head) => head,
        };
        if self.library_id(&head)? != repo_id || !self.parents(&head)?.is_empty() {
            return Err(Code::RepoMismatch.err("staging is not the expected initial library"));
        }
        let tree = self.entries(&head)?;
        if tree.len() != initial.changes.len() {
            return Err(Code::Blocked.err("review unexpected initial files"));
        }
        for c in initial.changes {
            if tree.get(&c.path).map(|e| self.blob(e)).transpose()? != c.after {
                return Err(
                    Code::Blocked.err("initial tree differs from the approved empty library")
                );
            }
        }
        self.validate_history(lock, repo_id, None, &head, Whose::Own)?;
        if let (None, Some(url)) = (configured, remote) {
            // Interrupted after fsync of the approval and before git config.
            self.approved(lock, url)?;
            self.run(&["config", "remote.origin.url", url], None)?;
        }
        self.finish_bootstrap(lock, active, &head)?;
        Ok(head)
    }

    fn finish_bootstrap(&self, lock: &TxLock, active: &Path, head: &str) -> Result<()> {
        lock.guard().verify(active)?;
        if let Some(actual) = self.worktree_head(active)? {
            for path in self.files(head)?.keys() {
                lock.guard().verify_node(&active.join(path))?;
            }
            if actual != head {
                return Err(Code::RepoMismatch.err("active worktree belongs to another revision"));
            }
            if !self.dirty(active)?.is_empty()
                || !self
                    .unreviewed(
                        active,
                        head,
                        &self.files(head)?.into_keys().collect::<Vec<_>>(),
                    )?
                    .is_empty()
            {
                return Err(Code::ExternalChange.err("unfinished checkout has unreviewed files"));
            }
        }
        if self.head()?.as_deref() != Some(head) {
            return Err(Code::PlanChanged.err("staging moved"));
        }
        self.checkout(lock, active, head)
    }

    /// `proof` agreed to join with what was wrong once in the history of `plan`: remember it on
    /// this machine, and only then take that commit for the baseline.
    pub(crate) fn join_past(
        &self,
        lock: &TxLock,
        active: &Path,
        plan: &Incoming,
        proof: &Confirmation,
    ) -> Result<()> {
        if plan.slips.rows.is_empty() {
            return Ok(());
        }
        self.check_lock(lock)?;
        require_confirmation(&plan.join_binding(active)?, proof)?;
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::Blocked.err("missing join remote"))?;
        if self.advertised(lock.round(), &url)?.as_deref() != Some(plan.remote()) {
            return Err(Code::PlanChanged.err("join remote changed"));
        }
        self.pass_over(lock, &plan.slips, plan.remote())?;
        self.record_trusted(lock, &url, plan.remote())
    }

    /// Only for the first detached checkout. Service invokes this after
    /// validation and local review. Later worktree switches belong to C4.
    pub fn finish_join(
        &self,
        lock: &TxLock,
        active: &Path,
        plan: &Incoming,
        proof: &Confirmation,
    ) -> Result<()> {
        self.check_lock(lock)?;
        require_confirmation(&plan.join_binding(active)?, proof)?;
        lock.guard().verify(&lock.paths().repo_state())?;
        if lock.paths().repo_state().try_exists()? || self.head()?.as_deref() != Some(plan.remote())
        {
            return Err(
                Code::PlanChanged.err("initial checkout no longer matches the verified tree")
            );
        }
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::Blocked.err("missing join remote"))?;
        if self.approved(lock, &url)? != (plan.destination.clone(), Some(plan.remote.clone()))
            || self.advertised(lock.round(), &url)?.as_deref() != Some(plan.remote())
        {
            return Err(Code::PlanChanged.err("join remote changed"));
        }
        let id = &plan.destination.repo_id;
        self.validate_history(lock, id, None, plan.remote(), Whose::Received)?;
        self.finish_bootstrap(lock, active, plan.remote())
    }

    /// Reconcile a mismatched import without trusting a commit message. Re-read
    /// the service's immutable evidence and check the exact parent, delta,
    /// every reviewed byte digest and executable bit before restoring main.
    fn pending_target(&self, bytes: &[u8], repo_id: &str, current: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct Evidence {
            repo_id: String,
            parent: String,
            commit: Option<String>,
            files: Vec<Written>,
        }
        #[derive(Deserialize)]
        struct Written {
            path: String,
            sha256: Option<String>,
            executable: bool,
        }
        let record: Evidence = parse_list(bytes)?;
        let mismatch = || Code::Blocked.err("no verified import commit matches the pending record");
        if record.repo_id != repo_id || !full_oid(&record.parent) || record.files.is_empty() {
            return Err(mismatch());
        }
        let commit = match record.commit {
            Some(oid) if full_oid(&oid) => oid,
            None => {
                let range = format!("{}..{current}", record.parent);
                let chain =
                    trim(self.run(&["rev-list", "--first-parent", "--reverse", &range], None)?)?;
                chain.lines().next().ok_or_else(mismatch)?.to_owned()
            }
            _ => return Err(mismatch()),
        };
        if self.parents(&commit)? != [record.parent.clone()] || !self.ancestor(&commit, current)? {
            return Err(mismatch());
        }
        let changed = self.changed(&record.parent, &commit)?;
        let paths: BTreeSet<_> = record.files.iter().map(|e| e.path.clone()).collect();
        if paths.len() != record.files.len() || changed.is_empty() || !changed.is_subset(&paths) {
            return Err(mismatch());
        }
        let tree = self.entries(&commit)?;
        for entry in record.files {
            let actual = tree.get(&entry.path).map(|e| self.blob(e)).transpose()?;
            if actual.as_ref().map(|b| sha256_hex(&b.content)) != entry.sha256
                || actual.is_some_and(|b| b.executable != entry.executable)
            {
                return Err(mismatch());
            }
        }
        Ok(commit)
    }

    /// Whether `resume_import` can go back to the commit this import record describes.
    pub(crate) fn resumable(&self, record: &str, repo_id: &str, main: &str) -> bool {
        self.pending_target(record.as_bytes(), repo_id, main)
            .is_ok()
    }

    pub fn preview_repair(
        &self,
        lock: &TxLock,
        active: &Path,
        repo_id: &str,
        action: Repair,
    ) -> Result<RepairPlan> {
        self.check_lock(lock)?;
        lock.guard().verify(active)?;
        let main = self
            .head()?
            .ok_or_else(|| Code::NotFound.err("no local main"))?;
        let live = self
            .worktree_head(active)?
            .ok_or_else(|| Code::RepoMismatch.err("not this library's worktree"))?;
        if self.library_id(&live)? != repo_id
            || self.library_id(&main)? != repo_id
            || self.common_base(&live, &main)? != live
        {
            return Err(Code::RepoMismatch.err("check the active library and staging ancestry"));
        }
        let path = lock.paths().import_state().join("pending.toml");
        lock.guard().verify(&path)?;
        let record = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => Some(fs::read(path)?),
            Ok(_) => return Err(Code::OutOfScope.err("invalid import state file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let target = match action {
            Repair::ResumeImport => self.pending_target(
                record
                    .as_deref()
                    .ok_or_else(|| Code::NotFound.err("no pending import"))?,
                repo_id,
                &main,
            )?,
            Repair::ReviewMain if record.is_some() => {
                return Err(Code::Blocked.err("resolve the recorded import first"))
            }
            Repair::ReviewMain => main.clone(),
            Repair::Abandon => live.clone(),
        };
        if !self.ancestor(&live, &target)? {
            return Err(Code::Blocked.err("repair would rewind the active checkout"));
        }
        if target != main {
            if let Some(base) = self.trusted_base(lock)? {
                if !self.ancestor(&base, &target)? {
                    return Err(Code::Blocked.err("repair would rewind published history"));
                }
            }
        }
        // What the remote has can only be put right there; what is above it was made here.
        let anchor = self.anchor()?;
        if let Some(anchor) = &anchor {
            self.validate_history(lock, repo_id, None, anchor, Whose::Received)?;
        }
        self.validate_history(lock, repo_id, anchor.as_deref(), &target, Whose::Own)?;
        let pending_digest = record.as_deref().map(sha256_hex);
        let binding = ConfirmationBinding::new(
            "sync.repair",
            vec![repo_id.into()],
            &main,
            &target,
            digest_json(&(active, live, action, &pending_digest, self.remote_record()?))?,
        );
        Ok(RepairPlan {
            binding,
            action,
            active: active.into(),
            repo_id: repo_id.into(),
            current: main,
            target,
            pending_digest,
        })
    }

    /// Returns the verified candidate. Never check out an unreviewed import,
    /// remove service-owned records or write agent files during repair.
    pub fn repair(&self, lock: &TxLock, plan: &RepairPlan, proof: &Confirmation) -> Result<String> {
        require_confirmation(&plan.binding, proof)?;
        let current = self.preview_repair(lock, &plan.active, &plan.repo_id, plan.action)?;
        require_confirmation(&current.binding, proof)?;
        if current.current != current.target {
            self.quarantine(&current.current)?;
        }
        self.reviewed_update(&current.current, &current.target)?;
        Ok(current.target)
    }
}

impl Incoming {
    pub fn join_binding(&self, active: &Path) -> Result<ConfirmationBinding> {
        Ok(ConfirmationBinding::new(
            "repo.join",
            vec![self.destination.repo_id.clone()],
            self.local.clone().unwrap_or_default(),
            &self.remote,
            digest_json(&(active, &self.destination, &self.join_device, &self.slips))?,
        ))
    }
}

impl Staging {
    /// Invert only the source entries of this record on the latest staging
    /// tree. Layout-only moves, package membership changes, ciphertext and
    /// deletions need a source edit with their own reference/tombstone review.
    pub(crate) fn inverse(
        &self,
        record: &crate::v2::effective::Record,
        merge: fn(&str, &str, &str) -> Option<String>,
    ) -> Result<RepoChangeset> {
        use crate::v2::effects::Slot;
        let blocked = || {
            Code::Blocked.err("cannot isolate this source change; use local undo and review a separate source edit")
        };
        let head = self.head()?.ok_or_else(blocked)?;
        let current = grouped(&self.entries(&head)?);
        let mut changes = BTreeMap::new();
        let mut seen = BTreeMap::new();
        for change in &record.changes {
            let from = change.from_commit.as_deref().ok_or_else(blocked)?;
            let to = change.to_commit.as_deref().ok_or_else(blocked)?;
            let prefix = match change.key.slot {
                Slot::Always | Slot::OnDemand => "notes",
                Slot::Skill => "skills",
                Slot::Mcp => "mcp",
            };
            let key = format!("{prefix}/{}", change.key.id);
            if let Some(previous) = seen.insert(key.clone(), (from, to)) {
                if previous != (from, to) {
                    return Err(blocked());
                }
                continue;
            }
            if !self.ancestor(to, &head)? || !self.ancestor(from, to)? {
                return Err(blocked());
            }
            let old = grouped(&self.entries(from)?)
                .remove(&key)
                .ok_or_else(blocked)?;
            let new = grouped(&self.entries(to)?)
                .remove(&key)
                .ok_or_else(blocked)?;
            let live = current.get(&key).ok_or_else(blocked)?;
            if new == old
                || new.keys().ne(old.keys())
                || new.keys().ne(live.keys())
                || (prefix != "notes" && live != &new)
            {
                return Err(blocked());
            }
            for (path, entry) in &old {
                if path.ends_with(".age") || path.starts_with("deleted/") {
                    return Err(blocked());
                }
                if new[path] == *entry {
                    continue;
                }
                let now = self.blob(&live[path])?;
                let mut after = self.blob(entry)?;
                if new[path] != live[path] {
                    let then = self.blob(&new[path])?;
                    let text = |bytes: Vec<u8>| {
                        String::from_utf8(bytes)
                            .ok()
                            .filter(|s| s.lines().count() <= 2048)
                            .ok_or_else(blocked)
                    };
                    let merged = merge(
                        &text(then.content)?,
                        &text(now.content.clone())?,
                        &text(after.content)?,
                    )
                    .ok_or_else(|| {
                        Code::Blocked
                            .err("overlapping later source edits; review the conflict first")
                    })?;
                    after = RepoBlob::text(merged);
                }
                if now != after {
                    changes.insert(
                        path.clone(),
                        RepoFileChange {
                            path: path.clone(),
                            before: Some(now.entry()),
                            after: Some(after),
                        },
                    );
                }
            }
        }
        if changes.is_empty() {
            return Err(blocked());
        }
        Ok(RepoChangeset {
            parent: Some(head),
            message: "revert: undo reviewed library entries".into(),
            changes: changes.into_values().collect(),
        })
    }

    /// The writer's receipt-backed undo record will name this unreachable
    /// commit. main moves only once that record and native bytes are durable.
    pub(crate) fn stage_inverse(&self, lock: &TxLock, changes: &RepoChangeset) -> Result<String> {
        self.check_lock(lock)?;
        if self.head()? != changes.parent {
            return Err(Code::PlanChanged.err("staging moved before undo"));
        }
        self.build_commit(lock, changes, None, None)
    }

    pub(crate) fn finish_inverse(&self, lock: &TxLock, commit: &str) -> Result<()> {
        self.check_lock(lock)?;
        let head = self
            .head()?
            .ok_or_else(|| Code::Blocked.err("missing staging history"))?;
        if head == commit {
            return Ok(());
        }
        if !full_oid(commit) || self.parents(commit)? != [head.clone()] {
            return Err(Code::PlanChanged
                .err("staging moved during undo; restore the reviewed parent to resume"));
        }
        self.reviewed_update(&head, commit)
    }
}
