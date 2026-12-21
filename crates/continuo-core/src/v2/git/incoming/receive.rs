const INCOMING: &str = "refs/continuo/incoming";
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
    conflicts: BTreeSet<String>,
    overlapping_drafts: BTreeSet<String>,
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
            digest_json(&(&self.destination, choices))?,
        ))
    }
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
        let args = ["merge-base", "--is-ancestor", base, tip];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(Code::GitFailed.err("could not verify Git ancestry")),
        }
    }

    fn root_commit(&self, tip: &str) -> Result<String> {
        let root = trim(self.run(&["rev-list", "--max-parents=0", tip, "--"], None)?)?;
        if !full_oid(&root) {
            return Err(Code::RepoMismatch.err("history needs one library root"));
        }
        Ok(root)
    }

    fn common_base(&self, local: &str, remote: &str) -> Result<String> {
        if self.root_commit(local)? != self.root_commit(remote)? {
            return Err(Code::RepoMismatch.err("remote and local histories have different roots"));
        }
        let base = trim(self.run(&["merge-base", "--all", local, remote], None)?)?;
        if !full_oid(&base) {
            return Err(Code::Blocked.err("history has no unique merge base"));
        }
        Ok(base)
    }

    /// A bare, single-ref clone. No local branch, worktree, tags, tracking
    /// refs, submodules or FETCH_HEAD are touched by the fetch.
    fn fetch_ref(&self, url: &str) -> Result<String> {
        let expected = self
            .advertised(url)?
            .ok_or_else(|| Code::PushRejected.err("remote main is missing"))?;
        let refspec = format!("+{MAIN}:{INCOMING}");
        self.git
            .run_env(
                &self.dir,
                &[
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
                ],
                None,
                &transport_env(),
            )
            .map_err(|_| Code::GitFailed.err("could not fetch isolated remote main"))?;
        if self.resolve(INCOMING)? != expected {
            return Err(Code::PlanChanged.err("remote moved during fetch"));
        }
        Ok(expected)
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

    fn recipients(
        &self,
        local: Option<&str>,
        remote: Option<&str>,
        publishing: bool,
        check: &RecipientCheck<'_>,
    ) -> Result<()> {
        let mut sensitive_outgoing = false;
        if let Some(local) = local.filter(|_| publishing) {
            // Include intermediate edits reverted by a later commit. A clean tip
            // cannot make an old-generation ciphertext safe to publish.
            let range = remote.map_or_else(|| local.to_owned(), |base| format!("{base}..{local}"));
            sensitive_outgoing = !self
                .run(
                    &[
                        "rev-list",
                        "-1",
                        "--full-history",
                        &range,
                        "--",
                        "secrets/",
                        "*.age",
                    ],
                    None,
                )?
                .is_empty();
        }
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
    ) -> Result<()> {
        if self.library_id(tip)? != id {
            return Err(Code::RepoMismatch.err("library ID changed"));
        }
        scan::outgoing_with(&self.git, &self.dir, base, tip, &self.scan_host(lock, id)).map_err(
            |e| {
                // Path names and Git diagnostics from an untrusted tree can themselves
                // contain credentials. Never forward them to a client.
                if Code::RepoMismatch.is(&e) {
                    Code::RepoMismatch.err("library ID changed in history")
                } else {
                    Code::ScanRejected.err("isolated history failed the publication checks")
                }
            },
        )?;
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
        let remote = self.fetch_ref(&url)?;
        if let Some(join) = self.remote_record()?.and_then(|state| state.joining) {
            if !full_oid(&join) || !self.ancestor(&join, &remote)? {
                return Err(
                    Code::PushRejected.err("remote no longer contains the reviewed join tip")
                );
            }
        }
        if let Some(previous) = trusted.as_deref() {
            if !self.ancestor(previous, &remote)? {
                return Err(
                    Code::PushRejected.err("remote main is not a descendant of the trusted commit")
                );
            }
        }
        self.root_commit(&remote)?;
        self.validate_history(lock, &destination.repo_id, trusted.as_deref(), &remote)?;
        self.recipients(local.as_deref(), Some(&remote), false, check)?;
        let base = local
            .as_deref()
            .map(|head| self.common_base(head, &remote))
            .transpose()?;
        let mut merge = Merge::default();
        if let (Some(head), Some(base)) = (&local, &base) {
            self.validate_history(lock, &destination.repo_id, Some(base), head)?;
            merge = self.compare_entries(
                &self.entries(base)?,
                &self.entries(head)?,
                &self.entries(&remote)?,
                drafts,
            )?;
        } else if !drafts.is_empty() {
            return Err(Code::Blocked.err("preserve local drafts before joining"));
        }
        if self.approved(lock, &url)?.0 != destination
            || self.head()? != local
            || self.resolve(INCOMING)? != remote
            || self.advertised(&url)?.as_ref() != Some(&remote)
        {
            return Err(Code::PlanChanged.err("history changed during incoming validation"));
        }
        self.record_trusted(lock, &url, &remote)?;
        Ok(Incoming {
            destination,
            join_device: None,
            local,
            remote,
            base,
            revisions: digest_json(drafts)?,
            conflicts: merge.conflicts,
            overlapping_drafts: merge.drafts,
        })
    }

    fn recheck_incoming(&self, lock: &TxLock, plan: &Incoming) -> Result<()> {
        let changed = || Code::PlanChanged.err("one of the parents changed; fetch again");
        let url = self.remote_url()?.ok_or_else(changed)?;
        let (destination, trusted) = self.approved(lock, &url)?;
        if destination != plan.destination
            || trusted.as_ref() != Some(&plan.remote)
            || self.head()? != plan.local
            || self.resolve(INCOMING).ok().as_ref() != Some(&plan.remote)
            || self.advertised(&url)?.as_ref() != Some(&plan.remote)
        {
            return Err(changed());
        }
        Ok(())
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
        self.check_lock(lock)?;
        if digest_json(drafts)? != plan.revisions {
            return Err(Code::PlanChanged.err("draft revisions changed; fetch again"));
        }
        self.recheck_incoming(lock, plan)?;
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
                let changes = self.merged_changes(head, merge, choices, &left, &right)?;
                self.at("merge:prepared");
                self.recheck_incoming(lock, plan)?;
                self.build_commit(lock, &changes, None, Some(&plan.remote))?
            }
            _ => return Err(Code::Internal.err("incomplete incoming preview")),
        };
        self.validate_history(
            lock,
            &plan.destination.repo_id,
            Some(&plan.remote),
            &candidate,
        )?;
        self.at("merge:validated");
        self.recheck_incoming(lock, plan)?;
        let old = plan
            .local()
            .map(str::to_owned)
            .unwrap_or_else(|| "0".repeat(candidate.len()));
        let txn = format!(
            "verify {INCOMING} {}\nupdate {MAIN} {candidate} {old}\n",
            plan.remote
        );
        self.run(&["update-ref", "--stdin"], Some(txn.as_bytes()))
            .map_err(|_| Code::PlanChanged.err("history moved while advancing main"))?;
        Ok(candidate)
    }
}
