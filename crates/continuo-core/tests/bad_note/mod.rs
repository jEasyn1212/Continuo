//! A note whose head cannot be read, pushed by somebody who does not use Continuo for it (an edit
//! on the web). It waits by itself: this machine goes on with the version it has, everything else
//! arrives, and once the note is corrected nothing in the history is in the way.
use super::*;
use sha2::{Digest, Sha256};

const HABITS: &str = "notes/habits.md";
const COMMON: &str = "sets/common.toml";
const GOOD: &str = "---\ntitle: Habits\n---\nFold twice.\n";
const BAD: &str = "---\ntitle: Habits: paper\n---\nFold thrice.\n";
const FIXED: &str = "---\ntitle: \"Habits: paper\"\n---\nFold thrice.\n";
const ITEM: &str = "claude-code:always:habits";

/// One commit on the private repository, made the way a web page makes one.
pub(crate) fn web(a: &Device, files: &[(&str, Option<&str>)]) -> String {
    let files: Vec<_> = (files.iter())
        .map(|(path, text)| (*path, text.map(|t| ("100644", t.as_bytes()))))
        .collect();
    web_files(a, &files, "Update a note")
}

/// (path, (mode, content)), without the latter to take the file away.
pub(crate) type File<'a> = (&'a str, Option<(&'a str, &'a [u8])>);

pub(crate) fn web_files(a: &Device, files: &[File], message: &str) -> String {
    let dir = a.remote();
    let parent = git(&dir, &["rev-parse", "main"], None);
    git(&dir, &["read-tree", &parent], None);
    for (path, file) in files {
        let row = match file {
            Some((mode, bytes)) => {
                let write = ["hash-object", "-w", "--stdin", "--no-filters"];
                let oid = git(&dir, &write, Some(bytes));
                format!("{mode} {oid}\t{path}\n")
            }
            None => format!("0 {}\t{path}\n", "0".repeat(parent.len())),
        };
        let update = ["update-index", "--index-info"];
        git(&dir, &update, Some(row.as_bytes()));
    }
    let tree = git(&dir, &["write-tree"], None);
    let out = std::process::Command::new("git")
        .current_dir(&dir)
        .args(["commit-tree", &tree, "-p", &parent, "-m", message])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_NAME"), "web")))
        .envs(
            ["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_EMAIL"), "web@example.invalid")),
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let new = String::from_utf8(out.stdout).unwrap().trim().to_owned();
    let main = ["update-ref", "refs/heads/main", &new, &parent];
    git(&dir, &main, None);
    new
}

/// Two machines with `habits` in front of the text they imported.
fn pair() -> (Device, Device) {
    let (a, b) = Device::sync_pair();
    let set = "always = [\"habits\", \"claude-code-instructions\"]\n";
    web(&a, &[(HABITS, Some(GOOD)), (COMMON, Some(set))]);
    for d in [&a, &b] {
        d.timed().unwrap();
        assert_eq!(d.says(), ["twice", "pencil"]);
        assert_eq!(d.waits(), Vec::<String>::new());
    }
    (a, b)
}

impl Device {
    pub(crate) fn ok(&self, m: &str, p: Value) -> Value {
        self.call(m, p)
            .unwrap_or_else(|e| panic!("{m}: {e} {:?}", e.details))
    }

    /// The words that tell the versions apart, in the order Continuo wrote them.
    pub(crate) fn says(&self) -> Vec<&'static str> {
        let text = self.instructions();
        let text = text.split_once("continuo:start").unwrap().1;
        let words = ["twice", "thrice", "pencil", "ink", "Quietly"];
        let mut found: Vec<_> = words
            .into_iter()
            .flat_map(|w| text.match_indices(w).map(move |(at, _)| (at, w)))
            .collect();
        found.sort();
        found.into_iter().map(|(_, w)| w).collect()
    }

    pub(crate) fn waits(&self) -> Vec<String> {
        let name = |h: &Value| h["item"].as_str().unwrap().to_owned();
        self.held().iter().map(name).collect()
    }

    /// `habits` waits because it cannot be read, and nothing else waits.
    fn only_habits_waits(&self) -> Value {
        assert_eq!(self.waits(), [ITEM]);
        let row = self.held().remove(0);
        assert_eq!(row["class"], "pause", "{row:#}");
        assert_eq!(row["reasons"], json!([{"reason": "unreadable"}]));
        let why = row["effects"][0]["detail"].as_str().unwrap();
        assert!(
            why.contains("「habits」") && why.contains("第 2 行"),
            "{why}"
        );
        row
    }

    /// What `local.status` says about the entries that cannot be read here.
    fn unread(&self) -> Value {
        self.ok("local.status", json!({}))["targets"][0]["unreadable"].clone()
    }

    fn entry(&self) -> Value {
        self.ok("library.read", json!({"kind": "note", "id": "habits"}))
    }

    fn write_habits(&self, text: &str) -> Result<Value> {
        let version = self.entry()["version"].clone();
        let edit = json!({"kind": "note", "id": "habits", "content": text, "expected": version});
        self.call("library.write", edit)
    }

    pub(crate) fn published(&self) -> String {
        git(&self.remote(), &["rev-parse", "main"], None)
    }
}

#[test]
fn only_the_note_waits_and_its_old_version_stays_until_it_is_corrected() {
    let (a, b) = pair();
    let bad = web(&a, &[(HABITS, Some(BAD))]);
    web(&a, &[(PAPER, Some(UPDATED))]);
    for _ in 0..2 {
        b.timed().unwrap();
        // The old text, at its place, with the news of the other note after it.
        assert_eq!(b.says(), ["twice", "ink"]);
        let row = b.only_habits_waits();
        assert_eq!(row["broken"]["commit"], bad, "{row:#}");
        assert_eq!(row["broken"]["outside"], true);
        assert!(row["broken"]["at"].as_u64().unwrap() > 0);
        assert!(row["kept"]["at"].as_u64().unwrap() > 0);
        assert_ne!(row["kept"]["commit"], bad);
    }
    let unread = b.unread();
    assert_eq!(
        json!([
            unread[0]["kind"],
            unread[0]["id"],
            unread[0]["broken"]["commit"]
        ]),
        json!(["note", "habits", bad])
    );
    assert_eq!(unread[0]["kept"], b.held()[0]["kept"]);
    let accept = json!({"item": ITEM, "decision": "accept"});
    let e = b.call("sync.decide", accept).unwrap_err();
    assert!(e.message.contains("第 2 行"), "{e}");
    let landing = json!({"target": "claude-code"});
    let plan = b.ok("local.plan", landing.clone());
    let steps = plan["manual_steps"].to_string();
    assert!(
        steps.contains("「habits」") && steps.contains("旧版"),
        "{steps}"
    );
    assert_eq!(b.ok("local.apply", landing)["writes"], 0, "{plan:#}");
    b.only_habits_waits();

    // The library page still opens it, and this machine still publishes what it writes.
    let entry = b.entry();
    assert!(entry["unreadable"].as_str().unwrap().contains("第 2 行"));
    assert_eq!(entry["content"], BAD);
    let paper = json!({"kind": "note", "id": "claude-code-instructions"});
    let version = b.ok("library.read", paper.clone())["version"].clone();
    let mut edit = paper;
    edit["content"] = json!("Quietly.\n");
    edit["expected"] = version;
    b.ok("library.write", edit);
    b.timed().unwrap();
    assert_eq!(a.published(), b.head());
    assert_eq!(b.says(), ["twice", "Quietly"]);
    a.timed().unwrap();
    assert_eq!(a.says(), ["twice", "Quietly"]);
    a.only_habits_waits();

    // A machine that joins now has no older version. Its agent's own text is not replaced by one
    // that lacks a note.
    let c = Device::new();
    let join = json!({"device": "chalk", "repo": "~/library", "remote": a.remote()});
    c.ok("repo.join", join);
    fs::create_dir(c.home.join(".claude")).unwrap();
    fs::write(c.home.join(".claude/CLAUDE.md"), "My own.\n").unwrap();
    let switch = c.ok("layout.preview_switch", json!({"layout": "default"}));
    let select = json!({"layout": "default", "plan": switch["digest"]});
    c.ok("layout.select", select);
    let e = c.call("local.apply", json!({})).unwrap_err();
    assert!(
        e.message.contains("「habits」") && e.message.contains("第 2 行"),
        "{e}"
    );
    let preview = c.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], false);
    assert!(preview["blockers"].to_string().contains("「habits」"));
    assert_eq!(c.instructions(), "My own.\n");

    // Corrected on this machine: everybody has it, whatever the history holds.
    b.write_habits(FIXED).unwrap();
    b.timed().unwrap();
    a.timed().unwrap();
    c.timed().unwrap();
    c.ok("local.apply", json!({}));
    for d in [&a, &b, &c] {
        assert_eq!(d.says(), ["thrice", "Quietly"]);
        assert_eq!(d.waits(), Vec::<String>::new());
        assert_eq!(d.unread(), Value::Null);
    }
}

/// Corrected where it was broken, before any machine looked: nobody is asked anything.
#[test]
fn a_slip_that_was_corrected_already_is_no_news() {
    let (a, b) = pair();
    web(&a, &[(HABITS, Some(BAD))]);
    web(&a, &[(HABITS, Some(FIXED))]);
    b.timed().unwrap();
    assert_eq!(b.says(), ["thrice", "pencil"]);
    assert_eq!(b.waits(), Vec::<String>::new());
}

/// Its head cannot be read, and everything a file is checked for still is.
#[test]
fn an_unreadable_head_hides_nothing_from_the_other_checks() {
    let (a, b) = pair();
    let (main, had) = (a.published(), b.head());
    let token = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    let long = format!("{BAD}{}", "paper ".repeat(9_000_000));
    let cases = [
        ("a credential", format!("{BAD}{token}\n"), "100644"),
        ("one in the head", BAD.replace("paper", &token), "100644"),
        (
            "a local path",
            format!("{BAD}See /Users/easel/desk.\n"),
            "100644",
        ),
        ("not text", format!("{BAD}\0"), "100644"),
        ("too large", long, "100644"),
        ("a link", "../continuo.toml".to_owned(), "120000"),
        ("a program", BAD.to_owned(), "100755"),
    ];
    for (what, text, mode) in cases {
        let tip = raw(&a.remote(), HABITS, text.as_bytes(), mode);
        let e = b.timed().unwrap_err();
        assert_eq!(e.code, "scan_rejected", "{what}: {e} {:?}", e.details);
        assert!(!format!("{e:?}").contains(&token), "{what}");
        assert_eq!((b.head(), b.says()), (had.clone(), vec!["twice", "pencil"]));
        let back = ["update-ref", "refs/heads/main", &main, &tip];
        git(&a.remote(), &back, None);
    }
    b.timed().unwrap();
}

/// This machine adds no such note: not by the library page, not by a commit made by hand.
#[test]
fn nobody_writes_one_from_here() {
    let (a, _) = pair();
    let main = a.published();
    let e = a.write_habits(BAD).unwrap_err();
    assert_eq!(e.details.as_ref().unwrap()["reason"], "note_head", "{e:?}");
    assert_eq!(
        (a.head(), a.entry()["content"].clone()),
        (main.clone(), json!(GOOD))
    );
    a.reviewed(HABITS, BAD);
    let e = a.timed().unwrap_err();
    assert_eq!(e.details.as_ref().unwrap()["reason"], "note_head", "{e:?}");
    assert_eq!(a.published(), main);
}

fn tombstone(id: &str, path: &str, text: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(path);
    hash.update([0, 0]);
    hash.update(Sha256::digest(text));
    format!("id = \"{id}\"\nprevious = \"{:x}\"\n", hash.finalize())
}

/// What happens to it next is a change like any other: taken away here, taken away or renamed
/// there. The text this machine has goes only when the person agrees.
#[test]
fn a_note_that_waits_can_be_deleted_and_renamed() {
    let (a, b) = pair();
    let good = a.published();
    web(&a, &[(HABITS, Some(BAD))]);
    a.timed().unwrap();
    b.timed().unwrap();

    let id = json!({"kind": "note", "id": "habits", "new_id": "customs", "expected": a.entry()["version"]});
    let e = a.call("library.rename_id", id).unwrap_err();
    assert!(e.message.contains("第 2 行"), "{e}");

    let gone = json!({"kind": "note", "id": "habits", "expected": a.entry()["version"]});
    a.ok("library.delete", gone);
    a.timed().unwrap();
    let removal = |d: &Device| {
        assert_eq!(d.waits(), [ITEM]);
        let row = d.held().remove(0);
        assert_eq!(
            (&row["candidate"], &row["class"]),
            (&Value::Null, &json!("confirm"))
        );
        assert_eq!(row["broken"], Value::Null, "{row:#}");
        assert_eq!(d.says(), ["twice", "pencil"]);
        assert_eq!(d.unread(), Value::Null);
        d.ok("sync.decide", json!({"item": ITEM, "decision": "accept"}));
        assert_eq!(d.says(), ["pencil"]);
        assert_eq!(d.waits(), Vec::<String>::new());
    };
    removal(&a);
    b.timed().unwrap();
    removal(&b);

    // The same start, and a rename made on the web.
    let (a, b) = pair();
    assert_ne!(a.published(), good);
    web(&a, &[(HABITS, Some(BAD))]);
    b.timed().unwrap();
    b.only_habits_waits();
    let marker = tombstone("habits", HABITS, BAD);
    let set = "always = [\"customs\", \"claude-code-instructions\"]\n";
    let rename = [
        (HABITS, None),
        ("deleted/notes/habits.toml", Some(marker.as_str())),
        ("notes/customs.md", Some(BAD)),
        (COMMON, Some(set)),
    ];
    web(&a, &rename);
    b.timed().unwrap();
    assert_eq!(b.waits(), ["claude-code:always:customs", ITEM]);
    let held = b.held();
    assert_eq!(held[0]["reasons"], json!([{"reason": "unreadable"}]));
    assert_eq!(
        (&held[0]["kept"], &held[1]["candidate"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(b.says(), ["twice", "pencil"]);
    let unread = b.unread();
    assert_eq!(unread.as_array().unwrap().len(), 1, "{unread}");
    assert_eq!(
        (&unread[0]["id"], &unread[0]["kept"]),
        (&json!("customs"), &Value::Null)
    );
    b.ok("sync.decide", json!({"item": ITEM, "decision": "accept"}));
    assert_eq!(b.says(), ["pencil"]);
    web(&a, &[("notes/customs.md", Some(FIXED))]);
    b.timed().unwrap();
    assert_eq!(b.says(), ["thrice", "pencil"]);
    assert_eq!(b.waits(), Vec::<String>::new());
}

/// Edited here meanwhile: the version nobody can read is not one to pick, and nothing is asked
/// for it. Either of the other two ends it for everybody. An edit of something else is merged.
#[test]
fn a_note_edited_on_both_sides_is_picked_by_the_person() {
    let own = GOOD.replace("twice", "twice or thrice");
    for choice in ["local", "merged"] {
        let (a, b) = pair();
        a.write_habits(&own).unwrap();
        web(&a, &[(HABITS, Some(BAD))]);
        assert_eq!(a.timed().unwrap_err().code, "blocked");
        let held = a.ok("sync.held", json!({}));
        let conflict = &held["conflicts"][0];
        assert_eq!(conflict["entry"], "notes/habits", "{held:#}");
        assert_eq!(conflict["remote"]["files"][0]["text"], BAD);
        let mut params = json!({"entry": "notes/habits", "version": conflict["version"]});
        params["choice"] = json!("remote");
        let e = a.call("sync.resolve", params.clone()).unwrap_err();
        assert_eq!(e.details.as_ref().unwrap()["reason"], "note_head", "{e:?}");
        assert!(e.message.contains("第 2 行") && e.message.contains("选不了"));
        params["choice"] = json!(choice);
        if choice == "merged" {
            params["content"] = json!(BAD);
            let e = a.call("sync.resolve", params.clone()).unwrap_err();
            assert_eq!(e.details.as_ref().unwrap()["reason"], "note_head", "{e:?}");
            params["content"] = json!(FIXED);
        }
        a.ok("sync.resolve", params);
        assert_eq!(a.published(), a.head());
        for d in [&a, &b] {
            d.timed().unwrap();
            match choice {
                "local" => assert_eq!(d.says(), ["twice", "thrice", "pencil"]),
                _ => assert_eq!(d.says(), ["thrice", "pencil"]),
            }
            assert_eq!(d.waits(), Vec::<String>::new());
        }
        if choice == "local" {
            a.reviewed(PAPER, UPDATED);
            web(&a, &[(HABITS, Some(BAD))]);
            a.timed().unwrap();
            assert_eq!(a.published(), a.head());
            assert_eq!(a.says(), ["twice", "thrice", "ink"]);
            a.only_habits_waits();
        }
    }
}

/// Read when it is needed: the text stays the old one there too, also where the library uses the note in another way by now.
#[test]
fn a_note_read_on_demand_keeps_its_old_text() {
    let (a, b) = pair();
    let good = "---\ndescription: folding paper\n---\nFold twice.\n";
    let bad = "---\ndescription: folding: paper\n---\nFold thrice.\n";
    let set = "always = [\"claude-code-instructions\"]\n\n[[on_demand]]\nnote = \"habits\"\n";
    web(&a, &[(HABITS, Some(good)), (COMMON, Some(set))]);
    b.timed().unwrap();
    b.accept_all();
    let leads = || {
        let text = fs::read_to_string(b.home.join(".claude/skills/habits/SKILL.md")).unwrap();
        assert!(!b.instructions().contains("Fold"));
        text.split_once("Fold ").unwrap().1.to_owned()
    };
    assert_eq!(leads(), "twice.\n");
    web(&a, &[(HABITS, Some(bad))]);
    for _ in 0..2 {
        b.timed().unwrap();
        assert_eq!(leads(), "twice.\n");
        assert_eq!(b.waits(), ["claude-code:on_demand:habits"]);
    }
    assert_eq!(b.ok("local.apply", json!({}))["writes"], 0);
    assert_eq!(leads(), "twice.\n");
    let always = "always = [\"habits\", \"claude-code-instructions\"]\n";
    web(&a, &[(COMMON, Some(always))]);
    b.timed().unwrap();
    assert_eq!(leads(), "twice.\n");
    assert_eq!(b.waits(), ["claude-code:on_demand:habits"]);
    assert_eq!(b.held()[0]["reasons"], json!([{"reason": "unreadable"}]));
}
