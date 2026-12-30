use super::{held::Held, *};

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

    fn screen(
        &self,
        changes: &RepoChangeset,
        ledgers: &[SecretLedger],
        encrypted_values: &BTreeSet<Vec<u8>>,
    ) -> Result<()> {
        for change in &changes.changes {
            let Some(blob) = &change.after else { continue };
            let bytes = &blob.content;
            if ledgers.iter().any(|l| l.leaks_into(bytes)) {
                return Err(blocked());
            }
            if encrypted_values
                .iter()
                .filter(|v| v.len() >= 8)
                .any(|v| bytes.windows(v.len()).any(|w| w == v.as_slice()))
            {
                return Err(blocked());
            }
            for path in [self.guard.home(), self.library.library().root()] {
                let root = path.as_os_str().as_encoded_bytes();
                if !root.is_empty() && bytes.windows(root.len()).any(|w| w == root) {
                    return Err(blocked());
                }
            }
            // B9 validates binary approvals, chunks and embedded credentials.
            if change.path.starts_with("vendor/") {
                continue;
            }
            if redact::suspect(bytes).is_some() {
                return Err(blocked());
            }
            let text = std::str::from_utf8(bytes).map_err(|_| blocked())?;
            if [
                "/Users/",
                "/home/",
                "/private/",
                "/tmp/",
                "file://",
                ":\\Users\\",
            ]
            .iter()
            .any(|p| text.contains(p))
            {
                return Err(blocked());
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
        let held = Held::new(self.library)?;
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
        let mut encrypted_values: BTreeSet<Vec<u8>> = BTreeSet::new();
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
                            "技能「{}」要先给说明加上引号才能导入：选中它时带上 quote_description",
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
                        "会有更多 agent 或人格读到它，导入前读不到",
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
                            return Err(blocked());
                        }
                        let (text, chosen_encrypted) = private::connection(
                            &row,
                            fields,
                            &inventory.ledgers[ledger],
                            choice,
                            &mut private,
                        )?;
                        encrypted_values.extend(chosen_encrypted);
                        changes.changes.push(RepoFileChange {
                            path: format!("mcp/{id}.toml"),
                            before: None,
                            after: Some(RepoBlob::text(text)),
                        });
                    }
                    Content::Local => return Err(blocked()),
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
        let output = serde_json::to_vec(&preview).map_err(|_| blocked())?;
        if inventory.ledgers.iter().any(|l| l.leaks_into(&output))
            || encrypted_values
                .iter()
                .filter(|v| v.len() >= 8)
                .any(|v| output.windows(v.len()).any(|w| w == v.as_slice()))
        {
            return Err(blocked());
        }
        Ok(Prepared {
            preview,
            changes,
            private,
            vendors,
        })
    }
}
