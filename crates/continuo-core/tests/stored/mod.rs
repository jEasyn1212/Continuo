//! What the writer has stored, as if time had passed and more had been written.
use continuo_core::v2::{
    contract::{digest_json, LocalPaths, Receipt, ReceiptEntry},
    writer::Writer,
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, SystemTime},
};

/// The records of `count` more applies, to an agent file no landing owns. The caller sees to it
/// that nothing else writes meanwhile.
#[allow(dead_code)] // Not every test program needs it.
pub fn applies(paths: &LocalPaths, home: &Path, count: usize) {
    let dir = paths.writer_state();
    let next = Writer::new(paths).receipts().unwrap().len() + 1;
    for seq in next..next + count {
        let id = uuid::Uuid::new_v4().to_string();
        let digest = |n: usize| Some(format!("{n:064x}"));
        let data = Receipt {
            changeset: format!("{seq:064x}"),
            writes: 1,
            entries: vec![ReceiptEntry {
                path: home.join(".filler"),
                before: digest(seq - 1),
                after: digest(seq),
                backup: None,
                baseline: None,
                written: true,
                before_mode: None,
                after_mode: None,
                fragments: vec![],
            }],
            reverts: None,
            tightens: false,
            id: id.clone(),
        };
        let record = json!({"digest": digest_json(&data).unwrap(), "data": data});
        let file = dir.join(format!("receipt-{seq:020}-{id}.json"));
        fs::write(&file, record.to_string()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// Everything stored so far was stored `days` ago.
pub fn age(paths: &LocalPaths, days: u64) {
    let then = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
    for entry in fs::read_dir(paths.writer_state()).unwrap() {
        let file = fs::File::open(entry.unwrap().path()).unwrap();
        file.set_modified(then).unwrap();
    }
}
