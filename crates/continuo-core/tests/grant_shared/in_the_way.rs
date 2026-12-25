//! What the person has to change first says which file it is and what to do, in their language.
use super::{ahead::says, *};
use std::os::unix::fs::symlink;

const CLAUDE: &str = "claude-code-work";
const PERSONAL: &str = "claude-code-personal";
const PERSONAL_FILE: &str = ".claude-personal/.claude.json";

/// No sentence of ours is in English: what is left without the paths and names has none.
fn plain(text: &str) {
    let sentence = text.split(|c: char| !c.is_ascii_alphabetic() && c != ' ');
    let words = sentence.map(|part| part.split_whitespace().count());
    assert!(words.max() < Some(4), "{text}");
}

impl Desk {
    fn why(&self, target: &str, entry: &str) -> String {
        let list = self.ok("secret.list", json!({}));
        let mut rows = list["uses"].as_array().unwrap().iter();
        let row = rows.find(|r| r["target"] == target && r["entry"] == entry);
        row.unwrap()["why"].as_str().unwrap_or_default().to_owned()
    }
}

#[test]
fn a_file_with_a_second_name_says_which_and_what_to_do() {
    let desk = Desk::new();
    let (file, second) = (desk.d.home.join(ACCOUNT), desk.d.home.join("second"));
    let words = [ACCOUNT, "硬链接", "另存一份"];
    assert_eq!(desk.why(CLAUDE, "press"), "");
    fs::hard_link(&file, &second).unwrap();
    let before = desk.found();
    let e = desk.grant(CLAUDE, "press").unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    says(&e.message, &words);
    plain(&e.message);
    let details = e.details.unwrap();
    assert_eq!(details["reason"], "native_mode", "{details:#}");
    assert_eq!(details["why"], "hard_link", "{details:#}");
    assert_eq!(details["for"], CLAUDE, "{details:#}");
    assert_eq!(desk.found(), before);
    says(&desk.why(CLAUDE, "press"), &words);
    fs::remove_file(&second).unwrap();
    assert_eq!(desk.why(CLAUDE, "press"), "");

    // It comes after the release: the row says why that does not hold any more.
    desk.release(CLAUDE, "press");
    fs::hard_link(&file, &second).unwrap();
    says(&desk.why(CLAUDE, "press"), &words);
    fs::remove_file(&second).unwrap();
    assert_eq!(desk.has("press"), all(&[CLAUDE]));
    // Nor is one that runs as a program told anything else than what its mode is.
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    says(&desk.why(CLAUDE, "press"), &[ACCOUNT, "0700", "chmod 600"]);
}

/// Two connections with one secret, recorded for both: nobody guesses which one is taken back.
#[test]
fn taking_back_what_is_recorded_names_the_connections() {
    let desk = Desk::new().given_back();
    let read = |path: &str| fs::read_to_string(desk.d.root().join(path)).unwrap();
    let trial = read("mcp/press.toml").replace("press.paper", "trial.paper");
    desk.d.reviewed("mcp/trial.toml", &trial);
    let mut set: toml_edit::DocumentMut = read("sets/common.toml").parse().unwrap();
    set["mcp"].as_array_mut().unwrap().push("trial");
    desk.d.reviewed("sets/common.toml", &set.to_string());
    desk.d.timed().unwrap();
    let ask = |entry: &str| json!({"target": PERSONAL, "id": desk.press, "entry": entry});
    for entry in ["press", "trial"] {
        desk.ok("secret.grant", ask(entry));
    }
    let any = json!({"target": PERSONAL, "id": desk.press});
    let e = desk.call("secret.revoke", any.clone()).unwrap_err();
    let details = e.details.unwrap();
    assert_eq!(details["reason"], "ambiguous_route", "{details:#}");
    assert_eq!(details["entries"], json!(["press", "trial"]));
    desk.ok("secret.revoke", ask("trial"));
    desk.ok("secret.revoke", any);
    assert_eq!(desk.uses()[&(PERSONAL.into(), "press".into())], "pending");
}

#[test]
fn a_link_in_the_way_of_an_apply_is_named() {
    let desk = Desk::new().given_back();
    let home = &desk.d.home;
    let (folder, file) = (home.join(".claude-personal"), home.join(PERSONAL_FILE));
    let target = json!({ "target": PERSONAL });
    let refused = |words: &[&str]| {
        let e = desk.call("local.apply", target.clone()).unwrap_err();
        says(&e.message, words);
        plain(&e.message);
        assert!(!home.join("moved/.claude.json").exists());
    };
    // The folder.
    fs::rename(&folder, home.join("moved")).unwrap();
    symlink(home.join("moved"), &folder).unwrap();
    refused(&[".claude-personal", "是一个链接", "换回原来的目录"]);
    fs::remove_file(&folder).unwrap();
    fs::rename(home.join("moved"), &folder).unwrap();
    // The file, and a second name for it.
    fs::write(home.join("shared.json"), "{}\n").unwrap();
    symlink(home.join("shared.json"), &file).unwrap();
    refused(&[PERSONAL_FILE, "是一个链接", "shared.json"]);
    fs::remove_file(&file).unwrap();
    fs::hard_link(home.join("shared.json"), &file).unwrap();
    refused(&[PERSONAL_FILE, "硬链接", "另存一份"]);
    assert_eq!(desk.text("shared.json"), "{}\n");
    fs::remove_file(&file).unwrap();
    desk.ok("local.apply", target);
}

/// A folder above the file is a link, before the release and after it: the same words as for
/// the file itself, for the release and in the list.
#[test]
fn a_folder_that_is_a_link_is_named_like_the_file() {
    let desk = Desk::new();
    let home = &desk.d.home;
    let moved = home.join("moved");
    for (target, folder) in [
        (PERSONAL, ".claude-personal"),
        ("codex", ".codex"),
        ("hermes-work", ".hermes"),
        ("hermes-personal", ".hermes/profiles"),
        ("hermes-personal", ".hermes/profiles/mambo"),
    ] {
        let at = home.join(folder);
        let words = [folder, "是一个链接", "moved", "换成真的文件或文件夹"];
        for released in [false, true] {
            println!("{target} {folder} {released}");
            if released {
                desk.release(target, "press");
            }
            fs::rename(&at, &moved).unwrap();
            symlink(&moved, &at).unwrap();
            let before = desk.found();
            let e = desk.grant(target, "press").unwrap_err();
            assert_eq!(e.code, "blocked", "{e}");
            says(&e.message, &words);
            plain(&e.message);
            let details = e.details.unwrap();
            assert_eq!(details["reason"], "native_mode", "{details:#}");
            assert_eq!(details["why"], "link", "{details:#}");
            assert_eq!(details["for"], target, "{details:#}");
            assert_eq!(desk.found(), before);
            says(&desk.why(target, "press"), &words);
            fs::remove_file(&at).unwrap();
            fs::rename(&moved, &at).unwrap();
            assert_eq!(desk.why(target, "press"), "");
        }
        assert!(desk.has("press").contains(target));
    }
}

#[test]
fn a_folder_where_the_file_belongs_is_named() {
    let desk = Desk::new();
    for (target, file) in [
        (PERSONAL, PERSONAL_FILE),
        ("codex", CONFIG),
        ("hermes-work", ".hermes/config.yaml"),
    ] {
        let at = desk.d.home.join(file);
        fs::remove_file(&at).unwrap();
        fs::create_dir(&at).unwrap();
        let words = [file, "不是一个文件", "移走"];
        let e = desk.grant(target, "press").unwrap_err();
        says(&e.message, &words);
        plain(&e.message);
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "native_mode", "{details:#}");
        assert_eq!(details["why"], "not_a_file", "{details:#}");
        says(&desk.why(target, "press"), &words);
    }
}
