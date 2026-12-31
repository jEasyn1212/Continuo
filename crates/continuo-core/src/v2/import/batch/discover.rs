use super::*;
use crate::v2::{
    adapter::{host::AdapterStatus, transforms::marked},
    effects::{note_effects, skill_effects, skill_text_effects},
    secrets::sealed::unquoted,
};

const TAKEOVER: &str =
    "交接时，Continuo 会用它管理的段落替换这段原文。收进来这一步不会改 agent 的配置文件。";

fn location(source: &Source, reference: SourceRef, origin: Origin) -> Location {
    Location {
        agent: source.instance.agent.clone(),
        profile: source.instance.native_profile.clone(),
        source: reference,
        origin,
        persona: source.persona.clone(),
        takeover: None,
    }
}

fn candidate(
    id: &str,
    kind: EntryKind,
    loc: Location,
    column: Column,
    sha256: String,
    effects: Effects,
) -> Result<Candidate> {
    let key = digest_json(&(
        kind,
        &loc.agent,
        &loc.source.path,
        &loc.source.locator,
        &loc.source.link,
    ))?;
    Ok(Candidate {
        key,
        id: id.into(),
        kind,
        column,
        sources: vec![loc],
        sha256,
        load: None,
        effects,
        secrets: vec![],
        encryption_prompt: None,
        fields: vec![],
        pins: vec![],
        unreadable: None,
        quote: None,
        external: None,
        warnings: vec![],
        grant_warning: None,
        selectable: true,
        suggestion: None,
    })
}

fn native_id(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| is_id(s))
        .unwrap_or("reference")
        .into()
}

// Resolve each hop *through the selected scopes*. Never canonicalize a link
// first and grant its destination retroactively. This also catches links in
// intermediate directories and relative targets.
fn resolve(view: &HostView, scopes: &[PathScope], path: &Path) -> Result<PathBuf> {
    let mut path = path.to_owned();
    for _ in 0..=8 {
        let mut normal = PathBuf::new();
        for part in path.components() {
            match part {
                std::path::Component::ParentDir => {
                    if !normal.pop() {
                        return Err(blocked());
                    }
                }
                _ => normal.push(part),
            }
        }
        let scope = scopes
            .iter()
            .find(|s| s.allows(&normal))
            .ok_or_else(blocked)?;
        let mut prefix = scope.root.clone();
        let mut next = None;
        for part in normal
            .strip_prefix(&prefix)
            .map_err(|_| blocked())?
            .components()
        {
            prefix.push(part);
            if let Some(link) = view.stat(&prefix)?.and_then(|s| s.link) {
                let rest = normal.strip_prefix(&prefix).map_err(|_| blocked())?;
                let mut dest = prefix.parent().ok_or_else(blocked)?.join(link);
                if !rest.as_os_str().is_empty() {
                    dest.push(rest)
                }
                next = Some(dest);
                break;
            }
        }
        match next {
            Some(dest) => path = dest,
            None => return Ok(normal),
        }
    }
    Err(blocked())
}

impl Batch<'_> {
    pub(super) fn discover(&self) -> Result<Inventory> {
        let mut inventory = Inventory::default();
        let mut sources: Vec<_> = self.sources.iter().collect();
        sources.sort_by_key(|s| {
            (
                &s.instance.agent,
                &s.instance.home,
                &s.instance.native_profile,
            )
        });
        for source in sources {
            let instance = &source.instance;
            if source.persona.as_deref().is_some_and(|p| !is_id(p)) {
                return Err(invalid());
            }
            self.guard.verify(&instance.home)?;
            let mut scope = self.host.scope(instance)?;
            let native = scope.read.len();
            scope.read.extend_from_slice(self.trusted);
            for grant in &scope.read {
                grant.validate()?;
                if grant.root != self.guard.home() {
                    self.guard.verify(&grant.root)?
                }
                for entry in grant.files.iter().chain(&grant.trees) {
                    self.guard.refuse(&grant.root.join(entry))?;
                }
            }
            for rule in &scope.fields {
                self.guard.verify(&rule.path)?
            }
            let AdapterStatus::Available(adapter) = self.host.resolve(&instance.agent) else {
                return Err(blocked());
            };
            // Every persona of the agent reads a shared resource, so it belongs to none.
            let capabilities = adapter.capabilities(instance);
            let codec = adapter.mcp_codec(instance.version.as_deref());
            let shared = |resource| {
                capabilities
                    .of(resource)
                    .any(|capability| capability.scope == "shared")
            };
            let view =
                HostView::open(&scope.read, &scope.fields)?.with_uncertain(self.guard.home());
            let imported = self.host.import(instance, &view)?;
            inventory
                .evidence
                .push(digest_json(&(source, &scope, imported.secrets.records()))?);
            for grant in &scope.read[..native] {
                for rel in &grant.files {
                    let path = grant.root.join(rel);
                    let stat = view.stat(&path)?;
                    let digest = if stat.as_ref().is_some_and(|s| s.kind != NodeKind::Dir) {
                        match view.read(&path) {
                            Ok(b) => b.map(|b| sha256_hex(&b)),
                            Err(e)
                                if Code::Blocked.is(&e)
                                    || Code::OutOfScope.is(&e)
                                    || Code::TooLarge.is(&e) =>
                            {
                                None
                            }
                            Err(e) => return Err(e),
                        }
                    } else {
                        None
                    };
                    inventory.evidence.push(digest_json(&(path, stat, digest))?);
                }
            }
            for refused in &imported.secrets.withheld {
                let origin = match refused.kind {
                    EntryKind::Mcp => Origin::Connection,
                    EntryKind::Skill => Origin::Package,
                    _ => Origin::Instructions,
                };
                let loc = location(source, refused.source.clone(), origin);
                inventory.withhold(&refused.id, refused.kind, loc, refused.owner.clone())?;
            }
            for skip in imported.import.skipped {
                if skip.reason == SkipReason::NotRead
                    && imported
                        .secrets
                        .withheld
                        .iter()
                        .any(|r| r.source.path == skip.path)
                {
                    continue;
                }
                if skip.reason == SkipReason::OutOfScope {
                    if let Ok(Some(stat)) = view.stat(&skip.path) {
                        if let Some(link) = stat.link {
                            // A skill Continuo installed is a link into the library.
                            let owned = self.ownership.get(&skip.path);
                            if owned.is_some_and(|all| all.iter().any(|f| f.sha256.is_some())) {
                                inventory.skipped.push(Skip {
                                    path: skip.path,
                                    reason: SkipReason::Managed,
                                });
                                continue;
                            }
                            inventory.local(self, source, skip.path, link)?;
                            continue;
                        }
                    }
                }
                inventory.skipped.push(Skip {
                    path: skip.path,
                    reason: skip.reason,
                });
            }
            for mut item in imported.import.items {
                let path = &item.source.path;
                let real = resolve(&view, &scope.read, path)?;
                if real != *path {
                    item.source.link = Some(real.clone())
                }
                let stat = view.stat(&real)?;
                inventory
                    .evidence
                    .push(digest_json(&(&item.source, &stat))?);
                if stat.is_some_and(|s| s.kind == NodeKind::File && s.executable) {
                    item.effects
                        .push(EffectKind::ExecutableBit, None, "源文件带可执行标记");
                }
                let managed = self
                    .ownership
                    .get(&real)
                    .into_iter()
                    .chain(self.ownership.get(path))
                    .flatten()
                    .any(|f| f.sha256.is_some() && f.locator == item.source.locator);
                if managed || item.class != ImportClass::External {
                    inventory.skipped.push(Skip {
                        path: path.clone(),
                        reason: if item.class == ImportClass::OtherTool {
                            SkipReason::OtherTool
                        } else {
                            SkipReason::Managed
                        },
                    });
                    continue;
                }
                let resource = match &item.content {
                    ImportContent::Note { .. } => Resource::Instructions,
                    ImportContent::Skill { .. } => Resource::Skills,
                    ImportContent::Mcp { .. } => Resource::Mcp,
                };
                let source = &Source {
                    instance: instance.clone(),
                    persona: match &item.column {
                        Column::Persona { set } => {
                            Some(source.persona.as_ref().unwrap_or(set).clone())
                        }
                        _ if shared(resource) => None,
                        _ => source.persona.clone(),
                    },
                };
                match &item.content {
                    ImportContent::Note { markdown } => {
                        inventory.notes(self, source, &view, &item, markdown, &real)?
                    }
                    ImportContent::Skill { .. } => {
                        inventory.skill(self, source, &view, &scope.read, item, real)?
                    }
                    ImportContent::Mcp { fields } => {
                        let loc = location(source, item.source, Origin::Connection);
                        let mut row = candidate(
                            &item.id,
                            EntryKind::Mcp,
                            loc,
                            item.column,
                            digest_json(fields)?,
                            item.effects,
                        )?;
                        private::inspect(&mut row, fields, &imported.secrets, self)?;
                        for key in &item.untranslatable {
                            let Some(m) = &codec else { continue };
                            let field = Some(key);
                            let advice = if field == m.http.bearer_env.as_ref() {
                                "这里应填变量名，看着像填了值。请在 HTTP 连接里改用常规大写变量名，不要同时设置 Authorization 请求头"
                            } else if field == m.stdio.env_vars.as_ref()
                                || field == m.http.headers_env.as_ref()
                            {
                                "这里应填变量名，看着像填了值。请使用常规大写变量名，并检查连接类型和重复设置"
                            } else if field == m.stdio.env.as_ref()
                                || field == m.http.headers.as_ref()
                            {
                                crate::v2::adapter::host::filter::PASTED_NAME
                            } else {
                                continue;
                            };
                            row.selectable = false;
                            row.column = attention("请核对这条连接的变量引用");
                            row.warnings.push(format!(
                                "连接「{}」的 {key} 无法收进来。{advice}，或跳过这条连接。",
                                row.id
                            ));
                            // Two stripped servers can otherwise look identical.
                            row.sha256 = digest_json(&(&row.id, &row.sha256, key))?;
                        }
                        if row.selectable && !item.untranslatable.is_empty() {
                            row.warnings
                                .push("不认识的字段留在 agent 的配置文件里".into())
                        }
                        inventory.found.push(Found {
                            row,
                            real,
                            content: Content::Connection(fields.clone(), inventory.ledgers.len()),
                        });
                    }
                }
            }
            inventory.ledgers.push(imported.secrets);
        }
        Ok(inventory)
    }
}

impl Inventory {
    fn withhold(
        &mut self,
        id: &str,
        kind: EntryKind,
        loc: Location,
        owner: Option<String>,
    ) -> Result<()> {
        let real = loc
            .source
            .link
            .clone()
            .unwrap_or_else(|| loc.source.path.clone());
        let hash = loc.source.sha256.clone();
        let mut row = candidate(
            id,
            kind,
            loc,
            attention("疑似含有明文密钥"),
            hash,
            Effects::none(),
        )?;
        row.selectable = false;
        self.found.push(Found {
            row,
            real,
            content: Content::Withheld(owner),
        });
        Ok(())
    }

    fn local(
        &mut self,
        batch: &Batch,
        source: &Source,
        path: PathBuf,
        link: PathBuf,
    ) -> Result<()> {
        let digest = digest_json(&(&path, &link))?;
        let target = lexical(&path, &link);
        let skill = path
            .parent()
            .is_some_and(|dir| dir.iter().any(|part| part == "skills"));
        let granted = batch.vendors.get_key_value(&native_id(&path));
        if let Some((id, checkouts)) = granted.filter(|_| skill) {
            let loc = location(
                source,
                SourceRef {
                    path: path.clone(),
                    link: target.clone(),
                    locator: None,
                    sha256: digest,
                },
                Origin::Vendor,
            );
            return self.vendor(batch, id, checkouts, loc, Effects::none(), path);
        }
        let loc = location(
            source,
            SourceRef {
                path: path.clone(),
                link: Some(link),
                locator: None,
                sha256: digest.clone(),
            },
            Origin::LocalLink,
        );
        let mut row = candidate(
            &native_id(&path),
            EntryKind::Skill,
            loc,
            Column::Local,
            digest,
            Effects::none(),
        )?;
        row.selectable = false;
        row.warnings
            .push("本机链接不在授权读取范围，保留原样".into());
        row.external = target.filter(|_| skill).map(|path| External {
            manifest: path
                .ancestors()
                .find(|dir| dir.file_name().is_some_and(|name| name == ".skills-vendor"))
                .and_then(|dir| Some(dir.parent()?.join("skills.external.json"))),
            path,
        });
        self.found.push(Found {
            row,
            real: path,
            content: Content::Local,
        });
        Ok(())
    }

    /// One place that uses a third-party skill whose checkouts the person named. Whatever is
    /// wrong with those stays with this row: it cannot be chosen, and the rest still can.
    fn vendor(
        &mut self,
        batch: &Batch,
        id: &str,
        checkouts: &[Checkout],
        mut loc: Location,
        mut effects: Effects,
        real: PathBuf,
    ) -> Result<()> {
        loc.origin = Origin::Vendor;
        for c in checkouts {
            self.evidence.push(digest_json(&(
                &c.checkout,
                &c.variant,
                &c.repo,
                &c.commit,
                &c.subdir,
                &c.license,
                &c.binary_sha256,
                c.declared,
            ))?);
        }
        let mut warnings = vec![];
        let mut selectable = true;
        let import = match vendor::prepare_import(
            batch.guard,
            batch.library,
            batch.parent,
            id,
            checkouts,
            batch.capacity,
        ) {
            Ok(import) => import,
            Err(e) if Code::PlanChanged.is(&e) => return Err(e),
            Err(e) => {
                warnings.push(vendor_problem(&e));
                selectable = false;
                Import::Incomplete { id: id.into() }
            }
        };
        let digest = match &import {
            Import::Ready {
                plan,
                warnings: notes,
                ..
            } => {
                warnings.extend(notes.iter().map(vendor_note));
                effects.extend(snapshot_effects(id, plan)?);
                plan.digest()?
            }
            Import::Incomplete { .. } => {
                warnings.push("还没收完，原来的链接和保存的副本都没动".into());
                digest_json(&(id, "incomplete"))?
            }
        };
        let mut row = candidate(
            id,
            EntryKind::Skill,
            loc,
            attention("请核对别人写的技能的来源、锁定版本和保存的副本"),
            digest,
            effects.dedup(),
        )?;
        for c in checkouts.iter().filter(|c| c.declared) {
            warnings.push(format!(
                "检出里没有记录来源，{} 是按你给的写的，没有核对过",
                c.repo
            ));
        }
        let binaries: BTreeSet<&str> = checkouts
            .iter()
            .flat_map(|c| c.binary_sha256.keys().map(String::as_str))
            .collect();
        if !binaries.is_empty() {
            warnings.push(format!(
                "含有二进制文件。确认收进来就允许把这些文件存进库里：{}",
                binaries.into_iter().collect::<Vec<_>>().join("、")
            ));
        }
        row.warnings = warnings;
        row.selectable = selectable;
        if matches!(import, Import::Ready { .. }) {
            row.pins = checkouts
                .iter()
                .map(|c| vendor::Pin {
                    variant: c.variant.clone(),
                    repo: c.repo.clone(),
                    branch: c.branch.clone(),
                    commit: c.commit.clone(),
                    subdir: c.subdir.clone(),
                    license: c.license.clone(),
                })
                .collect();
        }
        self.found.push(Found {
            row,
            real,
            content: Content::Vendor(import),
        });
        Ok(())
    }

    fn note(
        &mut self,
        id: &str,
        mut loc: Location,
        column: Column,
        text: String,
        load: LoadMode,
        mut effects: Effects,
    ) -> Result<()> {
        if text.trim().is_empty() {
            return Ok(());
        }
        let mut found = note_effects(id, None, Some(&text));
        unquoted(&mut found);
        found
            .0
            .retain(|e| !effects.0.iter().any(|f| f.kind == e.kind));
        effects.extend(found);
        let real = loc
            .source
            .link
            .clone()
            .unwrap_or_else(|| loc.source.path.clone());
        if loc.origin != Origin::Reference || load == LoadMode::Always {
            loc.takeover = Some(TAKEOVER)
        }
        let mut row = candidate(
            id,
            EntryKind::Note,
            loc,
            column,
            sha256_hex(text.as_bytes()),
            effects,
        )?;
        row.load = Some(load);
        row.encryption_prompt = Some(encrypt::preview(true));
        self.found.push(Found {
            row,
            real,
            content: Content::Note(text),
        });
        Ok(())
    }

    fn notes(
        &mut self,
        batch: &Batch,
        source: &Source,
        view: &HostView,
        item: &ImportItem,
        text: &str,
        real: &Path,
    ) -> Result<()> {
        let column = item.column.clone();
        let mut rest = text.to_owned();
        for (name, origin, id) in [
            ("my-hub:identity", Origin::Identity, "identity"),
            ("my-skills:rules", Origin::Rules, "rules"),
        ] {
            let start = format!("<!-- {name}:start -->");
            let end = format!("<!-- {name}:end -->");
            if let Some(body) = marked::extract(&rest, &start, &end)? {
                if body.contains("<!-- my-") {
                    return Err(blocked());
                }
                let mut loc = location(source, item.source.clone(), origin);
                loc.source.locator = Some(format!(
                    "{}{}",
                    item.source.locator.as_deref().unwrap_or(""),
                    start
                ));
                self.lines(
                    batch,
                    view,
                    loc,
                    id,
                    Column::Common,
                    &body,
                    item.effects.clone(),
                )?;
                rest = marked::splice(Some(&rest), &start, &end, None)?;
            }
        }
        let mut loc = location(source, item.source.clone(), Origin::Instructions);
        if loc.source.link.is_some() && real.extension().is_some_and(|s| s == "md") {
            loc.origin = Origin::Reference;
        }
        self.lines(
            batch,
            view,
            loc,
            &item.id,
            column,
            &rest,
            item.effects.clone(),
        )
    }

    fn lines(
        &mut self,
        batch: &Batch,
        view: &HostView,
        loc: Location,
        id: &str,
        column: Column,
        body: &str,
        effects: Effects,
    ) -> Result<()> {
        let mut kept = String::new();
        for line in body.split_inclusive('\n') {
            let trimmed = line.trim();
            let Some(name) = trimmed
                .strip_prefix("@import ")
                .map(str::trim)
                .or_else(|| trimmed.strip_prefix('@'))
                .filter(|s| s.ends_with(".md") && !s.contains(char::is_whitespace))
            else {
                kept.push_str(line);
                continue;
            };
            let path = if let Some(rel) = name.strip_prefix("~/") {
                batch.guard.home().join(rel)
            } else {
                loc.source.path.parent().ok_or_else(blocked)?.join(name)
            };
            if !view::allowed(batch.trusted, &path) {
                self.skipped.push(Skip {
                    path,
                    reason: SkipReason::OutOfScope,
                });
                continue;
            }
            let real = resolve(view, batch.trusted, &path)?;
            let mut imported = loc.clone();
            imported.source.link = Some(real.clone());
            imported.origin = Origin::Reference;
            let bytes = match view.read(&real) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    self.skipped.push(Skip {
                        path,
                        reason: SkipReason::NotRead,
                    });
                    continue;
                }
                Err(e) => {
                    let Some(refused) = view
                        .ledger()
                        .withheld
                        .into_iter()
                        .find(|r| r.source.path == real)
                    else {
                        return Err(e);
                    };
                    imported.source.sha256 = refused.source.sha256;
                    self.withhold(&native_id(&real), EntryKind::Note, imported, None)?;
                    continue;
                }
            };
            let mut risk = effects.clone();
            if view.stat(&real)?.is_some_and(|s| s.executable) {
                risk.push(EffectKind::ExecutableBit, None, "源文件带可执行标记")
            }
            self.evidence.push(digest_json(&(
                &path,
                &real,
                view.stat(&real)?,
                sha256_hex(&bytes),
            ))?);
            if real.components().any(|s| s.as_os_str() == "core") {
                imported.persona = None;
            }
            self.note(
                &native_id(&real),
                imported,
                column.clone(),
                String::from_utf8(bytes).map_err(|_| blocked())?,
                LoadMode::Always,
                risk,
            )?;
        }
        self.note(id, loc, column, kept, LoadMode::Always, effects)
    }

    fn skill(
        &mut self,
        batch: &Batch,
        source: &Source,
        view: &HostView,
        scopes: &[PathScope],
        item: ImportItem,
        root: PathBuf,
    ) -> Result<()> {
        let file = root.join("SKILL.md");
        let mut loc = location(source, item.source, Origin::Package);
        let mut effects = item.effects;
        let pin = batch
            .vendors
            .iter()
            .find(|(_, list)| list.iter().any(|c| c.checkout.join(&c.subdir) == root));
        let external = pin.is_some()
            || batch.vendors.contains_key(&item.id)
            || root.components().any(|c| c.as_os_str() == ".skills-vendor")
            || view.stat(&root.join("lock.toml"))?.is_some();
        // A legacy generated reference may be a copy with a sentinel next
        // to SKILL.md. Never commit that sentinel or interpret its contents.
        let marker = root.join(".my-hub-refs");
        let generated = view::allowed(scopes, &marker) && view.stat(&marker)?.is_some();
        if !external
            && (generated
                || view
                    .stat(&file)?
                    .is_some_and(|s| s.kind == NodeKind::Symlink))
        {
            let target = resolve(view, scopes, &file)?;
            if target
                .components()
                .any(|c| c.as_os_str() == ".skills-vendor")
            {
                return Err(blocked());
            }
            let bytes = view.read(&target)?.ok_or_else(stale)?;
            if sha256_hex(&bytes) != loc.source.sha256 {
                return Err(stale());
            }
            self.evidence
                .push(digest_json(&(&target, view.stat(&target)?))?);
            loc.origin = Origin::Reference;
            if generated {
                loc.source.locator = Some(".my-hub-refs".into());
            }
            loc.source.link = Some(target.clone());
            if view.stat(&target)?.is_some_and(|s| s.executable) {
                effects.push(EffectKind::ExecutableBit, None, "引用的文件带可执行标记");
            }
            let text = String::from_utf8(bytes).map_err(|_| blocked())?;
            let id = if target == file {
                item.id
            } else {
                native_id(&target)
            };
            return self.note(&id, loc, Column::Common, text, LoadMode::OnDemand, effects);
        }
        let mut warnings = vec![];
        let mut selectable = true;
        let (content, digest) = if let Some((id, checkouts)) = pin {
            // A vendor pin cannot widen the selected read scope to another
            // variant. A complete snapshot also cannot honor a partial grant.
            for c in checkouts {
                let path = c.checkout.join(&c.subdir);
                if !batch.trusted.iter().any(|s| {
                    s.allows(&path)
                        && s.trees
                            .iter()
                            .any(|tree| path.starts_with(s.root.join(tree)))
                        && !s.exclude.iter().any(|x| s.root.join(x).starts_with(&path))
                }) {
                    return Err(blocked());
                }
            }
            return self.vendor(batch, id, checkouts, loc, effects, root);
        } else if external {
            selectable = false;
            loc.origin = Origin::Vendor;
            warnings.push("缺少能核对的来源锁和对应版本的文件，不能当作自己写的技能收进来".into());
            (Content::Local, loc.source.sha256.clone())
        } else {
            let files = match package(view, &root, &mut effects) {
                Ok(files) => files,
                Err(e) => {
                    let Some(refused) = view
                        .ledger()
                        .withheld
                        .into_iter()
                        .find(|r| r.source.path.starts_with(&root))
                    else {
                        return Err(e);
                    };
                    loc.source.sha256 = digest_json(&(&loc.source.sha256, &refused.source))?;
                    return self.withhold(&item.id, EntryKind::Skill, loc, None);
                }
            };
            if files.get("SKILL.md").map(|f| f.entry().sha256).as_ref() != Some(&loc.source.sha256)
            {
                return Err(stale());
            }
            let digest = digest_json(&files)?;
            (Content::Package(files), digest)
        };
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| is_id(s))
            .unwrap_or(&item.id);
        // One script or ten: the preview says once what kind of thing is in there.
        let effects = effects.dedup();
        let mut row = candidate(name, EntryKind::Skill, loc, item.column, digest, effects)?;
        if !selectable {
            row.column = attention("需提供来源锁")
        }
        let doc = match &content {
            Content::Package(files) => files.get("SKILL.md"),
            _ => None,
        };
        let doc = doc.and_then(|blob| std::str::from_utf8(&blob.content).ok());
        if let Some(Err(why)) = doc.map(head::read) {
            row.unreadable = Some(why.words());
            // A line that looks like it holds a secret is not shown, and not imported either.
            let fix = doc
                .and_then(head::quoted)
                .filter(|fix| redact::suspect(fix.before.as_bytes()).is_none());
            row.column = attention("SKILL.md 的开头读不了");
            selectable = fix.is_some();
            if let Some(fix) = fix {
                // What the adapter said about the file was about one with another head.
                let file = file.display().to_string();
                row.effects
                    .0
                    .retain(|e| e.path.as_deref() != Some(file.as_str()));
                let mut said = skill_text_effects(name, "SKILL.md", None, &fix.text);
                unquoted(&mut said);
                row.column = match said.0.first() {
                    Some(first) => attention(&first.detail),
                    None => Column::Common,
                };
                for effect in &mut said.0 {
                    effect.path = Some(file.clone());
                }
                row.effects.extend(said);
                row.quote = Some(Quote {
                    line: fix.line,
                    before: fix.before,
                    after: fix.after,
                });
            }
        }
        row.selectable = selectable;
        row.warnings = warnings;
        row.encryption_prompt = selectable.then(|| encrypt::preview(true));
        self.found.push(Found {
            row,
            real: root,
            content,
        });
        Ok(())
    }
}

/// Where a link leads, from its text alone.
fn lexical(path: &Path, link: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.parent()?.join(link).components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => (),
            _ => out.push(part),
        }
    }
    Some(out)
}

/// Why a checkout cannot become a snapshot, for the person who named it.
pub(crate) fn vendor_problem(e: &crate::Error) -> String {
    if Code::ExternalChange.is(e) {
        "检出里有没提交的改动，或者和它的提交对不上".into()
    } else if Code::ScanRejected.is(e) {
        "内容里有像密钥或本机路径的文字，不能存进知识库".into()
    } else if Code::AlreadyExists.is(e) {
        "库里已经有同名的技能，或者删除过它".into()
    } else {
        format!("现在无法保存这个版本的副本：{}", e.message)
    }
}

fn vendor_note(note: &vendor::Warning) -> String {
    let mb = |bytes: &u64| bytes / 1_000_000;
    match note {
        vendor::Warning::UnknownLicense { .. } => {
            "许可不明。能不能复制和使用，要看上游的条款".into()
        }
        vendor::Warning::LargeSnapshot { bytes, .. } => {
            format!("副本有 {} MB，会让库变大", mb(bytes))
        }
        vendor::Warning::LargeCollection { bytes } => {
            format!("别人写的技能副本共 {} MB", mb(bytes))
        }
        vendor::Warning::CopyRequired { .. } => "有超过 50 MB 的文件，会以副本安装".into(),
    }
}

/// What installing this snapshot could do, by the rules every skill change is graded with.
fn snapshot_effects(id: &str, plan: &RepoChangeset) -> Result<Effects> {
    let prefix = format!("vendor/{id}/");
    let blobs: BTreeMap<&str, &RepoBlob> = plan
        .changes
        .iter()
        .filter_map(|c| Some((c.path.strip_prefix(&prefix)?, c.after.as_ref()?)))
        .filter(|(path, _)| *path != "lock.toml")
        .collect();
    let files: Vec<_> = blobs
        .iter()
        .map(|(path, blob)| SkillFile {
            path: (*path).to_owned(),
            sha256: blob.entry().sha256,
            len: blob.content.len() as u64,
            executable: blob.executable,
        })
        .collect();
    skill_effects(id, None, Some(&files), &mut |_, path| {
        Ok(blobs.get(path).map(|b| b.content.clone()))
    })
}

fn package(view: &HostView, root: &Path, effects: &mut Effects) -> Result<encrypt::Skill> {
    let mut result = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for name in view.list(&dir)? {
            let path = dir.join(name);
            let rel = path
                .strip_prefix(root)
                .map_err(|_| invalid())?
                .to_str()
                .ok_or_else(invalid)?;
            let lower = rel
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                ".git"
                    | ".gitattributes"
                    | ".gitmodules"
                    | ".gitignore"
                    | ".lfsconfig"
                    | ".env"
                    | "auth.json"
                    | "sessions"
                    | "memories"
            ) {
                return Err(blocked());
            }
            let stat = view.stat(&path)?.ok_or_else(stale)?;
            match stat.kind {
                NodeKind::Dir => dirs.push(path),
                NodeKind::Symlink => return Err(blocked()),
                NodeKind::File => {
                    let content = view.read(&path)?.ok_or_else(stale)?;
                    if stat.executable {
                        effects.push(
                            EffectKind::ExecutableBit,
                            None,
                            "技能里有带可执行标记的文件",
                        )
                    }
                    if stat.executable || rel.starts_with("scripts/") || content.starts_with(b"#!")
                    {
                        effects.push(EffectKind::ExecutableContent, None, "技能里有脚本或程序");
                    }
                    result.insert(
                        rel.into(),
                        RepoBlob {
                            content,
                            executable: stat.executable,
                        },
                    );
                }
            }
        }
    }
    Ok(result)
}
