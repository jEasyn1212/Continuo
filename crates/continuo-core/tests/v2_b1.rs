use continuo_core::v2::compose;
use continuo_core::{format_v1, v2, Result};

use format_v1::{merge_list, Set, SkillMetadata, SnapshotFile, SnapshotVerifier};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use tempfile::TempDir;
use v2::{
    contract::{EntryKind, Layer, RepoChangeset, RepoEntry, ResolvedTarget, SkillInstall},
    git::scan,
    library::{materialize, Library},
};

fn visit(root: &Path, dir: &Path, f: &mut impl FnMut(&str, &Path)) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            visit(root, &path, f);
        } else {
            assert!(entry.file_type().unwrap().is_file());
            f(path.strip_prefix(root).unwrap().to_str().unwrap(), &path);
        }
    }
}
fn put(root: &Path, path: &str, bytes: impl AsRef<[u8]>) {
    let dest = root.join(path);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::write(dest, bytes).unwrap();
}
fn sample() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/format-v1/sample-repo");
    visit(&fixture, &fixture, &mut |path, file| {
        put(dir.path(), path, fs::read(file).unwrap())
    });
    dir
}
fn inventory(root: &Path) -> BTreeMap<String, RepoEntry> {
    let mut files = BTreeMap::new();
    visit(root, root, &mut |path, file| {
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            file.metadata().unwrap().permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        files.insert(
            path.into(),
            RepoEntry::of(&fs::read(file).unwrap(), executable),
        );
    });
    files
}
fn binding(root: &Path) -> ResolvedTarget {
    ResolvedTarget {
        layout: "daily".into(),
        id: "writer".into(),
        agent: "codex".into(),
        home: root.join("fake"),
        native_profile: None,
        persona: Some("work".into()),
        install: SkillInstall::Copy,
        always: vec![],
        on_demand: vec![],
        manual: vec![],
        skills: vec![],
        mcp: vec![],
        extension: Default::default(),
    }
}
fn resolve(root: &Path, project: Option<&str>) -> Result<compose::Composition> {
    let lib = Library::open(root)?;
    compose::resolve(
        &lib.reviewed(&inventory(root))?,
        binding(root),
        project,
        &BTreeMap::new(),
    )
}

#[test]
fn snapshot_interface_sees_only_vendor_and_cannot_silently_drop_a_lock() {
    struct Stub;
    impl SnapshotVerifier for Stub {
        fn verify(
            &self,
            root: &Path,
            paths: &BTreeSet<String>,
        ) -> Result<BTreeMap<String, SnapshotFile>> {
            assert!(root.join("continuo.toml").is_file());
            assert_eq!(paths.len(), 3);
            assert!(paths.iter().all(|p| p.starts_with("vendor/swatches/")));
            assert!(paths.contains("vendor/swatches/lock.toml"));
            Ok(BTreeMap::new())
        }
    }
    let dir = sample();
    let root = dir.path();
    assert!(format_v1::validate_with(root, None, &Stub)
        .unwrap_err()
        .message
        .contains("missing verified"));
    let lib = Library::open(root).unwrap();
    assert!(lib.reviewed_with(&inventory(root), &Stub).is_err());
    put(root, "vendor/swatches/default/SKILL.md", "tampered");
    assert!(lib.validate().is_err());
    assert!(scan::precommit(
        &RepoChangeset {
            message: "verify".into(),
            ..Default::default()
        },
        Some(root)
    )
    .is_err());
}

#[test]
fn canonical_metadata_roundtrip_and_stale_hand_edit() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let mut meta = lib.skill_metadata("folio").unwrap().unwrap();
    meta.exclude = vec!["hermes".into(), "cursor".into()];
    meta.variants.insert("codex".into(), "print".into());
    let change = lib.put_skill_metadata("folio", &meta).unwrap();
    let bytes = &change.after.as_ref().unwrap().content;
    assert!(String::from_utf8_lossy(bytes).contains("exclude = [\n  \"hermes\",\n  \"cursor\",\n]"));
    let plan = RepoChangeset {
        changes: vec![change],
        ..Default::default()
    };
    put(
        root,
        "skills/folio/print/SKILL.md",
        "---\nname: book\ndescription: print\n---\n",
    );
    materialize(root, &plan).unwrap();
    assert_eq!(lib.skill_metadata("folio").unwrap(), Some(meta.clone()));
    assert_eq!(
        resolve(root, None).unwrap().target.skills[1].root,
        "skills/folio/print"
    );
    put(root, "skills.d/folio.toml", "# manual");
    assert_eq!(materialize(root, &plan).unwrap_err().code, "plan_changed");
    assert_eq!(
        fs::read_to_string(root.join("skills.d/folio.toml")).unwrap(),
        "# manual"
    );
    meta.variants.insert("codex".into(), "../outside".into());
    assert!(lib.put_skill_metadata("folio", &meta).is_err());
    assert!(lib.skill_metadata("../escape").is_err());
}

#[test]
fn three_way_lists_merge_order_and_fields_symmetrically() {
    let path = "sets/common.toml";
    let base = "always=['a','z']";
    let left = "always=['a','c','z']\nmanual=['m']";
    let right = "always=['a','b','z']\nskills=['d']";
    let merged = merge_list(path, base, left, right).unwrap();
    assert_eq!(merged, merge_list(path, base, right, left).unwrap());
    let set: Set = toml::from_str(&merged).unwrap();
    assert_eq!(set.always, ["a", "b", "c", "z"]);
    assert_eq!(set.manual, ["m"]);
    assert_eq!(set.skills, ["d"]);
    assert_eq!(
        merge_list(path, base, base, "always=['z','a']").unwrap(),
        "always = [\n  \"z\",\n  \"a\",\n]\n"
    );
    let meta = merge_list(
        "skills.d/book.toml",
        "",
        "requires=['a']\n[variants]\ncodex='blue'",
        "requires=['b']\n[variants]\nhermes='red'",
    )
    .unwrap();
    let parsed: SkillMetadata = toml::from_str(&meta).unwrap();
    assert_eq!(parsed.requires, ["a", "b"]);
    assert_eq!(parsed.variants.len(), 2);
    assert_eq!(parsed.canonical_toml().unwrap(), meta);
}
#[test]
fn merge_blocks_delete_edit_mode_trigger_map_and_order_conflicts() {
    for (base, left, right) in [
        ("always=['a']", "", "manual=['a']"),
        ("", "always=['a']", "manual=['a']"),
        (
            "",
            "on_demand=[{note='a',when='x'}]",
            "on_demand=[{note='a',when='y'}]",
        ),
        ("", "always=['a','b']", "always=['b','a']"),
    ] {
        assert!(merge_list("sets/work.toml", base, left, right).is_err());
    }
    for (left, right) in [
        ("requires=['a','b']", "requires=['b','a']"),
        ("variants={codex='a'}", "variants={codex='b'}"),
    ] {
        assert!(merge_list("skills.d/demo.toml", "", left, right).is_err());
    }
    assert!(merge_list("vendor/demo/lock.toml", "", "", "").is_err());
}

#[test]
fn ordered_layers_effective_trigger_sources_and_budget_exclude_manual_and_demand_bodies() {
    let dir = sample();
    let root = dir.path();
    put(root, "notes/labels.md", "---\ntitle: First\n---\n甲🙂");
    put(root, "notes/catalog.md", "abc");
    put(
        root,
        "notes/palette.md",
        "---\ndescription: look\n---\nlong body",
    );
    put(root,"sets/work.toml","always=['catalog','labels']\non_demand=[{note='palette',when='look'}]\nmanual=['scrapbook']");
    put(
        root,
        "sets/project.toml",
        "always=['catalog','captions']\nmanual=['scrapbook']",
    );
    let c = resolve(root, None).unwrap();
    assert_eq!(
        c.target
            .always
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["labels", "catalog"]
    );
    assert_eq!(c.target.always[0].layer, Layer::Common);
    assert_eq!(c.target.on_demand.len(), 1);
    assert_eq!(c.target.manual, ["scrapbook"]);
    assert_eq!(c.budget.resident_chars, 5);
    assert_eq!(c.budget.index_chars, 14);
    assert_eq!(c.budget.estimated_tokens, 5);
    assert_eq!(
        c.sources(EntryKind::Note, "palette")
            .map(|o| o.set.as_str())
            .collect::<Vec<_>>(),
        ["common", "work"]
    );
    assert!(c
        .sources(EntryKind::Skill, "swatches")
        .any(|o| o.required_by.as_deref() == Some("folio")));
    let delta = resolve(root, Some("project")).unwrap();
    assert_eq!(delta.target.always.len(), 1);
    assert_eq!(delta.target.always[0].id, "captions");
    assert_eq!(delta.target.always[0].layer, Layer::Project);
    assert!(delta.target.manual.is_empty() && delta.target.skills.is_empty());
    assert_eq!(
        delta
            .origins
            .iter()
            .filter(|o| o.source.kind == EntryKind::Note)
            .map(|o| o.set.as_str())
            .collect::<Vec<_>>(),
        ["common", "common", "work", "work", "work", "work", "project", "project", "project"]
    );
}

#[test]
fn mode_or_trigger_conflicts_even_on_inherited_or_project_references() {
    let dir = sample();
    let root = dir.path();
    for text in [
        "manual=['labels']",
        "always=['palette']",
        "on_demand=[{note='palette',when='different'}]",
    ] {
        put(root, "sets/extra.toml", text);
        assert_eq!(resolve(root, Some("extra")).unwrap_err().code, "blocked");
    }
}

#[test]
fn dependencies_before_users_and_exclusion_cycle_and_name_conflicts() {
    let dir = sample();
    let root = dir.path();
    put(
        root,
        "sets/common.toml",
        "skills=['folio','swatches','folio']",
    );
    let c = resolve(root, None).unwrap();
    assert_eq!(
        c.target
            .skills
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        ["swatches", "folio"]
    );
    assert_eq!(c.target.skills[0].files.len(), 2);
    put(root, "skills.d/swatches.toml", "exclude=['codex']");
    assert_eq!(resolve(root, None).unwrap_err().code, "blocked");
    put(root, "skills.d/swatches.toml", "requires=['folio']");
    assert!(resolve(root, None).unwrap_err().message.contains("cyclic"));
    put(root, "skills.d/swatches.toml", "");
    put(
        root,
        "skills/folio/SKILL.md",
        "---\nname: swatches\ndescription: other\n---\n",
    );
    assert!(resolve(root, None)
        .unwrap_err()
        .message
        .contains("same skill name"));
}

#[test]
fn service_identity_normalizes_urls_and_compares_secret_references() {
    let dir = sample();
    let root = dir.path();
    let manifest = "secrets/manifest.toml";
    let original = fs::read_to_string(root.join(manifest)).unwrap();
    put(
        root,
        manifest,
        original.replace("local_only = []", "local_only=['second']"),
    );
    put(root, "sets/work.toml", "mcp=['archive','archive','other']");
    let write = |value: &str| {
        put(root,"mcp/other.toml",format!("transport='http'\nurl='https://CATALOG.paper.invalid:443/mcp'\n[headers]\nauthorization='Bearer ${{secret:{value}}}'"))
    };
    write("archive-pass");
    let c = resolve(root, None).unwrap();
    assert_eq!(c.target.mcp.len(), 2);
    write("second");
    assert!(resolve(root, None)
        .unwrap_err()
        .message
        .contains("different credentials"));
    for (id, key) in [("archive", "second"), ("other", "archive-pass")] {
        put(
            root,
            &format!("mcp/{id}.toml"),
            format!(
                "transport='http'\nurl='https://example.invalid/mcp?api_key=${{secret:{key}}}'"
            ),
        );
    }
    assert_eq!(resolve(root, None).unwrap_err().code, "blocked");
}

#[test]
fn unreviewed_edits_and_plaintext_do_not_reach_the_target_or_diagnostics() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let approved = inventory(root);
    let pinned = lib.reviewed(&approved).unwrap();
    put(root, "notes/labels.md", "unreviewed");
    assert!(lib.reviewed(&approved).is_err());
    assert_eq!(
        compose::resolve(&pinned, binding(root), None, &BTreeMap::new())
            .unwrap_err()
            .code,
        "external_change"
    );
    let token = format!("ghp_{}", "Z".repeat(36));
    put(root, "notes/labels.md", &token);
    let error = resolve(root, None).unwrap_err();
    assert_eq!(error.code, "blocked");
    assert!(!format!("{error:?}").contains(&token));
    put(root, "notes/labels.md", "clean");
    put(
        root,
        "mcp/archive.toml",
        format!("transport='http'\nurl='https://example.invalid/?token={token}'"),
    );
    let error = resolve(root, None).unwrap_err();
    assert!(!format!("{error:?}").contains(&token));
}

fn apply(root: &Path, plan: &RepoChangeset) {
    assert_eq!(plan.parent.as_deref(), Some("base"));
    let host = scan::Host::with_roots(&[root], None);
    scan::precommit_with(plan, Some(root), &host, None).unwrap();
    materialize(root, plan).unwrap();
    Library::open(root).unwrap().validate().unwrap();
}
fn rename(root: &Path, kind: EntryKind, id: &str, to: &str) {
    let lib = Library::open(root).unwrap();
    let plan = lib
        .reviewed(&inventory(root))
        .unwrap()
        .rename_id("base", kind, id, to)
        .unwrap();
    assert!(!serde_json::to_string(&plan)
        .unwrap()
        .contains(root.to_str().unwrap()));
    apply(root, &plan);
}
#[test]
fn rename_note_and_set_updates_all_references_including_header_profiles_and_manual() {
    let dir = sample();
    let root = dir.path();
    put(root, "sets/other.toml", "manual=['palette']");
    rename(root, EntryKind::Note, "palette", "colors");
    let lib = Library::open(root).unwrap();
    assert!(lib
        .note("colors")
        .unwrap()
        .unwrap()
        .contains("name: colors"));
    assert_eq!(lib.set("other").unwrap().unwrap().manual, ["colors"]);
    assert_eq!(
        lib.set("common").unwrap().unwrap().on_demand[0].note,
        "colors"
    );
    rename(root, EntryKind::Set, "work", "desk");
    let layout: format_v1::Layout =
        toml::from_str(&fs::read_to_string(root.join("layouts/mini-daily.toml")).unwrap()).unwrap();
    assert!(layout
        .targets
        .iter()
        .any(|t| t.set.as_deref() == Some("desk")));
    assert!(layout.targets.iter().any(|t| t
        .native_profiles
        .as_ref()
        .is_some_and(|m| m["work"] == "desk")));
    rename(root, EntryKind::Set, "common", "base");
    assert_eq!(Library::open(root).unwrap().common(), "base");
}
#[test]
fn rename_vendor_moves_lock_and_snapshots_and_rewrites_dependencies_and_mcp() {
    let dir = sample();
    let root = dir.path();
    put(
        root,
        "mcp/paint.toml",
        "transport='stdio'\ncommand='${skill_dir:swatches}/tools/paint'",
    );
    rename(root, EntryKind::Skill, "swatches", "inks");
    let lib = Library::open(root).unwrap();
    assert_eq!(
        lib.skill_metadata("folio").unwrap().unwrap().requires,
        ["inks"]
    );
    assert!(fs::read_to_string(root.join("mcp/paint.toml"))
        .unwrap()
        .contains("${skill_dir:inks}"));
    assert_eq!(
        resolve(root, None).unwrap().target.skills[0].root,
        "vendor/inks/default"
    );
    rename(root, EntryKind::Skill, "folio", "book");
    assert!(root.join("skills.d/book.toml").is_file());
    rename(root, EntryKind::Mcp, "archive", "vault");
    assert_eq!(resolve(root, None).unwrap().target.mcp[0].id, "vault");
}

#[test]
fn delete_checks_digest_removes_all_references_and_blocks_live_tombstone() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let entries = inventory(root);
    let view = lib.reviewed(&entries).unwrap();
    let path = "notes/captions.md";
    let bytes = fs::read(root.join(path)).unwrap();
    let expected = format!(
        "{:x}",
        Sha256::digest([path.as_bytes(), &[0, 0], &Sha256::digest(&bytes)].concat())
    );
    assert_eq!(
        view.previous(EntryKind::Note, "captions").unwrap(),
        expected
    );
    assert_eq!(
        view.delete("base", EntryKind::Note, "captions", "stale")
            .unwrap_err()
            .code,
        "plan_changed"
    );
    let plan = view
        .delete("base", EntryKind::Note, "captions", &expected)
        .unwrap();
    apply(root, &plan);
    assert!(!root.join(path).exists());
    assert!(lib.set("work").unwrap().unwrap().on_demand.is_empty());
    assert!(lib.set("personal").unwrap().unwrap().manual.is_empty());
    assert!(fs::read_to_string(root.join("deleted/notes/captions.toml"))
        .unwrap()
        .contains(&expected));
    put(root, path, bytes);
    assert!(lib.validate().unwrap_err().message.contains("live entry"));
}

#[test]
fn logical_skill_digest_includes_lock_metadata_and_mode_and_blocks_dependent_deletion() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let digest = |id| {
        lib.reviewed(&inventory(root))
            .unwrap()
            .previous(EntryKind::Skill, id)
            .unwrap()
    };
    let before = digest("swatches");
    put(root, "skills.d/swatches.toml", "exclude=['other']");
    assert_ne!(before, digest("swatches"));
    let before = digest("swatches");
    let lock = "vendor/swatches/lock.toml";
    put(
        root,
        lock,
        format!("{}\n", fs::read_to_string(root.join(lock)).unwrap()),
    );
    assert_ne!(before, digest("swatches"));
    let view = inventory(root);
    assert!(lib
        .reviewed(&view)
        .unwrap()
        .delete("base", EntryKind::Skill, "swatches", &digest("swatches"))
        .is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let before = digest("folio");
        fs::set_permissions(
            root.join("skills/folio/SKILL.md"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert_ne!(before, digest("folio"));
    }
}

#[test]
fn local_root_in_generated_list_is_rejected_before_commit() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let set = Set {
        title: Some(root.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let plan = RepoChangeset {
        changes: vec![lib.put_set("extra", &set).unwrap()],
        message: "new set".into(),
        parent: None,
    };
    let host = scan::Host::with_roots(&[root], None);
    let error = scan::precommit_with(&plan, Some(root), &host, None).unwrap_err();
    assert_eq!(error.code, "scan_rejected");
    assert!(!root.join("sets/extra.toml").exists());
}

#[test]
fn untracked_package_addition_invalidates_an_already_pinned_view() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let approved = inventory(root);
    let view = lib.reviewed(&approved).unwrap();
    put(root, "skills/folio/new.sh", "unapproved");
    assert_eq!(
        compose::resolve(&view, binding(root), None, &BTreeMap::new())
            .unwrap_err()
            .code,
        "external_change"
    );
}

#[test]
fn renamed_id_cannot_overwrite_an_entry_or_restore_a_deleted_id() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let rename_to = |to| {
        lib.reviewed(&inventory(root))
            .unwrap()
            .rename_id("base", EntryKind::Note, "palette", to)
    };
    assert_eq!(rename_to("labels").unwrap_err().code, "already_exists");
    put(
        root,
        "deleted/notes/old.toml",
        format!("id='old'\nprevious='{}'", "f".repeat(64)),
    );
    assert_eq!(rename_to("old").unwrap_err().code, "already_exists");
    assert!(rename_to("../escape").is_err());
    assert!(lib.note("palette").unwrap().is_some());
}

#[test]
fn a_manual_change_after_delete_preview_does_not_remove_references_or_write_marker() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let approved = inventory(root);
    let view = lib.reviewed(&approved).unwrap();
    let digest = view.previous(EntryKind::Note, "captions").unwrap();
    let plan = view
        .delete("base", EntryKind::Note, "captions", &digest)
        .unwrap();
    put(root, "sets/work.toml", "# edited");
    assert_eq!(materialize(root, &plan).unwrap_err().code, "plan_changed");
    assert!(root.join("notes/captions.md").is_file());
    assert!(!root.join("deleted/notes/captions.toml").exists());
    assert_eq!(lib.set("personal").unwrap().unwrap().manual, ["captions"]);
}

#[test]
fn secret_digest_is_disk_ciphertext_or_a_virtual_local_only_record() {
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    let path = "secrets/archive-pass.age";
    let expected = |data: &[u8]| {
        format!(
            "{:x}",
            Sha256::digest([path.as_bytes(), &[0, 0], &Sha256::digest(data)].concat())
        )
    };
    let digest = || {
        lib.reviewed(&inventory(root))
            .unwrap()
            .previous_secret("archive-pass")
            .unwrap()
    };
    assert_eq!(digest(), expected(&fs::read(root.join(path)).unwrap()));
    fs::remove_file(root.join(path)).unwrap();
    put(root, "secrets/manifest.toml", "local_only=['archive-pass']");
    assert_eq!(digest(), expected(b"local_only"));
    put(
        root,
        "deleted/secrets/archive-pass.toml",
        format!("id='archive-pass'\nprevious='{}'", "0".repeat(64)),
    );
    assert!(lib.validate().is_err());
}

#[test]
fn logical_vendor_digest_uses_reconstructed_bytes_instead_of_storage_parts() {
    struct Joined;
    impl SnapshotVerifier for Joined {
        fn verify(
            &self,
            root: &Path,
            paths: &BTreeSet<String>,
        ) -> Result<BTreeMap<String, SnapshotFile>> {
            let mut files = BTreeMap::new();
            for path in paths.iter().filter(|p| p.ends_with(".md")) {
                let bytes = fs::read(root.join(path))?;
                files.insert(
                    path.clone(),
                    SnapshotFile {
                        sha256: Sha256::digest(&bytes).into(),
                        len: bytes.len() as u64,
                        executable: false,
                    },
                );
            }
            let data = [
                fs::read(root.join("vendor/swatches/default/map.part-01"))?,
                fs::read(root.join("vendor/swatches/default/map.part-02"))?,
            ]
            .concat();
            files.insert(
                "vendor/swatches/default/map".into(),
                SnapshotFile {
                    sha256: Sha256::digest(&data).into(),
                    len: data.len() as u64,
                    executable: true,
                },
            );
            Ok(files)
        }
    }
    let dir = sample();
    let root = dir.path();
    let lib = Library::open(root).unwrap();
    put(root, "vendor/swatches/default/map.part-01", "a");
    put(root, "vendor/swatches/default/map.part-02", "bc");
    let approved = inventory(root);
    let view = lib.reviewed_with(&approved, &Joined).unwrap();
    let mut hash = Sha256::new();
    for path in [
        "vendor/swatches/default/SKILL.md",
        "vendor/swatches/default/map",
        "vendor/swatches/default/references/pairs.md",
        "vendor/swatches/lock.toml",
    ] {
        let reconstructed = path.ends_with("/map");
        hash.update(path);
        hash.update([0, u8::from(reconstructed)]);
        hash.update(Sha256::digest(if reconstructed {
            b"abc".to_vec()
        } else {
            fs::read(root.join(path)).unwrap()
        }));
    }
    assert_eq!(
        view.previous(EntryKind::Skill, "swatches").unwrap(),
        format!("{:x}", hash.finalize())
    );
    assert!(view.skill_files("vendor/swatches/default").is_err());
}

#[test]
fn expanded_stdio_identity_exclusions_and_malformed_sensitive_fields() {
    let dir = sample();
    let root = dir.path();
    put(root, "sets/work.toml", "mcp=['archive','other']");
    let manifest = "secrets/manifest.toml";
    put(
        root,
        manifest,
        fs::read_to_string(root.join(manifest))
            .unwrap()
            .replace("local_only = []", "local_only=['second']"),
    );
    put(
        root,
        "mcp/archive.toml",
        "transport='stdio'\ncommand='${var:tool}'\n[env]\nAPI_KEY='${secret:archive-pass}'",
    );
    let other = "transport='stdio'\ncommand='paint'\n[env]\nAPI_KEY='${secret:second}'";
    put(root, "mcp/other.toml", other);
    let lib = Library::open(root).unwrap();
    let preview = || {
        compose::resolve(
            &lib.reviewed(&inventory(root))?,
            binding(root),
            None,
            &BTreeMap::from([("tool".into(), "paint".into())]),
        )
    };
    assert!(preview()
        .unwrap_err()
        .message
        .contains("different credentials"));
    assert!(resolve(root, None)
        .unwrap_err()
        .message
        .contains("missing or unresolved"));
    put(
        root,
        "mcp/other.toml",
        format!("{other}\n[targets]\nexclude=['codex']"),
    );
    assert_eq!(preview().unwrap().target.mcp.len(), 1);
    for input in [
        "transport='stdio'\ncommand='paint'\nargs=['${secret:second}']",
        "transport='http'\nurl='https://example.invalid'\n[headers]\nAuthorization='cleartext'",
        "transport='http'\nurl='https://example.invalid'\nsecret='cleartext'",
    ] {
        put(root, "mcp/other.toml", input);
        let error = preview().unwrap_err();
        assert!(!format!("{error:?}").contains("cleartext"));
    }
}

#[test]
fn equivalent_default_trigger_collapses_and_preserves_only_on_demand_conditions() {
    let dir = sample();
    let root = dir.path();
    put(
        root,
        "notes/palette.md",
        "---\ndescription: draw\npaths: ['art/*.md']\n---\nbody",
    );
    put(
        root,
        "sets/common.toml",
        "on_demand=[{note='palette'},{note='palette',when='draw'}]",
    );
    let c = resolve(root, None).unwrap();
    assert_eq!(
        c.target
            .on_demand
            .iter()
            .filter(|d| d.id == "palette")
            .count(),
        1
    );
    assert_eq!(c.on_demand_paths["palette"], ["art/*.md"]);
    put(
        root,
        "sets/common.toml",
        "on_demand=[{note='palette'},{note='palette',when='write'}]",
    );
    assert!(resolve(root, None).is_err());
    put(root, "sets/common.toml", "always=['palette']");
    assert!(resolve(root, None).unwrap().on_demand_paths.is_empty());
}

#[test]
fn malformed_metadata_and_missing_variant_are_never_installed() {
    let dir = sample();
    let root = dir.path();
    for (id, text) in [
        ("folio", "requires=['missing']"),
        ("folio", "variants={codex='missing'}"),
        ("swatches", "variants={codex='unknown'}"),
        ("folio", "exclude=['../bad']"),
        ("folio", "requires=['folio']"),
    ] {
        let path = format!("skills.d/{id}.toml");
        put(root, &path, text);
        assert!(resolve(root, None).is_err());
        put(root, &path, "");
    }
    put(
        root,
        "skills/folio/SKILL.md",
        "---\nname: incomplete\n---\n",
    );
    let c = resolve(root, None).unwrap();
    assert!(c.target.skills.iter().all(|s| s.id != "folio"));
    assert!(c
        .unreadable
        .contains_key(&(continuo_core::v2::effects::Slot::Skill, "folio".into())));
}

#[test]
fn only_is_checked_against_the_references_of_its_own_set() {
    let dir = sample();
    let root = dir.path();
    let good = "always=['labels']\nskills=['folio']\nmcp=['archive']\n\
        [only.notes]\nlabels=['hermes','codex']\n[only.skills]\nfolio=['codex']\n[only.mcp]\narchive=['someone-new']";
    put(root, "sets/work.toml", good);
    let lib = Library::open(root).unwrap();
    // An agent without an adapter on this device is not a mistake.
    lib.validate().unwrap();
    let text = lib.set("work").unwrap().unwrap().canonical_toml().unwrap();
    let again: Set = toml::from_str(&text).unwrap();
    assert_eq!(again.only.notes["labels"], ["codex", "hermes"]);
    assert_eq!(again.canonical_toml().unwrap(), text);
    assert!(!toml::from_str::<Set>("always=['labels']")
        .unwrap()
        .canonical_toml()
        .unwrap()
        .contains("only"));
    for bad in [
        "[only.notes]\nlabels=['codex']",
        "always=['labels']\n[only.skills]\nlabels=['codex']",
        "always=['labels']\n[only.notes]\nlabels=[]",
        "always=['labels']\n[only.notes]\nlabels=['codex','codex']",
        "always=['labels']\n[only.notes]\nlabels=['Not An Id']",
        "always=['labels']\n[only.sets]\nlabels=['codex']",
    ] {
        put(root, "sets/work.toml", bad);
        assert!(
            Library::open(root).and_then(|l| l.validate()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_merge_never_widens_who_gets_an_entry() {
    let path = "sets/work.toml";
    let all = "always=['a']\nskills=['s']\nmcp=['m']\n";
    let limits = |agent: &str| {
        format!("{all}[only.notes]\na=['{agent}']\n[only.skills]\ns=['{agent}']\n[only.mcp]\nm=['{agent}']\n")
    };
    let merge = |base: &str, left: &str, right: &str| {
        let merged = merge_list(path, base, left, right);
        assert_eq!(
            merged.as_ref().ok(),
            merge_list(path, base, right, left).as_ref().ok()
        );
        merged.map(|text| toml::from_str::<Set>(&text).unwrap())
    };
    // An unrelated change on the other side keeps every limit.
    let other = format!(
        "title='Desk'\n{}",
        limits("codex").replace("['a']\n", "['a','b']\n")
    );
    let set = merge(&limits("codex"), &limits("codex"), &other).unwrap();
    assert_eq!(set.always, ["a", "b"]);
    for only in [
        &set.only.notes["a"],
        &set.only.skills["s"],
        &set.only.mcp["m"],
    ] {
        assert_eq!(only, &["codex"]);
    }
    // One side sets, changes or lifts a limit: that decision stands.
    assert_eq!(
        merge(all, all, &limits("codex")).unwrap().only.mcp["m"],
        ["codex"]
    );
    assert!(merge(&limits("codex"), all, &limits("codex"))
        .unwrap()
        .only
        .is_empty());
    // Both sides touched the same entry: a person decides, whatever the kind.
    assert!(merge(all, &limits("codex"), &limits("hermes")).is_err());
    assert!(merge(&limits("codex"), all, &limits("hermes")).is_err());
    for (kind, id) in [("notes", "a"), ("skills", "s"), ("mcp", "m")] {
        let list = if kind == "notes" { "always" } else { kind };
        let base = format!("{list}=['{id}']\n[only.{kind}]\n{id}=['codex']\n");
        let wider = format!("{list}=['{id}']\n[only.{kind}]\n{id}=['codex','hermes']\n");
        assert!(
            merge(&base, "", &wider).is_err(),
            "removed here, widened there"
        );
        assert!(merge(&base, "", &base).unwrap().only.is_empty());
        // Added on both sides, once without a limit.
        assert!(merge("", &format!("{list}=['{id}']\n"), &base).is_err());
    }
    // How a note loads and who gets it are one decision.
    assert!(merge(
        all,
        &limits("codex"),
        "manual=['a']\nskills=['s']\nmcp=['m']\n"
    )
    .is_err());
}

#[test]
fn only_installs_for_the_listed_agents_and_any_set_can_let_an_entry_through() {
    let dir = sample();
    let root = dir.path();
    let limited = |agent: &str| {
        format!(
            "always=['labels']\nskills=['swatches']\nmcp=['archive']\n[only.notes]\nlabels=['{agent}']\n\
             [only.skills]\nswatches=['{agent}']\n[only.mcp]\narchive=['{agent}']"
        )
    };
    let count = |c: &compose::Composition| {
        (
            c.target.always.len(),
            c.target.skills.len(),
            c.target.mcp.len(),
        )
    };
    put(root, "sets/work.toml", "");
    put(root, "sets/common.toml", limited("codex"));
    assert_eq!(count(&resolve(root, None).unwrap()), (1, 1, 1));
    put(root, "sets/common.toml", limited("hermes"));
    assert_eq!(count(&resolve(root, None).unwrap()), (0, 0, 0));
    // The persona set names them without a limit.
    put(
        root,
        "sets/work.toml",
        "always=['labels']\nskills=['swatches']\nmcp=['archive']",
    );
    assert_eq!(count(&resolve(root, None).unwrap()), (1, 1, 1));
    // Kept from this agent, so not pulled in by a skill that needs it either.
    put(root, "sets/work.toml", "skills=['folio']");
    assert_eq!(resolve(root, None).unwrap_err().code, "blocked");
    // The limit applies first and the skill's own exclusion after it.
    put(root, "sets/work.toml", "");
    put(root, "sets/common.toml", limited("codex"));
    put(root, "skills.d/swatches.toml", "exclude=['codex']");
    assert_eq!(count(&resolve(root, None).unwrap()), (1, 0, 1));
}

#[test]
fn a_limit_follows_a_rename_and_leaves_with_its_entry() {
    let dir = sample();
    let root = dir.path();
    let text =
        "always=['labels']\nskills=['folio']\nmcp=['archive']\n[only.notes]\nlabels=['codex']\n\
        [only.skills]\nfolio=['codex']\n[only.mcp]\narchive=['codex']";
    put(root, "sets/work.toml", text);
    rename(root, EntryKind::Note, "labels", "tags");
    rename(root, EntryKind::Skill, "folio", "book");
    rename(root, EntryKind::Mcp, "archive", "vault");
    let lib = Library::open(root).unwrap();
    let only = lib.set("work").unwrap().unwrap().only;
    assert_eq!(only.notes.keys().collect::<Vec<_>>(), ["tags"]);
    assert_eq!(only.skills.keys().collect::<Vec<_>>(), ["book"]);
    assert_eq!(only.mcp.keys().collect::<Vec<_>>(), ["vault"]);

    let entries = inventory(root);
    let view = lib.reviewed(&entries).unwrap();
    let version = view.previous(EntryKind::Note, "tags").unwrap();
    let plan = view
        .delete("base", EntryKind::Note, "tags", &version)
        .unwrap();
    apply(root, &plan);
    let set = Library::open(root).unwrap().set("work").unwrap().unwrap();
    assert!(set.always.is_empty() && set.only.notes.is_empty());
    assert_eq!(set.only.skills.len(), 1);
}
