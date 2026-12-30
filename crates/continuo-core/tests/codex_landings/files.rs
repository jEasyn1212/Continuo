//! The files of a skill besides `SKILL.md`, edited one by one from the Library page (§12.14):
//! added, changed, renamed, made executable and removed, in agents that have a link and in ones
//! that have a copy. A file that is gone from the library is gone from every agent.
use super::{
    decide::{fold, waiting},
    install::{folded, install},
    *,
};
use std::os::unix::fs::PermissionsExt;

/// The landings that are in use here, with a link and with a copy, and where they read the skill.
const LINKED: [&str; 2] = ["claude-desk", "codex"];
const COPIED: [&str; 2] = ["claude-trip", "hermes-desk"];
const PLACES: [&str; 4] = [
    ".claude-desk/skills/fold",
    ".agents/skills/fold",
    ".claude-trip/skills/fold",
    ".hermes/skills/fold",
];
const RUN: &str = "scripts/run.sh";
const ONE: &str = "#!/bin/sh\necho one\n";
const TWO: &str = "#!/bin/sh\necho two\n";

fn started() -> Lab {
    let (lab, _) = folded();
    install(&lab, &[("claude-trip", "copy")]);
    [LINKED, COPIED].concat().iter().for_each(|t| {
        apply(&lab, t);
    });
    lab
}

/// Text and execute bit of `file` in every agent; `None` where it is not there.
fn everywhere(lab: &Lab, file: &str) -> Vec<Option<(String, bool)>> {
    let one = |place: &&str| {
        let path = lab.home.join(place).join(file);
        let text = fs::read_to_string(&path).ok()?;
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        Some((text, mode & 0o111 != 0))
    };
    PLACES.iter().map(one).collect()
}

fn waits(lab: &Lab) -> Vec<String> {
    waiting(lab).into_keys().collect()
}

fn accept_all(lab: &Lab) {
    while let Some(item) = waiting(lab).keys().next() {
        done(lab.confirmed("sync.decide", json!({"item": item, "decision": "accept"})));
    }
}

/// Previews an edit of the skill and makes it the way the page does. A script is live nowhere
/// before it is accepted for this machine. Of a text, only what goes from a copy waits.
fn edited(
    lab: &Lab,
    action: &str,
    mut params: Value,
    assurance: &str,
    call: impl FnOnce(Value) -> decide::Decided,
) -> Value {
    params["kind"] = json!("skill");
    params["id"] = json!("fold");
    let (preview, edit) = lab.previewed(action, params);
    let asks = (&preview["tier"], &preview["assurance"]);
    assert_eq!(asks, (&json!("confirm"), &json!(assurance)), "{preview:#}");
    assert_eq!(preview["targets"].as_array().unwrap().len(), 7);
    let live = || PLACES.map(|p| snapshot(&lab.home.join(p), &[]));
    let before = live();
    done(call(edit));
    if assurance == "owner" {
        assert_eq!(live(), before);
        assert_eq!(waits(lab).len(), 4);
    } else {
        assert_eq!(waits(lab), COPIED.map(fold));
    }
    accept_all(lab);
    preview
}

fn write_script(lab: &Lab, params: Value) -> Value {
    edited(lab, "write", params, "owner", |edit| {
        grades::check("library.write script", || {
            lab.confirmed("library.write", edit)
        })
    })
}

fn delete_script(lab: &Lab, path: &str) -> Value {
    edited(lab, "delete", json!({ "path": path }), "owner", |edit| {
        grades::check("library.delete script", || {
            lab.confirmed("library.delete", edit)
        })
    })
}

fn delete_text(lab: &Lab, path: &str) -> Value {
    edited(lab, "delete", json!({ "path": path }), "presence", |edit| {
        grades::check("library.delete file", || {
            lab.confirmed("library.delete", edit)
        })
    })
}

fn files_of(lab: &Lab) -> Vec<(String, bool)> {
    let files = lab.read("skill", "fold")["files"].clone();
    let files = files.as_array().unwrap().iter();
    files
        .map(|f| {
            let path = f["path"].as_str().unwrap().to_owned();
            (path, f["executable"].as_bool().unwrap())
        })
        .collect()
}

#[test]
fn a_script_is_added_changed_renamed_and_removed_in_every_agent() {
    let lab = started();
    let all = |text: &str, executable: bool| vec![Some((text.to_owned(), executable)); 4];

    let edit = json!({"path": RUN, "content": ONE, "executable": true});
    let preview = write_script(&lab, edit);
    let change = &preview["changes"][0];
    assert_eq!(
        (&change["path"], &change["change"], &change["executable"]),
        (
            &json!("skills/fold/scripts/run.sh"),
            &json!("create"),
            &json!(true)
        )
    );
    assert_eq!(everywhere(&lab, RUN), all(ONE, true));

    // The bit stays as it is unless the edit says otherwise.
    let preview = write_script(&lab, json!({"path": RUN, "content": TWO}));
    assert_eq!(preview["changes"][0]["executable"], Value::Null);
    assert_eq!(everywhere(&lab, RUN), all(TWO, true));

    // Only the bit: that is a change too, with no text to show.
    for executable in [false, true] {
        let edit = json!({"path": RUN, "content": TWO, "executable": executable});
        let preview = write_script(&lab, edit);
        assert_eq!(preview["unchanged"], false, "{preview:#}");
        let expected = json!([{
            "path": "skills/fold/scripts/run.sh", "change": "modify", "executable": executable,
        }]);
        assert_eq!(preview["changes"], expected);
        assert_eq!(everywhere(&lab, RUN), all(TWO, executable));
    }

    // Another name and another text in one commit. The bit goes along.
    let edit = json!({"from": RUN, "path": "bin/fold.sh", "content": ONE});
    write_script(&lab, edit);
    assert_eq!(everywhere(&lab, RUN), [const { None }; 4]);
    assert_eq!(everywhere(&lab, "bin/fold.sh"), all(ONE, true));
    let head = git(
        &lab.staging(),
        &[
            "show",
            "--name-status",
            "--format=%s",
            "--no-renames",
            "main",
        ],
    );
    assert_eq!(
        head,
        "library: write skills/fold\n\nA\tskills/fold/bin/fold.sh\nD\tskills/fold/scripts/run.sh"
    );

    delete_script(&lab, "bin/fold.sh");
    assert_eq!(everywhere(&lab, "bin/fold.sh"), [const { None }; 4]);
    for place in PLACES {
        let left: Vec<PathBuf> = fs::read_dir(lab.home.join(place))
            .unwrap()
            .map(|e| e.unwrap().file_name().into())
            .collect();
        assert_eq!(left, [PathBuf::from("SKILL.md")], "{place}");
    }
    assert_eq!(files_of(&lab), [("SKILL.md".to_owned(), false)]);
    // The skill itself is still there, and so is its ID.
    lab.fail(
        "library.read",
        json!({"kind": "skill", "id": "fold", "path": "bin/fold.sh"}),
        "not_found",
    );
    lab.sentinel_intact();
}

/// Words are live at once, as ever; taking them away is confirmed first.
#[test]
fn a_text_goes_along_and_its_removal_is_confirmed() {
    let lab = started();
    let version = lab.read("skill", "fold")["version"].clone();
    lab.ok(
        "library.write",
        json!({
            "kind": "skill", "id": "fold", "path": "references/paper.md", "content": "Thin.\n",
            "expected": version,
        }),
    );
    let thin = vec![Some(("Thin.\n".to_owned(), false)); 4];
    assert_eq!(everywhere(&lab, "references/paper.md"), thin);

    let edit = json!({
        "from": "references/paper.md", "path": "references/纸张.md", "content": "Thin.\n",
    });
    let preview = edited(&lab, "write", edit, "presence", |edit| {
        grades::check("library.write rename", || {
            lab.confirmed("library.write", edit)
        })
    });
    let detail = "技能「fold」里的 references/paper.md 改名为 references/纸张.md";
    assert_eq!(preview["effects"][0]["detail"], detail);
    assert_eq!(everywhere(&lab, "references/paper.md"), [const { None }; 4]);
    assert_eq!(everywhere(&lab, "references/纸张.md"), thin);

    let preview = delete_text(&lab, "references/纸张.md");
    assert_eq!(preview["next_version"].as_str().map(str::len), Some(64));
    assert_eq!(everywhere(&lab, "references/纸张.md"), [const { None }; 4]);
    assert_eq!(files_of(&lab).len(), 1);
}

/// Refused by the preview and by the edit, with a reason and a way on, and nothing is written.
fn refused(lab: &Lab, action: &str, mut params: Value, code: &str) -> String {
    params["kind"] = json!("skill");
    params["id"] = json!("fold");
    params["expected"] = lab.read("skill", "fold")["version"].clone();
    let head = lab.head();
    let (result, shown) = lab.confirmed(&format!("library.{action}"), params.clone());
    assert!(shown.is_empty(), "{shown:?}");
    let edit = result.unwrap_err();
    params["action"] = json!(action);
    let preview = lab.fail("library.preview", params.clone(), code);
    assert_eq!(
        (&edit.code, &edit.message),
        (&preview.code, &preview.message)
    );
    let details = preview.details.unwrap();
    assert_eq!(details["reason"], "skill_file", "{params} {details}");
    let next = details["next"].as_str().unwrap();
    for said in [&preview.message, next] {
        assert!(!said.contains(char::is_control), "{said:?}");
        assert!(said.chars().any(|c| c > '\u{4e00}'), "{said}");
    }
    assert_eq!(lab.head(), head);
    preview.message
}

#[test]
fn names_that_lead_out_or_cannot_be_told_apart_are_refused() {
    let (lab, _) = folded();
    lab.reviewed(&[
        ("skills/fold/scripts/run.sh", ONE.as_bytes(), true),
        ("skills/fold/notes.md", b"Thin.\n", false),
    ]);
    let new = |path: &str| json!({"path": path, "content": "x\n"});
    for (path, says) in [
        ("../press/run.sh", "不在技能自己的目录里"),
        ("scripts/../../x.sh", "不在技能自己的目录里"),
        ("/etc/paper.sh", "不在技能自己的目录里"),
        ("./run.sh", "不在技能自己的目录里"),
        ("scripts//x.sh", "没有写完整"),
        ("scripts/", "没有写完整"),
        ("scripts\\x.sh", "反斜杠"),
        ("c:x.sh", "冒号"),
        (".git/hooks/pre-commit", "Git"),
        ("scripts/.GitIgnore", "Git"),
        (".gitattributes", "Git"),
        ("scripts/.DS_Store", "系统"),
        ("fold\u{7}.sh", "看不见的字符"),
        ("fold\n.sh", "看不见的字符"),
        ("fold\u{202e}hs.md", "看不见的字符"),
        ("cafe\u{301}.md", "少见的写法"),
    ] {
        let said = refused(&lab, "write", new(path), "out_of_scope");
        assert!(said.contains(says), "{path:?}: {said}");
        let from = json!({"from": "notes.md", "path": path, "content": "x\n"});
        assert_eq!(refused(&lab, "write", from, "out_of_scope"), said);
    }
    for (path, says) in [
        ("skill.md", "已经有「SKILL.md」，只差大小写"),
        ("Notes.md", "已经有「notes.md」，只差大小写"),
        ("Scripts/fold.sh", "已经有「scripts/run.sh」，只差大小写"),
        ("scripts/RUN.sh", "已经有「scripts/run.sh」，只差大小写"),
        ("scripts", "「scripts」已经是一个文件夹"),
        ("notes.md/a.md", "「notes.md」是一个文件，不能当文件夹用"),
    ] {
        let said = refused(&lab, "write", new(path), "already_exists");
        assert!(said.contains(says), "{path:?}: {said}");
        // The file that is renamed does not make room for its own new name.
        let from = json!({"from": "notes.md", "path": path, "content": "x\n"});
        assert_eq!(refused(&lab, "write", from, "already_exists"), said);
    }
    for to in ["scripts/run.sh", "SKILL.md", "notes.md"] {
        let from = json!({"from": "notes.md", "path": to, "content": "x\n"});
        let said = refused(&lab, "write", from, "already_exists");
        assert_eq!(said, format!("技能里已经有「{to}」"));
    }
    // What makes it a skill stays; what is not there cannot go.
    let head = json!({"from": "SKILL.md", "path": "fold.md", "content": FOLD});
    for (action, params) in [("write", head), ("delete", json!({"path": "SKILL.md"}))] {
        let said = refused(&lab, action, params, "blocked");
        assert!(said.contains("不能删，也不能改名"), "{said}");
    }
    for (action, params) in [
        ("delete", json!({"path": "scripts/gone.sh"})),
        ("delete", json!({"path": "scripts"})),
        ("delete", json!({"path": "../../notes/house.md"})),
        (
            "write",
            json!({"from": "scripts/gone.sh", "path": "x.sh", "content": ONE}),
        ),
    ] {
        refused(&lab, action, params, "not_found");
    }
    assert_eq!(files_of(&lab).len(), 3);
    // Only a skill has files of its own, and each has a name.
    for params in [
        json!({"action": "write", "kind": "skill", "id": "fold", "path": "", "content": "x"}),
        json!({"action": "delete", "kind": "note", "id": "house", "path": "house.md"}),
        json!({"action": "write", "kind": "note", "id": "house", "from": "a", "content": "x"}),
    ] {
        lab.fail("library.preview", params, "invalid_params");
    }
}

#[test]
fn what_is_no_text_can_only_be_removed() {
    use sha2::{Digest, Sha256};
    let lab = started();
    let picture = b"\x89PNG\r\n\x1a\n\0\0paper";
    let long = "Fold along the line.\n".repeat(30_000);
    let review = format!(
        "[binary_sha256]\n\"assets/crane.png\" = \"{:x}\"\n",
        Sha256::digest(picture)
    );
    lab.reviewed(&[
        ("skills/fold/assets/crane.png", picture, false),
        ("skills/fold/assets/long.md", long.as_bytes(), false),
        ("skills.d/fold.toml", review.as_bytes(), false),
    ]);
    lab.ok("sync.run", json!({}));
    accept_all(&lab);
    for (path, why) in [
        ("assets/crane.png", "binary"),
        ("assets/long.md", "too_large"),
    ] {
        let read = lab.ok(
            "library.read",
            json!({"kind": "skill", "id": "fold", "path": path}),
        );
        assert_eq!(
            (&read["content"], &read["unavailable"]),
            (&Value::Null, &json!(why))
        );
        for edit in [
            json!({"path": path, "content": "x\n"}),
            json!({"from": path, "path": "x.md", "content": "x\n"}),
        ] {
            let said = refused(&lab, "write", edit, "blocked");
            assert!(said.contains("只能看有它、能删掉它"), "{said}");
        }
    }
    let big = json!({"path": "big.md", "content": long});
    refused(&lab, "write", big, "too_large");

    let there = |file: &str| PLACES.map(|p| lab.home.join(p).join(file).exists());
    assert_eq!(there("assets/crane.png"), [true; 4]);
    let preview = delete_script(&lab, "assets/crane.png");
    let paths: Vec<_> = (preview["changes"].as_array().unwrap().iter())
        .map(|c| (c["path"].as_str().unwrap(), c["change"].as_str().unwrap()))
        .collect();
    // The record of its review goes with it.
    assert_eq!(
        paths,
        [
            ("skills/fold/assets/crane.png", "remove"),
            ("skills.d/fold.toml", "modify")
        ]
    );
    assert!(!lab.at_main("skills.d/fold.toml").contains("crane"));
    delete_text(&lab, "assets/long.md");
    for file in ["assets/crane.png", "assets/long.md"] {
        assert_eq!(there(file), [false; 4], "{file}");
    }
}

#[test]
fn what_looks_like_a_secret_never_gets_into_a_file() {
    let (lab, _) = folded();
    let head = lab.head();
    let key = ["AK", "IAIOSFODNN7EXAMPLE"].concat();
    let edit = json!({
        "kind": "skill", "id": "fold", "path": "scripts/run.sh", "executable": true,
        "content": format!("#!/bin/sh\nexport AWS_ACCESS_KEY_ID={key}\n"),
        "expected": lab.read("skill", "fold")["version"],
    });
    let (result, shown) = lab.confirmed("library.write", edit.clone());
    let e = result.unwrap_err();
    assert_eq!((e.code.as_str(), shown.len()), ("scan_rejected", 0));
    let details = e.details.unwrap().to_string();
    assert!(details.contains("secret_value"), "{details}");
    assert!(!details.contains(&key) && !e.message.contains(&key));
    let mut preview = edit;
    preview["action"] = json!("write");
    lab.fail("library.preview", preview, "scan_rejected");
    assert_eq!(lab.head(), head);
}

/// A version is the whole skill's, so an edit of any of its files makes an older read stale.
#[test]
fn an_edit_made_elsewhere_meanwhile_stops_the_older_one() {
    let (lab, _) = folded();
    let of = |path: &str, text: &str| json!({"kind": "skill", "id": "fold", "path": path, "content": text});
    let (_, mine) = lab.previewed("write", of(RUN, ONE));
    let (_, other) = lab.previewed("write", of("notes.md", "Thin.\n"));
    lab.ok("library.write", other);
    let head = lab.head();
    let stale = |method: &str, params: Value| {
        let (result, shown) = lab.confirmed(method, params);
        assert_eq!(result.unwrap_err().code, "plan_changed");
        assert!(shown.is_empty());
        assert_eq!(lab.head(), head);
    };
    stale("library.write", mine.clone());
    // The right version with what was previewed of the older one.
    let mut plan = mine;
    plan["expected"] = lab.read("skill", "fold")["version"].clone();
    stale("library.write", plan);
    let old =
        json!({"path": "notes.md", "kind": "skill", "id": "fold", "expected": "0".repeat(64)});
    stale("library.delete", old);
}

/// Edits nobody took into the library: in its folder they stop this edit, in an agent's copy
/// they stay and are asked about.
#[test]
fn edits_by_hand_are_never_written_over() {
    let lab = started();
    lab.reviewed(&[("skills/fold/scripts/run.sh", ONE.as_bytes(), true)]);
    lab.ok("sync.run", json!({}));
    accept_all(&lab);
    let copy = lab.home.join(".hermes/skills/fold/scripts/run.sh");
    fs::write(&copy, TWO).unwrap();
    let gone = json!({"kind": "skill", "id": "fold", "path": RUN});
    let (_, delete) = lab.previewed("delete", gone);
    done(lab.confirmed("library.delete", delete));
    for target in LINKED {
        done(decide::decide(&lab, &fold(target), "accept"));
    }
    done(decide::decide(&lab, &fold("claude-trip"), "accept"));
    let (edited, shown) = decide::decide(&lab, &fold("hermes-desk"), "accept");
    assert_eq!(edited.unwrap_err().code, "external_change");
    assert!(shown.is_empty());
    let left = vec![None, None, None, Some((TWO.to_owned(), true))];
    assert_eq!(everywhere(&lab, RUN), left);

    let own = lab.library().join("skills/fold/SKILL.md");
    let mine = format!("{FOLD}\nMine.\n");
    fs::set_permissions(&own, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&own, &mine).unwrap();
    let version = lab.read("skill", "fold")["version"].clone();
    let e = lab.fail(
        "library.write",
        json!({"kind": "skill", "id": "fold", "content": FOLD.replace("once", "twice"), "expected": version}),
        "external_change",
    );
    assert_eq!(e.details.unwrap()["paths"], json!(["skills/fold/SKILL.md"]));
    assert_eq!(fs::read_to_string(&own).unwrap(), mine);
}

/// Somebody put a link where the new file's folder is to be. It leads out of the library, so
/// nothing is written through it.
#[test]
fn a_link_in_the_library_folder_is_not_written_through() {
    let (lab, _) = folded();
    let away = lab.home.join("away");
    fs::create_dir_all(&away).unwrap();
    std::os::unix::fs::symlink(&away, lab.library().join("skills/fold/scripts")).unwrap();
    let (_, write) = lab.previewed(
        "write",
        json!({"kind": "skill", "id": "fold", "path": RUN, "content": ONE, "executable": true}),
    );
    let head = lab.head();
    let (result, _) = lab.confirmed("library.write", write);
    let e = result.unwrap_err();
    assert_eq!(e.code, "external_change", "{e}");
    assert_eq!(e.details.unwrap()["paths"], json!(["skills/fold/scripts"]));
    assert_eq!(lab.head(), head);
    assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
}
