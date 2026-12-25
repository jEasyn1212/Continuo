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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skipped: Option<Skipped>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Visibility {
    Private {
        repository_id: String,
    },
    Public,
    /// No answer: offline, too slow, too many requests, or GitHub itself failed.
    Unreachable,
    /// There is no `gh` here that may be started. Says nothing about GitHub.
    NoProgram,
    /// `gh` is not signed in, or its sign-in is no longer accepted.
    SignedOut,
    /// GitHub answered that this account sees no such repository.
    NotVisible,
    /// An answer this build does not understand.
    Unknown,
}

impl Visibility {
    /// Why a repository that was approved by its GitHub ID could not be verified now. Nothing
    /// is fetched, applied or pushed on the strength of an earlier answer.
    fn unverified(&self) -> Option<crate::Error> {
        let (code, reason, message) = match self {
            Self::Private { repository_id } if !repository_id.is_empty() => return None,
            Self::Public => return None,
            Self::Private { .. } | Self::Unknown => (
                Code::GitFailed,
                "remote_unverified",
                "GitHub 的回答无法识别，没有核实远端仓库，请稍后重试",
            ),
            Self::Unreachable => (
                Code::GitFailed,
                "remote_unreachable",
                "连不上 GitHub，或 GitHub 暂时不受理请求，没有核实远端仓库，请稍后重试",
            ),
            Self::NoProgram => (
                Code::Blocked,
                "github_cli_missing",
                "这台电脑上没有找到能用的 gh（GitHub 命令行工具），要先安装",
            ),
            Self::SignedOut => (
                Code::Blocked,
                "github_login",
                "没有登录 GitHub，或登录已失效。请在终端运行 gh auth login 后再同步",
            ),
            Self::NotVisible => (
                Code::Blocked,
                "repository_not_visible",
                "仓库不存在，或当前账号看不到",
            ),
        };
        Some(code.err(message).details(json!({ "reason": reason })))
    }
}

#[derive(Clone)]
pub struct RemotePlan {
    url: String,
    destination: Destination,
    binding: ConfirmationBinding,
    /// Why GitHub did not confirm that the repository is private.
    unverified: Option<String>,
}

impl RemotePlan {
    pub fn binding(&self) -> &ConfirmationBinding {
        &self.binding
    }
    pub fn repo_id(&self) -> &str {
        &self.destination.repo_id
    }
    /// Why nobody but the person can say that the repository is private. The interface must
    /// then ask them to attest it.
    pub fn needs_privacy_attestation(&self) -> Option<&str> {
        self.unverified.as_deref()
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

/// What a finished `gh api` says about the repository. Its text is only looked at here.
fn github_answer(code: Option<i32>, stdout: &str, stderr: &str) -> Visibility {
    if code == Some(0) {
        return match stdout.trim().split_once('\t') {
            Some((id, "private")) if id.parse::<u64>().is_ok() => Visibility::Private {
                repository_id: id.into(),
            },
            Some((_, "public" | "internal")) => Visibility::Public,
            _ => Visibility::Unknown,
        };
    }
    if code == Some(4) {
        return Visibility::SignedOut; // `gh`'s own "sign in first"
    }
    // The message of an HTTP error ends with its status, on any line: advice may follow it.
    let status = |line: &str| -> Option<u16> {
        let (_, status) = line.trim_end().strip_suffix(')')?.rsplit_once("(HTTP ")?;
        status.parse().ok()
    };
    let mut found = stderr.lines().filter_map(status);
    let first = found.next();
    if found.any(|other| Some(other) != first) {
        return Visibility::Unknown;
    }
    let limited = || stderr.to_ascii_lowercase().contains("rate limit");
    // Without a status there was no answer, when `gh` or its HTTP client says so.
    let offline = |line: &str| {
        line.starts_with("error connecting to ") || line.contains("\"https://api.github.com/")
    };
    match first {
        Some(401) => Visibility::SignedOut,
        Some(403) if limited() => Visibility::Unreachable,
        Some(403 | 404 | 410 | 451) => Visibility::NotVisible,
        Some(429 | 500..=599) => Visibility::Unreachable,
        None if stderr.lines().any(offline) => Visibility::Unreachable,
        _ => Visibility::Unknown,
    }
}

/// Bound the optional GitHub visibility lookup. No prompt, no raw gh diagnostics,
/// only the stable numeric repository ID and visibility reach the parent.
fn github_visibility(slug: &str) -> Result<Visibility> {
    use crate::v2::{
        contract::cancel,
        git::control::{bounded, Bounds, Stopped},
        programs,
    };
    let Some(gh) = programs::find("gh") else {
        return Ok(Visibility::NoProgram);
    };
    let mut gh = std::process::Command::new(gh);
    gh.args([
        "api",
        "--hostname",
        "github.com",
        &format!("repos/{slug}"),
        "--jq",
        r#"[.id,.visibility] | @tsv"#,
    ])
    .env("PATH", programs::path())
    .env("GH_PROMPT_DISABLED", "1")
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("GIT_ASKPASS", "/usr/bin/true");
    // A failed request prints the answer's whole body as well.
    let bounds = Bounds {
        timeout: cancel::time_left(std::time::Duration::from_secs(10)),
        stdout: 128,
        truncate: true,
        stderr: 4096,
    };
    match bounded(&mut gh, None, &bounds) {
        Ok(out) => Ok(github_answer(
            out.status.code(),
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        )),
        Err(Stopped::Cancelled) => {
            Err(Code::Cancelled.err("checking the remote was cancelled"))
        }
        Err(Stopped::TimedOut) => Ok(Visibility::Unreachable),
        Err(_) => Ok(Visibility::Unknown),
    }
}

/// The first setting that would make a transfer with `url` go somewhere else, without its
/// subsection. `settings` is `git config --null --show-scope --get-regexp`.
///
/// Git treats the URL as the name of a remote, so `remote.<url>.*` applies to it. A push goes
/// to every `pushurl` of it instead of the URL. How this machine reaches the network (proxy,
/// `ssh` command) is the user's own business in their Git configuration, but nothing of that
/// belongs into the repository only Continuo writes to.
fn leads_away(url: &str, settings: &str) -> Option<String> {
    let mut fields = settings.split_terminator('\0');
    let (mut fetches, mut pushes) = (0, 0);
    while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
        let ours = matches!(scope, "local" | "worktree");
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        let (section, rest) = key.split_once('.').unwrap_or((key, ""));
        let (name, variable) = rest.rsplit_once('.').unwrap_or(("", rest));
        let away = match (section, variable) {
            ("core", "sshcommand") | ("http", _) => ours,
            ("url", "insteadof" | "pushinsteadof") => url.starts_with(value),
            ("remote", _) if name != url => false,
            ("remote", "url") => {
                fetches += 1;
                value != url || fetches > 1
            }
            ("remote", "pushurl") => {
                pushes += 1;
                value != url || pushes > 1
            }
            ("remote", "vcs") => true,
            ("remote", "proxy") => ours,
            // The program to run at the other end; for a local repository that is this machine.
            ("remote", "uploadpack" | "receivepack") => local_remote(url).is_none(),
            _ => false,
        };
        if away {
            return Some(format!("{section}.{variable}"));
        }
    }
    None
}

fn unapproved() -> crate::Error {
    Code::Blocked.err("approve the current repository on this device before synchronizing")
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
        self.identify(lock.guard(), url, repo_id)
            .map(|(found, _)| found)
    }

    /// The destination as it is now, and why GitHub did not confirm it, if it did not.
    fn identify(
        &self,
        guard: &PathGuard,
        url: &str,
        repo_id: &str,
    ) -> Result<(Destination, Option<crate::Error>)> {
        check_remote(url)?;
        if self.host.repo_id.as_deref().is_some_and(|id| id != repo_id) {
            return Err(Code::RepoMismatch.err("destination belongs to another library"));
        }
        let mut unverified = None;
        let identity = if let Some(path) = local_remote(url) {
            guard.verify(path)?;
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
            let answer = (self.visibility)(github_path(url)?)?;
            unverified = answer.unverified();
            match answer {
                Visibility::Public => {
                    return Err(Code::Blocked.err("the repository is not private"))
                }
                Visibility::Private { repository_id } if unverified.is_none() => {
                    format!("github:{repository_id}")
                }
                _ => "manual".to_owned(),
            }
        };
        let found = Destination {
            url_hash: sha256_hex(url.as_bytes()),
            repo_id: repo_id.into(),
            identity,
        };
        Ok((found, unverified))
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
            state.skipped = None;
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
            None => self.fetch_ref(lock, url)?,
        };
        let repo_id = self.library_id(&source)?;
        let (destination, unverified) = self.identify(lock.guard(), url, &repo_id)?;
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
            unverified: unverified.map(|e| e.message),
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

    /// The recorded approval of `url`, with the remote itself recognized again (network).
    fn approved(&self, lock: &TxLock, url: &str) -> Result<(Destination, Option<String>)> {
        let recorded = self.recorded(url)?;
        self.recognize(lock.guard(), url, &recorded.0)?;
        Ok(recorded)
    }

    /// The remote at `url` is still the one approved on this device (network). An answer that
    /// does not come is an error of its own; an earlier one is never used instead.
    fn recognize(&self, guard: &PathGuard, url: &str, approval: &Destination) -> Result<()> {
        let (found, unverified) = self.identify(guard, url, &approval.repo_id)?;
        if found == *approval {
            return Ok(());
        }
        // A repository a person attested to stays `manual`; one approved by its ID has to be
        // recognized by that ID every time.
        Err(match unverified {
            Some(why) if approval.identity.starts_with("github:") => why,
            _ => unapproved(),
        })
    }

    /// What this device approved for `url` and the last commit it verified there. Local only.
    fn recorded(&self, url: &str) -> Result<(Destination, Option<String>)> {
        let record = self.remote_record()?.ok_or_else(unapproved)?;
        let approval = record.approval.ok_or_else(unapproved)?;
        if approval.url_hash != sha256_hex(url.as_bytes()) || approval.url_hash != record.remote {
            return Err(unapproved());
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

    /// Git's own settings may send a transfer to another address, host or program even when
    /// the approved URL is what it is given. Every scope is read, with included files.
    fn check_transport(&self, url: &str) -> Result<()> {
        let refused = |setting: &str| {
            Code::Blocked
                .err("这台机器的 Git 设置会把内容送到没有批准的地址，已经停下")
                .details(json!({"reason": "git_settings", "setting": setting}))
        };
        let args = [
            "config",
            "--null",
            "--show-scope",
            "--get-regexp",
            r"^(core\.sshcommand$|http\.|url\.|remote\.)",
        ];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        if !matches!(out.status.code(), Some(0 | 1)) {
            return Err(failure(&args, &out));
        }
        if let Some(setting) = leads_away(url, &String::from_utf8_lossy(&out.stdout)) {
            return Err(refused(&setting));
        }
        // What Git makes of all that for reading.
        let read = trim(self.run(&["ls-remote", "--get-url", "--", url], None)?)?;
        if read != url {
            return Err(refused("url"));
        }
        Ok(())
    }

    /// A command that talks to the remote; it has to succeed.
    fn transfer(&self, git: &Git, round: Option<&RoundLock>, args: &[&str]) -> Result<Vec<u8>> {
        let out = git.transfer(&self.dir, args, &transport_env(), round)?;
        match out.status.success() {
            true => Ok(out.stdout),
            false => Err(failure(args, &out)),
        }
    }

    fn advertised(&self, round: Option<&RoundLock>, url: &str) -> Result<Option<String>> {
        self.check_transport(url)?;
        let output = self
            .transfer(
                &self.git.brief(),
                round,
                &[
                    "-c",
                    "http.followRedirects=false",
                    "ls-remote",
                    "--refs",
                    "--",
                    url,
                    MAIN,
                ],
            )
            .map_err(network_failed("could not verify remote main"))?;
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

/// Git's own words may name the remote, so only `message` is kept. A cancelled call stays one.
fn network_failed(message: &'static str) -> impl FnOnce(crate::Error) -> crate::Error {
    move |e| match Code::Cancelled.is(&e) {
        true => e,
        false => Code::GitFailed.err(message),
    }
}

#[cfg(test)]
mod visibility_tests {
    use super::{github_answer, leads_away, Visibility::*};

    #[test]
    fn settings_for_other_remotes_and_the_users_own_network_are_fine() {
        let url = "ssh://git@github.com/acme/paper.git";
        let named = |key: &str| format!("remote.{url}.{key}");
        let one = |scope: &str, key: &str, value: &str| format!("{scope}\0{key}\n{value}\0");
        for (settings, expected) in [
            (String::new(), None),
            (one("local", "remote.origin.url", "/elsewhere.git"), None),
            (one("local", "remote.backup.pushurl", "/elsewhere.git"), None),
            (one("global", "core.sshcommand", "ssh -F paper"), None),
            (one("global", "http.proxy", "http://127.0.0.1:9"), None),
            (one("global", "url.https://x/.insteadof", "gh:"), None),
            (one("global", &named("pushurl"), url), None),
            (one("local", "core.sshcommand", "ssh -F paper"), Some("core.sshcommand")),
            (one("worktree", "http.https://github.com/.proxy", "x"), Some("http.proxy")),
            (one("global", "url.https://x/.pushinsteadof", "ssh://git@"), Some("url.pushinsteadof")),
            (one("system", "url.x.insteadof", ""), Some("url.insteadof")),
            (one("global", &named("pushurl"), "/elsewhere.git"), Some("remote.pushurl")),
            (one("global", &named("pushurl"), url).repeat(2), Some("remote.pushurl")),
            (format!("global\0{}\0", named("vcs")), Some("remote.vcs")),
            (one("global", &named("receivepack"), "/bin/paper"), Some("remote.receivepack")),
        ] {
            assert_eq!(leads_away(url, &settings).as_deref(), expected, "{settings:?}");
        }
        let local = one("local", "remote./srv/paper.git.receivepack", "/bin/paper");
        assert_eq!(leads_away("/srv/paper.git", &local), None);
    }

    /// Exit codes and messages as `gh` 2.91 prints them.
    #[test]
    fn what_gh_says_is_told_apart() {
        let private = Private {
            repository_id: "42".into(),
        };
        for (code, stdout, stderr, expected) in [
            (0, "42\tprivate\n", "", private),
            (0, "42\tpublic\n", "", Public),
            (0, "42\tinternal\n", "", Public),
            (0, "", "", Unknown),
            (0, "x\tprivate\n", "", Unknown),
            (4, "", "To get started with GitHub CLI, please run:  gh auth login\n", SignedOut),
            (1, "{}", "gh: Bad credentials (HTTP 401)\n", SignedOut),
            (1, "{}", "gh: Not Found (HTTP 404)\n", NotVisible),
            (
                1,
                "{}",
                "gh: Resource protected by organization SAML enforcement. (HTTP 403)\n",
                NotVisible,
            ),
            (1, "{}", "gh: API rate limit exceeded for user ID 1. (HTTP 403)\n", Unreachable),
            (1, "{}", "gh: slow down (HTTP 429)\n", Unreachable),
            (1, "{}", "gh: Server Error (HTTP 500)\n", Unreachable),
            // A long answer is cut, and advice may follow what went wrong.
            (1, "{}", "gh: Bad credentials (HTTP 401)\nTry authenticating with:  gh auth login\n", SignedOut),
            (1, "{}", "gh: Not Found (HTTP 404)\r\n\nIs the name right?", NotVisible),
            (1, "{}", "gh: API rate limit exceeded\nfor 192.0.2.1. (HTTP 403)\nSee the docs\n", Unreachable),
            (1, "{}", "gh: Bad credentials (HTTP 401)\ngh: Not Found (HTTP 404)\n", Unknown),
            (1, "{}", "gh: I'm a teapot (HTTP 418)\n", Unknown),
            (1, "", "error connecting to api.github.com\ncheck your internet connection\n", Unreachable),
            (1, "", "invalid character '<' looking for beginning of value\n", Unknown),
            (1, "", "Get \"https://api.github.com/repos/acme/x\": dial tcp: no route\n", Unreachable),
            (1, "", "", Unknown),
        ] {
            assert_eq!(github_answer(Some(code), stdout, stderr), expected, "{stderr}");
        }
        assert_eq!(github_answer(None, "42\tprivate\n", ""), Unknown);
    }
}
