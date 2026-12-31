//! A connection somebody edited may still hold the value that was released for it. As long as
//! nobody can say it does not, nobody new comes to read the file, whichever way they come; the
//! status says so, and what to do.
use super::{taken_back::*, *};
use crate::stored;
use continuo_core::v2::{
    contract::{Changeset, FileChange, NodeState},
    writer::Writer,
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicUsize, Ordering},
};

const SPARE: &str = "codex/spare";

/// The line `part` stands in, as the person's editor counts it.
fn line(text: &str, part: &str) -> usize {
    text.lines().position(|l| l.contains(part)).unwrap() + 1
}

struct Case {
    entry: &'static str,
    edit: fn(&str) -> String,
    /// Afterwards the connection is still what Continuo wrote; only a copy is somewhere else.
    copy: bool,
}

/// Every way a new reader comes, and what a person can do about it.
fn nobody_new_reads(case: Case) {
    let Case { entry, edit, copy } = case;
    let desk = match entry {
        "press" => solo(),
        _ => Desk::new(),
    };
    desk.release("codex/work", entry);
    let path = desk.d.home.join(CONFIG);
    let whole = desk.text(CONFIG);
    let edited = edit(&whole);
    assert_ne!(edited, whole);
    fs::write(&path, &edited).unwrap();
    let at = match copy {
        true => line(&edited, "# copy"),
        false => line(&edited, PRIVATE),
    };
    let at = format!("第 {at} 行");
    // `spare` has this connection too.
    let shared = entry == "fold";
    let name = format!("「{entry}」");
    let words = [name.as_str(), CONFIG, at.as_str()];

    // The state is told: nobody says there is no secret in the file.
    let (state, said) = row(&desk, "codex/work", entry);
    match copy {
        true => assert_eq!((state.as_str(), said.as_str()), ("granted", "")),
        false => {
            assert_eq!(state, "unknown");
            says(&said, &words);
            says(&said, &["还有允许使用的密钥", "secret.revoke"]);
            says(&steps(&desk, "codex/work"), &words);
        }
    }

    // Applied, taken over with everything, and in another layout.
    let stopped = |desk: &Desk, way: &str| {
        let e = desk.call("local.apply", json!({ "target": SPARE }));
        let e = e.unwrap_err();
        says(&e.message, &words);
        match shared {
            // It would write over the edit itself.
            true => assert_eq!(e.code, "external_change", "{way}: {e}"),
            false => {
                assert_eq!(e.code, "blocked", "{way}: {e}");
                says(&e.message, &[SPARE, "先不让它加进来"]);
            }
        }
        assert_eq!(desk.text(CONFIG), edited, "{way}");
    };
    desk.spare();
    stopped(&desk, "apply");
    let again = desk.ok("local.takeover_preview", json!({}));
    assert_eq!(again["ready"], false, "{again:#}");
    let blockers = again["blockers"].as_array().unwrap().iter();
    let ours: Vec<_> = blockers.map(|b| b["detail"].as_str().unwrap()).collect();
    says(&ours.join("\n"), &words);
    let layout = "layouts/default.toml";
    let with = fs::read_to_string(desk.d.root().join(layout)).unwrap();
    desk.layout(|text| profile(text, "spare", false));
    desk.d.reviewed("layouts/other.toml", &with);
    desk.d.timed().unwrap();
    let switch = |to: &str| {
        let seen = desk.ok("layout.preview_switch", json!({ "layout": to }));
        let done = desk.ok(
            "layout.select",
            json!({"layout": to, "plan": seen["digest"]}),
        );
        assert!(done["apply"]["error"].is_null(), "{done:#}");
    };
    switch("other");
    stopped(&desk, "switch");
    // Everybody else goes on.
    desk.ok("local.apply", json!({"target": "claude-code-work"}));
    switch("default");

    // The same places under another name are written once they are accepted.
    desk.layout(|text| text.replace("id = \"codex\"", "id = \"paper\""));
    let held = desk.ok("sync.held", json!({}))["held"].clone();
    let held = held.as_array().unwrap();
    let item = |target: &str| {
        let mut all = held.iter().map(|h| h["item"].as_str().unwrap());
        all.find(|i| i.starts_with(target)).unwrap().to_owned()
    };
    for target in ["paper:", "paper/work:"] {
        let params = json!({"item": item(target), "decision": "accept"});
        let e = desk.call("sync.decide", params).unwrap_err();
        assert!(
            ["blocked", "external_change"].contains(&e.code.as_str()),
            "{e}"
        );
        says(&e.message, &words);
        let why = e.details.unwrap();
        assert_eq!(why["entry"], entry, "{why}");
        assert_eq!(desk.text(CONFIG), edited, "accept");
    }
    desk.layout(|text| text.replace("id = \"paper\"", "id = \"codex\""));

    // Only the value goes, where nobody can take something else for it.
    let params = json!({"target": "codex/work", "id": desk.secret(entry)});
    desk.asked();
    let handle = format!("${{secret:{}}}", desk.secret(entry));
    let done = match copy {
        true => {
            let e = desk.call("secret.revoke", params.clone()).unwrap_err();
            let why = e.details.clone().unwrap();
            assert_eq!(why["reason"], "value_remains", "{why}");
            assert_eq!(why["lines"], json!([line(&edited, "# copy")]), "{why}");
            says(&e.message, &words);
            assert!(e.message.ends_with("，再试一次"), "{e}");
            assert!(desk.asked().is_empty());
            assert_eq!(desk.text(CONFIG), edited);
            fs::write(&path, &whole).unwrap();
            let done = desk.ok("secret.revoke", params.clone());
            let asked = desk.asked().pop().unwrap().summary.join("\n");
            says(&asked, &["密钥不再留在这个文件里"]);
            done
        }
        false => {
            let done = desk.ok("secret.revoke", params.clone());
            let asked = desk.asked().pop().unwrap().summary.join("\n");
            says(&asked, &[&at, "都留着", "备份里还有旧的密钥"]);
            assert_eq!(desk.text(CONFIG), edited.replace(PRIVATE, &handle));
            done
        }
    };
    says(done["notice"].as_str().unwrap(), &["备份", "换一个新密钥"]);
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(
        row(&desk, "codex/work", entry),
        ("pending".into(), "".into())
    );
    let e = desk.call("secret.revoke", params).unwrap_err();
    assert_eq!(e.code, "not_found", "{e}");
}

#[test]
fn an_edited_address_keeps_new_readers_out() {
    nobody_new_reads(Case {
        entry: "press",
        edit: |text| text.replace("press.paper.invalid", "x.paper.invalid"),
        copy: false,
    });
}

#[test]
fn an_edited_program_keeps_new_readers_out() {
    nobody_new_reads(Case {
        entry: "fold",
        edit: |text| text.replace("bin/fold", "bin/other"),
        copy: false,
    });
}

#[test]
fn another_name_keeps_new_readers_out() {
    nobody_new_reads(Case {
        entry: "press",
        edit: |text| text.replace("mcp_servers.press", "mcp_servers.mine"),
        copy: false,
    });
}

#[test]
fn a_copy_in_a_comment_keeps_new_readers_out() {
    nobody_new_reads(Case {
        entry: "press",
        edit: |text| format!("{text}\n# copy {PRIVATE}\n"),
        copy: true,
    });
}

/// A connection is taken out of Continuo's hands, or no landing has it any more: what a person
/// changed in it stays, and so may the value.
#[test]
fn what_nobody_writes_any_more_keeps_new_readers_out() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    desk.release("codex/work", "press");
    let text = desk.text(CONFIG);
    let edited = text.replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(&path, &edited).unwrap();
    let revoke = json!({"target": "codex/work", "id": desk.press});
    let unmanage = json!({"target": "codex/work", "path": path, "action": "unmanage",
        "locator": "/mcp_servers/press"});
    desk.ok("local.reclaim", unmanage);
    let at = format!("第 {} 行", line(&edited, PRIVATE));
    let words = ["「press」", CONFIG, at.as_str(), "已经不归 Continuo 管"];
    let (state, said) = row(&desk, "codex/work", "press");
    assert_eq!(state, "unknown");
    says(&said, &words);
    desk.spare();
    let spare = json!({ "target": SPARE });
    let e = desk.call("local.apply", spare.clone()).unwrap_err();
    says(&e.message, &words);
    says(&e.message, &[SPARE, "先不让它加进来"]);
    desk.ok("secret.revoke", revoke);
    let handle = format!("${{secret:{}}}", desk.press);
    let named = edited.replace(PRIVATE, &handle);
    assert_eq!(desk.text(CONFIG), named);
    assert_eq!(row(&desk, "codex/work", "press").0, "pending");
    desk.ok("local.apply", spare.clone());
    assert_eq!(desk.text(CONFIG), named);
    // It is still the person's.
    desk.settled(&["codex/work", SPARE]);
}

/// Old copies of the file are cleared, also the one the value was written in: the connection has
/// another name by now, and the library says which value to look for.
#[test]
fn an_old_release_is_known_after_the_copies_were_cleared() {
    let desk = solo();
    let paths = desk.d.svc.env().paths().clone();
    let stored = || fs::read_dir(paths.writer_state()).unwrap().count();
    desk.release("codex/work", "press");
    let text = desk.text(CONFIG);
    let edited = text.replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(desk.d.home.join(CONFIG), &edited).unwrap();
    let fold = fs::read_to_string(desk.d.root().join("mcp/fold.toml")).unwrap();
    let odd = fold.replace("--even", "--odd");
    desk.d.reviewed("mcp/fold.toml", &odd);
    desk.d.timed().unwrap();
    desk.accept_all();
    let edited = desk.text(CONFIG);
    assert!(edited.contains("--odd"));
    let at = format!("第 {} 行", line(&edited, PRIVATE));
    let was = row(&desk, "codex/work", "press");
    assert_eq!(was.0, "unknown");
    says(&was.1, &["「press」", CONFIG, &at, "还有允许使用的密钥"]);

    stored::applies(&paths, &desk.d.home.canonicalize().unwrap(), 50);
    stored::age(&paths, 31);
    let all = stored();
    let mut left = all + 1;
    while stored() < left {
        left = stored();
        desk.d.timed().unwrap();
    }
    assert!(left < all, "{left} of {all}");
    // Whether the person had it there before is not known any more, so they take it out.
    let now = row(&desk, "codex/work", "press");
    assert_eq!(now.0, was.0);
    let words = [
        "还有允许使用的密钥",
        "允许时留的副本不在了",
        "删掉这几行里的密钥",
    ];
    says(&now.1, &["「press」", CONFIG, &at]);
    says(&now.1, &words);
    desk.spare();
    let e = desk.call("local.apply", json!({ "target": SPARE }));
    says(&e.unwrap_err().message, &["「press」", &at]);
    assert_eq!(desk.text(CONFIG), edited);
}

/// A connection that could not go with its landing keeps the value; whoever reads the file next
/// is new.
#[test]
fn what_a_landing_left_behind_keeps_new_readers_out() {
    let desk = Desk::new();
    let config = FILES[3];
    let path = desk.d.home.join(config);
    desk.release("hermes-work", "press");
    // Written in a way that does not let go of this connection alone.
    let all: BTreeMap<String, Value> = serde_yaml::from_str(&desk.text(config)).unwrap();
    let mut text = String::new();
    for (key, value) in &all {
        let press = &value["press"];
        text += &match key.as_str() {
            "mcp_servers" => format!(
                "mcp_servers: {{? press : {press},\n  fold: {}, own: {}}}\n",
                value["fold"], value["own"]
            ),
            _ => format!("{key}: {value}\n"),
        };
    }
    fs::write(&path, &text).unwrap();
    assert_eq!(row(&desk, "hermes-work", "press").0, "granted");
    let layout = |desk: &Desk, change: &dyn Fn(&mut toml_edit::ArrayOfTables)| {
        desk.layout(|text| {
            let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
            change(doc["targets"].as_array_of_tables_mut().unwrap());
            doc.to_string()
        });
    };
    let mut place = None;
    let taken = std::cell::RefCell::new(&mut place);
    layout(&desk, &|targets| {
        let at = targets
            .iter()
            .position(|t| t["id"].as_str() == Some("hermes-work"));
        **taken.borrow_mut() = targets.get(at.unwrap()).cloned();
        targets.remove(at.unwrap());
    });
    desk.accept_all();
    assert!(desk.text(config).contains(PRIVATE));
    let edited = desk
        .text(config)
        .replace("press.paper.invalid", "x.paper.invalid");
    fs::write(&path, &edited).unwrap();
    let at = format!("第 {} 行", line(&edited, PRIVATE));
    let words = ["「press」", "config.yaml", at.as_str(), "已经没有配置用它"];
    let left = |desk: &Desk| desk.ok("local.status", json!({}))["left"].to_string();
    says(&left(&desk), &words);
    desk.d.timed().unwrap();
    says(&left(&desk), &words);

    let place = place.unwrap();
    layout(&desk, &|targets| {
        let mut place = place.clone();
        place["id"] = toml_edit::value("hermes-desk");
        targets.push(place);
    });
    let apply = json!({ "target": "hermes-desk" });
    let e = desk.call("local.apply", apply).unwrap_err();
    assert_eq!(e.code, "external_change", "{e}");
    says(&e.message, &words);
    assert_eq!(desk.text(config), edited);
    // Without the value it is any other text of the person.
    let clean = edited.replace(PRIVATE, "mine");
    fs::write(&path, &clean).unwrap();
    assert!(!left(&desk).contains("允许使用的密钥"));
}

/// A landing leaves, and the value it was given stays behind for now: that is told wherever the
/// file goes meanwhile, until the value is gone.
#[test]
fn a_value_that_stays_behind_is_told_until_it_is_gone() {
    let (desk, home) = (Desk::new(), "claude-code-personal");
    let path = desk.d.home.join(FILES[1]);
    let root = path.parent().unwrap().to_owned();
    let aside = desk.d.home.join("aside");
    desk.release(home, "press");
    desk.layout(|text| {
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        let targets = doc["targets"].as_array_of_tables_mut().unwrap();
        targets.retain(|t| t["id"].as_str() != Some(home));
        doc.to_string()
    });
    let told = |state: &str, words: &[&str]| {
        let status = desk.ok("local.status", json!({}));
        let mut left = status["left"].as_array().unwrap().iter();
        let left = left.find(|l| l["target"] == home).unwrap();
        assert_eq!(left["state"], state);
        says(&left["manual_steps"].to_string(), words);
        let (status, said) = row(&desk, home, "press");
        assert_eq!(status, "unknown");
        says(&said, words);
        assert!(!said.contains("手工改过"), "{said}");
    };
    let there = [
        "「press」",
        ".claude.json",
        "允许使用的密钥还在里面",
        "secret.revoke",
    ];
    let hidden = ["「press」", "现在读不到", "可能还有允许使用的密钥"];
    told("waiting", &there);
    // Closed, and open again.
    let mode = |mode| fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    told("waiting", &hidden);
    mode(0o755);
    told("waiting", &there);
    // The disk it is on is taken out, and the landing gone from here for good.
    fs::rename(&root, &aside).unwrap();
    told("waiting", &hidden);
    desk.accept_all();
    told("left", &hidden);
    desk.d.timed().unwrap();
    told("left", &hidden);
    fs::rename(&aside, &root).unwrap();
    let at = format!("第 {} 行", line(&desk.text(FILES[1]), PRIVATE));
    let left = ["「press」", ".claude.json", at.as_str(), "已经没有配置用它"];
    told("left", &left);
    desk.d.timed().unwrap();
    told("left", &left);
    desk.ok("local.apply", json!({ "target": home }));
    assert!(!desk.text(FILES[1]).contains(PRIVATE));
    let said = desk.ok("local.status", json!({}))["left"].to_string();
    assert!(!said.contains("允许使用的密钥"), "{said}");
    let list = desk.ok("secret.list", json!({}));
    let mut uses = list["uses"].as_array().unwrap().iter();
    assert!(uses.all(|u| u["target"] != home), "{list:#}");
}

/// Two connections in one file have the same value, and one gets another name by hand. Taking the
/// other one back does not lose what is under the new name: nothing is taken back while a copy
/// stays, both say where it is, and the renamed one goes first.
#[test]
fn a_renamed_connection_is_told_while_another_with_its_value_is_taken_back() {
    let desk = solo();
    for entry in ["fold", "press"] {
        desk.release("codex/work", entry);
    }
    let edited = desk
        .text(CONFIG)
        .replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(desk.d.home.join(CONFIG), &edited).unwrap();
    let mine = edited
        .lines()
        .position(|l| l.starts_with("[mcp_servers.mine"));
    let mut below = edited.lines().enumerate().skip(mine.unwrap());
    let at = below.find(|(_, l)| l.contains(PRIVATE)).unwrap().0 + 1;
    let told = || {
        let (state, said) = row(&desk, "codex/work", "press");
        assert_eq!(state, "unknown");
        let at = format!("第 {at} 行");
        says(&said, &["「press」", CONFIG, &at, "还有允许使用的密钥"]);
    };
    told();
    let revoke = |entry: &str| {
        let params = json!({"target": "codex/work", "id": desk.secret(entry), "entry": entry});
        desk.call("secret.revoke", params)
    };
    let e = revoke("fold").unwrap_err();
    let details = e.details.as_ref().unwrap();
    assert_eq!(details["reason"], "value_remains", "{e}");
    assert_eq!(details["lines"], json!([at]), "{e}");
    says(&e.message, &["把那一份删掉，再试一次；或者先收回「press」"]);
    assert_eq!(desk.text(CONFIG), edited, "nothing was written");
    told();
    for entry in ["press", "fold"] {
        revoke(entry).unwrap();
        assert_eq!(row(&desk, "codex/work", entry).0, "pending");
    }
    assert!(!desk.text(CONFIG).contains(PRIVATE));
}

/// One that reads the file already and now takes the connection too: that is another use of the
/// secret, so it is confirmed anew, for both.
#[test]
fn a_reader_that_takes_the_connection_too_asks_for_a_new_release() {
    let desk = solo();
    desk.release("codex/work", "press");
    desk.layout(|text| {
        let more = text.replace("personal = \"personal\"", "personal = \"solo\"");
        assert_ne!(more, text, "{text}");
        more
    });
    desk.asked();
    desk.accept_all();
    let asked = desk.asked();
    let all: Vec<_> = asked.iter().flat_map(|a| a.summary.clone()).collect();
    says(&all.join("\n"), &["「press」", "密钥先收回", "再允许一次"]);
    assert!(!desk.text(CONFIG).contains(PRIVATE));
    for target in ["codex/personal", "codex/work"] {
        assert_eq!(row(&desk, target, "press").0, "pending", "{target}");
    }
    let done = desk.release("codex/personal", "press");
    assert_eq!(done["targets"], json!(["codex/personal", "codex/work"]));
    desk.settled(&CODEX);
}

/// The record of what was released is lost or damaged: nothing counts, and it is not the end.
#[test]
fn a_lost_record_is_started_again() {
    let desk = Desk::new();
    let grants = desk.d.svc.env().paths().config_dir().join("grants.json");
    let params = json!({"target": "codex", "id": desk.fold});
    let lost = "密钥使用许可记录丢了或坏了";
    desk.release("codex", "fold");
    desk.release("hermes-work", "fold");
    fs::remove_file(&grants).unwrap();
    assert_eq!(row(&desk, "codex", "fold").0, "lapsed");
    desk.asked();
    desk.release("codex", "fold");
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    says(&asked, &[lost]);
    assert!(!asked.contains("另存为"), "{asked}");
    assert_eq!(desk.has("fold"), all(&CODEX));
    // The other one asks for itself.
    assert_eq!(row(&desk, "hermes-work", "fold").0, "lapsed");
    desk.release("hermes-work", "fold");
    assert!(!desk
        .asked()
        .pop()
        .unwrap()
        .summary
        .join("\n")
        .contains(lost));

    fs::write(&grants, "{ torn").unwrap();
    assert_eq!(row(&desk, "codex", "fold").0, "lapsed");
    desk.ok("secret.revoke", params.clone());
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    let beside = |e: fs::DirEntry| {
        let name = e.file_name().into_string().unwrap();
        name.starts_with("grants.damaged-").then(|| e.path())
    };
    let dir = fs::read_dir(grants.parent().unwrap()).unwrap();
    let aside: Vec<_> = dir.filter_map(|e| beside(e.unwrap())).collect();
    let [aside] = aside.as_slice() else {
        panic!("{aside:?}");
    };
    says(
        &asked,
        &[lost, aside.file_name().unwrap().to_str().unwrap()],
    );
    assert_eq!(fs::read_to_string(aside).unwrap(), "{ torn");
    let mode = fs::metadata(aside).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(row(&desk, "codex", "fold").0, "pending");
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 0);
    desk.release("codex", "fold");
    assert_eq!(desk.has("fold"), all(&CODEX));
    desk.settled(&CODEX);

    // Nothing can be written there: a value still goes, and a release says what is wrong.
    fs::remove_file(&grants).unwrap();
    fs::create_dir(&grants).unwrap();
    desk.ok("secret.revoke", params);
    assert_eq!(desk.text(CONFIG).matches(PRIVATE).count(), 0);
    let e = desk.grant("codex", "fold").unwrap_err();
    says(&e.message, &["grants.json", "先把它移走"]);
    assert_eq!(e.details.unwrap()["reason"], "grant_ledger");
    fs::remove_dir(&grants).unwrap();
    desk.release("codex", "fold");
}

/// A YAML file with two tables of one name: nobody can tell which one counts.
#[test]
fn a_table_that_is_there_twice_is_never_called_empty() {
    let desk = Desk::new();
    let config = FILES[3];
    let path = desk.d.home.join(config);
    desk.release("hermes-work", "press");
    let text = desk.text(config);
    let twice = format!("{text}\nmcp_servers: {{}}\n");
    fs::write(&path, &twice).unwrap();
    let words = [
        "config.yaml",
        "「press」",
        "最外层有两个「mcp_servers」",
        "只留下一条",
    ];
    let (state, said) = row(&desk, "hermes-work", "press");
    assert_eq!(state, "unknown");
    says(&said, &words);
    says(&said, &[&format!("第 {} 行", line(&twice, PRIVATE))]);
    says(&steps(&desk, "hermes-work"), &words);
    let params = json!({"target": "hermes-work", "id": desk.press});
    let e = desk.call("secret.revoke", params.clone()).unwrap_err();
    says(&e.message, &words);
    assert_eq!(e.details.unwrap()["reason"], "duplicate_key");
    assert_eq!(desk.text(config), twice);
    fs::write(&path, &text).unwrap();
    assert_eq!(
        row(&desk, "hermes-work", "press"),
        ("granted".into(), "".into())
    );
    desk.ok("secret.revoke", params);
}

/// Going back to an earlier address leaves the connection there: it follows the library again
/// before it can be released.
#[test]
fn an_undone_change_of_address_follows_again_first() {
    let desk = Desk::new();
    desk.release("hermes-work", "press");
    let path = "mcp/press.toml";
    let text = fs::read_to_string(desk.d.root().join(path)).unwrap();
    let moved = text.replace("press.paper.invalid", "moved.paper.invalid");
    desk.d.reviewed(path, &moved);
    desk.d.timed().unwrap();
    let item = "hermes-work:mcp:press";
    let done = desk.ok("sync.decide", json!({"item": item, "decision": "accept"}));
    desk.release("hermes-work", "press");
    let undone = desk.ok("sync.undo_apply", json!({"record": done["record"]}));
    let first = "先让配置 hermes-work 的连接「press」重新跟着更新";
    says(&undone["manual_steps"].to_string(), &[first, "再允许一次"]);
    assert!(!desk.text(FILES[3]).contains(PRIVATE));
    assert!(desk.grant("hermes-work", "press").is_err());
    desk.ok("sync.unpin", json!({ "item": item }));
    desk.d.timed().unwrap();
    desk.accept_all();
    desk.release("hermes-work", "press");
    desk.settled(&["hermes-work"]);
}

/// The person has the value where nothing says it is a secret: it could not be told apart later,
/// and they are told where it is.
#[test]
fn a_value_in_plain_sight_is_told_before_a_release() {
    let desk = solo();
    let path = desk.d.home.join(CONFIG);
    let text = desk.text(CONFIG);
    let own = format!(
        "{text}\n[mcp_servers.own]\nurl = \"https://own.paper.invalid\"\n\n[mcp_servers.own.http_headers]\nX = \"{PRIVATE}\"\n"
    );
    fs::write(&path, &own).unwrap();
    let e = desk.grant("codex/work", "press").unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    let at = line(&own, PRIVATE);
    says(&e.message, &[CONFIG, &format!("第 {at} 行"), "再试一次"]);
    assert_eq!(e.details.unwrap()["lines"], json!([at]));
    assert_eq!(desk.text(CONFIG), own);
    // Where a secret is expected it is known, and stays the person's.
    let known = own.replace("X = ", "X-Token = ");
    fs::write(&path, &known).unwrap();
    desk.release("codex/work", "press");
    let mine = format!("第 {} 行", line(&desk.text(CONFIG), "X-Token"));
    let params = json!({"target": "codex/work", "id": desk.press});
    desk.asked();
    let done = desk.ok("secret.revoke", params);
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    says(&asked, &[&mine, "是你自己的，不动"]);
    says(done["notice"].as_str().unwrap(), &[CONFIG, &mine]);
    assert_eq!(desk.text(CONFIG), known);
}

/// How many files the write that dies still gets in place.
static LEFT: AtomicUsize = AtomicUsize::new(0);

/// The process dies while a release is written, or while it is taken back, with the very bytes
/// the service writes. Until somebody finishes it nothing is claimed; then either all of it is
/// done or nothing.
#[test]
fn a_write_that_dies_leaves_no_value_nobody_released() {
    let desk = Desk::new();
    let env = || desk.d.svc.env();
    let there = |path: &Path| {
        let mode = fs::metadata(path).ok()?.permissions().mode() & 0o777;
        Some(NodeState::file_mode(fs::read(path).unwrap(), mode))
    };
    let names = || {
        let dir = fs::read_dir(desk.d.home.join(".codex")).unwrap();
        let names = dir.map(|e| e.unwrap().file_name());
        names.collect::<BTreeSet<_>>()
    };
    let files = names();
    let granted = desk.release("codex", "press")["receipt"].clone();
    let params = json!({"target": "codex", "id": desk.press});
    let revoked = desk.ok("secret.revoke", params)["receipt"].clone();
    // (what is written, whether the value was in the file before it)
    for (receipt, before) in [(granted, false), (revoked, true)] {
        let id = receipt.as_str().unwrap();
        let writer = Writer::new(env().paths());
        let receipts = writer.receipts().unwrap();
        let entries = &receipts.iter().find(|r| r.id == id).unwrap().entries;
        assert_eq!(entries.len(), 3);
        let dies = |fault: fn(&str, &str) -> bool| {
            let changes = entries.iter().map(|e| FileChange {
                path: e.path.clone(),
                before: there(&e.path),
                after: writer.baseline(id, &e.path).unwrap(),
                fragments: e.fragments.clone(),
            });
            let changes = Changeset {
                changes: changes.collect(),
                ..Changeset::default()
            };
            let was = desk.text(CONFIG);
            let died = catch_unwind(AssertUnwindSafe(|| {
                let lock = env().lock().unwrap();
                writer.clone().with_fault(fault).apply(&lock, &changes)
            }));
            assert!(died.is_err());
            // The record of what is live is one of the three files: it is told all the same.
            let (state, said) = row(&desk, "codex", "press");
            assert_eq!(state, "unknown");
            let ordinary = ["中途停了", "运行一次同步，它会先把那次写入处理完"];
            says(&said, &ordinary);
            // Somebody changes the file before that.
            let path = desk.d.home.join(CONFIG);
            let there = desk.text(CONFIG);
            let edited = format!("{there}# by hand\n");
            fs::write(&path, &edited).unwrap();
            let (state, said) = row(&desk, "codex", "press");
            assert_eq!(state, "unknown");
            if there == was {
                // It was not written yet: it stays theirs, and the rest is taken back around it.
                says(&said, &ordinary);
                desk.d.timed().unwrap();
                assert_eq!(desk.text(CONFIG), edited);
                // A value is there only when it was released, and that is still on record.
                let state = ["pending", "granted"][usize::from(edited.contains(PRIVATE))];
                assert_eq!(row(&desk, "codex", "press").0, state);
            } else {
                // Only they can say what it is to be.
                let words = ["~/.codex/config.toml", "又被改过"];
                let what = "改回那次写入以前的样子";
                says(&said, &words);
                says(&said, &[what]);
                let e = desk.d.timed().unwrap_err();
                assert_eq!(e.code, "journal_pending", "{e}");
                says(&e.message, &words);
                says(e.details.unwrap()["next"].as_str().unwrap(), &[what]);
            }
            fs::write(&path, there).unwrap();
            desk.d.timed().unwrap();
        };
        let is = |value: bool| {
            assert_eq!(desk.text(CONFIG).contains(PRIVATE), value);
            let state = ["pending", "granted"][usize::from(value)];
            assert_eq!(row(&desk, "codex", "press"), (state.into(), "".into()));
            assert_eq!(names(), files);
        };
        for n in 0..entries.len() {
            LEFT.store(n, Ordering::SeqCst);
            dies(|phase, step| {
                let falls = (phase, step) == ("node", "dirsync")
                    && LEFT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                        == Err(0);
                assert!(!falls, "the process dies here");
                false
            });
            // Everything was in place with the last one: only the receipt is missing.
            is(before != (n + 1 == entries.len()));
        }
        desk.settled(&CODEX);
    }
}
