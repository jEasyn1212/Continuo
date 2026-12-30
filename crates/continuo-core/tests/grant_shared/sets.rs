//! Sets change all the time, here and on other devices. That ends no release of a connection it
//! is not about, and brings no secret to a landing, a connection or an address nobody released.
use super::{taken_back::says, *};

const COMMON: &str = "sets/common.toml";

impl Desk {
    /// Another device pushes these files, and this machine takes them in.
    fn pushed(&self, files: &[(&str, &str)]) {
        for (path, text) in files {
            raw(&self.d.remote(), path, text.as_bytes(), "100644");
        }
        self.d.timed().unwrap();
        let (local, there) = (self.d.head(), &self.d.remote());
        assert_eq!(git(there, &["rev-parse", "main"], None), local);
    }

    fn set(&self) -> toml_edit::DocumentMut {
        let text = fs::read_to_string(self.d.root().join(COMMON)).unwrap();
        text.parse().unwrap()
    }

    /// Another device puts a note into the set every landing has.
    fn note(&self, id: &str) {
        let mut set = self.set();
        set["always"].as_array_mut().unwrap().push(id);
        let path = format!("notes/{id}.md");
        self.pushed(&[
            (&path, "Keep the scissors away.\n"),
            (COMMON, &set.to_string()),
        ]);
    }

    /// Another device says which agents have `press`.
    fn press_for(&self, agents: &[&str], files: &[(&str, &str)]) {
        let mut set = self.set();
        let agents: toml_edit::Array = agents.iter().copied().collect();
        set["only"]["mcp"]["press"] = toml_edit::value(agents);
        let set = set.to_string();
        self.pushed(&[files, &[(COMMON, &set)]].concat());
    }

    /// The files the value is in, with how often.
    fn carry(&self) -> BTreeMap<&'static str, usize> {
        let count = |p: &&'static str| (*p, self.text(p).matches(PRIVATE).count());
        let all = FILES.iter().map(count);
        all.filter(|(_, n)| *n > 0).collect()
    }
}

/// The reported case.
#[test]
fn a_note_put_into_a_set_ends_no_release() {
    let desk = Desk::new();
    desk.release_all();
    let config = desk.text(CONFIG);
    desk.asked();
    desk.note("scissors");
    assert_eq!(desk.asked().len(), 0);
    assert!(desk.text(".codex/AGENTS.md").contains("scissors"));
    for entry in ["press", "fold"] {
        assert_eq!(desk.has(entry), all(&SEVEN), "{entry}");
    }
    assert_eq!(desk.text(CONFIG), config);
    desk.settled(&SEVEN);
}

/// What another device pushes may list the connection for more agents, give its secret to
/// another connection or lead it to another address. The value stays where it was released to.
#[test]
fn a_set_from_another_device_takes_a_secret_nowhere_new() {
    let desk = Desk::new();
    let claude = ["claude-code-personal", "claude-code-work"];
    desk.press_for(&["claude-code"], &[]);
    desk.accept_all();
    for target in claude {
        desk.release(target, "press");
    }
    assert_eq!(desk.has("press"), all(&claude));
    let there = BTreeMap::from([(ACCOUNT, 1), (".claude-personal/.claude.json", 1)]);
    assert_eq!(desk.carry(), there);

    // Another connection takes the same secret somewhere else.
    let press = fs::read_to_string(desk.d.root().join("mcp/press.toml")).unwrap();
    let crate_ = press.replace("press.paper.invalid", "crate.paper.invalid");
    assert_ne!(crate_, press);
    let mut set = desk.set();
    set["mcp"].as_array_mut().unwrap().push("crate");
    set["only"]["mcp"]["crate"] = toml_edit::value(toml_edit::Array::from_iter(["claude-code"]));
    desk.pushed(&[("mcp/crate.toml", &crate_), (COMMON, &set.to_string())]);
    desk.accept_all();
    assert_eq!(desk.has("crate"), all(&[]));
    // That is not about `press`.
    assert_eq!(desk.has("press"), all(&claude));
    assert_eq!(desk.carry(), there);
    assert!(desk.text(ACCOUNT).contains("crate.paper.invalid"));

    // Another agent gets the connection.
    desk.press_for(&["claude-code", "hermes"], &[]);
    desk.accept_all();
    assert_eq!(desk.has("press"), all(&[]));
    let hermes = desk.text(".hermes/config.yaml");
    assert!(hermes.contains("press.paper.invalid"), "{hermes}");
    assert!(desk.carry().keys().all(|file| there.contains_key(file)));
    for target in claude {
        let press = json!({"target": target, "id": desk.press, "entry": "press"});
        desk.ok("secret.grant", press);
    }
    assert_eq!(desk.has("press"), all(&claude));
    assert_eq!(desk.has("crate"), all(&[]));

    // It leads somewhere else, in the same push that gives it to everybody.
    let moved = press.replace("press.paper.invalid", "moved.paper.invalid");
    let everybody = ["claude-code", "codex", "hermes"];
    desk.press_for(&everybody, &[("mcp/press.toml", &moved)]);
    assert_eq!(desk.has("press"), all(&[]));
    let led = |file: &str| {
        let text = desk.text(file);
        assert!(
            !text.contains(PRIVATE) || !text.contains("moved.paper.invalid"),
            "{file}"
        );
    };
    FILES.iter().for_each(|file| led(file));
    for target in ["claude-code-personal", "claude-code-work", "codex"] {
        let held = desk.ok("sync.held", json!({}))["held"].clone();
        let mut rows = held.as_array().unwrap().iter();
        let row = rows.find(|h| h["key"]["target"] == target && h["key"]["id"] == "press");
        let accept = json!({"item": row.unwrap()["item"], "decision": "accept"});
        desk.ok("sync.decide", accept);
        FILES.iter().for_each(|file| led(file));
    }
    for file in [ACCOUNT, CONFIG] {
        assert!(desk.text(file).contains("moved.paper.invalid"), "{file}");
    }
    assert_eq!(desk.has("press"), all(&[]));
    assert_eq!(desk.carry(), BTreeMap::new());
}

/// Somebody changes the folder of the library without Continuo. That is what the person has to
/// deal with, and not one release after the other: none of them ended.
#[test]
fn what_is_changed_by_hand_in_the_library_comes_first() {
    let desk = Desk::new();
    desk.release_all();
    desk.asked();
    let files = desk.files();
    let rows = || {
        let list = desk.ok("secret.list", json!({}));
        assert_eq!((&list["again"], &list["alone"]), (&json!([]), &json!([])));
        let rows = list["uses"].as_array().unwrap().clone();
        assert_eq!(rows.len(), 14);
        rows
    };
    let notes = desk.d.root().join("notes");
    let mut there = fs::read_dir(&notes).unwrap().map(|e| e.unwrap().path());
    let note = there.next().unwrap();
    let text = fs::read(&note).unwrap();
    let new = |name: &str| notes.join(name);
    let put_back = || {
        fs::write(&note, &text).unwrap();
        for name in ["new.md", "link.md", "a.md", "b.md", "c.md", "d.md"] {
            let _ = fs::remove_file(new(name));
        }
    };
    let edited = note.file_name().unwrap().to_str().unwrap();
    let changes: [(&str, &[&str], &dyn Fn()); 5] = [
        ("edited", &[edited], &|| {
            fs::write(&note, "By hand.\n").unwrap()
        }),
        ("removed", &[edited], &|| fs::remove_file(&note).unwrap()),
        ("one more", &["new.md"], &|| {
            fs::write(new("new.md"), "By hand.\n").unwrap()
        }),
        ("a link", &["link.md"], &|| {
            std::os::unix::fs::symlink(&note, new("link.md")).unwrap()
        }),
        (
            "more than are named",
            &["a.md", "b.md", "c.md", "等 4 处"],
            &|| {
                for name in ["a.md", "b.md", "c.md", "d.md"] {
                    fs::write(new(name), "By hand.\n").unwrap();
                }
            },
        ),
    ];
    for (what, named, change) in changes {
        // Finder leaves this everywhere. It is no change.
        fs::write(new(".DS_Store"), "x").unwrap();
        change();
        // A round takes nothing of it in.
        for _ in 0..2 {
            for row in rows() {
                assert_eq!(row["status"], "unknown", "{what}: {row}");
                let steps = row["manual_steps"].as_array().unwrap();
                assert_eq!(steps.len(), 1, "{what}: {row}");
                let said = steps[0].as_str().unwrap();
                says(said, &["知识库目录里有没经过确认的改动", "改回原来的样子"]);
                says(said, named);
                for not in ["不算数", ".DS_Store", "d.md"] {
                    assert!(!said.contains(not), "{what}: {said}");
                }
            }
            let _ = desk.d.timed();
        }
        put_back();
        for row in rows() {
            assert_eq!(row["status"], "granted", "{what}: {row}");
            assert_eq!(row["manual_steps"], json!([]), "{what}");
        }
        assert_eq!(desk.files(), files, "{what}");
        assert_eq!(desk.asked().len(), 0, "{what}");
    }
}
