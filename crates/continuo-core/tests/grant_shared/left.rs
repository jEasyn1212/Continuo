//! A landing is gone from a file, or from the layout, and the value released for its connection
//! is still there: nobody changed the file, so the release is taken back where it stands, by the
//! landing and the connection it was released for. What cannot be seen now is not in the way of
//! anything else.
use super::{taken_back::*, *};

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
fn stays_behind(file: &str, target: &str, gone: &[&str]) {
    let desk = Desk::new();
    let path = desk.d.home.join(file);
    let root = path.parent().unwrap().to_owned();
    let aside = desk.d.home.join("aside");
    desk.release(target, "press");
    let whole = desk.text(file);
    fs::rename(&root, &aside).unwrap();
    without(&desk, gone);
    desk.accept_all();
    // Nobody can do anything about it now, and it is said.
    let (state, said) = row(&desk, target, "press");
    assert_eq!(state, "unknown");
    says(&said, &["「press」", "现在读不到", "可能还有放行过的密钥"]);
    let e = revoke(&desk, target).0.unwrap_err();
    says(&e.message, &["现在读不到"]);
    fs::rename(&aside, &root).unwrap();
    assert_eq!(desk.text(file), whole);

    // As it was written. What is said can be done.
    let way = [
        "「press」".to_owned(),
        at(&whole, PRIVATE),
        "已经没有落点用它".to_owned(),
        "可以直接收回放行".to_owned(),
        format!("secret.revoke，target 填 {target}，entry 填 press"),
        format!("对落点 {target} 再写入一次"),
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
    stays_behind(FILES[1], PERSONAL, &[PERSONAL]);
}

#[test]
fn a_value_left_in_toml_is_taken_back() {
    stays_behind(CONFIG, "codex/work", &["codex"]);
}

#[test]
fn a_value_left_in_yaml_is_taken_back() {
    let both = ["hermes-work", "hermes-personal"];
    stays_behind(FILES[3], both[0], &both);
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
        "已经没有落点用它",
        "可以直接收回放行",
        "target 填 claude-code-personal",
    ];
    let (state, said) = row(&desk, PERSONAL, "press");
    assert_eq!(state, "granted");
    says(&said, &way);
    says(&left(&desk)[PERSONAL], &way);
    let mine = steps(&desk, PERSONAL);
    assert!(!mine.contains("已经没有落点用它"), "{mine}");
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
        "可能还有放行给连接「press」的密钥",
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
    let way = [&at(&whole, PRIVATE), "可以直接收回放行"];
    says(&row(&desk, PERSONAL, "press").1, &way);
    says(&steps(&desk, PERSONAL), &way);
    revoke(&desk, PERSONAL).0.unwrap();
    let name = format!("${{secret:{}}}", desk.press);
    assert_eq!(desk.text(FILES[1]), whole.replace(PRIVATE, &name));
    quiet("granted");
}
