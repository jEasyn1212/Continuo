use continuo_core::{
    adapters::Registry,
    api::{Policy, Service},
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn fixture() -> (tempfile::TempDir, PathBuf, Service) {
    let temp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(temp.path()).unwrap();
    let service = Service::open(&root.join("vault"), Policy::local_user()).unwrap();
    (temp, root, service)
}
fn create(s: &Service, kind: &str, name: &str, data: Value) -> Value {
    s.call(
        "entity.create",
        json!({"kind":kind,"name":name,"data":data}),
    )
    .unwrap()
}
fn composition(s: &Service) -> (Value, Value) {
    let r = create(
        s,
        "reference",
        "Business facts",
        json!({"body":"REF_BODY_NOT_RESIDENT","description":"Read on demand"}),
    );
    let p = create(
        s,
        "prompt",
        "Resident",
        json!({"body":"VERIFY_BEFORE_REPORTING"}),
    );
    let i = create(
        s,
        "identity",
        "Work",
        json!({"instructions":"中文身份指令","prompt_ids":[p["id"]],"reference_ids":[r["id"]]}),
    );
    (i, r)
}
fn map(s: &Service, root: &std::path::Path, agent: &str) -> String {
    fs::create_dir_all(root).unwrap();
    let t = s.call("target.map",json!({"expected_revision":"none","target_agent":agent,"config_root":root,"profile":"default","label":agent})).unwrap();
    format!("target:{}", t["target"]["id"].as_str().unwrap())
}
fn inspect(s: &Service, scope: &str) -> Value {
    s.call("identity.scope_inspect", json!({"scope_id":scope}))
        .unwrap()
}
fn preview(s: &Service, scope: &str, source: Option<&Value>) -> Value {
    let mut p = json!({"scope_id":scope});
    if let Some(source) = source {
        p["id"] = source.clone();
    }
    s.call("identity.scope_preview", p).unwrap()
}
fn apply(s: &Service, scope: &str, source: Option<&Value>, plan: &Value) -> Value {
    let mut p = json!({"scope_id":scope,"plan_digest":plan["plan_digest"],"confirm_apply":true});
    if let Some(source) = source {
        p["id"] = source.clone();
    }
    s.call("identity.scope_apply", p).unwrap()
}

#[test]
fn three_native_adapters_read_live_files_separately_from_source_and_preserve_unmanaged_text() {
    let (_temp, root, s) = fixture();
    let (identity, reference) = composition(&s);
    for a in Registry::default().list() {
        let home = root.join(a.id);
        let scope = map(&s, &home, a.id);
        let layout = Registry::default()
            .get(a.id)
            .unwrap()
            .native_layout(&home, "default")
            .unwrap();
        fs::write(&layout.instruction_path, "ORIGINAL 中文内容\n").unwrap();
        let before = inspect(&s, &scope);
        assert_eq!(before["files"][0]["content"], "ORIGINAL 中文内容\n");
        assert!(before["source_id"].is_null());
        let p = preview(&s, &scope, Some(&identity["id"]));
        assert_eq!(
            fs::read_to_string(&layout.instruction_path).unwrap(),
            "ORIGINAL 中文内容\n"
        );
        assert!(!p["resident_instructions"]
            .as_str()
            .unwrap()
            .contains("REF_BODY_NOT_RESIDENT"));
        let actual = apply(&s, &scope, Some(&identity["id"]), &p);
        assert_eq!(actual["source_id"], identity["id"]);
        assert_eq!(actual["current_session_verified"], false);
        assert!(actual["files"][0]["managed_range"].is_object());
        assert!(actual["files"][0]["content"]
            .as_str()
            .unwrap()
            .starts_with("ORIGINAL 中文内容\n"));
        let refpath = layout
            .references_path
            .join(format!("{}.md", reference["id"].as_str().unwrap()));
        fs::write(&refpath, "EXTERNAL_ACTUAL_REFERENCE").unwrap();
        assert!(s
            .call(
                "identity.scope_preview",
                json!({"scope_id":scope,"id":identity["id"]})
            )
            .is_err());
        let actual = inspect(&s, &scope);
        assert_eq!(actual["file_state"], "modified");
        assert!(actual["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["content"] == "EXTERNAL_ACTUAL_REFERENCE"));
    }
    assert_eq!(
        s.call("identity.scopes", json!({})).unwrap()["scopes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn reviewed_application_and_rollback_refuse_stale_or_external_edits() {
    let (_temp, root, s) = fixture();
    let (i, _) = composition(&s);
    let scope = map(&s, &root.join("codex"), "codex");
    let path = root.join("codex/AGENTS.md");
    fs::write(&path, "Original").unwrap();
    let p = preview(&s, &scope, Some(&i["id"]));
    fs::write(&path, "Changed after preview").unwrap();
    assert_eq!(s.call("identity.scope_apply",json!({"scope_id":scope,"id":i["id"],"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap_err().code,"native_preview_stale");
    let p = preview(&s, &scope, Some(&i["id"]));
    apply(&s, &scope, Some(&i["id"]), &p);
    let target_id = scope.strip_prefix("target:").unwrap();
    let rollback = s
        .call(
            "configuration.rollback_preview",
            json!({"target_id":target_id}),
        )
        .unwrap();
    let resident = rollback["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["purpose"] == "resident_instructions")
        .unwrap();
    assert_eq!(resident["after"], "Changed after preview");
    fs::write(&path, "Keep external changes").unwrap();
    assert_eq!(
        s.call(
            "configuration.rollback",
            json!({"target_id":target_id,"expected_revision":rollback["expected_revision"]})
        )
        .unwrap_err()
        .code,
        "native_file_conflict"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "Keep external changes");
}

#[test]
fn workspace_previews_read_previous_generation_and_generate_new_directories_for_all_adapters() {
    let (_temp, root, s) = fixture();
    let (i, r) = composition(&s);
    let w = create(
        &s,
        "workspace",
        "Chat",
        json!({"source_id":i["id"],"instructions":"WORKSPACE_RESIDENT"}),
    );
    for a in Registry::default().list() {
        let scope = format!("workspace:{}:{}", w["id"].as_str().unwrap(), a.id);
        assert!(inspect(&s, &scope)["files"].as_array().unwrap().is_empty());
        let p = preview(&s, &scope, None);
        assert!(!p["resident_instructions"]
            .as_str()
            .unwrap()
            .contains("REF_BODY_NOT_RESIDENT"));
        assert!(p["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["after"] == "REF_BODY_NOT_RESIDENT"));
        let actual = apply(&s, &scope, None, &p);
        assert_eq!(actual["current_session_verified"], false);
        assert!(actual["files"].as_array().unwrap().iter().all(|f| matches!(
            f["purpose"].as_str(),
            Some("resident_instructions" | "reference_on_demand")
        )));
        assert_eq!(actual["source_id"], i["id"]);
    }
    let scope = format!("workspace:{}:codex", w["id"].as_str().unwrap());
    let old = inspect(&s, &scope);
    let olddir = old["directory"].as_str().unwrap();
    s.call("entity.update",json!({"id":r["id"],"expected_revision":r["heads"][0]["revision"],"name":"Business facts","data":{"body":"UPDATED_REF_BODY","description":"Read on demand"}})).unwrap();
    let current = inspect(&s, &scope);
    assert_eq!(current["source_changed"], true);
    assert!(current["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["content"] == "REF_BODY_NOT_RESIDENT"));
    let p = preview(&s, &scope, None);
    let new = apply(&s, &scope, None, &p);
    assert_ne!(new["directory"], old["directory"]);
    assert_eq!(
        fs::read_to_string(
            PathBuf::from(olddir).join(format!("references/{}.md", r["id"].as_str().unwrap()))
        )
        .unwrap(),
        "REF_BODY_NOT_RESIDENT"
    );
    assert!(new["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["content"] == "UPDATED_REF_BODY"));
    assert_eq!(
        s.call(
            "identity.scope_preview",
            json!({"scope_id":scope,"id":i["id"]})
        )
        .unwrap_err()
        .code,
        "workspace_identity_source"
    );
    assert!(!serde_json::to_string(&s.store.events().unwrap())
        .unwrap()
        .contains(root.to_str().unwrap()));
}

#[test]
fn service_enforces_file_read_and_write_authorization() {
    let (_temp, root, s) = fixture();
    let (i, _) = composition(&s);
    let scope = map(&s, &root.join("hermes"), "hermes");
    let p = preview(&s, &scope, Some(&i["id"]));
    let readonly = Service::open(&root.join("vault"), Policy::read_only()).unwrap();
    assert_eq!(
        readonly
            .call("identity.scope_inspect", json!({"scope_id":scope}))
            .unwrap_err()
            .code,
        "permission_denied"
    );
    let reader = Service::open(
        &root.join("vault"),
        Policy {
            admin: true,
            ..Policy::read_only()
        },
    )
    .unwrap();
    assert!(reader
        .call("identity.scope_inspect", json!({"scope_id":scope}))
        .is_ok());
    assert_eq!(reader.call("identity.scope_apply",json!({"scope_id":scope,"id":i["id"],"plan_digest":p["plan_digest"],"confirm_apply":true})).unwrap_err().code,"permission_denied");
    assert_eq!(s.call("identity.scope_apply",json!({"scope_id":scope,"id":i["id"],"plan_digest":p["plan_digest"],"confirm_apply":false})).unwrap_err().code,"native_confirmation_required");
}

#[cfg(unix)]
#[test]
fn native_file_preview_does_not_follow_links_into_unrelated_files() {
    let (_temp, root, s) = fixture();
    let scope = map(&s, &root.join("hermes"), "hermes");
    let secret = root.join("private.txt");
    fs::write(&secret, "DO_NOT_READ").unwrap();
    std::os::unix::fs::symlink(&secret, root.join("hermes/SOUL.md")).unwrap();
    let current = inspect(&s, &scope);
    assert!(current["files"][0]["content"].is_null());
    assert_eq!(current["files"][0]["error"]["code"], "unsafe_native_path");
    assert!(!serde_json::to_string(&current)
        .unwrap()
        .contains("DO_NOT_READ"));
}
