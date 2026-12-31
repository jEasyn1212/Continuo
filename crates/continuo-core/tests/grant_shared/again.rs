//! Releases that do not count any more are released again together: one confirmation, one
//! verification of the owner, a transaction for each place.
use super::{known::renew, new_value::Kept, taken_back::*, *};
use continuo_core::v2::{
    contract::{Changeset, FileChange, NodeState},
    writer::Writer,
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

const NEW: &str = "again-made-up-value";
const NEWER: &str = "again-another-value";
/// What is released: two places of the file Codex has, one of Claude Code. Written in this order.
const THREE: [(&str, &str); 3] = [
    ("claude-code-work", "press"),
    ("codex", "fold"),
    ("codex", "press"),
];

fn three() -> Desk {
    let desk = Desk::new();
    for (target, entry) in THREE {
        desk.release(target, entry);
    }
    assert_eq!(lists(&desk), (vec![], vec![]));
    desk
}

/// `again` and `alone`.
fn lists(desk: &Desk) -> (Vec<Value>, Vec<Value>) {
    let list = desk.ok("secret.list", json!({}));
    let rows = |name: &str| list[name].as_array().unwrap().clone();
    (rows("again"), rows("alone"))
}

fn names(rows: &[Value]) -> Vec<(&str, &str)> {
    rows.iter()
        .map(|r| (r["target"].as_str().unwrap(), r["entry"].as_str().unwrap()))
        .collect()
}

/// Which ones are on their own, and why.
fn alone(rows: &[Value]) -> Vec<(String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let all = rows
        .iter()
        .inspect(|r| assert!(!text(&r["message"]).is_empty()));
    all.map(|r| (text(&r["target"]), text(&r["entry"]), text(&r["reason"])))
        .collect()
}

/// One of [`THREE`], as [`alone`] has it.
fn is(n: usize, reason: &str) -> (String, String, String) {
    let (target, entry) = THREE[n];
    (target.to_owned(), entry.to_owned(), reason.to_owned())
}

/// The device list is another one from now on, and every secret is encrypted again.
fn new_list(desk: &Desk) {
    desk.ok("recovery.create", json!({}));
    desk.d.timed().unwrap();
    desk.asked();
}

fn again(desk: &Desk, params: Value) -> (Vec<Value>, String) {
    desk.asked();
    let done = desk.ok("secret.grant_again", params);
    let mut asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let shown = asked.pop().unwrap().summary.join("\n");
    (done["results"].as_array().unwrap().clone(), shown)
}

fn granted(results: &[Value]) {
    for row in results {
        assert_eq!(row["status"], "已放行", "{row}");
        assert_eq!(row["message"], Value::Null, "{row}");
    }
}

/// Another passphrase, one more device, one less: every release of the machine lapses with it.
/// They come back with one confirmation, and nothing that was never released comes with them.
#[test]
fn a_new_device_list_is_confirmed_once_for_all_of_them() {
    let desk = three();
    let files = desk.files();
    let before = desk.uses();
    new_list(&desk);
    let (rows, alone) = lists(&desk);
    assert_eq!(names(&rows), THREE);
    assert_eq!(alone, [] as [Value; 0]);
    for row in &rows {
        assert_eq!(row["because"], json!(["device_list"]), "{row}");
        // It was encrypted again, and is the one in the file.
        assert_eq!(row["new_value"], false, "{row}");
        says(row["message"].as_str().unwrap(), &["能打开密钥的电脑变了"]);
        let entry = row["entry"].as_str().unwrap();
        assert_eq!(row["ids"], json!([desk.secret(entry)]));
    }
    assert_eq!(rows[1]["with"], json!(CODEX[1..]));
    assert_eq!(row(&desk, "codex/work", "press").0, "lapsed");

    desk.d.deny("secret.grant_again", json!({}));
    assert_eq!(desk.files(), files);
    desk.asked();
    let done = grades::check("secret.grant_again", || {
        desk.ok("secret.grant_again", json!({}))
    });
    let results = done["results"].as_array().unwrap();
    assert_eq!(names(results), THREE);
    granted(results);
    assert_eq!(results[1]["targets"], json!(CODEX));
    let asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let lines = &asked[0].summary;
    assert_eq!(lines.len(), 1 + THREE.len(), "{lines:#?}");
    for ((target, entry), line) in THREE.iter().zip(&lines[1..]) {
        let secret = format!("密钥「{}」", desk.secret(entry));
        let connection = format!("连接「{entry}」");
        says(
            line,
            &[&secret, &connection, target, "能打开密钥的电脑变了"],
        );
    }
    says(&lines[2], &["codex/work", CONFIG, "bin/fold"]);
    says(&lines[3], &["https://press.paper.invalid/mcp"]);
    let all = lines.join("\n");
    assert!(!all.contains("新值") && !all.contains("hermes"), "{all}");
    assert_eq!(desk.files(), files);
    assert_eq!(desk.uses(), before);
    assert_eq!(lists(&desk), (vec![], vec![]));
    desk.settled(&["codex", "claude-code-work"]);
    let e = desk.call("secret.grant_again", json!({})).unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    says(&e.message, &["都还有效"]);

    // The person takes some of them only.
    new_list(&desk);
    let one = json!({"items": [{"target": "codex/work", "entry": "press"}]});
    let (results, shown) = again(&desk, one);
    assert_eq!(names(&results), [("codex", "press")]);
    granted(&results);
    assert!(
        !shown.contains("fold") && !shown.contains("claude"),
        "{shown}"
    );
    assert_eq!(names(&lists(&desk).0), THREE[..2]);
    // One of them counts by now: nothing of what was asked for is written.
    let items = json!({"items": [
        {"target": "codex", "entry": "fold"}, {"target": "codex", "entry": "press"}]});
    let e = desk.call("secret.grant_again", items).unwrap_err();
    says(&e.message, &["codex", "「press」", "许可还有效"]);
    let details = e.details.unwrap();
    assert_eq!(details["reason"], "not_lapsed");
    assert_eq!(details["target"], "codex");
    assert_eq!(names(&lists(&desk).0), THREE[..2]);
}

/// How many files the write that dies still gets in place.
static LEFT: AtomicUsize = AtomicUsize::new(0);

/// A new value is told apart from one that was only encrypted again. Two places of one file:
/// what was just written for the first is no reason to stop the second. When the machine goes
/// down in between, each place has its value on record or is still to be released.
#[test]
fn new_values_are_named_and_written_place_by_place() {
    let desk = three();
    let untouched = others(&desk.text(CONFIG));
    renew(&desk, "press", NEW);
    let (rows, alone) = lists(&desk);
    assert_eq!((names(&rows), alone), (vec![THREE[0], THREE[2]], vec![]));
    for row in &rows {
        assert_eq!(row["because"], json!(["secret"]), "{row}");
        assert_eq!(row["new_value"], true, "{row}");
    }
    renew(&desk, "fold", PRIVATE);
    let new: Vec<_> = lists(&desk)
        .0
        .iter()
        .map(|r| r["new_value"].clone())
        .collect();
    assert_eq!(new, [true, false, true]);
    let start = Kept::of(&desk);
    let (results, shown) = again(&desk, json!({}));
    assert_eq!(names(&results), THREE);
    granted(&results);
    let new: Vec<&str> = shown.lines().filter(|l| l.contains("新值")).collect();
    assert_eq!(new.len(), 2, "{shown}");
    for line in new {
        says(line, &["【新值】密钥", "「press」", &desk.press]);
    }
    assert_eq!(shown.lines().count(), 1 + THREE.len(), "{shown}");
    assert!(!shown.contains(NEW), "{shown}");
    let files = [ACCOUNT, CONFIG].map(|p| desk.text(p));
    assert_eq!(files.each_ref().map(|t| t.matches(NEW).count()), [1, 1]);
    assert_eq!(files.each_ref().map(|t| t.matches(PRIVATE).count()), [0, 1]);

    // Both of one file, and the machine goes down while the second is written.
    start.back(&desk);
    renew(&desk, "fold", NEWER);
    let start = Kept::of(&desk);
    let (results, _) = again(&desk, json!({}));
    granted(&results);
    let config = desk.text(CONFIG);
    assert!(config.contains(NEW) && config.contains(NEWER), "{config}");
    assert!(!config.contains(PRIVATE));
    assert_eq!(others(&config), untouched);
    assert_eq!(lists(&desk), (vec![], vec![]));

    let env = || desk.d.svc.env();
    let writer = Writer::new(env().paths());
    let receipts = writer.receipts().unwrap();
    let writes: Vec<Vec<_>> = results
        .iter()
        .map(|row| {
            let id = row["receipt"].as_str().unwrap();
            let receipt = receipts.iter().find(|r| r.id == id).unwrap();
            assert_eq!(receipt.entries.len(), 3);
            let entries = receipt.entries.iter();
            let write = entries.map(|e| {
                let after = writer.baseline(id, &e.path).unwrap();
                (e.path.clone(), after, e.fragments.clone())
            });
            write.collect()
        })
        .collect();
    let put = |write: &[(PathBuf, Option<NodeState>, Vec<_>)], writer: Writer| {
        let changes = write.iter().map(|(path, after, fragments)| {
            let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
            FileChange {
                path: path.clone(),
                before: Some(NodeState::file_mode(fs::read(path).unwrap(), mode)),
                after: after.clone(),
                fragments: fragments.clone(),
            }
        });
        let changes = Changeset {
            changes: changes.collect(),
            ..Changeset::default()
        };
        let lock = env().lock().unwrap();
        writer.apply(&lock, &changes).unwrap();
    };
    for n in 0..3 {
        start.back(&desk);
        put(&writes[0], writer.clone());
        put(&writes[1], writer.clone());
        LEFT.store(n, Ordering::SeqCst);
        let dies = writer.clone().with_fault(|phase, step| {
            let falls = (phase, step) == ("node", "dirsync")
                && LEFT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    == Err(0);
            assert!(!falls, "the machine goes down here");
            false
        });
        let died = catch_unwind(AssertUnwindSafe(|| put(&writes[2], dies)));
        assert!(died.is_err());
        assert_eq!(lists(&desk), (vec![], vec![]));
        assert_eq!(row(&desk, "codex", "fold").0, "unknown");
        desk.d.timed().unwrap();
        assert_eq!(row(&desk, "codex", "fold").0, "granted");
        let done = n == 2;
        assert_eq!(desk.text(CONFIG).contains(NEW), done);
        let state = ["lapsed", "granted"][usize::from(done)];
        assert_eq!(row(&desk, "codex", "press").0, state);
        let left: &[_] = if done { &[] } else { &THREE[2..] };
        assert_eq!(names(&lists(&desk).0), left);
    }
}

/// What the person confirmed is written, or nothing is.
#[test]
fn anything_that_changes_meanwhile_stops_all_of_them() {
    let desk = three();
    new_list(&desk);
    let home = desk.d.home.clone();
    let files = desk.files();
    let package = ".local/lib/node_modules/@openai/codex/package.json";
    for (path, more) in [
        (CONFIG, "# theirs\n"),
        ("bin/fold", "true\n"),
        (package, ""),
    ] {
        let path = home.join(path);
        let was = fs::read(&path).unwrap();
        let text = String::from_utf8(was.clone()).unwrap();
        let text = match more.is_empty() {
            true => text.replace("0.177.4", "0.178.0"),
            false => text + more,
        };
        let (at, now) = (path.clone(), text.clone());
        let person = Person {
            meanwhile: Some(Arc::new(move || fs::write(&at, &now).unwrap())),
            ..Person::default()
        };
        let e = desk.by(&person, "secret.grant_again", json!({}));
        let e = e.unwrap_err();
        assert_eq!(e.code, "confirmation_stale", "{}: {e}", path.display());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        fs::write(&path, was).unwrap();
        assert_eq!(desk.files(), files);
        assert_eq!(names(&lists(&desk).0), THREE);
    }
    granted(&again(&desk, json!({})).0);
}

/// One file cannot be written, or somebody writes it while the batch is under way: that place
/// waits and says so, the others go on.
#[test]
fn a_place_that_cannot_be_written_stops_alone() {
    let desk = three();
    renew(&desk, "press", NEW);
    renew(&desk, "fold", NEWER);
    let flag = |flag: &str| {
        let mut run = std::process::Command::new("/usr/bin/chflags");
        let done = run.arg(flag).arg(desk.d.home.join(ACCOUNT)).status();
        assert!(done.unwrap().success());
    };
    let start = Kept::of(&desk);
    if cfg!(target_os = "macos") {
        let account = desk.text(ACCOUNT);
        flag("uchg");
        let (results, _) = again(&desk, json!({}));
        flag("nouchg");
        assert_eq!(names(&results), THREE);
        assert_eq!(results[0]["status"], "待配置", "{}", results[0]);
        let said = results[0]["message"].as_str().unwrap();
        says(said, &["「press」", ACCOUNT, "没有动"]);
        granted(&results[1..]);
        assert_eq!(desk.text(ACCOUNT), account);
        assert!(!desk.text(CONFIG).contains(PRIVATE));
        assert_eq!(names(&lists(&desk).0), THREE[..1]);
        granted(&again(&desk, json!({})).0);
        assert!(desk.text(ACCOUNT).contains(NEW));
        start.back(&desk);
    }

    // Two places of `config.toml`: after the first of them somebody else writes there.
    let paths = desk.d.svc.env().paths().clone();
    let count = |writer: &Writer| writer.receipts().map_or(0, |all| all.len());
    let seen = count(&Writer::new(&paths));
    let config = desk.d.home.join(CONFIG);
    let other = std::thread::spawn(move || {
        let writer = Writer::new(&paths);
        let until = Instant::now() + Duration::from_secs(300);
        while count(&writer) < seen + 2 && Instant::now() < until {
            std::thread::yield_now();
        }
        let text = fs::read_to_string(&config).unwrap();
        fs::write(&config, format!("{text}# theirs\n")).unwrap();
    });
    let (results, _) = again(&desk, json!({}));
    other.join().unwrap();
    granted(&results[..2]);
    assert_eq!(results[2]["status"], "待配置", "{}", results[2]);
    let said = results[2]["message"].as_str().unwrap();
    says(said, &["「press」", CONFIG, "没有动", "刚刚被改过"]);
    let text = desk.text(CONFIG);
    assert!(text.ends_with("# theirs\n"), "{text}");
    assert_eq!(text.matches(NEWER).count(), 1, "{text}");
    assert_eq!(text.matches(PRIVATE).count(), 1, "{text}");
    assert_eq!(names(&lists(&desk).0), THREE[2..]);
    granted(&again(&desk, json!({})).0);
    let text = desk.text(CONFIG);
    assert!(text.ends_with("# theirs\n") && !text.contains(PRIVATE));
}

/// Everything that changed is told for each of them, as long as the connection is what it was.
#[test]
fn each_of_them_says_why_it_does_not_count() {
    let desk = three();
    let because = || -> Vec<Value> {
        let (rows, alone) = lists(&desk);
        assert_eq!((names(&rows), alone), (THREE.to_vec(), vec![]));
        // No ciphertext is another one: neither is a value.
        assert!(rows.iter().all(|r| r["new_value"] == false), "{rows:?}");
        rows.iter().map(|r| r["because"].clone()).collect()
    };
    let config = desk.d.home.join(CONFIG);
    // Out of the set and in again, before anything looked.
    let common = "sets/common.toml";
    let set = fs::read_to_string(desk.d.root().join(common)).unwrap();
    let mut out: toml_edit::DocumentMut = set.parse().unwrap();
    out["mcp"] = toml_edit::value(toml_edit::Array::new());
    desk.d.reviewed(common, &out.to_string());
    desk.d.reviewed(common, &set);
    desk.d.timed().unwrap();
    assert_eq!(because(), vec![json!(["library"]); 3]);
    desk.layout(|text| format!("{text}\n[vars]\ndesk = \"x\"\n"));
    assert_eq!(because(), vec![json!(["layout", "library"]); 3]);
    let package = ".local/lib/node_modules/@anthropic-ai/claude-code/package.json";
    let newer = r#"{"name":"@anthropic-ai/claude-code","version":"2.1.144"}"#;
    desk.d.put(package, newer, 0o644);
    fs::set_permissions(&config, fs::Permissions::from_mode(0o644)).unwrap();
    let claude = json!(["layout", "agent_version", "library"]);
    let codex = json!(["layout", "library", "permissions"]);
    assert_eq!(because(), [claude, codex.clone(), codex]);
    let (results, shown) = again(&desk, json!({}));
    granted(&results);
    says(
        &shown,
        &[
            "这台电脑用的那套配置变了",
            "agent 版本变了",
            "0644 收紧到 0600",
            "这条连接没变",
        ],
    );
    let mode = fs::metadata(&config).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(lists(&desk), (vec![], vec![]));
}

/// Another program, another address, a value by hand, a record that says nothing: each of them
/// is looked at alone, and the person is told why.
#[test]
fn what_is_not_the_same_any_more_is_released_alone() {
    let desk = three();
    new_list(&desk);
    let start = Kept::of(&desk);

    // Another program, and the new value by hand in another file.
    renew(&desk, "press", NEW);
    desk.d.put("bin/fold", "#!/bin/sh\ntrue\n", 0o700);
    let by_hand = desk.text(ACCOUNT).replace(PRIVATE, NEW);
    fs::write(desk.d.home.join(ACCOUNT), &by_hand).unwrap();
    let (rows, rest) = lists(&desk);
    assert_eq!(names(&rows), THREE[2..]);
    assert_eq!(alone(&rest), [is(0, "by_hand"), is(1, "program")]);
    let (results, shown) = again(&desk, json!({}));
    assert_eq!(names(&results), THREE[2..]);
    granted(&results);
    let left: Vec<&str> = shown
        .lines()
        .filter(|l| l.contains("这次不包括它"))
        .collect();
    assert_eq!(left.len(), 2, "{shown}");
    says(
        left[0],
        &[
            "「press」",
            "claude-code-work",
            "手写的新值",
            "secret.grant",
        ],
    );
    says(left[1], &["「fold」", "codex/work", "程序"]);
    assert_eq!(desk.text(ACCOUNT), by_hand);
    let e = desk.call("secret.grant_again", json!({})).unwrap_err();
    says(&e.message, &["请逐条允许用密钥", "手写的新值"]);
    let details = e.details.unwrap();
    assert_eq!(details["reason"], "none_together");
    assert_eq!(alone(details["alone"].as_array().unwrap()), alone(&rest));
    desk.release("claude-code-work", "press");
    desk.release("codex", "fold");

    // Another address: it was never released to that one.
    start.back(&desk);
    let mcp = fs::read_to_string(desk.d.root().join("mcp/press.toml")).unwrap();
    let moved = mcp.replace("press.paper.invalid", "other.paper.invalid");
    assert_ne!(mcp, moved);
    desk.d.reviewed("mcp/press.toml", &moved);
    desk.d.timed().unwrap();
    desk.accept_all();
    let (rows, _) = lists(&desk);
    assert_eq!(names(&rows), THREE[1..2]);

    // Nobody can open the secrets here: a new value could not be told.
    start.back(&desk);
    let key = desk.d.home.join(".config/continuo/keys/device.key");
    fs::remove_file(&key).unwrap();
    let files = desk.files();
    let e = desk.call("secret.grant_again", json!({})).unwrap_err();
    says(&e.message, &["解不开", "secret.grant"]);
    assert_eq!(desk.files(), files);

    // The record is lost: the first time each of them is on its own.
    start.back(&desk);
    fs::remove_file(desk.d.svc.env().paths().config_dir().join("grants.json")).unwrap();
    let (rows, rest) = lists(&desk);
    assert_eq!(rows, [] as [Value; 0]);
    let none = [0, 1, 2].map(|n| is(n, "no_record"));
    assert_eq!(alone(&rest), none);
    desk.release("codex", "press");
    new_list(&desk);
    let (rows, rest) = lists(&desk);
    assert_eq!(names(&rows), THREE[2..]);
    assert_eq!(alone(&rest), none[..2]);
}

/// Versions before this one bound a release to every change below `sets/`. What they recorded
/// reads as never released: each place is released on its own once more, and nothing else stops.
#[test]
fn what_an_earlier_version_recorded_is_released_once_more() {
    let desk = three();
    let env = desk.d.svc.env();
    let path = env.paths().config_dir().join("grants.json");
    let now = fs::read(&path).unwrap();
    let mut records: Value = serde_json::from_slice(&now).unwrap();
    for record in records.as_object_mut().unwrap().values_mut() {
        // They wrote the digest of the layout alone for each landing, and no `was`.
        let was = record.as_object_mut().unwrap().remove("was").unwrap();
        assert_ne!(record["readers"], was["layouts"]);
        record["readers"] = was["layouts"].clone();
    }
    let node = |bytes| Some(NodeState::file_mode(bytes, 0o600));
    let change = FileChange {
        path: path.clone(),
        before: node(now),
        after: node(serde_json::to_vec(&records).unwrap()),
        fragments: vec![],
    };
    let changes = Changeset {
        changes: vec![change],
        ..Default::default()
    };
    let lock = env.lock().unwrap();
    Writer::new(env.paths()).apply(&lock, &changes).unwrap();
    drop(lock);

    let files = desk.files();
    let none = [0, 1, 2].map(|n| is(n, "no_record"));
    let not_released = || {
        let (rows, rest) = lists(&desk);
        assert_eq!(rows, [] as [Value; 0]);
        assert_eq!(alone(&rest), none);
        for entry in ["press", "fold"] {
            assert_eq!(desk.has(entry), all(&[]), "{entry}");
        }
        assert_eq!(desk.files(), files);
    };
    not_released();
    let e = desk.call("secret.grant_again", json!({})).unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "none_together");
    // Neither an edit nor a round is held up, and neither brings one back.
    let note = json!({"kind": "note", "id": "scissors", "content": "Put them away.\n"});
    desk.ok("library.write", note);
    for _ in 0..2 {
        desk.d.timed().unwrap();
        not_released();
    }

    desk.asked();
    for (target, entry) in THREE {
        desk.release(target, entry);
    }
    assert_eq!(desk.asked().len(), 3);
    assert_eq!(lists(&desk), (vec![], vec![]));
    assert_eq!(desk.files(), files);
    // From here on they are like any other.
    new_list(&desk);
    let (rows, rest) = lists(&desk);
    assert_eq!((names(&rows), rest), (THREE.to_vec(), vec![]));
}
