//! `state/secrets/device.json`: what this device approved, drafted and left unfinished. When it
//! cannot be read, everything that depends on it stops and says which file it is; the person
//! can have a new one made (`sync.repair`), with the damaged one kept beside it.
use super::*;

fn name(env: &ServiceEnv) -> String {
    let path = state_path(env);
    match path.strip_prefix(env.home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn damaged(env: &ServiceEnv) -> crate::Error {
    let file = name(env);
    Code::Blocked
        .err(format!(
            "本机的加密和设备记录坏了，读不出来：{file}。到「同步」页点「重建这份记录」，坏的那份会另存；有好的备份，也可以自己放回去"
        ))
        .details(json!({
            "reason": "record_damaged",
            "file": file,
            "next": "sync.repair",
            "action": "rebuild_record",
        }))
}

pub(super) fn load(env: &ServiceEnv) -> Result<(Option<Vec<u8>>, State)> {
    let bytes = identity::read(env.guard(), &state_path(env), true)?.map(|b| b.to_vec());
    let state = match &bytes {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|_| damaged(env))?,
        None => State::default(),
    };
    Ok((bytes, state))
}

pub(crate) fn is_damaged(e: &crate::Error) -> bool {
    e.details
        .as_ref()
        .is_some_and(|d| d["reason"] == "record_damaged")
}

/// A new record in place of a damaged one, as the person confirms it.
pub(crate) struct NewRecord {
    pub binding: ConfirmationBinding,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub details: Vec<String>,
    bytes: Vec<u8>,
    aside: PathBuf,
    state: State,
    /// Commits with ciphertext nobody can tell the fate of any more go off `main`, like after
    /// an operation that was given up.
    main: Option<(String, RepoChangeset)>,
}

impl NewRecord {
    pub fn plan(env: &ServiceEnv, _: &TxLock) -> Result<Self> {
        match load(env) {
            Err(e) if is_damaged(&e) => {}
            Err(e) => return Err(e),
            Ok(_) => {
                return Err(Code::NotFound
                    .err("本机的加密和设备记录没有坏，不用重建")
                    .details(json!({"next": "sync.run"})))
            }
        }
        let path = state_path(env);
        let bytes = identity::read(env.guard(), &path, true)?.ok_or_else(blocked)?;
        let bytes = bytes.to_vec();
        let digest = sha256_hex(&bytes);
        let aside = path.with_file_name(format!("device.json.damaged-{}", &digest[..12]));
        let v = Vault::with(env, None, State::default())?;
        let head = v.head()?;

        let mut state = State::default();
        let mut summary = vec![
            format!("重新建一份本机的加密和设备记录：{}", name(env)),
            format!(
                "坏的那份留着，改名叫 {}",
                aside.file_name().unwrap_or_default().to_string_lossy()
            ),
            "还没发布的密钥要重新填。已经把那个新值手写进 agent 的文件的，重建以后 Continuo 认不出它，收回放行、有新的落点来读那个文件时都不会提醒；重新填回同一个值就又认得，不要了就自己从文件里删掉".into(),
            "上次没做完的加密或设备操作按没做处理".into(),
        ];
        let mut details = vec![format!("坏的那份的内容摘要 {digest}")];

        let mut main = None;
        let mut base = head.clone();
        if let Some(anchor) = v.s.anchor()? {
            if v.s.sensitive_history(Some(&anchor), &head)? {
                base = v.s.common_base(&anchor, &head)?;
                let (changes, left) = v.s.saved_since(&base, &head, None, false)?;
                summary.push(format!(
                    "本机没推送的加密改动退回，共 {} 个文件；其他没推送的内容留下。换下来的历史另外留在这台电脑上",
                    left.len()
                ));
                if left
                    .iter()
                    .any(|p| p.ends_with(".age") && !p.starts_with("secrets/"))
                {
                    summary.push("其中的加密要是其实已经推上去了，同步会停在知识库文件夹里的原文上：核对原文后把它挪到别处，再同步一次".into());
                }
                details.extend(left.iter().map(|p| format!("退回 {p}")));
                main = Some((head.clone(), changes));
            }
        }
        // Which store holds this device's key is settled by `local.toml`, else by where it is.
        let account = digest_json(&(&v.repo.repo_id, &v.repo.device))?;
        let stored = |backend| identity::existing(env.guard(), env.paths(), backend, &account).ok();
        let key = [Backend::File, v.backend]
            .into_iter()
            .find_map(|backend| Some((backend, stored(backend)?)));
        // Its own open request: only with the key that is here, never on the word of the file.
        let request = format!("secrets/pending/{}.toml", v.repo.device);
        if let (Some((backend, key)), Some(bytes)) = (&key, v.s.show(&base, &request)?) {
            state.request = parse::<Pending>(&bytes)
                .ok()
                .filter(|r| r.public_key == key.to_public().to_string());
            state.backend = Some(*backend);
        }
        if let Some(list) = v.list(&base)? {
            let me = &v.repo.device;
            if list.devices.iter().any(|d| d.id == *me) {
                state.backend = Some(key.as_ref().map_or(v.backend, |k| k.0));
            }
            for d in list.devices.iter().filter(|d| d.approved_by == *me) {
                summary.push(format!(
                    "名单写着「{}」是这台电脑批准的。记录坏了没法自动核对，请确认是你批准过的",
                    d.id
                ));
                details.push(format!(
                    "{} 的公钥指纹 {}",
                    d.id,
                    review::fingerprint(&d.public_key)
                ));
                state.issued.insert(d.id.clone(), digest_json(d)?);
            }
            summary.push("做完再同步一次，按提示重新核对能解开密钥的设备名单".into());
        }
        let mut effects = Effects::none();
        effects.push(
            EffectKind::SecretDestination,
            None,
            "按知识库里的名单重新认可这台电脑批准过的设备",
        );
        let moved = main.as_ref().map(|(_, c)| c.digest()).transpose()?;
        let binding = ConfirmationBinding::new(
            "sync.repair",
            vec![v.repo.repo_id.clone(), "rebuild_record".into()],
            digest_json(&(&digest, &head, &v.config))?,
            &base,
            digest_json(&(&moved, &state, &summary, &details))?,
        );
        Ok(Self {
            binding,
            effects,
            summary,
            details,
            bytes,
            aside,
            state,
            main,
        })
    }

    /// Nothing is taken away before the damaged file has its copy, and the new record is
    /// written last: stopped before that, the same repair starts again.
    pub fn write(env: &ServiceEnv, lock: &TxLock, proof: &Confirmation) -> Result<Value> {
        let plan = Self::plan(env, lock)?;
        if proof.binding() != plan.binding.digest()? {
            return Err(Code::ConfirmationStale.err("记录或知识库变了，请重新核对"));
        }
        if !plan.aside.try_exists()? {
            identity::save(lock, &plan.aside, &plan.bytes, false)?;
        }
        let mut v = Vault::with(env, Some(plan.bytes), plan.state)?;
        if let Some((from, changes)) = &plan.main {
            let to = v.s.save_on_base(lock, changes)?;
            v.s.step_back(lock, from, &to)?;
        }
        v.save(lock)?;
        Ok(json!({
            "rebuilt": name(env),
            "damaged_copy": plan.aside.file_name().map(|n| n.to_string_lossy()),
            "active_changed": false,
            "next": "sync.run",
        }))
    }
}
