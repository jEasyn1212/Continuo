//! What becomes of a value that stands in a file: who may read it there, when it is taken out
//! again, and what is said about it.
use super::*;

const FOUR: [&str; 4] = ["codex", "codex/personal", "codex/spare", "codex/work"];

fn edit(text: &str, change: impl Fn(&mut toml_edit::DocumentMut)) -> String {
    let mut doc = text.parse().unwrap();
    change(&mut doc);
    doc.to_string()
}

/// `press` is for `codex/work` alone; its file is read by every Codex profile.
pub(super) fn solo() -> Desk {
    solo_on(Desk::new())
}

pub(super) fn solo_on(desk: Desk) -> Desk {
    alone_on(desk, |targets| {
        let mut all = targets.iter_mut();
        let codex = all.find(|t| t["id"].as_str() == Some("codex")).unwrap();
        let profiles = codex["native_profiles"].as_table_like_mut().unwrap();
        profiles.insert("work", toml_edit::value("solo"));
    })
}

/// `press` is for those alone who are given the set `solo`.
pub(super) fn alone(give: impl Fn(&mut toml_edit::ArrayOfTables)) -> Desk {
    alone_on(Desk::new(), give)
}

fn alone_on(desk: Desk, give: impl Fn(&mut toml_edit::ArrayOfTables)) -> Desk {
    let common = fs::read_to_string(desk.d.root().join("sets/common.toml")).unwrap();
    let common = edit(&common, |doc| {
        let all = doc["mcp"].as_array_mut().unwrap();
        all.retain(|v| v.as_str() != Some("press"));
    });
    desk.d.reviewed("sets/common.toml", &common);
    let set = "title = \"Solo\"\nmcp = [\"press\"]\n";
    desk.d.reviewed("sets/solo.toml", set);
    desk.layout(|text| {
        edit(text, |doc| {
            give(doc["targets"].as_array_of_tables_mut().unwrap());
        })
    });
    desk.accept_all();
    desk
}

/// The status and the other readers of `press` for `codex/work`.
fn press(desk: &Desk) -> (String, Vec<String>) {
    let list = desk.ok("secret.list", json!({}));
    let rows = list["uses"].as_array().unwrap().iter();
    let mut found = rows.filter(|u| u["entry"] == "press" && u["target"] == "codex/work");
    let row = found.next().unwrap();
    let with = serde_json::from_value(row["with"].clone()).unwrap();
    (row["status"].as_str().unwrap().to_owned(), with)
}

fn status(desk: &Desk, target: &str, entry: &str) -> String {
    row(desk, target, entry).0
}

/// One landing's use of `entry`: its status and what is said about it.
pub(super) fn row(desk: &Desk, target: &str, entry: &str) -> (String, String) {
    let list = desk.ok("secret.list", json!({}));
    let mut rows = list["uses"].as_array().unwrap().iter();
    let row = rows.find(|u| u["target"] == target && u["entry"] == entry);
    let row = row.unwrap_or_else(|| panic!("{target} {entry}: {list:#}"));
    let steps = row["manual_steps"].as_array().unwrap().iter();
    let steps: Vec<_> = steps.map(|s| s.as_str().unwrap()).collect();
    (row["status"].as_str().unwrap().to_owned(), steps.join("\n"))
}

/// What `local.status` leaves to the person for `target`.
pub(super) fn steps(desk: &Desk, target: &str) -> String {
    let status = desk.ok("local.status", json!({}));
    let mut rows = status["targets"].as_array().unwrap().iter();
    let row = rows.find(|r| r["target"] == target).unwrap();
    row["manual_steps"].to_string()
}

pub(super) fn says(text: &str, words: &[&str]) {
    for word in words {
        assert!(text.contains(word), "{word}: {text}");
    }
}

const TAKEN: [&str; 5] = [
    "连接「press」",
    "codex/spare 也要读它",
    "密钥先收回",
    "给配置 codex/work 的连接「press」再允许一次",
    "config.toml",
];

/// `spare` is here now, does not have the connection, and nobody said it may read the value.
fn waits(desk: &Desk) {
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    let with = ["codex", "codex/personal", "codex/spare"].map(str::to_owned);
    assert_eq!(press(desk), ("pending".to_owned(), with.to_vec()));
    desk.settled(&FOUR);
    let done = desk.release("codex/work", "press");
    assert_eq!(done["targets"], json!(["codex/work"]));
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    let others = "同样读得到密钥：codex、codex/personal、codex/spare";
    says(&asked, &["这几份配置没有这个连接", others]);
    assert!(!asked.contains("允许后都能用"), "{asked}");
    assert_eq!(press(desk), ("granted".to_owned(), with.to_vec()));
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 1);
    desk.settled(&FOUR);
    assert_eq!(press(desk).0, "granted");
}

fn released() -> Desk {
    let desk = solo();
    let done = desk.release("codex/work", "press");
    assert_eq!(done["targets"], json!(["codex/work"]));
    desk.settled(&CODEX);
    let with = ["codex", "codex/personal"].map(str::to_owned);
    assert_eq!(press(&desk), ("granted".to_owned(), with.to_vec()));
    desk.spare();
    assert_eq!(press(&desk), ("granted".to_owned(), with.to_vec()));
    desk.asked();
    desk
}

#[test]
fn a_reader_without_the_connection_waits_when_it_is_applied() {
    let desk = released();
    let spare = json!({"target": "codex/spare"});
    let plan = desk.ok("local.plan", spare.clone());
    says(&plan["manual_steps"].to_string(), &TAKEN);
    desk.ok("local.apply", spare);
    says(&desk.asked().pop().unwrap().summary.join("\n"), &TAKEN);
    waits(&desk);
}

#[test]
fn a_reader_without_the_connection_waits_when_everything_is_taken_over_again() {
    let desk = released();
    let again = desk.ok("local.takeover_preview", json!({}));
    says(&again["manual_steps"].to_string(), &TAKEN);
    desk.ok("local.takeover", json!({"plan": again["plan"]}));
    waits(&desk);
}

/// Here when it was released, `spare` was confirmed with the others. Leaving, it asks for
/// nothing; what it was confirmed to read is forgotten by then.
#[test]
fn a_reader_without_the_connection_that_leaves_is_new_when_it_returns() {
    let desk = solo();
    desk.spare();
    desk.ok("local.apply", json!({"target": "codex/spare"}));
    let done = desk.release("codex/work", "press");
    assert_eq!(done["targets"], json!(["codex/work"]));
    let config = desk.text(CONFIG);
    desk.layout(|text| profile(text, "spare", false));
    desk.accept_all();
    let with = ["codex", "codex/personal"].map(str::to_owned);
    assert_eq!(press(&desk), ("granted".to_owned(), with.to_vec()));
    assert_eq!(desk.text(CONFIG), config);
    desk.settled(&CODEX);
    desk.layout(|text| profile(text, "spare", true));
    assert_eq!(desk.text(CONFIG), config);
    desk.asked();
    desk.ok("local.apply", json!({"target": "codex/spare"}));
    let asked = desk.asked();
    let all: Vec<_> = asked.iter().flat_map(|a| a.summary.clone()).collect();
    says(&all.join("\n"), &TAKEN);
    waits(&desk);
}

/// Until somebody applies `spare` it is left alone: there is nothing to accept, and neither a
/// round nor an apply of another landing takes the value back for it.
#[test]
fn a_reader_without_the_connection_is_none_before_it_is_applied() {
    let desk = released();
    assert_eq!(desk.ok("sync.held", json!({}))["held"], json!([]));
    let config = desk.text(CONFIG);
    desk.settled(&CODEX);
    assert_eq!(desk.text(CONFIG), config);
    assert_eq!(press(&desk).0, "granted");
    let status = desk.ok("local.status", json!({}));
    let mut rows = status["targets"].as_array().unwrap().iter();
    let spare = rows.find(|r| r["target"] == "codex/spare").unwrap();
    assert_eq!(spare["not_started"], true, "{spare:#}");
}

/// The same places under another name in the layout: a round writes them once they are
/// accepted, and what was released was for the old names.
#[test]
fn readers_under_another_name_wait_when_they_are_accepted() {
    let desk = solo();
    desk.release("codex/work", "press");
    desk.layout(|text| {
        edit(text, |doc| {
            let targets = doc["targets"].as_array_of_tables_mut().unwrap();
            let mut all = targets.iter_mut();
            let codex = all.find(|t| t["id"].as_str() == Some("codex")).unwrap();
            codex["id"] = toml_edit::value("paper");
        })
    });
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 1);
    desk.asked();
    desk.accept_all();
    let asked = desk.asked();
    let all: Vec<_> = asked.iter().flat_map(|a| a.summary.clone()).collect();
    says(
        &all.join("\n"),
        &["连接「press」", "密钥先收回", "再允许一次"],
    );
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(status(&desk, "paper/work", "press"), "pending");
    let now = ["paper", "paper/personal", "paper/work"];
    desk.settled(&now);
    desk.release("paper/work", "press");
    desk.settled(&now);
}

/// A rollback that takes a landing away does not bring back what was taken from the file when
/// it came.
#[test]
fn undoing_an_apply_does_not_bring_a_value_back() {
    let desk = released();
    let spare = json!({"target": "codex/spare"});
    let applied = desk.ok("local.apply", spare);
    let back = json!({"receipt": applied["receipt"]});
    let words = ["连接「press」", "不会把密钥也带回来", "再允许一次"];
    let preview = desk.ok("local.rollback_preview", back.clone());
    says(&preview["manual_steps"].to_string(), &words);
    let done = desk.ok("local.rollback", back);
    says(&done["manual_steps"].to_string(), &words);
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(press(&desk).0, "pending");
    desk.release("codex/work", "press");
    desk.settled(&CODEX);
}

/// A release that does not count any more is told from one there never was while its value is
/// in the file, and can be taken back at once or confirmed again.
#[test]
fn a_lapsed_release_says_so_until_it_is_taken_back() {
    let desk = Desk::new();
    desk.release("codex", "fold");
    desk.release("codex", "press");
    desk.release("claude-code-work", "fold");
    let other = desk.d.put("bin/other", "#!/bin/sh\n", 0o700);
    let own = format!("fold-mcp = {other:?}\n");
    desk.map(&CODEX.map(|id| (id, own.as_str())));
    let fold = |desk: &Desk| CODEX.map(|id| status(desk, id, "fold"));
    assert_eq!(fold(&desk), ["lapsed"; 3]);
    assert_eq!(status(&desk, "hermes-work", "fold"), "pending");
    assert!(desk.text(CONFIG).contains("bin/fold"));
    let words = [
        "「fold」",
        CONFIG,
        "原来的许可已失效",
        "分组里关于它的写法变过",
        "再允许一次",
        "取消密钥使用许可",
    ];
    says(&row(&desk, "codex/work", "fold").1, &words);
    says(&steps(&desk, "codex/work"), &words);
    let plan = desk.ok("local.plan", json!({"target": "codex/work"}));
    says(&plan["manual_steps"].to_string(), &words);

    let params = json!({"target": "codex/personal", "id": desk.fold});
    desk.asked();
    let before = desk.files();
    let done = grades::check("secret.revoke", || desk.ok("secret.revoke", params.clone()));
    assert_eq!(done["targets"], json!(CODEX), "{done}");
    let asked = desk.asked().pop().unwrap();
    let words = [
        "codex/personal",
        "「fold」",
        "config.toml",
        "换回密钥的名字",
    ];
    says(&asked.summary.join("\n"), &words);
    says(&asked.summary.join("\n"), &CODEX);
    assert_eq!(fold(&desk), ["pending"; 3]);
    let config = desk.text(CONFIG);
    assert_eq!(config.matches(PRIVATE).count(), 1, "{config}");
    assert!(config.contains(&format!("${{secret:{}}}", desk.fold)));
    // Nothing else moved: not the other connection of the file, nor another file.
    for (n, path) in FILES.iter().enumerate().filter(|(_, p)| **p != CONFIG) {
        assert_eq!(desk.text(path), before[n], "{path}");
    }
    assert_eq!(others(&config), others(&before[2]));
    assert!(desk.has("press").is_superset(&all(&CODEX)));
    assert_eq!(desk.has("fold"), all(&["claude-code-work"]));
    let e = desk.call("secret.revoke", params.clone()).unwrap_err();
    assert_eq!(e.code, "not_found", "{e}");
    desk.settled(&CODEX);
    // Going back to before that does not release it.
    let back = json!({"receipt": done["receipt"]});
    assert_eq!(
        desk.call("local.rollback", back).unwrap_err().code,
        "not_found"
    );
    let list = desk.ok("local.receipts", json!({}))["receipts"].to_string();
    assert!(!list.contains(done["receipt"].as_str().unwrap()), "{list}");

    // With the new program, and taken back although nothing is wrong with it.
    desk.release("codex", "fold");
    assert!(desk.text(CONFIG).contains("bin/other"));
    assert_eq!(fold(&desk), ["granted"; 3]);
    desk.ok("secret.revoke", params.clone());
    assert_eq!(fold(&desk), ["pending"; 3]);
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 1);
}

/// Taking one release back leaves every other one alone, also when it was not the last.
#[test]
fn a_rollback_takes_back_one_release() {
    let desk = Desk::new();
    let first = desk.release("codex", "press");
    let second = desk.release("claude-code-work", "press");
    let third = desk.release("hermes-work", "press");
    let last = desk.release("codex/work", "fold");
    let back = |done: &Value| {
        desk.ok("local.rollback", json!({"receipt": done["receipt"]}));
        desk.d.timed().unwrap();
    };
    back(&last);
    let five = [&CODEX[..], &["claude-code-work", "hermes-work"]].concat();
    assert_eq!(desk.has("press"), all(&five));
    assert_eq!(desk.has("fold"), all(&[]));
    back(&second);
    let four = [&CODEX[..], &["hermes-work"]].concat();
    assert_eq!(desk.has("press"), all(&four));
    assert_eq!(status(&desk, "claude-code-work", "press"), "pending");
    assert!(!desk.text(ACCOUNT).contains(PRIVATE));
    back(&first);
    assert_eq!(desk.has("press"), all(&["hermes-work"]));
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    desk.settled(&SEVEN);
    back(&third);
    assert_eq!(desk.has("press"), all(&[]));
    for (path, text) in FILES.iter().zip(desk.files()) {
        assert!(!text.contains(PRIVATE), "{path}");
    }
}

/// A file that was opened to other users stops nothing but itself, and a connection that is
/// another one now says that it has to be released again.
#[test]
fn a_second_takeover_leaves_out_one_file_others_can_read() {
    let desk = Desk::new();
    desk.release_all();
    let path = "mcp/press.toml";
    let text = fs::read_to_string(desk.d.root().join(path)).unwrap();
    let moved = text.replace("press.paper.invalid", "moved.paper.invalid");
    desk.d.reviewed(path, &moved);
    desk.d.timed().unwrap();
    let account = desk.d.home.join(ACCOUNT);
    let mode = |mode: u32| {
        fs::set_permissions(&account, fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0o644);
    let before = desk.text(ACCOUNT);
    let again = || {
        let preview = desk.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
        desk.ok("local.takeover", json!({"plan": preview["plan"]}));
        let steps = preview["manual_steps"].as_array().unwrap().clone();
        let of = |path: &str| {
            let steps = steps.iter().map(|s| s.as_str().unwrap());
            let found: Vec<_> = steps.filter(|s| s.contains(path)).collect();
            found.join("\n")
        };
        FILES.map(of)
    };
    let steps = again();
    says(&steps[0], &["0644", "chmod 600", "这次不写"]);
    let changed = ["它的地址、命令或设置变了", "连接「press」", "再允许一次"];
    says(&steps[2], &changed);
    says(&steps[3], &changed);
    assert_eq!(desk.text(ACCOUNT), before);
    for (path, text) in FILES.iter().zip(desk.files()).skip(1) {
        assert!(text.contains("moved.paper.invalid"), "{path}: {text}");
        assert_eq!(text.matches(PRIVATE).count(), 1, "{path}: {text}");
    }
    assert_eq!(status(&desk, "codex", "press"), "pending");
    // The version before stays in use there, with what was released for it.
    assert_eq!(status(&desk, "claude-code-work", "press"), "unknown");
    let e = desk.call("local.apply", json!({"target": "claude-code-work"}));
    let why = e.unwrap_err();
    says(&why.message, &[".claude.json", "chmod 600"]);
    mode(0o600);
    let steps = again();
    says(&steps[0], &changed);
    assert!(desk.text(ACCOUNT).contains("moved.paper.invalid"));
    for target in ["codex", "claude-code-work", "hermes-work"] {
        desk.release(target, "press");
    }
}

/// However the name of a connection is spelled in YAML, there is one of it afterwards. Where
/// there are two already, nobody can tell which one counts.
#[test]
fn yaml_names_are_found_however_they_are_spelled() {
    let desk = Desk::new();
    desk.release("hermes-work", "press");
    let config = FILES[3];
    let file = desk.d.home.join(config);
    let text = desk.text(config);
    let spelled = text.replace("press:", "\"\\x70ress\" :");
    assert_ne!(text, spelled);
    fs::write(&file, &spelled).unwrap();
    assert_eq!(status(&desk, "hermes-work", "press"), "granted");
    let params = json!({"target": "hermes-work", "id": desk.press});
    desk.ok("secret.revoke", params.clone());
    let named = desk.text(config);
    assert!(!named.contains(PRIVATE), "{named}");
    for part in HERMES.split_inclusive('\n') {
        assert!(named.contains(part), "{part}: {named}");
    }
    desk.settled(&["hermes-work"]);

    desk.release("hermes-work", "press");
    let text = desk.text(config);
    let twice = text.replacen(
        "mcp_servers:\n",
        "mcp_servers:\n    press: {url: 'https://x.paper.invalid'}\n",
        1,
    );
    assert_ne!(text, twice);
    fs::write(&file, &twice).unwrap();
    let words = [
        "config.yaml",
        "「mcp_servers」里有两条「press」",
        "只留下一条",
    ];
    desk.asked();
    for method in ["secret.revoke", "secret.grant"] {
        let e = desk.call(method, params.clone()).unwrap_err();
        says(&e.message, &words);
        assert_eq!(e.details.unwrap()["reason"], "duplicate_key");
    }
    assert!(desk.asked().is_empty());
    // It stops nobody else, and is said where the state of this machine is.
    desk.release("codex", "press");
    desk.d.timed().unwrap();
    let state = desk.ok("local.status", json!({}));
    let rows = state["targets"].as_array().unwrap().iter();
    let steps: Vec<_> = rows.map(|r| r["manual_steps"].to_string()).collect();
    says(&steps.join("\n"), &words);
    let path = "mcp/press.toml";
    let source = fs::read_to_string(desk.d.root().join(path)).unwrap();
    let source = source.replace("press.paper.invalid", "moved.paper.invalid");
    desk.d.reviewed(path, &source);
    desk.d.timed().unwrap();
    let accept = |target: &str| {
        let item = format!("{target}:mcp:press");
        desk.call("sync.decide", json!({"item": item, "decision": "accept"}))
    };
    says(&accept("hermes-work").unwrap_err().message, &words);
    accept("codex").unwrap();
    assert!(desk.text(CONFIG).contains("moved.paper.invalid"));
    assert_eq!(desk.text(config), twice);
    fs::write(&file, &text).unwrap();
    desk.d.timed().unwrap();
    accept("hermes-work").unwrap();
    let now = desk.text(config);
    assert!(!now.contains(PRIVATE) && now.contains("moved.paper.invalid"));
}

/// A release goes back to a connection the library has, not to one it had: it stays on the
/// list, and opening it says what to do in the library.
#[test]
fn a_release_the_library_moved_on_from_says_what_to_do() {
    let desk = Desk::new();
    let done = desk.release("hermes-work", "press");
    let path = "mcp/press.toml";
    let source = fs::read_to_string(desk.d.root().join(path)).unwrap();
    let moved = source.replace("press.paper.invalid", "moved.paper.invalid");
    desk.d.reviewed(path, &moved);
    desk.d.timed().unwrap();

    let listed = desk.ok("local.receipts", json!({"target": "hermes-work"}));
    let mut rows = listed["receipts"].as_array().unwrap().iter();
    assert!(rows.any(|r| r["id"] == done["receipt"]), "{listed}");
    let params = json!({"receipt": done["receipt"]});
    let before = desk.files();
    for method in ["local.rollback_preview", "local.rollback"] {
        let e = desk.call(method, params.clone()).unwrap_err();
        assert_eq!(e.code, "blocked", "{method}: {e}");
        says(
            &e.message,
            &[
                "~/.hermes/config.yaml",
                "press",
                "改回当时的内容",
                "什么都没改",
            ],
        );
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "source_changed", "{details}");
        assert_eq!(details["path"], "~/.hermes/config.yaml", "{details}");
    }
    assert_eq!(desk.files(), before);

    // What it says helps.
    desk.d.reviewed(path, &source);
    desk.d.timed().unwrap();
    desk.ok("local.rollback", params);
    assert!(!desk.text(FILES[3]).contains(PRIVATE));
}
