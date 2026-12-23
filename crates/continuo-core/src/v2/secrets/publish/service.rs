use super::*;
use std::{cell::RefCell, rc::Rc};

thread_local! {
    static INPUT:RefCell<Option<Rc<dyn LocalInput>>>=RefCell::new(None);
}
/// Synchronous, host-only bridge until LocalConfirmer has secure input.
/// A caller still needs a matching interactive Service confirmation.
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
pub(super) fn input() -> Result<Rc<dyn LocalInput>> {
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
        "library.encrypt"
        | "recovery.create"
        | "secret.set"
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
        "选择本机设备私钥的存放位置",
    );
    Ok(Prepared {
        binding: v.setup_binding(backend)?,
        effects,
        summary: vec![
            format!(
                "库 {}，设备 {}，密钥位置 {}",
                v.repo.repo_id,
                v.repo.device,
                backend.reference()
            ),
            match backend {
                Backend::File => "私钥将保存在本机独立文件中（0600），请保护本机账户和备份。",
                Backend::Keychain => "私钥将保存在本机登录钥匙串中。",
            }
            .into(),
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
    let paused = v.state.hold.is_some() || v.state.pending.is_some();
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
    let manifest = v.manifest(&head)?;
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
}
fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let policy = ctx.caller.policy();
    if !matches!(ctx.op.method, "secret.set" | "device.confirm_recipient")
        && (!policy.network || !policy.admin)
    {
        return Err(Code::PermissionDenied.err("publication requires network and device access"));
    }
    let v = Vault::open(ctx.env)?;
    let head = v.head()?;
    if v.state.pending.is_some() {
        return Err(blocked());
    }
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
    let mut scope = vec![v.repo.repo_id.clone(), v.repo.device.clone()];
    let mut effects = Effects::none();
    let mut summary = vec![
        format!("{method} {id}"),
        format!("设备 {}，密钥位置 {}", v.repo.device, v.backend.reference()),
    ];
    if !id.is_empty() {
        scope.push(checked(&id)?.to_owned());
    }
    if matches!(method, "device.request" | "recovery.create") && v.state.approved.is_none() {
        if let Some(anchor) = v.s.anchor()? {
            if anchor != head && v.list(&anchor)?.is_some() {
                target = anchor;
                summary.push(format!("只在已核验的远端提交 {target} 上办理入名单。本地提交 {head} 将保留，批准后再次同步才会发布。"));
            }
        }
    }
    let mut destinations = vec![];
    match method {
        "library.encrypt" => {
            let data = encrypt::source(&v.s, v.env.guard(), &v.repo.repo, &head, &kind, &id)?;
            source = Some(data.digest());
            summary.push(encrypt::preview(data.tracked.is_empty()).into());
            summary.push(format!("{}，完整内容摘要 {}", data.path, data.digest()));
            if data.tracked.is_empty() {
                effects.push(EffectKind::Deletion, None, "远端确认发布后从活跃树删除明文");
                for path in data.cleanup.nodes.keys() {
                    summary.push(format!("删除本机明文 {path}"));
                    scope.push(path.clone());
                }
                cleanup = Some(data.cleanup);
            } else {
                effects.push(EffectKind::Deletion, None, "同一提交移除原明文");
                scope.extend(data.tracked);
            }
            destinations.push(data.path);
        }
        "device.confirm_recipient" => {
            target = v.state.hold.clone().ok_or_else(blocked)?;
            let new = v.list(&target)?.ok_or_else(blocked)?;
            v.describe_review(&new, &mut summary)?;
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
                "请与申请设备核对配对码 {}，一致才批准",
                pending.code(&v.repo.repo_id)?
            ));
            summary.push(format!(
                "申请设备 {id}，公钥指纹 {}",
                review::fingerprint(&pending.public_key)
            ));
            scope.push(path);
        }
        "device.revoke" | "secret.forget" => {
            effects.push(EffectKind::Deletion, None, "移除并停止使用")
        }
        "secret.publish" => {
            if v.state.drafts.is_empty() {
                return Err(blocked());
            }
            destinations.extend(v.state.drafts.keys().map(|id| format!("secrets/{id}.age")));
        }
        "recovery.create" => {
            summary.push(
                "首次创建或更换恢复钥匙。新设备恢复需输入原口令。口令与设备分开保管。".into(),
            );
        }
        _ => {}
    }
    if method.starts_with("secret.") && id == "recovery-key" {
        return Err(invalid());
    }
    if let Some(list) = v.list(&target)? {
        if method == "recovery.create" && v.state.approved.is_none() {
            v.describe_review(&list, &mut summary)?;
            summary.push(format!("恢复将向以下 {} 个收件人重加密全部密钥和加密文件，包括恢复公钥及本机新设备。请在另一台可信设备核对名单和指纹。",list.devices.len()+2));
        } else if method != "device.confirm_recipient" && v.state.approved.is_some() {
            v.check_attribution(&list)?;
        }
        summary.push(format!(
            "名单第 {} 代，恢复公钥指纹 {}",
            list.generation,
            review::fingerprint(&list.recovery)
        ));
        for d in &list.devices {
            summary.push(format!(
                "{}，名单标注批准方 {}，公钥指纹 {}",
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
    for path in destinations {
        summary.push(path.clone());
        scope.push(path);
    }
    effects.push(
        EffectKind::SecretDestination,
        None,
        "本机核准密钥或加密内容的去向",
    );
    let remote = if method == "secret.set" {
        None
    } else {
        Some(v.remote()?)
    };
    let before = digest_json(&(&head, &v.repo.repo, &v.original, &v.config, &remote))?;
    let operations = digest_json(&(
        params, &scope, &source, &effects, &target, &summary, &cleanup,
    ))?;
    let binding = ConfirmationBinding::new(method, scope, before, &target, operations);
    Ok(Prepared {
        binding,
        summary,
        effects,
        state: Box::new(Plan {
            method,
            id,
            kind,
            source,
            cleanup,
            head,
            target,
        }),
    })
}

fn commit(ctx: &Ctx, tx: Tx, prepared: Prepared, proof: Option<Confirmation>) -> Result<Value> {
    if proof.as_ref().map(Confirmation::binding) != Some(prepared.binding.digest()?.as_str()) {
        return Err(Code::ConfirmationStale.err("confirm the current plan locally"));
    }
    let plan = prepared.state.downcast::<Plan>().map_err(|_| invalid())?;
    let mut v = Vault::open(ctx.env)?;
    let lock = &tx.lock;
    let remote = if plan.method == "secret.set" {
        None
    } else {
        Some(v.remote()?)
    };
    if v.head()? != plan.head
        || v.state.pending.is_some()
        || prepared.binding.before
            != digest_json(&(&plan.head, &v.repo.repo, &v.original, &v.config, &remote))?
    {
        return Err(blocked());
    }
    match plan.method {
        "secret.set" => {
            let key = v.key(lock, false)?;
            if v.state.hold.is_some()
                || v.state
                    .approved
                    .as_ref()
                    .is_none_or(|a| a.public != key.to_public().to_string())
            {
                return Err(blocked());
            }
            let value = input()?.value(&plan.id).map_err(|_| blocked())?;
            if value.is_empty() {
                return Err(invalid());
            }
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
            v.publish(lock, &plan)
        }
    }
}
