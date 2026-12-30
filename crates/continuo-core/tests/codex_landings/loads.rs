//! A connection that runs code straight out of the library (§12.16). That code is part of what
//! this machine approved: nothing moves the approved commit over a change of it unless the
//! person was told which connection loads it and which files changed.
use super::{
    at_once::{all_of, asked as change, checkout},
    decide::{round, waiting, LEDGER},
    *,
};
use std::collections::BTreeSet;

const TARGET: &str = "claude-desk";
const CRANE: &str = "claude-desk:mcp:crane";
/// In a skill no landing installs: only the connection has to do with it.
const SERVER: &str = "skills/tool/server.py";

/// Another device sends other code.
fn code(lab: &Lab, text: &str) -> String {
    lab.landed(&[(SERVER, text.as_bytes(), false)])
}

/// Somebody checked the library out at other code themselves.
fn moved(lab: &Lab, text: &str) -> String {
    let head = code(lab, text);
    git(&lab.library(), &["checkout", "--quiet", "--detach", &head]);
    head
}

/// All of what the change stopped.
fn both(lab: &Lab, decision: &str) -> Value {
    done(all_of(lab, change(lab).into_values().collect(), decision))
}

/// Two landings are applied with a connection that runs [`SERVER`].
fn loading() -> (Lab, String) {
    let lab = house();
    let skill = b"---\nname: tool\ndescription: Folds.\n---\n\nFold.\n";
    let crane = format!("transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"{SERVER}\"]\n");
    let common = b"title = \"Shared\"\nalways = [\"house\"]\nmcp = [\"crane\"]\n";
    lab.reviewed(&[
        ("skills/tool/SKILL.md", skill, false),
        ("mcp/crane.toml", crane.as_bytes(), false),
        ("sets/common.toml", common, false),
    ]);
    let head = lab.reviewed(&[(SERVER, b"one = 1\n", false)]);
    apply(&lab, TARGET);
    apply(&lab, "claude-trip");
    assert_eq!(approved(&lab, TARGET), head);
    (lab, head)
}

/// The commit this machine approved the connection of `target` at.
fn approved(lab: &Lab, target: &str) -> String {
    let ledger: Value = serde_json::from_str(&text(lab, LEDGER)).unwrap();
    let commit = &ledger["landings"][target]["commits"]["mcp:crane"];
    commit
        .as_str()
        .unwrap_or_else(|| panic!("{ledger:#}"))
        .to_owned()
}

/// The only effect names the connection and the file that changed.
fn named(effects: &Value) {
    let all = effects.as_array().unwrap();
    assert_eq!(all.len(), 1, "{effects:#}");
    assert_eq!(all[0]["kind"], "executable_content", "{effects:#}");
    assert_eq!(all[0]["entry"], "crane", "{effects:#}");
    let detail = all[0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("「crane」") && detail.contains(SERVER),
        "{detail}"
    );
    assert!(!detail.contains("SKILL.md"), "{detail}");
}

/// With the checkout at other code already, applying a landing approves what it runs then.
#[test]
fn applying_says_that_the_code_changed() {
    let (lab, old) = loading();
    let skill = b"---\nname: tool\ndescription: Folds.\n---\n\nFold twice.\n";
    lab.reviewed(&[("skills/tool/SKILL.md", skill, false)]);
    let head = moved(&lab, "two = 2\n");

    let params = json!({ "target": TARGET });
    let plan = lab.ok("local.plan", params.clone());
    for file in plan["files"].as_array().unwrap() {
        assert_eq!(file["change"], "unchanged", "{plan:#}");
    }
    named(&plan["effects"]);
    for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
        let refused = lab.service.call(&caller, "local.apply", params.clone());
        assert_eq!(refused.unwrap_err().code, "needs_local_confirmation");
    }
    assert_eq!(approved(&lab, TARGET), old);

    let (result, shown) = grades::check("local.apply mcp and script", || {
        lab.confirmed("local.apply", params.clone())
    });
    done((result, shown.clone()));
    named(&serde_json::to_value(&shown[0].effects).unwrap());
    assert_eq!(approved(&lab, TARGET), head);
    assert_eq!(lab.ok("local.plan", params)["effects"], json!([]));

    // That was one landing. The other one still has to be asked.
    assert_eq!(approved(&lab, "claude-trip"), old);
    round(&lab);
    assert_eq!(approved(&lab, "claude-trip"), old);
    let held = waiting(&lab);
    assert!(held.contains_key("claude-trip:mcp:crane") && !held.contains_key(CRANE));
}

/// A rollback puts files of the agents back. The checkout stays, so a connection that is the
/// same before and after stays approved with what is there; one that would go back to an approval
/// of other code does not go back.
#[test]
fn rolling_back_leaves_the_code() {
    let (lab, old) = loading();
    // Only an apply that wrote an agent's file can be taken back.
    let desk = note("Desk", "Use the green swatches.\n");
    lab.reviewed(&[("notes/desk.md", desk.as_bytes(), false)]);
    let head = moved(&lab, "two = 2\n");
    let mut last = apply(&lab, TARGET)["receipt"].clone();
    for green in [false, true] {
        assert_eq!(approved(&lab, TARGET), head);
        let params = json!({ "receipt": last });
        let preview = lab.ok("local.rollback_preview", params.clone());
        assert_eq!(preview["effects"], json!([]), "{preview:#}");
        last = done(lab.confirmed("local.rollback", params))["receipt"].clone();
        let now = text(&lab, ".claude-desk/CLAUDE.md");
        assert_eq!(now.contains("green swatches"), green, "{now}");
    }
    assert_eq!(approved(&lab, TARGET), head);

    let crane =
        format!("transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"-u\", \"{SERVER}\"]\n");
    lab.reviewed(&[("mcp/crane.toml", crane.as_bytes(), false)]);
    let head = moved(&lab, "three = 3\n");
    let last = apply(&lab, TARGET)["receipt"].clone();
    assert_eq!(approved(&lab, TARGET), head);
    let was = (text(&lab, LEDGER), text(&lab, ".claude-desk/.claude.json"));
    let params = json!({ "receipt": last });
    let preview = lab.fail("local.rollback_preview", params.clone(), "blocked");
    let (e, shown) = lab.confirmed("local.rollback", params);
    assert!(shown.is_empty());
    for e in [preview, e.unwrap_err()] {
        let details = e.details.unwrap();
        assert_eq!(e.code, "blocked");
        assert_eq!(details["item"], CRANE);
        assert_eq!(details["holding"][0]["item"], CRANE);
        // No later write is the reason.
        assert_eq!(details["first"], Value::Null);
        assert!(details["next"]
            .as_str()
            .unwrap()
            .contains("sync.undo_apply"));
    }
    assert_eq!(
        (text(&lab, LEDGER), text(&lab, ".claude-desk/.claude.json")),
        was
    );
    assert_ne!(old, head);
}

/// The person does not want that code, by refusing it or by taking it back. Whatever else
/// changes, it is not asked about again; the next change of the code is.
#[test]
fn a_refusal_lasts_until_the_code_is_another() {
    let (lab, old) = loading();
    let mut count = 0;
    let mut else_changes = || {
        count += 1;
        let words = note("Desk", &format!("Fold it {count} times.\n"));
        lab.landed(&[("notes/desk.md", words.as_bytes(), false)]);
        round(&lab);
        assert!(text(&lab, ".claude-desk/CLAUDE.md").contains(&format!("{count} times")));
    };
    let runs = || fs::read_to_string(lab.library().join(SERVER)).unwrap();
    let waits = |what: &str, wanted: bool| {
        assert_eq!(waiting(&lab).contains_key(CRANE), wanted, "{what}");
        assert_eq!(approved(&lab, TARGET), old, "{what}");
        assert_eq!(runs(), "one = 1\n", "{what}");
    };
    code(&lab, "two = 2\n");
    round(&lab);
    let version = || {
        let held = lab.ok("sync.held", json!({}))["held"].clone();
        let mut rows = held.as_array().unwrap().iter();
        rows.find(|h| h["item"] == CRANE).unwrap()["version"].clone()
    };
    let seen = version();
    else_changes();
    waits("the same question", true);
    assert_eq!(version(), seen);
    both(&lab, "revoke");
    waits("refused", false);
    else_changes();
    waits("refused, and something else changed", false);

    code(&lab, "three = 3\n");
    round(&lab);
    waits("other code", true);
    let record = both(&lab, "accept")["record"].clone();
    assert_eq!(runs(), "three = 3\n");
    done(lab.confirmed("sync.undo_apply", json!({ "record": record })));
    waits("taken back", false);
    else_changes();
    waits("taken back, and something else changed", false);
    code(&lab, "four = 4\n");
    round(&lab);
    waits("other code after that", true);
    both(&lab, "accept");
    assert_ne!(approved(&lab, TARGET), old);
    assert_eq!(runs(), "four = 4\n");
    else_changes();
    assert!(!waiting(&lab).contains_key(CRANE));
}

/// Rounds, decisions about something else and another layout leave it where it is.
#[test]
fn nothing_else_moves_it() {
    let (lab, _) = loading();
    let house = note("House rules", "Run !`paper-date`.\n");
    let layout = LAYOUT.replace("Paper house", "Other house");
    lab.reviewed(&[
        ("notes/house.md", house.as_bytes(), false),
        ("layouts/other.toml", layout.as_bytes(), false),
    ]);
    let old = checkout(&lab);
    let head = code(&lab, "two = 2\n");
    let stays = |what: &str| {
        let at = approved(&lab, TARGET);
        let runs = git(&lab.staging(), &["show", &format!("{at}:{SERVER}")]);
        assert_eq!(runs, "one = 1", "{what}");
        assert!(waiting(&lab).contains_key(CRANE), "{what}");
    };
    round(&lab);
    stays("a round");
    let item = json!({"item": "claude-desk:always:house", "decision": "accept"});
    done(lab.confirmed("sync.decide", item));
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("paper-date"));
    stays("another decision");
    assert_eq!(checkout(&lab), old);
    // What is live can be applied in the meantime, and nothing else is.
    let plan = lab.ok("local.plan", json!({ "target": TARGET }));
    assert_eq!(plan["effects"], json!([]));
    assert_eq!(apply(&lab, TARGET)["writes"], 0);
    // Another layout would need the checkout at what the library has.
    lab.fail(
        "layout.preview_switch",
        json!({"layout": "other"}),
        "blocked",
    );
    stays("another layout");

    let (result, shown) = all_of(&lab, change(&lab).into_values().collect(), "accept");
    let record = done((result, shown.clone()))["record"].clone();
    named(&serde_json::to_value(&shown[0].effects).unwrap());
    assert_eq!(approved(&lab, TARGET), head);
    assert_eq!(checkout(&lab), head);
    let undo = json!({ "record": record });
    let (result, shown) = grades::check("sync.undo_apply script", || {
        lab.confirmed("sync.undo_apply", undo)
    });
    done((result, shown.clone()));
    named(&serde_json::to_value(&shown[0].effects).unwrap());
    assert_eq!(approved(&lab, TARGET), old);
}

#[test]
fn a_takeover_says_it_too() {
    let (lab, old) = loading();
    moved(&lab, "two = 2\n");
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let effects = preview["effects"].as_array().unwrap().iter();
    let code: Vec<&Value> = effects
        .filter(|e| e["kind"] == "executable_content")
        .collect();
    named(&json!(code));
    assert_eq!(approved(&lab, TARGET), old);
}

/// Words that change next to it are no code, and the commit goes along without a question.
#[test]
fn words_do_not_count() {
    let (lab, old) = loading();
    let text = note("House rules", "Label every folder.\n");
    let head = lab.reviewed(&[("notes/house.md", text.as_bytes(), false)]);
    assert_ne!(old, head);
    let params = json!({ "target": TARGET });
    assert_eq!(lab.ok("local.plan", params.clone())["effects"], json!([]));
    let mcp = Caller::mcp(Policy::FULL);
    lab.service.call(&mcp, "local.apply", params).unwrap();
    assert_eq!(approved(&lab, TARGET), head);
}

/// Landing [`TARGET`] with these connections, by ID and the fields of each. `HOME` in `vars` is
/// the home directory, `way` in there is a link to the library and `words` one to a file of it.
fn connected(all: &[(&str, &str)], vars: &str, files: &[(&str, &[u8], bool)]) -> Lab {
    let lab = house();
    for (name, to) in [("way", ""), ("words", "skills/tool/run.md")] {
        std::os::unix::fs::symlink(lab.library().join(to), lab.home.join(name)).unwrap();
    }
    let local = lab.home.join(".config/continuo/local.toml");
    let text = fs::read_to_string(&local).unwrap();
    let vars = vars.replace("HOME", lab.home.to_str().unwrap());
    fs::write(&local, format!("{text}\n[vars]\n{vars}\n")).unwrap();
    let ids: Vec<&str> = all.iter().map(|(id, _)| *id).collect();
    let common = format!("title = \"Shared\"\nalways = [\"house\"]\nmcp = {ids:?}\n");
    let connections: Vec<(String, String)> = all
        .iter()
        .map(|(id, fields)| {
            let text = format!("transport = \"stdio\"\n{fields}\n");
            (format!("mcp/{id}.toml"), text)
        })
        .collect();
    let mut put = files.to_vec();
    put.push(("skills/tool/SKILL.md", FOLD.as_bytes(), false));
    put.push(("sets/common.toml", common.as_bytes(), false));
    for (path, text) in &connections {
        put.push((path, text.as_bytes(), false));
    }
    lab.reviewed(&put);
    apply(&lab, TARGET);
    lab
}

/// The library file `file` gets other text: the connections that is said about, which is the
/// same before a round and by it. An agent cannot apply it.
fn asked(lab: &Lab, file: &str) -> BTreeSet<String> {
    lab.reviewed(&[(file, b"other = 2\n", false)]);
    let params = json!({ "target": TARGET });
    let effects = lab.ok("local.plan", params.clone())["effects"].clone();
    let said: BTreeSet<String> = effects
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            assert_eq!(e["kind"], "executable_content", "{e:#}");
            assert!(e["detail"].as_str().unwrap().contains(file), "{e:#}");
            e["entry"].as_str().unwrap().to_owned()
        })
        .collect();
    let mcp = lab
        .service
        .call(&Caller::mcp(Policy::FULL), "local.apply", params);
    if !said.is_empty() {
        assert_eq!(mcp.unwrap_err().code, "needs_local_confirmation");
    }
    round(lab);
    let prefix = format!("{TARGET}:mcp:");
    let held = waiting(lab).into_keys();
    let held: BTreeSet<String> = held
        .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
        .collect();
    assert_eq!(held, said);
    said
}

fn ids(all: &[&str]) -> BTreeSet<String> {
    all.iter().map(|id| (*id).to_owned()).collect()
}

/// A program at a fixed place may be given code out of the library, or be part of it. A
/// variable says where that is, in any of the ways `local.toml` can.
#[test]
fn a_path_that_leads_into_the_library() {
    const FILE: &str = "skills/tool/serve.py";
    let run = |arg: &str| format!("command = \"/opt/bin/serve\"\nargs = [\"{arg}\"]");
    let all = [
        ("absolute", run("${var:lib}/skills/tool/serve.py")),
        ("tilde", run("${var:tilde}/skills/tool/serve.py")),
        ("home", run("${var:home}/skills/tool/serve.py")),
        ("link", run("${var:link}/skills/tool/serve.py")),
        ("flag", run("--code=${var:lib}/skills/tool/serve.py")),
        ("unnamed", run("${home}/library/skills/tool/serve.py")),
        ("others", run("${var:up}/lib*/skills/tool/serve.py")),
        ("part", run("${var:lib}#tool")),
        (
            "program",
            "command = \"${var:lib}/skills/tool/serve.py\"".to_owned(),
        ),
        (
            "settings",
            "command = \"/opt/bin/serve\"\nenv = { TOOL_DIR = \"${var:link}/skills/tool\" }"
                .to_owned(),
        ),
        // This one has nothing to do with the library.
        ("outside", run("${var:other}/serve.py")),
    ];
    let all: Vec<(&str, &str)> = all.iter().map(|(id, f)| (*id, f.as_str())).collect();
    let vars = "lib = \"HOME/library\"\ntilde = \"~/library\"\nhome = \"${home}/library\"\nlink = \"HOME/way\"\nup = \"HOME\"\nother = \"HOME/elsewhere\"";
    let lab = connected(&all, vars, &[(FILE, b"one = 1\n", false)]);
    let mut wanted: Vec<&str> = all.iter().map(|(id, _)| *id).collect();
    wanted.pop();
    assert_eq!(asked(&lab, FILE), ids(&wanted));
}

/// Markdown is words, but not to a connection that may run it: one that names such a file, or
/// where nobody can tell what it reads. Then it does not matter which file it is.
#[test]
fn words_count_for_a_connection_that_may_run_them() {
    let run = |command: &str, arg: &str| format!("command = \"{command}\"\nargs = [\"{arg}\"]");
    let line = |line: &str| format!("command = \"sh\"\nargs = [\"-c\", \"{line}\"]");
    let all = [
        ("shell", run("sh", "skills/tool/run.md")),
        ("inside", run("python3", "skills/tool/RUN.md")),
        ("line", line("cd skills/tool; sh ./run.md")),
        ("others", line("cat ${var:link}/skills/tool/*.md | sh")),
        ("variable", line("f=run; sh skills/tool/$f.md")),
        ("link", run("python3", "~/words")),
        (
            "path",
            run("/opt/bin/serve", "${var:link}/skills/tool/run.md"),
        ),
        ("script", run("python3", "skills/tool/server.py")),
        ("package", run("npx", "paper-crane")),
    ];
    let all: Vec<(&str, &str)> = all.iter().map(|(id, f)| (*id, f.as_str())).collect();
    let lab = connected(
        &all,
        "link = \"HOME/way\"",
        &[
            ("skills/tool/run.md", b"echo one\n", false),
            ("skills/tool/more.md", b"Fold.\n", false),
        ],
    );
    let mut any: Vec<&str> = all.iter().map(|(id, _)| *id).collect();
    any.truncate(all.len() - 2);
    assert_eq!(asked(&lab, "skills/tool/more.md"), ids(&any));
}

/// What is started from a package gets a pattern or a variable as it is written, so another note
/// is nothing to it. Code still is, and so is a note where a shell, a path or Markdown is meant.
#[test]
fn a_note_is_nothing_to_a_package_that_gets_a_pattern() {
    let run = |command: &str, args: &str| format!("command = \"{command}\"\nargs = [{args}]");
    let all = [
        (
            "variable",
            run("npx", "\"-y\", \"remote\", \"--header\", \"${env:AUTH}\""),
        ),
        ("extra", run("uvx", "\"paper-server[cli]>=1.2\"")),
        ("star", run("npx", "\"paper\", \"--allow\", \"*\"")),
        ("path", run("npx", "\"paper\", \"skills/*\"")),
        ("markdown", run("uvx", "\"paper\", \"*.md\"")),
        ("line", run("npx", "\"-c\", \"paper *\"")),
        (
            "part",
            run("npx", "\"remote\", \"Authorization:${env:AUTH}\""),
        ),
    ];
    let all: Vec<(&str, &str)> = all.iter().map(|(id, f)| (*id, f.as_str())).collect();
    let files: [(&str, &[u8], bool); 2] = [
        ("skills/tool/more.md", b"Fold.\n", false),
        ("skills/tool/serve.py", b"one = 1\n", false),
    ];
    let every: Vec<&str> = all.iter().map(|(id, _)| *id).collect();
    for (file, stopped) in [
        ("skills/tool/more.md", &every[3..]),
        ("skills/tool/serve.py", &every),
    ] {
        let lab = connected(&all, "link = \"HOME/way\"", &files);
        assert_eq!(asked(&lab, file), ids(stopped), "{file}");
    }
}
