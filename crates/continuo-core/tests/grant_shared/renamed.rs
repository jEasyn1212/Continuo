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

/// Nobody accepts what waits: everything stays as it is, and the old name can come back. Where
/// the two names are one place, what went along with the new one is asked about again.
fn way_back(case: Case, as_well: impl Fn(&Path, &Path), one_place: bool) {
    let [target, old, new, file] = case;
    let desk = renamed(case, as_well);
    let [from, to] = [old, new].map(|dir| desk.d.home.join(dir));
    let whole = fs::read_to_string(to.join(file)).unwrap();
    assert!(whole.contains(PRIVATE));
    let held = desk.ok("sync.held", json!({}))["held"].clone();
    let mut mine = held.as_array().unwrap().iter();
    assert!(mine.any(|h| h["key"]["target"] == target), "{held:#}");
    assert_eq!(fs::read_to_string(to.join(file)).unwrap(), whole);

    // Nothing waits and nothing is written. The layout went there and back, so the value, which
    // is still in the file, is released once more.
    if from.is_symlink() {
        fs::remove_file(&from).unwrap();
    }
    fs::rename(&to, &from).unwrap();
    point(&desk, new, old);
    if one_place {
        desk.accept_all();
        assert_eq!(row(&desk, target, "press").0, "pending");
    } else {
        assert_eq!(desk.ok("sync.held", json!({}))["held"], json!([]));
        let (state, said) = row(&desk, target, "press");
        assert_eq!(state, "lapsed");
        says(&said, &["换了配置", "再允许一次"]);
    }
    desk.release(target, "press");
    let granted = ("granted".into(), String::new());
    assert_eq!(row(&desk, target, "press"), granted);
    desk.settled(beside(target));
    assert_eq!(fs::read_to_string(from.join(file)).unwrap(), whole);
}

#[test]
fn a_renamed_directory_waits_and_goes_back_with_claude_code() {
    way_back(CLAUDE, |_, _| (), false);
}
#[test]
fn a_renamed_directory_waits_and_goes_back_with_codex() {
    way_back(OF_CODEX, |_, _| (), false);
}
#[test]
fn a_renamed_directory_waits_and_goes_back_with_hermes() {
    way_back(OF_HERMES, |_, _| (), false);
}
/// The old name is left as a link to it.
#[test]
fn a_directory_that_moved_behind_a_link_waits_and_goes_back() {
    way_back(CLAUDE, linked, true);
}
#[test]
fn a_directory_that_moved_behind_a_link_can_be_accepted() {
    goes_on(CLAUDE, linked);
}
fn linked(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(to, from).unwrap();
}

/// The agent made its directory again under the old name, and has nothing of Continuo's there.
/// What was there is gone like something the person deleted: both ways on are said.
#[test]
fn a_directory_whose_old_name_was_made_again_is_told_and_goes_back() {
    let [target, old, new, file] = CLAUDE;
    let desk = renamed(CLAUDE, |from, _| {
        fs::create_dir(from).unwrap();
        fs::write(from.join(file), "{\"numStartups\": 1}\n").unwrap();
    });
    let [from, to] = [old, new].map(|dir| desk.d.home.join(dir));
    let whole = fs::read_to_string(to.join(file)).unwrap();
    let held = desk.ok("sync.held", json!({}))["held"].clone();
    let mut mine = held.as_array().unwrap().iter();
    let mine = mine.find(|h| h["key"]["target"] == target).unwrap();
    let accept = json!({"item": mine["item"], "decision": "accept"});
    let e = desk.call("sync.decide", accept).unwrap_err();
    assert_eq!(e.code, "external_change", "{e} {:?}", e.details);
    let way = [
        &format!("原来的目录 ~/{old} 里已经没有 Continuo 写的内容"),
        &format!("~/{new}"),
        &format!("先把现在的 ~/{old} 挪开，再把目录名和这套配置里的路径都改回 ~/{old} 就能继续"),
        "手改",
    ];
    says(&e.message, &way);
    let next = e.details.as_ref().unwrap()["next"].to_string();
    says(&next, &["local.reclaim"]);
    assert_eq!(fs::read_to_string(to.join(file)).unwrap(), whole);

    fs::rename(&from, desk.d.home.join("made-again")).unwrap();
    fs::rename(&to, &from).unwrap();
    point(&desk, new, old);
    assert_eq!(desk.ok("sync.held", json!({}))["held"], json!([]));
    assert_eq!(row(&desk, target, "press").0, "lapsed");
    desk.release(target, "press");
    desk.settled(beside(target));
    assert_eq!(fs::read_to_string(from.join(file)).unwrap(), whole);
}

/// Only the case is another one.
#[cfg(target_os = "macos")]
#[test]
fn a_directory_under_another_spelling_waits_and_goes_back() {
    let [target, old, _, file] = CLAUDE;
    way_back([target, old, ".Claude-Personal", file], |_, _| (), true);
}

/// The old spelling finds the same files, so what is on record under it is what the landing has
/// now. Nothing was left behind there, and nothing there is offered or taken away.
#[cfg(target_os = "macos")]
#[test]
fn a_directory_under_another_spelling_leaves_nothing_behind() {
    let [target, old, _, file] = CLAUDE;
    let new = ".Claude-Personal";
    let desk = renamed([target, old, new, file], |_, _| ());
    let text = || fs::read_to_string(desk.d.home.join(new).join(file)).unwrap();
    let left = || desk.ok("local.status", json!({}))["left"].clone();
    let remove = |entry: &str| {
        let (path, locator) = (format!("~/{old}/{file}"), format!("/mcpServers/{entry}"));
        let at = json!({"target": target, "path": path, "locator": locator, "action": "restore"});
        desk.call("local.reclaim", at)
    };
    desk.accept_all();
    // The value it had is not in the file, and that is no hand edit at the old spelling.
    assert_eq!(left(), json!([]));
    desk.release(target, "press");
    let whole = text();
    assert!(whole.contains(PRIVATE));
    assert_eq!(left(), json!([]));
    for entry in ["press", "fold"] {
        let done = remove(entry).map_err(|e| e.code);
        assert_eq!(text(), whole, "{entry}: {done:?}");
        assert_eq!(done, Err("not_found".into()), "{entry}");
    }
    desk.settled(beside(target));
    assert_eq!(text(), whole);

    // What the library drops goes, and is not looked for under the old spelling.
    let common = fs::read_to_string(desk.d.root().join("sets/common.toml")).unwrap();
    let mut common: toml_edit::DocumentMut = common.parse().unwrap();
    let mcp = common["mcp"].as_array_mut().unwrap();
    mcp.retain(|id| id.as_str() != Some("fold"));
    desk.d.reviewed("sets/common.toml", &common.to_string());
    desk.d.timed().unwrap();
    desk.accept_all();
    assert!(!text().contains("fold"), "{}", text());
    assert!(text().contains(PRIVATE));
    assert_eq!(left(), json!([]));
    desk.settled(beside(target));
}

/// The way on with the new name: what stands there is accepted, the value is released once
/// more, and what is on record at the old name is let go of.
fn goes_on(case: Case, as_well: impl Fn(&Path, &Path)) {
    let [target, old, new, file] = case;
    let desk = renamed(case, as_well);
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

// Content with Continuo's marks and no record on this machine does not refuse the write: it is
// listed in `sync.held` (reason `own`) and replaced, after a backup, once it is accepted.
#[test]
fn a_renamed_directory_can_be_accepted_with_claude_code() {
    goes_on(CLAUDE, |_, _| ());
}
#[test]
fn a_renamed_directory_can_be_accepted_with_codex() {
    goes_on(OF_CODEX, |_, _| ());
}
#[test]
fn a_renamed_directory_can_be_accepted_with_hermes() {
    goes_on(OF_HERMES, |_, _| ());
}
