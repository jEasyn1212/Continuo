// A validated merge, a reviewed repair or a confirmed inverse can outlive a
// failed push. Keep its exact OID independently of the detached checkout.
const REVIEWED: &str = "refs/continuo/reviewed";
const INCOMING: &str = "refs/continuo/incoming";
// Where a sync round fetches while it does not hold the transaction lock: nothing else reads
// it, so a stopped merge or a repair that relies on INCOMING is not disturbed.
const FETCHED: &str = "refs/continuo/fetched";
const RECIPIENTS: &str = "secrets/recipients.toml";

fn full_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientVersion {
    pub generation: u64,
    pub sha256: String,
}

/// Commit IDs let C2 read the exact verified objects to compare device sets,
/// check revocation and its locally confirmed fingerprints. No private key or
/// decrypted material passes through Git.
#[derive(Debug)]
pub struct RecipientReview<'a> {
    pub publishing: bool,
    pub local: Option<&'a str>,
    pub remote: Option<&'a str>,
    pub local_list: Option<RecipientVersion>,
    pub remote_list: Option<RecipientVersion>,
    pub sensitive_outgoing: bool,
}

pub type RecipientCheck<'a> = dyn Fn(&RecipientReview<'_>) -> Result<()> + 'a;

pub fn pause_on_recipient_change(review: &RecipientReview<'_>) -> Result<()> {
    if review.local_list != review.remote_list || review.sensitive_outgoing {
        return Err(
            Code::Blocked.err("review recipients locally before synchronizing sensitive changes")
        );
    }
    Ok(())
}

/// An opaque preview. Never load it from client-supplied JSON. It contains no
/// file contents, raw drafts or remote URL. The two parents stay pinned by OID.
#[derive(Debug)]
pub struct Incoming {
    destination: Destination,
    join_device: Option<String>,
    local: Option<String>,
    remote: String,
    base: Option<String>,
    revisions: String,
    note: Option<(String, RepoBlob)>,
    conflicts: BTreeSet<String>,
    overlapping_drafts: BTreeSet<String>,
    /// Only for a machine that joins: its one review covers them.
    slips: Slips,
}

/// The destination this device approved and the last commit it verified there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Approval {
    url: String,
    destination: Destination,
    trusted: Option<String>,
}

impl Approval {
    /// `tip` is not the baseline yet: receiving it moves the baseline and may apply it here.
    pub(crate) fn is_news(&self, tip: &str) -> bool {
        self.trusted.as_deref() != Some(tip)
    }
}

fn missing_main() -> crate::Error {
    Code::PushRejected.err("remote main is missing")
}

fn parents_changed() -> crate::Error {
    Code::PlanChanged.err("one of the parents changed; fetch again")
}

impl Incoming {
    pub(crate) fn for_device(mut self, device: &str) -> Self {
        self.join_device = Some(device.to_owned());
        self
    }

    pub fn local(&self) -> Option<&str> {
        self.local.as_deref()
    }
    pub fn remote(&self) -> &str {
        &self.remote
    }
    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }
    /// What was wrong in the history once, in words. Joining passes over it.
    pub(crate) fn slips(&self) -> &[Row] {
        &self.slips.rows
    }
    pub fn conflicts(&self) -> &BTreeSet<String> {
        &self.conflicts
    }
    pub fn overlapping_drafts(&self) -> &BTreeSet<String> {
        &self.overlapping_drafts
    }
    pub fn resolution_binding(
        &self,
        choices: &BTreeMap<String, Side>,
    ) -> Result<ConfirmationBinding> {
        if !self.overlapping_drafts.is_empty() || self.conflicts.iter().ne(choices.keys()) {
            return Err(Code::Blocked
                .err("all conflicts need a decision and drafts must be reviewed separately"));
        }
        Ok(ConfirmationBinding::new(
            "sync.resolve",
            self.conflicts.iter().cloned().collect(),
            digest_json(&(&self.local, &self.base, &self.revisions))?,
            &self.remote,
            digest_json(&(&self.destination, choices, &self.note))?,
        ))
    }
}

/// Whose commits a stretch of history is, to [`Staging::validate_history`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Whose {
    /// Made here and not on the remote yet.
    Own,
    /// Fetched, or all there is.
    Received,
}

impl Staging {
    fn scan_host(&self, lock: &TxLock, repo_id: &str) -> scan::Host {
        let mut host = self.host_with_roots(lock);
        host.repo_id = Some(repo_id.into());
        host
    }

    fn library_id(&self, oid: &str) -> Result<String> {
        let invalid = || Code::InvalidFormat.err("invalid library header");
        let bytes = self.show(oid, "continuo.toml")?.ok_or_else(invalid)?;
        crate::format_v1::parse_header(std::str::from_utf8(&bytes).map_err(|_| invalid())?)
            .map(|header| header.repo_id)
            .map_err(|_| invalid())
    }

    pub(crate) fn ancestor(&self, base: &str, tip: &str) -> Result<bool> {
        read(&self.git, &self.dir, |r| r.is_ancestor(base, tip))
    }

    fn root_commit(&self, tip: &str) -> Result<String> {
        let roots = read(&self.git, &self.dir, |r| r.roots(tip))?;
        <[String; 1]>::try_from(roots)
            .map(|[root]| root)
            .map_err(|_| Code::RepoMismatch.err("history needs one library root"))
    }

    pub(crate) fn common_base(&self, local: &str, remote: &str) -> Result<String> {
        if self.root_commit(local)? != self.root_commit(remote)? {
            return Err(Code::RepoMismatch.err("remote and local histories have different roots"));
        }
        let bases = read(&self.git, &self.dir, |r| r.merge_bases(local, remote))?;
        <[String; 1]>::try_from(bases)
            .map(|[base]| base)
            .map_err(|_| Code::Blocked.err("history has no unique merge base"))
    }

    /// A bare, single-ref clone. No local branch, worktree, tags, tracking
    /// refs, submodules or FETCH_HEAD are touched by the fetch.
    fn fetch_ref(&self, lock: &TxLock, url: &str) -> Result<String> {
        let expected = self
            .advertised(lock.round(), url)?
            .ok_or_else(missing_main)?;
        self.fetch_into(lock.round(), url, INCOMING, &expected)?;
        Ok(expected)
    }

    fn fetch_into(
        &self,
        round: Option<&RoundLock>,
        url: &str,
        into: &str,
        expected: &str,
    ) -> Result<()> {
        let refspec = format!("+{MAIN}:{into}");
        let args = [
            "-c",
            "http.followRedirects=false",
            "-c",
            "fetch.fsckObjects=true",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "--",
            url,
            &refspec,
        ];
        self.transfer(&self.git, round, &args)
            .map_err(network_failed("could not fetch isolated remote main"))?;
        if self.resolve(into)? != expected {
            return Err(Code::PlanChanged.err("remote moved during fetch"));
        }
        Ok(())
    }

    fn recipient_version(&self, oid: Option<&str>) -> Result<Option<RecipientVersion>> {
        let Some(commit) = oid else { return Ok(None) };
        let Some(bytes) = self.show(commit, RECIPIENTS)? else {
            return Ok(None);
        };
        #[derive(Deserialize)]
        struct List {
            generation: u64,
        }
        let list: List = parse_list(&bytes)?;
        Ok(Some(RecipientVersion {
            generation: list.generation,
            sha256: sha256_hex(&bytes),
        }))
    }

    // Keep intermediate sensitive edits visible, even if later undone.
    // --full-history also reports merges that simply took the remote's
    // whole sensitive tree. Accept only exact inheritance from the trusted
    // history at that merge, never a local choice of ciphertext.
    pub(crate) fn sensitive_history(&self, remote: Option<&str>, local: &str) -> Result<bool> {
        if remote == Some(local) {
            return Ok(false);
        }
        let range = remote.map_or_else(|| local.to_owned(), |base| format!("{base}..{local}"));
        let commits = trim(self.run(
            &[
                "rev-list",
                "--full-history",
                &range,
                "--",
                "secrets/",
                "*.age",
            ],
            None,
        )?)?;
        for oid in commits.lines() {
            let Some(remote) = remote else {
                return Ok(true);
            };
            let parents = self.parents(oid)?;
            if parents.len() != 2 {
                return Ok(true);
            }
            let base = self.common_base(oid, remote)?;
            if !parents.contains(&base)
                || !self
                    .run(
                        &[
                            "diff-tree",
                            "-r",
                            "--name-only",
                            &base,
                            oid,
                            "--",
                            "secrets/",
                            "*.age",
                        ],
                        None,
                    )?
                    .is_empty()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn recipients(
        &self,
        local: Option<&str>,
        remote: Option<&str>,
        publishing: bool,
        check: &RecipientCheck<'_>,
    ) -> Result<()> {
        let sensitive_outgoing = match local {
            Some(head) if publishing => self.sensitive_history(remote, head)?,
            _ => false,
        };
        check(&RecipientReview {
            publishing,
            local,
            remote,
            local_list: self.recipient_version(local)?,
            remote_list: self.recipient_version(remote)?,
            sensitive_outgoing,
        })
    }

    fn check_publication(
        &self,
        head: &str,
        trusted: Option<&str>,
        check: &RecipientCheck<'_>,
    ) -> Result<()> {
        // outgoing_with has already validated the manifest digest and generation
        // of every ciphertext in every outgoing tree. Now compare the lists.
        self.recipients(Some(head), trusted, true, check)
    }

    fn validate_history(
        &self,
        lock: &TxLock,
        id: &str,
        base: Option<&str>,
        tip: &str,
        whose: Whose,
    ) -> Result<()> {
        if whose == Whose::Received {
            let slips = self.received_history(lock, id, base, tip)?;
            return match slips.rows.is_empty() {
                true => Ok(()),
                false => Err(Self::unasked(&slips)),
            };
        }
        if self.library_id(tip)? != id {
            return Err(Code::RepoMismatch.err("library ID changed"));
        }
        let host = self.scan_host(lock, id);
        scan::outgoing_with(&self.git, &self.dir, base, tip, &host).map_err(|e| {
            // Path names and Git diagnostics from an untrusted tree can themselves
            // contain credentials. Never forward them to a client.
            if Code::ScanRejected.is(&e)
                && e.details.as_ref().is_some_and(|d| d["reason"] == "non_nfc")
            {
                e
            } else if Code::RepoMismatch.is(&e) {
                Code::RepoMismatch.err("library ID changed in history")
            } else if scan::bad_note(&e) {
                e
            } else {
                Code::ScanRejected.err("isolated history failed the publication checks")
            }
        })?;
        self.validate_deletions(base, tip)
    }

    /// Fetch and verify only. Even a conflict-free fast-forward needs the
    /// separate integrate step. No path in the active worktree is consulted.
    pub fn fetch_incoming(
        &self,
        lock: &TxLock,
        drafts: &Drafts,
        check: &RecipientCheck<'_>,
    ) -> Result<Incoming> {
        self.check_lock(lock)?;
        self.require()?;
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::NotFound.err("configure a remote first"))?;
        let (destination, trusted) = self.approved(lock, &url)?;
        let local = self.head()?;
        let remote = self.fetch_ref(lock, &url)?;
        let incoming = self.verify_incoming(
            lock,
            destination,
            trusted,
            local.as_deref(),
            &remote,
            drafts,
            check,
            false,
        )?;
        if self.approved(lock, &url)?.0 != incoming.destination
            || self.head()? != local
            || self.resolve(INCOMING)? != remote
            || self.advertised(lock.round(), &url)?.as_ref() != Some(&remote)
        {
            return Err(Code::PlanChanged.err("history changed during incoming validation"));
        }
        if incoming.slips.rows.is_empty() {
            self.record_trusted(lock, &url, &remote)?;
        }
        Ok(incoming)
    }

    /// Every check of a fetched tip, on local objects only, against the baseline and the head
    /// read under this lock.
    #[allow(clippy::too_many_arguments)]
    fn verify_incoming(
        &self,
        lock: &TxLock,
        destination: Destination,
        trusted: Option<String>,
        local: Option<&str>,
        remote: &str,
        drafts: &Drafts,
        check: &RecipientCheck<'_>,
        unchanged: bool,
    ) -> Result<Incoming> {
        // Both histories below are empty then, and what is left was checked: the tree of the one
        // commit that is the head, the baseline and the remote.
        let checked = unchanged && trusted.as_deref() == Some(remote) && local == Some(remote);
        if let Some(join) = self.remote_record()?.and_then(|state| state.joining) {
            if !full_oid(&join) || !self.ancestor(&join, remote)? {
                return Err(
                    Code::PushRejected.err("remote no longer contains the reviewed join tip")
                );
            }
        }
        if let Some(previous) = trusted.as_deref() {
            if !self.ancestor(previous, remote)? {
                return Err(
                    Code::PushRejected.err("remote main is not a descendant of the trusted commit")
                );
            }
        }
        let remote_root = self.root_commit(remote)?;
        if let (None, Some(head)) = (&trusted, local) {
            // A previously empty destination may have received its own
            // unrelated first publication. Never adopt it as our baseline.
            if self.root_commit(head)? != remote_root {
                return Err(
                    Code::PushRejected.err("another library was published to the empty remote")
                );
            }
        }
        let mut slips = Slips::default();
        if !checked {
            let id = &destination.repo_id;
            slips = self.received_history(lock, id, trusted.as_deref(), remote)?;
            // Whoever has a library already is asked on its own.
            if !slips.rows.is_empty() && (trusted.is_some() || local.is_some()) {
                return Err(Self::unasked(&slips));
            }
        }
        self.recipients(local, Some(remote), false, check)?;
        let base = local
            .map(|head| self.common_base(head, remote))
            .transpose()?;
        let mut merge = Merge::default();
        if let (Some(head), Some(base)) = (local, &base) {
            if !checked {
                self.validate_history(lock, &destination.repo_id, Some(base), head, Whose::Own)
                    .or_else(|e| {
                        if Code::ScanRejected.is(&e) {
                            self.quarantine(head)?;
                        }
                        Err(e)
                    })?;
            }
            merge = self.compare_entries(
                &self.entries(base)?,
                &self.entries(head)?,
                &self.entries(remote)?,
                drafts,
            )?;
        } else if !drafts.is_empty() {
            return Err(Code::Blocked.err("preserve local drafts before joining"));
        }
        Ok(Incoming {
            destination,
            join_device: None,
            local: local.map(str::to_owned),
            remote: remote.to_owned(),
            base,
            revisions: digest_json(drafts)?,
            note: None,
            conflicts: merge.conflicts,
            overlapping_drafts: merge.drafts,
            slips,
        })
    }

    fn recheck_incoming(&self, lock: &TxLock, plan: &Incoming) -> Result<()> {
        let url = self.recheck_recorded(plan)?;
        self.recognize(lock.guard(), &url, &plan.destination)?;
        if self.advertised(lock.round(), &url)?.as_ref() != Some(&plan.remote) {
            return Err(parents_changed());
        }
        Ok(())
    }

    /// The local half: both parents, the approval and the baseline are still the plan's.
    fn recheck_recorded(&self, plan: &Incoming) -> Result<String> {
        let url = self.remote_url()?.ok_or_else(parents_changed)?;
        let (destination, trusted) = self.recorded(&url)?;
        if destination != plan.destination
            || trusted.as_ref() != Some(&plan.remote)
            || self.head()? != plan.local
            || self.resolve(INCOMING).ok().as_ref() != Some(&plan.remote)
        {
            return Err(parents_changed());
        }
        Ok(url)
    }

    /// Advance staging only. Service must supply the current draft revisions
    /// under TxLock. No source conflicts can be resolved by background callers.
    pub fn integrate(
        &self,
        lock: &TxLock,
        plan: &Incoming,
        drafts: &Drafts,
        choices: &BTreeMap<String, Side>,
        proof: Option<&Confirmation>,
        check: &RecipientCheck<'_>,
    ) -> Result<String> {
        let recheck = || self.recheck_incoming(lock, plan);
        self.integrate_with(lock, plan, drafts, choices, proof, check, &recheck)
    }

    /// [`integrate`](Self::integrate) of what a sync round fetched, without the network. The
    /// remote may have moved on: publishing notices, and the next round takes it from there.
    pub(crate) fn integrate_fetched(
        &self,
        lock: &TxLock,
        plan: &Incoming,
        drafts: &Drafts,
        check: &RecipientCheck<'_>,
    ) -> Result<String> {
        let recheck = || self.recheck_recorded(plan).map(|_| ());
        self.integrate_with(lock, plan, drafts, &BTreeMap::new(), None, check, &recheck)
    }

    #[allow(clippy::too_many_arguments)]
    fn integrate_with(
        &self,
        lock: &TxLock,
        plan: &Incoming,
        drafts: &Drafts,
        choices: &BTreeMap<String, Side>,
        proof: Option<&Confirmation>,
        check: &RecipientCheck<'_>,
        recheck: &dyn Fn() -> Result<()>,
    ) -> Result<String> {
        self.check_lock(lock)?;
        if digest_json(drafts)? != plan.revisions {
            return Err(Code::PlanChanged.err("draft revisions changed; fetch again"));
        }
        recheck()?;
        self.recipients(plan.local(), Some(plan.remote()), false, check)?;
        let binding = plan.resolution_binding(choices)?;
        if !choices.is_empty() {
            require_confirmation(
                &binding,
                proof.ok_or_else(|| {
                    Code::NeedsLocalConfirmation.err("resolve these entries on this device")
                })?,
            )?;
        }
        let candidate = match (&plan.local, &plan.base) {
            (None, None) => plan.remote.clone(),
            (Some(head), Some(base)) if base == &plan.remote => return Ok(head.clone()),
            (Some(head), Some(base)) if base == head => plan.remote.clone(),
            (Some(head), Some(base)) => {
                let left = self.entries(head)?;
                let right = self.entries(&plan.remote)?;
                let merge = self.compare_entries(&self.entries(base)?, &left, &right, drafts)?;
                let mut changes = self.merged_changes(head, merge, choices, &left, &right)?;
                self.settle_sets(&mut changes, [head, &plan.remote], choices)?;
                if let Some((path, blob)) = &plan.note {
                    let change = changes
                        .changes
                        .iter_mut()
                        .find(|c| &c.path == path)
                        .ok_or_else(|| {
                            Code::Blocked.err("merge requires a changed plaintext note")
                        })?;
                    change.after = Some(blob.clone());
                }
                self.at("merge:prepared");
                recheck()?;
                self.build_commit(lock, &changes, None, Some(&plan.remote))?
            }
            _ => return Err(Code::Internal.err("incomplete incoming preview")),
        };
        self.validate_history(
            lock,
            &plan.destination.repo_id,
            Some(&plan.remote),
            &candidate,
            Whose::Own,
        )?;
        self.at("merge:validated");
        recheck()?;
        let old = plan
            .local()
            .map(str::to_owned)
            .unwrap_or_else(|| "0".repeat(candidate.len()));
        let txn = format!(
            "verify {INCOMING} {}\nupdate {MAIN} {candidate} {old}\nupdate {REVIEWED} {candidate}\n",
            plan.remote
        );
        self.run(&["update-ref", "--stdin"], Some(txn.as_bytes()))
            .map_err(|_| Code::PlanChanged.err("history moved while advancing main"))?;
        Ok(candidate)
    }
}

impl Incoming {
    pub(crate) fn stamp(&self) -> Result<String> {
        digest_json(&(
            &self.destination,
            &self.local,
            &self.remote,
            &self.base,
            &self.revisions,
            &self.conflicts,
            &self.overlapping_drafts,
        ))
    }
}

impl Staging {
    pub(crate) fn reviewed_update(&self, old: &str, new: &str) -> Result<()> {
        let txn = format!("update {MAIN} {new} {old}\nupdate {REVIEWED} {new}\n");
        self.run(&["update-ref", "--stdin"], Some(txn.as_bytes()))
            .map_err(|_| Code::PlanChanged.err("main changed during review"))?;
        Ok(())
    }

    /// `main` was checked out here: it stays known as reviewed when the checkout goes back.
    pub(crate) fn note_reviewed(&self, _: &TxLock, head: &str) -> Result<()> {
        self.run(&["update-ref", REVIEWED, head], None).map(|_| ())
    }

    pub(crate) fn reviewed(&self, head: &str) -> bool {
        self.resolve(REVIEWED).as_deref().ok() == Some(head)
    }

    pub(crate) fn anchor(&self) -> Result<Option<String>> {
        let Some(s) = self.remote_record()? else {
            return Ok(None);
        };
        if s.commit.is_empty() {
            return Ok(None);
        }
        if !full_oid(&s.commit) || self.resolve(&s.commit)? != s.commit {
            return Err(Code::Blocked.err("trusted remote commit is missing"));
        }
        Ok(Some(s.commit))
    }

    /// How many commits of `head` the remote does not have at `remote`.
    pub(crate) fn ahead(&self, remote: &str, head: &str) -> Result<usize> {
        read(&self.git, &self.dir, |r| r.range(Some(remote), head)).map(|new| new.len())
    }

    pub(crate) fn backlog(&self, head: &str) -> Result<(usize, Option<u64>)> {
        let anchor = self.anchor()?;
        read(&self.git, &self.dir, |r| {
            let new = r.range(anchor.as_deref(), head)?;
            let mut oldest = None;
            for oid in &new {
                let time = r.commit(oid)?.time;
                oldest = Some(oldest.map_or(time, |t: u64| t.min(time)));
            }
            Ok((new.len(), oldest))
        })
    }

    /// These edits stay outside the index. Only revision digests enter the incoming plan.
    pub(crate) fn source_drafts(&self, worktree: &Path) -> Result<Drafts> {
        self.external_changes(worktree)?
            .into_iter()
            .map(|change| {
                Ok((
                    change.path,
                    digest_json(&change.after.as_ref().map(RepoBlob::entry))?,
                ))
            })
            .collect()
    }

    /// Library paths with changes nobody reviewed, in the active worktree.
    /// Returned with the commit it is at.
    pub(crate) fn external_paths(&self, worktree: &Path) -> Result<(String, BTreeSet<String>)> {
        let live = self
            .worktree_head(worktree)?
            .ok_or_else(|| Code::Blocked.err("missing active tree"))?;
        Ok((live, self.dirty(worktree)?))
    }

    fn external_changes(&self, worktree: &Path) -> Result<Vec<RepoFileChange>> {
        self.worktree_head(worktree)?
            .ok_or_else(|| Code::Blocked.err("missing active tree"))?;
        let mut drafts = Vec::new();
        for name in self.dirty(worktree)? {
            if !safe_relative(&name) {
                return Err(Code::ExternalChange.err("review unsafe paths in the active tree"));
            }
            let path = worktree.join(&name);
            if let Some(guard) = &self.guard {
                guard.verify_node(&path)?;
            }
            let revision = match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
                Ok(m) if m.is_file() && m.len() <= MAX_BLOB => {
                    let mut opts = fs::OpenOptions::new();
                    opts.read(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                    }
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    opts.open(&path)?
                        .take(MAX_BLOB + 1)
                        .read_to_end(&mut bytes)?;
                    #[cfg(unix)]
                    let mode = {
                        use std::os::unix::fs::PermissionsExt;
                        m.permissions().mode()
                    };
                    #[cfg(not(unix))]
                    let mode = 0;
                    Some(RepoBlob {
                        content: bytes,
                        executable: mode & 0o111 != 0,
                    })
                }
                _ => {
                    return Err(
                        Code::ExternalChange.err("review special or oversized local entries first")
                    )
                }
            };
            drafts.push(RepoFileChange {
                path: name,
                before: None,
                after: revision,
            });
        }
        Ok(drafts)
    }

    /// Run the same scans on the proposed tree and its outgoing history, without
    /// advancing refs or writing to the repository. A dirty worktree is never staged.
    pub(crate) fn check_sync(
        &self,
        head: &str,
        local: Option<&str>,
        worktree: Option<&Path>,
    ) -> Result<usize> {
        let anchor = self.anchor()?;
        scan::outgoing_with(&self.git, &self.dir, anchor.as_deref(), head, &self.host)?;
        self.validate_deletions(anchor.as_deref(), head)?;
        let base = tempfile::tempdir()?;
        export_tree(&self.git, &self.dir, head, base.path(), MAX_BLOB)?;
        let changes = worktree
            .map(|w| self.external_changes(w))
            .transpose()?
            .unwrap_or_default();
        let count = changes.len();
        let changes = RepoChangeset {
            parent: Some(head.into()),
            message: "check: library".into(),
            changes,
        };
        scan::precommit_with(&changes, Some(base.path()), &self.host, local)?;
        Ok(count)
    }

    /// The approved destination and its baseline as a round starts. Local only.
    pub(crate) fn approval(&self, url: &str) -> Result<Approval> {
        let (destination, trusted) = self.recorded(url)?;
        Ok(Approval {
            url: url.to_owned(),
            destination,
            trusted,
        })
    }

    /// The network half of receiving, without the transaction lock: recognize the remote, ask
    /// for its `main` and fetch that commit to a ref of its own. It decides nothing; what comes
    /// back is only which commit was there. `None`: the remote has no `main`. A commit that is
    /// news was [`confirm`](Self::confirm)ed after it arrived.
    pub(crate) fn observe(
        &self,
        round: &RoundLock,
        approval: &Approval,
    ) -> Result<Option<String>> {
        self.recognize(round.guard(), &approval.url, &approval.destination)?;
        let Some(tip) = self.advertised(Some(round), &approval.url)? else {
            return Ok(None);
        };
        // A ref on it or above it means that the whole history below it is here. After this
        // machine's own push that ref is `main`.
        let here = [FETCHED, INCOMING]
            .iter()
            .any(|name| self.resolve(name).ok().as_ref() == Some(&tip))
            || (self.resolve(&tip).is_ok() && self.ancestor(&tip, MAIN)?);
        if !here {
            self.fetch_into(Some(round), &approval.url, FETCHED, &tip)?;
        }
        if approval.is_news(&tip) {
            self.confirm(round, approval, &tip)?;
        }
        Ok(Some(tip))
    }

    /// The approved repository still has `tip` as its `main`. What was fetched meanwhile from a
    /// remote that was replaced, reset or moved on is dropped.
    pub(crate) fn confirm(&self, round: &RoundLock, approval: &Approval, tip: &str) -> Result<()> {
        let still = || {
            self.recognize(round.guard(), &approval.url, &approval.destination)?;
            match self.advertised(Some(round), &approval.url)?.as_deref() {
                Some(now) if now == tip => Ok(()),
                Some(_) => Err(Code::PlanChanged.err("the remote moved during the fetch")),
                None => Err(missing_main()),
            }
        };
        still().inspect_err(|_| {
            let _ = self.run(&["update-ref", "-d", FETCHED], None);
        })
    }

    /// The local half: judge what [`observe`](Self::observe) brought against the head, the
    /// approval and the baseline of this moment. Only the first publication may encounter an
    /// empty, approved remote. `unchanged`: this machine found all of it in order before, and
    /// nothing those checks depend on has changed since (`service::unchanged`); it only counts
    /// when the remote, the baseline and the head are the same commit.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn receive(
        &self,
        lock: &TxLock,
        approval: &Approval,
        observed: Option<&str>,
        head: &str,
        drafts: &Drafts,
        check: &RecipientCheck<'_>,
        unchanged: bool,
    ) -> Result<Option<Incoming>> {
        self.check_lock(lock)?;
        let url = &approval.url;
        // Another baseline than the one the fetch started from says nothing about the remote
        // going back: start over instead of raising that alarm.
        if self.remote_url()?.as_ref() != Some(url)
            || self.head()?.as_deref() != Some(head)
            || self.approval(url)? != *approval
        {
            return Err(Code::PlanChanged.err("the remote record changed during the fetch"));
        }
        let Some(remote) = observed else {
            if approval.trusted.is_some() {
                return Err(missing_main());
            }
            // No incoming commit to validate the local side against. Run the
            // full publication checks before C4 considers it for activation.
            let recorded = (approval.destination.clone(), None);
            self.publication_plan(lock, recorded, head, head, check)?;
            return Ok(None);
        };
        if self.resolve(INCOMING).ok().as_deref() != Some(remote) {
            self.run(&["update-ref", INCOMING, remote], None)?;
        }
        let incoming = self.verify_incoming(
            lock,
            approval.destination.clone(),
            approval.trusted.clone(),
            Some(head),
            remote,
            drafts,
            check,
            unchanged,
        )?;
        if self.head()?.as_deref() != Some(head) {
            return Err(Code::PlanChanged.err("history changed during incoming validation"));
        }
        self.record_trusted(lock, url, remote)?;
        Ok(Some(incoming))
    }

    /// Recompute a stopped merge from the verified private ref, never from client OIDs.
    /// integrate() also checks the live destination, both parents and C2 again.
    pub(crate) fn stopped(
        &self,
        lock: &TxLock,
        url: &str,
        drafts: &Drafts,
        stamp: &str,
    ) -> Result<Incoming> {
        let stale = || Code::PlanChanged.err("source conflict changed; run sync again");
        let (destination, anchor) = self.approved(lock, url)?;
        let remote = anchor.ok_or_else(stale)?;
        let head = self.head()?.ok_or_else(stale)?;
        if self.resolve(INCOMING).ok().as_ref() != Some(&remote) {
            return Err(stale());
        }
        let base = self.common_base(&head, &remote)?;
        let merge = self.compare_entries(
            &self.entries(&base)?,
            &self.entries(&head)?,
            &self.entries(&remote)?,
            drafts,
        )?;
        let plan = Incoming {
            destination,
            join_device: None,
            local: Some(head),
            remote,
            base: Some(base),
            revisions: digest_json(drafts)?,
            note: None,
            conflicts: merge.conflicts,
            overlapping_drafts: merge.drafts,
            slips: Slips::default(),
        };
        if plan.stamp()? != stamp {
            return Err(stale());
        }
        Ok(plan)
    }

    /// A custom merge is a single, existing plaintext note. Never accept a path
    /// or bytes for a package, a deletion, a manifest or a sensitive entry here.
    pub(crate) fn merge_note(&self, plan: &mut Incoming, entry: &str, body: &str) -> Result<()> {
        let path = format!("{entry}.md");
        if !entry.starts_with("notes/")
            || !plan.conflicts.contains(entry)
            || logical_entry(&path).as_deref() != Some(entry)
            || self
                .show(plan.local().unwrap_or_default(), &path)?
                .is_none()
            || self.show(plan.remote(), &path)?.is_none()
        {
            return Err(
                Code::InvalidParams.err("custom content requires a plaintext note on both sides")
            );
        }
        plan.note = Some((path, RepoBlob::text(body)));
        Ok(())
    }
}
