//! docs/m1-interfaces.md §12.40: something of an agent's own where the library's version goes.
//! Only that place waits, the person decides, and whatever they choose there is a way on.
use super::{given_back::furnished, *};
use continuo_core::format_v1::Set;

const AT: &str = "paper/cc/skills/crane/SKILL.md";
const NOTES: &str = "paper/cc/skills/crane/notes.md";
const ITEM: &str = "claude-code:skill:crane";
const MINE: &str = "---\nname: crane\ndescription: Crane\n---\n\nTwice.\n";
const THEIRS: &str = "---\nname: crane\ndescription: Crane\n---\n\nThree times.\n";
const NEWER: &str = "---\nname: crane\ndescription: Crane\n---\n\nFour times.\n";
const MARKS: &str = "Mine.\n\n<!-- continuo:start -->\n<!-- continuo:note soul -->\nOld words.\n<!-- continuo:end -->\n";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// Another device adds a skill of the same name.
    Another,
    /// The same, with the very text the agent has.
    Same,
    /// The library's version could not be read, and was corrected as the message says.
    Corrected,
    /// Taken over a second time, and only that takeover reverted.
    Returned,
}

const WAYS: [Way; 4] = [Way::Another, Way::Same, Way::Corrected, Way::Returned];

impl House {
    /// `add` puts entries in the set every landing here reads.
    fn in_the_set(&self, add: impl FnOnce(&mut Set)) {
        let mut set: Set = toml::from_str(&self.at_main("sets/common.toml").unwrap()).unwrap();
        add(&mut set);
        let set = toml_edit::ser::to_string(&set).unwrap();
        self.pushed_by_another("sets/common.toml", &set);
    }

    fn list(&self, list: &str) -> Vec<Value> {
        let held = self.ok("sync.held", json!({}));
        held[list].as_array().unwrap().clone()
    }

    /// Two rounds that write everything else: the desk rules get `text`.
    fn goes_on(&self, text: &str) {
        self.pushed_by_another("notes/claude-code-instructions.md", &format!("{text}\n"));
        for _ in 0..2 {
            self.follows();
            assert_eq!(self.times("paper/cc/CLAUDE.md", text), 1);
        }
        assert_eq!(self.ok("sync.status", json!({}))["failure"], Value::Null);
    }

    /// `item` is the only one that waits, for the place `path`.
    fn waits(&self, item: &str, path: &str) -> Value {
        let held = self.list("held");
        assert_eq!(held.len(), 1, "{held:#?}");
        let row = held.into_iter().next().unwrap();
        assert_eq!(row["item"], item);
        assert!(
            row["class"] == "confirm" || row["class"] == "ask",
            "{row:#}"
        );
        let path = self.home.join(path);
        let own = own(&row);
        assert_eq!(own["path"], json!(path), "{row:#}");
        let mut said = row["effects"].as_array().unwrap().iter();
        let names = |e: &Value| {
            let detail = e["detail"].as_str().unwrap();
            e["kind"] == "takeover" && detail.contains(path.to_str().unwrap())
        };
        assert!(said.any(names), "{row:#}");
        row
    }

    fn quiet(&self) {
        assert_eq!(self.list("held"), Vec::<Value>::new());
    }

    /// What `local.status` says of `target`'s places that are the agent's own.
    fn own_places(&self, target: &str) -> Vec<Value> {
        let status = self.ok("local.status", json!({}));
        let mut rows = status["targets"].as_array().unwrap().iter();
        let row = rows.find(|r| r["target"] == target).unwrap();
        row["own"].as_array().cloned().unwrap_or_default()
    }

    fn chooses(&self, item: &str, decision: &str) -> (Value, Vec<ConfirmationRequest>) {
        let ask = json!({"item": item, "decision": decision});
        let (done, asked) = self.asked("sync.decide", ask);
        let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        (done, asked)
    }

    /// A house where the library's crane waits for the place of Claude Code's own.
    fn crane(way: Way) -> Self {
        let house = furnished();
        house.take_over();
        house.put(AT, MINE);
        house.put(NOTES, "Blue paper.\n");
        match way {
            Way::Returned => {
                house.import_all();
                let batch = house.take_over();
                house.follows();
                house.give_back(&batch);
            }
            Way::Corrected => {
                let bad = "---\nname: crane\ndescription: Use when: folding\n---\n\nThree.\n";
                house.pushed_by_another("skills/crane/SKILL.md", bad);
                house.in_the_set(|set| {
                    set.skills.push("crane".into());
                    let only = vec!["claude-code".to_owned()];
                    set.only.skills.insert("crane".into(), only);
                });
                house.goes_on("While it cannot be read.");
                assert_eq!(house.list("held")[0]["class"], "pause");
                house.pushed_by_another("skills/crane/SKILL.md", THEIRS);
            }
            Way::Another | Way::Same => {
                if way == Way::Same {
                    fs::remove_file(house.home.join(NOTES)).unwrap();
                }
                let text = if way == Way::Same { MINE } else { THEIRS };
                house.pushed_by_another("skills/crane/SKILL.md", text);
                house.in_the_set(|set| {
                    set.skills.push("crane".into());
                    let only = vec!["claude-code".to_owned()];
                    set.only.skills.insert("crane".into(), only);
                });
            }
        }
        house.goes_on("Everything else goes on.");
        let row = house.waits(ITEM, "paper/cc/skills/crane");
        let returned = way == Way::Returned;
        assert_eq!(own(&row)["returned"] == true, returned, "{row:#}");
        house.is_theirs(way);
        let places = house.own_places("claude-code");
        assert_eq!(places.len(), 1, "{places:#?}");
        assert_eq!(places[0]["state"], "waiting");
        assert_eq!(places[0]["items"], json!([ITEM]));
        assert_eq!(places[0]["returned"], returned);
        house
    }

    /// The agent's folder is a folder with what the agent had.
    fn is_theirs(&self, way: Way) {
        let dir = self.home.join("paper/cc/skills/crane");
        assert!(!dir.is_symlink());
        assert_eq!(self.read(AT), MINE);
        assert_eq!(self.home.join(NOTES).exists(), way != Way::Same);
    }
}

fn own(row: &Value) -> &Value {
    let mut reasons = row["reasons"].as_array().unwrap().iter();
    let own = reasons.find(|r| r["reason"] == "own");
    own.unwrap_or_else(|| panic!("{row:#}"))
}

/// Yes: the library's version comes after a confirmation by the owner that says what goes, and
/// an undo brings back what was there.
#[test]
fn accepted_it_is_replaced_and_can_be_put_back() {
    for way in WAYS {
        println!("{way:?}");
        let house = House::crane(way);
        let mcp = Caller::mcp(Policy::FULL);
        let ask = json!({"item": ITEM, "decision": "accept"});
        let e = house.service.call(&mcp, "sync.decide", ask).unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation");
        house.is_theirs(way);

        let (done, asked) = house.chooses(ITEM, "accept");
        let said = format!("{:?}", asked[0]);
        assert!(said.contains("paper/cc/skills/crane"), "{said}");
        let theirs = house.at_main("skills/crane/SKILL.md").unwrap();
        assert_eq!(house.read(AT), theirs);
        let has = house.at_main("skills/crane/notes.md").is_some();
        assert_eq!(house.home.join(NOTES).exists(), has);
        house.quiet();
        assert_eq!(house.own_places("claude-code"), Vec::<Value>::new());
        house.goes_on("After the decision.");
        house.quiet();

        let undo = json!({"record": done["record"]});
        house.ok("sync.undo_apply", undo);
        house.is_theirs(way);
        house.goes_on("After the undo.");
        house.quiet();
        house.is_theirs(way);
    }
}

/// No: it stays the agent's, nobody asks again, and the person can still change their mind.
/// What the library has later is a new question.
#[test]
fn declined_it_stays_until_the_person_wants_it() {
    for way in WAYS {
        println!("{way:?}");
        let house = House::crane(way);
        house.chooses(ITEM, "revoke");
        house.goes_on("After the no.");
        house.quiet();
        house.is_theirs(way);
        assert_eq!(house.list("pins")[0]["item"], ITEM);

        house.ok("sync.unpin", json!({"item": ITEM}));
        house.goes_on("Asked again.");
        house.waits(ITEM, "paper/cc/skills/crane");
        house.chooses(ITEM, "revoke");

        house.pushed_by_another("skills/crane/SKILL.md", NEWER);
        house.goes_on("Something new.");
        house.waits(ITEM, "paper/cc/skills/crane");
        house.is_theirs(way);
        house.chooses(ITEM, "accept");
        assert_eq!(house.read(AT), NEWER);
        house.goes_on("In the end.");
        house.quiet();
    }
}

/// The agent's copy is deleted later, before or after the person said no.
#[test]
fn deleted_by_the_agent_the_place_is_free_again() {
    for way in WAYS {
        for declined in [false, true] {
            println!("{way:?} {declined}");
            let house = House::crane(way);
            if declined {
                house.chooses(ITEM, "revoke");
            }
            fs::remove_dir_all(house.home.join("paper/cc/skills/crane")).unwrap();
            house.goes_on("Without the agent's copy.");
            if declined {
                house.quiet();
                assert!(!house.home.join(AT).exists());
                house.ok("sync.unpin", json!({"item": ITEM}));
                house.goes_on("Wanted again.");
            }
            if !house.list("held").is_empty() {
                assert_eq!(house.list("held")[0]["item"], ITEM);
                house.chooses(ITEM, "accept");
            }
            let theirs = house.at_main("skills/crane/SKILL.md").unwrap();
            assert_eq!(house.read(AT), theirs);
            house.goes_on("In the end.");
            house.quiet();
            assert_eq!(house.own_places("claude-code"), Vec::<Value>::new());
        }
    }
}

/// The person may also apply the landing: the plan names what goes, and a rollback brings it
/// back.
#[test]
fn an_apply_takes_the_place_too() {
    for way in WAYS {
        println!("{way:?}");
        let house = House::crane(way);
        let desk = json!({"target": "claude-code"});
        let plan = house.ok("local.plan", desk.clone());
        let effects = plan["effects"].as_array().unwrap();
        let takes = |e: &&Value| e["kind"] == "takeover";
        assert_eq!(effects.iter().filter(takes).count(), 1, "{plan:#}");
        house.is_theirs(way);
        let done = house.ok("local.apply", desk);
        let theirs = house.at_main("skills/crane/SKILL.md").unwrap();
        assert_eq!(house.read(AT), theirs);
        let has = house.at_main("skills/crane/notes.md").is_some();
        assert_eq!(house.home.join(NOTES).exists(), has);
        house.goes_on("After the apply.");
        house.quiet();
        if way != Way::Returned {
            continue;
        }
        house.ok("local.rollback", json!({"receipt": done["receipt"]}));
        house.is_theirs(way);
    }
}

/// Text between Continuo's markers that this machine never wrote: an old tool's, another
/// machine's, a backup's.
#[test]
fn marks_without_a_record_go_after_a_question() {
    let house = furnished();
    house.put("paper/hm/SOUL.md", MARKS);
    let soul = json!({"target": "hermes"});
    let mcp = Caller::mcp(Policy::FULL);
    let e = house.service.call(&mcp, "local.apply", soul.clone());
    assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
    let (done, asked) = house.asked("local.apply", soul);
    let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(format!("{:?}", asked[0]).contains("paper/hm/SOUL.md"));
    assert_eq!(house.times("paper/hm/SOUL.md", "Old words."), 0);
    assert_eq!(house.times("paper/hm/SOUL.md", "Mine."), 1);
    house.ok("local.rollback", json!({"receipt": done["receipt"]}));
    assert_eq!(house.read("paper/hm/SOUL.md"), MARKS);

    let plan = house.ok("local.takeover_preview", json!({}));
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    let said = plan["summary"].to_string();
    assert!(said.contains("带 Continuo 标记的内容"), "{said}");
    let batch = house.take_over();
    assert_eq!(house.times("paper/hm/SOUL.md", "Old words."), 0);
    house.goes_on("After the takeover.");
    house.give_back(&batch);
    assert_eq!(house.read("paper/hm/SOUL.md"), MARKS);
}

/// The same in an open landing that had no text of its own here so far: every note that would
/// be in that block waits, and one decision is enough.
#[test]
fn marks_an_open_landing_finds_are_decided_once() {
    let house = furnished();
    let always = |set: &mut Set, ids: [&str; 2]| {
        for id in ids {
            set.always.push(id.into());
            let only = vec!["hermes".to_owned()];
            set.only.notes.insert(id.into(), only);
        }
    };
    house.in_the_set(|set| {
        set.always.retain(|id| id != "hermes-soul");
        set.only.notes.remove("hermes-soul");
    });
    house.follows();
    fs::remove_file(house.home.join("paper/hm/SOUL.md")).unwrap();
    house.take_over();
    assert!(!house.home.join("paper/hm/SOUL.md").exists());
    house.put("paper/hm/SOUL.md", MARKS);
    house.pushed_by_another("notes/first.md", "First.\n");
    house.pushed_by_another("notes/second.md", "Second.\n");
    house.in_the_set(|set| always(set, ["first", "second"]));
    house.goes_on("Everything else goes on.");
    assert_eq!(house.read("paper/hm/SOUL.md"), MARKS);
    let held = house.list("held");
    let items: Vec<_> = held.iter().map(|h| h["item"].as_str().unwrap()).collect();
    assert_eq!(items, ["hermes:always:first", "hermes:always:second"]);
    assert_eq!(held[0]["with"], json!([items[1]]), "{held:#?}");
    assert_eq!(own(&held[0]), own(&held[1]));
    assert_eq!(house.own_places("hermes")[0]["items"], json!(items));

    let (done, _) = house.chooses(items[0], "accept");
    house.quiet();
    for (text, times) in [
        ("First.", 1),
        ("Second.", 1),
        ("Mine.", 1),
        ("Old words.", 0),
    ] {
        assert_eq!(house.times("paper/hm/SOUL.md", text), times, "{text}");
    }
    house.goes_on("After the decision.");
    house.ok("sync.undo_apply", json!({"record": done["record"]}));
    assert_eq!(house.read("paper/hm/SOUL.md"), MARKS);
    house.goes_on("After the undo.");
    assert_eq!(house.read("paper/hm/SOUL.md"), MARKS);
}

/// A link to somewhere else and a plain file are the agent's own as well.
#[test]
fn a_link_or_a_file_where_the_skill_goes_waits() {
    for link in [true, false] {
        let house = furnished();
        house.take_over();
        let at = house.home.join("paper/cc/skills/crane");
        let elsewhere = house.home.join("elsewhere/crane");
        house.put("elsewhere/crane/SKILL.md", MINE);
        if link {
            std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
        } else {
            fs::write(&at, "Mine.\n").unwrap();
        }
        let is_theirs = || match link {
            true => assert_eq!(fs::read_link(&at).unwrap(), elsewhere),
            false => assert_eq!(fs::read_to_string(&at).unwrap(), "Mine.\n"),
        };
        house.pushed_by_another("skills/crane/SKILL.md", THEIRS);
        house.in_the_set(|set| {
            set.skills.push("crane".into());
            let only = vec!["claude-code".to_owned()];
            set.only.skills.insert("crane".into(), only);
        });
        house.goes_on("Everything else goes on.");
        house.waits(ITEM, "paper/cc/skills/crane");
        is_theirs();
        let (done, _) = house.chooses(ITEM, "accept");
        assert_eq!(house.read(AT), THEIRS);
        assert_eq!(house.read("elsewhere/crane/SKILL.md"), MINE);
        house.goes_on("After the decision.");
        house.quiet();
        house.ok("sync.undo_apply", json!({"record": done["record"]}));
        is_theirs();
        house.goes_on("After the undo.");
        is_theirs();
    }
}

/// A connection the agent has under the same name. What else is in its file is not looked at.
#[test]
fn a_connection_of_the_same_name_waits() {
    let house = furnished();
    house.take_over();
    let native = r#"{"mcpServers":{"press":{"command":"mine","args":["--slow"]}},"other":1}"#;
    let file = "paper/cc/.claude.json";
    house.put(file, native);
    let press = "transport = \"stdio\"\ncommand = \"theirs\"\nargs = [\"--fast\"]\n";
    house.pushed_by_another("mcp/press.toml", press);
    house.in_the_set(|set| {
        set.mcp.push("press".into());
        let only = vec!["claude-code".to_owned()];
        set.only.mcp.insert("press".into(), only);
    });
    house.goes_on("Everything else.");
    let item = "claude-code:mcp:press";
    house.waits(item, file);
    assert_eq!(house.read(file), native);

    let (done, asked) = house.chooses(item, "accept");
    let said = format!("{:?}", asked[0]);
    assert!(
        said.contains("现在的内容不是这台电脑上的 Continuo 写的"),
        "{said}"
    );
    let now: Value = serde_json::from_str(&house.read(file)).unwrap();
    assert_eq!(now["mcpServers"]["press"]["command"], "theirs");
    assert_eq!(now["other"], 1);
    house.goes_on("After the decision.");
    house.quiet();
    house.ok("sync.undo_apply", json!({"record": done["record"]}));
    assert_eq!(house.read(file), native);
    house.goes_on("After the undo.");
    assert_eq!(house.read(file), native);
    let own = &house.own_places("claude-code")[0];
    assert_eq!(own["state"], "declined");
    let next = own["next"].as_str().unwrap();
    for command in [
        "continuo apply --target claude-code".to_owned(),
        format!("continuo unpin --item {item}；continuo sync"),
    ] {
        assert!(next.contains(&command), "{next}");
    }
}

const KITE: &str = "---\nname: kite\ndescription: Kite\n---\n\nFly.\n";
const KITE_AT: &str = "paper/cc/skills/kite/SKILL.md";

/// Taken over once, and once more for each skill the person adds after it.
fn taken_over_with(skills: &[(&str, &str)]) -> (House, Vec<Value>) {
    let house = furnished();
    let mut batches = vec![house.take_over()];
    for (path, text) in skills {
        house.put(path, text);
        house.import_all();
        batches.push(house.take_over());
        house.follows();
    }
    (house, batches)
}

/// Takeovers go back from the last one on: each backed up what the one before had written. The
/// landing stays Continuo's until the first one is given back.
#[test]
fn takeovers_go_back_in_turn() {
    let (house, batches) = taken_over_with(&[(AT, MINE), (KITE_AT, KITE)]);
    for earlier in &batches[..2] {
        for method in ["local.takeover_revert_preview", "local.takeover_revert"] {
            let e = house.call(method, json!({"batch": earlier})).unwrap_err();
            assert_eq!(e.code, "blocked", "{e}");
            assert_eq!(e.details.unwrap()["later"], batches[2]);
        }
    }
    assert!(house.home.join("paper/cc/skills/crane").is_symlink());

    let waiting = |house: &House| -> Vec<Value> {
        let held = house.list("held").into_iter();
        held.map(|h| h["item"].clone()).collect()
    };
    let (kite, crane) = ("claude-code:skill:kite", ITEM);
    house.give_back(&batches[2]);
    house.goes_on("The third one is back.");
    assert_eq!(waiting(&house), [kite]);
    assert!(house.home.join("paper/cc/skills/crane").is_symlink());
    house.give_back(&batches[1]);
    house.goes_on("The second one is back.");
    assert_eq!(waiting(&house), [crane, kite]);
    let open = ["claude-code", "codex", "hermes"].map(|t| (t.to_owned(), "open"));
    assert_eq!(house.standings(), open);

    house.give_back(&batches[0]);
    let back = open.map(|(t, _)| (t, "given back"));
    assert_eq!(house.standings(), back);
    let files = [AT, KITE_AT, "paper/cc/CLAUDE.md"].map(|p| house.read(p));
    house.pushed_by_another("notes/claude-code-instructions.md", "Not here.\n");
    house.follows();
    house.follows();
    let now = [AT, KITE_AT, "paper/cc/CLAUDE.md"].map(|p| house.read(p));
    assert_eq!(now, files);
    house.quiet();
    assert_eq!(house.own_places("claude-code"), Vec::<Value>::new());
}

/// The person goes on with the folder they got back: it is the edited one that is kept, and
/// that an undo brings back.
#[test]
fn an_edited_folder_that_was_given_back_stays_theirs() {
    let house = House::crane(Way::Returned);
    let edited = MINE.replace("Twice", "Edited");
    house.put(AT, &edited);
    house.goes_on("After the edit.");
    house.waits(ITEM, "paper/cc/skills/crane");
    assert_eq!(house.read(AT), edited);
    let (done, _) = house.chooses(ITEM, "accept");
    assert_eq!(house.read(AT), MINE);
    house.ok("sync.undo_apply", json!({"record": done["record"]}));
    assert_eq!(house.read(AT), edited);
}

/// A file of the agent's own in a skill that is installed as a folder of its own.
#[test]
fn a_file_in_a_copied_skill_waits() {
    let house = furnished();
    house.pushed_by_another("skills/crane/SKILL.md", MINE);
    house.in_the_set(|set| {
        set.skills.push("crane".into());
        let only = vec!["hermes".to_owned()];
        set.only.skills.insert("crane".into(), only);
    });
    house.follows();
    house.take_over();
    let dir = house.home.join("paper/hm/skills/crane");
    assert!(dir.is_dir() && !dir.is_symlink(), "{dir:?}");
    house.put("paper/hm/skills/crane/more.md", "Mine.\n");
    house.pushed_by_another("skills/crane/SKILL.md", THEIRS);
    house.pushed_by_another("skills/crane/more.md", "Theirs.\n");
    house.goes_on("Everything else goes on.");
    let item = "hermes:skill:crane";
    house.waits(item, "paper/hm/skills/crane/more.md");
    assert_eq!(house.read("paper/hm/skills/crane/more.md"), "Mine.\n");
    assert_eq!(house.read("paper/hm/skills/crane/SKILL.md"), MINE);
    let (done, _) = house.chooses(item, "accept");
    assert_eq!(house.read("paper/hm/skills/crane/more.md"), "Theirs.\n");
    assert_eq!(house.read("paper/hm/skills/crane/SKILL.md"), THEIRS);
    house.goes_on("After the decision.");
    house.quiet();
    house.ok("sync.undo_apply", json!({"record": done["record"]}));
    assert_eq!(house.read("paper/hm/skills/crane/more.md"), "Mine.\n");
    assert_eq!(house.read("paper/hm/skills/crane/SKILL.md"), MINE);
}

/// The last round could not finish: the plan, the apply and the takeover name the place that
/// stops it, or are not stopped by it.
#[test]
fn a_round_that_stopped_is_named_by_every_door() {
    use std::os::unix::fs::PermissionsExt;
    let house = furnished();
    house.take_over();
    let dir = house.home.join("paper/hm");
    let mode = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    house.pushed_by_another("notes/claude-code-instructions.md", "New rules.\n");
    mode(0o000);
    house.ok("sync.run", json!({}));
    let said = [
        ("local.plan", json!({"target": "codex"})),
        ("local.apply", json!({"target": "codex"})),
        ("local.takeover_preview", json!({})),
    ]
    .map(|(method, ask)| (method, house.call(method, ask)));
    mode(0o755);
    for (method, said) in said {
        if let Err(e) = said {
            assert_eq!(e.code, "blocked", "{method}: {e}");
            assert!(e.message.contains(dir.to_str().unwrap()), "{method}: {e}");
        }
    }
    house.ok("sync.run", json!({}));
    house.goes_on("Afterwards.");
}
