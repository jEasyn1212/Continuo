//! What the writer has stored, as if time had passed and more had been written.
use continuo_core::v2::{
    contract::{digest_json, LocalPaths, Receipt, ReceiptEntry},
    writer::Writer,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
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
            rebuilt: None,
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

/// Stored copies of files that hold `text`.
#[allow(dead_code)]
pub fn with(paths: &LocalPaths, text: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(paths.writer_state()).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name.starts_with("backup-") || name.starts_with("baseline-") {
            let record: Value = serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
            if let Some(id) = record["data"]["text"].as_str() {
                let bytes = fs::read(paths.state().join("texts").join(id)).unwrap();
                if String::from_utf8_lossy(&bytes).contains(text) {
                    names.insert(name);
                }
            }
        }
    }
    names
}

/// What each file is compared with now: the newest copy of what was left there.
#[allow(dead_code)]
pub fn compared(paths: &LocalPaths) -> BTreeSet<String> {
    let mut newest = std::collections::BTreeMap::new();
    let receipts = Writer::new(paths).receipts().unwrap();
    for e in receipts.into_iter().flat_map(|r| r.entries) {
        newest.insert(e.path, e.baseline);
    }
    newest.into_values().flatten().collect()
}

/// Every regular file, including orphaned texts and journals. Skip native links.
#[allow(dead_code)]
pub fn containing(paths: &LocalPaths, text: &str) -> BTreeSet<std::path::PathBuf> {
    // Look for base64 too, at each possible alignment.
    use base64::Engine;
    let mut all: Vec<Vec<u8>> = vec![text.into()];
    for n in 0..3 {
        let coded =
            base64::engine::general_purpose::STANDARD.encode(format!("{}{text}", "x".repeat(n)));
        let start = if n == 0 { 0 } else { 4 };
        if coded.len() > start + 4 {
            all.push(coded[start..coded.len() - 4].into());
        }
    }
    fn visit(dir: &Path, text: &[Vec<u8>], out: &mut BTreeSet<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let ty = entry.file_type().unwrap();
            if ty.is_dir() {
                visit(&entry.path(), text, out);
            } else if ty.is_file()
                && fs::read(entry.path())
                    .map(|b| {
                        text.iter()
                            .any(|t| b.windows(t.len()).any(|w| w == t.as_slice()))
                    })
                    .unwrap()
            {
                out.insert(entry.path());
            }
        }
    }
    let mut found = BTreeSet::new();
    visit(paths.config_dir(), &all, &mut found);
    found
}
