use continuo_core::{
    api::{Policy, Service},
    markdown,
    model::Event,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn open(path: &Path) -> Service {
    Service::open(path, Policy::local_user()).unwrap()
}
fn create(s: &Service, kind: &str, body: &str) -> Value {
    let key = if kind == "identity" {
        "instructions"
    } else {
        "body"
    };
    s.call(
        "entity.create",
        json!({"kind":kind,"name":"Portable Markdown","data":{key:body,"extension":{"keep":true}}}),
    )
    .unwrap()
}
fn source(s: &Service, id: &Value) -> PathBuf {
    PathBuf::from(
        s.call("document.info", json!({"id":id})).unwrap()["paths"][0]
            .as_str()
            .unwrap(),
    )
}
fn remove_index(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let p = path.join(format!("continuo.sqlite{suffix}"));
        if p.exists() {
            fs::remove_file(p).unwrap();
        }
    }
}
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest)
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}
#[test]
fn bodies_are_markdown_and_external_edits_change_versions_not_identity_or_extensions() {
    let t = tempfile::tempdir().unwrap();
    let s = open(&t.path().join("vault"));
    for kind in ["identity", "prompt", "reference"] {
        let e = create(&s, kind, "# Original\nLiteral $(never-run)\r\n---\n");
        let path = source(&s, &e["id"]);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("# Original\nLiteral $(never-run)\r\n---\n"));
        let (header, body) = text[4..].split_once("\n---\n").unwrap();
        assert!(!header.contains("# Original"));
        assert!(body.starts_with("# Original"));
        fs::write(&path, text.replace("# Original", "# Edited externally")).unwrap();
        let changed = s.call("entity.get", json!({"id":e["id"]})).unwrap();
        assert_ne!(changed["heads"][0]["revision"], e["heads"][0]["revision"]);
        assert_eq!(
            changed["heads"][0]["parents"],
            json!([e["heads"][0]["revision"]])
        );
        assert_eq!(changed["heads"][0]["data"]["extension"]["keep"], true);
        assert_eq!(
            s.call(
                "entity.update",
                json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"name":"Stale"})
            )
            .unwrap_err()
            .code,
            "revision_conflict"
        );
        let mut forged = markdown::decode(&fs::read_to_string(&path).unwrap()).unwrap();
        forged.device_id = uuid::Uuid::new_v4().to_string();
        fs::write(&path, markdown::encode(&forged).unwrap()).unwrap();
        assert_eq!(
            s.call("entity.list", json!({})).unwrap_err().code,
            "markdown_identity_changed"
        );
        // Keep the next independent case usable.
        let h: Event = serde_json::from_value(changed["heads"][0].clone()).unwrap();
        fs::write(path, markdown::encode(&h).unwrap()).unwrap();
    }
}
#[test]
fn deletion_rename_and_restoration_preserve_causal_history() {
    let t = tempfile::tempdir().unwrap();
    let s = open(&t.path().join("vault"));
    let e = create(&s, "prompt", "# body");
    let initial = source(&s, &e["id"]);
    let renamed = initial.with_file_name("human-readable.md");
    fs::rename(initial, &renamed).unwrap();
    assert_eq!(source(&s, &e["id"]), renamed);
    assert_eq!(s.store.events().unwrap().len(), 1);
    let copy = fs::read_to_string(&renamed).unwrap();
    fs::remove_file(&renamed).unwrap();
    let deleted = s.call("entity.get", json!({"id":e["id"]})).unwrap();
    assert_eq!(deleted["heads"][0]["deleted"], true);
    fs::write(&renamed, copy).unwrap();
    let restored = s.call("entity.get", json!({"id":e["id"]})).unwrap();
    assert_eq!(restored["heads"][0]["deleted"], false);
    assert_eq!(
        restored["heads"][0]["parents"],
        json!([deleted["heads"][0]["revision"]])
    );
    assert_eq!(s.store.events().unwrap().len(), 3);
}
#[test]
fn interrupted_tombstone_materialization_does_not_resurrect_leftover_working_file() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("vault");
    let s = open(&dir);
    let e = create(&s, "reference", "# preserved");
    let path = source(&s, &e["id"]);
    let old = fs::read_to_string(&path).unwrap();
    let working = fs::read(dir.join(".continuo/working.json")).unwrap();
    s.call(
        "entity.delete",
        json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"]}),
    )
    .unwrap();
    // History commit succeeded, but a crash left the old projection and baseline.
    fs::write(path.clone(), old).unwrap();
    fs::write(dir.join(".continuo/working.json"), working).unwrap();
    assert_eq!(
        s.call("entity.get", json!({"id":e["id"]})).unwrap()["heads"][0]["deleted"],
        true
    );
    assert!(!path.exists());
    assert_eq!(s.store.events().unwrap().len(), 2);
}
#[test]
fn deleting_sqlite_rebuilds_content_history_and_local_state_from_files() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("vault");
    let s = open(&dir);
    let e = create(&s, "identity", "# role");
    let device = s.store.device_id().unwrap();
    s.store.set_metadata("fixture_state", "retained").unwrap();
    s.call(
        "entity.update",
        json!({"id":e["id"],"expected_revision":e["heads"][0]["revision"],"name":"Changed"}),
    )
    .unwrap();
    let events = s.store.events().unwrap();
    drop(s);
    remove_index(&dir);
    let rebuilt = open(&dir);
    assert_eq!(rebuilt.store.events().unwrap(), events);
    assert_eq!(rebuilt.store.device_id().unwrap(), device);
    assert_eq!(
        rebuilt.store.metadata("fixture_state").unwrap().as_deref(),
        Some("retained")
    );
    let conn = rusqlite::Connection::open(dir.join("continuo.sqlite")).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        10
    );
}
#[test]
fn portable_copy_needs_no_sqlite_and_does_not_transfer_local_device_metadata() {
    let t = tempfile::tempdir().unwrap();
    let a = open(&t.path().join("a"));
    let e = create(&a, "identity", "# role");
    let preset = a
        .call(
            "entity.create",
            json!({"kind":"preset","name":"Work","data":{"identity_id":e["id"]}}),
        )
        .unwrap();
    let b = t.path().join("b");
    copy_tree(&a.store.data_dir.join(".continuo"), &b.join(".continuo"));
    fs::remove_file(b.join(".continuo/local-state.json")).unwrap();
    copy_tree(&a.store.data_dir.join("identities"), &b.join("identities"));
    copy_tree(&a.store.data_dir.join("presets"), &b.join("presets"));
    let other = open(&b);
    assert_eq!(other.store.events().unwrap(), a.store.events().unwrap());
    assert_ne!(
        other.store.device_id().unwrap(),
        a.store.device_id().unwrap()
    );
    assert_eq!(
        other
            .call("entity.get", json!({"id":preset["id"]}))
            .unwrap()["heads"][0]["data"]["identity_id"],
        e["id"]
    );
}
#[test]
fn legacy_sqlite_upgrade_preserves_history_and_blocks_already_open_old_writers() {
    let t = tempfile::tempdir().unwrap();
    let seed = open(&t.path().join("seed"));
    let e = create(&seed, "prompt", "# legacy");
    let dir = t.path().join("legacy");
    fs::create_dir(&dir).unwrap();
    let old = rusqlite::Connection::open(dir.join("continuo.sqlite")).unwrap();
    old.execute_batch("CREATE TABLE events (revision TEXT PRIMARY KEY,entity_id TEXT NOT NULL,kind TEXT NOT NULL,payload TEXT NOT NULL); CREATE TABLE metadata (key TEXT PRIMARY KEY,value TEXT NOT NULL); PRAGMA user_version=1;").unwrap();
    old.execute(
        "INSERT INTO events VALUES (?1,?2,'prompt',?3)",
        rusqlite::params![
            e["heads"][0]["revision"].as_str().unwrap(),
            e["id"].as_str().unwrap(),
            e["heads"][0].to_string()
        ],
    )
    .unwrap();
    old.execute(
        "INSERT INTO metadata VALUES ('device_id',?1)",
        [seed.store.device_id().unwrap()],
    )
    .unwrap();
    let migrated = open(&dir);
    assert_eq!(
        migrated.store.events().unwrap(),
        seed.store.events().unwrap()
    );
    assert!(source(&migrated, &e["id"]).exists());
    assert!(old.execute("DELETE FROM events", []).is_err());
    assert!(old
        .execute("UPDATE metadata SET value='old' WHERE key='device_id'", [])
        .is_err());
    assert_eq!(migrated.store.events().unwrap().len(), 1);
}
#[test]
fn invalid_legacy_data_blocks_migration_without_publishing_a_manifest() {
    let t = tempfile::tempdir().unwrap();
    let seed = open(&t.path().join("seed"));
    let e = create(&seed, "prompt", "# legacy");
    let mut bad = e["heads"][0].clone();
    bad["data"]["extension"] = json!({"cwd":"/private/local"});
    let dir = t.path().join("legacy");
    fs::create_dir(&dir).unwrap();
    let conn = rusqlite::Connection::open(dir.join("continuo.sqlite")).unwrap();
    conn.execute_batch("CREATE TABLE events (revision TEXT PRIMARY KEY,entity_id TEXT NOT NULL,kind TEXT NOT NULL,payload TEXT NOT NULL);CREATE TABLE metadata (key TEXT PRIMARY KEY,value TEXT NOT NULL);").unwrap();
    conn.execute(
        "INSERT INTO events VALUES (?1,?2,'prompt',?3)",
        rusqlite::params![
            bad["revision"].as_str().unwrap(),
            bad["entity_id"].as_str().unwrap(),
            bad.to_string()
        ],
    )
    .unwrap();
    assert_eq!(
        Service::open(&dir, Policy::local_user())
            .err()
            .unwrap()
            .code,
        "nonportable_data"
    );
    assert!(!dir.join(".continuo/history.json").exists());
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
}
#[test]
fn immutable_history_tampering_is_detected_and_uncommitted_orphans_are_ignored() {
    let t = tempfile::tempdir().unwrap();
    let s = open(&t.path().join("vault"));
    let e = create(&s, "prompt", "# safe");
    fs::write(
        s.store
            .data_dir
            .join(".continuo/history")
            .join(format!("{}.md", uuid::Uuid::new_v4())),
        "uncommitted garbage",
    )
    .unwrap();
    s.call("document.reconcile", json!({})).unwrap();
    assert_eq!(s.store.events().unwrap().len(), 1);
    let p = s.store.data_dir.join(".continuo/history").join(format!(
        "{}.md",
        e["heads"][0]["revision"].as_str().unwrap()
    ));
    fs::write(p, "tampered").unwrap();
    assert_eq!(
        s.call("document.reconcile", json!({})).unwrap_err().code,
        "markdown_history_modified"
    );
}
#[cfg(unix)]
#[test]
fn external_symlinks_and_hardlinks_are_not_read_or_overwritten() {
    use std::os::unix::fs::symlink;
    let t = tempfile::tempdir().unwrap();
    let s = open(&t.path().join("vault"));
    let e = create(&s, "prompt", "# keep");
    let p = source(&s, &e["id"]);
    let external = t.path().join("external.md");
    fs::rename(&p, &external).unwrap();
    symlink(&external, &p).unwrap();
    assert_eq!(
        s.call("document.reconcile", json!({})).unwrap_err().code,
        "unsafe_markdown_path"
    );
    fs::remove_file(&p).unwrap();
    fs::hard_link(&external, &p).unwrap();
    assert_eq!(
        s.call("document.reconcile", json!({})).unwrap_err().code,
        "unsafe_markdown_path"
    );
    assert!(fs::read_to_string(external).unwrap().ends_with("# keep"));
}

#[test]
fn external_markdown_edits_sync_as_concurrent_heads_and_explicit_merge_keeps_both_parents() {
    use continuo_core::{crypto, sync};
    use std::process::Command;
    let t = tempfile::tempdir().unwrap();
    let remote = t.path().join("remote.git");
    assert!(Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .arg(&remote)
        .status()
        .unwrap()
        .success());
    let key = t.path().join("key");
    crypto::generate_key(&key).unwrap();
    let policy = Policy {
        sync: true,
        ..Policy::local_user()
    };
    let a = Service::open(&t.path().join("a"), policy).unwrap();
    let b = Service::open(&t.path().join("b"), policy).unwrap();
    for s in [&a, &b] {
        sync::configure(&s.store, remote.to_str().unwrap(), key.to_str().unwrap()).unwrap();
    }
    let e = create(&a, "prompt", "# base");
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    for (s, body) in [(&a, "# air branch"), (&b, "# mini branch")] {
        let p = source(s, &e["id"]);
        let text = fs::read_to_string(&p).unwrap();
        fs::write(p, text.replace("# base", body)).unwrap();
        s.call("document.reconcile", json!({})).unwrap();
    }
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    a.call("sync.run", json!({})).unwrap();
    let conflict = a.call("entity.get", json!({"id":e["id"]})).unwrap();
    assert_eq!(conflict["conflicted"], true);
    let info = a.call("document.info", json!({"id":e["id"]})).unwrap();
    assert_eq!(info["paths"].as_array().unwrap().len(), 2);
    let parents = conflict["heads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["revision"].clone())
        .collect::<Vec<_>>();
    let merged=a.call("entity.resolve",json!({"id":e["id"],"expected_heads":parents,"name":"Merged","data":{"body":"# both branches"}})).unwrap();
    assert_eq!(merged["heads"][0]["parents"].as_array().unwrap().len(), 2);
    a.call("sync.run", json!({})).unwrap();
    b.call("sync.run", json!({})).unwrap();
    assert_eq!(a.store.events().unwrap(), b.store.events().unwrap());
    assert_eq!(
        b.call("entity.get", json!({"id":e["id"]})).unwrap()["heads"][0]["data"]["body"],
        "# both branches"
    );
}
