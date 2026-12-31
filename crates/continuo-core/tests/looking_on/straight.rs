//! Codex reads the library's folder itself, through a link the person made. No copy can be put in
//! between, so new code is not there for it before the person decided: the folder stays where it
//! is. Text goes on as everywhere.
use super::{super::given_back::DESK, *};
use continuo_core::format_v1::Set;

const FOLDER: &str = "library/skills/fold";
const SCRIPT: &str = "skills/fold/run.sh";
const RUN: &str = "#!/bin/sh\necho fold\n";
const MINE: &str = "paper/cx/skills/fold";
const CLAUDE: &str = "paper/cc/skills/fold";
const ITEM: &str = "claude-code:skill:fold";
const RULES: &str = "claude-code:always:claude-code-instructions";
/// What is said of code that waits.
const THEN: &str = "确认以后";
/// What is said when something else that waits keeps the folder.
const STAYS: &str = "这次不变";

/// Codex is not written, and has a link of its own at `path` that leads `to` somewhere.
fn beside_it(path: &str, to: &str) -> House {
    let house = furnished();
    house.remove_codex_program();
    let plan = house.without("codex");
    let with = json!({"plan": plan["plan"], "skip": ["codex"]});
    house.ok("local.takeover", with);
    house.becomes(path, to);
    house
}

impl House {
    /// Whether the library's folder is at what the library has.
    pub(super) fn is_there(&self) -> bool {
        let status = self.ok("sync.status", json!({}));
        status["head"] == status["checkout"]
    }

    pub(super) fn has(&self, path: &str) -> bool {
        self.home.join(path).exists()
    }

    fn new_text(&self, text: &str) {
        self.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", text));
        self.round();
    }

    fn new_script(&self, text: &str) {
        self.pushed_by_another(SCRIPT, text);
        self.round();
    }

    fn revokes(&self, item: &str) {
        self.ok("sync.decide", json!({"item": item, "decision": "revoke"}));
    }

    fn accepts_all(&self) {
        while let Some(row) = self.waiting().first() {
            self.accept(row["item"].as_str().unwrap());
        }
    }

    /// Another skill, for Claude Code: its text and a script.
    fn crane_comes(&self) {
        self.pushed_by_another("skills/crane/SKILL.md", &FOLD.replace("fold", "crane"));
        self.pushed_by_another("skills/crane/run.sh", RUN);
        self.set(|set| {
            set.skills.push("crane".into());
            let only = vec!["claude-code".into()];
            set.only.skills.insert("crane".into(), only);
        });
    }

    fn set(&self, change: impl FnOnce(&mut Set)) {
        let mut set: Set = toml::from_str(&self.at_main("sets/common.toml").unwrap()).unwrap();
        change(&mut set);
        let set = toml_edit::ser::to_string(&set).unwrap();
        self.pushed_by_another("sets/common.toml", &set);
    }

    /// `item` is not decided: what stands in the way is `other`, and that Codex reads it.
    fn blocked_by(&self, method: &str, params: Value, item: &str, other: &str) {
        let e = self.call(method, params).unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        let details = e.details.unwrap();
        assert_eq!(details["item"], item, "{details:#}");
        let why = details["holding"].as_array().unwrap().iter();
        let said = why.filter(|h| h["item"] == other).any(|h| {
            let why = h["reason"].as_str().unwrap();
            why.contains("Codex") && why.contains("那条链接")
        });
        assert!(said, "{details:#}");
    }

    fn undoes_last(&self, path: &str, words: &str) {
        let record = self.ok("sync.held", json!({}))["records"][0]["id"].clone();
        self.says("sync.undo_apply", json!({"record": record}), path, words);
    }

    /// Accept `item`; the box says once that Codex reads it as well then, through `path`.
    fn accepts_for_both(&self, item: &str, path: &str) {
        self.accepts_and_says(item, path, THEN);
    }

    fn accepts_and_says(&self, item: &str, path: &str, words: &str) {
        let with = json!({"item": item, "decision": "accept"});
        self.says("sync.decide", with, path, words);
    }

    fn says(&self, method: &str, with: Value, path: &str, words: &str) {
        let (done, asked) = self.asked(method, with);
        done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        let shown = asked[0].effects.0.iter().map(|e| e.detail.clone());
        let said: Vec<String> = shown.filter(|d| d.contains("Codex")).collect();
        assert!(
            matches!(&said[..], [only] if only.contains(path) && only.contains(words)),
            "{said:#?}"
        );
    }

    /// The text of the instructions goes on for Claude Code, whatever waits.
    fn text_goes_on(&self, text: &str) {
        self.pushed_by_another(NOTE, &format!("{DESK}{text}\n"));
        self.round();
        assert_eq!(self.times(SHARED, text), 1);
    }
}

/// The copy of the link Continuo made for Claude Code.
#[test]
fn a_script_waits_for_both() {
    let house = beside_it(MINE, FOLDER);
    house.new_text("Twice.");
    assert!(house.is_there() && house.read(&format!("{MINE}/SKILL.md")).contains("Twice."));
    house.has_already(ITEM, MINE, "它已经读到新内容");
    house.accept(ITEM);

    house.new_script(RUN);
    for _ in 0..2 {
        house.has_already(ITEM, MINE, THEN);
        assert!(!house.has(&format!("{MINE}/run.sh")) && !house.has(&format!("{CLAUDE}/run.sh")));
        assert!(!house.is_there());
        house.round();
    }
    house.text_goes_on("The third drawer.");
    assert!(!house.has(&format!("{MINE}/run.sh")));
    // Text of the same skill waits with the script.
    house.new_text("Three times.");
    assert!(house.read(&format!("{MINE}/SKILL.md")).contains("Twice."));
    house.accepts_for_both(ITEM, MINE);
    for at in [MINE, CLAUDE] {
        assert_eq!(house.read(&format!("{at}/run.sh")), RUN);
        assert!(house
            .read(&format!("{at}/SKILL.md"))
            .contains("Three times."));
    }
    house.follows();

    // Another version of it, and its mode, are code as well. Text alone is not.
    house.new_script("#!/bin/sh\necho again\n");
    assert_eq!(house.read(&format!("{MINE}/run.sh")), RUN);
    house.accepts_for_both(ITEM, MINE);
    house.follows();
    house.new_text("Four times.");
    assert_eq!(house.waiting(), Vec::<Value>::new());
    assert!(
        house.is_there()
            && house
                .read(&format!("{MINE}/SKILL.md"))
                .contains("Four times.")
    );
}

#[test]
fn a_command_in_a_file_waits_for_both() {
    let rules = "paper/cx/AGENTS.md";
    let house = beside_it(rules, &format!("library/{NOTE}"));
    house.pushed_by_another(NOTE, &format!("{DESK}Second.\n"));
    house.follows();
    assert_eq!(house.times(rules, "Second."), 1);
    let new = format!("{DESK}Third.\nRun !`date` first.\n");
    house.pushed_by_another(NOTE, &new);
    house.round();
    house.has_already(RULES, rules, THEN);
    assert_eq!(
        (house.times(rules, "Third."), house.times(SHARED, "Third.")),
        (0, 0)
    );
    house.accepts_for_both(RULES, rules);
    assert_eq!(
        (house.times(rules, "Third."), house.times(SHARED, "Third.")),
        (1, 1)
    );
    house.follows();
}

/// Refused: Codex does not get it either, now or later, and everything else goes on.
#[test]
fn what_was_refused_is_refused_for_both() {
    let house = beside_it(MINE, FOLDER);
    house.new_script(RUN);
    house.revokes(ITEM);
    for text in ["The third drawer.", "The fourth drawer."] {
        house.text_goes_on(text);
        assert_eq!(house.waiting(), Vec::<Value>::new());
        assert!(!house.has(&format!("{MINE}/run.sh")) && !house.has(&format!("{CLAUDE}/run.sh")));
    }
    let next = house.ok("local.status", json!({}))["held_back"]["next"].clone();
    assert!(next.as_str().unwrap().contains("重新跟着更新"), "{next}");
    // Asked again, and accepted.
    house.ok("sync.unpin", json!({"item": ITEM}));
    house.round();
    house.has_already(ITEM, MINE, THEN);
    house.accepts_for_both(ITEM, MINE);
    assert_eq!(house.read(&format!("{MINE}/run.sh")), RUN);
    house.follows();
}

/// An old tool writes into the instructions of Claude Code, which stops as a whole. What nobody
/// said yes to does not reach Codex because of that: refused, waiting, or come only then.
#[test]
fn a_landing_written_back_lets_nothing_through() {
    const BLOCK: &str =
        "\n<!-- my-hub:identity:start -->\nBe brief.\n<!-- my-hub:identity:end -->\n";
    for (refused, later) in [(true, false), (false, false), (false, true)] {
        let house = beside_it(MINE, FOLDER);
        if !later {
            house.new_script(RUN);
        }
        if refused {
            house.revokes(ITEM);
        }
        house.put(SHARED, &(house.read(SHARED) + BLOCK));
        house.round();
        if later {
            house.new_script(RUN);
        }
        let neither = |at: &str| {
            let runs = |dir: &str| house.has(&format!("{dir}/run.sh"));
            assert!(!runs(MINE) && !runs(CLAUDE), "{refused} {later}: {at}");
        };
        // No round moves the folder before the tool is stopped, and that is what is said.
        let stop_it_first = |first: bool| {
            let back = house.ok("local.status", json!({}))["held_back"].clone();
            let next = back["next"].as_str().unwrap();
            assert_eq!(next.starts_with("旧工具又写了"), first, "{next}");
            assert_eq!(next.contains("请停掉旧工具"), first, "{next}");
            assert_eq!(next.contains("就会跟上"), !first, "{next}");
        };
        neither("written back");
        house.pushed_by_another(NOTE, &format!("{DESK}Fourth.\n"));
        house.round();
        neither("and text came");
        stop_it_first(true);
        // The tool is stopped: the text comes, the script is asked about as before.
        house.put(SHARED, &house.read(SHARED).replace(BLOCK, ""));
        house.round();
        neither("the tool is gone");
        stop_it_first(false);
        assert_eq!(house.times(SHARED, "Fourth."), 1);
        if refused {
            assert_eq!(house.waiting(), Vec::<Value>::new());
            continue;
        }
        house.accepts_for_both(ITEM, MINE);
        assert_eq!(house.read(&format!("{MINE}/run.sh")), RUN);
        house.follows();
    }
}

/// The link goes: nobody reads the folder itself any more, so it moves, refused or not.
#[test]
fn without_the_link_the_folder_goes_on() {
    let house = beside_it(MINE, FOLDER);
    house.new_script(RUN);
    assert!(!house.is_there());
    fs::remove_file(house.home.join(MINE)).unwrap();
    house.round();
    assert!(house.is_there());
    assert!(!house.waiting()[0]["effects"].to_string().contains("Codex"));
    assert!(!house.has(&format!("{CLAUDE}/run.sh")));
}

/// Taken back: Codex reads what it read before as well.
#[test]
fn what_is_taken_back_is_taken_back_for_both() {
    let house = beside_it(MINE, FOLDER);
    house.new_script(RUN);
    house.accept(ITEM);
    assert!(house.has(&format!("{MINE}/run.sh")) && house.is_there());
    house.undoes_last(MINE, THEN);
    for _ in 0..2 {
        assert!(!house.has(&format!("{MINE}/run.sh")) && !house.has(&format!("{CLAUDE}/run.sh")));
        house.round();
    }
    house.text_goes_on("The third drawer.");
    assert!(!house.has(&format!("{MINE}/run.sh")));
}

/// It reads all skills there are: a new one waits, and one of two is not enough.
#[test]
fn its_whole_folder_is_the_librarys() {
    let house = beside_it("paper/cx/skills", "library/skills");
    house.crane_comes();
    house.new_script(RUN);
    let (new, old) = (
        "paper/cx/skills/crane/run.sh",
        "paper/cx/skills/fold/run.sh",
    );
    let new_item = "claude-code:skill:crane";
    for item in [new_item, ITEM] {
        house.has_already(item, "paper/cx/skills", THEN);
        assert!(!house.has(new) && !house.has(old));
        let words = if item == ITEM { THEN } else { STAYS };
        house.accepts_and_says(item, "paper/cx/skills", words);
        let place = item.rsplit(':').next().unwrap();
        assert!(house.has(&format!("paper/cc/skills/{place}/run.sh")));
        assert_eq!(house.has(new) && house.has(old), item == ITEM);
    }
    house.follows();
}

/// A new skill imported here waits like one another device sent, whoever had it.
#[test]
fn an_imported_script_waits_as_well() {
    for (agent, root) in [("claude-code", "paper/cc"), ("hermes", "paper/hm")] {
        let house = beside_it("paper/cx/skills", "library/skills");
        let crane = format!("{root}/skills/crane");
        house.put(&format!("{crane}/SKILL.md"), &FOLD.replace("fold", "crane"));
        house.put(&format!("{crane}/run.sh"), RUN);
        let from = json!([{"agent": agent, "root": format!("~/{root}")}]);
        let found = house.ok("import.batch_preview", json!({"sources": from}));
        house.import(from, house.suggested(&found));

        let (mine, item) = (
            "paper/cx/skills/crane/run.sh",
            format!("{agent}:skill:crane"),
        );
        for _ in 0..2 {
            assert!(!house.has(mine) && !house.is_there(), "{agent}");
            house.has_already(&item, "paper/cx/skills", THEN);
            house.round();
        }
        house.revokes(&item);
        house.round();
        assert!(!house.has(mine), "{agent}");
        house.ok("sync.unpin", json!({"item": item}));
        house.round();
        assert!(!house.has(mine), "{agent}");
        if agent == "claude-code" {
            // Either way goes on: its own folder is taken for the library's, after a backup,
            house.accepts_for_both(&item, "paper/cx/skills");
            assert_eq!(house.read(mine), RUN);
        } else {
            // or the link is put away.
            fs::remove_file(house.home.join("paper/cx/skills")).unwrap();
            house.round();
            let plan = house.without("codex");
            assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
            let with = json!({"plan": plan["plan"], "skip": ["codex"]});
            house.ok("local.takeover", with);
            assert!(!house.has(mine));
        }
        house.follows();
        assert_eq!(house.waiting(), Vec::<Value>::new(), "{agent}");
        assert_eq!(house.read(&format!("{crane}/run.sh")), RUN);
    }
}

/// One of two goes back to where the other was not there yet. What Codex would lose then nobody
/// took back, so the last one goes first.
#[test]
fn what_is_taken_back_goes_the_way_it_came() {
    let house = beside_it("paper/cx/skills", "library/skills");
    house.new_script(RUN);
    house.accept(ITEM);
    let first = house.ok("sync.held", json!({}))["records"][0]["id"].clone();
    house.crane_comes();
    house.round();
    house.accept("claude-code:skill:crane");
    assert!(house.is_there());
    let undo = json!({"record": first});
    house.blocked_by(
        "sync.undo_apply",
        undo.clone(),
        ITEM,
        "claude-code:skill:crane",
    );
    let script = "paper/cx/skills/fold/run.sh";
    assert!(house.has(script) && house.has(&format!("{CLAUDE}/run.sh")));
    house.undoes_last("paper/cx/skills", STAYS);
    // It was not there before: nothing to go back to for Codex, which still reads it.
    assert!(house.has("paper/cx/skills/crane/run.sh"));
    assert!(!house.has("paper/cc/skills/crane/run.sh"));
    house.ok("sync.undo_apply", undo);
    assert!(!house.has(script) && !house.has(&format!("{CLAUDE}/run.sh")));
    assert!(!house.has("paper/cx/skills/crane"));
}

/// Hermes has a copy of its own, whatever the folder does. Not so Codex.
#[test]
fn a_copy_waits_as_well() {
    let house = furnished();
    house.remove_codex_program();
    let plan = house.without("codex");
    house.ok(
        "local.takeover",
        json!({"plan": plan["plan"], "skip": ["codex"]}),
    );
    house.set(|set| {
        let only = vec!["hermes".into()];
        set.only.skills.insert("fold".into(), only);
    });
    house.round();
    house.accepts_all();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    let (copy, item) = ("paper/hm/skills/fold", "hermes:skill:fold");
    assert!(house.home.join(copy).is_dir() && !house.home.join(copy).is_symlink());
    house.becomes(MINE, FOLDER);
    house.new_script(RUN);
    house.has_already(item, MINE, THEN);
    let scripts = || [MINE, copy].map(|at| house.has(&format!("{at}/run.sh")));
    assert_eq!(scripts(), [false; 2]);
    house.accepts_for_both(item, MINE);
    assert_eq!(scripts(), [true; 2]);
    assert!(house.is_there());
}

/// Both have the skill, and one of them is to have the script: whoever says so is told of Codex.
#[test]
fn one_of_two_that_takes_it_is_enough() {
    let house = beside_it(MINE, FOLDER);
    house.set(|set| {
        let both = vec!["claude-code".into(), "hermes".into()];
        set.only.skills.insert("fold".into(), both);
    });
    house.round();
    house.accepts_all();
    house.new_script(RUN);
    house.revokes(ITEM);
    house.round();
    assert!(!house.has(&format!("{MINE}/run.sh")));
    let other = "hermes:skill:fold";
    house.has_already(other, MINE, THEN);
    house.accepts_for_both(other, MINE);
    let at = [MINE, "paper/hm/skills/fold", CLAUDE];
    let scripts = at.map(|at| house.has(&format!("{at}/run.sh")));
    assert_eq!(scripts, [true, true, false]);
    assert!(house.is_there());
}

/// A connection runs code of that skill straight from the folder. It cannot have the new one
/// before the skill is decided, and Codex not before the connection is.
#[test]
fn a_connection_that_runs_it_waits_for_the_skill() {
    let house = beside_it(MINE, FOLDER);
    let server = "skills/fold/server.py";
    house.pushed_by_another(server, "one = 1\n");
    let crane = format!("transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"{server}\"]\n");
    house.pushed_by_another("mcp/crane.toml", &crane);
    house.set(|set| {
        set.mcp.push("crane".into());
        let only = vec!["claude-code".into()];
        set.only.mcp.insert("crane".into(), only);
    });
    house.round();
    house.accepts_all();
    assert!(house.is_there());

    house.pushed_by_another(server, "two = 2\n");
    house.round();
    let connection = "claude-code:mcp:crane";
    let mine = format!("{MINE}/server.py");
    let accept = json!({"item": connection, "decision": "accept"});
    house.blocked_by("sync.decide", accept, connection, ITEM);
    house.accepts_and_says(ITEM, MINE, STAYS);
    assert_eq!(house.read(&format!("{CLAUDE}/server.py")), "two = 2\n");
    assert_eq!(house.read(&mine), "one = 1\n");
    house.accept(connection);
    assert_eq!(house.read(&mine), "two = 2\n");
    house.follows();
}
