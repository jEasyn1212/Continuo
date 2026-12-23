// The approval identifies a destination. The history anchors survive a change of
// destination, even a switch back to a previously approved URL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Destination {
    url_hash: String,
    repo_id: String,
    identity: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Trusted {
    // Keep reading A5's two fields. Legacy records require a fresh approval.
    remote: String,
    commit: String,
    #[serde(default)]
    approval: Option<Destination>,
    #[serde(default)]
    other_anchors: BTreeMap<String, String>,
    // Approved join tip, not yet a trusted baseline. Until its full history
    // passes validation, it is only an ancestry constraint.
    #[serde(default)]
    joining: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Visibility {
    Private { repository_id: String },
    Public,
    Unknown,
}

#[derive(Clone)]
pub struct RemotePlan {
    url: String,
    destination: Destination,
    binding: ConfirmationBinding,
    manual: bool,
}

impl RemotePlan {
    pub fn binding(&self) -> &ConfirmationBinding {
        &self.binding
    }
    pub fn repo_id(&self) -> &str {
        &self.destination.repo_id
    }
    /// The interface must explicitly ask the person to attest private visibility.
    pub fn needs_privacy_attestation(&self) -> bool {
        self.manual
    }
}

fn require_confirmation(binding: &ConfirmationBinding, proof: &Confirmation) -> Result<()> {
    if binding.digest()? != proof.binding() {
        return Err(Code::ConfirmationStale.err("the reviewed operation has changed"));
    }
    Ok(())
}

fn github_path(url: &str) -> Result<&str> {
    let invalid = || {
        Code::Blocked
            .err("only an existing local bare repository or a GitHub repository is supported")
    };
    let path = [
        "https://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
    ]
    .iter()
    .find_map(|prefix| url.strip_prefix(prefix))
    .ok_or_else(invalid)?;
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = path.split_once('/').ok_or_else(invalid)?;
    if [owner, repo].iter().any(|s| {
        s.is_empty()
            || matches!(*s, "." | "..")
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
    }) {
        return Err(invalid());
    }
    Ok(path)
}

/// Bound the optional GitHub visibility lookup. No prompt, no raw gh diagnostics,
/// only the stable numeric repository ID and visibility reach the parent.
fn github_visibility(slug: &str) -> Result<Visibility> {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let child = Command::new("gh")
        .args([
            "api",
            "--hostname",
            "github.com",
            &format!("repos/{slug}"),
            "--jq",
            r#"[.id,.visibility] | @tsv"#,
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/usr/bin/true")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Ok(Visibility::Unknown);
    };
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Ok(Visibility::Unknown),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Visibility::Unknown);
            }
        }
    }
    let mut value = String::new();
    if let Some(stdout) = child.stdout {
        stdout.take(128).read_to_string(&mut value)?;
    }
    match value.trim().split_once('\t') {
        Some((id, "private")) if id.parse::<u64>().is_ok() => Ok(Visibility::Private {
            repository_id: id.into(),
        }),
        Some((_, "public" | "internal")) => Ok(Visibility::Public),
        _ => Ok(Visibility::Unknown),
    }
}

fn transport_env() -> [(&'static str, &'static OsStr); 3] {
    [
        ("GIT_ASKPASS", OsStr::new("/usr/bin/true")),
        ("GIT_TERMINAL_PROMPT", OsStr::new("0")),
        ("GIT_ALLOW_PROTOCOL", OsStr::new("file:https:ssh")),
    ]
}

impl Staging {
    /// Host-owned probe, never a request parameter. The default uses gh.
    pub fn with_visibility_probe(mut self, probe: fn(&str) -> Result<Visibility>) -> Self {
        self.visibility = probe;
        self
    }

    fn remote_identity(&self, lock: &TxLock, url: &str, repo_id: &str) -> Result<Destination> {
        check_remote(url)?;
        if self.host.repo_id.as_deref().is_some_and(|id| id != repo_id) {
            return Err(Code::RepoMismatch.err("destination belongs to another library"));
        }
        let identity = if let Some(path) = local_remote(url) {
            lock.guard().verify(path)?;
            check_local_bare(url)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let meta = fs::metadata(path)?;
                digest_json(&(fs::canonicalize(path)?, meta.dev(), meta.ino()))?
            }
            #[cfg(not(unix))]
            return Err(Code::Blocked.err("local repository identity requires Unix"));
        } else {
            match (self.visibility)(github_path(url)?)? {
                Visibility::Private { repository_id } if !repository_id.is_empty() => {
                    format!("github:{repository_id}")
                }
                Visibility::Unknown => "manual".to_owned(),
                _ => return Err(Code::Blocked.err("the repository is not private")),
            }
        };
        Ok(Destination {
            url_hash: sha256_hex(url.as_bytes()),
            repo_id: repo_id.into(),
            identity,
        })
    }

    pub(crate) fn is_trusted_tip(&self, head: &str) -> Result<bool> {
        Ok(self
            .remote_record()?
            .is_some_and(|r| r.approval.is_some() && r.commit == head))
    }

    /// The approved destination as recorded on this machine: address, library and the identity of
    /// the repository behind the address. Reads no remote; a push verifies it again.
    pub(crate) fn destination(&self) -> Result<Option<String>> {
        self.remote_record()?
            .and_then(|r| r.approval)
            .map(|approval| digest_json(&approval))
            .transpose()
    }

    pub(crate) fn has_remote_record(&self) -> Result<bool> {
        self.remote_record().map(|r| r.is_some())
    }

    pub(crate) fn approved_repo(&self, lock: &TxLock, url: &str) -> Result<String> {
        self.check_lock(lock)?;
        let (destination, _) = self.approved(lock, url)?;
        Ok(destination.repo_id)
    }

    fn remote_record(&self) -> Result<Option<Trusted>> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = match options.open(self.remote_state()) {
            Ok(file) if file.metadata()?.is_file() => file,
            Ok(_) => return Err(Code::Blocked.err("invalid remote record")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        serde_json::from_reader(file)
            .map(Some)
            .map_err(|_| Code::Blocked.err("remote record is unreadable"))
    }

    fn save_remote(&self, lock: &TxLock, state: &Trusted) -> Result<()> {
        let dir = self.state_dir(lock)?;
        let mut file = tempfile::Builder::new()
            .prefix(".remote-")
            .tempfile_in(dir)?;
        file.write_all(&serde_json::to_vec_pretty(state)?)?;
        private(file.path(), 0o600)?;
        file.as_file().sync_all()?;
        file.persist(self.remote_state())
            .map_err(|e| crate::Error::from(e.error))?;
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    }

    fn install_remote(
        &self,
        lock: &TxLock,
        url: &str,
        approval: Destination,
        joining: Option<String>,
    ) -> Result<()> {
        let mut state = self.remote_record()?.unwrap_or_default();
        if state.remote != approval.url_hash {
            if !state.commit.is_empty() {
                state.other_anchors.insert(state.remote, state.commit);
            }
            state.remote = approval.url_hash.clone();
            state.commit = state
                .other_anchors
                .remove(&state.remote)
                .unwrap_or_default();
        }
        state.approval = Some(approval);
        state.joining = joining;
        self.save_remote(lock, &state)?;
        self.run(&["config", "--replace-all", "remote.origin.url", url], None)?;
        Ok(())
    }

    /// For join, discover the library ID from the isolated ref. Only objects are
    /// fetched. No branch, checkout or trust record exists until local approval.
    pub fn preview_remote(&self, lock: &TxLock, url: &str) -> Result<RemotePlan> {
        self.check_lock(lock)?;
        self.require()?;
        check_remote(url)?;
        if let Some(path) = local_remote(url) {
            lock.guard().verify(path)?;
            check_local_bare(url)?;
        } else {
            github_path(url)?;
        }
        let head = self.head()?;
        let source = match &head {
            Some(oid) => oid.clone(),
            None => self.fetch_ref(url)?,
        };
        let repo_id = self.library_id(&source)?;
        let destination = self.remote_identity(lock, url, &repo_id)?;
        let manual = destination.identity == "manual";
        let old = self.remote_record()?;
        let binding = ConfirmationBinding::new(
            if head.is_none() {
                "repo.join"
            } else {
                "repo.remote"
            },
            vec![repo_id],
            digest_json(&(&self.dir, self.remote_url()?, old))?,
            source,
            digest_json(&destination)?,
        );
        Ok(RemotePlan {
            url: url.into(),
            destination,
            binding,
            manual,
        })
    }

    /// Service presents the actual address and, for unknown visibility, the
    /// private-repository warning, and authorizes this exact binding locally.
    pub fn approve_remote(
        &self,
        lock: &TxLock,
        plan: &RemotePlan,
        proof: &Confirmation,
    ) -> Result<()> {
        let current = self.preview_remote(lock, &plan.url)?;
        require_confirmation(&current.binding, proof)?;
        if current.binding != plan.binding {
            return Err(Code::ConfirmationStale.err("remote identity changed"));
        }
        let joining =
            (current.binding.method == "repo.join").then_some(current.binding.target_version);
        self.install_remote(lock, &plan.url, current.destination, joining)
    }

    fn approved(&self, lock: &TxLock, url: &str) -> Result<(Destination, Option<String>)> {
        let blocked = || {
            Code::Blocked.err("approve the current repository on this device before synchronizing")
        };
        let record = self.remote_record()?.ok_or_else(blocked)?;
        let approval = record.approval.ok_or_else(blocked)?;
        if approval.url_hash != sha256_hex(url.as_bytes())
            || approval.url_hash != record.remote
            || self.remote_identity(lock, url, &approval.repo_id)? != approval
        {
            return Err(blocked());
        }
        if record.commit.is_empty() {
            return Ok((approval, None));
        }
        if !full_oid(&record.commit)
            || self.resolve(&record.commit).ok().as_ref() != Some(&record.commit)
        {
            return Err(Code::Blocked.err("trusted remote commit is missing"));
        }
        Ok((approval, Some(record.commit)))
    }

    fn record_trusted(&self, lock: &TxLock, url: &str, commit: &str) -> Result<()> {
        let mut state = self
            .remote_record()?
            .ok_or_else(|| Code::Blocked.err("remote approval is missing"))?;
        if state.remote != sha256_hex(url.as_bytes()) || self.remote_url()?.as_deref() != Some(url)
        {
            return Err(Code::PlanChanged.err("remote changed while recording its head"));
        }
        if state.commit == commit && state.joining.is_none() {
            return Ok(());
        }
        if !state.commit.is_empty() && !self.ancestor(&state.commit, commit)? {
            return Err(Code::PushRejected.err("remote history moved backwards"));
        }
        state.joining = None;
        state.commit = commit.into();
        self.save_remote(lock, &state)
    }

    // A rewritten URL can point at another transport or host even when the
    // configured string still matches. Check both fetch and push rewrites.
    fn check_transport(&self, url: &str) -> Result<()> {
        let rewritten = trim(self.run(&["ls-remote", "--get-url", "--", url], None)?)?;
        let args = ["config", "--get-regexp", r"^url\..*\.pushinsteadof$"];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        if !matches!(out.status.code(), Some(0 | 1))
            || rewritten != url
            || String::from_utf8_lossy(&out.stdout).lines().any(|line| {
                line.split_once(' ')
                    .is_none_or(|(_, prefix)| url.starts_with(prefix))
            })
        {
            return Err(Code::Blocked.err("Git would rewrite the approved remote address"));
        }
        Ok(())
    }

    fn advertised(&self, url: &str) -> Result<Option<String>> {
        self.check_transport(url)?;
        let output = self
            .git
            .run_env(
                &self.dir,
                &[
                    "-c",
                    "http.followRedirects=false",
                    "ls-remote",
                    "--refs",
                    "--",
                    url,
                    MAIN,
                ],
                None,
                &transport_env(),
            )
            .map_err(|_| Code::GitFailed.err("could not verify remote main"))?;
        let line = trim(output)?;
        if line.is_empty() {
            return Ok(None);
        }
        match line.split_once('\t') {
            Some((oid, MAIN)) if full_oid(oid) => Ok(Some(oid.into())),
            _ => Err(Code::GitFailed.err("unexpected remote main")),
        }
    }
}
