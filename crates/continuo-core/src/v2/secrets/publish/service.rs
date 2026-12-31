use super::*;
use std::{any::Any, cell::RefCell, rc::Rc};

thread_local! {
    static INPUT:RefCell<Option<Rc<dyn LocalInput>>>=RefCell::new(None);
}
/// The confirming host's secure input, for one call on this thread. A caller still needs a
/// matching interactive Service confirmation. Only `ask` uses it.
pub fn with_local_input<T>(input: Rc<dyn LocalInput>, call: impl FnOnce() -> T) -> T {
    struct Reset(Option<Rc<dyn LocalInput>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            INPUT.set(self.0.take());
        }
    }
    let _reset = Reset(INPUT.replace(Some(input)));
    call()
}
fn input() -> Result<Rc<dyn LocalInput>> {
    INPUT
        .with(|i| i.borrow().clone())
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("secure local input required"))
}

pub fn handler(method: &str) -> Option<Handler> {
    Some(match method {
        "device.list" | "secret.list" => Handler::Read(list),
        "device.setup" => Handler::Mutate {
            prepare: setup_prepare,
            commit: setup_commit,
        },
        "recovery.create" | "secret.set" => Handler::Typed {
            prepare,
            ask,
            commit,
        },
        "library.encrypt"
        | "secret.publish"
        | "secret.forget"
        | "device.request"
        | "device.approve"
        | "device.revoke"
        | "device.confirm_recipient" => Handler::Mutate { prepare, commit },
        _ => return None,
    })
}

fn setup_prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let v = Vault::open(ctx.env)?;
    let backend = match params["backend"].as_str() {
        Some("file") => Backend::File,
        Some("keychain") => Backend::Keychain,
        _ => return Err(Code::InvalidParams.err("choose file or keychain")),
    };
    let mut effects = Effects::none();
    effects.push(
        EffectKind::SecretDestination,
        None,
        "这台电脑的钥匙能解开发给它的全部密钥和加密内容",
    );
    Ok(Prepared {
        binding: v.setup_binding(backend)?,
        effects,
        summary: vec![
            format!("给这台电脑「{}」准备一把钥匙", v.repo.device),
            match backend {
                Backend::File => {
                    "钥匙存成本机上的一个文件，只有你的账户能读（0600）；请保护好这个账户和它的备份"
                }
                Backend::Keychain => "钥匙存进这台 Mac 的登录钥匙串",
            }
            .into(),
        ],
        details: vec![
            format!("库的标识 {}", v.repo.repo_id),
            format!("钥匙的位置 {}", backend.reference()),
        ],
        state: Box::new(backend),
    })
}

fn setup_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    let backend = *prepared
        .state
        .downcast::<Backend>()
        .map_err(|_| invalid())?;
    let proof =
        proof.ok_or_else(|| Code::NeedsLocalConfirmation.err("review key storage locally"))?;
    let public = Vault::open(ctx.env)?.setup(&tx.lock, backend, &proof)?;
    Ok(json!({"backend":backend.reference(), "fingerprint":review::fingerprint(&public)}))
}

/// Requests waiting for this library's approval, with codes and fingerprints computed from the
/// key in each request. One that is malformed has neither, and cannot be approved.
fn requests(v: &Vault<'_>, head: &str) -> Result<Vec<Value>> {
    let mut out = vec![];
    for path in v.s.files(head)?.keys() {
        let Some(id) = path
            .strip_prefix("secrets/pending/")
            .and_then(|p| p.strip_suffix(".toml"))
        else {
            continue;
        };
        let request = checked(id)
            .and_then(|_| v.bytes(head, path))
            .and_then(|b| parse::<Pending>(&b))
            .and_then(|p| Ok((p.code(&v.repo.repo_id)?, review::fingerprint(&p.public_key))))
            .ok();
        out.push(json!({
            "device": id,
            "pairing_code": request.as_ref().map(|r| &r.0),
            "fingerprint": request.as_ref().map(|r| &r.1),
        }));
    }
    Ok(out)
}

/// This device as the newest verified recipient list has it. Reads this machine's records
/// only, never the private key: a keychain would ask.
fn this_device(
    v: &Vault<'_>,
    head: &str,
    current: Option<&List>,
    review: Option<&List>,
) -> Result<Value> {
    let anchor = v.s.anchor()?;
    let (newest, other);
    let list = match (&v.state.hold, &anchor) {
        (Some(hold), _) => {
            newest = hold.as_str();
            review
        }
        (None, Some(anchor)) if anchor != head => {
            newest = anchor.as_str();
            other = v.list(newest)?;
            other.as_ref()
        }
        _ => {
            newest = head;
            current
        }
    };
    let member = match (&v.state.approved, list) {
        (Some(own), Some(list)) => list.member(&v.repo.device, &own.public),
        _ => false,
    };
    // Without one of these records this device never made or used a key.
    let state = &v.state;
    let keyed = state.backend.is_some() || state.approved.is_some() || state.request.is_some();
    let mut out = json!({
        "id": v.repo.device,
        "member": member,
        "key": keyed.then_some(v.backend),
    });
    if let Some(request) = v.state.request.as_ref().filter(|_| !member) {
        let path = format!("secrets/pending/{}.toml", v.repo.device);
        if v.s.show(newest, &path)?.is_some() {
            out["pairing_code"] = json!(request.code(&v.repo.repo_id)?);
        }
    }
    Ok(out)
}

pub(crate) fn list(ctx: &Ctx, _: &Value) -> Result<Value> {
    let v = Vault::open(ctx.env)?;
    let head = v.head()?;
    let paused = v.state.hold.is_some() || v.unsettled().is_some();
    if ctx.op.method == "device.list" {
        let review = v
            .state
            .hold
            .as_deref()
            .map(|oid| v.list(oid))
            .transpose()?
            .flatten();
        let recipients = v.list(&head)?;
        let this_device = this_device(&v, &head, recipients.as_ref(), review.as_ref())?;
        return Ok(json!({
            "recipients": recipients,
            "review": review,
            "paused": paused,
            "pending": requests(&v, &head)?,
            "this_device": this_device,
        }));
    }
    // What a publication nobody finished has put on `main` is not published yet.
    let known = v.unsettled().filter(|open| open.holds(&head));
    let manifest = v.manifest(known.map_or(&head, |open| &open.parent))?;
    let ids: Vec<_> = manifest
        .files
        .iter()
        .filter_map(|f| f.path.strip_prefix("secrets/")?.strip_suffix(".age"))
        .collect();
    Ok(
        json!({"published":ids,"local_only":manifest.local_only,"drafts":v.state.drafts.keys().collect::<Vec<_>>(),"paused":paused}),
    )
}

pub(super) struct Plan {
    pub method: &'static str,
    pub head: String,
    pub target: String,
    pub id: String,
    pub kind: String,
    pub source: Option<String>,
    pub cleanup: Option<encrypt::Cleanup>,
    pub tighten: encrypt::Tighten,
}
pub(crate) fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let policy = ctx.caller.policy();
    if !matches!(ctx.op.method, "secret.set" | "device.confirm_recipient")
        && (!policy.network || !policy.admin)
    {
        return Err(Code::PermissionDenied.err("publication requires network and device access"));
    }
    let v = Vault::open(ctx.env)?;
    let head = v.head()?;
    v.idle()?;
    let method = ctx.op.method;
    if !matches!(
        method,
        "device.request" | "recovery.create" | "device.confirm_recipient"
    ) {
        v.require_member()?;
    }
    // These labels are used for bootstrap and passphrase recovery, never
    // as the name of a local signer.
    if matches!(v.repo.device.as_str(), "init" | "recovery") && v.state.approved.is_none() {
        return Err(Code::Blocked.err("请使用可区分于初始化和恢复标记的设备名"));
    }
    let id = params["id"]
        .as_str()
        .or_else(|| params["device"].as_str())
        .unwrap_or_default()
        .to_owned();
    let kind = params["kind"].as_str().unwrap_or_default().to_owned();
    let mut target = head.clone();
    let mut source = None;
    let mut cleanup = None;
    let mut tighten = encrypt::Tighten::default();
    let mut scope = vec![v.repo.repo_id.clone(), v.repo.device.clone()];
    let mut effects = Effects::none();
    let mut summary = vec![match method {
        "library.encrypt" => format!(
            "把{}「{id}」整份加密",
            if kind == "skill" { "技能" } else { "文字" }
        ),
        "secret.set" => format!("填写密钥「{id}」；先存在这台电脑上，发布后别的设备才用得到"),
        "secret.publish" => format!(
            "把 {} 个密钥加密后推送到私有仓库：{}",
            v.state.drafts.len(),
            v.state
                .drafts
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("、")
        ),
        "secret.forget" => format!("移除密钥「{id}」，并推送到私有仓库"),
        "device.request" => format!(
            "让这台电脑「{}」申请加入能打开密钥的电脑名单",
            v.repo.device
        ),
        "device.approve" => format!("批准设备「{id}」加入；它以后能解开全部密钥和加密内容"),
        "device.revoke" => format!("撤销设备「{id}」，再为剩下的设备重新加密全部密钥和加密内容"),
        "device.confirm_recipient" => {
            "确认哪些电脑能打开密钥，以后密钥和加密内容都按这份名单加密".to_owned()
        }
        _ => format!("创建或更换恢复口令，在这台电脑「{}」上输入", v.repo.device),
    }];
    let mut details = vec![format!(
        "这台电脑叫 {}，钥匙的位置 {}",
        v.repo.device,
        v.backend.reference()
    )];
    if !id.is_empty() {
        scope.push(checked(&id)?.to_owned());
    }
    if matches!(method, "device.request" | "recovery.create") && v.state.approved.is_none() {
        if let Some(anchor) = v.s.anchor()? {
            if anchor != head && v.list(&anchor)?.is_some() {
                target = anchor;
                summary.push(
                    "按私有仓库上核验过的版本办理加入；这台电脑上没推送的改动会留着，加入后再同步时才推送"
                        .into(),
                );
                details.push(format!("私有仓库上核验过的提交 {target}"));
                details.push(format!("本机的提交 {head}"));
            }
        }
    }
    let mut destinations = vec![];
    match method {
        "library.encrypt" => {
            let data = encrypt::source(&v.s, v.env.guard(), &v.repo.repo, &head, &kind, &id)?;
            source = Some(data.digest());
            summary.push(encrypt::preview(data.tracked.is_empty()).into());
            details.push(format!("加密前的内容摘要 {}", data.digest()));
            if data.tracked.is_empty() {
                effects.push(EffectKind::Deletion, None, "推送成功后删掉这台电脑上的明文");
                for path in data.cleanup.nodes.keys() {
                    summary.push(format!("删除本机的明文 {path}"));
                    scope.push(path.clone());
                }
                cleanup = Some(data.cleanup);
            } else {
                effects.push(EffectKind::Deletion, None, sealing::REMOVES_PLAIN);
                scope.extend(data.tracked);
            }
            // The files as they were confirmed. One that changed since is skipped at the end,
            // not a reason to refuse the encryption.
            let confirmed = ctx.confirmed.and_then(|p| p.state.downcast_ref::<Plan>());
            tighten = match confirmed {
                Some(plan) => plan.tighten.clone(),
                None => encrypt::Tighten::find(v.env, &format!("{kind}s/{id}"))?,
            };
            for (path, line) in tighten.lines() {
                scope.push(path);
                summary.push(line);
            }
            destinations.push(data.path);
        }
        "device.confirm_recipient" => {
            target = v.state.hold.clone().ok_or_else(blocked)?;
            let new = v.list(&target)?.ok_or_else(blocked)?;
            v.describe_review(&new, &mut summary, &mut details)?;
            let digest = sha256_hex(&v.bytes(&target, LIST)?);
            if Some(new.generation) != params["generation"].as_u64()
                || v.state.approved.as_ref().is_some_and(|t| {
                    t.generation > new.generation
                        || (t.generation == new.generation && digest != t.list)
                })
            {
                return Err(blocked());
            }
        }
        "device.approve" => {
            let path = format!("secrets/pending/{id}.toml");
            let pending: Pending = parse(&v.bytes(&head, &path)?)?;
            summary.push(format!(
                "两边的码应为 {}，核对「{id}」屏幕上显示的码，一样才批准",
                pending.code(&v.repo.repo_id)?
            ));
            details.push(format!(
                "{id} 的公钥指纹 {}",
                review::fingerprint(&pending.public_key)
            ));
            scope.push(path);
        }
        "device.revoke" | "secret.forget" => effects.push(
            EffectKind::Deletion,
            None,
            format!("移除「{id}」，以后不再用它"),
        ),
        "secret.publish" => {
            if v.state.drafts.is_empty() {
                return Err(blocked());
            }
            destinations.extend(v.state.drafts.keys().map(|id| format!("secrets/{id}.age")));
            let ids = v.state.drafts.keys().cloned().collect();
            summary.extend(released_again(v.env, Some(&ids)));
        }
        "recovery.create" => {
            summary.push(
                "换新电脑时要靠它恢复。已经有口令的，要先输入原来的；新口令请和电脑分开保管".into(),
            );
        }
        _ => {}
    }
    if matches!(
        method,
        "device.approve" | "device.revoke" | "device.confirm_recipient" | "recovery.create"
    ) {
        summary.extend(released_again(v.env, None));
    }
    if method == "secret.forget" {
        let users = v.connections_with(&head, &id)?;
        if !users.is_empty() {
            return Err(Code::Blocked
                .err(format!(
                    "还有连接要用密钥「{id}」：{}。先从这些连接里去掉它，或者删掉这些连接，再移除密钥",
                    users.join("、")
                ))
                .details(json!({ "connections": users })));
        }
    }
    if method.starts_with("secret.") && id == "recovery-key" {
        return Err(invalid());
    }
    if let Some(list) = v.list(&target)? {
        if method == "recovery.create" && v.state.approved.is_none() {
            v.describe_review(&list, &mut summary, &mut details)?;
            summary.push(format!(
                "全部密钥和加密内容会重新加密，能解开的共 {} 方：名单上的设备、恢复口令和这台电脑",
                list.devices.len() + 2
            ));
            summary.push("请先在另一台可信设备上核对名单和详情里的指纹".into());
        } else if method != "device.confirm_recipient" && v.state.approved.is_some() {
            v.check_attribution(&list)?;
        }
        if !list.devices.is_empty() {
            summary.push(format!(
                "名单上现有的设备：{}",
                list.devices
                    .iter()
                    .map(|d| d.id.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        details.push(format!(
            "名单第 {} 代，恢复公钥指纹 {}",
            list.generation,
            review::fingerprint(&list.recovery)
        ));
        for d in &list.devices {
            details.push(format!(
                "{}，名单写着由 {} 批准，公钥指纹 {}",
                d.id,
                d.approved_by,
                review::fingerprint(&d.public_key)
            ));
        }
        if matches!(
            method,
            "device.approve" | "device.revoke" | "recovery.create"
        ) {
            destinations.extend(v.manifest(&target)?.files.into_iter().map(|item| item.path));
        }
    }
    if !destinations.is_empty() {
        summary.push(format!("会写入 {} 个加密文件：", destinations.len()));
    }
    for path in destinations {
        summary.push(path.clone());
        scope.push(path);
    }
    effects.push(
        EffectKind::SecretDestination,
        None,
        sealing::DECIDES_READERS,
    );
    let remote = if method == "secret.set" {
        None
    } else {
        Some(v.remote()?)
    };
    let before = digest_json(&(&head, &v.repo.repo, &v.original, &v.settings()?, &remote))?;
    let operations = digest_json(&(
        params, &scope, &source, &effects, &target, &summary, &details, &cleanup, &tighten,
    ))?;
    let binding = ConfirmationBinding::new(method, scope, before, &target, operations);
    Ok(Prepared {
        binding,
        summary,
        details,
        effects,
        state: Box::new(Plan {
            method,
            id,
            kind,
            source,
            cleanup,
            tighten,
            head,
            target,
        }),
    })
}

/// What the person typed, ready for the transaction. A passphrase itself never gets this far:
/// it only wraps a new recovery key, or opens the existing one.
pub(super) enum Typed {
    Value(Secret),
    /// A new recovery key: its public part, and the private part wrapped by the passphrase.
    Created(String, Vec<u8>),
    Recovered(Identity),
}

/// Ask for the value or passphrase the confirmed plan needs. The lock is held only to check
/// first, before anybody types, that the plan still stands (for a recovery passphrase with a
/// fetch, so that nobody writes down one that cannot be used), never while the person types.
/// That fetch excludes a sync round like the transaction does. Nothing is written but where the
/// key is, when `local.toml` does not say it yet ([`Vault::settings`]). `commit` checks
/// everything again.
fn ask(ctx: &Ctx, prepared: &Prepared) -> Result<Box<dyn Any>> {
    let plan: &Plan = prepared.state.downcast_ref().ok_or_else(invalid)?;
    let input = input()?;
    let list = {
        let lock = ctx.env.lock_for(ctx.op)?;
        let v = Vault::open(ctx.env)?;
        if !v.unchanged(plan, &prepared.binding)? {
            return Err(Code::PlanChanged.err("确认以后情况又变了，请重新看一遍再确认"));
        }
        if plan.method == "secret.set" {
            v.drafting(&lock)?;
            None
        } else {
            let joining = v.state.approved.is_none();
            v.fresh(&lock, &plan.head, joining.then_some(plan.target.as_str()))?;
            v.list(&plan.target)?.filter(|_| joining)
        }
    };
    Ok(Box::new(if plan.method == "secret.set" {
        let value = input.value(&plan.id).map_err(refused)?;
        if value.is_empty() {
            return Err(Code::InvalidParams.err("密钥的值是空的，没有保存"));
        }
        Typed::Value(value)
    } else if let Some(list) = list {
        let wrapped = Vault::open(ctx.env)?.bytes(&plan.target, WRAP)?;
        Typed::Recovered(envelope::recover(input.as_ref(), &wrapped, &list.recovery)?)
    } else {
        let (public, wrapped) = envelope::create(input.as_ref())?;
        Typed::Created(public, wrapped)
    }))
}

impl Vault<'_> {
    /// Whether everything `plan` was made from is still as it was.
    fn unchanged(&self, plan: &Plan, binding: &ConfirmationBinding) -> Result<bool> {
        let remote = match plan.method {
            "secret.set" => None,
            _ => Some(self.remote()?),
        };
        let now = digest_json(&(
            &plan.head,
            &self.repo.repo,
            &self.original,
            &self.settings()?,
            &remote,
        ))?;
        Ok(self.head()? == plan.head && self.idle().is_ok() && binding.before == now)
    }

    /// This device's key, when it may keep drafts: approved, with no recipient list to review.
    fn drafting(&self, lock: &TxLock) -> Result<Identity> {
        let key = self.key(lock, false)?;
        let public = key.to_public().to_string();
        let approved = self.state.approved.as_ref();
        if self.state.hold.is_some() || approved.is_none_or(|a| a.public != public) {
            return Err(blocked());
        }
        Ok(key)
    }
}

pub(crate) fn commit(
    ctx: &Ctx,
    mut tx: Tx,
    prepared: Prepared,
    proof: Option<Confirmation>,
) -> Result<Value> {
    if proof.as_ref().map(Confirmation::binding) != Some(prepared.binding.digest()?.as_str()) {
        return Err(Code::ConfirmationStale.err("confirm the current plan locally"));
    }
    let plan = prepared.state.downcast::<Plan>().map_err(|_| invalid())?;
    let typed = match tx.typed.take() {
        Some(typed) => Some(*typed.downcast::<Typed>().map_err(|_| invalid())?),
        None => None,
    };
    let mut v = Vault::open(ctx.env)?;
    let lock = &tx.lock;
    if !v.unchanged(&plan, &prepared.binding)? {
        return Err(blocked());
    }
    match plan.method {
        "secret.set" => {
            let key = v.drafting(lock)?;
            let Some(Typed::Value(value)) = typed else {
                return Err(invalid());
            };
            let cipher = envelope::encrypt(&value, &[key.to_public()])?;
            let path = format!("secrets/{}.age", plan.id);
            let base = v.s.show(&plan.head, &path)?.map(|b| sha256_hex(&b));
            v.state
                .drafts
                .insert(plan.id.clone(), Draft { base, cipher });
            v.save(lock)?;
            Ok(json!({"draft":plan.id}))
        }
        "device.confirm_recipient" => {
            let key = v.key(lock, false)?;

            if v.state.hold.as_deref() != Some(&plan.target) {
                return Err(blocked());
            }
            v.remember(&plan.target, &key.to_public().to_string(), None)?;
            v.state.hold = None;
            v.save(lock)?;
            Ok(json!({"confirmed":true}))
        }
        _ => {
            if !ctx.caller.policy().network || !ctx.caller.policy().admin {
                return Err(
                    Code::PermissionDenied.err("publication requires network and device access")
                );
            }
            v.publish(lock, &plan, typed)
        }
    }
}
