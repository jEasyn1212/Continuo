//! A write that fails after some of its files are in place puts them back before it answers, so
//! no agent reads half of two versions until the next call (§12.16).
use super::{
    decide::{decide, fold, round, waiting, LEDGER},
    install::{folded, install},
    *,
};
use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    thread,
    time::{Duration, Instant},
};

const TRIO: [&str; 3] = ["codex", "codex/work", "codex/personal"];
const TARGET: &str = "claude-desk";

/// Everything the agents read and what this machine has on record, with permissions.
fn tree(lab: &Lab) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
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
const RECORD: &str = ".config/continuo";

/// Runs `call` while nothing can be written in `dir`, which it reaches after other files: it
/// fails, and everything is as it was by the time it answers.
fn stopped(lab: &Lab, dir: &str, call: impl FnOnce() -> Value) -> Value {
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

fn refused(out: (Result<Value, Error>, Vec<ConfirmationRequest>)) -> Value {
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

/// Someone else writes into a file that is already in place, so it cannot go back: the answer
/// says which file that is, and nothing else moves until it is dealt with.
#[test]
fn a_file_that_cannot_go_back_is_named() {
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    let parts: Vec<_> = (0..80)
        .map(|n| format!("skills/fold/lib/{n:02}.md"))
        .collect();
    let said = |text: &str| {
        versions(&lab, text);
        let files: Vec<_> = parts
            .iter()
            .map(|path| (path.as_str(), text.as_bytes(), false))
            .collect();
        lab.reviewed(&files);
    };
    said("one");
    apply(&lab, TARGET);
    said("two");
    let was = tree(&lab);
    let file = lab.home.join(".claude-desk/skills/fold/SKILL.md");
    let record = lab.home.join(RECORD);
    let usual = fs::metadata(&record).unwrap().permissions().mode();
    let mode = |mode| fs::set_permissions(&record, fs::Permissions::from_mode(mode)).unwrap();
    let later = lab.home.join(".claude-desk/skills/fold/lib/40.md");
    let old = fs::read(&file).unwrap();
    mode(0o500);
    let e = thread::scope(|s| {
        s.spawn(|| {
            let start = Instant::now();
            // Half of the way there.
            while fs::read_to_string(&later).unwrap() != "two" {
                assert!(start.elapsed() < Duration::from_secs(120));
                thread::sleep(Duration::from_millis(1));
            }
            fs::write(&file, "mine\n").unwrap();
        });
        let params = json!({ "target": TARGET });
        lab.confirmed("local.apply", params).0.unwrap_err()
    });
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
    let again = lab.confirmed("local.apply", json!({ "target": TARGET }));
    assert_eq!(again.0.unwrap_err().code, "journal_pending");
    fs::write(&file, &old).unwrap();
    done(lab.confirmed("local.apply", json!({ "target": TARGET })));
    assert_ne!(tree(&lab), was);
    assert!(fs::read_to_string(&file).unwrap().contains("two"));
}
