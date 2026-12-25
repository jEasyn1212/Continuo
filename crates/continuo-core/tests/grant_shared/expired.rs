//! What the writer stored of a file a secret was released in (docs/m1-interfaces.md §12.40): it
//! goes after 30 days, however few writes followed and although one of them could still be
//! rolled back. What a hand edit is compared with stays, and so does everything else.
use super::{taken_back::solo, *};
use crate::stored;
use continuo_core::v2::writer::Writer;

const NOTES: &str = ".claude/CLAUDE.md";
const TARGET: &str = "codex/work";

impl Desk {
    /// Copies with the released value. The takeover keeps the files as the person had them, with
    /// a value of their own in two of them, for as long as it can be given back.
    fn with_value(&self) -> BTreeSet<String> {
        let paths = self.d.svc.env().paths();
        let mut with = stored::with(paths, PRIVATE);
        let batches = Writer::new(paths).receipts().unwrap().into_iter();
        let taken = batches
            .flat_map(|r| r.entries)
            .filter(|e| e.path.ends_with(CONFIG) || e.path.ends_with(ACCOUNT))
            .filter_map(|e| e.backup)
            .find(|name| with.contains(name))
            .unwrap();
        let id = taken.rsplit_once('-').unwrap().0.to_owned();
        let all = with.len();
        with.retain(|name| !name.starts_with(&id));
        assert_eq!(all - with.len(), 2, "what the takeover replaced");
        with
    }

    fn compared(&self) -> BTreeSet<String> {
        stored::compared(self.d.svc.env().paths())
    }

    fn stored(&self) -> BTreeSet<String> {
        let all = fs::read_dir(self.d.svc.env().paths().writer_state()).unwrap();
        all.map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    /// Everything so far was written `days` ago, and rounds without news look at it until one
    /// clears nothing.
    fn after(&self, days: u64) {
        stored::age(self.d.svc.env().paths(), days);
        let mut stored = BTreeSet::new();
        while stored != self.stored() {
            stored = self.stored();
            self.d.timed().unwrap();
        }
    }

    /// An apply that writes `press`'s file and not `press`: a connection without a secret that
    /// only `codex/work` has, so nobody else has to agree. Its receipt.
    fn beside(&self, args: &str) -> String {
        let read = |path: &str| -> toml_edit::DocumentMut {
            let text = fs::read_to_string(self.d.root().join(path)).unwrap();
            text.parse().unwrap()
        };
        let mut doc = read("mcp/fold.toml");
        doc.remove("env");
        doc["args"] = toml_edit::value(toml_edit::Array::from_iter([args]));
        self.d.reviewed("mcp/tally.toml", &doc.to_string());
        let mut set = read("sets/solo.toml");
        let all = set
            .entry("mcp")
            .or_insert(toml_edit::value(toml_edit::Array::new()));
        let all = all.as_array_mut().unwrap();
        if all.iter().all(|v| v.as_str() != Some("tally")) {
            all.push("tally");
            self.d.reviewed("sets/solo.toml", &set.to_string());
        }
        let done = self.ok("local.apply", json!({ "target": TARGET }));
        assert!(self.text(CONFIG).contains(args));
        done["receipt"].as_str().unwrap().to_owned()
    }

    fn listed(&self) -> Vec<String> {
        let rows = self.ok("local.receipts", json!({}));
        let rows = rows["receipts"].as_array().unwrap().iter();
        rows.map(|r| r["id"].as_str().unwrap().to_owned()).collect()
    }

    /// Refused by name, before anything is written: the backup is gone.
    fn expired(&self, receipt: &str) -> String {
        let before = self.files();
        let mut said = String::new();
        for method in ["local.rollback_preview", "local.rollback"] {
            let e = self
                .call(method, json!({ "receipt": receipt }))
                .unwrap_err();
            assert_eq!(e.code, "not_found", "{method}: {e}");
            let why = e.details.unwrap();
            assert_eq!(why["reason"], "backup_expired", "{why}");
            assert_eq!(why["receipt"], receipt, "{why}");
            said = e.message;
        }
        assert_eq!(self.files(), before);
        said
    }
}

#[test]
fn a_released_value_goes_after_a_month_and_until_it_is_taken_back() {
    let desk = solo();
    // A file no secret is in, written before and never since.
    let notes = desk.text(NOTES);
    let path = fs::read_dir(desk.d.root().join("notes")).unwrap();
    let mut path = path.map(|e| e.unwrap().path());
    let path = path
        .find(|p| {
            fs::read_to_string(p)
                .unwrap()
                .contains("Label every folder.")
        })
        .unwrap();
    let name = format!("notes/{}", path.file_name().unwrap().to_str().unwrap());
    desk.d.reviewed(&name, "Label every folder twice.\n");
    let plain = desk.ok("local.apply", json!({ "target": "claude-code-work" }));
    let plain = plain["receipt"].as_str().unwrap().to_owned();
    assert_ne!(desk.text(NOTES), notes);
    desk.d.timed().unwrap();

    // The connection comes before the release: a change of a set ends every release.
    desk.beside("--even");
    let release = desk.release(TARGET, "press")["receipt"].clone();
    let apply = desk.beside("--odd");
    let last = desk.beside("--both");
    desk.d.timed().unwrap();
    for receipt in [&last, &plain] {
        let seen = desk.call("local.rollback_preview", json!({ "receipt": receipt }));
        assert!(desk.listed().contains(receipt), "{seen:?}");
    }
    let before = desk.stored();
    let with = desk.with_value();
    assert!(with.len() > 4, "{with:?}");

    // A day short.
    desk.after(29);
    assert_eq!(desk.stored(), before);

    desk.after(30);
    let now: BTreeSet<_> = with.intersection(&desk.compared()).cloned().collect();
    assert_eq!(now.len(), 1);
    assert_eq!(desk.with_value(), now, "only what an edit is compared with");
    // Nothing without the value went with it: far fewer than fifty writes in, all of it stays.
    let gone: BTreeSet<_> = before.difference(&desk.stored()).cloned().collect();
    assert_eq!(gone, with.difference(&now).cloned().collect());

    let listed = desk.listed();
    assert!(!listed.contains(&last), "{listed:?}");
    for receipt in [&apply, &last] {
        let said = desk.expired(receipt);
        for word in [
            "备份已经到期，不能逐字节退回",
            "30 天",
            "secret.revoke",
            "local.apply",
        ] {
            assert!(said.contains(word), "{word}: {said}");
        }
    }
    // The value is still in use, and an edit of the file still told from it.
    assert!(desk.has("press").contains(TARGET));
    for target in CODEX {
        desk.ok("local.apply", json!({ "target": target }));
    }
    let status = desk.ok("local.status", json!({}));
    let rows = status["targets"].as_array().unwrap().iter();
    let rows = rows.filter(|r| CODEX.contains(&r["target"].as_str().unwrap()));
    for region in rows.flat_map(|r| r["regions"].as_array().unwrap()) {
        assert_eq!(region["status"], "clean", "{region:#}");
    }
    // The other file goes back byte for byte.
    assert!(listed.contains(&plain));
    desk.ok("local.rollback", json!({ "receipt": plain }));
    assert_eq!(desk.text(NOTES), notes);

    // What it was before the release has no value in it. The file was written since, so that
    // is refused for the file, not for the backup.
    let e = desk
        .call("local.rollback", json!({ "receipt": release }))
        .unwrap_err();
    assert_eq!(e.code, "external_change", "{e}");

    // Taken back: the write that did it replaced the value, those after it nothing of the kind.
    let revoke = json!({"target": TARGET, "id": desk.press});
    let done = desk.ok("secret.revoke", revoke);
    let notice = done["notice"].as_str().unwrap();
    assert!(notice.contains("满 30 天清掉"), "{notice}");
    let plain = desk.beside("--even");
    let was = desk.text(CONFIG).replace("--even", "--both");
    assert!(!desk.with_value().is_empty());
    let before = desk.stored();
    desk.after(400);
    assert_eq!(desk.with_value(), BTreeSet::new());
    let gone: BTreeSet<_> = before.difference(&desk.stored()).cloned().collect();
    let revoked = Writer::new(desk.d.svc.env().paths())
        .receipt(done["receipt"].as_str().unwrap())
        .unwrap()
        .unwrap();
    let mut entries = revoked.entries.iter();
    let entry = entries.find(|e| e.path.ends_with(CONFIG)).unwrap();
    assert!(gone.contains(entry.backup.as_ref().unwrap()), "{gone:?}");
    assert!(gone.iter().all(|name| !name.contains(&plain)), "{gone:?}");
    desk.ok("local.rollback", json!({ "receipt": plain }));
    assert_eq!(desk.text(CONFIG), was);
}

/// Somebody gave the connection another name, and the library's was put back beside it: no
/// record says where the value is, so no copy of this file since the release is older than a
/// month. Nor is one once the connection left the library.
#[test]
fn a_value_that_may_be_somewhere_else_in_the_file_counts_as_there() {
    let desk = solo();
    desk.release(TARGET, "press");
    let path = desk.d.home.join(CONFIG);
    let mine = desk
        .text(CONFIG)
        .replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(&path, &mine).unwrap();
    desk.ok(
        "local.reclaim",
        json!({"target": TARGET, "path": path, "locator": "/mcp_servers/press",
            "action": "restore"}),
    );
    let text = desk.text(CONFIG);
    assert!(text.contains("mcp_servers.press") && text.contains(PRIVATE));
    desk.beside("--odd");
    desk.beside("--both");
    // And the other way: the connection goes, what was under another name stays.
    let kept = |desk: &Desk| {
        let known: BTreeSet<_> = desk.with_value().into_iter().collect();
        desk.after(30);
        let left = desk.with_value();
        assert!(left.len() < known.len(), "{left:?}");
        let receipts = Writer::new(desk.d.svc.env().paths()).receipts().unwrap();
        let entries = receipts.iter().flat_map(|r| &r.entries);
        let backups: BTreeSet<_> = entries.filter_map(|e| e.backup.clone()).collect();
        assert!(left.is_disjoint(&backups), "{left:?}");
        left.difference(&desk.compared()).count()
    };
    // The newest copy, and the one that says which value to look for.
    assert_eq!(kept(&desk), 1);
    desk.d.reviewed("sets/solo.toml", "title = \"Solo\"\n");
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.beside("--odd");
    assert!(desk.text(CONFIG).contains(PRIVATE));
    assert!(kept(&desk) <= 1);
}
