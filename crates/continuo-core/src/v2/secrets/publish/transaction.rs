use super::*;
use crate::v2::{
    contract::catalog::title,
    git::publish::{no_answer, unanswered},
};
use service::{Plan, Typed};
use sha2::{Digest, Sha256};

/// A crash before the commit ID is known is also recoverable. Verify the
/// parent and every changed blob rather than trusting the current main tip.
#[derive(Serialize, Deserialize)]
pub(super) struct Attempt {
    /// What the person confirmed. Absent in a record of an earlier version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) operation: Option<String>,
    pub(super) parent: String,
    // Set only when the enrollment child was built off the remote
    // independently of the local branch. Reconciliation never resets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) enrollment: Option<String>,
    remote: String,
    public: Option<String>,
    after: BTreeMap<String, Option<RepoEntry>>,
    clear_drafts: bool,
    #[serde(default)]
    pub(super) approved_id: Option<String>,
    #[serde(default)]
    cleanup: Option<encrypt::Cleanup>,
    #[serde(default, skip_serializing_if = "encrypt::Tighten::is_empty")]
    tighten: encrypt::Tighten,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    local_imports: BTreeMap<String, Vec<u8>>,
    /// A round found out how it stands, and only the person can decide what happens now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stop: Option<Stop>,
    /// The person gave it up. The record only stays to tell when it arrived nevertheless;
    /// `enrollment` names its commit then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) given_up: Option<GivenUp>,
}
type Edits = BTreeMap<String, Option<Vec<u8>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stop {
    /// It did not arrive, and commits made here later stand on it.
    BuiltOn,
    /// It arrived, and somebody took the remote back to the commit before it.
    TakenBack,
    /// It arrived, and the remote is somewhere else without it: further back, empty, or with
    /// other commits in its place. The same commit does not fit there any more.
    Replaced,
}

/// `main` goes from one commit to the other, also when that was interrupted.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct GivenUp {
    pub(super) from: String,
    pub(super) to: String,
}

impl Attempt {
    pub(super) fn title(&self) -> &str {
        self.operation.as_deref().map_or("敏感操作", title)
    }

    /// Nothing else may be built on `main` = `head`: it holds a commit nobody knows the fate of.
    /// One that has to go back would take what was built on it along, and one that arrived has
    /// not been finished here.
    pub(super) fn holds(&self, head: &str) -> bool {
        match &self.given_up {
            Some(moves) => moves.from == head && moves.to != head,
            None => self.enrollment.is_none() && self.parent != head,
        }
    }

    /// Nobody knows yet what became of it, and the person did not give it up.
    pub(super) fn open(&self) -> bool {
        self.given_up.is_none()
    }

    /// For `sync.status`.
    pub(super) fn shown(&self) -> Value {
        json!({"operation": self.operation, "title": self.title(), "stop": self.stop})
    }

    pub(super) fn unsettled(&self) -> crate::Error {
        let title = self.title();
        let said = match self.stop {
            None => format!("上次的「{title}」还没有核对出有没有推上去。联网后先同步一次，核对完再继续；不想做了，可以放弃这次操作"),
            Some(Stop::BuiltOn) => format!("上次的「{title}」没有推上去，私有仓库已经有别的改动，本机后来又在它上面保存过。放弃这次操作才能继续，后来保存的内容会留下"),
            Some(Stop::TakenBack) => format!("上次的「{title}」推上去过，后来私有仓库被退回到这次操作之前。不会自动再推，要你决定：放弃，还是再推一次"),
            Some(Stop::Replaced) => format!("上次的「{title}」推上去过，后来私有仓库变了，现在里面没有它。本机没有收尾，原来的内容都还在。放弃这次操作才能继续，需要时再重做；私有仓库要是放错了，放回去再同步一次也行"),
        };
        let mut details = json!({
            "reason": "publication_unsettled",
            "operation": self.operation,
            "next": "sync.run",
        });
        if let Some(stop) = self.stop {
            details["next"] = json!("sync.repair");
            details["action"] = json!("give_up");
            details["stop"] = json!(stop);
        }
        Code::Blocked.err(said).details(details)
    }
}

/// What the approved remote says about the attempt on record.
pub(super) enum Found {
    /// Its commit was never made here, so nothing was sent either.
    Nothing,
    /// The remote has exactly the commit that was confirmed.
    Arrived(String),
    /// The remote is where it was before. A push that got no answer may still arrive.
    Waiting(String),
    /// The remote is neither there nor has it: it went on, went back further or was replaced.
    /// A push names the commit it replaces, so none that is still on its way can arrive.
    Passed(String),
    /// It was there and is not any more. Only the person can say what that means.
    Lost(Stop),
}

/// The remote can be read and a push to it gets no answer, which is what a missing permission
/// to push looks like.
fn only_readable(e: crate::Error) -> crate::Error {
    let mut details = e.details.unwrap_or_else(|| json!({}));
    details["reason"] = json!("push_permission");
    Code::GitFailed
        .err("能从私有仓库取回，但推不上去。请检查这台电脑用的账号有没有这个仓库的推送权限；有了权限再同步一次，不想等也可以放弃这次操作")
        .details(details)
}

/// The push was answered; what was not is the question right before anything here is finished.
fn unfinished(title: &str, e: crate::Error) -> crate::Error {
    let code = match Code::Cancelled.is(&e) {
        true => Code::Cancelled,
        false => Code::GitFailed,
    };
    let mut details = no_answer(e).details.unwrap_or_else(|| json!({}));
    details["reason"] = json!("publication_unfinished");
    details["next"] = json!("sync.run");
    code.err(format!("「{title}」推上去了，但收尾前再核对私有仓库时没有问到，所以本机还没有收尾，原来的内容都还在。联网后同步一次，会接着收尾"))
        .details(details)
}

fn passed() -> crate::Error {
    Code::PushRejected.err("私有仓库已经有别的改动，这次没有推上去。先同步一次，需要时再重做")
}

impl Vault<'_> {
    pub(super) fn fresh(
        &self,
        lock: &TxLock,
        head: &str,
        enrollment_base: Option<&str>,
    ) -> Result<()> {
        let joining = enrollment_base.is_some();
        let target = enrollment_base.unwrap_or(head);
        self.current(lock)?;
        self.idle()?;
        if self.state.hold.is_some() && !(joining && self.state.approved.is_none()) {
            return Err(blocked());
        }
        let incoming = self.s.fetch_incoming(lock, &Drafts::new(), &|r| {
            if joining
                && self.state.approved.is_none()
                && r.remote == Some(target)
                && r.local == Some(head)
            {
                return Ok(());
            }
            self.check(lock, r)
        })?;
        if incoming.local() != Some(head)
            || incoming.remote() != target
            || (head == target && !incoming.conflicts().is_empty())
        {
            return Err(
                Code::PushRejected.err("synchronize and review both tips before publishing")
            );
        }
        if head != target && self.s.sensitive_history(Some(target), head)? {
            return Err(Code::Blocked.err("本机尚有未发布的密钥或密文修改，请先核对敏感历史"));
        }
        Ok(())
    }

    pub(super) fn publish(
        &mut self,
        lock: &TxLock,
        p: &Plan,
        typed: Option<Typed>,
    ) -> Result<Value> {
        let head = &p.target;
        let joining = matches!(p.method, "device.request" | "recovery.create")
            && self.state.approved.is_none();
        self.fresh(lock, &p.head, joining.then_some(head.as_str()))?;
        if joining {
            // Clear a legacy non-member pause only after a fresh verified fetch.
            self.state.hold = None;
        }
        let old = self.list(head)?;
        let key = self.key(lock, joining)?;
        let public = key.to_public().to_string();
        if !joining {
            self.require_trust(head, &key)?;
        }
        let mut edits = Edits::new();
        let mut result = json!({});
        let mut manifest = self.manifest(head)?;
        let mut approval = Some(public.clone());
        if p.method == "device.request" {
            let path = format!("secrets/pending/{}.toml", self.repo.device);
            if !joining
                || old
                    .as_ref()
                    .is_none_or(|l| l.devices.iter().any(|d| d.id == self.repo.device))
                || self.s.show(head, &path)?.is_some()
            {
                return Err(blocked());
            }
            let request = Pending {
                request_id: uuid::Uuid::new_v4(),
                public_key: public,
            };
            result["pairing_code"] = json!(request.code(&self.repo.repo_id)?);
            edits.insert(path, Some(encode(&request)?));
            // Saved with the attempt below; shown only once the request is in the library.
            self.state.request = Some(request);
            approval = None;
        } else {
            let mut list = old.clone().unwrap_or_else(|| List {
                generation: 0,
                recovery: String::new(),
                devices: vec![],
            });
            let mut recovery = None;
            match p.method {
                "recovery.create" => {
                    // `ask` decided by the same state which of the two the person typed.
                    match typed {
                        Some(Typed::Recovered(recovered)) if joining && old.is_some() => {
                            list.add(&self.repo.device, public, "recovery")?;
                            recovery = Some(recovered);
                        }
                        Some(Typed::Created(recipient, wrapped)) if !joining || old.is_none() => {
                            list.recovery = recipient;
                            edits.insert(WRAP.into(), Some(wrapped));
                            if old.is_none() {
                                list.generation = 1;
                                list.add(&self.repo.device, public, "init")?;
                            }
                        }
                        _ => return Err(invalid()),
                    }
                }
                "device.approve" => {
                    let path = format!("secrets/pending/{}.toml", p.id);
                    let req: Pending = parse(&self.bytes(head, &path)?)?;
                    req.code(&self.repo.repo_id)?;
                    list.add(&p.id, req.public_key, &self.repo.device)?;
                    edits.insert(path, None);
                }
                "device.revoke" => {
                    if p.id == self.repo.device || !list.devices.iter().any(|d| d.id == p.id) {
                        return Err(blocked());
                    }
                    list.devices.retain(|d| d.id != p.id);
                }
                "library.encrypt" => {
                    let src = encrypt::source(
                        &self.s,
                        self.env.guard(),
                        &self.repo.repo,
                        head,
                        &p.kind,
                        &p.id,
                    )?;
                    if Some(src.digest()) != p.source
                        || p.cleanup.as_ref().is_some_and(|c| {
                            c.nodes != src.cleanup.nodes || c.checkout != src.cleanup.checkout
                        })
                    {
                        return Err(Code::ExternalChange.err("source changed during encryption"));
                    }
                    result["notice"] = json!(encrypt::preview(src.tracked.is_empty()));
                    for path in src.tracked {
                        edits.insert(path, None);
                    }
                    edits.insert(
                        src.path,
                        Some(envelope::encrypt(&src.bytes, &list.keys()?)?),
                    );
                }
                "secret.publish" => {
                    let keys = list.keys()?;
                    for (id, draft) in &self.state.drafts {
                        let path = format!("secrets/{}.age", checked(id)?);
                        if id == "recovery-key"
                            || self.s.show(head, &path)?.map(|b| sha256_hex(&b)) != draft.base
                        {
                            return Err(Code::Blocked
                                .err(format!("草稿 {id} 的基线已变化，请重新核对后再发布")));
                        }
                        let data = envelope::decrypt(&draft.cipher, &key)?;
                        edits.insert(path, Some(envelope::encrypt(&data, &keys)?));
                    }
                }
                "secret.forget" => {
                    if self.state.drafts.contains_key(&p.id) {
                        return Err(blocked());
                    }
                    let path = format!("secrets/{}.age", p.id);
                    let bytes = self.bytes(head, &path)?;
                    let mut hash = Sha256::new();
                    hash.update(path.as_bytes());
                    hash.update([0, 0]);
                    hash.update(Sha256::digest(bytes));
                    let previous = format!("{:x}", hash.finalize());
                    edits.insert(path, None);
                    edits.insert(
                        format!("deleted/secrets/{}.toml", p.id),
                        Some(format!("id = {:?}\nprevious = {previous:?}\n", p.id).into_bytes()),
                    );
                }
                _ => return Err(invalid()),
            }
            if old.as_ref() != Some(&list) {
                if old.is_some() {
                    list.generation = list.generation.checked_add(1).ok_or_else(invalid)?;
                }
                let keys = list.keys()?;
                for item in &manifest.files {
                    let data = self
                        .plaintext(head, item, recovery.as_ref().unwrap_or(&key))
                        .map_err(|_| {
                            Code::Blocked.err(format!(
                                "密文条目无法验证或解密，已停止重新加密 {}",
                                item.path
                            ))
                        })?;
                    edits.insert(item.path.clone(), Some(envelope::encrypt(&data, &keys)?));
                }
                edits.insert(LIST.into(), Some(encode(&list)?));
            }
            manifest.files.retain(|i| !edits.contains_key(&i.path));
            for (path, bytes) in &edits {
                if path.ends_with(".age") && path != WRAP {
                    if let Some(b) = bytes {
                        manifest.files.push(Item {
                            path: path.clone(),
                            generation: list.generation,
                            sha256: sha256_hex(b),
                        });
                    }
                }
            }
            manifest.files.sort_by(|a, b| a.path.cmp(&b.path));
            edits.insert(MANIFEST.into(), Some(encode(&manifest)?));
            result["generation"] = json!(list.generation);
        }
        let oid = self.submit(lock, p, edits, approval)?;
        result["commit"] = json!(oid);
        if p.method == "library.encrypt" {
            self.tightened.report(&mut result);
        }
        if p.head != p.target {
            result["retained"] = json!(p.head);
            result["next"] = json!("sync.run");
        }
        Ok(result)
    }

    pub(super) fn plaintext(&self, head: &str, item: &Item, key: &Identity) -> Result<Secret> {
        let bytes = self.bytes(head, &item.path)?;
        if item.path == WRAP
            || sha256_hex(&bytes) != item.sha256
            || self
                .list(head)?
                .is_none_or(|l| l.generation != item.generation)
        {
            return Err(invalid());
        }
        let data = envelope::decrypt(&bytes, key)?;
        encrypt::verify(&item.path, &data)?;
        Ok(data)
    }

    fn submit(
        &mut self,
        lock: &TxLock,
        p: &Plan,
        edits: Edits,
        public: Option<String>,
    ) -> Result<String> {
        let files = self.s.files(&p.target)?;
        let mut changes = vec![];
        for (path, next) in edits {
            let before = self
                .s
                .show(&p.target, &path)?
                .map(|b| RepoEntry::of(&b, files.get(&path) == Some(&true)));
            let entry = next.as_ref().map(|b| RepoEntry::of(b, false));
            if before == entry {
                continue;
            }
            changes.push(RepoFileChange {
                path,
                before,
                after: next.map(|content| RepoBlob {
                    content,
                    executable: false,
                }),
            });
        }
        if changes.is_empty() {
            return Err(blocked());
        }
        let change = RepoChangeset {
            parent: Some(p.target.clone()),
            message: format!("secrets: {}", p.method),
            changes,
        };
        self.submit_changes(lock, &change, public, Some(p), BTreeMap::new())
    }

    pub(super) fn submit_changes(
        &mut self,
        lock: &TxLock,
        change: &RepoChangeset,
        public: Option<String>,
        operation: Option<&Plan>,
        local_imports: BTreeMap<String, Vec<u8>>,
    ) -> Result<String> {
        let parent = change.parent.as_deref().ok_or_else(invalid)?;
        let mut after = BTreeMap::new();
        for c in &change.changes {
            let entry = c.after.as_ref().map(RepoBlob::entry);
            if entry != c.before && after.insert(c.path.clone(), entry).is_some() {
                return Err(invalid());
            }
        }
        if after.is_empty() {
            return Err(blocked());
        }
        let separate = operation.filter(|p| p.head != parent);
        let enrollment = separate
            .map(|p| self.s.enrollment_child(lock, &p.head, change))
            .transpose()?;
        self.state.pending = Some(Attempt {
            operation: Some(operation.map_or("import.batch_commit", |p| p.method).into()),
            enrollment: enrollment.clone(),
            parent: parent.to_owned(),
            remote: self.remote()?,
            public,
            after,
            clear_drafts: operation.is_some_and(|p| p.method == "secret.publish"),
            cleanup: operation.and_then(|p| p.cleanup.clone()),
            tighten: operation.map(|p| p.tighten.clone()).unwrap_or_default(),
            approved_id: operation
                .filter(|p| p.method == "device.approve")
                .map(|p| p.id.clone()),
            local_imports,
            stop: None,
            given_up: None,
        });
        self.save(lock)?;
        let oid = match enrollment.map_or_else(|| self.s.commit(lock, change), Ok) {
            Ok(id) => id,
            Err(e) => {
                if self.head()? == parent {
                    self.state.pending = None;
                    self.save(lock)?;
                }
                return Err(e);
            }
        };
        let Err(e) = self.send(lock, &oid) else {
            self.complete(lock, &oid)?;
            return Ok(oid);
        };
        // No automatic retry. If the outcome cannot be determined, the durable intent keeps
        // install and all other publications paused until a round settles it.
        match self.look(lock) {
            // Only the answer was lost.
            Ok(Found::Arrived(_)) => {
                self.complete(lock, &oid)?;
                Ok(oid)
            }
            Ok(Found::Waiting(_)) if unanswered(&e) => Err(only_readable(e)),
            Ok(Found::Lost(stop)) => Err(self.stopped(lock, stop)?),
            Ok(found) => {
                self.withdraw(lock, &found)?;
                Err(if unanswered(&e) { passed() } else { e })
            }
            Err(_) => Err(e),
        }
    }

    /// Push exactly the attempt's commit onto its parent, and nothing else.
    fn send(&self, lock: &TxLock, child: &str) -> Result<()> {
        let parent = &self.state.pending.as_ref().ok_or_else(blocked)?.parent;
        let head = self.head()?;
        (self.s).push_candidate(lock, child, &head, None, &|r| {
            if !r.publishing || r.local != Some(child) || r.remote != Some(parent) {
                return Err(blocked());
            }
            self.verify_child(child)
        })?;
        Ok(())
    }

    fn verify_child(&self, oid: &str) -> Result<()> {
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        if pending.remote != self.remote()? || !self.attempted(pending, oid)? {
            return Err(blocked());
        }
        if let Some(key) = &pending.public {
            self.trust(oid, key)?;
        }
        Ok(())
    }

    /// Whether `oid` is the commit of the attempt, byte for byte.
    pub(super) fn attempted(&self, pending: &Attempt, oid: &str) -> Result<bool> {
        if self.s.parents(oid)? != [pending.parent.as_str()]
            || self.s.changed(&pending.parent, oid)? != pending.after.keys().cloned().collect()
        {
            return Ok(false);
        }
        let files = self.s.files(oid)?;
        for (path, expected) in &pending.after {
            if self
                .s
                .show(oid, path)?
                .map(|b| RepoEntry::of(&b, files.get(path) == Some(&true)))
                != *expected
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The commit of the attempt, when it was made: right after its parent on `main` = `head`,
    /// or beside it.
    pub(super) fn child(&self, pending: &Attempt, head: &str) -> Result<Option<String>> {
        if pending.enrollment.is_some() || pending.parent == head {
            return Ok(pending.enrollment.clone());
        }
        let range = format!("{}..{head}", pending.parent);
        let args = ["rev-list", "--first-parent", "--reverse", &range];
        let chain = Git::default().run(self.s.dir(), &args, None)?;
        let chain = String::from_utf8(chain).map_err(|_| blocked())?;
        let Some(first) = chain.lines().next() else {
            return Ok(None);
        };
        Ok(self.attempted(pending, first)?.then(|| first.to_owned()))
    }
    fn finish_cleanup(&self, lock: &TxLock, intent: &encrypt::Cleanup) -> Result<bool> {
        let root = &self.repo.repo;
        let Some(active) = self.s.worktree_head(root)? else {
            return Ok(false);
        };
        if encrypt::Cleanup::checkout(root, &active)? != intent.checkout {
            return Ok(false);
        }
        intent.finish(lock, root)
    }

    /// The remote has `child` at this moment. That it was there a moment ago proves nothing:
    /// what is finished here takes the only plain copy and the drafts away. An error leaves
    /// everything as it is, and the next round looks again.
    fn still_there(&mut self, lock: &TxLock, child: &str) -> Result<()> {
        let tip = self.s.remote_tip(lock).map_err(|e| {
            let pending = self.state.pending.as_ref();
            unfinished(pending.map_or("敏感操作", Attempt::title), e)
        })?;
        match self.judge(child, tip.as_deref())? {
            Found::Arrived(_) => Ok(()),
            Found::Lost(stop) => Err(self.stopped(lock, stop)?),
            _ => Err(self.state.pending.as_ref().ok_or_else(blocked)?.unsettled()),
        }
    }

    /// The only place that uses anything up after a publication: plain originals, drafts, and
    /// what is recorded about devices.
    fn complete(&mut self, lock: &TxLock, oid: &str) -> Result<()> {
        self.verify_child(oid)?;
        self.still_there(lock, oid)?;
        let intent = self.state.pending.as_ref().ok_or_else(blocked)?;
        if !intent.local_imports.is_empty() {
            if self.backend != Backend::Keychain {
                return Err(blocked());
            }
            let key = self.key(lock, false)?;
            if intent.public.as_deref() != Some(&key.to_public().to_string()) {
                return Err(blocked());
            }
            for (id, cipher) in &intent.local_imports {
                let account = digest_json(&(&self.repo.repo_id, &self.repo.device, checked(id)?))?;
                let value = envelope::decrypt(cipher, &key)?;
                identity::store_local(lock, &account, &value)?;
            }
        }
        let pending = self.state.pending.take().ok_or_else(blocked)?;
        // Publication is proven. Persist its outcome even when the local
        // original cannot be removed, so replay won't retry a failed cleanup.
        let cleaned = pending
            .cleanup
            .as_ref()
            .map_or(Ok(true), |intent| self.finish_cleanup(lock, intent));
        self.tightened = pending.tighten.finish(lock);
        if let Some(key) = pending.public {
            self.remember(oid, &key, pending.approved_id.as_deref())?;
        }
        if pending.clear_drafts {
            self.state.drafts.clear();
        }
        self.save(lock)?;
        // Only an encryption has something to clean.
        let published = |mut details: Value| {
            self.tightened.report(&mut details);
            details
        };
        match cleaned {
            Ok(true) => Ok(()),
            Ok(false) => Err(Code::ExternalChange
                .err("密文已发布，原文件已变化，保留本机明文待核对")
                .details(published(json!({"published":true})))),
            // Lower-level diagnostics may include native paths or file names.
            Err(e) => {
                let reason = match e.code.as_str() {
                    "blocked" | "out_of_scope" | "legacy_path_refused" => "本机文件保护检查未通过",
                    "invalid_format_v1" => "文件名或文件类型不符合要求",
                    "io_error" => "本机文件读写失败",
                    _ => "本机明文清理失败",
                };
                Err(Code::ExternalChange
                    .err(format!(
                        "密文已发布，{reason}（{}），请核对本机明文",
                        e.code
                    ))
                    .details(published(json!({"published":true,"cleanup_error":e.code}))))
            }
        }
    }

    /// Ask the approved remote what became of the attempt on record. A recipient list that
    /// changed meanwhile pauses everything that uses it, whatever the answer. An error means
    /// that the remote did not answer: any answer, also of a remote whose history does not
    /// continue the one trusted here, says what became of this one commit.
    pub(super) fn look(&mut self, lock: &TxLock) -> Result<Found> {
        self.current(lock)?;
        let head = self.head()?;
        let remote = self.remote()?;
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        let Some(child) = self.child(pending, &head)? else {
            return Ok(Found::Nothing);
        };
        // This read resolves only the outcome of a single commit. It cannot authorize a merge
        // or any publication.
        let incoming = self.s.fetch_incoming(lock, &Drafts::new(), &|r| {
            if r.publishing || r.local != Some(&head) {
                return Err(blocked());
            }
            Ok(())
        });
        let (tip, verified) = match incoming {
            Ok(incoming) => (Some(incoming.remote().to_owned()), true),
            Err(e) if Code::GitFailed.is(&e) || Code::Cancelled.is(&e) => return Err(e),
            Err(e) => (self.s.remote_tip(lock).map_err(|_| e)?, false),
        };
        let found = self.judge(&child, tip.as_deref())?;
        // The person approved another remote since. What was confirmed for the old one is not
        // sent there, but a copy of the library may have it already.
        let elsewhere = pending.remote != remote;
        let arrived = matches!(found, Found::Arrived(_));
        if let Some(tip) = tip.filter(|_| verified || elsewhere && arrived) {
            let ours = if arrived { &child } else { &pending.parent };
            if elsewhere || self.s.show(&tip, LIST)? != self.s.show(ours, LIST)? {
                self.state.hold = Some(tip);
            }
        }
        if elsewhere {
            self.state.pending.as_mut().ok_or_else(blocked)?.remote = remote;
        }
        if arrived {
            self.verify_child(&child)?;
        }
        Ok(found)
    }

    /// Whether this device saw the commit of the attempt on the approved remote. That is known
    /// from the baseline: the last commit it saw there.
    pub(super) fn seen(&self, child: &str) -> Result<bool> {
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        match self.s.anchor()? {
            Some(anchor) if pending.remote == self.remote()? => self.s.ancestor(child, &anchor),
            _ => Ok(false),
        }
    }

    /// What a remote with this `main` says about the commit of the attempt. It arrived only
    /// when it is there now, whatever was seen before.
    pub(super) fn judge(&self, child: &str, tip: Option<&str>) -> Result<Found> {
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        if tip.map_or(Ok(false), |tip| self.s.ancestor(child, tip))? {
            return Ok(Found::Arrived(child.to_owned()));
        }
        let before = pending.remote == self.remote()? && tip == Some(&pending.parent);
        Ok(match (self.seen(child)?, before) {
            (true, true) => Found::Lost(Stop::TakenBack),
            (true, false) => Found::Lost(Stop::Replaced),
            (false, true) => Found::Waiting(child.to_owned()),
            (false, false) => Found::Passed(child.to_owned()),
        })
    }

    /// Leave it to the person, and say so from now on wherever something waits for it.
    fn stopped(&mut self, lock: &TxLock, stop: Stop) -> Result<crate::Error> {
        let pending = self.state.pending.as_mut().ok_or_else(blocked)?;
        let known = pending.stop.replace(stop) == Some(stop);
        let error = pending.unsettled();
        if !known {
            self.save(lock)?;
        }
        Ok(error)
    }

    /// Back to before the attempt. Only its own commit is taken off `main`, never a remote ref
    /// or the active tree; drafts and plaintext it would have removed are still there.
    fn withdraw(&mut self, lock: &TxLock, found: &Found) -> Result<()> {
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        match found {
            Found::Waiting(child) | Found::Passed(child) if pending.enrollment.is_none() => {
                if self.head()? != *child {
                    return Err(self.stopped(lock, Stop::BuiltOn)?);
                }
                self.s.reviewed_update(child, &pending.parent)?;
            }
            _ => {}
        }
        self.state.pending = None;
        self.save(lock)
    }

    /// Finish what an interrupted publication left open, before anything else of a round. The
    /// person confirmed exactly this commit on exactly this parent: as long as the remote is
    /// still there, the same commit is pushed again (a second copy cannot arise), and nobody is
    /// asked again. `None`: nothing was open. An error leaves it open for the next round.
    pub(crate) fn settle(&mut self, lock: &TxLock) -> Result<Option<Value>> {
        let Some(pending) = &self.state.pending else {
            return Ok(None);
        };
        let mut report = json!({"operation": pending.operation, "title": pending.title()});
        if pending.given_up.is_some() {
            let undo = give_up::opposite(pending.operation.as_deref().unwrap_or_default());
            return Ok(self.let_go(lock)?.map(|child| {
                report["undo"] = json!(undo);
                report["publication"] = json!("published");
                report["commit"] = json!(child);
                report["given_up"] = json!(true);
                report
            }));
        }
        let mut found = self.look(lock)?;
        let mut refused = None;
        if let Found::Waiting(child) = &found {
            let child = child.clone();
            // The remote is back where the commit fits.
            let pending = self.state.pending.as_mut().ok_or_else(blocked)?;
            if pending.stop.take().is_some() {
                self.save(lock)?;
            }
            match self.send(lock, &child) {
                Ok(()) => found = Found::Arrived(child),
                Err(e) => {
                    found = self.look(lock).map_err(|_| e.clone())?;
                    let final_answer = [Code::PushRejected, Code::ScanRejected];
                    if matches!(found, Found::Waiting(_)) && !final_answer.iter().any(|c| c.is(&e))
                    {
                        return Err(if unanswered(&e) { only_readable(e) } else { e });
                    }
                    refused = Some(e);
                }
            }
        }
        if let Found::Lost(stop) = found {
            return Err(self.stopped(lock, stop)?);
        }
        let Found::Arrived(child) = &found else {
            self.withdraw(lock, &found)?;
            report["publication"] = json!("not_published");
            if let (Found::Waiting(_), Some(e)) = (&found, refused) {
                report["error"] = json!(e);
            }
            return Ok(Some(report));
        };
        // The remote may be further already; `main` stays known as what was confirmed.
        if self.head()? == *child {
            self.s.note_reviewed(lock, child)?;
        }
        report["publication"] = json!("published");
        report["commit"] = json!(child);
        match self.complete(lock, child) {
            Err(e) if e.details.as_ref().is_some_and(|d| d["published"] == true) => {
                report["error"] = json!(e);
            }
            other => other?,
        }
        // Like the answer of the operation, which nobody got.
        if report["operation"] == "library.encrypt" {
            self.tightened.report(&mut report);
        }
        Ok(Some(report))
    }

    /// Settle by looking only: what did not arrive is withdrawn, never sent again.
    pub fn reconcile(&mut self, lock: &TxLock) -> Result<()> {
        self.current(lock)?;
        match &self.state.pending {
            None => return Ok(()),
            Some(pending) if !pending.open() => return self.let_go(lock).map(|_| ()),
            Some(_) => {}
        }
        match self.look(lock)? {
            Found::Arrived(child) => self.complete(lock, &child),
            Found::Lost(stop) => Err(self.stopped(lock, stop)?),
            found => self.withdraw(lock, &found),
        }
    }
}
