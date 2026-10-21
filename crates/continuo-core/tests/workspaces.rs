use continuo_core::{
    adapters::Registry,
    api::{Policy, Service},
    crypto, sync,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;
fn fixture() -> (tempfile::TempDir, PathBuf, Service) {
    let t = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(t.path()).unwrap();
    let s = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
    (t, root, s)
}
fn create(s: &Service, kind: &str, name: &str, data: Value) -> Value {
    s.call(
        "entity.create",
        json!({"kind":kind,"name":name,"data":data}),
    )
    .unwrap()
}
fn preview(s: &Service, w: &Value, agent: &str) -> Value {
    s.call(
        "workspace.preview",
        json!({"id":w["id"],"target_agent":agent}),
    )
    .unwrap()
}
fn generate(s: &Service, w: &Value, agent: &str) -> Value {
    let p = preview(s, w, agent);
    s.call(
        "workspace.generate",
        json!({"id":w["id"],"target_agent":agent,"plan_digest":p["plan_digest"]}),
    )
    .unwrap()
}
fn project() -> Value {
    json!({"id":Uuid::new_v4().to_string(),"name":"Example","kind":"git","remote":"https://example.invalid/team/project.git"})
}
fn map(s: &Service, w: &Value, p: &Value, path: &Path) -> Value {
    let i = s.call("workspace.inspect", json!({"id":w["id"]})).unwrap();
    s.call("workspace.map_project",json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"expected_mapping_revision":i["binding_revision"],"project_id":p["id"],"path":path})).unwrap()
}
#[test]
fn three_adapter_contracts_generate_workspace_context_without_source_or_global_home_changes() {
    let (_t, root, s) = fixture();
    let p = project();
    let repo = root.join("source");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("main.rs"), "PRIVATE SOURCE").unwrap();
    let prompt = create(
        &s,
        "prompt",
        "Prompt",
        json!({"body":"Always verify results."}),
    );
    let r = create(
        &s,
        "reference",
        "Business",
        json!({"description":"Read when needed","body":"REFERENCE BODY NOT RESIDENT"}),
    );
    let skill = s
        .call(
            "capability.import_text",
            json!({"name":"Review","body":"SKILL BODY NOT RESIDENT"}),
        )
        .unwrap();
    let inspected = s
        .call("capability.inspect", json!({"id":skill["id"]}))
        .unwrap();
    s.call("capability.review",json!({"id":skill["id"],"expected_revision":skill["heads"][0]["revision"],"expected_digest":inspected["digest"]})).unwrap();
    let identity = create(
        &s,
        "identity",
        "Role",
        json!({"instructions":"Communicate in Chinese.","prompt_ids":[prompt["id"]]}),
    );
    let preset = create(
        &s,
        "preset",
        "Preset",
        json!({"identity_id":identity["id"],"reference_ids":[r["id"]]}),
    );
    let w = create(
        &s,
        "workspace",
        "Chat",
        json!({"instructions":"Workspace rules.","source_id":preset["id"],"reference_ids":[r["id"]],"capability_ids":[skill["id"]],"projects":[p]}),
    );
    map(&s, &w, &p, &repo);
    for a in Registry::default().list() {
        let plan = preview(&s, &w, a.id);
        let path = PathBuf::from(plan["directory"].as_str().unwrap());
        assert!(!path.exists(), "preview must not write");
        let text = plan["resident_instructions"].as_str().unwrap();
        assert!(text.contains("Workspace rules."));
        assert!(text.contains("Communicate in Chinese."));
        assert!(text.contains("Always verify"));
        assert!(!text.contains("BODY NOT RESIDENT"));
        assert!(!text.contains(repo.to_str().unwrap()));
        assert_eq!(plan["reference_count"], 1);
        generate(&s, &w, a.id);
        let layout = Registry::default()
            .get(a.id)
            .unwrap()
            .workspace_layout()
            .unwrap();
        assert_eq!(
            fs::read_to_string(path.join(layout.instruction_file)).unwrap(),
            text
        );
        assert!(path
            .join(layout.skills_directory)
            .join(format!("continuo-{}", skill["id"].as_str().unwrap()))
            .join("SKILL.md")
            .is_file());
        assert!(fs::read_to_string(path.join("PROJECTS.md"))
            .unwrap()
            .contains(repo.to_str().unwrap()));
        assert!(!path.join("main.rs").exists());
        assert_eq!(
            fs::read_to_string(repo.join("main.rs")).unwrap(),
            "PRIVATE SOURCE"
        );
        assert_eq!(plan["agent_started"], false);
        assert_eq!(path.join(".git").is_dir(), layout.needs_git_root);
        assert_eq!(
            generate(&s, &w, a.id)["directory"],
            plan["directory"],
            "idempotent generation"
        );
    }
}
#[test]
fn project_mapping_cas_reference_changes_and_source_changes_invalidate_old_previews() {
    let (_t, root, s) = fixture();
    let p = project();
    let repo = root.join("source");
    fs::create_dir(&repo).unwrap();
    let prompt = create(&s, "prompt", "Prompt", json!({"body":"first"}));
    let w = create(
        &s,
        "workspace",
        "Chat",
        json!({"prompt_ids":[prompt["id"]],"projects":[p]}),
    );
    let plan = preview(&s, &w, "codex");
    let bound = map(&s, &w, &p, &repo);
    assert_eq!(
        s.call(
            "workspace.generate",
            json!({"id":w["id"],"target_agent":"codex","plan_digest":plan["plan_digest"]})
        )
        .unwrap_err()
        .code,
        "workspace_plan_changed"
    );
    assert_eq!(s.call("workspace.map_project",json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"expected_mapping_revision":"none","project_id":p["id"],"path":repo})).unwrap_err().code,"workspace_mapping_conflict");
    let g = generate(&s, &w, "codex");
    let old = PathBuf::from(g["directory"].as_str().unwrap());
    fs::write(old.join("notes.md"), "user notes").unwrap();
    s.call("entity.update",json!({"id":prompt["id"],"expected_revision":prompt["heads"][0]["revision"],"data":{"body":"second"}})).unwrap();
    let i = s.call("workspace.inspect", json!({"id":w["id"]})).unwrap();
    assert_eq!(i["generations"]["codex"]["source_changed"], true);
    let g2 = generate(&s, &w, "codex");
    assert_ne!(g["directory"], g2["directory"]);
    assert_eq!(
        fs::read_to_string(old.join("notes.md")).unwrap(),
        "user notes"
    );
    let mut data = w["heads"][0]["data"].clone();
    data["projects"][0]["remote"] = json!("https://example.invalid/different.git");
    let changed = s
        .call(
            "entity.update",
            json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"data":data}),
        )
        .unwrap();
    let i = s.call("workspace.inspect", json!({"id":w["id"]})).unwrap();
    assert_eq!(i["projects"][0]["state"], "reference_changed");
    assert_eq!(i["binding_revision"], bound["binding_revision"]);
    let next = preview(&s, &changed, "codex");
    assert_eq!(next["projects"][0]["state"], "reference_changed");
}
#[test]
fn invalid_portable_paths_secrets_and_read_only_generation_are_rejected() {
    let (_t, root, s) = fixture();
    for remote in [
        "/tmp/repo",
        "file:///tmp/repo",
        "https://token@example.invalid/r",
        "https://example.invalid/r?token=secret",
        "https://example.invalid/../r",
    ] {
        let mut p = project();
        p["remote"] = json!(remote);
        assert!(s
            .call(
                "entity.create",
                json!({"kind":"workspace","name":"Bad","data":{"projects":[p]}})
            )
            .is_err());
    }
    assert!(s.call("entity.create",json!({"kind":"workspace","name":"Bad","data":{"projects":[{"id":Uuid::new_v4().to_string(),"name":"local","kind":"local","remote":null,"path":"/tmp/local"}]}})).is_err());
    let w = create(&s, "workspace", "Chat", json!({"instructions":"hello"}));
    let p = preview(&s, &w, "codex");
    let ro = Service::open(&root.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(
        ro.call(
            "workspace.generate",
            json!({"id":w["id"],"target_agent":"codex","plan_digest":p["plan_digest"]})
        )
        .unwrap_err()
        .code,
        "permission_denied"
    );
    assert_eq!(
        ro.call(
            "workspace.reveal",
            json!({"id":w["id"],"target_agent":"codex"})
        )
        .unwrap_err()
        .code,
        "permission_denied"
    );
    assert!(!Path::new(p["directory"].as_str().unwrap()).exists());
}
#[test]
fn generated_edits_symlinks_and_deleted_sources_are_preserved_and_block_unsafe_reuse() {
    let (_t, root, s) = fixture();
    let p = project();
    let w = create(
        &s,
        "workspace",
        "Chat",
        json!({"instructions":"one","projects":[p]}),
    );
    let g = generate(&s, &w, "codex");
    let dir = PathBuf::from(g["directory"].as_str().unwrap());
    fs::write(dir.join("AGENTS.md"), "external edit").unwrap();
    assert_eq!(
        s.call(
            "workspace.generate",
            json!({"id":w["id"],"target_agent":"codex","plan_digest":g["plan_digest"]})
        )
        .unwrap_err()
        .code,
        "workspace_modified"
    );
    assert_eq!(
        fs::read_to_string(dir.join("AGENTS.md")).unwrap(),
        "external edit"
    );
    #[cfg(unix)]
    {
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(s.call("workspace.map_project",json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"expected_mapping_revision":"none","project_id":p["id"],"path":link})).is_err());
    }
    s.call(
        "entity.delete",
        json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"]}),
    )
    .unwrap();
    assert!(s
        .call(
            "workspace.preview",
            json!({"id":w["id"],"target_agent":"codex"})
        )
        .is_err());
    assert!(dir.is_dir());
}
#[test]
fn markdown_edits_rebuild_index_and_keep_local_bindings_out_of_portable_events() {
    let (_t, root, s) = fixture();
    let p = project();
    let repo = root.join("source");
    fs::create_dir(&repo).unwrap();
    let w = create(
        &s,
        "workspace",
        "Chat",
        json!({"instructions":"first","projects":[p]}),
    );
    map(&s, &w, &p, &repo);
    generate(&s, &w, "codex");
    let source = s.call("document.info", json!({"id":w["id"]})).unwrap()["paths"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert!(source.contains("/workspaces/"));
    let text = fs::read_to_string(&source).unwrap();
    fs::write(&source, text.replace("\nfirst", "\nsecond")).unwrap();
    s.call("document.reconcile", json!({})).unwrap();
    let w2 = s.call("entity.get", json!({"id":w["id"]})).unwrap();
    assert_eq!(w2["heads"][0]["data"]["instructions"], "second");
    assert!(preview(&s, &w2, "codex")["resident_instructions"]
        .as_str()
        .unwrap()
        .contains("second"));
    let events = s.store.events().unwrap();
    let dir = s.store.data_dir.clone();
    drop(s);
    for file in [
        "continuo.sqlite",
        "continuo.sqlite-shm",
        "continuo.sqlite-wal",
    ] {
        let _ = fs::remove_file(dir.join(file));
    }
    let rebuilt = Service::open(&dir, Policy::local_user()).unwrap();
    assert_eq!(
        rebuilt
            .call("workspace.inspect", json!({"id":w["id"]}))
            .unwrap()["projects"][0]["state"],
        "bound"
    );
    let other = Service::open(&root.join("other"), Policy::local_user()).unwrap();
    other.store.import_events(&events).unwrap();
    let i = other
        .call("workspace.inspect", json!({"id":w["id"]}))
        .unwrap();
    assert_eq!(i["projects"][0]["state"], "unbound");
    assert_eq!(i["generations"], json!({}));
    assert!(!serde_json::to_string(&events)
        .unwrap()
        .contains(repo.to_str().unwrap()));
}
#[test]
fn bare_git_sync_preserves_workspace_conflicts_tombstones_and_device_mapping_separation() {
    let (t, root, a) = fixture();
    let remote = root.join("remote.git");
    assert!(Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    let key = root.join("key");
    crypto::generate_key(&key).unwrap();
    let policy = Policy {
        sync: true,
        ..Policy::local_user()
    };
    let a = Service::open(&a.store.data_dir, policy).unwrap();
    let b = Service::open(&root.join("b"), policy).unwrap();
    for s in [&a, &b] {
        sync::configure(&s.store, remote.to_str().unwrap(), key.to_str().unwrap()).unwrap();
    }
    let p = project();
    let w = create(
        &a,
        "workspace",
        "Chat",
        json!({"instructions":"base","projects":[p]}),
    );
    let repo = root.join("project");
    fs::create_dir(&repo).unwrap();
    map(&a, &w, &p, &repo);
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    assert_eq!(
        b.call("workspace.inspect", json!({"id":w["id"]})).unwrap()["projects"][0]["state"],
        "unbound"
    );
    a.call(
        "entity.delete",
        json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"]}),
    )
    .unwrap();
    let mut data = w["heads"][0]["data"].clone();
    data["instructions"] = json!("on b");
    b.call(
        "entity.update",
        json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"data":data}),
    )
    .unwrap();
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    a.call("sync.run", json!({})).unwrap();
    let v = a.call("entity.get", json!({"id":w["id"]})).unwrap();
    assert_eq!(v["conflicted"], true);
    assert_eq!(v["heads"].as_array().unwrap().len(), 2);
    assert!(a
        .call(
            "workspace.preview",
            json!({"id":w["id"],"target_agent":"codex"})
        )
        .is_err());
    drop(t);
}
#[test]
fn upgrade_fences_an_already_open_previous_markdown_writer() {
    let (_t, root, _s) = fixture();
    let old = rusqlite::Connection::open(root.join("vault/continuo.sqlite")).unwrap();
    old.create_scalar_function(
        "continuo_markdown_writer",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| Ok(3_i32),
    )
    .unwrap();
    old.execute_batch("PRAGMA user_version=3; DROP TRIGGER markdown_metadata_UPDATE; CREATE TRIGGER markdown_metadata_UPDATE BEFORE UPDATE ON metadata BEGIN SELECT CASE WHEN continuo_markdown_writer()!=3 THEN RAISE(ABORT, 'Legacy writer') END; END;").unwrap();
    old.execute("UPDATE metadata SET value=value WHERE key='device_id'", [])
        .unwrap();
    let s = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
    assert!(old
        .execute("UPDATE metadata SET value='old' WHERE key='device_id'", [])
        .is_err());
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        10
    );
    assert!(!s.store.device_id().unwrap().is_empty());
}

#[test]
fn source_symlinks_edit_real_files_detect_changes_and_never_delete_source() {
    let (_t, root, s) = fixture();
    let p = project();
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("app.rs"), "ORIGINAL").unwrap();
    let w = create(&s, "workspace", "Linked", json!({"projects":[p]}));
    map(&s, &w, &p, &source);
    for agent in ["claude-code", "codex", "hermes"] {
        let plan = generate(&s, &w, agent);
        let directory = PathBuf::from(plan["directory"].as_str().unwrap());
        let relative = plan["links"][0]["path"].as_str().unwrap();
        let link = directory.join(relative);
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), source);
        fs::write(link.join("app.rs"), "EDITED THROUGH LINK").unwrap();
        assert_eq!(
            fs::read_to_string(source.join("app.rs")).unwrap(),
            "EDITED THROUGH LINK"
        );
        assert!(fs::read_to_string(directory.join("PROJECTS.md"))
            .unwrap()
            .contains(relative));
        let inspection = s.call("workspace.inspect", json!({"id":w["id"]})).unwrap();
        assert_eq!(
            inspection["generations"][agent]["links"][0]["state"],
            "ready"
        );
        assert_eq!(inspection["generations"][agent]["files_intact"], true);
    }
    let plan = preview(&s, &w, "codex");
    let directory = PathBuf::from(plan["directory"].as_str().unwrap());
    let link = directory.join(plan["links"][0]["path"].as_str().unwrap());
    let another = root.join("another");
    fs::create_dir(&another).unwrap();
    fs::remove_file(&link).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&another, &link).unwrap();
    let i = s.call("workspace.inspect", json!({"id":w["id"]})).unwrap();
    assert_eq!(i["generations"]["codex"]["links"][0]["state"], "changed");
    assert_eq!(
        s.call(
            "workspace.generate",
            json!({"id":w["id"],"target_agent":"codex","plan_digest":plan["plan_digest"]})
        )
        .unwrap_err()
        .code,
        "workspace_modified"
    );
    assert_eq!(fs::read_link(&link).unwrap(), another);
    let moved = root.join("moved");
    fs::rename(&source, &moved).unwrap();
    let i = s.call("workspace.inspect", json!({"id":w["id"]})).unwrap();
    assert_eq!(
        i["generations"]["claude-code"]["links"][0]["state"],
        "source_missing"
    );
    assert_eq!(i["projects"][0]["state"], "unavailable");
    map(&s, &w, &p, &moved);
    let regenerated = generate(&s, &w, "codex");
    assert_ne!(regenerated["directory"], plan["directory"]);
    let new_link = PathBuf::from(regenerated["directory"].as_str().unwrap())
        .join(regenerated["links"][0]["path"].as_str().unwrap());
    assert_eq!(fs::read_link(&new_link).unwrap(), moved);
    s.call(
        "entity.delete",
        json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"]}),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(moved.join("app.rs")).unwrap(),
        "EDITED THROUGH LINK"
    );
    assert!(fs::symlink_metadata(new_link)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn candidate_search_is_bounded_read_only_matches_git_urls_and_does_not_follow_symlinks() {
    let (_t, root, s) = fixture();
    let p = project();
    let w = create(&s, "workspace", "Search", json!({"projects":[p]}));
    let search = root.join("projects");
    fs::create_dir(&search).unwrap();
    let matching = search.join("renamed");
    fs::create_dir(&matching).unwrap();
    fs::create_dir(matching.join(".git")).unwrap();
    fs::write(
        matching.join(".git/config"),
        "[remote \"origin\"]\n url = git@example.invalid:team/project.git\n",
    )
    .unwrap();
    let name_hint = search.join("project");
    fs::create_dir(&name_hint).unwrap();
    fs::create_dir(name_hint.join(".git")).unwrap();
    fs::write(
        name_hint.join(".git/config"),
        "[remote \"origin\"]\nurl = https://other.invalid/unrelated.git\n",
    )
    .unwrap();
    let external = root.join("outside");
    fs::create_dir(&external).unwrap();
    fs::create_dir(external.join(".git")).unwrap();
    fs::write(
        external.join(".git/config"),
        "[remote \"origin\"]\nurl = https://example.invalid/team/project.git\n",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&external, search.join("external-link")).unwrap();
    let found = s
        .call(
            "workspace.find_projects",
            json!({"id":w["id"],"project_id":p["id"],"root":search,"max_depth":3}),
        )
        .unwrap();
    assert_eq!(found["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(found["candidates"][0]["path"], matching.to_str().unwrap());
    assert_eq!(found["candidates"][0]["match"], "remote");
    assert_eq!(found["candidates"][1]["match"], "name");
    assert_eq!(
        s.call("workspace.inspect", json!({"id":w["id"]})).unwrap()["binding_revision"],
        "none"
    );
    assert!(s
        .call(
            "workspace.find_projects",
            json!({"id":w["id"],"project_id":p["id"],"root":"/"})
        )
        .is_err());
    assert!(s
        .call(
            "workspace.find_projects",
            json!({"id":w["id"],"project_id":p["id"],"root":search,"max_depth":7})
        )
        .is_err());
    assert!(s.call("workspace.map_project",json!({"id":w["id"],"project_id":p["id"],"expected_revision":w["heads"][0]["revision"],"expected_mapping_revision":"none","path":root})).is_err());
}

#[test]
fn clone_preview_confirmation_permissions_cas_and_destination_preservation_precede_network() {
    let (_t, root, mut s) = fixture();
    let p = project();
    let w = create(&s, "workspace", "Clone", json!({"projects":[p]}));
    let request =
        json!({"id":w["id"],"project_id":p["id"],"parent":root,"directory_name":"checkout"});
    let plan = s.call("workspace.clone_preview", request.clone()).unwrap();
    assert!(!root.join("checkout").exists());
    let mut clone = request.clone();
    clone["plan_digest"] = plan["plan_digest"].clone();
    clone["confirm_clone"] = json!(true);
    assert_eq!(
        s.call("workspace.clone_project", clone.clone())
            .unwrap_err()
            .code,
        "permission_denied"
    );
    s.policy.sync = true;
    clone["confirm_clone"] = json!(false);
    assert_eq!(
        s.call("workspace.clone_project", clone.clone())
            .unwrap_err()
            .code,
        "project_clone_confirmation_required"
    );
    clone["confirm_clone"] = json!(true);
    s.call(
        "entity.update",
        json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"name":"Edited"}),
    )
    .unwrap();
    assert_eq!(
        s.call("workspace.clone_project", clone).unwrap_err().code,
        "project_clone_plan_changed"
    );
    assert!(!root.join("checkout").exists());
    fs::create_dir(root.join("checkout")).unwrap();
    fs::write(root.join("checkout/keep"), "KEEP").unwrap();
    assert_eq!(
        s.call("workspace.clone_preview", request.clone())
            .unwrap_err()
            .code,
        "project_destination_exists"
    );
    assert_eq!(
        fs::read_to_string(root.join("checkout/keep")).unwrap(),
        "KEEP"
    );
    let mut bad = request;
    bad["directory_name"] = json!("../escape");
    assert!(s.call("workspace.clone_preview", bad).is_err());
    let read = Service::open(&root.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(
        read.call(
            "workspace.find_projects",
            json!({"id":w["id"],"project_id":p["id"],"root":root})
        )
        .unwrap_err()
        .code,
        "permission_denied"
    );
    assert_eq!(
        read.call("workspace.choose_directory", json!({"purpose":"source"}))
            .unwrap_err()
            .code,
        "permission_denied"
    );
}
