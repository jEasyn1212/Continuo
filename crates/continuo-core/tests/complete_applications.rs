use continuo_core::api::{Policy, Service};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
fn fixture(agent: &str) -> (tempfile::TempDir, Service, Value, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let s = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
    let home = root.join("profile");
    fs::create_dir(&home).unwrap();
    if agent == "hermes" {
        fs::write(home.join("config.yaml"), "{}\n").unwrap();
    }
    let t=s.call("target.map",json!({"target_agent":agent,"config_root":home,"profile":"default","label":"Fixture","expected_revision":"none"})).unwrap()["target"].clone();
    (tmp, s, t, home)
}
fn mcp(s: &Service, key: &str, mapped: bool) -> Value {
    let m = s
        .call(
            "entity.create",
            json!({"kind":"mcp","name":key,"data":{"server_key":key}}),
        )
        .unwrap();
    if mapped {
        s.call("mcp.map",json!({"id":m["id"],"expected_revision":m["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"executable":"/usr/bin/true","args":["PRIVATE_LITERAL"]}})).unwrap();
    }
    m
}
fn source(s: &Service, ids: Vec<Value>) -> Value {
    s.call(
        "entity.create",
        json!({"kind":"preset","name":"Fixture preset","data":{"mcp_ids":ids,"prompt_ids":[]}}),
    )
    .unwrap()
}
fn preview(s: &Service, t: &Value, e: &Value) -> Value {
    s.call(
        "identity.bundle_preview",
        json!({"scope_id":format!("target:{}",t["id"].as_str().unwrap()),"id":e["id"]}),
    )
    .unwrap()
}
fn apply(s: &Service, t: &Value, e: &Value, p: &Value) -> Result<Value, continuo_core::Error> {
    s.call("identity.bundle_apply",json!({"scope_id":format!("target:{}",t["id"].as_str().unwrap()),"id":e["id"],"plan_digest":p["plan_digest"],"confirm_apply":true}))
}
#[test]
fn complete_application_is_atomic_redacted_and_rollback_restores_all_adapters() {
    for agent in ["claude-code", "codex", "hermes"] {
        let (_tmp, s, t, home) = fixture(agent);
        let a = mcp(&s, "a", true);
        let b = mcp(&s, "b", true);
        let e = source(&s, vec![a["id"].clone(), b["id"].clone()]);
        let p = preview(&s, &t, &e);
        assert_eq!(p["ready"], true);
        assert!(!p.to_string().contains("PRIVATE_LITERAL"));
        assert_eq!(p["plan_digest"], preview(&s, &t, &e)["plan_digest"]);
        let v = apply(&s, &t, &e, &p).unwrap();
        assert_eq!(v["mcp_included"], true);
        assert!(!v.to_string().contains("PRIVATE_LITERAL"));
        let installed = s
            .call("mcp.install_inspect", json!({"target_id":t["id"]}))
            .unwrap();
        assert_eq!(installed["installed_count"], 2);
        let rollback = s
            .call(
                "configuration.rollback_preview",
                json!({"target_id":t["id"]}),
            )
            .unwrap();
        assert!(!rollback.to_string().contains("PRIVATE_LITERAL"));
        s.call(
            "configuration.rollback",
            json!({"target_id":t["id"],"expected_revision":rollback["expected_revision"]}),
        )
        .unwrap();
        assert_eq!(
            s.call("mcp.install_inspect", json!({"target_id":t["id"]}))
                .unwrap()["installed_count"],
            0
        );
        assert!(home.exists());
    }
}
#[test]
fn missing_mappings_block_every_write_and_explicit_exclusion_remains_available() {
    let (_tmp, s, t, home) = fixture("hermes");
    let a = mcp(&s, "a", false);
    let b = mcp(&s, "b", false);
    let e = source(&s, vec![a["id"].clone(), b["id"].clone()]);
    let p = preview(&s, &t, &e);
    assert_eq!(p["ready"], false);
    assert_eq!(p["blockers"].as_array().unwrap().len(), 2);
    assert!(apply(&s, &t, &e, &p).is_err());
    assert!(!home.join("SOUL.md").exists());
    let args = json!({"scope_id":format!("target:{}",t["id"].as_str().unwrap()),"id":e["id"],"include_mcp":false});
    let p = s.call("identity.bundle_preview", args.clone()).unwrap();
    let mut args = args;
    args["plan_digest"] = p["plan_digest"].clone();
    args["confirm_apply"] = json!(true);
    s.call("identity.bundle_apply", args).unwrap();
    assert!(home.join("SOUL.md").exists());
    assert_eq!(
        s.call("mcp.install_inspect", json!({"target_id":t["id"]}))
            .unwrap()["installed_count"],
        0
    );
}
#[test]
fn stale_complete_preview_and_manual_disable_are_preserved() {
    let (_tmp, s, t, _) = fixture("hermes");
    let a = mcp(&s, "a", true);
    let e = source(&s, vec![a["id"].clone()]);
    let p = preview(&s, &t, &e);
    apply(&s, &t, &e, &p).unwrap();
    let i = s
        .call("mcp.install_inspect", json!({"target_id":t["id"]}))
        .unwrap();
    let off = s
        .call(
            "mcp.install_preview",
            json!({"target_id":t["id"],"id":a["id"],"enabled":false,"snapshot":i["snapshot"]}),
        )
        .unwrap();
    s.call("mcp.install_apply",json!({"target_id":t["id"],"id":a["id"],"enabled":false,"plan_digest":off["plan_digest"],"confirm_apply":true})).unwrap();
    assert!(apply(&s, &t, &e, &p).is_err());
    let p = preview(&s, &t, &e);
    assert_eq!(p["mcp_plan"]["steps"][0]["action"], "kept_disabled");
    apply(&s, &t, &e, &p).unwrap();
    assert_eq!(
        s.call("mcp.install_inspect", json!({"target_id":t["id"]}))
            .unwrap()["installed_count"],
        0
    );
}
#[test]
fn external_markdown_and_api_edits_refresh_only_saved_automatic_targets() {
    let (_tmp, s, t, home) = fixture("hermes");
    let prompt = s
        .call(
            "entity.create",
            json!({"kind":"prompt","name":"Guidance","data":{"body":"Initial guidance"}}),
        )
        .unwrap();
    let e = s
        .call(
            "entity.create",
            json!({"kind":"preset","name":"Preset","data":{"prompt_ids":[prompt["id"]]}}),
        )
        .unwrap();
    let p = preview(&s, &t, &e);
    apply(&s, &t, &e, &p).unwrap();
    let file = s.call("document.info", json!({"id":prompt["id"]})).unwrap()["paths"][0]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(
        &file,
        fs::read_to_string(&file)
            .unwrap()
            .replace("Initial guidance", "Edited Markdown"),
    )
    .unwrap();
    let r = s.call("configuration.reconcile", json!({})).unwrap();
    assert_eq!(r["changed"], true);
    assert!(fs::read_to_string(home.join("SOUL.md"))
        .unwrap()
        .contains("Edited Markdown"));
    let t = s
        .call(
            "target.settings",
            json!({"id":t["id"],"expected_revision":t["revision"],"auto_update":false}),
        )
        .unwrap();
    let current = s.call("entity.get", json!({"id":prompt["id"]})).unwrap();
    s.call("entity.update",json!({"id":prompt["id"],"expected_revision":current["heads"][0]["revision"],"name":"Guidance","data":{"body":"Pending instructions"}})).unwrap();
    let r = s.call("configuration.reconcile", json!({})).unwrap();
    assert_eq!(r["results"][0]["state"], "pending_apply");
    assert!(!fs::read_to_string(home.join("SOUL.md"))
        .unwrap()
        .contains("Pending instructions"));
    let _ = t;
}
#[test]
fn directory_browser_is_read_only_bounded_and_rejects_symlink_traversal() {
    let (tmp, s, _, _) = fixture("hermes");
    let root = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir(root.join("visible")).unwrap();
    fs::create_dir(root.join(".hidden")).unwrap();
    let v = s.call("filesystem.browse", json!({"path":root})).unwrap();
    assert!(v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["name"] == "visible"));
    assert!(!v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["name"] == ".hidden"));
    let ro = Service::open(&root.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(
        ro.call("filesystem.browse", json!({"path":root}))
            .unwrap_err()
            .code,
        "permission_denied"
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("visible"), root.join("link")).unwrap();
        assert!(s
            .call("filesystem.browse", json!({"path":root.join("link")}))
            .is_err());
    }
}
#[test]
fn workspace_full_application_uses_immutable_generation_and_reports_unsupported_contracts() {
    for agent in ["claude-code", "codex", "hermes"] {
        let (_tmp, s, _, _) = fixture(agent);
        let a = mcp(&s, "workspace-tool", true);
        let e = source(&s, vec![a["id"].clone()]);
        let w=s.call("entity.create",json!({"kind":"workspace","name":"Workspace","data":{"source_id":e["id"],"instructions":"Guidance"}})).unwrap();
        let args = json!({"scope_id":format!("workspace:{}:{agent}",w["id"].as_str().unwrap())});
        let p = s.call("identity.bundle_preview", args.clone()).unwrap();
        assert!(!p.to_string().contains("PRIVATE_LITERAL"));
        if agent == "hermes" {
            assert_eq!(p["ready"], false);
            assert_eq!(p["blockers"][0]["code"], "workspace_mcp_unsupported");
            continue;
        }
        assert_eq!(p["ready"], true);
        let mut call = args;
        call["plan_digest"] = p["plan_digest"].clone();
        call["confirm_apply"] = json!(true);
        let r = s.call("identity.bundle_apply", call).unwrap();
        let dir = PathBuf::from(r["directory"].as_str().unwrap());
        let file = if agent == "codex" {
            ".codex/config.toml"
        } else {
            ".mcp.json"
        };
        assert!(fs::read_to_string(dir.join(file))
            .unwrap()
            .contains("workspace-tool"));
        assert!(dir.join("AGENTS.md").exists() || dir.join("CLAUDE.md").exists());
    }
}
#[test]
fn interrupted_multi_resource_journal_restores_files_and_metadata_without_overwriting_external_data(
) {
    let (_tmp, s, t, home) = fixture("hermes");
    let one = home.join("SOUL.md");
    let two = home.join("config.yaml");
    fs::write(&one, "After one").unwrap();
    fs::write(&two, "Before two").unwrap();
    let id = t["id"].as_str().unwrap();
    let meta = format!("mcp_install:{id}");
    s.store.set_metadata(&meta, "staged metadata").unwrap();
    let journal = json!({"target_id":id,"changes":[{"path":one,"before":"Before one","after":"After one","purpose":"resident_instructions"},{"path":two,"before":"Before two","after":"After two","purpose":"mcp_configuration"}],"previous":null,"next":null,"metadata":[{"key":meta,"before":null,"after":"staged metadata"}]});
    fs::write(
        s.store.data_dir.join("native-journal.json"),
        journal.to_string(),
    )
    .unwrap();
    s.call("mcp.install_recover", json!({})).unwrap();
    assert_eq!(fs::read_to_string(&one).unwrap(), "Before one");
    assert_eq!(fs::read_to_string(&two).unwrap(), "Before two");
    assert!(s.store.metadata(&meta).unwrap().is_none());
    assert!(!s.store.data_dir.join("native-journal.json").exists());
}
#[test]
fn version_nine_writers_cannot_discard_complete_application_metadata() {
    let (_tmp, s, _, _) = fixture("hermes");
    let old = rusqlite::Connection::open(s.store.data_dir.join("continuo.sqlite")).unwrap();
    old.create_scalar_function(
        "continuo_markdown_writer",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| Ok(9_i32),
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
fn imported_git_changes_are_detected_and_projected_without_syncing_installation_state() {
    let (tmp, mut a, t, home) = fixture("hermes");
    a.policy.sync = true;
    let root = fs::canonicalize(tmp.path()).unwrap();
    let bare = root.join("sync.git");
    assert!(std::process::Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&bare)
        .status()
        .unwrap()
        .success());
    let key = root.join("fixture-key");
    continuo_core::crypto::generate_key(&key).unwrap();
    let b = Service::open(
        &root.join("other-vault"),
        Policy {
            sync: true,
            ..Policy::local_user()
        },
    )
    .unwrap();
    for service in [&a, &b] {
        continuo_core::sync::configure(
            &service.store,
            bare.to_str().unwrap(),
            key.to_str().unwrap(),
        )
        .unwrap();
    }
    let prompt = a
        .call(
            "entity.create",
            json!({"kind":"prompt","name":"Shared guidance","data":{"body":"Before sync"}}),
        )
        .unwrap();
    let e = a
        .call(
            "entity.create",
            json!({"kind":"preset","name":"Sync preset","data":{"prompt_ids":[prompt["id"]]}}),
        )
        .unwrap();
    let p = preview(&a, &t, &e);
    apply(&a, &t, &e, &p).unwrap();
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    let record = b.call("entity.get", json!({"id":prompt["id"]})).unwrap();
    b.call("entity.update",json!({"id":prompt["id"],"expected_revision":record["heads"][0]["revision"],"data":{"body":"From another device"}})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    a.call("sync.run", json!({})).unwrap();
    let r = a.call("configuration.reconcile", json!({})).unwrap();
    assert_eq!(r["changed"], true);
    assert!(fs::read_to_string(home.join("SOUL.md"))
        .unwrap()
        .contains("From another device"));
    assert_eq!(
        b.call("target.list", json!({})).unwrap()["targets"],
        json!([])
    );
}
