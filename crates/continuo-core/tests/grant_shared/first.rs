//! What was never released on this machine, or was taken away when its takeover was reverted, is
//! released together too, but only the places the person names: each of them is told in full,
//! and nothing comes along by itself.
use super::{known::renew, taken_back::says, *};
use std::os::unix::fs::symlink;

/// The ten places of the seven landings, in the order they are written.
const PLACES: [(&str, &str); 10] = [
    ("claude-code-personal", "fold"),
    ("claude-code-personal", "press"),
    ("claude-code-work", "fold"),
    ("claude-code-work", "press"),
    ("codex", "fold"),
    ("codex", "press"),
    ("hermes-personal", "fold"),
    ("hermes-personal", "press"),
    ("hermes-work", "fold"),
    ("hermes-work", "press"),
];

fn sorted(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by_key(|r| (r["target"].to_string(), r["entry"].to_string()));
    rows
}

/// `first` of `secret.list`.
fn first(desk: &Desk) -> Vec<Value> {
    let list = desk.ok("secret.list", json!({}));
    assert_eq!(list["again"], json!([]), "{list:#}");
    sorted(list["first"].as_array().unwrap().clone())
}

fn names<'r>(rows: impl IntoIterator<Item = &'r Value>) -> Vec<(&'r str, &'r str)> {
    let name = |r: &'r Value, key: &str| r[key].as_str().unwrap();
    let all = rows.into_iter();
    all.map(|r| (name(r, "target"), name(r, "entry"))).collect()
}

/// Those the page ticks by itself.
fn before(rows: &[Value]) -> Vec<(&str, &str)> {
    names(rows.iter().filter(|r| r["before"].as_bool().unwrap()))
}

fn items(places: &[(&str, &str)]) -> Value {
    let one = |(target, entry): &(&str, &str)| json!({"target": target, "entry": entry});
    json!({ "items": places.iter().map(one).collect::<Vec<_>>() })
}

/// One confirmation for `places`: what became of each, and what was on screen.
fn together(desk: &Desk, places: &[(&str, &str)]) -> (Vec<Value>, Vec<String>) {
    desk.asked();
    let done = desk.ok("secret.grant_again", items(places));
    let mut asked = desk.asked();
    assert_eq!(asked.len(), 1);
    let results = sorted(done["results"].as_array().unwrap().clone());
    (results, asked.pop().unwrap().summary)
}

fn granted(results: &[Value]) {
    for row in results {
        assert_eq!(row["status"], "已放行", "{row}");
        assert_eq!(row["message"], Value::Null, "{row}");
    }
}

/// The takeover is reverted and done again: every connection is written by name once more.
fn over_again(desk: &Desk, batch: &Value) -> Value {
    desk.ok("local.takeover_revert", json!({ "batch": batch }));
    assert!(desk.found() == desk.original);
    // A round in between, and the list being looked at, take nothing away.
    desk.d.timed().unwrap();
    desk.ok("secret.list", json!({}));
    let again = desk.ok("local.takeover_preview", json!({}));
    let done = desk.ok("local.takeover", json!({"plan": again["plan"]}));
    assert_eq!(desk.has("press"), all(&[]));
    desk.asked();
    done["batch_id"].clone()
}

/// The first time: each place says all a person has to look at, none is ticked for them, and
/// without being named nothing is released.
#[test]
fn the_first_releases_go_together_once_each_is_named() {
    let desk = Desk::new();
    let rows = first(&desk);
    assert_eq!(names(&rows), PLACES);
    assert_eq!(before(&rows), []);
    for row in &rows {
        let entry = row["entry"].as_str().unwrap();
        assert_eq!(row["ids"], json!([desk.secret(entry)]));
        says(row["message"].as_str().unwrap(), &["这台电脑还没允许过它"]);
    }
    let codex = &rows[5];
    assert_eq!(codex["with"], json!(CODEX[1..]));
    assert_eq!(codex["to"], "https://press.paper.invalid/mcp");
    says(
        &codex["writes"].to_string(),
        &["请求头 Authorization", CONFIG],
    );
    assert_eq!(
        (&codex["only_read"], &codex["beside"]),
        (&json!([]), &json!([]))
    );
    says(rows[4]["to"].as_str().unwrap(), &["bin/fold", "--even"]);

    // Not named, not released.
    let files = desk.files();
    let e = desk.call("secret.grant_again", json!({})).unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "none_together");
    desk.d.deny("secret.grant_again", items(&PLACES));
    assert_eq!(desk.files(), files);

    let (results, shown) = together(&desk, &PLACES[..9]);
    assert_eq!(names(&results), PLACES[..9]);
    granted(&results);
    assert_eq!(results[5]["targets"], json!(CODEX));
    let all_of_it = shown.join("\n");
    says(&shown[0], &["一起允许 9 处用密钥", "9 处是第一次"]);
    // A line for each, so that what a long question leaves out is told as so many places.
    assert_eq!(shown.len(), 1 + 9, "{all_of_it}");
    for (target, entry) in &PLACES[..9] {
        let secret = format!("密钥「{}」", desk.secret(entry));
        let connection = format!("连接「{entry}」");
        let mut lines = shown.iter().filter(|l| l.starts_with("【第一次允许】"));
        let line = lines.find(|l| l.contains(&connection) && l.contains(target));
        let line = line.unwrap_or_else(|| panic!("{target} {entry}: {all_of_it}"));
        says(line, &[&secret, "去向：", "写进"]);
    }
    // What else it is given is told as `secret.grant` does.
    let given = format!("PAPER_TOKEN：${{secret:{}}}", desk.fold);
    assert!(all_of_it.contains(&given), "{all_of_it}");
    let untouched = shown
        .iter()
        .any(|l| l.contains("hermes-work") && l.contains("press"));
    assert!(!untouched, "{all_of_it}");
    assert_eq!(desk.has("fold"), all(&SEVEN));
    assert_eq!(desk.has("press"), all(&SEVEN[..6]));
    desk.settled(&SEVEN);
    let rows = first(&desk);
    assert_eq!(names(&rows), PLACES[9..]);

    // One that counts already: the page is out of date, look again.
    let e = desk
        .call("secret.grant_again", items(&PLACES[8..]))
        .unwrap_err();
    let details = e.details.unwrap();
    assert_eq!(
        (&details["reason"], &details["target"]),
        (&json!("not_lapsed"), &json!("hermes-work"))
    );
    assert_eq!(names(&first(&desk)), PLACES[9..]);

    // One the person took back is not ticked for them.
    let taken = json!({"id": desk.fold, "target": "hermes-work", "entry": "fold"});
    desk.ok("secret.revoke", taken);
    let rows = first(&desk);
    assert_eq!(
        (names(&rows), before(&rows)),
        (PLACES[8..].to_vec(), vec![])
    );
}

/// What was released before the takeover was reverted is known as such, with everything it
/// rested on; what is another one now, or never was released, has to be looked at.
#[test]
fn what_a_revert_took_away_is_known_again() {
    let desk = Desk::new();
    let (results, _) = together(&desk, &PLACES[..9]);
    granted(&results);
    let batch = over_again(&desk, &desk.batch);
    let rows = first(&desk);
    assert_eq!(names(&rows), PLACES);
    assert_eq!(before(&rows), PLACES[..9]);
    says(
        rows[0]["message"].as_str().unwrap(),
        &["以前允许过", "没变"],
    );
    // The revert opened the files again; what is written now closes them, so nobody is told.
    let open = |r: &&Value| r["message"].as_str().unwrap().contains("权限");
    assert_eq!(rows.iter().find(open), None);
    says(
        rows[9]["message"].as_str().unwrap(),
        &["这台电脑还没允许过它"],
    );
    // None of it counts by itself.
    let e = desk.call("secret.grant_again", json!({})).unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "none_together");

    // Another program: whoever runs it is asked to look.
    let fold = desk.d.home.join("bin/fold");
    let was = fs::read(&fold).unwrap();
    desk.d.put("bin/fold", "#!/bin/sh\ntrue\n", 0o700);
    let rows = first(&desk);
    let press: Vec<_> = PLACES[..9]
        .iter()
        .copied()
        .filter(|(_, e)| *e == "press")
        .collect();
    assert_eq!(before(&rows), press);
    says(
        rows[0]["message"].as_str().unwrap(),
        &["以前允许过", "程序或脚本换过"],
    );
    desk.d
        .put("bin/fold", std::str::from_utf8(&was).unwrap(), 0o700);
    assert_eq!(before(&first(&desk)), PLACES[..9]);

    let (results, shown) = together(&desk, &PLACES);
    granted(&results);
    says(
        &shown[0],
        &["一起允许 10 处用密钥", "1 处是第一次", "9 处以前允许过"],
    );
    let new: Vec<&String> = shown
        .iter()
        .filter(|l| l.starts_with("【第一次允许】"))
        .collect();
    assert_eq!(new.len(), 1, "{shown:#?}");
    says(new[0], &["hermes-work", "press"]);
    assert_eq!(desk.has("press"), all(&SEVEN));
    desk.settled(&SEVEN);

    // Another value since: not only the revert.
    over_again(&desk, &batch);
    renew(&desk, "press", "another-made-up-value");
    let rows = first(&desk);
    assert_eq!(names(&rows), PLACES);
    let fold: Vec<_> = PLACES
        .iter()
        .copied()
        .filter(|(_, e)| *e == "fold")
        .collect();
    assert_eq!(before(&rows), fold);
    says(
        rows[1]["message"].as_str().unwrap(),
        &["以前允许过", "密钥重新发布过"],
    );
}

/// Another layout takes the connections out of the file, and they come back by name.
#[test]
fn what_left_with_a_layout_is_known_again() {
    let desk = Desk::new();
    desk.release_all();
    let text = fs::read_to_string(desk.d.root().join("layouts/default.toml")).unwrap();
    let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
    let targets = doc["targets"].as_array_of_tables_mut().unwrap();
    targets.retain(|t| t["id"].as_str() != Some("codex"));
    desk.d.reviewed("layouts/desk.toml", &doc.to_string());
    desk.d.timed().unwrap();
    for to in ["desk", "default"] {
        let preview = desk.ok("layout.preview_switch", json!({ "layout": to }));
        let plan = preview["digest"].clone();
        desk.ok("layout.select", json!({"layout": to, "plan": plan}));
        desk.accept_all();
    }
    for target in CODEX {
        desk.ok("local.apply", json!({ "target": target }));
    }
    let list = desk.ok("secret.list", json!({}));
    let rows = sorted(list["first"].as_array().unwrap().clone());
    assert_eq!(before(&rows), PLACES[4..6], "{list:#}");
    let mut places: Vec<(&str, &str)> = Vec::new();
    let again = sorted(list["again"].as_array().unwrap().clone());
    places.extend(names(&again));
    places.extend(names(&rows));
    let (results, _) = together(&desk, &places);
    granted(&results);
    desk.settled(&SEVEN);
}

/// Anything that changes while the person reads stops all of them.
#[test]
fn a_change_meanwhile_stops_the_first_ones_too() {
    let desk = Desk::new();
    let files = desk.files();
    for (path, more) in [(CONFIG, "# theirs\n"), ("bin/fold", "true\n")] {
        let path = desk.d.home.join(path);
        let was = fs::read_to_string(&path).unwrap();
        let (at, now) = (path.clone(), was.clone() + more);
        let person = Person {
            meanwhile: Some(Arc::new(move || fs::write(&at, &now).unwrap())),
            ..Person::default()
        };
        let e = desk.by(&person, "secret.grant_again", items(&PLACES));
        assert_eq!(
            e.unwrap_err().code,
            "confirmation_stale",
            "{}",
            path.display()
        );
        fs::write(&path, was).unwrap();
        assert_eq!(desk.files(), files);
        assert_eq!(names(&first(&desk)), PLACES);
    }
    // Which secret it is, and who else reads the file, are part of what was confirmed.
    let of_claude = [(CLAUDE, "press")];
    let stale = |happens: Arc<dyn Fn() + Send + Sync>| {
        let person = Person {
            meanwhile: Some(happens),
            ..Person::default()
        };
        let e = desk.by(&person, "secret.grant_again", items(&of_claude));
        assert_eq!(e.unwrap_err().code, "confirmation_stale");
        assert_eq!(desk.has("press"), all(&[]));
    };
    let (link, account) = (desk.d.home.join(HERMES), desk.d.home.join(ACCOUNT));
    let own = fs::read(&link).unwrap();
    let to = link.clone();
    stale(Arc::new(move || {
        fs::remove_file(&to).unwrap();
        symlink(&account, &to).unwrap();
    }));
    fs::remove_file(&link).unwrap();
    fs::write(&link, own).unwrap();
    let (root, dir) = (desk.d.root(), desk.d.s.dir().to_owned());
    let connection = fs::read_to_string(root.join("mcp/press.toml")).unwrap();
    let other = connection.replace(&desk.press, &desk.fold);
    assert_ne!(other, connection);
    stale(Arc::new(move || {
        raw(&dir, "mcp/press.toml", other.as_bytes(), "100644");
    }));
}

const CLAUDE: &str = "claude-code-work";
const HERMES: &str = ".hermes/config.yaml";

/// Who was confirmed for a release that ended is no part of the next one: an agent that reads
/// the file through a link of its own is asked about when the link is back.
#[test]
fn who_read_along_with_an_ended_release_is_not_part_of_the_next() {
    let desk = Desk::new();
    let link = desk.d.home.join(HERMES);
    let account = desk.d.home.join(ACCOUNT);
    let leads = || {
        let own = fs::read(&link).unwrap();
        fs::remove_file(&link).unwrap();
        symlink(&account, &link).unwrap();
        own
    };
    let apart = |own: Vec<u8>| {
        fs::remove_file(&link).unwrap();
        fs::write(&link, own).unwrap();
    };
    let press = || {
        let all = desk.ok("secret.list", json!({}))["uses"].clone();
        let mut all = all.as_array().unwrap().iter();
        let row = all.find(|r| r["target"] == CLAUDE && r["entry"] == "press");
        row.unwrap().clone()
    };
    let asked = |release: &dyn Fn()| {
        desk.asked();
        release();
        desk.asked().pop().unwrap().summary.join("\n")
    };
    let alone = || _ = desk.release(CLAUDE, "press");
    let named = || {
        granted(&sorted(
            desk.ok("secret.grant_again", items(&[(CLAUDE, "press")]))["results"]
                .as_array()
                .unwrap()
                .clone(),
        ))
    };
    let own = leads();
    says(&asked(&alone), &["Hermes"]);
    apart(own);
    for (reverted, release) in [(true, &named as &dyn Fn()), (false, &alone)] {
        // Either way others can read the file when it is released again.
        match reverted {
            true => _ = over_again(&desk, &desk.batch),
            false => fs::set_permissions(&account, fs::Permissions::from_mode(0o644)).unwrap(),
        }
        let shown = asked(release);
        assert!(!shown.contains("Hermes"), "{shown}");
        assert_eq!(press()["status"], "granted");

        let own = leads();
        let row = press();
        assert_eq!(row["status"], "lapsed", "{reverted} {row:#}");
        says(&row["newcomers"].to_string(), &["Hermes"]);
        says(&asked(&alone), &["Hermes"]);
        assert_eq!(press()["status"], "granted");
        apart(own);
    }
}

/// New code of the library that waits for a decision, or was refused, keeps its folder where it
/// is. No sync changes that, so the list says what does, and it leads to the releases.
#[test]
fn a_library_that_stays_back_says_what_lets_it_go_on() {
    let desk = Desk::new();
    let list = || desk.ok("secret.list", json!({}));
    let sync = || desk.ok("sync.run", json!({}));
    let code = |of: &str| desk.ok("sync.held", json!({}))[of][0]["items"].clone();
    let decide = |decision: &str| {
        let items = code("code_changes");
        desk.ok("sync.decide", json!({"items": items, "decision": decision}));
    };
    let skill = "---\nname: tool\ndescription: Tool\n---\nRun.\n";
    let runner =
        "transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"skills/tool/server.py\"]\n";
    let common = fs::read_to_string(desk.d.root().join("sets/common.toml")).unwrap();
    for (path, text) in [
        ("skills/tool/SKILL.md", skill),
        ("skills/tool/server.py", "n = 1\n"),
        ("mcp/runner.toml", runner),
        (
            "sets/common.toml",
            &common.replace("mcp = [", "mcp = [\"runner\", "),
        ),
    ] {
        desk.d.reviewed(path, text);
    }
    desk.d.timed().unwrap();
    while !code("code_changes").is_null() {
        decide("accept");
    }
    desk.accept_all();
    sync();
    let rows = first(&desk);
    assert_eq!(names(&rows), PLACES);

    // Not in the private repository yet: a sync is what is missing.
    desk.d.reviewed("skills/tool/server.py", "n = 2\n");
    let now = list();
    assert_eq!(
        (&now["sync_first"], &now["held_back"]),
        (&json!(true), &Value::Null)
    );
    for (refuse, words) in [(false, "新代码在等你决定"), (true, "重新决定")] {
        if refuse {
            decide("revoke");
        }
        sync();
        let now = list();
        assert_eq!(now["sync_first"], json!(false), "{now:#}");
        assert_eq!(now["first"], json!([]));
        says(
            now["held_back"]["next"].as_str().unwrap(),
            &[
                words,
                if refuse { "同步记录" } else { "待处理" },
                "允许连接用密钥",
            ],
        );
        assert_ne!(now["held_back"]["items"], json!([]));
    }

    // What it says is a way out.
    desk.ok("sync.unpin", json!({"items": code("declined")}));
    decide("accept");
    sync();
    let now = list();
    assert_eq!(
        (&now["sync_first"], &now["held_back"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(names(&first(&desk)), PLACES);
    granted(&together(&desk, &PLACES[..2]).0);
}

/// What waits, was edited by hand, or cannot be written does not come along.
#[test]
fn what_cannot_be_released_stays_behind() {
    let desk = Desk::new();
    // The person took the header out.
    let theirs = desk.text(ACCOUNT).replace("Authorization", "X-Other");
    fs::write(desk.d.home.join(ACCOUNT), &theirs).unwrap();
    let rows = first(&desk);
    let left: Vec<_> = PLACES.iter().copied().filter(|p| *p != PLACES[3]).collect();
    assert_eq!(names(&rows), left);
    let (results, shown) = together(&desk, &PLACES[2..5]);
    granted(&results);
    assert_eq!(names(&results), [PLACES[2], PLACES[4]]);
    let not: Vec<&String> = shown
        .iter()
        .filter(|l| l.contains("这次不包括它"))
        .collect();
    assert_eq!(not.len(), 1, "{shown:#?}");
    says(not[0], &["「press」", "claude-code-work", "secret.grant"]);
    says(&desk.text(ACCOUNT), &["X-Other"]);
    let e = desk
        .call("secret.grant_again", items(&PLACES[3..4]))
        .unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "none_together");

    // Another address waits for a decision: neither listed nor taken.
    let mcp = fs::read_to_string(desk.d.root().join("mcp/press.toml")).unwrap();
    let moved = mcp.replace("press.paper.invalid", "other.paper.invalid");
    desk.d.reviewed("mcp/press.toml", &moved);
    desk.d.timed().unwrap();
    let rows = first(&desk);
    assert!(names(&rows).iter().all(|(_, e)| *e == "fold"), "{rows:#?}");
    let files = desk.files();
    let e = desk
        .call("secret.grant_again", items(&PLACES[5..7]))
        .unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "not_lapsed");
    assert_eq!(desk.files(), files);
}

/// One file nobody can write now: that place says so, and the others go on.
#[test]
#[cfg(target_os = "macos")]
fn a_first_release_that_cannot_be_written_stops_alone() {
    let desk = Desk::new();
    let flag = |flag: &str| {
        let mut run = std::process::Command::new("/usr/bin/chflags");
        let done = run.arg(flag).arg(desk.d.home.join(CONFIG)).status();
        assert!(done.unwrap().success());
    };
    flag("uchg");
    let (results, _) = together(&desk, &PLACES);
    flag("nouchg");
    for row in &results {
        match row["target"] == "codex" {
            true => {
                assert_eq!(row["status"], "待配置", "{row}");
                says(row["message"].as_str().unwrap(), &[CONFIG, "没有动"]);
            }
            false => granted(std::slice::from_ref(row)),
        }
    }
    assert_eq!(names(&first(&desk)), PLACES[4..6]);
}
