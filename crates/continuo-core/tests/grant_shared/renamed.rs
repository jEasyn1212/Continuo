//! The directory of an agent is given another name, and the layout follows. What is in it was
//! written by Continuo, and this machine has no record of any writing there: it is not taken
//! for the old one, and the person is told what stands there and how to go on.
use super::{taken_back::*, *};

/// A landing, the directory it had, the one it gets, and its file with the connections.
type Case = [&'static str; 4];
const CLAUDE: Case = [
    "claude-code-personal",
    ".claude-personal",
    ".claude-new",
    ".claude.json",
];
const OF_CODEX: Case = ["codex/work", ".codex", ".codex-new", "config.toml"];
const OF_HERMES: Case = ["hermes-work", ".hermes", ".hermes-new", "config.yaml"];

/// The landings with the directory of `target`.
fn beside(target: &str) -> &'static [&'static str] {
    match target {
        "codex/work" => &CODEX,
        "hermes-work" => &["hermes-personal", "hermes-work"],
        _ => &["claude-code-personal"],
    }
}

fn point(desk: &Desk, from: &str, to: &str) {
    let [from, to] = [from, to].map(|dir| format!("\"~/{dir}\""));
    desk.layout(|text| text.replace(&from, &to));
}

/// `press` is released to the landing, then its directory gets the other name.
fn renamed([target, old, new, _]: Case, as_well: impl Fn(&Path, &Path)) -> Desk {
    let desk = Desk::new();
    if old == ".hermes" {
        // The version comes from the program when it is not where Hermes put it.
        let program = "#!/bin/sh\necho 'Hermes Agent v0.22.5'\n";
        desk.d.put(".local/bin/hermes", program, 0o755);
    }
    desk.release(target, "press");
    let [from, to] = [old, new].map(|dir| desk.d.home.join(dir));
    fs::rename(&from, &to).unwrap();
    as_well(&from, &to);
    point(&desk, old, new);
    desk
}

/// `now` is what is said about the old name, and `first` what is in the way there.
fn way_back(case: Case, as_well: impl Fn(&Path, &Path), now: &str, first: &str) {
    let [target, old, new, file] = case;
    let desk = renamed(case, as_well);
    let [from, to] = [old, new].map(|dir| desk.d.home.join(dir));
    let whole = fs::read_to_string(to.join(file)).unwrap();
    assert!(whole.contains(PRIVATE));
    let way = [
        &format!("原来的目录 ~/{old} {now}"),
        &format!("新的目录 ~/{new} 里有 Continuo 以前写的、这台电脑没有记录的内容"),
        &format!("如果只是给目录改了名字，{first}把目录和布局都改回 ~/{old} 就能继续"),
    ];
    let way = way.map(String::as_str);
    let emptied = now == EMPTY;
    let held = desk.ok("sync.held", json!({}))["held"].clone();
    let mut mine = held.as_array().unwrap().iter();
    let e = match mine.find(|h| h["key"]["target"] == target) {
        Some(h) => {
            let accept = json!({"item": h["item"], "decision": "accept"});
            desk.call("sync.decide", accept).unwrap_err()
        }
        // The old name still finds it: the round stops before anything can wait.
        None => {
            let status = desk.ok("sync.status", json!({}));
            says(status["last_error"]["message"].as_str().unwrap(), &way);
            let apply = json!({ "target": target });
            desk.call("local.apply", apply).unwrap_err()
        }
    };
    if emptied {
        // What was there is gone like something the person deleted: both ways on are said.
        assert_eq!(e.code, "external_change", "{e} {:?}", e.details);
        says(&e.message, &[way[0], &format!("~/{new}"), way[2], "手改"]);
        let next = e.details.as_ref().unwrap()["next"].to_string();
        says(&next, &["local.reclaim"]);
    } else {
        assert_eq!(e.code, "blocked", "{e} {:?}", e.details);
        says(&e.message, &way);
    }
    let preview = desk.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], false);
    says(&preview["blockers"].to_string(), &way);
    assert_eq!(fs::read_to_string(to.join(file)).unwrap(), whole);

    // What it says goes on: nothing waits and nothing is written. The layout went there and
    // back, so the value, which is still in the file, is released once more.
    if from.is_symlink() {
        fs::remove_file(&from).unwrap();
    } else if emptied {
        fs::rename(&from, desk.d.home.join("made-again")).unwrap();
    }
    fs::rename(&to, &from).unwrap();
    point(&desk, new, old);
    assert_eq!(desk.ok("sync.held", json!({}))["held"], json!([]));
    let (state, said) = row(&desk, target, "press");
    assert_eq!(state, "lapsed");
    says(&said, &["换了布局", "重新放行一次"]);
    desk.release(target, "press");
    let granted = ("granted".into(), String::new());
    assert_eq!(row(&desk, target, "press"), granted);
    desk.settled(beside(target));
    assert_eq!(fs::read_to_string(from.join(file)).unwrap(), whole);
}

const GONE: &str = "现在不在";
const EMPTY: &str = "里已经没有 Continuo 写的内容";
#[test]
fn a_renamed_directory_is_told_and_goes_back_with_claude_code() {
    way_back(CLAUDE, |_, _| (), GONE, "");
}
#[test]
fn a_renamed_directory_is_told_and_goes_back_with_codex() {
    way_back(OF_CODEX, |_, _| (), GONE, "");
}
#[test]
fn a_renamed_directory_is_told_and_goes_back_with_hermes() {
    way_back(OF_HERMES, |_, _| (), GONE, "");
}
/// The old name is left as a link to it.
#[test]
fn a_directory_that_moved_behind_a_link_is_told_and_goes_back() {
    let link = |from: &Path, to: &Path| std::os::unix::fs::symlink(to, from).unwrap();
    let first = "先删掉 ~/.claude-personal 这个链接，再";
    way_back(CLAUDE, link, "和新的是同一处", first);
}

/// The agent made its directory again under the old name, and has nothing of Continuo's there.
#[test]
fn a_directory_whose_old_name_was_made_again_is_told_and_goes_back() {
    let made = |from: &Path, _: &Path| {
        fs::create_dir(from).unwrap();
        fs::write(from.join(".claude.json"), "{\"numStartups\": 1}\n").unwrap();
    };
    let first = "先把现在的 ~/.claude-personal 挪开，再";
    way_back(CLAUDE, made, EMPTY, first);
}

/// Only the case is another one.
#[cfg(target_os = "macos")]
#[test]
fn a_directory_under_another_spelling_is_told_and_goes_back() {
    let [target, old, _, file] = CLAUDE;
    let case = [target, old, ".Claude-Personal", file];
    way_back(case, |_, _| (), "和新的是同一处", "");
}

/// The way on with the new name: what stands there is accepted, the value is released once
/// more, and what is on record at the old name is let go of.
fn goes_on(case: Case) {
    let [target, old, new, file] = case;
    let desk = renamed(case, |_, _| ());
    let text = || fs::read_to_string(desk.d.home.join(new).join(file)).unwrap();
    let had = text();
    // Each of its landings waits, and says that this is the agent's own.
    let held = desk.ok("sync.held", json!({}))["held"].clone();
    for id in beside(target) {
        let mut rows = held.as_array().unwrap().iter();
        let own = |h: &&Value| {
            let reasons = h["reasons"].to_string();
            h["key"]["target"] == *id && reasons.contains("\"own\"") && reasons.contains(new)
        };
        assert!(rows.any(|h| own(&h)), "{id}: {held:#}");
    }
    assert_eq!(text(), had);
    desk.accept_all();
    // Accepting releases nothing: the value is taken out until the person says so.
    assert!(!text().contains(PRIVATE), "{}", text());
    assert!(text().contains("press.paper.invalid"));
    assert_eq!(row(&desk, target, "press").0, "pending");
    desk.release(target, "press");
    assert!(text().contains(PRIVATE));
    // The old name is not there and never comes back.
    for id in beside(target) {
        let status = desk.ok("local.status", json!({}));
        let mut rows = status["left"].as_array().unwrap().iter();
        if rows.any(|l| l["target"] == *id) {
            let params = json!({"target": id, "path": format!("~/{old}"), "action": "unmanage"});
            desk.ok("local.reclaim", params);
        }
    }
    assert_eq!(desk.ok("local.status", json!({}))["left"], json!([]));
    assert_eq!(
        row(&desk, target, "press"),
        ("granted".into(), String::new())
    );
    let last = text();
    for id in beside(target) {
        let done = desk.ok("local.apply", json!({ "target": id }));
        assert_eq!(done["writes"], 0, "{id}: {done}");
    }
    desk.d.timed().unwrap();
    assert_eq!(text(), last);
    assert!(last.contains(PRIVATE));
}

// These three wait for `m1-own-copy` to be merged: there, content with Continuo's marks and no
// record on this machine no longer refuses the write, but is listed in `sync.held` (reason
// `own`) and replaced, after a backup, once it is accepted. Take `ignore` off with the merge.
#[test]
#[ignore = "waits for m1-own-copy: what has no record is listed and can be accepted"]
fn a_renamed_directory_can_be_accepted_with_claude_code() {
    goes_on(CLAUDE);
}
#[test]
#[ignore = "waits for m1-own-copy: what has no record is listed and can be accepted"]
fn a_renamed_directory_can_be_accepted_with_codex() {
    goes_on(OF_CODEX);
}
#[test]
#[ignore = "waits for m1-own-copy: what has no record is listed and can be accepted"]
fn a_renamed_directory_can_be_accepted_with_hermes() {
    goes_on(OF_HERMES);
}
