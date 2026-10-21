use continuo_core::{
    adapters::Registry,
    api::{Policy, Service},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn fixture() -> (tempfile::TempDir, PathBuf, Service) {
    let t = tempfile::tempdir().unwrap();
    let r = fs::canonicalize(t.path()).unwrap();
    let s = Service::open(&r.join("vault"), Policy::local_user()).unwrap();
    (t, r, s)
}
fn create(s: &Service, kind: &str, name: &str, data: Value) -> Value {
    s.call(
        "entity.create",
        json!({"kind":kind,"name":name,"data":data}),
    )
    .unwrap()
}
fn workspace(s: &Service) -> Value {
    create(
        s,
        "workspace",
        "Chat",
        json!({"instructions":"Keep source outside the workspace"}),
    )
}
fn mcp(s: &Service, key: &str) -> Value {
    create(
        s,
        "mcp",
        key,
        json!({"server_key":key,"transport":"http","endpoint":"https://example.org/mcp"}),
    )
}
fn sid(w: &Value, agent: &str) -> String {
    format!("workspace:{}:{agent}", w["id"].as_str().unwrap())
}
fn inspect(s: &Service, scope: &str) -> Value {
    s.call("mcp.scope_inspect", json!({"scope_id":scope}))
        .unwrap()
}
fn plan(s: &Service, scope: &str, m: &Value, enabled: bool) -> Value {
    s.call("mcp.scope_preview",json!({"scope_id":scope,"id":m["id"],"enabled":enabled,"snapshot":inspect(s,scope)["snapshot"]})).unwrap()
}
fn apply(s: &Service, scope: &str, m: &Value, enabled: bool, p: &Value) -> Value {
    s.call("mcp.scope_apply",json!({"scope_id":scope,"id":m["id"],"enabled":enabled,"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap()
}
fn flip(s: &Service, scope: &str, m: &Value, enabled: bool) -> Value {
    let p = plan(s, scope, m, enabled);
    apply(s, scope, m, enabled, &p)
}
#[test]
fn native_workspace_contracts_install_http_and_stdio_without_an_instance() {
    let (_t, r, s) = fixture();
    let w = workspace(&s);
    let h = mcp(&s, "docs");
    let m = create(
        &s,
        "mcp",
        "Local",
        json!({"server_key":"local","transport":"stdio","required_env":["PATH"]}),
    );
    s.call("mcp.map",json!({"id":m["id"],"expected_revision":m["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"executable":"/usr/bin/true","args":["PRIVATE_LOCAL_ARG"],"env_refs":{"PATH":"env:PATH"}}})).unwrap();
    for agent in ["claude-code", "codex"] {
        let scope = sid(&w, agent);
        let preview = plan(&s, &scope, &h, true);
        assert!(!Path::new(preview["new_workspace_directory"].as_str().unwrap()).exists());
        let first = apply(&s, &scope, &h, true, &preview);
        let next = flip(&s, &scope, &m, true);
        assert_eq!(next["installed_count"], 2);
        assert_eq!(next["managed_count"], 2);
        assert_ne!(first["directory"], next["directory"]);
        assert!(Path::new(first["path"].as_str().unwrap()).exists());
        let text = fs::read_to_string(next["path"].as_str().unwrap()).unwrap();
        let entries = Registry::default()
            .get(agent)
            .unwrap()
            .mcp_entries(Some(&text))
            .unwrap();
        assert_eq!(entries["docs"]["url"], "https://example.org/mcp");
        assert_eq!(entries["local"]["command"], "/usr/bin/true");
        assert!(text.contains("PRIVATE_LOCAL_ARG"));
        assert!(!next.to_string().contains("PRIVATE_LOCAL_ARG"));
        assert!(
            fs::read_to_string(Path::new(next["directory"].as_str().unwrap()).join(
                if agent == "codex" {
                    "AGENTS.md"
                } else {
                    "CLAUDE.md"
                }
            ))
            .unwrap()
            .contains("Keep source outside")
        );
        assert!(next["guidance"]
            .as_str()
            .unwrap()
            .contains(if agent == "codex" { "信任" } else { "批准" }));
    }
    assert_eq!(
        s.call("target.list", json!({})).unwrap()["targets"],
        json!([])
    );
    assert!(!r.join(".claude.json").exists());
    assert!(!r.join(".codex").exists());
    let hermes = inspect(&s, &sid(&w, "hermes"));
    assert_eq!(hermes["scope"]["supported"], false);
    assert_eq!(s.call("mcp.scope_preview",json!({"scope_id":sid(&w,"hermes"),"id":h["id"],"enabled":true,"snapshot":hermes["snapshot"]})).unwrap_err().code,"workspace_mcp_unsupported");
    assert_eq!(
        Registry::default()
            .list()
            .iter()
            .map(|d| d.capabilities["workspace_mcp"].clone())
            .collect::<Vec<_>>(),
        vec![json!(true), json!(true), json!(false)]
    );
}
#[test]
fn stale_source_mapping_and_other_installations_invalidate_exact_plans() {
    let (_t, _r, s) = fixture();
    let w = workspace(&s);
    let m = mcp(&s, "docs");
    let scope = sid(&w, "codex");
    let i = inspect(&s, &scope);
    let p = plan(&s, &scope, &m, true);
    s.call("mcp.map",json!({"id":m["id"],"expected_revision":m["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"bearer_env":"env:FIXTURE_TOKEN"}})).unwrap();
    assert_eq!(
        s.call(
            "mcp.scope_preview",
            json!({"scope_id":scope,"id":m["id"],"enabled":true,"snapshot":i["snapshot"]})
        )
        .unwrap_err()
        .code,
        "mcp_install_stale"
    );
    assert_eq!(s.call("mcp.scope_apply",json!({"scope_id":scope,"id":m["id"],"enabled":true,"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap_err().code,"mcp_install_stale");
    assert_eq!(inspect(&s, &scope)["generated"], false);
    let v = flip(&s, &scope, &m, true);
    assert_eq!(v["source_changed"], false);
    let old = plan(&s, &scope, &m, false);
    s.call("entity.update",json!({"id":w["id"],"expected_revision":w["heads"][0]["revision"],"name":"Updated","data":{"instructions":"Changed"}})).unwrap();
    assert_eq!(inspect(&s, &scope)["source_changed"], true);
    assert!(s.call("mcp.scope_apply",json!({"scope_id":scope,"id":m["id"],"enabled":false,"plan_digest":old["plan_digest"],"confirm_apply":true})).is_err());
    assert_eq!(inspect(&s, &scope)["installed_count"], 1);
}
#[test]
fn external_edits_missing_files_and_symlinks_are_preserved_and_block_mutations() {
    let (_t, r, s) = fixture();
    let w = workspace(&s);
    let m = mcp(&s, "docs");
    let scope = sid(&w, "codex");
    let v = flip(&s, &scope, &m, true);
    let path = Path::new(v["path"].as_str().unwrap());
    fs::write(
        path,
        "# EXTERNAL EDIT\n[mcp_servers.external]\nurl='https://example.org/changed'\n",
    )
    .unwrap();
    let i = inspect(&s, &scope);
    assert_eq!(i["files_intact"], false);
    assert_eq!(
        s.call(
            "mcp.scope_preview",
            json!({"scope_id":scope,"id":m["id"],"enabled":false,"snapshot":i["snapshot"]})
        )
        .unwrap_err()
        .code,
        "workspace_modified"
    );
    assert!(fs::read_to_string(path).unwrap().contains("EXTERNAL EDIT"));
    fs::remove_file(path).unwrap();
    assert_eq!(inspect(&s, &scope)["files_intact"], false);
    let elsewhere = r.join("external.toml");
    fs::write(&elsewhere, "# KEEP\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, path).unwrap();
    assert_eq!(
        s.call("mcp.scope_inspect", json!({"scope_id":scope}))
            .unwrap_err()
            .code,
        "unsafe_native_path"
    );
    assert_eq!(fs::read_to_string(elsewhere).unwrap(), "# KEEP\n");
}
#[test]
fn skill_and_mcp_regeneration_preserve_each_other_and_old_agent_generations() {
    let (_t, r, s) = fixture();
    let w = workspace(&s);
    let m = mcp(&s, "docs");
    let scope = sid(&w, "codex");
    let pkg = r.join("skill");
    fs::create_dir(&pkg).unwrap();
    fs::write(
        pkg.join("SKILL.md"),
        "---\nname: research\ndescription: Verify evidence\n---\n\nRead on demand\n",
    )
    .unwrap();
    let p = s.call("skill.preview_local", json!({"path":pkg})).unwrap();
    let skill=s.call("skill.import",json!({"ticket":p["ticket"],"package_digest":p["candidates"][0]["package"]["digest"],"confirm_import":true})).unwrap();
    let first = flip(&s, &scope, &m, true);
    let si = s
        .call("skill.scope_inspect", json!({"scope_id":scope}))
        .unwrap();
    let changed=s.call("skill.scope_toggle",json!({"scope_id":scope,"id":skill["id"],"enabled":true,"snapshot":si["snapshot"],"expected_revision":skill["heads"][0]["revision"]})).unwrap();
    let dir = Path::new(changed["new_workspace_directory"].as_str().unwrap());
    assert!(dir.join(".agents/skills/research/SKILL.md").exists());
    assert!(fs::read_to_string(dir.join(".codex/config.toml"))
        .unwrap()
        .contains("docs"));
    let claude = flip(&s, &sid(&w, "claude-code"), &m, true);
    let disabled = flip(&s, &scope, &m, false);
    assert!(Path::new(disabled["directory"].as_str().unwrap())
        .join(".agents/skills/research/SKILL.md")
        .exists());
    assert_eq!(disabled["installed_count"], 0);
    assert!(fs::read_to_string(first["path"].as_str().unwrap())
        .unwrap()
        .contains("docs"));
    assert!(fs::read_to_string(claude["path"].as_str().unwrap())
        .unwrap()
        .contains("docs"));
    assert_eq!(
        inspect(&s, &sid(&w, "claude-code"))["directory"],
        claude["directory"]
    );
    let preview = s
        .call(
            "workspace.preview",
            json!({"id":w["id"],"target_agent":"codex"}),
        )
        .unwrap();
    assert_eq!(preview["mcp_installed"], false);
    assert_eq!(preview["skill_count"], 1);
}
#[test]
fn instance_private_credentials_are_never_reused_by_workspace_installation() {
    let (_t, r, s) = fixture();
    let w = workspace(&s);
    let home = r.join("hermes");
    fs::create_dir(&home).unwrap();
    let t=s.call("target.map",json!({"expected_revision":"none","target_agent":"hermes","config_root":home,"profile":"default","label":"Fixture"})).unwrap();
    let original="mcp_servers:\n  secret:\n    url: https://example.org/mcp\n    headers:\n      Authorization: PRIVATE_INSTANCE_TOKEN\n";
    fs::write(home.join("config.yaml"), original).unwrap();
    let p = s
        .call(
            "mcp.install_import_preview",
            json!({"target_id":t["target"]["id"],"key":"secret"}),
        )
        .unwrap();
    s.call("mcp.install_import",json!({"target_id":t["target"]["id"],"key":"secret","plan_digest":p["plan_digest"],"name":"Secret","confirm_import":true})).unwrap();
    let m = s.call("entity.list", json!({"kind":"mcp"})).unwrap()["entities"][0].clone();
    let scope = sid(&w, "codex");
    assert!(!inspect(&s, &scope)
        .to_string()
        .contains("PRIVATE_INSTANCE_TOKEN"));
    assert_eq!(s.call("mcp.scope_preview",json!({"scope_id":scope,"id":m["id"],"enabled":true,"snapshot":inspect(&s,&scope)["snapshot"]})).unwrap_err().code,"mcp_not_ready");
    let mapping = s
        .call("mcp.inspect", json!({"id":m["id"],"target_agent":"codex"}))
        .unwrap()["mapping"]
        .clone();
    s.call("mcp.map",json!({"id":m["id"],"expected_revision":m["heads"][0]["revision"],"expected_mapping_revision":mapping["revision"],"mapping":{"bearer_env":"env:WORKSPACE_TOKEN"}})).unwrap();
    let v = flip(&s, &scope, &m, true);
    let text = fs::read_to_string(v["path"].as_str().unwrap()).unwrap();
    assert!(text.contains("WORKSPACE_TOKEN"));
    assert!(!text.contains("PRIVATE_INSTANCE_TOKEN"));
    assert_eq!(
        fs::read_to_string(home.join("config.yaml")).unwrap(),
        original
    );
}
#[test]
fn bare_git_transfers_definitions_but_never_workspace_selections_native_files_or_local_args() {
    use continuo_core::{
        crypto,
        sync::{configure, configured, SyncBackend},
    };
    let (_t, r, a) = fixture();
    let remote = r.join("remote.git");
    assert!(std::process::Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    let key = r.join("sync-key");
    crypto::generate_key(&key).unwrap();
    let b = Service::open(&r.join("b"), Policy::local_user()).unwrap();
    for s in [&a, &b] {
        configure(&s.store, remote.to_str().unwrap(), key.to_str().unwrap()).unwrap();
    }
    let w = workspace(&a);
    let m = create(
        &a,
        "mcp",
        "Local",
        json!({"server_key":"local","transport":"stdio"}),
    );
    a.call("mcp.map",json!({"id":m["id"],"expected_revision":m["heads"][0]["revision"],"expected_mapping_revision":"none","mapping":{"executable":"/usr/bin/true","args":["PRIVATE_SYNC_EXCLUDED"]}})).unwrap();
    flip(&a, &sid(&w, "codex"), &m, true);
    configured(&a.store).unwrap().run(&a.store).unwrap();
    configured(&b.store).unwrap().run(&b.store).unwrap();
    assert!(b
        .store
        .metadata(&format!(
            "workspace_mcp_selection:{}:codex",
            w["id"].as_str().unwrap()
        ))
        .unwrap()
        .is_none());
    assert!(b
        .store
        .metadata(&format!(
            "workspace_generations:{}",
            w["id"].as_str().unwrap()
        ))
        .unwrap()
        .is_none());
    assert!(!serde_json::to_string(&b.store.events().unwrap())
        .unwrap()
        .contains("PRIVATE_SYNC_EXCLUDED"));
    assert_eq!(inspect(&b, &sid(&w, "codex"))["generated"], false);
}
#[test]
fn collisions_readonly_policy_and_prior_writer_cannot_change_workspace_installation() {
    let (_t, r, s) = fixture();
    let w = workspace(&s);
    let m = mcp(&s, "duplicate");
    let other = mcp(&s, "duplicate");
    let scope = sid(&w, "claude-code");
    let v = flip(&s, &scope, &m, true);
    assert_eq!(s.call("mcp.scope_preview",json!({"scope_id":scope,"id":other["id"],"enabled":true,"snapshot":inspect(&s,&scope)["snapshot"]})).unwrap_err().code,"mcp_key_collision");
    let ro = Service::open(&r.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(inspect(&ro, &scope)["installed_count"], 1);
    let p = plan(&s, &scope, &m, false);
    assert!(ro.call("mcp.scope_apply",json!({"scope_id":scope,"id":m["id"],"enabled":false,"plan_digest":p["plan_digest"],"confirm_apply":true})).is_err());
    assert!(Path::new(v["path"].as_str().unwrap()).exists());
    let old = rusqlite::Connection::open(r.join("vault/continuo.sqlite")).unwrap();
    old.create_scalar_function(
        "continuo_markdown_writer",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        |_| Ok(8_i32),
    )
    .unwrap();
    assert!(old
        .execute("UPDATE metadata SET value=value WHERE key='device_id'", [])
        .is_err());
}
