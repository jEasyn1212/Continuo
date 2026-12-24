//! A write that fails after some of its files are in place puts them back before it answers, so
//! no agent reads half of two versions until the next call (§12.16).
use super::{
    decide::{decide, fold, round, waiting, Decided, LEDGER},
    install::{folded, install},
    *,
};
use continuo_core::v2::contract::NodeState;
use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

const TRIO: [&str; 3] = ["codex", "codex/work", "codex/personal"];
const TARGET: &str = "claude-desk";

/// Everything the agents read and what this machine has on record, with permissions.
pub(super) fn tree(lab: &Lab) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    fn walk(path: &Path, out: &mut BTreeMap<PathBuf, (u32, Vec<u8>)>) {
        let meta = fs::symlink_metadata(path).unwrap();
        let content = if meta.is_symlink() {
            let target = fs::read_link(path).unwrap();
            target.to_str().unwrap().as_bytes().to_vec()
        } else if meta.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                walk(&entry.unwrap().path(), out);
            }
            Vec::new()
        } else {
            fs::read(path).unwrap()
        };
        out.insert(path.to_owned(), (meta.permissions().mode(), content));
    }
    let mut out = BTreeMap::new();
    for root in [
        ".codex",
        ".agents",
        ".claude-desk",
        ".claude-trip",
        ".hermes",
        LEDGER,
    ] {
        let root = lab.home.join(root);
        if root.exists() {
            walk(&root, &mut out);
        }
    }
    out
}

/// Where the record of what is live is, which is written last. Nothing tells before that this
/// directory cannot be written; one of an agent is refused before anything is
/// (`retire::alone`).
pub(super) const RECORD: &str = ".config/continuo";

/// Runs `call` while nothing can be written in `dir`, which it reaches after other files: it
/// fails, and everything is as it was by the time it answers.
pub(super) fn stopped(lab: &Lab, dir: &str, call: impl FnOnce() -> Value) -> Value {
    let dir = lab.home.join(dir);
    let was = tree(lab);
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    let old = fs::metadata(&dir).unwrap().permissions().mode();
    mode(0o500);
    let error = call();
    mode(old);
    let now = tree(lab);
    let changed: Vec<_> = now.iter().filter(|(p, n)| was.get(*p) != Some(n)).collect();
    assert!(
        changed.is_empty() && now.len() == was.len(),
        "{error:#} {:?}",
        changed.iter().map(|c| c.0).collect::<Vec<_>>()
    );
    assert_eq!(error["details"]["rolled_back"], true, "{error:#}");
    error
}

pub(super) fn refused(out: Decided) -> Value {
    serde_json::to_value(out.0.unwrap_err()).unwrap()
}

fn versions(lab: &Lab, text: &str) {
    let skill = FOLD.replace("once", text);
    let run = format!("#!/bin/sh\necho {text}\n");
    lab.reviewed(&[
        ("skills/fold/SKILL.md", skill.as_bytes(), false),
        ("skills/fold/scripts/run.sh", run.as_bytes(), true),
    ]);
}

#[test]
fn accepting_for_several_landings() {
    let (lab, _) = folded();
    versions(&lab, "one");
    install(&lab, &TRIO.map(|t| (t, "copy")));
    for target in TRIO {
        apply(&lab, target);
    }
    versions(&lab, "two");
    round(&lab);
    let all = waiting(&lab);
    assert_eq!(all[&fold("codex")].len(), 2);
    let accept = || decide(&lab, &fold("codex"), "accept");
    let e = stopped(&lab, RECORD, || refused(accept()));
    assert_eq!(e["code"], "io_error");
    assert_eq!(waiting(&lab), all);
    done(accept());
    assert!(text(&lab, ".agents/skills/fold/SKILL.md").contains("two"));
    let left = waiting(&lab);
    assert!(TRIO.iter().all(|t| !left.contains_key(&fold(t))));
}

#[test]
fn applying_and_rolling_back() {
    let (lab, _) = folded();
    versions(&lab, "one");
    install(&lab, &[(TARGET, "copy")]);
    apply(&lab, TARGET);
    versions(&lab, "two");
    let scripts = ".claude-desk/skills/fold/scripts";
    let params = json!({ "target": TARGET });
    for (method, dir) in [("local.apply", RECORD), ("local.rollback", scripts)] {
        let call = || lab.confirmed(method, params.clone());
        assert_eq!(stopped(&lab, dir, || refused(call()))["code"], "io_error");
        done(call());
        let now = text(&lab, ".claude-desk/skills/fold/SKILL.md");
        assert_eq!(now.contains("two"), method == "local.apply", "{now}");
    }
}

/// The approved copy the files are written from goes back with them, and the directories it leaves
/// behind are not taken for a copy that somebody changed.
#[test]
fn a_copy_that_was_taken_back_is_written_again() {
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    for dir in [".claude-desk/skills", ".config/continuo/out"] {
        fs::create_dir_all(lab.home.join(dir)).unwrap();
    }
    let call = || lab.confirmed("local.apply", json!({ "target": TARGET }));
    let e = stopped(&lab, RECORD, || refused(call()));
    assert_eq!(e["code"], "io_error");
    done(call());
    assert!(text(&lab, ".claude-desk/skills/fold/SKILL.md").contains("once"));
}

#[test]
fn a_round() {
    let lab = house();
    for target in LANDINGS {
        apply(&lab, target);
    }
    let says = |body: &str| {
        let text = note("House rules", body);
        lab.reviewed(&[("notes/house.md", text.as_bytes(), false)]);
    };
    says("Label every folder.\n");
    let run = || lab.ok("sync.run", json!({}))["apply"]["error"].clone();
    let e = stopped(&lab, RECORD, run);
    assert_eq!(e["code"], "io_error");
    round(&lab);
    for file in SHARED {
        assert!(!text(&lab, file).contains("Write the test"), "{file}");
    }
}

/// The files go back too when they were all written but the library checkout cannot follow.
#[test]
fn a_checkout_that_cannot_follow() {
    let lab = house();
    apply(&lab, TARGET);
    let head = || git(&lab.library(), &["rev-parse", "HEAD"]);
    let (old, body) = (head(), note("House rules", "Label every folder.\n"));
    let (preview, call) = lab.previewed(
        "write",
        json!({"kind": "note", "id": "house", "content": body}),
    );
    assert_eq!(preview["effects"], json!([]));
    stopped(&lab, "library/notes", || {
        lab.ok("library.write", call)["apply"]["error"].clone()
    });
    assert_eq!(head(), old);
    round(&lab);
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("Label every folder"));
}

/// The folded copy of `targets` has thirty more files, all at version one; version two waits.
fn thirty(targets: &[&str]) -> Lab {
    let (lab, _) = folded();
    let copies: Vec<_> = targets.iter().map(|t| (*t, "copy")).collect();
    install(&lab, &copies);
    let said = |text: &str| {
        versions(&lab, text);
        let parts: Vec<_> = (0..30)
            .map(|n| format!("skills/fold/lib/{n:02}.md"))
            .collect();
        let files: Vec<_> = parts
            .iter()
            .map(|path| (path.as_str(), text.as_bytes(), false))
            .collect();
        lab.reviewed(&files);
    };
    said("one");
    for target in targets {
        apply(&lab, target);
    }
    said("two");
    lab
}

/// Another program does `act` as soon as `call` has written `file`.
fn once_written<T>(file: &Path, act: impl FnOnce() + Send, call: impl FnOnce() -> T) -> T {
    let done = AtomicBool::new(false);
    thread::scope(|s| {
        s.spawn(|| {
            while fs::read_to_string(file).unwrap_or_default() != "two" {
                if done.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            }
            act();
        });
        let out = call();
        done.store(true, Ordering::Relaxed);
        out
    })
}

/// Someone else writes into a file that is already in place, so it cannot go back: the answer
/// says which file that is, and nothing else moves until it is dealt with.
#[test]
fn a_file_that_cannot_go_back_is_named() {
    let lab = thirty(&[TARGET]);
    let was = tree(&lab);
    let file = lab.home.join(".claude-desk/skills/fold/SKILL.md");
    let record = lab.home.join(RECORD);
    let usual = fs::metadata(&record).unwrap().permissions().mode();
    let mode = |mode| fs::set_permissions(&record, fs::Permissions::from_mode(mode)).unwrap();
    let later = lab.home.join(".claude-desk/skills/fold/lib/15.md");
    let old = fs::read(&file).unwrap();
    let params = json!({ "target": TARGET });
    mode(0o500);
    // Half of the way there.
    let e = once_written(
        &later,
        || fs::write(&file, "mine\n").unwrap(),
        || lab.confirmed("local.apply", params.clone()).0.unwrap_err(),
    );
    mode(usual);
    assert_eq!(e.code, "journal_pending", "{e} {:?}", e.details);
    let details = e.details.unwrap();
    assert_eq!(
        details["paths"],
        json!(["~/.claude-desk/skills/fold/SKILL.md"])
    );
    assert_eq!(details["cause"]["code"], "io_error");
    assert!(details["rolled_back"].is_null());
    assert_eq!(fs::read(&file).unwrap(), b"mine\n");
    // Until then every change says the same.
    let again = lab.confirmed("local.apply", params.clone());
    assert_eq!(again.0.unwrap_err().code, "journal_pending");
    fs::write(&file, &old).unwrap();
    done(lab.confirmed("local.apply", params));
    assert_ne!(tree(&lab), was);
    assert!(fs::read_to_string(&file).unwrap().contains("two"));
}

/// Someone else changes a file before its turn: it is theirs and stays, everything written before
/// it goes back, and the answer names it. Nothing is left open.
#[test]
fn a_file_changed_before_its_turn_stays_and_the_rest_goes_back() {
    let check = |lab: &Lab, copy: &str, call: &dyn Fn() -> Value| {
        let copy = lab.home.join(copy);
        let (first, late) = (copy.join("lib/00.md"), copy.join("lib/29.md"));
        let mut was = tree(lab);
        let e = once_written(&first, || fs::write(&late, "mine\n").unwrap(), call);
        assert_eq!(e["code"], "external_change", "{e:#}");
        assert_eq!(e["details"]["rolled_back"], true, "{e:#}");
        let name = format!("~/{}", late.strip_prefix(&lab.home).unwrap().display());
        assert_eq!(e["details"]["kept"], json!([name]), "{e:#}");
        assert!(!e.to_string().contains(lab.home.to_str().unwrap()), "{e:#}");
        let mut now = tree(lab);
        assert_eq!(now.remove(&late).unwrap().1, b"mine\n");
        was.remove(&late);
        assert!(now == was);
        lab.ok("local.status", json!({}));
        fs::write(&late, "one").unwrap();
    };
    let lab = thirty(&[TARGET]);
    let apply = || lab.confirmed("local.apply", json!({ "target": TARGET }));
    check(&lab, ".claude-desk/skills/fold", &|| refused(apply()));
    done(apply());

    let lab = thirty(&TRIO);
    round(&lab);
    let accept = || decide(&lab, &fold("codex"), "accept");
    check(&lab, ".agents/skills/fold", &|| refused(accept()));
    done(accept());
    assert_eq!(text(&lab, ".agents/skills/fold/lib/29.md"), "two");
}

/// Neither forwards nor back: every file that can go back does, the answer and `local.status`
/// name the others, and the next round ends it as soon as they can be written again.
#[test]
fn files_that_cannot_go_back_are_named_until_they_can() {
    let lab = thirty(&[TARGET]);
    let copy = lab.home.join(".claude-desk/skills/fold");
    let files = || {
        let mut all = tree(&lab);
        all.retain(|path, _| path.starts_with(&copy));
        all
    };
    let was = files();
    let mode = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(copy.join("lib"), mode).unwrap();
    };
    let e = once_written(
        &copy.join("lib/15.md"),
        || mode(0o500),
        || refused(lab.confirmed("local.apply", json!({ "target": TARGET }))),
    );
    let named = |details: &Value| -> Vec<String> {
        let paths = details["paths"].as_array().unwrap().iter();
        paths.map(|p| p.as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(e["code"], "journal_pending", "{e:#}");
    let stuck = named(&e["details"]);
    assert!(stuck.len() > 15, "{stuck:?}");
    for path in &stuck {
        let file = lab.home.join(path.strip_prefix("~/").unwrap());
        assert!(file.starts_with(copy.join("lib")), "{path}");
        assert_eq!(fs::read(file).unwrap(), b"two", "{path}");
    }
    assert_eq!(e["details"]["stuck"][0]["code"], "io_error");
    assert_eq!(e["details"]["cause"]["code"], "io_error");
    assert!(e["details"]["rolled_back"].is_null());
    let skill = fs::read_to_string(copy.join("SKILL.md")).unwrap();
    assert!(skill.contains("one"), "the others are back");
    // Whoever only looks at the page reads the same, for as long as it is so.
    let last_error = || lab.ok("sync.status", json!({}))["last_error"].clone();
    let told = last_error();
    for part in ["code", "message", "details"] {
        assert_eq!(told[part], e[part], "{part}");
    }
    let status = lab.fail("local.status", json!({}), "journal_pending");
    let (mut open, mut stuck) = (named(&status.details.unwrap()), stuck);
    open.sort();
    stuck.sort();
    assert_eq!(open, stuck);
    lab.fail("sync.run", json!({}), "journal_pending");
    assert_eq!(last_error(), told);
    mode(0o700);
    // Meanwhile somebody changes one that is back already. What it was before is asked for, and
    // where that is; the new text would not do.
    fs::write(copy.join("SKILL.md"), "mine\n").unwrap();
    let e = lab.fail("sync.run", json!({}), "journal_pending");
    let details = e.details.unwrap();
    let name = "~/.claude-desk/skills/fold/SKILL.md";
    assert_eq!(details["paths"], json!([name]), "{details:#}");
    assert_eq!(last_error()["details"], details);
    let before = &details["before"][0];
    assert_eq!(
        (&before["path"], &before["was"]),
        (&json!(name), &json!("file"))
    );
    assert_eq!(before["mode"], "0644");
    let next = details["next"].as_str().unwrap();
    assert!(next.contains("what it was before that write"), "{next}");
    assert!(!details.to_string().contains("mine"), "{details:#}");
    let backup = before["backup"]
        .as_str()
        .unwrap()
        .strip_prefix("~/")
        .unwrap();
    let backup: Value = serde_json::from_str(&text(&lab, backup)).unwrap();
    assert!(!details
        .to_string()
        .contains(backup["data"]["content"].as_str().unwrap()));
    let kept: NodeState = serde_json::from_value(backup["data"].clone()).unwrap();
    let NodeState::File { content, .. } = kept else {
        panic!("{backup:#}");
    };
    fs::write(copy.join("SKILL.md"), content).unwrap();
    // It is taken back before the round, for which the new version waits like any other.
    round(&lab);
    assert_eq!(last_error(), Value::Null);
    let changed: Vec<_> = files()
        .into_iter()
        .filter(|(p, n)| was.get(p) != Some(n))
        .collect();
    assert!(
        changed.is_empty() && files().len() == was.len(),
        "{changed:?}"
    );
    assert_eq!(lab.ok("local.status", json!({}))["held_back"], Value::Null);
    done(decide(&lab, &fold(TARGET), "accept"));
    assert_eq!(fs::read(copy.join("lib/29.md")).unwrap(), b"two");
}

/// Git runs `command` while it writes `notes/house.md` in the library checkout.
fn while_checking_out(lab: &Lab, command: &str) {
    let staging = lab.staging();
    fs::create_dir_all(staging.join("info")).unwrap();
    fs::write(
        staging.join("info/attributes"),
        "notes/house.md filter=other\n",
    )
    .unwrap();
    let smudge = format!("sh -c '{command}; cat'");
    git(&staging, &["config", "filter.other.smudge", &smudge]);
}

/// The same for the library checkout: Git removed the old note and could not write either one.
#[test]
fn a_checkout_that_cannot_go_back_either() {
    let lab = house();
    apply(&lab, TARGET);
    let was = tree(&lab);
    while_checking_out(&lab, "chmod 500 notes");
    let body = note("House rules", "Label every folder.\n");
    let (_, call) = lab.previewed(
        "write",
        json!({"kind": "note", "id": "house", "content": body}),
    );
    let e = lab.ok("library.write", call)["apply"]["error"].clone();
    let file = lab.library().join("notes/house.md");
    assert_eq!(e["code"], "journal_pending", "{e:#}");
    assert_eq!(e["details"]["paths"], json!(["~/library/notes/house.md"]));
    assert!(!file.exists());
    lab.fail("local.status", json!({}), "journal_pending");
    assert!(tree(&lab) == was, "the agents' files are back");
    let notes = lab.library().join("notes");
    fs::set_permissions(notes, fs::Permissions::from_mode(0o755)).unwrap();
    while_checking_out(&lab, ":");
    round(&lab);
    lab.ok("local.status", json!({}));
    assert!(fs::read_to_string(&file).unwrap().contains("Label every"));
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("Label every folder"));
}

/// Git is killed in the middle of the checkout and leaves its lock there. Nobody has to look for
/// that file: the next round removes it and goes on, but not while a Git is at work in the library.
#[test]
fn a_git_that_is_killed() {
    let lab = house();
    apply(&lab, TARGET);
    let was = tree(&lab);
    let admin = lab.staging().join("worktrees/library");
    let lock = admin.join("index.lock");
    let write = |line: &str| {
        let body = note("House rules", line);
        let (_, call) = lab.previewed(
            "write",
            json!({"kind": "note", "id": "house", "content": body}),
        );
        lab.ok("library.write", call)["apply"]["error"].clone()
    };
    // Any Git in the library, whoever started it. This one waits for its input.
    let mut busy = std::process::Command::new("git")
        .args(["hash-object", "--stdin"])
        .current_dir(lab.library())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let locked = |details: &Value| {
        let file = lock.strip_prefix(&lab.home).unwrap().display();
        assert_eq!(details["paths"], json!([format!("~/{file}")]));
        assert_eq!(details["git"], json!([{"pid": busy.id(), "name": "git"}]));
        assert!(details["next"].as_str().unwrap().contains("`paths`"));
    };
    fs::write(&lock, "").unwrap();
    let e = write("Label every folder.\n");
    assert_eq!(e["code"], "git_failed", "{e:#}");
    assert_eq!(e["details"]["rolled_back"], true, "{e:#}");
    locked(&e["details"]);
    assert!(lock.exists());
    assert!(tree(&lab) == was);
    fs::remove_file(&lock).unwrap();

    while_checking_out(&lab, "kill -9 0");
    let e = write("Label every shelf.\n");
    assert_eq!(e["code"], "journal_pending", "{e:#}");
    fs::write(&lock, "").unwrap();
    let e = lab.batch("sync.run", json!({}));
    let e = serde_json::to_value(e.unwrap_err()).unwrap();
    assert_eq!(e["code"], "journal_pending", "{e:#}");
    locked(&e["details"]);
    assert!(lock.exists());
    drop(busy.stdin.take());
    busy.wait().unwrap();
    while_checking_out(&lab, ":");
    round(&lab);
    assert!(!lock.exists());
    lab.ok("local.status", json!({}));
    let file = fs::read_to_string(lab.library().join("notes/house.md")).unwrap();
    assert!(file.contains("Label every shelf"));
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("Label every shelf"));
}

/// The directory of the files being written goes away meanwhile, for good. Nobody says that it is
/// back as it was; one file moved aside, and what the write had changed there is named with its
/// backup. With that back in place everything goes on.
#[test]
fn a_directory_that_was_deleted_halfway() {
    let lab = thirty(&TRIO);
    round(&lab);
    let copy = lab.home.join(".agents/skills/fold");
    let (lib, gone) = (copy.join("lib"), lab.home.join("gone"));
    let was = tree(&lab);
    let accept = || decide(&lab, &fold("codex"), "accept");
    let e = once_written(
        &lib.join("15.md"),
        || fs::rename(&lib, &gone).unwrap(),
        || refused(accept()),
    );
    fs::remove_dir_all(&gone).unwrap();
    assert_eq!(e["code"], "journal_pending", "{e:#}");
    let details = &e["details"];
    assert!(details["rolled_back"].is_null(), "{details:#}");
    let name = "~/.agents/skills/fold/lib";
    assert_eq!(details["moved"], json!([name]), "{details:#}");
    let status = lab.fail("local.status", json!({}), "journal_pending");
    let aside = "~/.config/continuo/state/writer/places.json";
    for details in [details, &status.details.unwrap()] {
        assert_eq!(details["aside"], aside, "{details:#}");
        let next = details["next"].as_str().unwrap();
        assert!(next.contains("`aside`"), "{next}");
    }
    let at = |name: &str| lab.home.join(name.strip_prefix("~/").unwrap());
    fs::rename(at(aside), lab.home.join("aside.json")).unwrap();

    let e = lab.fail("sync.run", json!({}), "journal_pending");
    let details = e.details.unwrap();
    assert_eq!(details["moved"], json!([]), "{details:#}");
    assert!(details["aside"].is_null());
    let mut before = details["before"].as_array().unwrap().clone();
    before.sort_by_key(|row| row["path"].as_str().unwrap().to_owned());
    for row in &before {
        let path = at(row["path"].as_str().unwrap());
        assert!(path.starts_with(&lib), "{row}");
        if row["was"] == "directory" {
            fs::create_dir(&path).unwrap();
        } else {
            assert_eq!(
                (&row["was"], &row["mode"]),
                (&json!("file"), &json!("0644"))
            );
            fs::write(&path, "one").unwrap();
        }
    }
    round(&lab);
    // What the write never came to is gone like any file somebody deletes.
    let status = lab.ok("local.status", json!({}));
    assert!(status.to_string().contains("\"deleted\""), "{status:#}");
    for (path, (_, bytes)) in &was {
        if !path.is_dir() && !path.ends_with("effective.json") {
            assert!(!path.exists() || fs::read(path).unwrap() == *bytes);
            if path.starts_with(&lib) {
                fs::write(path, bytes).unwrap();
            }
        }
    }
    done(accept());
    assert_eq!(text(&lab, ".agents/skills/fold/lib/29.md"), "two");
}
