#![cfg(unix)]
use continuo_core::v2::{
    adapter::host::AdapterHost,
    contract::*,
    git::{control::Git, publish::Staging},
    import::batch::*,
    library::{materialize, Library, Reviewed},
    secrets::{encrypt, envelope::LocalInput},
    vendor::Checkout,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};
const SKILL: &str = "---\nname: guide\ndescription: help visitors\n---\nGallery instructions.\n";
const REPO: &str = "04e8838c-163b-46fd-8084-b3922c69d290";

fn put(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
fn link(dest: impl AsRef<Path>, src: impl AsRef<Path>) {
    fs::create_dir_all(src.as_ref().parent().unwrap()).unwrap();
    symlink(dest, src).unwrap();
}

struct Museum {
    _dir: tempfile::TempDir,
    home: PathBuf,
    host: AdapterHost,
    guard: PathGuard,
    lock: TxLock,
    lib: Library,
    entries: BTreeMap<String, RepoEntry>,
    staging: Staging,
    parent: String,
    sources: Vec<Source>,
    trusted: Vec<PathScope>,
    vendors: BTreeMap<String, Vec<Checkout>>,
    owned: Ownership,
    personas: BTreeSet<String>,
}
impl Museum {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        // Codex is a compiled-in first-party adapter since D1.
        let host = AdapterHost::new(&home);
        let mut init = Library::init_changeset(REPO, "common").unwrap();
        init.changes.push(RepoFileChange {
            path: "notes/rules.md".into(),
            before: None,
            after: Some(RepoBlob::text("Existing.\n")),
        });
        let entries = init
            .changes
            .iter()
            .map(|c| (c.path.clone(), c.after.as_ref().unwrap().entry()))
            .collect();
        let root = home.join("library");
        materialize(&root, &init).unwrap();
        let lib = Library::open(&root).unwrap();
        let staging = Staging::new(&paths, Git::default()).with_guard(guard.clone());
        staging.init(&lock).unwrap();
        let parent = staging.commit(&lock, &init).unwrap();
        let mut m = Self {
            _dir: dir,
            home,
            host,
            guard,
            lock,
            lib,
            entries,
            staging,
            parent,
            sources: vec![],
            trusted: vec![],
            vendors: BTreeMap::new(),
            owned: Ownership::new(),
            personas: BTreeSet::new(),
        };
        m.source("claude-code", "desk", None, Some("work"));
        m
    }

    fn source(&mut self, agent: &str, root: &str, profile: Option<&str>, persona: Option<&str>) {
        let home = self.home.join(root);
        fs::create_dir_all(&home).unwrap();
        self.sources.push(Source {
            instance: Instance {
                agent: agent.into(),
                home,
                native_profile: profile.map(String::from),
                version: Some(
                    match agent {
                        "hermes" => "0.22.5",
                        "codex" => "0.177.4",
                        _ => "2.0.0",
                    }
                    .into(),
                ),
                read_only: false,
                skills_home: None,
                skills_with: Vec::new(),
            },
            persona: persona.map(String::from),
        });
    }

    fn checked(&self) -> Reviewed<'_> {
        self.lib.reviewed(&self.entries).unwrap()
    }
    fn batch<'a>(&'a self, view: &'a Reviewed<'a>) -> Batch<'a> {
        Batch {
            host: &self.host,
            guard: &self.guard,
            library: view,
            parent: &self.parent,
            sources: &self.sources,
            trusted: &self.trusted,
            vendors: &self.vendors,
            ownership: &self.owned,
            capacity: u64::MAX,
            layout: None,
            personas: &self.personas,
            connect: false,
        }
    }
    fn write(&self, name: &str, content: &str) {
        put(self.home.join(name), content)
    }
    fn approve(p: &Preview) -> Confirmation {
        let caller = Caller::app(Policy::FULL, Box::new(approved(&p.digest)));
        authorize(Confirm::Always, &caller, &p.binding, &p.effects, &[])
            .unwrap()
            .unwrap()
    }
    fn commit(&self, b: &Batch, choices: &Selection, p: &Preview) -> Outcome {
        b.store(&self.lock, choices, &Self::approve(p), |plan, inputs| {
            assert!(inputs.is_empty());
            self.staging.commit(&self.lock, plan).map(|_| ())
        })
        .unwrap()
    }
}
fn choose(row: &Candidate, id: &str, set: &str) -> Selection {
    BTreeMap::from([(
        row.key.clone(),
        Choice {
            id: id.into(),
            set: set.into(),
            ..Default::default()
        },
    )])
}

#[test]
fn seven_landings_old_blocks_and_profiles_do_not_collapse_by_name() {
    let mut m = Museum::new();
    m.source("claude-code", "travel", None, Some("personal"));
    m.source("codex", "cx", Some("work"), Some("work"));
    m.source("codex", "cx", Some("personal"), Some("personal"));
    m.source("hermes", "hm", None, Some("work"));
    m.source("hermes", "hm", Some("mambo"), Some("personal"));
    let files=[
        ("desk/CLAUDE.md","<!-- my-hub:identity:start -->\n@~/core/shared.md\n<!-- my-hub:identity:end -->\nDesk only.\n"),
        ("travel/CLAUDE.md","<!-- my-skills:rules:start -->\nExisting.\n<!-- my-skills:rules:end -->\nTrip only.\n"),
        ("cx/AGENTS.md","Shared.\n"),
        ("cx/work.config.toml","developer_instructions = 'Catalog'\n"),
        ("cx/personal.config.toml","developer_instructions = 'Travel'\n"),
        ("hm/SOUL.md","<!-- my-hub:identity:start -->\nShared.\n<!-- my-hub:identity:end -->\nGuide.\n"),
        ("hm/profiles/mambo/SOUL.md","<!-- continuo:start -->\nManaged\n<!-- continuo:end -->\nPersonal.\n")
    ];
    for (name, body) in files {
        m.write(name, body)
    }
    m.write("core/shared.md", "Shared.\n");
    m.trusted
        .push(PathScope::new(&m.home).file("core/shared.md"));
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    assert!(all.skipped.iter().any(|s| s.reason == SkipReason::Managed));
    assert!(all.skipped.iter().any(|s| s.reason == SkipReason::Existing));
    let shared = all
        .items
        .iter()
        .find(|r| r.sha256 == sha256_hex(b"Shared.\n"))
        .unwrap();
    assert_eq!(shared.column, Column::Common);
    assert!(shared.sources.iter().any(|s| s.agent == "hermes"));
    assert!(shared.sources.iter().any(|s| s.agent == "claude-code"));
    assert!(shared.sources.iter().any(|s| s.agent == "codex"));
    assert!(all
        .items
        .iter()
        .flat_map(|r| &r.sources)
        .all(|s| s.takeover.unwrap().contains("接管")));
    // Two profiles call their own text by the same name: told apart by persona, not left open.
    let profiles = all
        .items
        .iter()
        .filter(|r| r.id.starts_with("codex-persona"))
        .collect::<Vec<_>>();
    assert_eq!(profiles.len(), 2);
    assert_ne!(profiles[0].key, profiles[1].key);
    let mut selection = choose(shared, "shared", "common");
    for r in profiles {
        let profile = r.sources[0].profile.as_ref().unwrap();
        assert_eq!(
            r.column,
            Column::Persona {
                set: profile.clone()
            }
        );
        assert_eq!(r.id, format!("codex-persona-{profile}"));
        assert_eq!(r.suggestion.as_ref().unwrap().basis, Basis::Persona);
        selection.extend(choose(r, profile, profile));
    }
    let reviewed = b.preview(&selection).unwrap();
    assert_ne!(all.digest, reviewed.digest);
    assert!(m.commit(&b, &selection, &reviewed).published);
    let head = m.staging.head().unwrap().unwrap();
    for (id, body) in [
        ("shared", "Shared.\n"),
        ("work", "Catalog"),
        ("personal", "Travel"),
    ] {
        assert_eq!(
            m.staging
                .show(&head, &format!("notes/{id}.md"))
                .unwrap()
                .unwrap(),
            body.as_bytes()
        );
    }
    for (name, body) in files {
        assert_eq!(fs::read_to_string(m.home.join(name)).unwrap(), body)
    }
    assert!(!m.lib.root().join("notes/shared.md").exists());
}

#[test]
fn scoped_links_and_full_tree_hashes_preserve_aliases_and_differences() {
    let mut m = Museum::new();
    m.source("hermes", "hm", None, None);
    m.write("refs/palette.md", "A reference.\n");
    m.write("own/guide/SKILL.md", SKILL);
    m.write("own/guide/data/a", "blue");
    m.write("hm/skills/guide/SKILL.md", SKILL);
    m.write("hm/skills/guide/data/a", "green");
    link(
        m.home.join("refs/palette.md"),
        m.home.join("desk/skills/palette/SKILL.md"),
    );
    link(m.home.join("own/guide"), m.home.join("desk/skills/guide"));
    link("guide", m.home.join("desk/skills/alias"));
    link(
        m.home.join("other-business"),
        m.home.join("desk/skills/local"),
    );
    m.write("other-business/SKILL.md", "Must not be imported.");
    m.trusted
        .push(PathScope::new(&m.home).tree("own").tree("refs"));
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    assert!(all
        .items
        .iter()
        .any(|r| r.column == Column::Local && !r.selectable));
    let reference = all
        .items
        .iter()
        .find(|r| r.load == Some(LoadMode::OnDemand))
        .unwrap();
    let skill = all.items.iter().find(|r| r.sources.len() == 2).unwrap();
    assert_eq!(
        all.items
            .iter()
            .filter(|r| r.kind == EntryKind::Skill && r.selectable)
            .count(),
        2
    );
    assert!(matches!(skill.column, Column::Attention { .. }));
    let mut choices = choose(skill, "guide", "common");
    choices.extend(choose(reference, "palette", "common"));
    let p = b.preview(&choices).unwrap();
    assert!(m.commit(&b, &choices, &p).published);
    let head = m.staging.head().unwrap().unwrap();
    assert_eq!(
        m.staging
            .show(&head, "skills/guide/data/a")
            .unwrap()
            .unwrap(),
        b"blue"
    );
    assert_eq!(
        m.staging.show(&head, "notes/palette.md").unwrap().unwrap(),
        b"A reference.\n"
    );
    assert!(fs::read_link(m.home.join("desk/skills/guide")).is_ok());
    assert!(m
        .staging
        .show(&head, "skills/local/SKILL.md")
        .unwrap()
        .is_none());
}

#[test]
fn changed_bytes_modes_scope_or_selection_cannot_reuse_approval() {
    let m = Museum::new();
    m.write("desk/CLAUDE.md", "Original.\n");
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    assert_eq!(all.items[0].column, Column::Persona { set: "work".into() });
    let choices = choose(&all.items[0], "guide", "work");
    let p = b.preview(&choices).unwrap();
    let proof = Museum::approve(&p);
    let denied = authorize(
        Confirm::Always,
        &Caller::mcp(Policy::FULL),
        &p.binding,
        &p.effects,
        &[],
    )
    .unwrap_err();
    assert!(Code::NeedsLocalConfirmation.is(&denied));
    let reject = |batch: &Batch, selection: &Selection| {
        assert!(batch
            .store(&m.lock, selection, &proof, |_, _| panic!(
                "stale plan was published"
            ))
            .is_err())
    };
    reject(&b, &choose(&all.items[0], "guide", "common"));
    let mut other = m.batch(&view);
    other.parent = "later";
    reject(&other, &choices);
    let path = m.home.join("desk/CLAUDE.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    reject(&b, &choices);
    fs::write(&path, "Changed by hand.\n").unwrap();
    reject(&b, &choices);
    assert_eq!(fs::read_to_string(path).unwrap(), "Changed by hand.\n");
    assert_eq!(m.staging.head().unwrap(), Some(m.parent));
}

#[test]
fn credential_routes_are_explicit_private_and_bound_to_the_source() {
    let m = Museum::new();
    let credential = format!("fictional-{}", "a".repeat(24));
    let config = |token: &str| {
        serde_json::json!({
            "oauthAccount":{"emailAddress":"hidden-account@example.invalid"},
            "mcpServers":{"tour":{"type":"http","url":"https://museum.invalid",
                "headers":{"Authorization":format!("Bearer {token}"),"X-Site":"hidden-value"}}}
        })
        .to_string()
    };
    let native = "desk/.claude.json";
    m.write(native, &config(&credential));
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    let row = &all.items[0];
    assert_eq!(row.encryption_prompt, Some(encrypt::preview(true)));
    assert_eq!(row.secrets.len(), 2);
    let field = row.secrets.iter().find(|f| !f.uncertain).unwrap();
    let site = row.secrets.iter().find(|f| f.uncertain).unwrap();
    assert_eq!(site.field, "/headers/X-Site");
    assert!(site.options.contains(&Destination::Plain));
    assert!(!field.options.contains(&Destination::Plain));
    let mut choices = choose(row, "tour", "work");
    assert!(b.preview(&choices).is_err());
    // Choosing only Authorization leaves X-Site undecided and must still be refused.
    choices
        .get_mut(&row.key)
        .unwrap()
        .secrets
        .insert(field.key.clone(), Destination::Encrypted);
    assert!(b.preview(&choices).is_err());
    // Recognized secret cannot choose Plain.
    choices
        .get_mut(&row.key)
        .unwrap()
        .secrets
        .insert(site.key.clone(), Destination::Plain);
    choices
        .get_mut(&row.key)
        .unwrap()
        .secrets
        .insert(field.key.clone(), Destination::Plain);
    assert!(b.preview(&choices).is_err());
    for &route in &field.options {
        choices
            .get_mut(&row.key)
            .unwrap()
            .secrets
            .insert(field.key.clone(), route);
        let p = b.preview(&choices).unwrap();
        let output = format!("{p:?} {}", serde_json::to_string(&p).unwrap());
        for hidden in [&credential[..], "hidden-account", "hidden-value"] {
            assert!(!output.contains(hidden));
        }
        let result = b
            .store(&m.lock, &choices, &Museum::approve(&p), |plan, private| {
                let file = plan
                    .changes
                    .iter()
                    .find(|f| f.path == "mcp/tour.toml")
                    .unwrap();
                let text = std::str::from_utf8(&file.after.as_ref().unwrap().content).unwrap();
                assert!(!text.contains(&credential) && !text.contains("hidden-account"));
                assert!(text.contains("hidden-value"));
                if route == Destination::Discard {
                    assert!(private.is_empty() && !text.contains("Authorization"));
                } else {
                    assert_eq!(
                        private.routes().collect::<Vec<_>>(),
                        vec![(field.key.as_str(), route)]
                    );
                    assert!(text.contains(&field.key));
                    assert!(std::str::from_utf8(&private.value(&field.key)?)
                        .unwrap()
                        .contains(&credential));
                }
                Ok(())
            })
            .unwrap();
        assert!(result.published);
        assert!(fs::read_to_string(m.home.join(native)).unwrap() == config(&credential));
    }
    let proof = Museum::approve(&b.preview(&choices).unwrap());
    m.write(native, &config(&"b".repeat(24)));
    assert!(b
        .store(&m.lock, &choices, &proof, |_, _| panic!("stale credential"))
        .is_err());
}

#[test]
fn first_commit_encryption_keeps_note_and_skill_out_of_plaintext_plan() {
    let m = Museum::new();
    m.write("desk/CLAUDE.md", "Private exhibit.\n");
    m.write("desk/skills/guide/SKILL.md", SKILL);
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    let mut choices = Selection::new();
    for row in &all.items {
        assert_eq!(row.encryption_prompt, Some(encrypt::preview(true)));
        let mut choice = choose(row, "guide", "work");
        choice.get_mut(&row.key).unwrap().encrypt = true;
        choices.extend(choice);
    }
    let p = b.preview(&choices).unwrap();
    b.store(&m.lock, &choices, &Museum::approve(&p), |plan, inputs| {
        assert!(plan.paths().all(|s| s.starts_with("sets/")));
        assert!(inputs.value("notes/guide.md.age")?.as_slice() == b"Private exhibit.\n");
        let files = encrypt::unpack(&inputs.value("skills/guide.tar.age")?)?;
        assert!(files["SKILL.md"].content == SKILL.as_bytes());
        Ok(())
    })
    .unwrap();
}

#[test]
fn vendor_import_persists_failures_until_verified_snapshot_and_lock_are_stored() {
    let mut m = Museum::new();
    let repo = m.home.join(".skills-vendor/upstream");
    fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        String::from_utf8(Git::default().run(&repo, args, None).unwrap())
            .unwrap()
            .trim()
            .to_string()
    };
    let remote = "https://source.invalid/art/paper.git";
    git(&["init", "-b", "main"]);
    git(&["remote", "add", "origin", remote]);
    put(repo.join("paper/SKILL.md"), SKILL);
    git(&["add", "--", "paper/SKILL.md"]);
    git(&["commit", "-m", "base"]);
    let head = git(&["rev-parse", "HEAD"]);
    link(repo.join("paper"), m.home.join("desk/skills/guide"));
    m.trusted.push(PathScope::new(&repo).tree("paper"));
    let view = m.checked();
    let unknown = m.batch(&view).preview(&Selection::new()).unwrap();
    assert!(!unknown.items[0].selectable);
    drop(view);
    let external=serde_json::json!({"skills":{"guide":{"repo":remote,"branch":"main","path":{"default":"paper","codex":"../escape"}}}}).to_string();
    assert!(external_sources(external.as_bytes(), "guide", &repo, "main", &["default"]).is_err());
    assert!(external_sources(external.as_bytes(), "guide", &repo, &head, &["codex"]).is_err());
    let pins = external_sources(external.as_bytes(), "guide", &repo, &head, &["default"]).unwrap();
    m.vendors.insert("guide".into(), pins);
    let view = m.checked();
    let mut b = m.batch(&view);
    b.capacity = 1;
    let all = b.preview(&Selection::new()).unwrap();
    let choices = choose(&all.items[0], "guide", "common");
    let p = b.preview(&choices).unwrap();
    assert_eq!(p.incomplete, ["guide"]);
    assert!(p.changes.is_empty());
    assert!(
        !b.store(&m.lock, &choices, &Museum::approve(&p), |_, _| panic!(
            "partial"
        ))
        .unwrap()
        .published
    );
    assert_eq!(
        incomplete(&m.lock, REPO).unwrap(),
        BTreeSet::from(["guide".into()])
    );
    b.capacity = u64::MAX;
    let p = b.preview(&choices).unwrap();
    let failed = b
        .store(&m.lock, &choices, &Museum::approve(&p), |_, _| {
            Err(Code::PushRejected.err("test"))
        })
        .unwrap();
    assert!(!failed.published);
    assert_eq!(failed.incomplete, ["guide"]);
    assert_eq!(m.staging.head().unwrap(), Some(m.parent.clone()));
    assert!(m.commit(&b, &choices, &p).published);
    assert!(incomplete(&m.lock, REPO).unwrap().is_empty());
    let head = m.staging.head().unwrap().unwrap();
    assert_eq!(
        m.staging
            .show(&head, "vendor/guide/default/SKILL.md")
            .unwrap()
            .unwrap(),
        SKILL.as_bytes()
    );
    let lock = m
        .staging
        .show(&head, "vendor/guide/lock.toml")
        .unwrap()
        .unwrap();
    assert!(String::from_utf8(lock).unwrap().contains(remote));
    assert_eq!(
        fs::read_link(m.home.join("desk/skills/guide")).unwrap(),
        repo.join("paper")
    );
}

#[test]
fn codex_old_refs_and_untrusted_imports_are_never_copied_as_packages() {
    let mut m = Museum::new();
    m.source("codex", "cx", None, None);
    m.write("cx/skills/me-gallery/.my-hub-refs", "legacy marker");
    m.write("cx/skills/me-gallery/SKILL.md", "Exhibits.\n");
    m.write(
        "desk/CLAUDE.md",
        "@import ~/core/guide.md\n@~/other/private.md\n",
    );
    m.write("core/guide.md", "Core.\n");
    m.write("other/private.md", "Never read.\n");
    m.trusted
        .push(PathScope::new(&m.home).file("core/guide.md"));
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    assert!(all
        .skipped
        .iter()
        .any(|s| s.path.ends_with("other/private.md") && s.reason == SkipReason::OutOfScope));
    let mut choices = Selection::new();
    assert_eq!(all.items.len(), 2);
    for r in &all.items {
        assert_eq!(r.kind, EntryKind::Note);
        if r.id == "me-gallery" {
            assert_eq!(r.sources[0].source.locator.as_deref(), Some(".my-hub-refs"));
            assert_eq!(r.load, Some(LoadMode::OnDemand));
        } else {
            assert_eq!(r.id, "guide");
            assert_eq!(r.load, Some(LoadMode::Always));
        }
        choices.extend(choose(r, &r.id, "common"));
    }
    let p = b.preview(&choices).unwrap();
    assert!(p.changes.iter().all(|c| !c.path.contains(".my-hub-refs")));
    assert!(m.commit(&b, &choices, &p).published);
    let head = m.staging.head().unwrap().unwrap();
    assert_eq!(
        m.staging
            .show(&head, "notes/me-gallery.md")
            .unwrap()
            .unwrap(),
        b"Exhibits.\n"
    );
    assert_eq!(
        m.staging.show(&head, "notes/guide.md").unwrap().unwrap(),
        b"Core.\n"
    );
}

/// However many files of a skill are of one kind, the preview names the kind once.
#[test]
fn a_skill_with_two_scripts_says_once_that_it_has_scripts() {
    let m = Museum::new();
    m.write("desk/skills/guide/SKILL.md", SKILL);
    for file in ["scripts/a.sh", "scripts/b.sh", "tool"] {
        let path = format!("desk/skills/guide/{file}");
        m.write(&path, "#!/bin/sh\necho paper\n");
        fs::set_permissions(m.home.join(path), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let view = m.checked();
    let all = m.batch(&view).preview(&Selection::new()).unwrap();
    let [row] = &all.items[..] else {
        panic!("{} items", all.items.len());
    };
    let mut kinds: Vec<EffectKind> = row.effects.0.iter().map(|e| e.kind).collect();
    kinds.sort();
    let once = [EffectKind::ExecutableBit, EffectKind::ExecutableContent];
    assert_eq!(kinds, once, "{:?}", row.effects);
}

/// Not only one that has a line to itself, and whatever ends the line before it.
#[test]
fn an_import_anywhere_in_a_text_is_reported() {
    for text in [
        "See @~/notes/extra.md first.\n",
        "First.\u{2028}@~/notes/extra.md\n",
        "First.\u{85}@~/notes/extra.md\n",
        "First. \u{feff}@~/notes/extra.md\n",
        "Write to me@example.invalid.\n",
    ] {
        let m = Museum::new();
        m.write("desk/CLAUDE.md", text);
        let view = m.checked();
        let all = m.batch(&view).preview(&Selection::new()).unwrap();
        let [row] = &all.items[..] else {
            panic!("{text:?}: {} items", all.items.len());
        };
        let import = |e: &Effect| e.kind == EffectKind::ExternalReference;
        assert_eq!(
            row.effects.0.iter().any(import),
            text.contains("extra.md"),
            "{text:?}"
        );
    }
}

#[test]
fn no_absolute_path_overwrite_or_scope_change_can_enter_staging() {
    let mut m = Museum::new();
    m.write(
        "desk/CLAUDE.md",
        &format!("Private path {}\n", m.home.display()),
    );
    m.write("refs/a.md", "Same.\n");
    m.write("refs/b.md", "Same.\n");
    m.trusted.push(PathScope::new(&m.home).tree("refs"));
    let file = m.home.join("desk/skills/a/SKILL.md");
    link(m.home.join("refs/a.md"), &file);
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    let note = all
        .items
        .iter()
        .find(|r| r.id == "claude-code-instructions")
        .unwrap();
    let err = b
        .preview(&choose(note, "instructions", "common"))
        .unwrap_err();
    assert!(Code::Blocked.is(&err));
    let reference = all.items.iter().find(|r| r.id == "a").unwrap();
    assert!(b.preview(&choose(reference, "rules", "common")).is_err());
    let choices = choose(reference, "safe", "common");
    let p = b.preview(&choices).unwrap();
    fs::remove_file(&file).unwrap();
    link(m.home.join("refs/b.md"), &file);
    let err = b
        .store(&m.lock, &choices, &Museum::approve(&p), |_, _| {
            panic!("link changed")
        })
        .unwrap_err();
    assert!(Code::PlanChanged.is(&err));
    assert_eq!(m.staging.head().unwrap(), Some(m.parent));
}

#[test]
fn stdio_and_http_servers_from_three_agents_hide_values_and_preserve_native_files() {
    let mut m = Museum::new();
    m.source("codex", "cx", None, None);
    m.source("hermes", "hm", None, None);
    let files=[
      ("desk/.claude.json",r#"{"mcpServers":{"gallery":{"command":"list","args":["private-item"]}}}"#),
      ("cx/config.toml","[mcp_servers.gallery]\ncommand = 'list'\nargs=['private-item']\n"),
      ("hm/config.yaml","mcp_servers:\n  gallery:\n    url: https://museum.invalid/\n    headers:\n      X-Location: private-site\n")
    ];
    for (name, text) in files {
        m.write(name, text);
    }
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    let output = serde_json::to_string(&all).unwrap();
    assert!(!output.contains("private-item") && !output.contains("private-site"));
    assert_eq!(all.items.len(), 2);
    assert!(all.items.iter().any(|r| r.sources.len() == 2));
    let mut choices = Selection::new();
    for r in &all.items {
        assert!(matches!(r.column, Column::Attention { .. }));
        assert!(!r.secrets.is_empty() && r.secrets.iter().all(|f| f.uncertain));
        let id = if r.sources.len() == 2 {
            "gallery-cli"
        } else {
            "gallery-http"
        };
        let mut choice = choose(r, id, "common");
        for f in &r.secrets {
            choice
                .get_mut(&r.key)
                .unwrap()
                .secrets
                .insert(f.key.clone(), Destination::Plain);
        }
        choices.extend(choice);
    }
    let p = b.preview(&choices).unwrap();
    assert!(m.commit(&b, &choices, &p).published);
    let head = m.staging.head().unwrap().unwrap();
    for id in ["gallery-cli", "gallery-http"] {
        assert!(m
            .staging
            .show(&head, &format!("mcp/{id}.toml"))
            .unwrap()
            .is_some());
    }
    for (name, text) in files {
        assert_eq!(fs::read_to_string(m.home.join(name)).unwrap(), text);
    }
}

/// The same host rules apply before a JSON, TOML or YAML adapter sees the native file.
#[test]
fn positional_import_decisions_stay_private_across_all_three_formats() {
    let mut m = Museum::new();
    m.source("codex", "cx", None, None);
    m.source("hermes", "hm", None, None);
    let values = [
        "3f9a1c7be2d04586a7c1e9b2d4f60813",
        "7d1f0a52-93bc-4e18-b6a4-20c9e5d7f381",
        "tulip-anchor-ninety",
    ];
    for (index, value) in values.iter().enumerate() {
        let url = format!("https://museum.invalid/api/v1/{value}/mcp?{value}");
        let arg = format!("-p{value}");
        let command = format!("list --pin {value}");
        let native = serde_json::json!({
            "tour": {"url": url},
            "book": {"command": command, "args": [arg]},
            "refused": {"command": "list", "args": ["${secret:unsupported}"]},
        });
        let doc = serde_json::json!({"mcp_servers": native});
        match index {
            0 => m.write(
                "desk/.claude.json",
                &serde_json::json!({"mcpServers": native}).to_string(),
            ),
            1 => m.write("cx/config.toml", &toml_edit::ser::to_string(&doc).unwrap()),
            _ => m.write("hm/config.yaml", &serde_yaml::to_string(&doc).unwrap()),
        }
    }
    let view = m.checked();
    let batch = m.batch(&view);
    let preview = batch.preview(&Selection::new()).unwrap();
    let shown = serde_json::to_string(&preview).unwrap();
    assert!(!shown.contains("unsupported") && values.iter().all(|v| !shown.contains(v)));
    let mut selected = Selection::new();
    for (n, row) in preview.items.iter().enumerate() {
        if row.id == "refused" {
            assert!(!row.selectable);
            assert!(row.warnings.join(" ").contains("第 1 个参数"));
            continue;
        }
        assert!(row.selectable);
        let id = format!("{}-{n}", row.id);
        let mut choices = choose(row, &id, "common");
        assert_eq!(row.secrets.len(), 2);
        for field in &row.secrets {
            assert_eq!(field.options, [Destination::Plain]);
            let error = batch.preview(&choices).unwrap_err();
            assert!(error.message.contains(&field.field));
            assert!(values.iter().all(|v| !error.message.contains(v)));
            choices
                .get_mut(&row.key)
                .unwrap()
                .secrets
                .insert(field.key.clone(), Destination::Plain);
        }
        selected.extend(choices);
    }
    assert_eq!(selected.len(), 6);
    assert_eq!(m.staging.head().unwrap(), Some(m.parent.clone()));
    let ready = batch.preview(&selected).unwrap();
    assert!(m.commit(&batch, &selected, &ready).published);
}

#[test]
fn ownership_tracks_the_installed_link_even_after_the_package_changed() {
    let mut m = Museum::new();
    let path = m.home.join("desk/skills/guide");
    m.write("own/guide/SKILL.md", SKILL);
    link(m.home.join("own/guide"), &path);
    m.trusted.push(PathScope::new(&m.home).tree("own"));
    m.owned.insert(
        path.clone(),
        vec![Fragment {
            locator: None,
            sources: vec![],
            readers: vec![],
            sha256: Some(sha256_hex(b"old link")),
            mode: None,
        }],
    );
    let view = m.checked();
    let b = m.batch(&view);
    let all = b.preview(&Selection::new()).unwrap();
    assert!(all.items.is_empty());
    assert!(all
        .skipped
        .iter()
        .any(|s| s.path == path && s.reason == SkipReason::Managed));
    assert!(!m.commit(&b, &Selection::new(), &all).published);
    assert_eq!(m.staging.head().unwrap(), Some(m.parent.clone()));
    assert_eq!(
        fs::read_to_string(m.home.join("own/guide/SKILL.md")).unwrap(),
        SKILL
    );
}

#[test]
fn malformed_legacy_block_stops_without_installing_unreviewed_commands() {
    let m = Museum::new();
    m.write(
        "desk/CLAUDE.md",
        "<!-- my-hub:identity:start -->\n!\x60fake-program\x60\n",
    );
    let view = m.checked();
    let b = m.batch(&view);
    assert!(b.preview(&Selection::new()).is_err());
    m.write(
        "desk/CLAUDE.md",
        "<!-- my-hub:identity:start -->\n!\x60fake-program\x60\n<!-- my-hub:identity:end -->\n",
    );
    let all = b.preview(&Selection::new()).unwrap();
    let choices = choose(&all.items[0], "identity", "work");
    let p = b.preview(&choices).unwrap();
    assert_eq!(p.effects.tier(), Tier::Confirm);
    assert!(b
        .store(&m.lock, &choices, &Museum::approve(&all), |_, _| panic!(
            "unreviewed choice"
        ))
        .is_err());
    assert_eq!(m.staging.head().unwrap(), Some(m.parent.clone()));
}

/// `ApprovedBinding` for this one digest. When it approves a request that needs the device
/// owner, the simulated owner passes the macOS verification for that one request
/// (`owner::testing::approve`); Presence requests script nothing (`tests/v2_owner.rs` covers
/// refusals, `tests/grades` the grade of each operation).
fn approved(
    binding: impl Into<String>,
) -> continuo_core::v2::contract::owner::testing::OwnerPresent<ApprovedBinding> {
    continuo_core::v2::contract::owner::testing::OwnerPresent(ApprovedBinding::new(binding))
}
