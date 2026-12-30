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

/// Copies go when their time is over. A write that needs one of them is not offered any more, and
/// that includes the write before it: what that one left in the ledger is read from the next.
/// Named, it says so. The others are none the worse.
#[test]
fn writes_whose_backup_was_cleared_after_its_time_leave_the_list() {
    let lab = house();
    let done: Vec<String> = ["claude-desk", "claude-trip", "hermes-trip"]
        .iter()
        .map(|target| apply(&lab, target)["receipt"].as_str().unwrap().to_owned())
        .collect();
    let listed = || -> Vec<(String, bool)> {
        let list = lab.ok("local.receipts", json!({}));
        let rows = list["receipts"].as_array().unwrap().iter();
        rows.map(|r| {
            let id = r["id"].as_str().unwrap().to_owned();
            (id, r["latest"].as_bool().unwrap())
        })
        .collect()
    };
    let row = |n: usize, latest: bool| (done[n].clone(), latest);
    let state = lab.home.join(".config/continuo/state/writer");
    let files = |start: &str, id: &str| -> Vec<PathBuf> {
        let all = fs::read_dir(&state).unwrap().map(|e| e.unwrap().path());
        let of = |p: &PathBuf| {
            let name = p.file_name().unwrap().to_str().unwrap();
            name.starts_with(start) && name.contains(id)
        };
        all.filter(of).collect()
    };
    let age = |id: &str, days: u64| {
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 24 * 3600);
        for path in files("receipt-", id) {
            fs::File::open(path).unwrap().set_modified(then).unwrap();
        }
    };
    // Old alone is nothing: the copies are there.
    age(&done[0], 40);
    age(&done[1], 31);
    let all = [row(2, true), row(1, false), row(0, false)];
    assert_eq!(listed(), all);

    for path in files("backup-", &done[1]) {
        fs::remove_file(path).unwrap();
    }
    assert_eq!(listed(), [row(2, true)]);
    for id in &done[..2] {
        let named = json!({ "receipt": id });
        let e = lab.fail("local.rollback_preview", named.clone(), "not_found");
        assert!(e.message.contains("备份已经到期"), "{e}");
        assert_eq!(e.details.unwrap()["reason"], "backup_expired");
        let (refused, asked) = lab.confirmed("local.rollback", named);
        assert_eq!(refused.unwrap_err().code, "not_found");
        assert!(asked.is_empty(), "nobody is asked about it");
    }
    // The newest goes back, and then there is none to pick.
    super::done(lab.confirmed("local.rollback", json!({})));
    assert_eq!(listed(), []);
    lab.fail("local.rollback_preview", json!({}), "not_found");

    // The same copies missing before their time are lost, not cleared: both writes say so.
    age(&done[0], 29);
    age(&done[1], 29);
    assert_eq!(listed(), [row(1, true), row(0, false)]);
    let e = lab.fail("local.rollback_preview", json!({}), "io_error");
    assert_eq!(e.details.unwrap()["reason"], "backup_lost");
}

/// What was stored before one write is gone, or only half of it is there. The list is read all
/// the same, except for the reasons on the two writes that use this copy of the ledger.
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
    for half in [true, false] {
        for (path, bytes) in &kept {
            match half {
                true => fs::write(path, &bytes[..bytes.len() / 2]).unwrap(),
                false => fs::remove_file(path).unwrap(),
            }
        }
        // The last write needs its before-image and the previous write needs that
        // same ledger as its after-image. Only those two acquire a reason in the list.
        let mut expected = all.clone();
        for (row, id) in [&done[2], &done[1]].into_iter().enumerate() {
            let open = json!({ "receipt": id });
            let e = lab.fail("local.rollback_preview", open.clone(), "io_error");
            assert!(e.message.contains("备份丢了或者不完整"), "{e}");
            assert!(e.message.contains("local.apply"), "{e}");
            assert_eq!(e.details.unwrap()["reason"], "backup_lost");
            expected["receipts"][row]["unavailable"] = json!(e.message);
            let (refused, asked) = lab.confirmed("local.rollback", open);
            assert_eq!(refused.unwrap_err().code, "io_error");
            assert!(asked.is_empty(), "nobody is asked about it");
        }
        assert_eq!(listed(), expected, "half {half}");
        lab.ok("local.rollback_preview", json!({ "receipt": done[0] }));
    }
    let first = json!({ "receipt": done[0] });
    super::done(lab.confirmed("local.rollback", first));
    let native = fs::read_to_string(lab.home.join(SHARED[0])).unwrap();
    assert_eq!(native, "# Desk\n");
}
