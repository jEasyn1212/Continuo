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

fn list(ctx: &Ctx, _: &Value) -> Result<Value> {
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
        return Ok(json!({"recipients":v.list(&head)?,"review":review,"paused":paused}));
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
}
fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let v = Vault::open(ctx.env)?;
    let head = v.head()?;
    if v.state.pending.is_some() {
        return Err(blocked());
    }
    let method = ctx.op.method;
    let id = params["id"]
        .as_str()
        .or_else(|| params["device"].as_str())
        .unwrap_or_default()
        .to_owned();
    let kind = params["kind"].as_str().unwrap_or_default().to_owned();
    let mut target = head.clone();
    let mut source = None;
    let mut scope = vec![v.repo.repo_id.clone(), v.repo.device.clone()];
    let mut effects = Effects::none();
    let mut summary = vec![
        format!("{method} {id}"),
        format!("设备 {}，密钥位置 {}", v.repo.device, v.backend.reference()),
    ];
    if !id.is_empty() {
        scope.push(checked(&id)?.to_owned());
    }
    let mut destinations = vec![];
    match method {
        "library.encrypt" => {
            let data = encrypt::source(&v.s, v.env.guard(), &v.repo.repo, &head, &kind, &id)?;
            source = Some(data.digest());
            summary.push(encrypt::preview(data.tracked.is_empty()).into());
            summary.push(format!("{}，完整内容摘要 {}", data.path, data.digest()));
            if !data.tracked.is_empty() {
                effects.push(EffectKind::Deletion, None, "同一提交移除原明文");
                scope.extend(data.tracked);
            }
            destinations.push(data.path);
        }
        "device.confirm_recipient" => {
            target = v.state.hold.clone().ok_or_else(blocked)?;
            let new = v.list(&target)?.ok_or_else(blocked)?;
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
        summary.push(format!(
            "名单第 {} 代，恢复公钥指纹 {}",
            list.generation,
            sha256_hex(list.recovery.as_bytes())
        ));
        for d in &list.devices {
            summary.push(format!(
                "{} 由 {} 批准，公钥指纹 {}",
                d.id,
                d.approved_by,
                sha256_hex(d.public_key.as_bytes())
            ));
        }
        if matches!(
            method,
            "device.approve" | "device.revoke" | "recovery.create"
        ) {
            destinations.extend(v.manifest(&head)?.files.into_iter().map(|item| item.path));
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
    let operations = digest_json(&(params, &scope, &source, &effects, &target))?;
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
            let trust = v.trust(&plan.target, &key.to_public().to_string())?;
            if v.state.hold.as_deref() != Some(&plan.target) {
                return Err(blocked());
            }
            v.state.approved = Some(trust);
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
