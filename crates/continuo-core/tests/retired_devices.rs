use continuo_core::{
    api::{Policy, Service},
    model::Event,
};
use serde_json::json;
use std::{fs, path::Path};
fn legacy(s: &Service) -> Event {
    Event {
        schema_version: 1,
        revision: uuid::Uuid::new_v4().to_string(),
        entity_id: uuid::Uuid::new_v4().to_string(),
        kind: "device".into(),
        name: "Legacy device description".into(),
        data: json!({"description":"Portable metadata retained as history"}),
        deleted: false,
        parents: vec![],
        device_id: s.store.device_id().unwrap(),
        timestamp_ms: 1,
    }
}
#[test]
fn retired_devices_are_not_creatable_or_listed_but_existing_history_and_origin_ids_are_retained() {
    let t = tempfile::tempdir().unwrap();
    let s = Service::open(&t.path().join("vault"), Policy::local_user()).unwrap();
    let e = legacy(&s);
    s.store.import_events(&[e.clone()]).unwrap();
    let status = s.call("system.status", json!({})).unwrap();
    assert_eq!(status["device_id"], e.device_id);
    assert!(status["counts"].get("device").is_none());
    assert_eq!(
        s.call("entity.list", json!({})).unwrap()["entities"],
        json!([])
    );
    assert_eq!(s.store.list(Some("device"), true).unwrap().len(), 1);
    assert_eq!(
        s.call(
            "entity.create",
            json!({"kind":"device","name":"Removed module","data":{}})
        )
        .unwrap_err()
        .code,
        "invalid_params"
    );
    assert_eq!(
        s.store
            .create("device", "Removed module", json!({}))
            .unwrap_err()
            .code,
        "invalid_kind"
    );
    let description = s.call("system.describe", json!({})).unwrap();
    for method in ["entity.create", "entity.list"] {
        let op = description["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["method"] == method)
            .unwrap();
        let kinds = op["input_schema"]["properties"]["kind"]["enum"]
            .as_array()
            .unwrap();
        assert_eq!(kinds.len(), 9);
        assert!(!kinds.contains(&json!("device")));
    }
    assert_eq!(
        s.call("entity.get", json!({"id":e.entity_id})).unwrap()["heads"][0],
        serde_json::to_value(&e).unwrap()
    );
    assert_eq!(
        s.call(
            "entity.history_version",
            json!({"id":e.entity_id,"revision":e.revision})
        )
        .unwrap(),
        serde_json::to_value(&e).unwrap()
    );
    assert_eq!(s.store.events().unwrap(), vec![e]);
}
#[test]
fn legacy_device_history_syncs_and_rebuilds_from_markdown_without_reintroducing_the_module() {
    use continuo_core::{
        crypto,
        sync::{configure, configured, SyncBackend},
    };
    let t = tempfile::tempdir().unwrap();
    let r = fs::canonicalize(t.path()).unwrap();
    let a = Service::open(&r.join("a"), Policy::local_user()).unwrap();
    let bdir = r.join("b");
    let b = Service::open(&bdir, Policy::local_user()).unwrap();
    let remote = r.join("remote.git");
    assert!(std::process::Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    let key = r.join("sync-key");
    crypto::generate_key(&key).unwrap();
    for s in [&a, &b] {
        configure(&s.store, remote.to_str().unwrap(), key.to_str().unwrap()).unwrap();
    }
    let e = legacy(&a);
    a.store.import_events(&[e.clone()]).unwrap();
    configured(&a.store).unwrap().run(&a.store).unwrap();
    configured(&b.store).unwrap().run(&b.store).unwrap();
    assert_eq!(b.store.get(&e.entity_id).unwrap().heads[0], e);
    assert_eq!(
        b.call("entity.list", json!({})).unwrap()["entities"],
        json!([])
    );
    let b_device_id = b.store.device_id().unwrap();
    assert_ne!(b_device_id, e.device_id);
    assert!(bdir
        .join("devices")
        .join(format!("{}.md", e.entity_id))
        .is_file());
    drop(b);
    for file in [
        "continuo.sqlite",
        "continuo.sqlite-wal",
        "continuo.sqlite-shm",
    ] {
        let p = bdir.join(file);
        if p.exists() {
            fs::remove_file(p).unwrap();
        }
    }
    let b = Service::open(&bdir, Policy::local_user()).unwrap();
    assert_eq!(b.store.device_id().unwrap(), b_device_id);
    assert_eq!(b.store.get(&e.entity_id).unwrap().heads[0], e);
    let deleted = a
        .call(
            "entity.delete",
            json!({"id":e.entity_id,"expected_revision":e.revision}),
        )
        .unwrap();
    assert_eq!(deleted["heads"][0]["deleted"], true);
    configured(&a.store).unwrap().run(&a.store).unwrap();
    configured(&b.store).unwrap().run(&b.store).unwrap();
    assert!(b.store.get(&e.entity_id).unwrap().heads[0].deleted);
    assert_eq!(
        b.store.history_version(&e.entity_id, &e.revision).unwrap(),
        e
    );
    assert_eq!(
        b.call("entity.list", json!({"include_deleted":true}))
            .unwrap()["entities"],
        json!([])
    );
    assert!(!Path::new(&bdir).join(".continuo/workspace-runs").exists());
}
