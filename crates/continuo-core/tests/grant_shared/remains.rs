//! What `secret.revoke` answers: whether it changed the file, and whether the file still has the
//! same text somewhere. Of what nobody can look at it does not say that there is none.
use super::{by_hand::lose_copies, taken_back::*, *};

/// Takes `entry` back from `codex/work`: the answer, which has no value in it. The file is
/// another one afterwards exactly when it says so.
fn back(desk: &Desk, entry: &str) -> (bool, String) {
    let path = desk.d.home.join(CONFIG);
    let before = fs::read(&path).ok();
    let params = json!({"target": "codex/work", "id": desk.secret(entry), "entry": entry});
    let done = desk.ok("secret.revoke", params);
    assert_eq!(done["status"], "待配置", "{done}");
    assert!(!done.to_string().contains(PRIVATE));
    let changed = done["changed"].as_bool().unwrap();
    assert_eq!(fs::read(&path).ok() != before, changed, "{done}");
    (changed, done["remains"].as_str().unwrap().to_owned())
}

/// `press` and `fold` have the same value: the first of them to go leaves it to the other.
#[test]
fn the_answer_says_whether_the_value_is_gone_from_the_file() {
    let desk = Desk::new();
    desk.release("codex/work", "press");
    desk.release("codex/work", "fold");
    assert_eq!(back(&desk, "press"), (true, "yes".into()));
    assert!(desk.text(CONFIG).contains(PRIVATE));
    assert_eq!(back(&desk, "fold"), (true, "no".into()));
    assert!(!desk.text(CONFIG).contains(PRIVATE));
}

/// The person was there first: only the record goes.
#[test]
fn a_file_that_is_not_touched_says_what_is_in_it() {
    let desk = solo();
    let file = desk.d.home.join(CONFIG);
    desk.release("codex/work", "press");
    let text = desk.text(CONFIG);
    fs::write(&file, text.replace(PRIVATE, "mine")).unwrap();
    assert_eq!(back(&desk, "press"), (false, "no".into()));

    // What a takeover given back leaves may be theirs, and they say so: it is still there.
    let desk = Desk::new();
    desk.release("codex/work", "fold");
    desk.ok("local.takeover_revert", json!({"batch": desk.batch}));
    assert_eq!(back(&desk, "fold"), (false, "yes".into()));
    assert!(desk.text(CONFIG).contains(PRIVATE));
}

/// The file is away, or there is neither a copy of what was written nor a key for the library.
#[test]
fn what_nobody_can_look_at_is_unknown() {
    let desk = solo();
    desk.release("codex/work", "press");
    fs::remove_file(desk.d.home.join(CONFIG)).unwrap();
    assert_eq!(back(&desk, "press"), (false, "unknown".into()));

    let desk = solo();
    desk.release("codex/work", "press");
    let text = desk.text(CONFIG);
    let edited = text.replace("mcp_servers.press", "mcp_servers.mine");
    fs::write(desk.d.home.join(CONFIG), edited).unwrap();
    assert!(lose_copies(&desk.d.home) > 0);
    fs::remove_file(desk.d.home.join(".config/continuo/keys/device.key")).unwrap();
    assert_eq!(back(&desk, "press"), (false, "unknown".into()));
}
