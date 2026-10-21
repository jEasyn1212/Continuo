use continuo_core::{
    adapters::Registry,
    api::{Policy, Service},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn target(s: &Service, dir: &Path, agent: &str, profile: &str) -> Value {
    let root = if profile == "default" {
        dir.to_path_buf()
    } else {
        dir.join("profiles").join(profile)
    };
    fs::create_dir_all(root).unwrap();
    s.call("target.map",json!({"expected_revision":"none","target_agent":agent,"config_root":dir,"profile":profile,"label":format!("{agent}/{profile}")})).unwrap()["target"].clone()
}
fn create(s: &Service, key: &str) -> Value {
    s.call(
        "entity.create",
        json!({"kind":"mcp","name":key,"data":{"server_key":key}}),
    )
    .unwrap()
}
fn map(s: &Service, e: &Value, args: Value) -> Value {
    s.call("mcp.map",json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"executable":"/usr/bin/true","args":args}})).unwrap()
}
fn inspect(s: &Service, t: &Value) -> Value {
    s.call("mcp.install_inspect", json!({"target_id":t["id"]}))
        .unwrap()
}
fn plan(s: &Service, t: &Value, e: &Value, on: bool) -> Value {
    let view = inspect(s, t);
    s.call(
        "mcp.install_preview",
        json!({"target_id":t["id"],"id":e["id"],"enabled":on,"snapshot":view["snapshot"]}),
    )
    .unwrap()
}
fn apply(s: &Service, t: &Value, e: &Value, on: bool, p: &Value) -> Value {
    s.call("mcp.install_apply",json!({"target_id":t["id"],"id":e["id"],"enabled":on,"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap()
}
fn root() -> (tempfile::TempDir, PathBuf, Service) {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let s = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
    (tmp, root, s)
}
#[test]
fn native_install_toggle_preserves_unknown_settings_all_agents_and_rejects_external_changes() {
    let (_tmp, r, s) = root();
    for(agent,filename,content) in [
 ("claude-code",".claude.json",r#"{"model":"keep-model","mcpServers":{"external":{"type":"http","url":"https://example.org/mcp","headers":{"Authorization":"PRIVATE_LITERAL_TOKEN"}}},"future":{"unknown":true}}"#),
 ("codex","config.toml","# KEEP COMMENT\nmodel = 'keep-model'\n[mcp_servers.external]\nurl='https://example.org/mcp'\nhttp_headers={ Authorization='PRIVATE_LITERAL_TOKEN' }\n[future]\nunknown=true\n"),
 ("hermes","config.yaml","# KEEP COMMENT\nmodel: keep-model\nmcp_servers:\n  external:\n    url: https://example.org/mcp\n    headers:\n      Authorization: PRIVATE_LITERAL_TOKEN\n# trailing section\nfuture:\n  unknown: true\n")]{
  let home=r.join(agent);let t=target(&s,&home,agent,"default");let path=home.join(filename);fs::write(&path,content).unwrap();
  let e=create(&s,&format!("managed-{agent}"));map(&s,&e,json!(["arg"]));
  let original=Registry::default().get(agent).unwrap().mcp_entries(Some(content)).unwrap();
  let p=plan(&s,&t,&e,true);assert!(!p.to_string().contains("PRIVATE_LITERAL_TOKEN"));
  let view=apply(&s,&t,&e,true,&p);assert_eq!(view["installed_count"],2);assert_eq!(view["managed_count"],1);assert!(!view.to_string().contains("PRIVATE_LITERAL_TOKEN"));
  let text=fs::read_to_string(&path).unwrap();assert!(text.contains("keep-model"));assert!(text.contains("PRIVATE_LITERAL_TOKEN"));if agent!="claude-code"{assert!(text.contains("# KEEP COMMENT"));}
  let entries=Registry::default().get(agent).unwrap().mcp_entries(Some(&text)).unwrap();assert_eq!(entries["external"],original["external"]);
  let p=plan(&s,&t,&e,false);apply(&s,&t,&e,false,&p);assert_eq!(Registry::default().get(agent).unwrap().mcp_entries(Some(&fs::read_to_string(&path).unwrap())).unwrap(),original);
  let p=plan(&s,&t,&e,true);fs::write(&path,content.replace("keep-model","external-model")).unwrap();
  assert_eq!(s.call("mcp.install_apply",json!({"target_id":t["id"],"id":e["id"],"enabled":true,"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap_err().code,"mcp_install_changed");
  let p=plan(&s,&t,&e,true);apply(&s,&t,&e,true,&p);
  let bad=fs::read_to_string(&path).unwrap().replace("/usr/bin/true","/usr/bin/false");fs::write(&path,&bad).unwrap();
  let i=inspect(&s,&t);assert!(i["entries"].as_array().unwrap().iter().any(|r|r["id"]==e["id"]&&r["modified"]==true));
  assert_eq!(s.call("mcp.install_preview",json!({"target_id":t["id"],"id":e["id"],"enabled":false,"snapshot":i["snapshot"]})).unwrap_err().code,"mcp_native_modified");assert_eq!(fs::read_to_string(path).unwrap(),bad);
 }
}
#[test]
fn http_env_refs_native_profiles_and_codex_cwd_are_adapter_contracts() {
    let (_tmp, r, s) = root();
    let e=s.call("entity.create",json!({"kind":"mcp","name":"HTTP","data":{"server_key":"http-fixture","transport":"http","endpoint":"https://example.org/mcp"}})).unwrap();
    s.call("mcp.map",json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"header_refs":{"X-Key":"env:FIXTURE_KEY"},"bearer_env":"env:FIXTURE_BEARER"}})).unwrap();
    for agent in ["claude-code", "codex", "hermes"] {
        let prepared = s
            .call("mcp.prepare", json!({"id":e["id"],"target_agent":agent}))
            .unwrap();
        let native = prepared["registration"]["native_text"].as_str().unwrap();
        let entries = Registry::default()
            .get(agent)
            .unwrap()
            .mcp_entries(Some(native))
            .unwrap();
        let value = &entries["http-fixture"];
        assert_eq!(value["url"], "https://example.org/mcp");
        if agent == "codex" {
            assert_eq!(value["bearer_token_env_var"], "FIXTURE_BEARER");
        } else {
            assert_eq!(
                value["headers"]["Authorization"],
                "Bearer ${FIXTURE_BEARER}"
            );
        }
        let t = target(&s, &r.join(agent), agent, "default");
        let p = plan(&s, &t, &e, true);
        apply(&s, &t, &e, true, &p);
    }
    let hroot = r.join("hermes-multi");
    let work = target(&s, &hroot, "hermes", "work");
    let personal = target(&s, &hroot, "hermes", "personal");
    let p = plan(&s, &work, &e, true);
    apply(&s, &work, &e, true, &p);
    assert_eq!(inspect(&s, &personal)["installed_count"], 0);
    let stdio = create(&s, "cwd-fixture");
    s.call("mcp.map",json!({"id":stdio["id"],"expected_revision":stdio["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"executable":"/usr/bin/true","cwd":r,"env_refs":{"FIXTURE_VAR":"env:FIXTURE_VAR"}}})).unwrap();
    let codex = s
        .call(
            "mcp.prepare",
            json!({"id":stdio["id"],"target_agent":"codex"}),
        )
        .unwrap();
    assert_eq!(
        codex["registration"]["document"]["mcp_servers"]["cwd-fixture"]["cwd"],
        json!(r)
    );
    for a in ["hermes", "claude-code"] {
        assert_eq!(
            s.call("mcp.prepare", json!({"id":stdio["id"],"target_agent":a}))
                .unwrap_err()
                .code,
            "mcp_adapter_unsupported"
        );
    }
}
#[test]
fn explicit_native_import_keeps_credentials_local_and_restores_exact_entry_after_disable() {
    let (_tmp, r, s) = root();
    let home = r.join("hermes");
    let t = target(&s, &home, "hermes", "default");
    let config="model: keep\nmcp_servers:\n  native-key:\n    command: /usr/bin/true\n    args: [literal, DO_NOT_EXPOSE_NATIVE_ARG]\n    env:\n      TOKEN: SUPER_PRIVATE_NATIVE_TOKEN\n    timeout: 70\n    tools: [one]\n";
    fs::write(home.join("config.yaml"), config).unwrap();
    let p = s
        .call(
            "mcp.install_import_preview",
            json!({"target_id":t["id"],"key":"native-key"}),
        )
        .unwrap();
    assert!(!p.to_string().contains("SUPER_PRIVATE_NATIVE_TOKEN"));
    let i=s.call("mcp.install_import",json!({"target_id":t["id"],"key":"native-key","plan_digest":p["plan_digest"],"name":"Imported MCP","confirm_import":true})).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("config.yaml")).unwrap(),
        config
    );
    let e = s
        .call("entity.get", json!({"id":i["imported_id"]}))
        .unwrap();
    assert!(!e.to_string().contains("/usr/bin/true"));
    assert!(!e.to_string().contains("SUPER_PRIVATE_NATIVE_TOKEN"));
    assert!(e["heads"][0]["data"]["command_hint"] == "true");
    let inspection = s
        .call("mcp.inspect", json!({"id":e["id"],"target_agent":"hermes"}))
        .unwrap();
    assert!(!inspection.to_string().contains("DO_NOT_EXPOSE_NATIVE_ARG"));
    assert!(!inspection
        .to_string()
        .contains("SUPER_PRIVATE_NATIVE_TOKEN"));
    assert_eq!(inspection["mapping"]["native_snapshot"], true);
    assert_eq!(
        s.call("mcp.prepare", json!({"id":e["id"],"target_agent":"hermes"}))
            .unwrap_err()
            .code,
        "mcp_not_ready"
    );
    let off = plan(&s, &t, &e, false);
    apply(&s, &t, &e, false, &off);
    let on = plan(&s, &t, &e, true);
    assert!(!on.to_string().contains("SUPER_PRIVATE_NATIVE_TOKEN"));
    apply(&s, &t, &e, true, &on);
    let config = fs::read_to_string(home.join("config.yaml")).unwrap();
    assert!(config.contains("SUPER_PRIVATE_NATIVE_TOKEN"));
    assert!(config.contains("timeout: 70"));
    assert!(config.contains("- one"));
    let renamed=s.call("entity.update",json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"name":"Renamed native"})).unwrap();
    let updated = plan(&s, &t, &renamed, true);
    apply(&s, &t, &renamed, true, &updated);
    assert!(fs::read_to_string(home.join("config.yaml"))
        .unwrap()
        .contains("SUPER_PRIVATE_NATIVE_TOKEN"));
    assert!(fs::read_to_string(home.join("config.yaml"))
        .unwrap()
        .contains("DO_NOT_EXPOSE_NATIVE_ARG"));
    let read = Service::open(&r.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(read.call("mcp.install_apply",json!({"target_id":t["id"],"id":e["id"],"enabled":false,"plan_digest":"x","confirm_apply":true})).unwrap_err().code,"permission_denied");
    assert!(read
        .call("mcp.install_inspect", json!({"target_id":t["id"]}))
        .is_ok());
}
#[test]
fn invalid_native_documents_collisions_and_symlinks_never_overwrite_files() {
    let (_tmp, r, s) = root();
    let home = r.join("codex");
    let t = target(&s, &home, "codex", "default");
    let e = create(&s, "collision");
    map(&s, &e, json!([]));
    let path = home.join("config.toml");
    let content = "model='keep'\nmcp_servers='invalid'\n";
    fs::write(&path, content).unwrap();
    assert_eq!(
        s.call("mcp.install_inspect", json!({"target_id":t["id"]}))
            .unwrap_err()
            .code,
        "mcp_native_invalid"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
    fs::write(
        &path,
        "[mcp_servers.collision]\ncommand='/usr/bin/true'\nargs=[]\n",
    )
    .unwrap();
    let i = inspect(&s, &t);
    assert_eq!(
        s.call(
            "mcp.install_preview",
            json!({"target_id":t["id"],"id":e["id"],"enabled":true,"snapshot":i["snapshot"]})
        )
        .unwrap_err()
        .code,
        "mcp_name_conflict"
    );
    fs::write(
        &path,
        "[mcp_servers.legacy]\ntype='sse'\nurl='https://example.org/sse'\n",
    )
    .unwrap();
    assert_eq!(
        s.call(
            "mcp.install_import_preview",
            json!({"target_id":t["id"],"key":"legacy"})
        )
        .unwrap_err()
        .code,
        "mcp_import_unsupported"
    );
    #[cfg(unix)]
    {
        fs::remove_file(&path).unwrap();
        let other = r.join("other");
        fs::write(&other, "").unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert_eq!(
            s.call("mcp.install_inspect", json!({"target_id":t["id"]}))
                .unwrap_err()
                .code,
            "unsafe_native_path"
        );
    }
}
#[test]
fn imported_native_credentials_and_installation_journals_do_not_enter_git_sync() {
    use continuo_core::{
        crypto,
        sync::{configure, configured, SyncBackend},
    };
    let (_tmp, r, a) = root();
    let remote = r.join("remote.git");
    assert!(std::process::Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    let secret_key = r.join("sync-key");
    crypto::generate_key(&secret_key).unwrap();
    let b = Service::open(&r.join("b"), Policy::local_user()).unwrap();
    for s in [&a, &b] {
        configure(
            &s.store,
            remote.to_str().unwrap(),
            secret_key.to_str().unwrap(),
        )
        .unwrap();
    }
    let home = r.join("hermes");
    let t = target(&a, &home, "hermes", "default");
    let native="mcp_servers:\n  imported:\n    command: /usr/bin/true\n    env:\n      TOKEN: DO_NOT_SYNC_NATIVE_SECRET\n";
    fs::write(home.join("config.yaml"), native).unwrap();
    let p = a
        .call(
            "mcp.install_import_preview",
            json!({"target_id":t["id"],"key":"imported"}),
        )
        .unwrap();
    let i=a.call("mcp.install_import",json!({"target_id":t["id"],"key":"imported","name":"Imported","plan_digest":p["plan_digest"],"confirm_import":true})).unwrap();
    configured(&a.store).unwrap().run(&a.store).unwrap();
    configured(&b.store).unwrap().run(&b.store).unwrap();
    let events = serde_json::to_string(&b.store.events().unwrap()).unwrap();
    assert!(!events.contains("DO_NOT_SYNC_NATIVE_SECRET"));
    assert!(!events.contains("/usr/bin/true"));
    assert!(!events.contains(home.to_str().unwrap()));
    assert!(b
        .store
        .metadata(&format!("mcp_install:{}", t["id"].as_str().unwrap()))
        .unwrap()
        .is_none());
    assert!(!b.store.data_dir.join("mcp-install-backups").exists());
    assert_eq!(
        b.call(
            "mcp.inspect",
            json!({"id":i["imported_id"],"target_agent":"hermes"})
        )
        .unwrap()["ready"],
        false
    );
}
#[test]
fn native_policy_fields_survive_definition_updates_and_unrelated_files_keep_comments() {
    let (_tmp, r, s) = root();
    let home = r.join("hermes");
    let t = target(&s, &home, "hermes", "default");
    let config="# HEADER\nmodel: keep\nmcp_servers:\n  managed:\n    command: /usr/bin/true\n    timeout: 70\n    tools: [one]\n# FOOTER\nfuture: true\n";
    fs::write(home.join("config.yaml"), config).unwrap();
    let p = s
        .call(
            "mcp.install_import_preview",
            json!({"target_id":t["id"],"key":"managed"}),
        )
        .unwrap();
    let i=s.call("mcp.install_import",json!({"target_id":t["id"],"key":"managed","name":"Managed","plan_digest":p["plan_digest"],"confirm_import":true})).unwrap();
    let e = s
        .call("entity.get", json!({"id":i["imported_id"]}))
        .unwrap();
    let changed = s
        .call(
            "entity.update",
            json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"name":"Renamed"}),
        )
        .unwrap();
    let p = plan(&s, &t, &changed, true);
    apply(&s, &t, &changed, true, &p);
    let text = fs::read_to_string(home.join("config.yaml")).unwrap();
    assert!(text.contains("timeout: 70"));
    assert!(text.contains("- one"));
    assert!(text.contains("# HEADER"));
    assert!(text.contains("future: true"));
}
#[test]
fn interrupted_native_write_can_be_recovered_but_external_edits_block_automatic_recovery() {
    let (_tmp, r, s) = root();
    let home = r.join("codex");
    let t = target(&s, &home, "codex", "default");
    let original = "model='keep'\n";
    fs::write(home.join("config.toml"), original).unwrap();
    let e = create(&s, "recover");
    map(&s, &e, json!([]));
    let p = plan(&s, &t, &e, true);
    let v = apply(&s, &t, &e, true, &p);
    let backup = s
        .store
        .data_dir
        .join("mcp-install-backups")
        .join(format!("{}.json", v["revision"].as_str().unwrap()));
    let journal: Value = serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
    let metadata_key = format!("mcp_install:{}", t["id"].as_str().unwrap());
    s.store
        .set_metadata(
            &metadata_key,
            &serde_json::to_string(&journal["previous"]).unwrap(),
        )
        .unwrap();
    s.call("system.status", json!({})).unwrap();
    let journal_path = s.store.data_dir.join("mcp-install-journal.json");
    fs::write(&journal_path, serde_json::to_vec(&journal).unwrap()).unwrap();
    let after = fs::read_to_string(home.join("config.toml")).unwrap();
    let read = Service::open(&r.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(
        read.call("mcp.install_inspect", json!({"target_id":t["id"]}))
            .unwrap_err()
            .code,
        "mcp_recovery_required"
    );
    assert_eq!(fs::read_to_string(home.join("config.toml")).unwrap(), after);
    s.call("mcp.install_recover", json!({})).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
    assert!(!journal_path.exists());
    fs::write(&journal_path, serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::write(home.join("config.toml"), "model='external-edit'\n").unwrap();
    assert_eq!(
        s.call("mcp.install_recover", json!({})).unwrap_err().code,
        "mcp_recovery_conflict"
    );
    assert!(journal_path.exists());
    assert_eq!(
        fs::read_to_string(home.join("config.toml")).unwrap(),
        "model='external-edit'\n"
    );
}
