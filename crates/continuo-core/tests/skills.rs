use continuo_core::{
    api::{Policy, Service},
    crypto, skill,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn fixture() -> (tempfile::TempDir, PathBuf, Service) {
    let t = tempfile::tempdir().unwrap();
    let p = fs::canonicalize(t.path()).unwrap();
    let s = Service::open(
        &p.join("vault"),
        Policy {
            sync: true,
            ..Policy::local_user()
        },
    )
    .unwrap();
    (t, p, s)
}
fn package(p: &Path, name: &str, body: &str) {
    fs::create_dir_all(p.join("references")).unwrap();
    fs::create_dir_all(p.join("scripts")).unwrap();
    fs::create_dir_all(p.join("assets")).unwrap();
    fs::write(p.join("SKILL.md"),format!("---\nname: {name}\ndescription: Useful workflow\nmetadata:\n  author: fixture\n---\n\n# Original skill\n{body}\nRead references/guide.md when needed.\n")).unwrap();
    fs::write(
        p.join("references/guide.md"),
        "PRIVATE RESOURCE NOT RESIDENT",
    )
    .unwrap();
    fs::write(p.join("scripts/run.sh"), "#!/bin/sh\nprintf no-execution\n").unwrap();
    fs::write(p.join("assets/binary.bin"), [0, 255, 128, 1]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p.join("scripts/run.sh"), fs::Permissions::from_mode(0o700)).unwrap();
    }
}
fn import(s: &Service, path: &Path, id: Option<&Value>) -> Value {
    let p = s.call("skill.preview_local", json!({"path":path})).unwrap();
    let mut args = json!({"ticket":p["ticket"],"package_digest":p["candidates"][0]["package"]["digest"],"confirm_import":true});
    if let Some(e) = id {
        args["id"] = e["id"].clone();
        args["expected_revision"] = e["heads"][0]["revision"].clone();
    }
    s.call("skill.import", args).unwrap()
}
fn entity(s: &Service, kind: &str, name: &str, data: Value) -> Value {
    s.call(
        "entity.create",
        json!({"kind":kind,"name":name,"data":data}),
    )
    .unwrap()
}
#[test]
fn full_package_roundtrip_is_readonly_preserves_metadata_binary_modes_and_external_source() {
    let (_t, p, s) = fixture();
    let source = p.join("research");
    package(&source, "research", "Use scripts/run.sh.");
    let original = fs::read(source.join("SKILL.md")).unwrap();
    let e = import(&s, &source, None);
    let i = s.call("skill.inspect", json!({"id":e["id"]})).unwrap();
    let dir = PathBuf::from(i["directory"].as_str().unwrap());
    assert_eq!(fs::read(dir.join("SKILL.md")).unwrap(), original);
    assert_eq!(
        fs::read(dir.join("assets/binary.bin")).unwrap(),
        [0, 255, 128, 1]
    );
    assert_eq!(i["editable"], false);
    assert_eq!(e["heads"][0]["data"]["body"], "");
    assert_eq!(i["package"]["files"].as_array().unwrap().len(), 4);
    let read = s
        .call(
            "skill.read_file",
            json!({"id":e["id"],"relative":"assets/binary.bin"}),
        )
        .unwrap();
    assert!(read["content"].is_null());
    assert_eq!(fs::read(source.join("SKILL.md")).unwrap(), original);
    assert!(s
        .call(
            "skill.read_file",
            json!({"id":e["id"],"relative":"../outside"})
        )
        .is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            fs::metadata(dir.join("scripts/run.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o100,
            0
        );
    }
}
#[test]
fn three_adapters_link_complete_packages_preserve_native_resources_and_rollback() {
    let (_t, p, s) = fixture();
    let source = p.join("research");
    package(&source, "research", "SKILL BODY NEVER RESIDENT");
    let e = import(&s, &source, None);
    let role = entity(
        &s,
        "identity",
        "Role",
        json!({"instructions":"RESIDENT","capability_ids":[e["id"]]}),
    );
    for agent in ["claude-code", "codex", "hermes"] {
        let home = p.join(agent);
        fs::create_dir(&home).unwrap();
        let target=s.call("target.map",json!({"expected_revision":"none","target_agent":agent,"config_root":home,"profile":"default","label":agent})).unwrap();
        let target_id = target["target"]["id"].clone();
        let plan = s
            .call(
                "configuration.preview",
                json!({"id":role["id"],"target_id":target_id}),
            )
            .unwrap();
        assert!(!plan["resident_instructions"]
            .as_str()
            .unwrap()
            .contains("SKILL BODY NEVER RESIDENT"));
        let applied=s.call("configuration.apply",json!({"id":role["id"],"target_id":target_id,"plan_digest":plan["plan_digest"],"confirm_apply":true})).unwrap();
        let link = home.join("skills/research");
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            fs::read(link.join("assets/binary.bin")).unwrap(),
            [0, 255, 128, 1]
        );
        assert_eq!(
            s.call("configuration.inspect", json!({"target_id":target_id}))
                .unwrap()["file_state"],
            "applied"
        );
        let rev = applied["revision"].clone();
        s.call(
            "configuration.rollback",
            json!({"target_id":target_id,"expected_revision":rev}),
        )
        .unwrap();
        assert!(!link.exists());
        assert!(source.join("SKILL.md").exists());
    }
    let w = entity(
        &s,
        "workspace",
        "Workspace",
        json!({"capability_ids":[e["id"]]}),
    );
    for agent in ["claude-code", "codex", "hermes"] {
        let preview = s
            .call(
                "workspace.preview",
                json!({"id":w["id"],"target_agent":agent}),
            )
            .unwrap();
        let generated = s
            .call(
                "workspace.generate",
                json!({"id":w["id"],"target_agent":agent,"plan_digest":preview["plan_digest"]}),
            )
            .unwrap();
        let dir = PathBuf::from(generated["directory"].as_str().unwrap());
        let folder = match agent {
            "claude-code" => ".claude",
            "codex" => ".agents",
            _ => ".hermes",
        };
        let link = dir.join(folder).join("skills/research");
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            fs::read(link.join("SKILL.md")).unwrap(),
            fs::read(source.join("SKILL.md")).unwrap()
        );
    }
}
#[test]
fn package_updates_cas_and_restore_keep_all_history_and_old_files() {
    let (_t, p, s) = fixture();
    let source = p.join("research");
    package(&source, "research", "VERSION ONE");
    let first = import(&s, &source, None);
    let original = first["heads"][0]["revision"].clone();
    let old_digest = first["heads"][0]["data"]["package"]["digest"].clone();
    package(&source, "research", "VERSION TWO");
    let preview = s
        .call("skill.preview_local", json!({"path":source}))
        .unwrap();
    let mut request = json!({"ticket":preview["ticket"],"package_digest":preview["candidates"][0]["package"]["digest"],"id":first["id"],"expected_revision":original,"confirm_import":false});
    assert_eq!(
        s.call("skill.import", request.clone()).unwrap_err().code,
        "skill_confirmation_required"
    );
    request["confirm_import"] = json!(true);
    let second = s.call("skill.import", request.clone()).unwrap();
    assert_ne!(second["heads"][0]["data"]["package"]["digest"], old_digest);
    assert_eq!(
        s.call("skill.import", request).unwrap_err().code,
        "revision_conflict"
    );
    let restored=s.call("skill.restore_version",json!({"id":first["id"],"expected_revision":second["heads"][0]["revision"],"revision":original})).unwrap();
    assert_eq!(
        restored["heads"][0]["data"]["package"]["digest"],
        old_digest
    );
    assert_eq!(
        s.call("skill.versions", json!({"id":first["id"]})).unwrap()["versions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    s.call(
        "entity.delete",
        json!({"id":first["id"],"expected_revision":restored["heads"][0]["revision"]}),
    )
    .unwrap();
    assert!(source.join("SKILL.md").exists());
}
#[test]
fn package_sync_carries_binary_content_without_paths_and_preserves_concurrent_updates() {
    let (_t, p, a) = fixture();
    let bare = p.join("sync.git");
    assert!(Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&bare)
        .status()
        .unwrap()
        .success());
    let key = p.join("key");
    crypto::generate_key(&key).unwrap();
    let b = Service::open(
        &p.join("vault-b"),
        Policy {
            sync: true,
            ..Policy::local_user()
        },
    )
    .unwrap();
    for s in [&a, &b] {
        s.call("sync.configure", json!({"remote":bare,"key_file":key}))
            .unwrap();
    }
    let source = p.join("research");
    package(&source, "research", "INITIAL");
    let first = import(&a, &source, None);
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    let i = b.call("skill.inspect", json!({"id":first["id"]})).unwrap();
    assert_eq!(
        fs::read(Path::new(i["directory"].as_str().unwrap()).join("assets/binary.bin")).unwrap(),
        [0, 255, 128, 1]
    );
    assert!(b
        .store
        .metadata(&format!("skill_local:{}", first["id"].as_str().unwrap()))
        .unwrap()
        .is_none());
    let remote = Command::new("git")
        .arg("--git-dir")
        .arg(&bare)
        .args(["show", "continuo-sync:manifest.json"])
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&remote.stdout).unwrap()["version"],
        2
    );
    let tree = Command::new("git")
        .arg("--git-dir")
        .arg(&bare)
        .args(["ls-tree", "-r", "--name-only", "continuo-sync"])
        .output()
        .unwrap();
    assert!(String::from_utf8(tree.stdout).unwrap().contains("blobs/"));
    package(&source, "research", "AIR CHANGE");
    import(&b, &source, Some(&first));
    package(&source, "research", "MINI CHANGE");
    import(&a, &source, Some(&first));
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    a.call("sync.run", json!({})).unwrap();
    let conflicted = a.call("entity.get", json!({"id":first["id"]})).unwrap();
    assert_eq!(conflicted["conflicted"], true);
    assert_eq!(conflicted["heads"].as_array().unwrap().len(), 2);
    for h in conflicted["heads"].as_array().unwrap() {
        let p: skill::Package = serde_json::from_value(h["data"]["package"].clone()).unwrap();
        skill::ensure_package(&a.store, &p).unwrap();
    }
}
#[test]
fn authorization_and_invalid_zip_symlinks_and_tampering_are_rejected() {
    let (_t, p, s) = fixture();
    let source = p.join("research");
    package(&source, "research", "ORIGINAL");
    let readonly = Service::open(&p.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(
        readonly
            .call("skill.preview_local", json!({"path":source}))
            .unwrap_err()
            .code,
        "permission_denied"
    );
    assert_eq!(
        s.call(
            "skill.preview_github",
            json!({"url":"https://evil.invalid/team/repo"})
        )
        .unwrap_err()
        .code,
        "invalid_skill_package"
    );
    assert!(s
        .call(
            "skill.preview_github",
            json!({"url":"https://github.com/team/repo","reference":"--upload-pack=bad"})
        )
        .is_err());
    let e = import(&s, &source, None);
    let i = s.call("skill.inspect", json!({"id":e["id"]})).unwrap();
    fs::write(
        Path::new(i["directory"].as_str().unwrap()).join("SKILL.md"),
        "EXTERNAL CHANGE",
    )
    .unwrap();
    assert_eq!(
        s.call("skill.inspect", json!({"id":e["id"]}))
            .unwrap_err()
            .code,
        "skill_content_changed"
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(p.join("outside"), source.join("foreign")).unwrap();
        assert!(s
            .call("skill.preview_local", json!({"path":source}))
            .is_err());
    }
}
#[test]
fn zip_import_is_complete_and_traversal_is_blocked() {
    use std::io::Write;
    let (_t, p, s) = fixture();
    let zip = p.join("skills.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    writer.start_file("research/SKILL.md", options).unwrap();
    writer
        .write_all(b"---\nname: research\ndescription: Zip skill\n---\nUse it")
        .unwrap();
    writer
        .start_file("research/references/guide.md", options)
        .unwrap();
    writer.write_all(b"Nested resource").unwrap();
    writer.finish().unwrap();
    let e = import(&s, &zip, None);
    assert_eq!(
        e["heads"][0]["data"]["package"]["files"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let bad = p.join("bad.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&bad).unwrap());
    w.start_file("../escape", options).unwrap();
    w.write_all(b"NO").unwrap();
    w.finish().unwrap();
    assert!(s.call("skill.preview_local", json!({"path":bad})).is_err());
    assert!(!p.join("escape").exists());
}

#[test]
fn missing_encrypted_package_blob_blocks_the_entire_import_and_storage_names_are_opaque() {
    let (_t, p, a) = fixture();
    let bare = p.join("sync.git");
    assert!(Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&bare)
        .status()
        .unwrap()
        .success());
    let key = p.join("key");
    crypto::generate_key(&key).unwrap();
    a.call("sync.configure", json!({"remote":bare,"key_file":key}))
        .unwrap();
    let source = p.join("research");
    package(&source, "research", "PRIVATE SKILL BODY");
    let e = import(&a, &source, None);
    a.call("sync.run", json!({})).unwrap();
    let tree = Command::new("git")
        .arg("--git-dir")
        .arg(&bare)
        .args(["ls-tree", "-r", "--name-only", "continuo-sync"])
        .output()
        .unwrap();
    let names = String::from_utf8(tree.stdout).unwrap();
    for f in e["heads"][0]["data"]["package"]["files"]
        .as_array()
        .unwrap()
    {
        assert!(!names.contains(f["hash"].as_str().unwrap()));
    }
    let blob = names.lines().find(|l| l.starts_with("blobs/")).unwrap();
    let envelope = Command::new("git")
        .arg("--git-dir")
        .arg(&bare)
        .args(["show", &format!("continuo-sync:{blob}")])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&envelope.stdout).contains("PRIVATE"));
    let checkout = p.join("remote-fixture");
    assert!(Command::new("git")
        .args(["clone", "--quiet", "--branch", "continuo-sync"])
        .arg(&bare)
        .arg(&checkout)
        .status()
        .unwrap()
        .success());
    fs::remove_file(checkout.join(blob)).unwrap();
    for args in [
        vec!["add", "-A"],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "Incomplete package",
        ],
        vec!["push", "--quiet"],
    ] {
        assert!(Command::new("git")
            .current_dir(&checkout)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    let b = Service::open(
        &p.join("fresh-device"),
        Policy {
            sync: true,
            ..Policy::local_user()
        },
    )
    .unwrap();
    b.call("sync.configure", json!({"remote":bare,"key_file":key}))
        .unwrap();
    assert_eq!(
        b.call("sync.run", json!({})).unwrap_err().code,
        "skill_content_missing"
    );
    assert!(b.store.events().unwrap().is_empty());
}

#[test]
fn unmanaged_native_skill_directory_and_changed_owned_link_are_preserved() {
    let (_t, p, s) = fixture();
    let source = p.join("research");
    package(&source, "research", "Original");
    let e = import(&s, &source, None);
    let role = entity(&s, "identity", "Role", json!({"capability_ids":[e["id"]]}));
    let home = p.join("profile");
    fs::create_dir_all(home.join("skills/research")).unwrap();
    fs::write(home.join("skills/research/user.txt"), "Unmanaged").unwrap();
    let target=s.call("target.map",json!({"expected_revision":"none","target_agent":"codex","config_root":home,"profile":"default","label":"Fixture"})).unwrap();
    let tid = target["target"]["id"].clone();
    assert_eq!(
        s.call(
            "configuration.preview",
            json!({"id":role["id"],"target_id":tid})
        )
        .unwrap_err()
        .code,
        "native_resource_collision"
    );
    assert_eq!(
        fs::read_to_string(home.join("skills/research/user.txt")).unwrap(),
        "Unmanaged"
    );
    fs::remove_dir_all(home.join("skills/research")).unwrap();
    let plan = s
        .call(
            "configuration.preview",
            json!({"id":role["id"],"target_id":tid}),
        )
        .unwrap();
    s.call("configuration.apply",json!({"id":role["id"],"target_id":tid,"plan_digest":plan["plan_digest"],"confirm_apply":true})).unwrap();
    let elsewhere = p.join("foreign-skill");
    fs::create_dir(&elsewhere).unwrap();
    fs::remove_file(home.join("skills/research")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&elsewhere, home.join("skills/research")).unwrap();
    assert_eq!(
        s.call(
            "configuration.preview",
            json!({"id":role["id"],"target_id":tid})
        )
        .unwrap_err()
        .code,
        "native_resource_modified"
    );
    assert_eq!(
        fs::read_link(home.join("skills/research")).unwrap(),
        elsewhere
    );
}

fn scope(_s: &Service, id: &Value) -> String {
    format!("target:{}", id.as_str().unwrap())
}
fn scope_view(s: &Service, scope: &str) -> Value {
    s.call("skill.scope_inspect", json!({"scope_id":scope}))
        .unwrap()
}
fn flip(s: &Service, scope: &str, e: &Value, enabled: bool) -> Value {
    let i = scope_view(s, scope);
    s.call("skill.scope_toggle",json!({"scope_id":scope,"id":e["id"],"enabled":enabled,"snapshot":i["snapshot"],"expected_revision":e["heads"][0]["revision"]})).unwrap()
}
#[test]
fn scopes_toggle_complete_packages_for_three_adapters_and_preserve_disabled_selection_on_identity_refresh(
) {
    let (_t, p, s) = fixture();
    package(&p.join("source"), "research", "scope fixture");
    let e = import(&s, &p.join("source"), None);
    let role = entity(
        &s,
        "identity",
        "Role",
        json!({"instructions":"Resident","capability_ids":[e["id"]]}),
    );
    for agent in ["claude-code", "codex", "hermes"] {
        let home = p.join(format!("scope-{agent}"));
        fs::create_dir(&home).unwrap();
        let target=s.call("target.map",json!({"expected_revision":"none","target_agent":agent,"config_root":home,"profile":"default","label":agent})).unwrap();
        let sid = scope(&s, &target["target"]["id"]);
        let i = scope_view(&s, &sid);
        assert_eq!(i["rows"][0]["state"], "disabled");
        let i = flip(&s, &sid, &e, true);
        assert_eq!(i["rows"][0]["state"], "available");
        assert_eq!(i["rows"][0]["managed"], true);
        assert!(fs::symlink_metadata(home.join("skills/research"))
            .unwrap()
            .file_type()
            .is_symlink());
        let plan = s
            .call(
                "configuration.preview",
                json!({"id":role["id"],"target_id":target["target"]["id"]}),
            )
            .unwrap();
        s.call("configuration.apply",json!({"id":role["id"],"target_id":target["target"]["id"],"plan_digest":plan["plan_digest"],"confirm_apply":true})).unwrap();
        flip(&s, &sid, &e, false);
        assert!(!home.join("skills/research").exists());
        assert_eq!(
            s.call(
                "configuration.inspect",
                json!({"target_id":target["target"]["id"]})
            )
            .unwrap()["file_state"],
            "applied"
        );
        let refresh = s
            .call("configuration.refresh", json!({"changed_id":e["id"]}))
            .unwrap();
        assert!(refresh["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["ok"] == true));
        assert!(!home.join("skills/research").exists());
        assert!(p.join("source/SKILL.md").exists());
        let read = s
            .call(
                "skill.scope_read",
                json!({"scope_id":sid,"key":format!("library:{}",e["id"].as_str().unwrap())}),
            )
            .unwrap();
        assert!(read["content"].as_str().unwrap().contains("scope fixture"));
    }
    let events = serde_json::to_string(&s.store.events().unwrap()).unwrap();
    assert!(!events.contains(p.to_str().unwrap()));
    assert!(!events.contains("skill_selection"));
}
#[test]
fn scope_preview_preserves_external_skills_and_rejects_stale_or_modified_links() {
    let (_t, p, s) = fixture();
    package(&p.join("source"), "research", "original");
    let e = import(&s, &p.join("source"), None);
    let home = p.join("hermes");
    fs::create_dir_all(home.join("skills/external")).unwrap();
    package(
        &home.join("skills/external"),
        "external",
        "external untouched",
    );
    let target=s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":"default","label":"Hermes"})).unwrap();
    let sid = scope(&s, &target["target"]["id"]);
    let old = scope_view(&s, &sid);
    let external = old["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "external")
        .unwrap();
    assert_eq!(external["managed"], false);
    let copied = s
        .call(
            "skill.scope_import_preview",
            json!({"scope_id":sid,"key":external["key"]}),
        )
        .unwrap();
    assert_eq!(copied["candidates"][0]["package"]["name"], "external");
    assert!(home.join("skills/external/SKILL.md").exists());
    package(&home.join("skills/new"), "new", "new external");
    assert_eq!(s.call("skill.scope_toggle",json!({"scope_id":sid,"id":e["id"],"enabled":true,"snapshot":old["snapshot"],"expected_revision":e["heads"][0]["revision"]})).unwrap_err().code,"skill_scope_changed");
    flip(&s, &sid, &e, true);
    let managed = home.join("skills/research");
    fs::remove_file(&managed).unwrap();
    std::os::unix::fs::symlink(p.join("source"), &managed).unwrap();
    let i = scope_view(&s, &sid);
    let row = i["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == e["id"])
        .unwrap();
    assert_eq!(row["state"], "modified");
    assert_eq!(row["toggle_allowed"], false);
    assert!(s.call("skill.scope_toggle",json!({"scope_id":sid,"id":e["id"],"enabled":false,"snapshot":i["snapshot"],"expected_revision":e["heads"][0]["revision"]})).is_err());
    assert_eq!(fs::read_link(managed).unwrap(), p.join("source"));
}
#[test]
fn workspace_scope_toggles_publish_new_generations_without_mutating_previous_directories_or_other_agents(
) {
    let (_t, p, s) = fixture();
    package(&p.join("source"), "research", "workspace fixture");
    let e = import(&s, &p.join("source"), None);
    let w = entity(&s, "workspace", "Chat", json!({"capability_ids":[e["id"]]}));
    for agent in ["claude-code", "codex", "hermes"] {
        let sid = format!("workspace:{}:{agent}", w["id"].as_str().unwrap());
        let first = flip(&s, &sid, &e, true);
        let dir = PathBuf::from(first["scope"]["directory"].as_str().unwrap());
        let rel = continuo_core::adapters::Registry::default()
            .get(agent)
            .unwrap()
            .workspace_layout()
            .unwrap()
            .skills_directory;
        assert!(dir.join(rel).join("research/SKILL.md").exists());
        let off = flip(&s, &sid, &e, false);
        let newdir = PathBuf::from(off["scope"]["directory"].as_str().unwrap());
        assert_ne!(dir, newdir);
        assert!(dir.join(rel).join("research/SKILL.md").exists());
        assert!(!newdir.join(rel).join("research").exists());
        let plan = s
            .call(
                "workspace.preview",
                json!({"id":w["id"],"target_agent":agent}),
            )
            .unwrap();
        assert_eq!(plan["directory"], off["scope"]["directory"]);
        flip(&s, &sid, &e, true);
    }
    let current = s.call("entity.get", json!({"id":w["id"]})).unwrap();
    assert_eq!(current["heads"][0]["revision"], w["heads"][0]["revision"]);
    assert!(!serde_json::to_string(&s.store.events().unwrap())
        .unwrap()
        .contains("workspace_skill_selection"));
}
#[test]
fn codex_scope_marks_native_disabled_settings_and_service_authorization_cannot_be_bypassed() {
    let (_t, p, s) = fixture();
    package(&p.join("source"), "research", "native disabled");
    let e = import(&s, &p.join("source"), None);
    let home = p.join("custom-codex");
    fs::create_dir(&home).unwrap();
    let t=s.call("target.map",json!({"expected_revision":"none","target_agent":"codex","config_root":home,"profile":"default","label":"Codex"})).unwrap();
    let sid = scope(&s, &t["target"]["id"]);
    flip(&s, &sid, &e, true);
    fs::write(home.join("config.toml"),format!("# untouched credentials are never exposed\n[[skills.config]]\npath = {}\nenabled = false\n",serde_json::to_string(&home.join("skills/research/SKILL.md")).unwrap())).unwrap();
    let i = scope_view(&s, &sid);
    assert_eq!(i["rows"][0]["native_disabled"], true);
    assert_eq!(i["rows"][0]["toggle_allowed"], false);
    let ro = Service::open(&s.store.data_dir, Policy::read_only()).unwrap();
    assert!(ro
        .call("skill.scope_inspect", json!({"scope_id":sid}))
        .is_ok());
    assert!(ro.call("skill.scope_toggle",json!({"scope_id":sid,"id":e["id"],"enabled":false,"snapshot":i["snapshot"],"expected_revision":e["heads"][0]["revision"]})).is_err());
    assert!(s
        .call(
            "skill.scope_read",
            json!({"scope_id":sid,"key":"../../auth.json"})
        )
        .is_err());
}
#[test]
fn scope_preview_reads_installed_version_then_updates_only_the_selected_scope() {
    let (_t, p, s) = fixture();
    let source = p.join("source");
    package(&source, "research", "OLD INSTALLED");
    let e = import(&s, &source, None);
    let home = p.join("hermes");
    fs::create_dir_all(home.join("profiles/work")).unwrap();
    fs::create_dir_all(home.join("profiles/personal")).unwrap();
    let mut scopes = vec![];
    for profile in ["work", "personal"] {
        let t=s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":profile,"label":profile})).unwrap();
        let sid = scope(&s, &t["target"]["id"]);
        flip(&s, &sid, &e, true);
        scopes.push(sid);
    }
    package(&source, "research", "NEW LIBRARY");
    let next = import(&s, &source, Some(&e));
    let i = scope_view(&s, &scopes[0]);
    assert_eq!(i["rows"][0]["update_available"], true);
    let key = format!("library:{}", e["id"].as_str().unwrap());
    let old = s
        .call("skill.scope_read", json!({"scope_id":scopes[0],"key":key}))
        .unwrap();
    assert!(old["content"].as_str().unwrap().contains("OLD INSTALLED"));
    flip(&s, &scopes[0], &next, true);
    assert!(
        fs::read_to_string(home.join("profiles/work/skills/research/SKILL.md"))
            .unwrap()
            .contains("NEW LIBRARY")
    );
    assert!(
        fs::read_to_string(home.join("profiles/personal/skills/research/SKILL.md"))
            .unwrap()
            .contains("OLD INSTALLED")
    );
    let w = entity(&s, "workspace", "Chat", json!({}));
    let ws = format!("workspace:{}:hermes", w["id"].as_str().unwrap());
    let target_id = scopes[0].strip_prefix("target:").unwrap();
    let inherited = s
        .call(
            "skill.scope_inspect",
            json!({"scope_id":ws,"inherited_target_id":target_id}),
        )
        .unwrap();
    assert!(inherited["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["inherited_scope"] == scopes[0] && r["managed"] == true));
    assert_eq!(
        inherited["mutation_snapshot"],
        scope_view(&s, &ws)["snapshot"]
    );
}
#[test]
fn adapter_skill_scope_contracts_declare_standard_codex_home_and_hermes_external_roots() {
    let (_t, p, _s) = fixture();
    let r = continuo_core::adapters::Registry::default();
    let layout = r
        .get("codex")
        .unwrap()
        .native_layout(&p.join(".codex"), "default")
        .unwrap();
    assert_eq!(layout.skills_path, p.join(".agents/skills"));
    let home = p.join(".hermes/profiles/work");
    fs::create_dir_all(&home).unwrap();
    let external = p.join("external");
    fs::create_dir(&external).unwrap();
    fs::write(
        home.join("config.yaml"),
        format!(
            "skills:\n  external_dirs:\n    - {}\n",
            external.to_str().unwrap()
        ),
    )
    .unwrap();
    let l = r
        .get("hermes")
        .unwrap()
        .native_layout(&p.join(".hermes"), "work")
        .unwrap();
    assert_eq!(
        r.get("hermes").unwrap().additional_skill_roots(&l),
        vec![external]
    );
    assert!(r.get("hermes").unwrap().nested_skill_directories());
}
#[test]
fn older_live_writers_cannot_drop_new_scope_selection_state() {
    let (_t, _p, s) = fixture();
    let old = rusqlite::Connection::open(s.store.data_dir.join("continuo.sqlite")).unwrap();
    old.create_scalar_function(
        "continuo_markdown_writer",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| Ok(5_i32),
    )
    .unwrap();
    assert!(old
        .execute("UPDATE metadata SET value='null' WHERE key='device_id'", [])
        .is_err());
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        10
    );
}

#[test]
fn tags_preserve_review_native_files_updates_rollbacks_and_markdown_rebuild() {
    let (_t, p, s) = fixture();
    let source = p.join("tag-source");
    package(&source, "research", "ORIGINAL");
    let original = fs::read(source.join("SKILL.md")).unwrap();
    let first = import(&s, &source, None);
    let original_review = first["heads"][0]["data"]["reviewed_digest"].clone();
    let tagged = s.call("skill.set_tags", json!({"id":first["id"],"expected_revision":first["heads"][0]["revision"],"tags":[" 工作 ","Work","work","工作"]})).unwrap();
    assert_eq!(tagged["heads"][0]["data"]["tags"], json!(["工作", "Work"]));
    assert_eq!(
        tagged["heads"][0]["data"]["reviewed_digest"],
        original_review
    );
    let inspected = s
        .call("capability.inspect", json!({"id":first["id"]}))
        .unwrap();
    assert_eq!(inspected["digest"], original_review);
    assert_eq!(inspected["ready"], true);
    assert_eq!(fs::read(source.join("SKILL.md")).unwrap(), original);
    assert_eq!(
        s.call(
            "skill.set_tags",
            json!({"id":first["id"],"expected_revision":first["heads"][0]["revision"],"tags":[]})
        )
        .unwrap_err()
        .code,
        "revision_conflict"
    );
    assert!(s.call("skill.set_tags", json!({"id":first["id"],"expected_revision":tagged["heads"][0]["revision"],"tags":["bad\nlabel"]})).is_err());
    let readonly = Service::open(&p.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(readonly.call("skill.set_tags", json!({"id":first["id"],"expected_revision":tagged["heads"][0]["revision"],"tags":[]})).unwrap_err().code,"permission_denied");
    drop(readonly);
    let home = p.join("tag-hermes");
    fs::create_dir(&home).unwrap();
    let target=s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":"default","label":"Tags fixture"})).unwrap();
    let sid = scope(&s, &target["target"]["id"]);
    let enabled = flip(&s, &sid, &tagged, true);
    assert_eq!(enabled["rows"][0]["tags"], json!(["工作", "Work"]));
    let installed = fs::read_link(home.join("skills/research")).unwrap();
    let newer_tags=s.call("skill.set_tags",json!({"id":tagged["id"],"expected_revision":tagged["heads"][0]["revision"],"tags":["Research"]})).unwrap();
    let after = scope_view(&s, &sid);
    assert_eq!(after["rows"][0]["managed"], true);
    assert_eq!(after["rows"][0]["update_available"], false);
    assert_eq!(
        fs::read_link(home.join("skills/research")).unwrap(),
        installed
    );
    package(&source, "research", "NEW FILE VERSION");
    let updated = import(&s, &source, Some(&newer_tags));
    assert_eq!(updated["heads"][0]["data"]["tags"], json!(["Research"]));
    let restored=s.call("skill.restore_version",json!({"id":first["id"],"expected_revision":updated["heads"][0]["revision"],"revision":first["heads"][0]["revision"]})).unwrap();
    assert_eq!(restored["heads"][0]["data"]["tags"], json!(["Research"]));
    assert_eq!(
        restored["heads"][0]["data"]["package"],
        first["heads"][0]["data"]["package"]
    );
    let dir = s.store.data_dir.clone();
    drop(s);
    for name in [
        "continuo.sqlite",
        "continuo.sqlite-wal",
        "continuo.sqlite-shm",
    ] {
        let _ = fs::remove_file(dir.join(name));
    }
    let rebuilt = Service::open(&dir, Policy::local_user()).unwrap();
    let record = rebuilt
        .call("entity.get", json!({"id":first["id"]}))
        .unwrap();
    assert_eq!(record["heads"][0]["data"]["tags"], json!(["Research"]));
}

#[test]
fn tags_synchronize_and_concurrent_edits_preserve_both_causal_versions() {
    let (_t, p, a) = fixture();
    let bare = p.join("tags-sync.git");
    assert!(Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&bare)
        .status()
        .unwrap()
        .success());
    let key = p.join("tag-key");
    crypto::generate_key(&key).unwrap();
    let b = Service::open(
        &p.join("b"),
        Policy {
            sync: true,
            ..Policy::local_user()
        },
    )
    .unwrap();
    for s in [&a, &b] {
        s.call("sync.configure", json!({"remote":bare,"key_file":key}))
            .unwrap();
    }
    package(&p.join("source"), "research", "SYNC FIXTURE");
    let e = import(&a, &p.join("source"), None);
    let tagged = a
        .call(
            "skill.set_tags",
            json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"tags":["团队"]}),
        )
        .unwrap();
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    assert_eq!(
        b.call("entity.get", json!({"id":e["id"]})).unwrap()["heads"][0]["data"]["tags"],
        json!(["团队"])
    );
    for (s, tags) in [(&a, json!(["工作"])), (&b, json!(["个人"]))] {
        s.call(
            "skill.set_tags",
            json!({"id":e["id"],"expected_revision":tagged["heads"][0]["revision"],"tags":tags}),
        )
        .unwrap();
    }
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    a.call("sync.run", json!({})).unwrap();
    let conflict = a.call("entity.get", json!({"id":e["id"]})).unwrap();
    assert_eq!(conflict["conflicted"], true);
    let heads = conflict["heads"].as_array().unwrap();
    assert_eq!(heads.len(), 2);
    assert!(heads.iter().any(|h| h["data"]["tags"] == json!(["工作"])));
    assert!(heads.iter().any(|h| h["data"]["tags"] == json!(["个人"])));
}

#[test]
fn version_six_live_writers_cannot_discard_skill_tags() {
    let (_t, _p, s) = fixture();
    let old = rusqlite::Connection::open(s.store.data_dir.join("continuo.sqlite")).unwrap();
    old.create_scalar_function(
        "continuo_markdown_writer",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| Ok(6_i32),
    )
    .unwrap();
    assert!(old
        .execute("UPDATE metadata SET value='null' WHERE key='device_id'", [])
        .is_err());
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        10
    );
}
#[test]
fn scope_ownership_uses_exact_recorded_versions_for_older_installation_paths() {
    let (_t, p, s) = fixture();
    package(&p.join("source"), "research", "OLDER INSTALL");
    let e = import(&s, &p.join("source"), None);
    let home = p.join("home");
    fs::create_dir(&home).unwrap();
    let t=s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":"default","label":"Old layout"})).unwrap();
    let package = s.call("skill.inspect", json!({"id":e["id"]})).unwrap();
    let older = home.join("older-skills/research");
    fs::create_dir_all(older.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(package["directory"].as_str().unwrap(), &older).unwrap();
    let id = t["target"]["id"].as_str().unwrap();
    s.store.set_metadata(&format!("native_applied:{id}"),&serde_json::to_string(&json!({"revision":uuid::Uuid::new_v4().to_string(),"source_id":"","source_revision":"","versions":[{"id":e["id"],"revision":e["heads"][0]["revision"]}],"target":t["target"],"previous":null,"changes":[{"path":older,"before":null,"after":package["directory"],"purpose":"skill_package"}]})).unwrap()).unwrap();
    let sid = scope(&s, &t["target"]["id"]);
    let i = scope_view(&s, &sid);
    assert_eq!(i["rows"][0]["path"], json!(older));
    assert_eq!(i["rows"][0]["managed"], true);
    assert_eq!(i["rows"][0]["state"], "available");
    flip(&s, &sid, &e, false);
    assert!(!older.exists());
}
#[test]
fn equal_names_and_bytes_do_not_grant_another_record_installation_ownership() {
    let (_t, p, s) = fixture();
    package(&p.join("source"), "research", "SAME PACKAGE");
    let first = import(&s, &p.join("source"), None);
    let second = import(&s, &p.join("source"), None);
    let home = p.join("hermes");
    fs::create_dir(&home).unwrap();
    let t=s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":"default","label":"Hermes"})).unwrap();
    let sid = scope(&s, &t["target"]["id"]);
    flip(&s, &sid, &first, true);
    let i = scope_view(&s, &sid);
    let row = i["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == second["id"])
        .unwrap();
    assert_eq!(row["state"], "collision");
    assert_eq!(row["managed"], false);
    assert_eq!(row["toggle_allowed"], false);
}
