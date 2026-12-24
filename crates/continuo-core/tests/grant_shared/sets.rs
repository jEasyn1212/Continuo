//! Sets change all the time, here and on other devices. That ends no release of a connection it
//! is not about, and brings no secret to a landing, a connection or an address nobody released.
use super::*;
use continuo_core::v2::{
    adapter::host::AdapterHost,
    secrets::grants::{testing, Host},
};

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

    /// Releases as an earlier version recorded them.
    fn as_before(&self) {
        let env = self.d.svc.env();
        // What the service reads from this machine.
        let mut host = Host::new(AdapterHost::new(self.d.home.clone()));
        for id in SEVEN {
            let version = match id.split(['-', '/']).next() {
                Some("claude") => "2.1.143",
                Some("codex") => "0.177.4",
                _ => "0.22.5",
            };
            host.versions.insert(id.into(), version.into());
            let fold = self.d.home.join("bin/fold");
            host.programs.insert((id.into(), "fold-mcp".into()), fold);
        }
        testing::as_before(env, &env.lock().unwrap(), host).unwrap();
        let path = env.paths().config_dir().join("grants.json");
        let record = fs::read_to_string(path).unwrap();
        assert!(!record.contains("by_set"), "{record}");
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

/// Releases an earlier version recorded are bound to every change below `sets/`. Those that
/// count are recorded the new way before the next one arrives.
#[test]
fn a_release_of_an_earlier_version_goes_on() {
    let desk = Desk::new();
    desk.release_all();
    desk.as_before();
    for entry in ["press", "fold"] {
        assert_eq!(desk.has(entry), all(&SEVEN), "{entry}");
    }
    desk.asked();
    desk.note("scissors");
    assert_eq!(desk.asked().len(), 0);
    for entry in ["press", "fold"] {
        assert_eq!(desk.has(entry), all(&SEVEN), "{entry}");
    }
    desk.settled(&SEVEN);
}

/// One that had ended by its own rule stays ended, however often this version looks.
#[test]
fn a_release_of_an_earlier_version_that_had_ended_stays_ended() {
    let desk = Desk::new();
    desk.release_all();
    desk.as_before();
    // The set changed while the earlier version was there.
    let mut set = desk.set();
    set["title"] = toml_edit::value("Desk");
    desk.d.reviewed(COMMON, &set.to_string());
    let ended = || {
        for entry in ["press", "fold"] {
            assert_eq!(desk.has(entry), all(&[]), "{entry}");
        }
    };
    ended();
    desk.d.timed().unwrap();
    ended();
    desk.note("scissors");
    ended();
    desk.release("hermes-work", "press");
    assert_eq!(desk.has("press"), all(&["hermes-work"]));
    assert_eq!(desk.has("fold"), all(&[]));
    desk.note("glue");
    assert_eq!(desk.has("press"), all(&["hermes-work"]));
}
