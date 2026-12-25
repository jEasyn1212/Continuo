//! What `local.receipts` lists: it works no preview out, so what it leaves out it has to know
//! from the records and the files alone.
use super::*;

fn rounds(lab: &Lab) -> Vec<String> {
    let list = lab.ok("local.receipts", json!({}));
    let rows = list["receipts"].as_array().unwrap().iter();
    rows.filter(|r| r["kind"] == "round")
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The shared text, with two lines far enough apart to be edited one by one.
fn text_of(lines: [&str; 2]) -> String {
    let body = format!("{}\n\nKeep the scissors dry.\n\n{}\n", lines[0], lines[1]);
    note("House rules", &body)
}

fn write(lab: &Lab, lines: [&str; 2]) {
    let version = lab.read("note", "house")["version"].clone();
    let entry = json!({
        "kind": "note", "id": "house", "content": text_of(lines), "expected": version,
    });
    let done = lab.ok("library.write", entry);
    assert!(done["apply"]["record"].is_string(), "{done:#}");
}

/// A round is listed exactly while its preview succeeds, over all seven landings.
#[test]
fn a_round_is_listed_while_it_can_be_taken_back() {
    let lab = house();
    let before = text_of(["Fold twice.", "Press flat."]);
    lab.reviewed(&[("notes/house.md", before.as_bytes(), false)]);
    for target in LANDINGS {
        apply(&lab, target);
    }
    assert_eq!(rounds(&lab), Vec::<String>::new());

    write(&lab, ["Fold once.", "Press flat."]);
    let first = rounds(&lab);
    assert_eq!(first.len(), 1);
    // Another line: both can still go back.
    write(&lab, ["Fold once.", "Press hard."]);
    let both = rounds(&lab);
    assert_eq!((both.len(), &both[1]), (2, &first[0]));
    for id in &both {
        let preview = lab.ok("local.rollback_preview", json!({ "receipt": id }));
        assert_eq!(preview["receipt"], id.as_str());
    }
    // The same line again: the first one would have to guess.
    write(&lab, ["Fold never.", "Press hard."]);
    let now = rounds(&lab);
    assert_eq!((now.len(), &now[1]), (2, &both[0]));
    lab.fail(
        "local.rollback_preview",
        json!({ "receipt": first[0] }),
        "blocked",
    );

    // Edited by hand in one landing: none of them goes back until that is undone. Text the
    // person has around the managed one is theirs.
    let native = lab.home.join(SHARED[0]);
    let text = fs::read_to_string(&native).unwrap();
    fs::write(&native, format!("{text}\nMine.\n")).unwrap();
    assert_eq!(rounds(&lab), now);
    fs::write(&native, text.replace("Fold never.", "Fold always.")).unwrap();
    assert_eq!(rounds(&lab), Vec::<String>::new());
    lab.fail(
        "local.rollback_preview",
        json!({ "receipt": now[0] }),
        "external_change",
    );
    fs::write(&native, text).unwrap();
    assert_eq!(rounds(&lab), now);
}

/// What was stored before one write is gone, or only half of it is there. The list is read all
/// the same: that write says so when somebody opens it, and the others go back as before.
#[test]
fn a_lost_backup_stops_only_the_writes_that_need_it() {
    let lab = house();
    let done: Vec<String> = ["claude-desk", "claude-trip", "hermes-trip"]
        .iter()
        .map(|target| apply(&lab, target)["receipt"].as_str().unwrap().to_owned())
        .collect();
    let listed = || lab.ok("local.receipts", json!({}));
    let all = listed();
    let rows = all["receipts"].as_array().unwrap().iter();
    let ids: Vec<&str> = rows.map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [&done[2], &done[1], &done[0]]);

    let last = |name: &str| name.starts_with("backup-") && name.contains(&done[2]);
    let stored = fs::read_dir(lab.home.join(".config/continuo/state/writer")).unwrap();
    let kept: Vec<(PathBuf, Vec<u8>)> = stored
        .map(|e| e.unwrap().path())
        .filter(|p| last(p.file_name().unwrap().to_str().unwrap()))
        .map(|p| (p.clone(), fs::read(&p).unwrap()))
        .collect();
    assert!(!kept.is_empty());
    for half in [false, true] {
        for (path, bytes) in &kept {
            match half {
                true => fs::write(path, &bytes[..bytes.len() / 2]).unwrap(),
                false => fs::remove_file(path).unwrap(),
            }
        }
        // The same rows: nothing about the others is in doubt.
        assert_eq!(listed(), all, "half {half}");
        let open = json!({ "receipt": done[2] });
        let e = lab.fail("local.rollback_preview", open.clone(), "io");
        assert!(e.message.contains("备份丢了或者不完整"), "{e}");
        assert!(e.message.contains("local.apply"), "{e}");
        assert_eq!(e.details.unwrap()["reason"], "backup_lost");
        let (refused, asked) = lab.confirmed("local.rollback", open);
        assert_eq!(refused.unwrap_err().code, "io");
        assert!(asked.is_empty(), "nobody is asked about it");
        lab.ok("local.rollback_preview", json!({ "receipt": done[0] }));
    }
    let first = json!({ "receipt": done[0] });
    super::done(lab.confirmed("local.rollback", first));
    let native = fs::read_to_string(lab.home.join(SHARED[0])).unwrap();
    assert_eq!(native, "# Desk\n");
}
