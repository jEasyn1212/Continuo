//! Codex and one of its profiles read the same `AGENTS.md`: it holds one text. A landing is not
//! written over what the other one approved there, and whatever a refusal or `sync.status` says
//! to do next is done here to the end.
use super::*;
use continuo_core::v2::{
    contract::{Changeset, NodeState},
    effective::{ledger_path, Ledger},
    writer::Writer,
};

const FILE: &str = "paper/cx/AGENTS.md";
const EXTRA: &str = "codex:always:extra";
const WORK: &str = "codex/work";
/// An import of a file is never accepted by itself.
const CHANGED: &str = "Extra line.\n\nRead @~/elsewhere.md first.\n";
const SETS: &str = "sets/common.toml";

fn both() -> Value {
    json!([
        {"agent": "codex", "root": "~/paper/cx"},
        {"agent": "codex", "root": "~/paper/cx", "native_profile": "work"},
    ])
}

impl House {
    /// `codex` is applied with the note `extra`; `codex/work` has the same and is not applied.
    pub(super) fn profiles() -> Self {
        let house = Self::new();
        house.put(FILE, "Codex rules.\n");
        house.put("paper/cx/work.config.toml", "model = \"paper-1\"\n");
        let one = json!([{"agent": "codex", "root": "~/paper/cx"}]);
        let found = house.ok("import.batch_preview", json!({"sources": one}));
        house.import(one, house.suggested(&found));
        house.pushed_by_another("notes/extra.md", "Extra line.\n");
        house.sets(|set| set.replacen("always = [", "always = [\"extra\", ", 1));
        house.ok("local.apply", json!({"target": "codex"}));
        let ask = json!({"sources": both(), "choices": {}, "connect": true});
        let preview = house.ok("import.batch_preview", ask.clone());
        let mut commit = ask;
        commit["preview"] = preview["digest"].clone();
        house.ok("import.batch_commit", commit);
        house.follows();
        house
    }

    fn sets(&self, change: impl Fn(&str) -> String) {
        let set = self.at_main(SETS).unwrap();
        let next = change(&set);
        assert_ne!(set, next);
        self.pushed_by_another(SETS, &next);
        self.ok("sync.run", json!({}));
    }

    fn with_extra(&self) {
        self.sets(|set| set.replacen("always = [", "always = [\"extra\", ", 1));
    }

    fn without_extra(&self) {
        self.sets(|set| set.replacen("\"extra\", ", "", 1));
    }

    fn put_in(&self, target: &str) -> Result<Value> {
        self.call("local.apply", json!({"target": target}))
    }

    /// Who disagrees with `target`, about what and why, as the refusal says.
    fn refused(&self, target: &str) -> Vec<(String, String, String)> {
        let before = everything(self);
        let e = self.put_in(target).unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        assert_eq!(everything(self), before);
        let details = e.details.clone().unwrap();
        assert!(details["beside"].is_array(), "{e} {details:#}");
        for row in details["beside"].as_array().unwrap() {
            let item = row["items"][0].as_str().unwrap();
            let command = format!("continuo unpin --item {item}；continuo sync");
            let next = row["next"].as_str().unwrap();
            assert_eq!(next.contains(&command), row["why"] == "kept", "{next}");
        }
        apart(&details["beside"])
    }

    fn disagreeing(&self) -> Vec<(String, String, String)> {
        apart(&self.ok("sync.status", json!({}))["disagreeing"])
    }

    pub(super) fn held(&self) -> Vec<String> {
        let held = self.ok("sync.held", json!({}));
        let rows = held["held"].as_array().unwrap().iter();
        rows.map(|h| h["item"].as_str().unwrap().to_owned())
            .collect()
    }

    fn decide(&self, item: &str, decision: &str) {
        let ask = json!({"item": item, "decision": decision});
        self.ok("sync.decide", ask);
    }

    /// Both landings are written, a round has nothing left to do, and a later text reaches both.
    fn agree(&self) {
        for target in ["codex", WORK] {
            self.put_in(target)
                .unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        }
        self.follows();
        assert_eq!(self.held(), Vec::<String>::new());
        self.write_note("codex-instructions", "Later codex rules.\n");
        self.follows();
        assert_eq!(self.times(FILE, "Later codex rules."), 1);
        assert_eq!(self.disagreeing(), []);
    }

    /// The ledger as an earlier version of Continuo could leave it.
    pub(super) fn forged(&self, change: impl FnOnce(&mut Value)) {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        let writer = Writer::new(env.paths());
        let mut old: Value =
            serde_json::from_slice(&fs::read(ledger_path(env.paths())).unwrap()).unwrap();
        change(&mut old);
        let lock = env.lock().unwrap();
        let loaded = Ledger::load(env.paths(), &writer).unwrap();
        let mut write = loaded.ledger.change(&lock, &loaded.node).unwrap();
        let bytes = serde_json::to_vec(&old).unwrap();
        write.after = Some(NodeState::file_mode(bytes, 0o600));
        let set = Changeset {
            changes: vec![write],
            reverts: None,
            links: Vec::new(),
        };
        writer.apply(&lock, &set).unwrap();
    }
}

fn apart(rows: &Value) -> Vec<(String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let rows = rows.as_array().unwrap().iter();
    rows.map(|r| {
        assert!(!text(&r["next"]).is_empty());
        let items: Vec<String> = r["items"].as_array().unwrap().iter().map(text).collect();
        (text(&r["target"]), items.join(" "), text(&r["why"]))
    })
    .collect()
}

fn because(why: &str) -> Vec<(String, String, String)> {
    vec![("codex".into(), EXTRA.into(), why.into())]
}

#[derive(Clone, Copy, Debug)]
enum Arrives {
    Change,
    Removal,
}

impl Arrives {
    fn at(self, house: &House) {
        match self {
            Self::Change => {
                house.pushed_by_another("notes/extra.md", CHANGED);
                house.ok("sync.run", json!({}));
            }
            Self::Removal => house.without_extra(),
        }
        assert!(house.held().contains(&EXTRA.to_owned()), "{self:?}");
    }
}

/// Every reason a neighbour stops an apply for, and each time what is said to do next.
#[test]
fn a_landing_is_not_written_over_what_its_neighbour_approved() {
    // It waits for a removal: accept it.
    let house = House::profiles();
    Arrives::Removal.at(&house);
    assert_eq!(house.refused(WORK), because("waiting"));
    house.decide(EXTRA, "accept");
    house.agree();

    // A change was turned down: follow the library again, sync, accept.
    let house = House::profiles();
    Arrives::Change.at(&house);
    house.decide(EXTRA, "revoke");
    assert_eq!(house.refused(WORK), because("kept"));
    house.ok("sync.unpin", json!({"item": EXTRA}));
    // On neither list, and still another text.
    assert_eq!(house.refused(WORK), because("behind"));
    house.ok("sync.run", json!({}));
    assert_eq!(house.held(), [EXTRA]);
    assert_eq!(house.refused(WORK), because("waiting"));
    house.decide(EXTRA, "accept");
    house.agree();
}

/// The layout itself asks for two texts in one file: two targets whose directories are one.
#[test]
fn two_texts_for_one_file_are_settled_in_the_layout() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.import_all();
    let layout = "layouts/default.toml";
    let one = house.at_main(layout).unwrap();
    let two = |set: &str| {
        format!(
            "{one}\n[[targets]]\nid = \"second\"\nagent = \"claude-code\"\nhome = \"~/paper/cc\"\n{set}"
        )
    };
    house.pushed_by_another("notes/extra.md", "Extra line.\n");
    house.pushed_by_another("sets/second.toml", "always = [\"extra\"]\n");
    house.pushed_by_another(layout, &two("set = \"second\"\n"));
    house.ok("sync.run", json!({}));
    house.ok("local.apply", json!({"target": "claude-code"}));
    let why = vec![(
        "claude-code".to_owned(),
        "claude-code:always:extra".to_owned(),
        "layout".to_owned(),
    )];
    assert_eq!(house.refused("second"), why);
    house.pushed_by_another(layout, &two(""));
    house.ok("sync.run", json!({}));
    // The same place under another name counts as written, so its first texts wait to be
    // accepted like any layout change.
    while let Some(item) = house.held().first() {
        house.decide(item, "accept");
    }
    house.ok("local.apply", json!({"target": "second"}));
    house.follows();
    assert_eq!(house.disagreeing(), []);
    assert_eq!(house.times("paper/cc/CLAUDE.md", "Extra line."), 0);
}

/// An earlier version let one landing write over the other, and every round failed from then on.
#[test]
fn a_library_stuck_between_two_landings_gets_out() {
    for (arrives, kept) in [(Arrives::Change, true), (Arrives::Removal, false)] {
        {
            let house = House::profiles();
            house.ok("local.apply", json!({"target": WORK}));
            let old = |ledger: &Value| ledger["landings"]["codex"].clone();
            let ledger = || -> Value {
                serde_json::from_str(&house.read(".config/continuo/effective.json")).unwrap()
            };
            let was = old(&ledger());
            arrives.at(&house);
            // Both are accepted, and then the one is again as it was.
            while let Some(item) = house.held().first() {
                house.decide(item, "accept");
            }
            let now = {
                let paths = house.service.env().paths();
                continuo_core::v2::effective::Ledger::load(paths, &Writer::new(paths))
                    .unwrap()
                    .ledger
                    .landings["codex"]
                    .clone()
            };
            let version = |loaded: &continuo_core::v2::effective::Landing| {
                let items = continuo_core::v2::effective::items(&loaded.target);
                let extra = items.iter().find(|((_, id), _)| id == "extra");
                extra.map(|(_, item)| item.version().unwrap())
            };
            house.forged(|ledger| {
                ledger["landings"]["codex"] = was;
                if kept {
                    ledger["pins"] = json!([{
                        "key": {"target": "codex", "slot": "always", "id": "extra"},
                        "undone": version(&now), "record": "gone", "at": 0,
                    }]);
                }
            });
            let why = if kept { "kept" } else { "behind" };
            assert_eq!(house.disagreeing(), because(why), "{arrives:?}");

            // Rounds go on, for everything else too.
            house.follows();
            house.write_note("codex-instructions", "New codex rules.\n");
            house.follows();
            if kept {
                assert_eq!(house.disagreeing(), because("kept"), "{arrives:?}");
                house.ok("sync.unpin", json!({"item": EXTRA}));
                house.follows();
            }
            assert_eq!(house.disagreeing(), because("waiting"), "{arrives:?}");
            assert!(house.held().contains(&EXTRA.to_owned()));
            house.decide(EXTRA, "accept");
            house.follows();
            assert_eq!(house.times(FILE, "New codex rules."), 1);
            house.agree();
        }
    }
}

/// A note neither of them has yet joins the text both read: accepted for one, it is accepted
/// for both, or neither could ever be.
#[test]
fn a_note_new_to_both_is_accepted_for_both() {
    let house = House::profiles();
    house.agree();
    house.without_extra();
    house.decide(EXTRA, "accept");
    assert_eq!(house.held(), Vec::<String>::new());
    house.pushed_by_another("notes/extra.md", CHANGED);
    house.with_extra();
    assert_eq!(house.held(), [EXTRA, "codex/work:always:extra"]);
    house.decide(EXTRA, "accept");
    assert_eq!(house.held(), Vec::<String>::new());
    assert_eq!(house.times(FILE, "Extra line."), 1);
    assert_eq!(house.disagreeing(), []);
    house.follows();
}

impl House {
    /// Both are written and have a skill, and there is no text of the library in their file.
    fn wordless() -> Self {
        let house = Self::new();
        house.put("paper/cx/work.config.toml", "model = \"paper-1\"\n");
        let fold = "---\nname: fold\ndescription: Fold\n---\n\nOnce.\n";
        house.put("paper/cx/skills/fold/SKILL.md", fold);
        let found = house.ok("import.batch_preview", json!({"sources": both()}));
        house.import(both(), house.suggested(&found));
        fs::remove_dir_all(house.home.join("paper/cx/skills")).unwrap();
        house.follows();
        for target in ["codex", WORK] {
            house.put_in(target).unwrap();
        }
        house.pushed_by_another("notes/extra.md", CHANGED);
        house.sets(|set| {
            let mut set: toml::Table = set.parse().unwrap();
            set.insert("always".into(), toml::Value::Array(vec!["extra".into()]));
            toml_edit::ser::to_string(&set).unwrap()
        });
        assert_eq!(house.held(), [EXTRA, "codex/work:always:extra"]);
        house
    }
}

/// One landing said no to the note, so the other one cannot take it: the refusal says who that
/// was, and what it says to do leads out.
#[test]
fn a_no_of_the_other_landing_is_named_with_the_way_back() {
    for house in [House::wordless(), {
        let house = House::profiles();
        house.agree();
        house.pushed_by_another("notes/extra.md", CHANGED);
        house.ok("sync.run", json!({}));
        house
    }] {
        let other = "codex/work:always:extra";
        house.decide(other, "revoke");
        let before = everything(&house);
        let ask = json!({"item": EXTRA, "decision": "accept"});
        let e = house.call("sync.decide", ask).unwrap_err();
        assert_eq!(everything(&house), before);
        let details = e.details.clone().unwrap();
        assert_eq!(e.code, "blocked", "{e} {details:#}");
        assert!(e.message.contains(other), "{e}");
        assert!(e.message.contains("选过不要"), "{e}");
        let next = details["next"].as_str().unwrap();
        let commands = format!("continuo unpin --item {other}");
        assert!(next.contains(&commands), "{next}");
        assert!(!next.contains("sync."), "{next}");
        assert_eq!(details["others"][0]["state"], "kept", "{details:#}");
        house.ok("sync.unpin", json!({"item": other}));
        house.follows();
        assert_eq!(house.held(), [EXTRA, other]);
        house.decide(EXTRA, "accept");
        assert_eq!(house.held(), Vec::<String>::new());
        assert_eq!(house.times(FILE, "Read @~/elsewhere.md first."), 1);
        house.follows();
    }
}

/// The same where the file has no text of the library yet: nothing is on record there.
#[test]
fn the_first_note_of_a_file_is_accepted_for_both() {
    for first in [EXTRA, "codex/work:always:extra"] {
        let house = House::wordless();
        house.decide(first, "accept");
        assert_eq!(house.held(), Vec::<String>::new());
        assert_eq!(house.times(FILE, "Extra line."), 1);
        assert_eq!(house.disagreeing(), []);
        house.follows();
    }
}

/// The other landing had written the whole file, so an apply changed none and its rollback
/// changes none: the first line of the confirmation does not promise anything else.
#[test]
fn a_rollback_that_changes_no_file_says_so() {
    let house = House::profiles();
    let done = house.put_in(WORK).unwrap();
    assert!(!done["receipt"].is_null(), "{done:#}");
    let before = house.read(FILE);
    let ask = json!({"receipt": done["receipt"]});
    let (done, asked) = house.asked("local.rollback", ask);
    done.unwrap();
    assert_eq!(house.read(FILE), before);
    let first = &asked[0].summary[0];
    assert!(
        first.contains("只退回这台电脑上的记录，不改任何文件"),
        "{first}"
    );
    assert!(!first.contains("文件恢复成"), "{first}");
}
