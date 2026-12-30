//! Only a verified, confirmed child of the current remote can publish
//! ciphertext. Detached worktrees never move as a side effect of this code.
use super::{
    blocked, checked, encode, encrypt, envelope, identity, invalid, parse, refused, LIST, MANIFEST,
    WRAP,
};
use crate::{
    v2::{
        contract::{
            digest_json, sha256_hex, Changeset, Code, Confirmation, ConfirmationBinding,
            EffectKind, Effects, FileChange, NodeState, RepoBlob, RepoChangeset, RepoEntry,
            RepoFileChange, TxLock,
        },
        effects::secret_ids,
        git::{
            control::Git,
            publish::{Drafts, RecipientReview, Staging},
            scan::Host,
        },
        service::{released_again, Ctx, Handler, Prepared, ServiceEnv, Tx},
        writer::Writer,
    },
    Result,
};
use age::x25519::Identity;
use envelope::{LocalInput, Secret};
use identity::Backend;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

mod give_up;
mod import;
mod model;
mod reader;
mod record;
mod restore;
mod review;
mod sealing;
mod service;
mod transaction;
pub(crate) use give_up::GiveUp;
use model::*;
pub(super) use reader::Reader;
pub(crate) use record::{is_damaged, NewRecord};
pub(crate) use sealing::Sealing;
pub(crate) use service::{commit, list, prepare};
pub use service::{handler, with_local_input};

#[derive(Deserialize)]
struct Repo {
    repo_id: String,
    device: String,
    repo: PathBuf,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Trust {
    generation: u64,
    list: String,
    public: String,
    repo_id: String,
    remote: String,
}
#[derive(Serialize, Deserialize)]
struct Draft {
    base: Option<String>,
    #[serde(with = "crate::v2::contract::b64")]
    cipher: Vec<u8>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    backend: Option<Backend>,
    approved: Option<Trust>,
    #[serde(default)]
    reviewed_at: Option<String>,
    #[serde(default)]
    issued: BTreeMap<String, String>,
    // A different remote list pauses publication, even if content also conflicts.
    hold: Option<String>,
    pending: Option<transaction::Attempt>,
    drafts: BTreeMap<String, Draft>,
    /// This device's own pairing request, kept until it is a recipient. Its code is computed
    /// from here, never from the copy in the repository: whoever replaced the key there would
    /// otherwise see both devices agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request: Option<Pending>,
}
pub struct Vault<'a> {
    env: &'a ServiceEnv,
    s: Staging,
    repo: Repo,
    backend: Backend,
    original: Option<Vec<u8>>,
    state: State,
    config: Option<Vec<u8>>,
    /// What the publication this call finished did to native files.
    tightened: encrypt::Tightened,
}

pub(crate) const ENROLL: &str = "本机尚未加入收件人名单。请用恢复口令执行 recovery.create，或执行 device.request 后在可信设备上核对配对码并批准。本地修改会保留，加入后请再次同步。";

pub(crate) fn enrollment_steps() -> Value {
    json!({"reason":"not_recipient", "next":"recovery.create", "alternative":"device.request",
        "on_trusted_device":"device.approve", "message":ENROLL})
}

fn non_member() -> crate::Error {
    Code::Blocked.err(ENROLL).details(enrollment_steps())
}

/// Bootstrap only. C1 still requires a locally approved destination, a
/// verified history and a separate initial-checkout confirmation. No device
/// becomes trusted merely because the repository can be parsed.
pub fn review_join(s: &Staging, r: &RecipientReview<'_>) -> Result<()> {
    let oid = r.remote.ok_or_else(blocked)?;
    if r.publishing || r.sensitive_outgoing || r.local.is_some_and(|l| l != oid) {
        return Err(blocked());
    }
    if let Some(version) = &r.remote_list {
        let bytes = s.show(oid, LIST)?.ok_or_else(invalid)?;
        let list: List = parse(&bytes)?;
        list.keys()?;
        if version.generation != list.generation || version.sha256 != sha256_hex(&bytes) {
            return Err(invalid());
        }
        let recovery = s.show(oid, WRAP)?.ok_or_else(invalid)?;
        envelope::check_wrapped(&recovery)?;
    }
    Ok(())
}

impl<'a> Vault<'a> {
    pub fn open(env: &'a ServiceEnv) -> Result<Self> {
        let (original, state) = record::load(env)?;
        Self::with(env, original, state)
    }

    fn with(env: &'a ServiceEnv, original: Option<Vec<u8>>, state: State) -> Result<Self> {
        let guard = env.guard();
        let repo: Repo =
            parse(&identity::read(guard, &env.paths().repo_state(), true)?.ok_or_else(blocked)?)?;
        if !repo.repo.is_absolute() {
            return Err(invalid());
        }
        checked(&repo.device)?;
        crate::format_v1::check_header(&repo.repo_id, "common").map_err(|_| invalid())?;
        guard.verify(&repo.repo)?;
        let s = Staging::new(env.paths(), Git::default())
            .with_guard(guard.clone())
            .with_host(Host::with_roots(
                &[env.home(), env.paths().config_dir(), &repo.repo],
                Some(&repo.repo_id),
            ));
        if s.staged_repo_id()?.as_ref() != Some(&repo.repo_id) {
            return Err(Code::RepoMismatch.err("wrong library for this device"));
        }
        let config = identity::read(guard, &env.paths().local_toml(), true)?.map(|b| b.to_vec());
        if state
            .approved
            .as_ref()
            .is_some_and(|a| a.repo_id != repo.repo_id)
        {
            return Err(blocked());
        }
        let fallback = state.backend.unwrap_or(Backend::Keychain);
        let backend = match &config {
            Some(bytes) => {
                #[derive(Deserialize)]
                struct Config {
                    key: String,
                }
                let cfg: Config = parse(bytes)?;
                match cfg.key.as_str() {
                    "keychain:continuo" => fallback,
                    key if key == Backend::Keychain.reference() => Backend::Keychain,
                    key if key == Backend::File.reference() => Backend::File,
                    _ => return Err(blocked()),
                }
            }
            None => fallback,
        };
        if state.backend.is_some_and(|b| b != backend) {
            return Err(blocked());
        }
        Ok(Self {
            env,
            s,
            repo,
            backend,
            original,
            state,
            config,
            tightened: encrypt::Tightened::default(),
        })
    }
    /// For first run without a layout. Never fall back to a different
    /// device identity merely because the configured store was unavailable.
    pub fn setup_binding(&self, backend: Backend) -> Result<ConfirmationBinding> {
        if self.state.approved.is_some()
            || self.state.pending.is_some()
            || self.state.backend.is_some()
        {
            return Err(blocked());
        }
        if let Some(bytes) = &self.config {
            let t: toml::Table = parse(bytes)?;
            let reference = t.get("key").and_then(|v| v.as_str()).ok_or_else(invalid)?;
            if reference != "keychain:continuo" && reference != backend.reference() {
                return Err(blocked());
            }
        }
        Ok(ConfirmationBinding::new(
            "device.setup",
            vec![self.repo.repo_id.clone(), self.repo.device.clone()],
            digest_json(&(&self.config, &self.original, self.env.paths().config_dir()))?,
            self.head()?,
            digest_json(&backend.reference())?,
        ))
    }
    pub fn setup(
        &mut self,
        lock: &TxLock,
        backend: Backend,
        proof: &Confirmation,
    ) -> Result<String> {
        self.current(lock)?;
        if proof.binding() != Self::open(self.env)?.setup_binding(backend)?.digest()? {
            return Err(Code::ConfirmationStale.err("review device key storage again"));
        }
        self.backend = backend;
        let key = self.key(lock, true)?;
        self.state.backend = Some(backend);
        self.save(lock)?;
        Ok(key.to_public().to_string())
    }
    fn current(&self, lock: &TxLock) -> Result<()> {
        if lock.paths().config_dir() != self.env.paths().config_dir()
            || identity::read(lock.guard(), &state_path(self.env), true)?.as_deref()
                != self.original.as_ref()
        {
            return Err(Code::PlanChanged.err("device state has changed"));
        }
        Ok(())
    }
    fn save(&mut self, lock: &TxLock) -> Result<()> {
        self.current(lock)?;
        if self.state.approved.is_some() {
            self.state.backend = Some(self.backend);
        }
        let bytes = serde_json::to_vec(&self.state)?;
        identity::save(lock, &state_path(self.env), &bytes, self.original.is_some())?;
        self.original = Some(bytes);
        Ok(())
    }
    fn key(&self, lock: &TxLock, create: bool) -> Result<Identity> {
        self.current(lock)?;
        let account = digest_json(&(&self.repo.repo_id, &self.repo.device))?;
        let key = identity::load(
            lock,
            self.backend,
            &account,
            create && self.state.approved.is_none() && self.state.backend.is_none(),
        )?;
        let settings = self.settings()?;
        if let (Some(before), Some(after)) = (&self.config, settings) {
            if after != *before {
                let change = FileChange {
                    path: self.env.paths().local_toml(),
                    before: Some(NodeState::file_mode(before.clone(), 0o600)),
                    after: Some(NodeState::file_mode(after, 0o600)),
                    fragments: vec![],
                };
                Writer::new(lock.paths()).apply(
                    lock,
                    &Changeset {
                        changes: vec![change],
                        reverts: None,
                        links: Vec::new(),
                    },
                )?;
            }
        }
        Ok(key)
    }
    /// `local.toml` with the place of the key in it. An import writes a placeholder there, and
    /// the first use of the key what is meant. A plan is made for the latter, so that using the
    /// key changes nothing the plan was made from.
    fn settings(&self) -> Result<Option<Vec<u8>>> {
        let Some(text) = &self.config else {
            return Ok(None);
        };
        let mut config = std::str::from_utf8(text)
            .map_err(|_| invalid())?
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| invalid())?;
        if config.get("key").and_then(|k| k.as_str()) != Some("keychain:continuo") {
            return Ok(Some(text.clone()));
        }
        config["key"] = toml_edit::value(self.backend.reference());
        Ok(Some(config.to_string().into_bytes()))
    }
    fn head(&self) -> Result<String> {
        self.s.head()?.ok_or_else(blocked)
    }
    fn remote(&self) -> Result<String> {
        let url = Git::default()
            .run(
                self.s.dir(),
                &["config", "--get", "remote.origin.url"],
                None,
            )
            .map_err(|_| blocked())?;
        Ok(sha256_hex(&url))
    }
    fn bytes(&self, head: &str, path: &str) -> Result<Vec<u8>> {
        self.s.show(head, path)?.ok_or_else(invalid)
    }
    fn list(&self, head: &str) -> Result<Option<List>> {
        let Some(data) = self.s.show(head, LIST)? else {
            return Ok(None);
        };
        let list: List = parse(&data)?;
        list.keys()?;
        Ok(Some(list))
    }
    fn manifest(&self, head: &str) -> Result<Manifest> {
        let Some(data) = self.s.show(head, MANIFEST)? else {
            if self.list(head)?.is_some() {
                return Err(invalid());
            }
            return Ok(Manifest::default());
        };
        parse(&data)
    }
    /// The connections of the library that ask for the secret `id`.
    fn connections_with(&self, head: &str, id: &str) -> Result<Vec<String>> {
        let files = self.s.files(head)?;
        let all = files.keys().filter_map(|path| {
            let name = path.strip_prefix("mcp/")?.strip_suffix(".toml")?;
            Some((path, name))
        });
        let mut out = Vec::new();
        for (path, name) in all {
            let fields: Value = parse(&self.bytes(head, path)?)?;
            if secret_ids(&fields).contains(id) {
                out.push(name.to_owned());
            }
        }
        Ok(out)
    }
    fn trust(&self, head: &str, public: &str) -> Result<Trust> {
        let list = self.list(head)?.ok_or_else(blocked)?;
        if !list.member(&self.repo.device, public) {
            return Err(blocked());
        }
        Ok(Trust {
            generation: list.generation,
            list: sha256_hex(&self.bytes(head, LIST)?),
            public: public.into(),
            repo_id: self.repo.repo_id.clone(),
            remote: self.remote()?,
        })
    }
    fn require_trust(&self, head: &str, key: &Identity) -> Result<()> {
        if self.state.hold.is_some()
            || self.unsettled().is_some()
            || Some(&self.trust(head, &key.to_public().to_string())?)
                != self.state.approved.as_ref()
        {
            return Err(blocked());
        }
        Ok(())
    }

    /// The publication whose outcome nobody knows. One the person gave up is none, once `main`
    /// is back.
    fn unsettled(&self) -> Option<&transaction::Attempt> {
        let held = |p: &transaction::Attempt| self.head().map_or(true, |head| p.holds(&head));
        self.state.pending.as_ref().filter(|p| p.open() || held(p))
    }

    pub(crate) fn idle(&self) -> Result<()> {
        match self.unsettled() {
            Some(open) => Err(open.unsettled()),
            None => Ok(()),
        }
    }

    /// Check the last verified remote even when main is still on an
    /// older generation. Fetch remains available to a joining device.
    pub(crate) fn require_member(&self) -> Result<()> {
        if self.state.approved.is_none() {
            if let Some(oid) = self.s.anchor()? {
                if let Some(list) = self.list(&oid)? {
                    if !list.devices.iter().any(|d| d.id == self.repo.device) {
                        return Err(non_member());
                    }
                    return Err(Code::Blocked
                        .err("先同步并在本机核对收件人名单，再发布修改")
                        .details(json!({"reason":"recipient_confirmation","next":"sync.run"})));
                }
            }
        }
        Ok(())
    }

    /// Pass this to C1 for ordinary fetch/integrate/push. A changed or
    /// removed device freezes new ciphertext before C1 compares entries.
    /// After local confirmation, reopen the Vault and fetch a new plan.
    pub fn check(&self, lock: &TxLock, r: &RecipientReview<'_>) -> Result<()> {
        self.current(lock)?;
        self.idle()?;
        let approved = &self.state.approved;
        if r.remote.is_none() && approved.is_some() {
            return Err(nothing_there());
        }
        if r.sensitive_outgoing {
            return Err(blocked());
        }
        if r.remote_list.is_none()
            && r.local_list.is_none()
            && approved.is_none()
            && self.state.hold.is_none()
        {
            return Ok(());
        }
        let remote = r.remote.ok_or_else(blocked)?;
        if let Some(old) = approved {
            if self.trust(remote, &old.public).ok().as_ref() == Some(old)
                && self.state.hold.is_none()
            {
                if r.local_list == r.remote_list
                    || (!r.publishing
                        && r.local_list
                            .as_ref()
                            .is_none_or(|l| l.generation < old.generation))
                {
                    // Merging a local sensitive commit into a new generation
                    // would retain the old ciphertext in the parent history.
                    if !r.publishing {
                        if let Some(local) = r.local.filter(|&l| l != remote) {
                            if self.s.sensitive_history(Some(remote), local)? {
                                return Err(blocked());
                            }
                        }
                    }
                    return Ok(());
                }
            }
        }
        // Non-members cannot authorize a list yet. Only hold a candidate
        // for confirmation once a pairing response actually names us.
        if approved.is_none()
            && self
                .list(remote)?
                .is_some_and(|l| !l.devices.iter().any(|d| d.id == self.repo.device))
        {
            if r.publishing {
                return Err(non_member());
            }
            envelope::check_wrapped(&self.bytes(remote, WRAP)?)?;
            return Ok(());
        }
        if !r.publishing {
            let mut latest = Self::open(self.env)?;
            latest.state.hold = Some(remote.to_owned());
            latest.save(lock)?;
            let listed = self
                .list(remote)?
                .is_some_and(|l| l.devices.iter().any(|d| d.id == self.repo.device));
            if approved.is_none() || listed {
                if let Some(list) = &r.remote_list {
                    return Err(Code::Blocked.err("请在本机核对新收件人名单，确认后再次同步")
                        .details(json!({"reason":"recipient_confirmation","next":"device.confirm_recipient","generation":list.generation})));
                }
            }
        }
        Err(blocked())
    }
}

/// The approved repository has no history, and this machine knows a recipient list from one.
/// The list can only be checked against a history that has it, so nothing starts anew here.
fn nothing_there() -> crate::Error {
    Code::Blocked
        .err("私有仓里什么都没有，而这台电脑记着以前那个私有仓的收件人名单，所以不往空仓里推，再批准一次这个空仓也不行。请重新设置私有仓：换回原来那个，或者换成它的一份完整副本，再同步一次。原来那个没了、也没有副本的，这一版还做不到在空仓里重新开始，本机的内容都还在")
        .details(json!({"reason": "remote_empty", "next": "repo.remote"}))
}

/// The record of a publication whose outcome is not known. Reads nothing else.
fn open_attempt(env: &ServiceEnv) -> Result<Option<transaction::Attempt>> {
    Ok(record::load(env)?.1.pending)
}

/// The publication nobody knows the fate of, for `sync.status`; `stop` when only the person can
/// go on with it.
pub(crate) fn unfinished(env: &ServiceEnv) -> Result<Option<Value>> {
    Ok(open_attempt(env)?.filter(|p| p.open()).map(|p| p.shown()))
}

/// Whether a round has a publication to [`settle`](Vault::settle).
pub(crate) fn interrupted(env: &ServiceEnv) -> Result<bool> {
    open_attempt(env).map(|open| open.is_some())
}

/// Refuse to build on `main` = `head` while it holds a publication whose outcome is not known.
pub(crate) fn settled(env: &ServiceEnv, head: &str) -> Result<()> {
    match open_attempt(env)?.filter(|open| open.holds(head)) {
        Some(open) => Err(open.unsettled()),
        None => Ok(()),
    }
}

fn state_path(env: &ServiceEnv) -> PathBuf {
    env.paths().state().join("secrets/device.json")
}
