//! The connections that load code from the library checkout are decided together (§12.16): with
//! what keeps the checkout from going along, and with what is refused or taken back later.
use super::{
    at_once::{all_of, asked, changes, checkout, goes, named},
    decide::{decide, round, waiting, LEDGER},
    halfway::tree,
    one_code::{ledger, odd, save, server, trio, SERVER, TRIO},
    *,
};
use continuo_core::v2::{
    contract::{Changeset, LocalPaths, PathGuard, TxLock},
    effective::Ledger,
    effects::EntryKey,
    writer::Writer,
};
use std::{collections::BTreeSet, os::unix::fs::PermissionsExt};

fn code(lab: &Lab, n: u32) {
    save(
        lab,
        "skill",
        "tool",
        Some("server.py"),
        &format!("n = {n}\n"),
    )
    .unwrap();
}

fn runs(lab: &Lab) -> String {
    fs::read_to_string(lab.library().join(SERVER)).unwrap()
}

/// All of what one change of library code stopped.
fn all(lab: &Lab) -> Vec<Value> {
    asked(lab).into_values().collect()
}

fn whole(ids: &[&str]) -> BTreeSet<String> {
    let of = |t: &&str| {
        ids.iter()
            .map(|id| format!("{t}:mcp:{id}"))
            .collect::<Vec<_>>()
    };
    TRIO.iter().flat_map(of).collect()
}

/// What agents read, what is on record and where the checkout is.
fn state(lab: &Lab) -> (impl PartialEq, String, String) {
    (tree(lab), checkout(lab), runs(lab))
}

fn right(lab: &Lab) {
    assert_eq!(odd(lab), Vec::<String>::new());
}

fn declined(lab: &Lab) -> Value {
    lab.ok("sync.held", json!({}))["declined"].clone()
}

/// A file somebody left in the way of the checkout stops all of it, and is named.
#[test]
fn a_checkout_that_cannot_go_along_accepts_nothing() {
    let lab = trio();
    code(&lab, 1);
    let mine = lab.library().join(SERVER);
    fs::write(&mine, "mine = 1\n").unwrap();
    let was = state(&lab);
    let items = all(&lab);
    let (e, shown) = all_of(&lab, items.clone(), "accept");
    let e = e.unwrap_err();
    assert!(shown.is_empty());
    assert_eq!(e.code, "blocked", "{e}");
    let details = e.details.unwrap();
    let holding = details["holding"].as_array().unwrap();
    assert_eq!(holding.len(), 1, "{details:#}");
    assert_eq!(holding[0]["path"], format!("~/library/{SERVER}"));
    assert!(holding[0]["reason"].as_str().unwrap().contains("没提交"));
    assert!(details["next"].as_str().unwrap().contains("`holding`"));
    assert!(state(&lab) == was);
    assert_eq!(all(&lab), items);
    assert_eq!(fs::read(&mine).unwrap(), b"mine = 1\n");

    fs::write(&mine, "zero = 0\n").unwrap();
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(runs(&lab), "n = 1\n");
    right(&lab);
}

/// One of them cannot be looked at now: the code stays as it is for all of them, and the answer
/// says which one that is and what helps. Nobody has to decide anything twice.
#[test]
fn one_that_cannot_be_read_stops_all_of_them() {
    let lab = trio();
    let mode = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(lab.home.join(".codex"), mode).unwrap();
    };
    let was = (checkout(&lab), text(&lab, LEDGER));
    code(&lab, 1);
    mode(0);
    // Whether a round has seen it yet or not.
    let refused = |seen: bool| {
        let (e, shown) = all_of(&lab, all(&lab), "accept");
        let e = e.unwrap_err();
        assert!(shown.is_empty());
        assert_eq!(e.code, "blocked", "{e} {:?}", e.details);
        let details = e.details.unwrap();
        assert!(details.to_string().contains("没有权限读这个目录"));
        assert!(!details.to_string().contains(lab.home.to_str().unwrap()));
        if seen {
            let item = details["item"].as_str().unwrap();
            assert!(item.starts_with("codex:mcp:"), "{details:#}");
            assert_eq!(details["holding"][0]["item"], item, "{details:#}");
            let why = &details["holding"][0]["reason"];
            assert!(why.as_str().unwrap().starts_with("~/.codex："), "{why}");
        }
        assert_eq!(
            (checkout(&lab), runs(&lab)),
            (was.0.clone(), "zero = 0\n".into())
        );
    };
    refused(false);
    round(&lab);
    let held = lab.ok("sync.held", json!({}))["held"].clone();
    for h in held.as_array().unwrap() {
        let place = &h["unreachable"]["path"];
        let codex = h["key"]["target"] == "codex";
        assert_eq!(place == "~/.codex", codex, "{h:#}");
    }
    refused(true);
    mode(0o700);
    round(&lab);
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(runs(&lab), "n = 1\n");
    right(&lab);
}

/// The files, the approvals and the checkout go back in one step, and that code is not asked
/// about again until the person wants it: again all of it, not a part.
#[test]
fn it_is_taken_back_whole() {
    let lab = trio();
    let (old, was) = (checkout(&lab), ledger(&lab)["landings"].clone());
    code(&lab, 1);
    let new = lab.head();
    let record = done(all_of(&lab, all(&lab), "accept"))["record"].clone();
    assert_eq!(
        (checkout(&lab), runs(&lab)),
        (new.clone(), "n = 1\n".into())
    );
    right(&lab);

    let (result, shown) = lab.confirmed("sync.undo_apply", json!({ "record": record }));
    let line = goes("退回", &new, &old);
    assert!(shown[0].summary.contains(&line), "{:#?}", shown[0].summary);
    done((result, shown));
    assert_eq!(
        (checkout(&lab), runs(&lab)),
        (old.clone(), "zero = 0\n".into())
    );
    assert_eq!(ledger(&lab)["landings"], was);
    right(&lab);
    for _ in 0..2 {
        assert!(waiting(&lab).is_empty());
        let list = declined(&lab);
        assert_eq!(list.as_array().unwrap().len(), 1, "{list:#}");
        assert_eq!(
            (&list[0]["by"], &list[0]["record"]),
            (&json!("undo"), &record)
        );
        round(&lab);
    }

    let row = declined(&lab)[0].clone();
    let mut part = row["items"].as_array().unwrap().clone();
    let last = part.pop().unwrap();
    let (e, shown) = lab.confirmed("sync.unpin", json!({ "items": part }));
    let e = e.unwrap_err();
    assert!(shown.is_empty());
    assert_eq!(e.code, "invalid_params", "{e}");
    let details = e.details.unwrap();
    assert_eq!(details["missing"], json!([last["item"]]));
    assert_eq!(details["together"], row["items"]);
    let one = json!({"item": last["item"], "version": last["version"]});
    let e = lab.confirmed("sync.unpin", one).0.unwrap_err();
    assert_eq!(e.code, "invalid_params", "{e}");
    let mut stale = row["items"].clone();
    stale[0]["version"] = json!("0".repeat(64));
    let e = lab
        .confirmed("sync.unpin", json!({ "items": stale }))
        .0
        .unwrap_err();
    assert_eq!(e.code, "plan_changed", "{e}");

    let (again, shown) = lab.confirmed("sync.unpin", json!({"items": row["items"]}));
    assert_eq!(shown.len(), 1);
    let again = again.unwrap();
    assert_eq!(named(&again["items"]), whole(&["crane", "kite"]));
    assert_eq!(again["code_changes"], changes(&lab));
    assert_eq!(declined(&lab), json!([]));
    assert_eq!((checkout(&lab), all(&lab).len()), (old, 6));
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!((checkout(&lab), runs(&lab)), (new, "n = 1\n".into()));
    right(&lab);
}

/// A connection that came later runs the new code. Taking the older decision back would change
/// what it runs, so nothing goes back until that one does.
#[test]
fn what_came_later_keeps_the_new_code() {
    let lab = trio();
    code(&lab, 1);
    let first = done(all_of(&lab, all(&lab), "accept"))["record"].clone();
    let boat = server("npx", "\"paper-boat\"");
    let set = "title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\"]\nmcp = [\"boat\", \"crane\", \"kite\", \"press\"]\n";
    lab.landed(&[
        ("mcp/boat.toml", boat.as_bytes(), false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    round(&lab);
    let later = done(decide(&lab, "claude-trip:mcp:boat", "accept"))["record"].clone();
    let was = state(&lab);
    let undo = |record: &Value| lab.confirmed("sync.undo_apply", json!({ "record": record }));
    let (e, shown) = undo(&first);
    let e = e.unwrap_err();
    assert!(shown.is_empty());
    assert_eq!(e.code, "blocked", "{e}");
    let details = e.details.unwrap();
    assert_eq!(
        details["holding"][0]["item"], "claude-trip:mcp:boat",
        "{details:#}"
    );
    let row = &details["first"][0];
    let boat = json!(["claude-trip:mcp:boat"]);
    assert_eq!(
        (&row["kind"], &row["record"], &row["items"]),
        (&json!("round"), &later, &boat),
        "{details:#}"
    );
    assert!(details["next"]
        .as_str()
        .unwrap()
        .contains("sync.undo_apply"));
    assert!(state(&lab) == was);
    right(&lab);
    done(undo(&later));
    right(&lab);
    done(undo(&first));
    assert_eq!(runs(&lab), "zero = 0\n");
    right(&lab);
}

/// Refused code stays in sight without being asked about: in `sync.held` with what it takes to
/// decide again, in `sync.status` without library text. A connection that changes meanwhile is
/// asked about with the code that stayed.
#[test]
fn refused_code_stays_in_sight() {
    let lab = trio();
    let old = checkout(&lab);
    code(&lab, 1);
    let (result, shown) = all_of(&lab, all(&lab), "revoke");
    let stays = format!("（版本 {}）", &old[..12]);
    assert!(shown[0].summary.last().unwrap().ends_with(&stays));
    done((result, shown));
    let list = lab.ok("sync.held", json!({}));
    assert_eq!(
        (&list["held"], &list["code_changes"]),
        (&json!([]), &json!([]))
    );
    let row = &list["declined"][0];
    assert_eq!(list["declined"].as_array().unwrap().len(), 1);
    let both = whole(&["crane", "kite"]);
    let items: Vec<&Value> = row["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["item"])
        .collect();
    assert_eq!(named(&json!(items)), both);
    assert_eq!(row["together"], json!([both]));
    assert_eq!(row["connections"], json!(["crane", "kite"]));
    assert_eq!(row["files"], json!({"total": 1, "paths": [SERVER]}));
    assert_eq!(
        (&row["by"], &row["record"]),
        (&json!("revoke"), &Value::Null)
    );
    assert!(row["at"].as_u64().unwrap() > 0);
    let status = lab.ok("sync.status", json!({}));
    assert_eq!(status["held"], json!([]));
    let said = &status["declined"][0];
    assert_eq!(
        (&said["together"], &said["at"]),
        (&row["together"], &row["at"])
    );
    assert!(said["files"].is_null() && said["items"][0]["version"].is_null());
    right(&lab);

    // Another definition is asked about alone, says which code it gets, and gets that.
    let crane = server("python3", &format!("\"{SERVER}\", \"--quick\""));
    save(&lab, "mcp", "crane", None, &crane).unwrap();
    assert_eq!(changes(&lab), json!([]));
    let of = |t: &str| format!("{t}:mcp:crane");
    let waits: BTreeSet<String> = waiting(&lab).into_keys().collect();
    assert_eq!(waits, TRIO.iter().map(|t| of(t)).collect());
    let (result, shown) = decide(&lab, &of("codex"), "accept");
    let line =
        format!("从知识库目录加载代码的连接跑那里现在的代码{stays}，不是知识库里更新的那一版");
    assert!(shown[0].summary.contains(&line), "{:#?}", shown[0].summary);
    done((result, shown));
    assert_eq!(
        (checkout(&lab), runs(&lab)),
        (old.clone(), "zero = 0\n".into())
    );
    let commits = &ledger(&lab)["landings"]["codex"]["commits"];
    assert_eq!(commits["mcp:crane"], old.as_str());
    right(&lab);
    round(&lab);
    assert_eq!(named(&json!(declined(&lab)[0]["together"][0])), both);
    right(&lab);

    // With the code of before in the library there is nothing left to say about it.
    save(&lab, "skill", "tool", Some("server.py"), "zero = 0\n").unwrap();
    assert_eq!(declined(&lab), json!([]));
    assert_eq!(lab.ok("sync.status", json!({}))["declined"], json!([]));
    right(&lab);
    // Other code is asked about again, also after the same was refused.
    code(&lab, 2);
    assert_eq!(asked(&lab).len(), 6);
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(runs(&lab), "n = 2\n");
    right(&lab);
}

/// What the pages say while the code there waits, or was refused, is what helps, and names only
/// what keeps the library: another entry the person kept at its version has nothing to do with it.
#[test]
fn what_keeps_the_library_says_what_helps() {
    let lab = trio();
    let command = note("House rules", &format!("{HOUSE}!`paper-date`\n"));
    lab.landed(&[("notes/house.md", command.as_bytes(), false)]);
    round(&lab);
    for item in waiting(&lab).into_keys() {
        done(decide(&lab, &item, "revoke"));
    }
    assert!(lab.ok("local.status", json!({}))["held_back"].is_null());

    let six = whole(&["crane", "kite"]);
    let says = |yes: &[&str], no: &str| {
        let status = lab.ok("local.status", json!({}))["held_back"].clone();
        let layouts = lab.ok("layout.list", json!({}))["held_back"].clone();
        let to = json!({"layout": "default"});
        let refused = lab.fail("layout.preview_switch", to, "blocked");
        for back in [status, layouts, refused.details.unwrap()] {
            assert_eq!(named(&back["items"]), six, "{back:#}");
            let next = back["next"].as_str().unwrap();
            for part in yes {
                assert!(next.contains(part), "{part}: {next}");
            }
            assert!(!next.contains(no), "{next}");
        }
    };
    code(&lab, 1);
    says(
        &["6 个连接", "一起接受，或者一起不要", "`code_changes`"],
        "sync.unpin",
    );
    done(all_of(&lab, all(&lab), "revoke"));
    round(&lab);
    says(
        &["6 个连接", "「还在用旧代码」", "「重新决定」", "`declined`"],
        "sync.decide",
    );

    // One of them alone is refused, as it says; all of them are asked about again.
    let rows = declined(&lab)[0]["items"].clone();
    let one = lab.confirmed("sync.unpin", rows[0].clone()).0.unwrap_err();
    assert_eq!(one.details.unwrap()["together"], rows);
    done(lab.confirmed("sync.unpin", json!({"items": rows})));
    says(&["一起接受，或者一起不要"], "sync.unpin");
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(runs(&lab), "n = 1\n");
    assert!(lab.ok("local.status", json!({}))["held_back"].is_null());
    right(&lab);
}

/// An earlier version let some of them go to the new code by themselves, while the checkout
/// stayed for the rest. The next round puts them with the others again.
#[test]
fn what_an_earlier_version_accepted_alone() {
    let lab = trio();
    let old = checkout(&lab);
    code(&lab, 1);
    let mixed = || {
        let home = lab.home.canonicalize().unwrap();
        let paths = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let writer = Writer::new(&paths);
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        let loaded = Ledger::load(&paths, &writer).unwrap();
        let mut next = loaded.ledger.clone();
        let accepted = |k: &EntryKey| k.target == "codex" && k.id == "crane";
        next.held.retain(|h| !accepted(&h.key));
        let landing = next.landings.get_mut("codex").unwrap();
        landing.commits.insert("mcp:crane".into(), lab.head());
        let changes = Changeset {
            changes: vec![next.change(&paths, &loaded.node).unwrap()],
            ..Changeset::default()
        };
        writer.apply(&lock, &changes).unwrap();
    };
    mixed();
    assert!(!odd(&lab).is_empty());
    round(&lab);
    right(&lab);
    assert_eq!(asked(&lab).len(), 6);
    let was = text(&lab, LEDGER);
    round(&lab);
    assert_eq!(text(&lab, LEDGER), was);
    done(all_of(&lab, all(&lab), "revoke"));
    right(&lab);
    assert_eq!((checkout(&lab), runs(&lab)), (old, "zero = 0\n".into()));
    let row = declined(&lab)[0].clone();
    done(lab.confirmed("sync.unpin", json!({"items": row["items"]})));
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(runs(&lab), "n = 1\n");
    right(&lab);
}

/// Whichever way the library gets other code, the checkout waits for the person: an import commits
/// it here, a page saves it, another device sends it.
#[test]
fn nothing_brings_other_code_in_undecided() {
    let import = |lab: &Lab| {
        let mut params = json!({"sources": [{"agent": "claude-code", "root": "~/.claude"}]});
        let found = lab.ok("import.batch_preview", params.clone());
        let rows = found["items"].as_array().unwrap().iter();
        let wave = rows.into_iter().find(|row| row["id"] == "wave").unwrap();
        params["choices"] = json!({});
        params["choices"][wave["key"].as_str().unwrap()] = json!({"id": "wave", "set": "common"});
        let preview = lab.ok("import.batch_preview", params.clone());
        params["preview"] = preview["digest"].clone();
        done(lab.confirmed("import.batch_commit", params));
    };
    let page = |lab: &Lab| code(lab, 1);
    let sent = |lab: &Lab| {
        lab.landed(&[(SERVER, b"n = 1\n", false)]);
    };
    let ways: [(&str, &dyn Fn(&Lab)); 3] = [("import", &import), ("page", &page), ("sent", &sent)];
    for (way, act) in ways {
        let lab = trio();
        let wave = lab.home.join(".claude/skills/wave");
        fs::create_dir_all(wave.join("scripts")).unwrap();
        fs::write(wave.join("SKILL.md"), FOLD.replace("fold", "wave")).unwrap();
        fs::write(wave.join("scripts/run.sh"), "#!/bin/sh\necho wave\n").unwrap();
        let (old, was) = (checkout(&lab), text(&lab, LEDGER));
        act(&lab);
        assert_ne!(lab.head(), old, "{way}");
        assert_eq!(checkout(&lab), old, "{way}");
        assert!(!lab.library().join("skills/wave").exists(), "{way}");
        let commits = |ledger: &str| {
            let ledger: Value = serde_json::from_str(ledger).unwrap();
            let of = |t: &&str| ledger["landings"][*t]["commits"]["mcp:crane"].clone();
            TRIO.iter().map(of).collect::<Vec<_>>()
        };
        assert_eq!(commits(&text(&lab, LEDGER)), commits(&was), "{way}");
        round(&lab);
        right(&lab);
        assert_eq!(checkout(&lab), old, "{way}");
        let mut waits = asked(&lab);
        waits.retain(|k, _| k.contains(":mcp:"));
        assert_eq!(
            waits.into_keys().collect::<BTreeSet<_>>(),
            whole(&["crane", "kite"]),
            "{way}"
        );
        done(all_of(&lab, all(&lab), "accept"));
        assert_eq!(checkout(&lab), lab.head(), "{way}");
        right(&lab);
    }
}
