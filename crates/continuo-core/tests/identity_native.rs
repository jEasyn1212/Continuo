use continuo_core::{
    adapters::Registry,
    api::{Policy, Service},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn setup() -> (tempfile::TempDir, PathBuf, Service) {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let service = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
    (tmp, root, service)
}
fn entity(s: &Service, kind: &str, name: &str, data: Value) -> Value {
    s.call(
        "entity.create",
        json!({"kind":kind,"name":name,"data":data}),
    )
    .unwrap()
}
fn target(s: &Service, root: &Path, agent: &str, profile: &str) -> Value {
    fs::create_dir_all(root).unwrap();
    s.call("target.map",json!({"expected_revision":"none","target_agent":agent,"config_root":root,"profile":profile,"label":profile})).unwrap()["target"].clone()
}
fn preview(s: &Service, id: &Value, t: &Value) -> Value {
    s.call(
        "configuration.preview",
        json!({"id":id,"target_id":t["id"]}),
    )
    .unwrap()
}
fn apply(s: &Service, id: &Value, t: &Value) -> Value {
    let p = preview(s, id, t);
    s.call(
        "configuration.apply",
        json!({"id":id,"target_id":t["id"],"plan_digest":p["plan_digest"],"confirm_apply":true}),
    )
    .unwrap()
}
fn composition(s: &Service) -> (Value, Value, Value, Value) {
    let p = entity(
        s,
        "prompt",
        "常驻",
        json!({"body":"Always explain verified results."}),
    );
    let r = entity(
        s,
        "reference",
        "业务参考",
        json!({"description":"Read when discussing business architecture","body":"REFERENCE_BODY_MUST_NOT_BE_RESIDENT"}),
    );
    let skill = s
        .call(
            "capability.import_text",
            json!({"name":"测试技能","body":"SKILL_BODY_MUST_NOT_BE_RESIDENT"}),
        )
        .unwrap();
    let inspected = s
        .call("capability.inspect", json!({"id":skill["id"]}))
        .unwrap();
    s.call("capability.review",json!({"id":skill["id"],"expected_revision":skill["heads"][0]["revision"],"expected_digest":inspected["digest"]})).unwrap();
    let identity = entity(
        s,
        "identity",
        "工作",
        json!({"instructions":"Communicate in Chinese.","prompt_ids":[p["id"]],"reference_ids":[r["id"]],"capability_ids":[skill["id"]]}),
    );
    (identity, p, r, skill)
}
#[test]
fn all_three_adapters_deploy_prompt_and_on_demand_files_without_preloading_or_running() {
    let (_tmp, root, s) = setup();
    let (i, _, r, skill) = composition(&s);
    for d in Registry::default().list() {
        let home = root.join(d.id);
        fs::create_dir_all(&home).unwrap();
        let layout = Registry::default()
            .get(d.id)
            .unwrap()
            .native_layout(&home, "default")
            .unwrap();
        fs::write(
            &layout.instruction_path,
            "Unmanaged instructions retained.\n",
        )
        .unwrap();
        let t = target(&s, &home, d.id, "default");
        let p = preview(&s, &i["id"], &t);
        let text = p["resident_instructions"].as_str().unwrap();
        assert!(text.contains("Always explain"));
        assert!(!text.contains("REFERENCE_BODY"));
        assert!(!text.contains("SKILL_BODY"));
        assert!(!text.contains("@"));
        assert_eq!(p["reference_index"][0]["loaded"], false);
        assert_eq!(p["skill_index"][0]["loaded"], false);
        assert!(
            !layout.references_path.exists(),
            "preview must not write files"
        );
        let state = apply(&s, &i["id"], &t);
        assert_eq!(state["file_state"], "applied");
        assert_eq!(state["current_session_verified"], false);
        let actual = fs::read_to_string(layout.instruction_path).unwrap();
        assert!(actual.starts_with("Unmanaged instructions retained."));
        assert!(!actual.contains("REFERENCE_BODY"));
        assert!(!actual.contains("SKILL_BODY"));
        assert!(fs::read_to_string(
            layout
                .references_path
                .join(format!("{}.md", r["id"].as_str().unwrap()))
        )
        .unwrap()
        .contains("REFERENCE_BODY"));
        assert!(fs::read_to_string(
            layout
                .skills_path
                .join(format!("continuo-{}", skill["id"].as_str().unwrap()))
                .join("SKILL.md")
        )
        .unwrap()
        .contains("SKILL_BODY"));
        assert!(!home.join("auth.json").exists());
    }
    let events = serde_json::to_string(&s.store.events().unwrap()).unwrap();
    assert!(!events.contains(root.to_str().unwrap()));
    assert!(!events.contains("native_targets"));
    for d in Registry::default().list() {
        let plan = s
            .call(
                "agent.prepare",
                json!({"agent":d.id,"cwd":root,"identity_id":i["id"]}),
            )
            .unwrap();
        let args = serde_json::to_string(&plan["args"]).unwrap();
        assert!(!args.contains("REFERENCE_BODY"));
        assert!(!args.contains("SKILL_BODY"));
        assert!(args.contains("Always explain"));
    }
}
#[test]
fn hermes_named_profile_paths_and_default_are_independent() {
    let (_tmp, root, s) = setup();
    let home = root.join("hermes");
    fs::create_dir_all(home.join("profiles/mambo")).unwrap();
    fs::write(home.join("profiles/mambo/SOUL.md"), "Mambo original").unwrap();
    fs::create_dir_all(home.join("profiles/log-only")).unwrap();
    fs::create_dir_all(home.join("profiles/work")).unwrap();
    fs::write(home.join("profiles/work/config.yaml"), "{}").unwrap();
    let discovered = s
        .call(
            "target.discover",
            json!({"target_agent":"hermes","config_root":home}),
        )
        .unwrap();
    let names: Vec<_> = discovered["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["profile"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["default", "mambo", "work"]);
    let t = target(&s, &home, "hermes", "mambo");
    let i = entity(
        &s,
        "identity",
        "个人",
        json!({"instructions":"Personal identity"}),
    );
    apply(&s, &i["id"], &t);
    assert!(fs::read_to_string(home.join("profiles/mambo/SOUL.md"))
        .unwrap()
        .contains("Personal identity"));
    assert!(!home.join("SOUL.md").exists());
    assert!(!home.join("profiles/work/SOUL.md").exists());
    assert_eq!(s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":"../escape","label":"bad"})).unwrap_err().code,"invalid_native_profile");
}
#[test]
fn preset_unions_bindings_and_deduplicates_shared_resources() {
    let (_tmp, root, s) = setup();
    let (i, p, r, skill) = composition(&s);
    let extra = entity(
        &s,
        "prompt",
        "额外",
        json!({"body":"Additional resident instruction"}),
    );
    let preset = entity(
        &s,
        "preset",
        "后端开发",
        json!({"identity_id":i["id"],"prompt_ids":[p["id"],extra["id"]],"reference_ids":[r["id"]],"capability_ids":[skill["id"]]}),
    );
    let t = target(&s, &root.join("hermes"), "hermes", "default");
    let p = preview(&s, &preset["id"], &t);
    let text = p["resident_instructions"].as_str().unwrap();
    assert_eq!(text.matches("Always explain").count(), 1);
    assert!(text.contains("Additional resident"));
    assert_eq!(p["reference_index"].as_array().unwrap().len(), 1);
    assert_eq!(p["skill_index"].as_array().unwrap().len(), 1);
}
#[test]
fn stale_sources_files_and_target_revisions_block_writes_and_rollback_preserves_external_edits() {
    let (_tmp, root, s) = setup();
    let (i, p, _, _) = composition(&s);
    let home = root.join("claude");
    let t = target(&s, &home, "claude-code", "default");
    let a = preview(&s, &i["id"], &t);
    s.call("entity.update",json!({"id":p["id"],"expected_revision":p["heads"][0]["revision"],"data":{"body":"Changed prompt"}})).unwrap();
    assert_eq!(s.call("configuration.apply",json!({"id":i["id"],"target_id":t["id"],"plan_digest":a["plan_digest"],"confirm_apply":true})).unwrap_err().code,"native_preview_stale");
    assert!(!home.join("CLAUDE.md").exists());
    let state = apply(&s, &i["id"], &t);
    fs::write(home.join("CLAUDE.md"), "External content retained").unwrap();
    assert_eq!(
        s.call(
            "configuration.rollback",
            json!({"target_id":t["id"],"expected_revision":state["revision"]})
        )
        .unwrap_err()
        .code,
        "native_file_conflict"
    );
    assert_eq!(
        fs::read_to_string(home.join("CLAUDE.md")).unwrap(),
        "External content retained"
    );
    let refreshed = s
        .call("configuration.refresh", json!({"changed_id":p["id"]}))
        .unwrap();
    assert_eq!(refreshed["results"][0]["ok"], false);
}
#[test]
fn rollback_removes_generated_resources_and_restores_the_original_native_file() {
    let (_tmp, root, s) = setup();
    let (i, _, _, _) = composition(&s);
    let home = root.join("hermes");
    let t = target(&s, &home, "hermes", "default");
    fs::write(home.join("SOUL.md"), "Original exact content").unwrap();
    let p = preview(&s, &i["id"], &t);
    let state = apply(&s, &i["id"], &t);
    let reverted = s
        .call(
            "configuration.rollback",
            json!({"target_id":t["id"],"expected_revision":state["revision"]}),
        )
        .unwrap();
    assert_eq!(reverted["file_state"], "not_applied");
    assert_eq!(
        fs::read_to_string(home.join("SOUL.md")).unwrap(),
        "Original exact content"
    );
    for ch in p["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|ch| ch["before"].is_null())
    {
        assert!(!Path::new(ch["path"].as_str().unwrap()).exists());
    }
}
#[test]
fn source_edits_update_only_previously_applied_targets_and_report_reload_needed() {
    let (_tmp, root, s) = setup();
    let (i, p, _, _) = composition(&s);
    let t = target(&s, &root.join("hermes"), "hermes", "default");
    let idle = target(&s, &root.join("unused"), "claude-code", "default");
    apply(&s, &i["id"], &t);
    s.call("entity.update",json!({"id":p["id"],"expected_revision":p["heads"][0]["revision"],"data":{"body":"Fresh prompt"}})).unwrap();
    let updated = s
        .call("configuration.refresh", json!({"changed_id":p["id"]}))
        .unwrap();
    assert_eq!(updated["results"].as_array().unwrap().len(), 1);
    assert_eq!(updated["results"][0]["ok"], true);
    assert_eq!(updated["current_session_verified"], false);
    assert!(fs::read_to_string(root.join("hermes/SOUL.md"))
        .unwrap()
        .contains("Fresh prompt"));
    assert!(!Path::new(idle["config_root"].as_str().unwrap())
        .join("CLAUDE.md")
        .exists());
}
#[test]
fn read_only_interface_and_unmanaged_resource_collisions_are_rejected() {
    let (_tmp, root, s) = setup();
    let (i, _, r, _) = composition(&s);
    let home = root.join("codex");
    let t = target(&s, &home, "codex", "default");
    let read = Service::open(&s.store.data_dir, Policy::read_only()).unwrap();
    assert_eq!(
        read.call(
            "configuration.preview",
            json!({"id":i["id"],"target_id":t["id"]})
        )
        .unwrap_err()
        .code,
        "permission_denied"
    );
    assert!(
        read.call("reference.read", json!({"id":r["id"]})).unwrap()["data"]["body"]
            .as_str()
            .unwrap()
            .contains("REFERENCE_BODY")
    );
    fs::create_dir_all(home.join("continuo-references")).unwrap();
    let path = home
        .join("continuo-references")
        .join(format!("{}.md", r["id"].as_str().unwrap()));
    fs::write(&path, "Unmanaged resource").unwrap();
    assert_eq!(
        s.call(
            "configuration.preview",
            json!({"id":i["id"],"target_id":t["id"]})
        )
        .unwrap_err()
        .code,
        "native_resource_collision"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "Unmanaged resource");
}
#[cfg(unix)]
#[test]
fn symlinks_and_hardlinks_are_rejected_before_native_writes() {
    use std::os::unix::fs::symlink;
    let (_tmp, root, s) = setup();
    let home = root.join("claude");
    let t = target(&s, &home, "claude-code", "default");
    let i = entity(&s, "identity", "role", json!({"instructions":"Resident"}));
    let original = root.join("outside");
    fs::write(&original, "Keep").unwrap();
    symlink(&original, home.join("CLAUDE.md")).unwrap();
    assert_eq!(
        s.call(
            "configuration.preview",
            json!({"id":i["id"],"target_id":t["id"]})
        )
        .unwrap_err()
        .code,
        "unsafe_native_path"
    );
    assert_eq!(fs::read_to_string(&original).unwrap(), "Keep");
    fs::remove_file(home.join("CLAUDE.md")).unwrap();
    fs::hard_link(&original, home.join("CLAUDE.md")).unwrap();
    assert_eq!(
        s.call(
            "configuration.preview",
            json!({"id":i["id"],"target_id":t["id"]})
        )
        .unwrap_err()
        .code,
        "unsafe_native_path"
    );
}

#[test]
fn encrypted_git_sync_transfers_composition_but_never_local_profile_targets_or_backups() {
    use continuo_core::{crypto, sync};
    use std::process::Command;
    let (_tmp, root, _) = setup();
    let remote = root.join("remote.git");
    assert!(Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    let key = root.join("fixture-key");
    crypto::generate_key(&key).unwrap();
    let policy = Policy {
        sync: true,
        ..Policy::local_user()
    };
    let a = Service::open(&root.join("a"), policy).unwrap();
    let b = Service::open(&root.join("b"), policy).unwrap();
    for s in [&a, &b] {
        sync::configure(&s.store, remote.to_str().unwrap(), key.to_str().unwrap()).unwrap();
    }
    let (i, p, r, _) = composition(&a);
    let preset = entity(
        &a,
        "preset",
        "Portable preset",
        json!({"identity_id":i["id"],"prompt_ids":[p["id"]],"reference_ids":[r["id"]]}),
    );
    let t = target(&a, &root.join("hermes"), "hermes", "default");
    apply(&a, &preset["id"], &t);
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    assert_eq!(
        b.store.get(preset["id"].as_str().unwrap()).unwrap().kind,
        "preset"
    );
    assert_eq!(
        b.call("target.list", json!({})).unwrap()["targets"],
        json!([])
    );
    assert!(b.store.metadata("native_targets").unwrap().is_none());
    let task = entity(
        &b,
        "task",
        "Work",
        json!({"goal":"Verify references","next_steps":["Read relevant facts"],"identity_id":i["id"]}),
    );
    for agent in ["claude-code", "codex", "hermes"] {
        let plan = b
            .call(
                "agent.prepare",
                json!({"agent":agent,"cwd":root,"task_id":task["id"]}),
            )
            .unwrap();
        let args = serde_json::to_string(&plan["args"]).unwrap();
        assert!(!args.contains("REFERENCE_BODY"));
        assert!(!args.contains("SKILL_BODY"));
    }
}
#[test]
fn interrupted_native_publication_recovers_owned_files_before_retrying() {
    let (_tmp, root, s) = setup();
    let i = entity(&s, "identity", "Role", json!({"instructions":"Fresh role"}));
    let home = root.join("claude");
    let t = target(&s, &home, "claude-code", "default");
    let p = preview(&s, &i["id"], &t);
    let mut changes = p["changes"].clone();
    let original = "Original content before interrupted update";
    fs::write(home.join("CLAUDE.md"), original).unwrap();
    changes[0]["before"] = json!(original);
    fs::write(
        home.join("CLAUDE.md"),
        changes[0]["after"].as_str().unwrap(),
    )
    .unwrap();
    let journal = json!({"target_id":t["id"],"changes":changes,"previous":null,"next":{"revision":"00000000-0000-4000-8000-000000000001","source_id":i["id"],"source_revision":i["heads"][0]["revision"],"versions":[],"target":t,"changes":[],"previous":null}});
    fs::write(
        s.store.data_dir.join("native-journal.json"),
        serde_json::to_string(&journal).unwrap(),
    )
    .unwrap();
    assert_eq!(
        s.call("configuration.inspect", json!({"target_id":t["id"]}))
            .unwrap()["file_state"],
        "recovery_required"
    );
    // Recovery changes the observation, so the old preview must be rejected without new writes.
    assert_eq!(s.call("configuration.apply",json!({"id":i["id"],"target_id":t["id"],"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap_err().code,"native_preview_stale");
    assert_eq!(
        fs::read_to_string(home.join("CLAUDE.md")).unwrap(),
        original
    );
    assert!(!s.store.data_dir.join("native-journal.json").exists());
}

#[test]
fn reference_body_changes_report_next_read_without_claiming_session_reload() {
    let (_tmp, root, s) = setup();
    let (i, _, r, _) = composition(&s);
    let home = root.join("hermes");
    let t = target(&s, &home, "hermes", "default");
    let first = apply(&s, &i["id"], &t);
    assert_eq!(first["reload"], "new_session_or_restart_required");
    let mut data = r["heads"][0]["data"].clone();
    data["body"] = json!("Updated on-demand text");
    s.call(
        "entity.update",
        json!({"id":r["id"],"expected_revision":r["heads"][0]["revision"],"data":data}),
    )
    .unwrap();
    let refreshed = s
        .call("configuration.refresh", json!({"changed_id":r["id"]}))
        .unwrap();
    assert_eq!(
        refreshed["results"][0]["status"]["reload"],
        "on_next_resource_read"
    );
    assert_eq!(
        refreshed["results"][0]["status"]["current_session_verified"],
        false
    );
}

#[test]
fn native_backups_retain_independent_versions_and_allow_two_consecutive_rollbacks() {
    let (_tmp, root, s) = setup();
    let home = root.join("hermes");
    let t = target(&s, &home, "hermes", "default");
    let i = entity(&s, "identity", "Role", json!({"instructions":"First role"}));
    let first = apply(&s, &i["id"], &t);
    s.call("entity.update",json!({"id":i["id"],"expected_revision":i["heads"][0]["revision"],"data":{"instructions":"Second role"}})).unwrap();
    let second = apply(&s, &i["id"], &t);
    let first_key = format!(
        "native_version:{}:{}",
        t["id"].as_str().unwrap(),
        first["revision"].as_str().unwrap()
    );
    let backup = s.store.metadata(&first_key).unwrap().unwrap();
    assert!(!backup.contains("\"previous\":{"));
    let restored = s
        .call(
            "configuration.rollback",
            json!({"target_id":t["id"],"expected_revision":second["revision"]}),
        )
        .unwrap();
    assert!(fs::read_to_string(home.join("SOUL.md"))
        .unwrap()
        .contains("First role"));
    s.call(
        "configuration.rollback",
        json!({"target_id":t["id"],"expected_revision":restored["revision"]}),
    )
    .unwrap();
    assert!(!home.join("SOUL.md").exists());
    assert_eq!(s.store.metadata(&first_key).unwrap().unwrap(), backup);
}

#[test]
fn bound_targets_support_cas_edits_detach_restore_and_preserve_native_files_and_rollback() {
    let (_tmp, root, s) = setup();
    let home = root.join("hermes-target");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("SOUL.md"), "Existing role\n").unwrap();
    let t = target(&s, &home, "hermes", "default");
    let identity = entity(&s, "identity", "Role", json!({"instructions":"New role"}));
    let state = apply(&s, &identity["id"], &t);
    let renamed=s.call("target.map",json!({"id":t["id"],"expected_revision":t["revision"],"target_agent":"hermes","config_root":home,"profile":"default","label":"Work Hermes"})).unwrap()["target"].clone();
    assert_eq!(renamed["label"], "Work Hermes");
    assert_eq!(
        s.call(
            "target.remove",
            json!({"id":t["id"],"expected_revision":t["revision"],"confirm_detach":true})
        )
        .unwrap_err()
        .code,
        "native_target_conflict"
    );
    let other = root.join("other-home");
    fs::create_dir(&other).unwrap();
    assert_eq!(s.call("target.map",json!({"id":t["id"],"expected_revision":renamed["revision"],"target_agent":"hermes","config_root":other,"profile":"default","label":"Moved"})).unwrap_err().code,"native_target_in_use");
    let before = fs::read(home.join("SOUL.md")).unwrap();
    let detached = s
        .call(
            "target.remove",
            json!({"id":t["id"],"expected_revision":renamed["revision"],"confirm_detach":true}),
        )
        .unwrap()["target"]
        .clone();
    assert_eq!(
        s.call("target.list", json!({})).unwrap()["targets"],
        json!([])
    );
    assert_eq!(fs::read(home.join("SOUL.md")).unwrap(), before);
    assert_eq!(s.call("target.map",json!({"id":t["id"],"expected_revision":"none","target_agent":"hermes","config_root":other,"profile":"default","label":"Bypass"})).unwrap_err().code,"native_target_detached");
    assert_eq!(
        s.call(
            "configuration.rollback",
            json!({"target_id":t["id"], "expected_revision":state["revision"]})
        )
        .unwrap_err()
        .code,
        "native_target_missing"
    );
    assert_eq!(fs::read(home.join("SOUL.md")).unwrap(), before);
    let readonly = Service::open(&s.store.data_dir, Policy::read_only()).unwrap();
    assert_eq!(
        readonly
            .call(
                "target.restore",
                json!({"id":t["id"],"expected_revision":detached["revision"]})
            )
            .unwrap_err()
            .code,
        "permission_denied"
    );
    let restored = s
        .call(
            "target.restore",
            json!({"id":t["id"],"expected_revision":detached["revision"]}),
        )
        .unwrap()["target"]
        .clone();
    assert_eq!(restored["id"], t["id"]);
    assert_eq!(restored["label"], "Work Hermes");
    assert_eq!(fs::read(home.join("SOUL.md")).unwrap(), before);
    s.call(
        "configuration.rollback",
        json!({"target_id":t["id"],"expected_revision":state["revision"]}),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("SOUL.md")).unwrap(),
        "Existing role\n"
    );
    s.call("target.map",json!({"id":t["id"],"expected_revision":restored["revision"],"target_agent":"hermes","config_root":other,"profile":"default","label":"Moved after rollback"})).unwrap();
}
#[test]
fn detached_target_restore_rejects_duplicate_home_and_unconfirmed_removal() {
    let (_tmp, root, s) = setup();
    let home = root.join("hermes");
    let t = target(&s, &home, "hermes", "default");
    assert_eq!(
        s.call(
            "target.remove",
            json!({"id":t["id"],"expected_revision":t["revision"],"confirm_detach":false})
        )
        .unwrap_err()
        .code,
        "native_detach_confirmation_required"
    );
    let detached = s
        .call(
            "target.remove",
            json!({"id":t["id"],"expected_revision":t["revision"],"confirm_detach":true}),
        )
        .unwrap()["target"]
        .clone();
    target(&s, &home, "hermes", "default");
    assert_eq!(
        s.call(
            "target.restore",
            json!({"id":t["id"],"expected_revision":detached["revision"]})
        )
        .unwrap_err()
        .code,
        "native_target_duplicate"
    );
}
#[test]
fn sqlite_rebuild_retains_native_backup_and_can_roll_back_after_target_restore() {
    let (_tmp, root, s) = setup();
    let home = root.join("hermes");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("SOUL.md"), "Original\n").unwrap();
    let t = target(&s, &home, "hermes", "default");
    let identity = entity(&s, "identity", "Role", json!({"instructions":"Applied"}));
    let applied = apply(&s, &identity["id"], &t);
    let removed = s
        .call(
            "target.remove",
            json!({"id":t["id"],"expected_revision":t["revision"],"confirm_detach":true}),
        )
        .unwrap()["target"]
        .clone();
    let vault = s.store.data_dir.clone();
    drop(s);
    for suffix in ["", "-wal", "-shm"] {
        let p = vault.join(format!("continuo.sqlite{suffix}"));
        if p.exists() {
            fs::remove_file(p).unwrap();
        }
    }
    let rebuilt = Service::open(&vault, Policy::local_user()).unwrap();
    rebuilt
        .call(
            "target.restore",
            json!({"id":t["id"],"expected_revision":removed["revision"]}),
        )
        .unwrap();
    rebuilt
        .call(
            "configuration.rollback",
            json!({"target_id":t["id"],"expected_revision":applied["revision"]}),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(home.join("SOUL.md")).unwrap(),
        "Original\n"
    );
}

#[test]
fn per_target_update_policy_is_cas_bound_persistent_and_manual_application_still_works() {
    let (_tmp, root, s) = setup();
    let (identity, p, _, _) = composition(&s);
    let a = target(&s, &root.join("a"), "hermes", "default");
    let b = target(&s, &root.join("b"), "codex", "default");
    apply(&s, &identity["id"], &a);
    apply(&s, &identity["id"], &b);
    let before = fs::read(root.join("a/SOUL.md")).unwrap();
    let disabled = s
        .call(
            "target.settings",
            json!({"id":a["id"],"expected_revision":a["revision"],"auto_update":false}),
        )
        .unwrap()["target"]
        .clone();
    assert_eq!(disabled["auto_update"], false);
    assert_eq!(fs::read(root.join("a/SOUL.md")).unwrap(), before);
    assert_eq!(
        s.call(
            "target.settings",
            json!({"id":a["id"],"expected_revision":a["revision"],"auto_update":true})
        )
        .unwrap_err()
        .code,
        "native_target_conflict"
    );
    let readonly = Service::open(&s.store.data_dir, Policy::read_only()).unwrap();
    assert_eq!(
        readonly
            .call(
                "target.settings",
                json!({"id":a["id"],"expected_revision":disabled["revision"],"auto_update":true})
            )
            .unwrap_err()
            .code,
        "permission_denied"
    );
    s.call("entity.update",json!({"id":p["id"],"expected_revision":p["heads"][0]["revision"],"data":{"body":"Fresh shared instructions"}})).unwrap();
    let refreshed = s
        .call("configuration.refresh", json!({"changed_id":p["id"]}))
        .unwrap();
    assert_eq!(refreshed["results"].as_array().unwrap().len(), 1);
    assert_eq!(refreshed["results"][0]["target_id"], b["id"]);
    assert_eq!(fs::read(root.join("a/SOUL.md")).unwrap(), before);
    assert!(fs::read_to_string(root.join("b/AGENTS.md"))
        .unwrap()
        .contains("Fresh shared instructions"));
    let renamed=s.call("target.map",json!({"id":a["id"],"expected_revision":disabled["revision"],"target_agent":"hermes","config_root":root.join("a"),"profile":"default","label":"Renamed"})).unwrap()["target"].clone();
    assert_eq!(renamed["auto_update"], false);
    let reopened = Service::open(&s.store.data_dir, Policy::local_user()).unwrap();
    let listed = reopened.call("target.list", json!({})).unwrap();
    let view = listed["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["target"]["id"] == a["id"])
        .unwrap();
    assert_eq!(view["target"]["auto_update"], false);
    assert_eq!(view["application"]["source_id"], identity["id"]);
    apply(&reopened, &identity["id"], &renamed);
    assert!(fs::read_to_string(root.join("a/SOUL.md"))
        .unwrap()
        .contains("Fresh shared instructions"));
    let enabled = reopened
        .call(
            "target.settings",
            json!({"id":a["id"],"expected_revision":renamed["revision"],"auto_update":true}),
        )
        .unwrap();
    assert_eq!(enabled["target"]["auto_update"], true);
}
#[test]
fn legacy_targets_default_to_enabled_and_update_policy_is_not_portable_content() {
    let (_tmp, root, s) = setup();
    let t = target(&s, &root.join("home"), "hermes", "default");
    let mut legacy = t.clone();
    legacy.as_object_mut().unwrap().remove("auto_update");
    s.store
        .set_metadata("native_targets", &json!([legacy]).to_string())
        .unwrap();
    let existing = s.call("target.list", json!({})).unwrap()["targets"][0]["target"].clone();
    assert_eq!(existing["auto_update"], true);
    let disabled = s
        .call(
            "target.settings",
            json!({"id":t["id"],"expected_revision":existing["revision"],"auto_update":false}),
        )
        .unwrap()["target"]
        .clone();
    let other = Service::open(&root.join("other"), Policy::local_user()).unwrap();
    other
        .store
        .import_events(&s.store.events().unwrap())
        .unwrap();
    assert_eq!(
        other.call("target.list", json!({})).unwrap()["targets"],
        json!([])
    );
    s.call(
        "target.remove",
        json!({"id":t["id"],"expected_revision":disabled["revision"],"confirm_detach":true}),
    )
    .unwrap();
    assert_eq!(
        s.call(
            "target.settings",
            json!({"id":t["id"],"expected_revision":disabled["revision"],"auto_update":true})
        )
        .unwrap_err()
        .code,
        "native_target_missing"
    );
}
