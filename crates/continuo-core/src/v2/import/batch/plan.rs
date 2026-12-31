use super::{held::Held, *};

impl Candidate {
    fn reject_secret(&mut self, owner: Option<&str>, ledgers: &[SecretLedger]) {
        let safe = |s: &str| {
            redact::suspect(s.as_bytes()).is_none()
                && !ledgers
                    .iter()
                    .any(|l| l.leaked_text(s.as_bytes()).is_some())
        };
        if !safe(&self.id) {
            self.id = format!("hidden-{}", &self.key[..8]);
        }
        for loc in &mut self.sources {
            if loc
                .source
                .locator
                .as_deref()
                .is_some_and(|s| !safe(s) || s.split('/').any(|part| !safe(part)))
            {
                loc.source.locator = None;
            }
            if !safe(&loc.source.path.to_string_lossy()) {
                loc.source.path = PathBuf::from("（路径不显示）");
            }
            if loc
                .source
                .link
                .as_ref()
                .is_some_and(|p| !safe(&p.to_string_lossy()))
            {
                loc.source.link = None;
            }
        }
        self.effects = Effects::none();
        self.secrets.clear();
        self.fields.clear();
        self.pins.clear();
        self.quote = None;
        self.unreadable = None;
        self.external = None;
        self.grant_warning = None;
        let kind = match self.kind {
            EntryKind::Mcp => "连接",
            EntryKind::Skill => "技能",
            _ => "笔记",
        };
        let why = match owner.filter(|s| is_id(s) && safe(s)) {
            Some(id) => format!("含有连接「{id}」的受保护值"),
            None => "疑似含有明文密钥".into(),
        };
        self.selectable = false;
        self.column = attention("请移除明文密钥或跳过这一项");
        self.warnings = vec![format!(
            "{kind}「{}」{why}，请移除明文密钥后重新扫描，或跳过这一项。",
            self.id
        )];
        self.suggestion = None;
    }
}

/// Keep the final cross-file and preview checks even for unselected sources.
/// Identify the connection owning the protected bytes without quoting a value.
fn check_overlap(
    bytes: &[u8],
    metadata: bool,
    ledgers: &[SecretLedger],
    protected: &BTreeMap<Vec<u8>, String>,
) -> Result<()> {
    let collision = |id: &str| {
        let name = if is_id(id)
            && !ledgers.iter().any(|l| l.leaks_into(id.as_bytes()))
            && !protected
                .keys()
                .any(|raw| !raw.is_empty() && id.as_bytes().windows(raw.len()).any(|w| w == raw))
        {
            format!("连接「{id}」")
        } else {
            "原配置里一条名称不能安全显示的连接".into()
        };
        Code::Blocked.err(format!(
            "{name}的受保护值也出现在要收进来的内容或预览里。请移除重复的明文，或将它一起加密后再收进来。"
        ))
    };
    for ledger in ledgers {
        let record = if metadata {
            ledger.leaked_text(bytes)
        } else {
            ledger.leaked_record(bytes)
        };
        if let Some(record) = record {
            let id = record.pointer.split('/').nth(2).unwrap_or_default();
            return Err(collision(id));
        }
    }
    for (value, id) in protected {
        if value.len() >= 8 && bytes.windows(value.len()).any(|w| w == value) {
            return Err(collision(id));
        }
    }
    Ok(())
}

// Only string contents can carry a captured value. JSON field names,
// delimiters and generated flags (e.g. selectable: true) are not native data.
fn check_preview(
    value: &Value,
    ledgers: &[SecretLedger],
    protected: &BTreeMap<Vec<u8>, String>,
) -> Result<()> {
    match value {
        Value::String(text) => check_overlap(text.as_bytes(), true, ledgers, protected),
        Value::Array(items) => items
            .iter()
            .try_for_each(|v| check_preview(v, ledgers, protected)),
        Value::Object(map) => map
            .iter()
            .filter(|(key, value)| match key.as_str() {
                // Closed enums, including the destination selected for a handle.
                "options" | "kind" | "origin" | "type" | "compared" | "basis" => false,
                "secrets" if value.is_object() => false,
                // Source identity is supplied by the caller, not by a native field.
                "agent" | "profile" | "persona" | "only"
                    if map.contains_key("source") || map.contains_key("basis") =>
                {
                    false
                }
                _ => true,
            })
            .try_for_each(|(_, v)| check_preview(v, ledgers, protected)),
        _ => Ok(()),
    }
}

fn add_reference(set: &mut Set, row: &Candidate, choice: &Choice) -> Result<()> {
    let id = choice.id.as_str();
    if !choice.only.is_empty() {
        let mut agents = choice.only.clone();
        agents.sort();
        set.only
            .of_mut(row.kind)
            .ok_or_else(invalid)?
            .insert(id.into(), agents);
    }
    let list = match row.kind {
        EntryKind::Mcp => &mut set.mcp,
        EntryKind::Skill => &mut set.skills,
        EntryKind::Note => {
            if set.always.iter().chain(&set.manual).any(|s| s == id)
                || set.on_demand.iter().any(|d| d.note == id)
            {
                return Err(blocked());
            }
            if row.load == Some(LoadMode::OnDemand) {
                set.on_demand.push(Demand {
                    note: id.into(),
                    when: Some(id.into()),
                });
                return Ok(());
            }
            &mut set.always
        }
        _ => return Err(invalid()),
    };
    if !list.iter().any(|s| s == id) {
        list.push(id.into())
    }
    Ok(())
}

impl Batch<'_> {
    fn occupied(&self, kind: EntryKind, id: &str) -> bool {
        let exists = |path: &str| self.library.contains(path);
        if exists(&format!("deleted/{}/{id}.toml", kind.dir())) {
            return true;
        }
        match kind {
            EntryKind::Note => {
                exists(&format!("notes/{id}.md")) || exists(&format!("notes/{id}.md.age"))
            }
            EntryKind::Skill => {
                exists(&format!("skills/{id}/SKILL.md"))
                    || exists(&format!("vendor/{id}/lock.toml"))
                    || exists(&format!("skills/{id}.tar.age"))
            }
            EntryKind::Mcp => exists(&format!("mcp/{id}.toml")),
            _ => true,
        }
    }

    fn contains_root(&self, bytes: &[u8]) -> bool {
        [self.guard.home(), self.library.library().root()]
            .iter()
            .any(|path| {
                let root = path.as_os_str().as_encoded_bytes();
                !root.is_empty() && bytes.windows(root.len()).any(|w| w == root)
            })
    }

    pub(super) fn local_path(&self, text: &str) -> bool {
        self.contains_root(text.as_bytes())
            || crate::v2::compose::home::local_marker(text)
            || crate::v2::git::scan::absolute_path(text)
    }

    fn screen(
        &self,
        changes: &RepoChangeset,
        ledgers: &[SecretLedger],
        encrypted_values: &BTreeMap<Vec<u8>, String>,
    ) -> Result<()> {
        for change in &changes.changes {
            let Some(blob) = &change.after else { continue };
            let bytes = &blob.content;
            let subject = change.path.split_once('/').and_then(|(dir, file)| {
                let (kind, id) = match dir {
                    "notes" => ("笔记", file.strip_suffix(".md")?),
                    "skills" => ("技能", file.split_once('/')?.0),
                    "mcp" => ("连接", file.strip_suffix(".toml")?),
                    _ => return None,
                };
                (is_id(id)
                    && redact::suspect(id.as_bytes()).is_none()
                    && check_overlap(id.as_bytes(), false, ledgers, encrypted_values).is_ok())
                .then_some((kind, id))
            });
            let refuse = || match subject {
                Some(("连接", id)) => private::refuse(id),
                Some((kind, id)) => Code::Blocked.err(format!(
                    "{kind}「{id}」不适合以明文保存。请移除密钥或本机路径，或跳过这一项。"
                )),
                None => blocked(),
            };
            check_overlap(bytes, false, ledgers, encrypted_values).map_err(|e| match subject {
                Some((kind, id)) => Code::Blocked.err(format!(
                    "{kind}「{id}」不能以明文保存，请先跳过这一项。{}",
                    e.message
                )),
                None => e,
            })?;
            if self.contains_root(bytes) {
                return Err(refuse());
            }
            // B9 validates binary approvals, chunks and embedded credentials.
            if change.path.starts_with("vendor/") {
                continue;
            }
            if redact::suspect(bytes).is_some() {
                return Err(refuse());
            }
            let text = std::str::from_utf8(bytes).map_err(|_| refuse())?;
            if crate::v2::compose::home::local_marker(text) {
                return Err(refuse());
            }
        }
        Ok(())
    }

    pub(super) fn plan(&self, inventory: Inventory, choices: &Selection) -> Result<Prepared> {
        let library = self.library.library();
        let mut sets = BTreeMap::<String, Set>::new();
        let mut changes = RepoChangeset {
            message: "import: reviewed native sources".into(),
            parent: Some(self.parent.into()),
            changes: vec![],
        };
        let held = Held::new(self.library, self.guard.home())?;
        let mut existing = vec![];
        let mut differences = BTreeMap::new();
        let mut items = vec![];
        let mut skipped = inventory.skipped;
        let mut effects = Effects::none();
        let mut private = PrivateInputs::default();
        let mut vendors = vec![];
        let mut incomplete = vec![];
        let mut used = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut stored = 0u64;
        let mut encrypted_values = BTreeMap::new();
        for found in inventory.found {
            let quoted = found.quoted();
            let Found {
                mut row,
                mut content,
                ..
            } = found;
            if !seen.insert(row.key.clone()) {
                return Err(invalid());
            }
            // Linked files and other agents may have been read before the
            // connection which supplied a protected value. Check all sources
            // before comparing with the library or returning any differences.
            let overlap = inventory.ledgers.iter().find_map(|ledger| match &content {
                Content::Note(text) => ledger.note_overlap(text.as_bytes()),
                Content::Package(files) => {
                    files.values().find_map(|f| ledger.note_overlap(&f.content))
                }
                // The adapter only saw handles for ambiguous arguments.
                // Check the original bytes before TOML escaping can hide a copy.
                Content::Connection(fields, index) if row.selectable => {
                    let args = fields.get("args")?;
                    crate::v2::adapter::transforms::mcp::find_secret_handles(args)
                        .into_iter()
                        .find_map(|handle| {
                            let raw = inventory.ledgers[*index].raw_value(&handle)?;
                            ledger.fragment_overlap(raw.as_bytes())
                        })
                }
                _ => None,
            });
            if let Some(record) = overlap {
                content = Content::Withheld(record.pointer.split('/').nth(2).map(str::to_owned));
            }
            let display = serde_json::to_value(&row).map_err(|_| blocked())?;
            if !matches!(content, Content::Withheld(_))
                && check_preview(&display, &inventory.ledgers, &BTreeMap::new()).is_err()
            {
                content = Content::Withheld(None);
            }
            if let Content::Withheld(owner) = &content {
                row.reject_secret(owner.as_deref(), &inventory.ledgers);
                if choices.contains_key(&row.key) {
                    return Err(Code::Blocked.err(row.warnings.join(" ")));
                }
                items.push(row);
                continue;
            }
            let mut known = held.find(&row, &content, &inventory.ledgers)?;
            if let (None, Some(files)) = (&known, &quoted) {
                known = held.find(&row, &Content::Package(files.clone()), &inventory.ledgers)?;
            }
            if let Some((id, compared)) = known {
                skipped.extend(row.sources.iter().map(|loc| Skip {
                    path: loc.source.path.clone(),
                    reason: SkipReason::Existing,
                }));
                existing.push(held.existing(row, id, compared));
                continue;
            }
            if row.column != Column::Local && self.occupied(row.kind, &row.id) {
                if !matches!(content, Content::Vendor(_)) {
                    let both = held.differences(&row, &content, &inventory.ledgers)?;
                    differences.insert(row.key.clone(), both);
                }
                // A third-party skill keeps the name its source knows it by.
                row.column = if matches!(content, Content::Vendor(_)) {
                    row.selectable = false;
                    attention("库里已经有这个技能的另一个版本，请在知识库里更新它")
                } else {
                    attention("目标已存在，请选择其他 ID，原有内容不会被覆盖")
                };
            }
            if let Some(choice) = choices.get(&row.key) {
                match quoted {
                    Some(files) if choice.quote_description => content = Content::Package(files),
                    None if !choice.quote_description => {}
                    Some(_) => {
                        return Err(Code::InvalidParams.err(format!(
                            "技能「{}」的说明要先加引号。收进来时请带上 quote_description",
                            row.id
                        )))
                    }
                    None => return Err(invalid()),
                }
                let id = &choice.id;
                if !row.selectable && row.kind == EntryKind::Mcp && !row.warnings.is_empty() {
                    return Err(Code::InvalidParams.err(row.warnings.join(" ")));
                }
                if !row.selectable
                    || !is_id(id)
                    || !is_id(&choice.set)
                    || !choice.only.iter().all(|agent| is_id(agent))
                    || choice.only.iter().collect::<BTreeSet<_>>().len() != choice.only.len()
                    || !used.insert((row.kind, id.clone()))
                    || self.occupied(row.kind, id)
                    || (row.kind != EntryKind::Mcp
                        && (!choice.secrets.is_empty() || choice.encrypt_all_secrets))
                    || (choice.encrypt
                        && !matches!(content, Content::Note(_) | Content::Package(_)))
                {
                    return Err(invalid());
                }
                let name = &choice.set;
                if !sets.contains_key(name) {
                    sets.insert(name.clone(), library.set(name)?.unwrap_or_default());
                }
                add_reference(sets.get_mut(name).ok_or_else(invalid)?, &row, choice)?;
                // Whoever confirms the batch reads which entry each effect belongs to.
                let mut own = row.effects.clone();
                let has_private_route = row.secrets.iter().any(|f| {
                    matches!(
                        choice.route_for(f),
                        Some(Destination::Encrypted | Destination::LocalOnly)
                    )
                });
                if !has_private_route
                    && !row.secrets.is_empty()
                    && row.secrets.iter().all(|f| f.uncertain)
                {
                    own.0.retain(|e| e.kind != EffectKind::SecretDestination);
                }
                if has_private_route || choice.encrypt {
                    own.push(
                        EffectKind::SecretDestination,
                        None,
                        "密钥或加密内容按你选的方式保存",
                    );
                }
                let undecided = matches!(row.column, Column::Attention { .. });
                if (undecided && name == library.common())
                    || row
                        .suggestion
                        .as_ref()
                        .is_some_and(|s| s.widened_by(choice, library.common()))
                {
                    own.push(
                        EffectKind::VisibilityExpansion,
                        None,
                        "收进来后，会有更多 agent 或配置读到它，之前读不到",
                    );
                }
                for effect in &mut own.0 {
                    effect.entry.get_or_insert_with(|| id.clone());
                }
                effects.extend(own);
                match content {
                    Content::Note(text) if choice.encrypt => {
                        private.insert(
                            format!("notes/{id}.md.age"),
                            Destination::Encrypted,
                            text.into_bytes(),
                        )?;
                    }
                    Content::Note(text) => changes.changes.push(library.put_note(id, &text)?),
                    Content::Package(files) if choice.encrypt => {
                        private.insert(
                            format!("skills/{id}.tar.age"),
                            Destination::Encrypted,
                            encrypt::pack(&files)?,
                        )?;
                    }
                    Content::Package(files) => {
                        for (file, blob) in files {
                            changes.changes.push(RepoFileChange {
                                path: format!("skills/{id}/{file}"),
                                before: None,
                                after: Some(blob),
                            });
                        }
                    }
                    Content::Vendor(import) => {
                        if id != &row.id {
                            return Err(invalid());
                        }
                        vendors.push(id.clone());
                        // An agent with its own variant is told so; the others read `default`.
                        let own = row.pins.iter().filter(|p| p.variant != "default");
                        let mut meta = library.skill_metadata(id)?.unwrap_or_default();
                        let before = meta.variants.len();
                        meta.variants
                            .extend(own.map(|p| (p.variant.clone(), p.variant.clone())));
                        if meta.variants.len() > before {
                            changes.changes.push(library.put_skill_metadata(id, &meta)?);
                        }
                        match import {
                            Import::Ready { plan, .. } => {
                                for file in plan.changes {
                                    stored = stored.saturating_add(
                                        file.after.as_ref().map_or(0, |b| b.content.len() as u64),
                                    );
                                    changes.changes.push(file);
                                }
                                if stored > self.capacity {
                                    incomplete.push(id.clone())
                                }
                            }
                            Import::Incomplete { .. } => incomplete.push(id.clone()),
                        }
                    }
                    Content::Connection(fields, ledger) => {
                        if row
                            .secrets
                            .iter()
                            .any(|f| self.library.contains(&format!("secrets/{}.age", f.key)))
                        {
                            return Err(Code::Blocked.err(format!(
                                "连接「{id}」的密钥引用已被占用，请换个名字再收进来。"
                            )));
                        }
                        let (text, chosen_encrypted) = private::connection(
                            &row,
                            fields,
                            &inventory.ledgers[ledger],
                            self.guard.home(),
                            choice,
                            &mut private,
                        )?;
                        encrypted_values
                            .extend(chosen_encrypted.into_iter().map(|v| (v, id.clone())));
                        changes.changes.push(RepoFileChange {
                            path: format!("mcp/{id}.toml"),
                            before: None,
                            after: Some(RepoBlob::text(text)),
                        });
                    }
                    Content::Withheld(_) | Content::Local => return Err(blocked()),
                }
            }
            items.push(row);
        }
        if choices.len() != used.len() {
            return Err(invalid());
        }
        if !choices.is_empty() || self.connect {
            for name in self.personas {
                if !sets.contains_key(name) && library.set(name)?.is_none() {
                    sets.insert(name.clone(), Set::default());
                }
            }
        }
        for (name, set) in sets {
            changes.changes.push(library.put_set(&name, &set)?);
        }
        let layout = self
            .layout
            .filter(|_| self.connect || !changes.changes.is_empty());
        if let Some(layout) = layout {
            changes.changes.push(layout.clone());
        }
        if !incomplete.is_empty() {
            // No partial batch, even if another item would fit.
            changes.changes.clear();
        }
        self.screen(&changes, &inventory.ledgers, &encrypted_values)?;
        let summaries = changes
            .changes
            .iter()
            .map(|c| api::RepoFileSummary {
                path: c.path.clone(),
                before: c.before.as_ref().map(|e| e.sha256.clone()),
                after: c.after.as_ref().map(|b| b.entry().sha256),
            })
            .collect();
        let before = digest_json(&(
            library.repo_id(),
            self.parent,
            self.sources,
            self.trusted,
            self.capacity,
            self.ownership,
            inventory.evidence,
            &items,
            &skipped,
            &incomplete,
        ))?;
        let operations = digest_json(&(choices, &effects, changes.digest()?, private.digest()?))?;
        let binding = ConfirmationBinding::new(
            "import.commit",
            choices
                .keys()
                .cloned()
                .chain(changes.paths().map(String::from))
                .collect(),
            before,
            self.parent,
            operations,
        );
        let preview = Preview {
            digest: binding.digest()?,
            items,
            skipped,
            existing,
            differences,
            choices: choices.clone(),
            effects,
            changes: summaries,
            incomplete,
            binding,
        };
        let output = serde_json::to_value(&preview)
            .map_err(|_| Code::Blocked.err("无法预览要收进来的内容，请重新扫描。"))?;
        check_preview(&output, &inventory.ledgers, &encrypted_values)?;
        Ok(Prepared {
            preview,
            changes,
            private,
            vendors,
        })
    }
}
