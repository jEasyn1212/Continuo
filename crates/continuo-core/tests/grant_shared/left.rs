//! A landing is gone from a file, or from the layout, and the value released for its connection
//! is still there: nobody changed the file, so the release is taken back where it stands, by the
//! landing and the connection it was released for. What cannot be seen now is not in the way of
//! anything else.
use super::{taken_back::*, *};
use continuo_core::v2::{
    contract::{Changeset, FileChange, NodeState},
    writer::Writer,
};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::atomic::{AtomicUsize, Ordering},
};

const PERSONAL: &str = "claude-code-personal";

/// The layout without the landings that `gone` says.
fn without(desk: &Desk, gone: &[&str]) {
    desk.layout(|text| {
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        let targets = doc["targets"].as_array_of_tables_mut().unwrap();
        targets.retain(|t| !gone.contains(&t["id"].as_str().unwrap()));
        doc.to_string()
    });
}

fn at(text: &str, part: &str) -> String {
    let line = text.lines().position(|l| l.contains(part)).unwrap() + 1;
    format!("第 {line} 行")
}

fn revoke(desk: &Desk, target: &str) -> (Result<Value>, String) {
    desk.asked();
    let params = json!({"target": target, "id": desk.press, "entry": "press"});
    let done = desk.call("secret.revoke", params);
    let asked = desk.asked().pop().map(|a| a.summary.join("\n"));
    (done, asked.unwrap_or_default())
}

/// What `local.status` says about the places landings left, by landing.
fn left(desk: &Desk) -> BTreeMap<String, String> {
    let status = desk.ok("local.status", json!({}));
    let rows = status["left"].as_array().unwrap().iter();
    rows.map(|r| {
        let target = r["target"].as_str().unwrap().to_owned();
        (target, r["manual_steps"].to_string())
    })
    .collect()
}

fn listed(desk: &Desk, target: &str) -> bool {
    let list = desk.ok("secret.list", json!({}));
    let mut uses = list["uses"].as_array().unwrap().iter();
    uses.any(|u| u["target"] == target && u["entry"] == "press")
}

/// `gone` leave the layout while the directory of `file` is not there. It comes back as it was.
/// `named` is the one of those that had the connection there that the person is told to name.
fn stays_behind(file: &str, target: &str, named: &str, gone: &[&str]) {
    let desk = Desk::new();
    let path = desk.d.home.join(file);
    let root = path.parent().unwrap().to_owned();
    let aside = desk.d.home.join("aside");
    desk.release(target, "press");
    let whole = desk.text(file);
    fs::rename(&root, &aside).unwrap();
    without(&desk, gone);
    if named != target {
        // They share a text, and with only that gone nobody could tell how the rest is.
        let held = desk.ok("sync.held", json!({}))["held"].clone();
        let (all, with) = (held.as_array().unwrap(), held[0]["with"].as_array());
        assert_eq!(with.unwrap().len() + 1, all.len(), "{held:#}");
    }
    desk.accept_all();
    // Where the directory is, the value is: that is said, and nothing is settled.
    let (state, said) = row(&desk, target, "press");
    assert_eq!(state, "unknown");
    says(
        &said,
        &["「press」", "现在读不到", "可能还有允许使用的密钥"],
    );
    let e = revoke(&desk, target).0.unwrap_err();
    let name = path.file_name().unwrap().to_str().unwrap();
    let there = format!("aside/{name}，{}还有密钥", at(&whole, PRIVATE).trim_end());
    says(&e.message, &["那个文件现在是", &there]);
    fs::rename(&aside, &root).unwrap();
    assert_eq!(desk.text(file), whole);

    // As it was written. What is said can be done.
    let way = [
        "「press」".to_owned(),
        at(&whole, PRIVATE),
        "已经没有配置用它".to_owned(),
        "可以直接取消密钥使用许可".to_owned(),
        format!("secret.revoke，target 填 {named}，entry 填 press"),
        format!("对配置 {named} 再写入一次"),
    ];
    let way: Vec<&str> = way.iter().map(String::as_str).collect();
    let (state, said) = row(&desk, target, "press");
    assert_eq!(state, "unknown");
    says(&said, &way);
    assert!(!said.contains("改过"), "{said}");
    says(&left(&desk)[target], &way);
    let kept = new_value::Kept::of(&desk);

    // Somebody has changed the connection as well: only the value goes.
    for changed in [true, false] {
        kept.back(&desk);
        let now = match changed {
            true => whole.replace("press.paper.invalid/mcp", "press.paper.invalid/mine"),
            false => whole.clone(),
        };
        assert_eq!(now == whole, !changed);
        fs::write(&path, &now).unwrap();
        let (done, said) = revoke(&desk, target);
        done.unwrap_or_else(|e| panic!("{target} {changed}: {e} {:?}", e.details));
        says(&said, &[&at(&now, PRIVATE), "换回它的名字", "备份"]);
        assert_eq!(said.contains("不是 Continuo 写的"), changed, "{said}");
        assert!(!said.contains("用不了这个连接"), "{said}");
        let name = format!("${{secret:{}}}", desk.press);
        assert_eq!(desk.text(file), now.replace(PRIVATE, &name));
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!listed(&desk, target));
        let said = left(&desk)[target].clone();
        assert!(!said.contains("密钥"), "{said}");
        assert_eq!(said.contains("手改过"), changed, "{said}");
    }
    // The rest goes as what any landing left does.
    desk.ok("local.apply", json!({ "target": target }));
    assert!(!desk.text(file).contains("press.paper.invalid"));
    assert!(!left(&desk).contains_key(target), "{:?}", left(&desk));
    desk.d.timed().unwrap();
}

#[test]
fn a_value_left_in_json_is_taken_back() {
    stays_behind(FILES[1], PERSONAL, PERSONAL, &[PERSONAL]);
}

#[test]
fn a_value_left_in_toml_is_taken_back() {
    stays_behind(CONFIG, "codex/work", "codex", &["codex"]);
}

#[test]
fn a_value_left_in_yaml_is_taken_back() {
    let both = ["hermes-work", "hermes-personal"];
    stays_behind(FILES[3], both[0], both[0], &both);
}

/// `claude-code-personal` goes to another directory while its old one, with a value in it, is
/// away.
fn moves_away() -> (Desk, PathBuf, PathBuf) {
    let desk = Desk::new();
    let root = desk.d.home.join(".claude-personal");
    let aside = desk.d.home.join("aside");
    desk.release(PERSONAL, "press");
    fs::create_dir_all(desk.d.home.join(".claude-new")).unwrap();
    fs::rename(&root, &aside).unwrap();
    desk.layout(|text| text.replace("~/.claude-personal", "~/.claude-new"));
    desk.accept_all();
    (desk, root, aside)
}
const NEW: &str = ".claude-new/.claude.json";

/// The one it has now is released and taken back meanwhile, and the old one is told and taken
/// back once it is there again.
#[test]
fn a_value_at_the_directory_before_is_in_nobodys_way() {
    let (desk, root, aside) = moves_away();
    for _ in 0..2 {
        desk.ok("local.apply", json!({ "target": PERSONAL }));
    }
    let hidden = ["「press」", ".claude-personal", "现在读不到"];
    says(&left(&desk)[PERSONAL], &hidden);
    says(&row(&desk, PERSONAL, "press").1, &hidden);
    desk.release(PERSONAL, "press");
    assert!(desk.text(NEW).contains(PRIVATE));
    let (state, said) = row(&desk, PERSONAL, "press");
    assert_eq!(state, "granted");
    says(&said, &hidden);
    let (done, said) = revoke(&desk, PERSONAL);
    done.unwrap();
    says(&said, &[NEW, "这个连接还写在", ".claude-personal"]);
    assert!(!desk.text(NEW).contains(PRIVATE));
    says(&left(&desk)[PERSONAL], &hidden);
    desk.release(PERSONAL, "press");

    fs::rename(&aside, &root).unwrap();
    let way = [
        "已经没有配置用它",
        "可以直接取消密钥使用许可",
        "target 填 claude-code-personal",
    ];
    let (state, said) = row(&desk, PERSONAL, "press");
    assert_eq!(state, "granted");
    says(&said, &way);
    says(&left(&desk)[PERSONAL], &way);
    let mine = steps(&desk, PERSONAL);
    assert!(!mine.contains("已经没有配置用它"), "{mine}");
    // First where nobody uses it.
    let (done, said) = revoke(&desk, PERSONAL);
    done.unwrap();
    says(&said, &[FILES[1], "这个连接还写在", NEW]);
    assert!(!desk.text(FILES[1]).contains(PRIVATE));
    assert!(desk.text(NEW).contains(PRIVATE));
    assert_eq!(
        row(&desk, PERSONAL, "press"),
        ("granted".into(), String::new())
    );
    desk.ok("local.apply", json!({ "target": PERSONAL }));
    assert!(!desk.text(FILES[1]).contains("press.paper.invalid"));
    assert_eq!(left(&desk), BTreeMap::new());
    assert!(desk.text(NEW).contains(PRIVATE));
}

/// How many files the write that dies still gets in place.
static LEFT: AtomicUsize = AtomicUsize::new(0);

/// The process dies while a value is taken back where no landing uses it: what is there is its
/// own doing, and nobody is told that they changed it.
#[test]
fn a_write_that_dies_at_the_directory_before_is_no_edit() {
    let (desk, root, aside) = moves_away();
    fs::rename(&aside, &root).unwrap();
    let start = new_value::Kept::of(&desk);
    let there = |path: &Path| {
        let mode = fs::metadata(path).ok()?.permissions().mode() & 0o777;
        Some(NodeState::file_mode(fs::read(path).unwrap(), mode))
    };
    let done = revoke(&desk, PERSONAL).0.unwrap();
    let writer = Writer::new(desk.d.svc.env().paths());
    let receipts = writer.receipts().unwrap();
    let mut all = receipts.iter();
    let entries = &all
        .find(|r| done["receipt"] == json!(r.id))
        .unwrap()
        .entries;
    let after: Vec<_> = entries.iter().map(|e| there(&e.path)).collect();
    start.back(&desk);
    let changes = entries.iter().zip(after).map(|(e, after)| FileChange {
        path: e.path.clone(),
        before: there(&e.path),
        after,
        fragments: e.fragments.clone(),
    });
    let changes = Changeset {
        changes: changes.collect(),
        ..Changeset::default()
    };
    let died = catch_unwind(AssertUnwindSafe(|| {
        let lock = desk.d.svc.env().lock().unwrap();
        // The file itself is the last one that got in place.
        let at = entries.iter().position(|e| e.path.ends_with(FILES[1]));
        LEFT.store(at.unwrap(), Ordering::SeqCst);
        let dies = |phase: &str, step: &str| {
            let one = |n: usize| n.checked_sub(1);
            let falls = (phase, step) == ("node", "dirsync")
                && LEFT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, one) == Err(0);
            assert!(!falls, "the process dies here");
            false
        };
        writer.clone().with_fault(dies).apply(&lock, &changes)
    }));
    assert!(died.is_err());
    assert!(!desk.text(FILES[1]).contains(PRIVATE));
    let e = desk.call("local.status", json!({})).unwrap_err();
    assert_eq!(e.code, "journal_pending", "{e}");
    let said = format!("{} {}", e.message, e.details.unwrap());
    says(&said, &["中途停了", "运行一次同步"]);
    assert!(!said.contains("手改") && !said.contains("手工"), "{said}");
    says(&row(&desk, PERSONAL, "press").1, &["中途停了"]);
    desk.d.timed().unwrap();
    // The value is back with that, nobody forgot about it, and it can be taken back again.
    assert!(desk.text(FILES[1]).contains(PRIVATE));
    let said = left(&desk)[PERSONAL].clone();
    assert!(!said.contains("中途停了"), "{said}");
    says(
        &said,
        &["「press」", "已经没有配置用它", "可以直接取消密钥使用许可"],
    );
    revoke(&desk, PERSONAL).0.unwrap();
    assert!(!desk.text(FILES[1]).contains(PRIVATE));
    assert!(!left(&desk)[PERSONAL].contains("密钥"));
}

/// Another landing comes to use the directory while the value is there: it is told to those who
/// read it from then on, and the one that left is not among them.
#[test]
fn who_left_is_not_asked_to_be_released_again() {
    let desk = Desk::new();
    let root = desk.d.home.join(".claude-personal");
    let aside = desk.d.home.join("aside");
    desk.release(PERSONAL, "press");
    let layout = fs::read_to_string(desk.d.root().join("layouts/default.toml")).unwrap();
    let layout: toml_edit::DocumentMut = layout.parse().unwrap();
    let mut all = layout["targets"].as_array_of_tables().unwrap().iter();
    let place = all.find(|t| t["id"].as_str() == Some(PERSONAL)).unwrap();
    fs::rename(&root, &aside).unwrap();
    without(&desk, &[PERSONAL]);
    desk.accept_all();
    fs::rename(&aside, &root).unwrap();
    // It sorts after the one that left.
    let new = "claude-code-z";
    desk.layout(|text| {
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        let mut mine = place.clone();
        mine["id"] = toml_edit::value(new);
        let targets = doc["targets"].as_array_of_tables_mut().unwrap();
        targets.push(mine);
        doc.to_string()
    });
    desk.accept_all();
    desk.asked();
    desk.ok("local.apply", json!({ "target": new }));
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    let way = format!("给配置 {new} 的连接「press」再允许一次，{new} 才能用");
    says(&asked, &[&way]);
    assert!(!desk.text(FILES[1]).contains(PRIVATE));
}

/// The person lets go of what is away. They are told that a secret may be in there, are not
/// asked about it again while nobody can see it, and are told once it is there again.
#[test]
fn letting_go_of_what_is_away_names_the_secret() {
    let (desk, root, aside) = moves_away();
    desk.asked();
    let params = json!({"target": PERSONAL, "path": "~/.claude-personal", "action": "unmanage"});
    desk.ok("local.reclaim", params);
    let said = desk.asked().pop().unwrap().summary.join("\n");
    let words = [
        "可能还留着",
        ".claude-personal/.claude.json 里的连接「press」",
        "CLAUDE.md 里 Continuo 写的指令",
        "可能还有允许连接「press」用的密钥",
        &desk.press,
        "换一个新密钥",
    ];
    says(&said, &words);
    let quiet = |state: &str| {
        assert_eq!(left(&desk), BTreeMap::new());
        let (now, said) = row(&desk, PERSONAL, "press");
        assert_eq!((now.as_str(), said.as_str()), (state, ""));
        let mine = steps(&desk, PERSONAL);
        assert!(!mine.contains(".claude-personal"), "{mine}");
    };
    quiet("pending");
    desk.d.timed().unwrap();
    desk.ok("local.apply", json!({ "target": PERSONAL }));
    quiet("pending");
    desk.release(PERSONAL, "press");
    quiet("granted");

    fs::rename(&aside, &root).unwrap();
    let whole = desk.text(FILES[1]);
    let way = [&at(&whole, PRIVATE), "可以直接取消密钥使用许可"];
    says(&row(&desk, PERSONAL, "press").1, &way);
    says(&steps(&desk, PERSONAL), &way);
    let (done, asked) = revoke(&desk, PERSONAL);
    done.unwrap();
    says(&asked, &["换回它的名字", "这一条的其他内容都留着"]);
    let name = format!("${{secret:{}}}", desk.press);
    assert_eq!(desk.text(FILES[1]), whole.replace(PRIVATE, &name));
    quiet("granted");
}

/// What was let go of had a released value in it: the record does not come back by undoing that
/// alone. The person is told so before, and what they are told to do goes all the way.
fn comes_back_once_it_is_revoked(target: &str, dir: &str, gone: &[&str], file: &str) {
    let desk = Desk::new();
    let layout = desk.d.root().join("layouts/default.toml");
    let layout = fs::read_to_string(layout).unwrap();
    let [root, aside] = [dir, "aside"].map(|p| desk.d.home.join(p));
    desk.release(target, "press");
    let whole = desk.text(file);
    fs::rename(&root, &aside).unwrap();
    without(&desk, gone);
    desk.accept_all();
    desk.asked();
    let params = json!({"target": target, "path": format!("~/{dir}"), "action": "unmanage"});
    let done = desk.ok("local.reclaim", params);
    let asked = desk.asked().pop().unwrap().summary.join("\n");
    says(
        &asked,
        &["不能直接退回", "先取消连接「press」的密钥使用许可"],
    );
    let next = done["next"].as_str().unwrap();
    let entry = format!("target 填 {target}，entry 填 press");
    let way = [
        "允许使用的密钥",
        "不能直接退回",
        "secret.revoke",
        &entry,
        "local.rollback",
        "只写 receipt",
        "再允许一次",
    ];
    says(next, &way);
    assert!(!next.contains("交接"), "{next}");

    // Undone right away it is refused, and nothing changes.
    let undo = json!({"receipt": done["receipt"]});
    let e = desk.call("local.rollback", undo.clone()).unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    fs::rename(&aside, &root).unwrap();
    let e = desk.call("local.rollback", undo.clone()).unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    assert_eq!(desk.text(file), whole);

    // As it says, with the landing back before or after.
    let back = || {
        desk.d.reviewed("layouts/default.toml", &layout);
        desk.d.timed().unwrap();
    };
    let first = target == PERSONAL;
    if first {
        back();
    }
    revoke(&desk, target).0.unwrap();
    if first {
        // Nothing goes back into a landing nobody started again, not even what is on record.
        let e = desk.call("local.rollback", undo.clone()).unwrap_err();
        assert_eq!(e.details.unwrap()["reason"], "not_started");
        let before = desk.text(file);
        desk.ok("local.apply", json!({ "target": target }));
        assert_eq!(desk.text(file), before);
    }
    desk.ok("local.rollback", undo);
    if !first {
        back();
    }
    desk.accept_all();
    let done = desk.ok("local.apply", json!({ "target": target }));
    assert_eq!(done["writes"], 0, "{done}");
    assert_eq!(row(&desk, target, "press").0, "pending");
    desk.release(target, "press");
    let granted = ("granted".into(), String::new());
    assert_eq!(row(&desk, target, "press"), granted);
    assert_eq!(desk.text(file), whole);
}

#[test]
fn a_released_place_that_was_let_go_of_comes_back_with_claude_code() {
    comes_back_once_it_is_revoked(PERSONAL, ".claude-personal", &[PERSONAL], FILES[1]);
}

#[test]
fn a_released_place_that_was_let_go_of_comes_back_with_hermes() {
    let both = ["hermes-work", "hermes-personal"];
    comes_back_once_it_is_revoked(both[0], ".hermes", &both, FILES[3]);
}

/// Only the value is another one, written by hand: the rest is as Continuo wrote it, also where
/// no landing uses it any more.
#[test]
fn a_new_value_left_behind_is_all_the_person_changed() {
    const LATER: &str = "third-made-up-value";
    let desk = Desk::new();
    desk.release(PERSONAL, "press");
    super::known::draft(&desk, "press", LATER);
    let path = desk.d.home.join(FILES[1]);
    let now = desk.text(FILES[1]).replace(PRIVATE, LATER);
    let [root, aside] = [".claude-personal", "aside"].map(|p| desk.d.home.join(p));
    fs::rename(&root, &aside).unwrap();
    without(&desk, &[PERSONAL]);
    desk.accept_all();
    fs::rename(&aside, &root).unwrap();
    fs::write(&path, &now).unwrap();
    let (done, said) = revoke(&desk, PERSONAL);
    done.unwrap();
    says(&said, &[&at(&now, LATER), "这一条的其他内容都留着"]);
    assert!(!said.contains("不是 Continuo 写的"), "{said}");
    let name = format!("${{secret:{}}}", desk.press);
    assert_eq!(desk.text(FILES[1]), now.replace(LATER, &name));
}
