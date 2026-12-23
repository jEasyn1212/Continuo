//! G9, G19: what may run and comes from the other machine waits here, and until somebody at this
//! machine agrees every agent reads the bytes that were agreed to before.
use crate::{
    lab::{Machine, Pair, SHARED, TWO},
    record::{Case, Tree},
};
use continuo_core::v2::contract::{Caller, Policy};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

const TEXTS: [&str; 2] = ["~/.claude/CLAUDE.md", "~/.hermes/SOUL.md"];
const RUNS: [&str; 4] = [
    "claude-code:mcp:press",
    "claude-code:skill:fold",
    "hermes:mcp:press",
    "hermes:skill:fold",
];
const SKILLS: [&str; 2] = ["claude-code:skill:fold", "hermes:skill:fold"];

/// `tree` with the instructions `other` has.
fn texts_of(tree: &Tree, other: &Tree) -> Tree {
    let mut tree = tree.clone();
    for path in TEXTS {
        tree.insert(path.into(), other[path].clone());
    }
    tree
}

/// The lines of a diff that differ, by file, sorted.
fn lines(changes: &Value) -> Value {
    let files = changes.as_array().unwrap().iter().map(|file| {
        let diff = file["diff"].as_str().unwrap_or_default().lines();
        let mut lines: Vec<_> = diff
            .filter(|l| l.starts_with(['+', '-']) && !l.starts_with("+++") && !l.starts_with("---"))
            .collect();
        lines.sort();
        json!([file["path"], lines])
    });
    files.collect()
}

fn publish(m: &Machine) {
    m.ok("sync.run", json!({}));
}

/// A new script at the first machine, which agrees to it there.
fn crease(a: &Machine, name: &str) {
    let text = format!("#!/bin/sh\necho {name}\n");
    a.write("skill", "fold", Some("scripts/crease.sh"), &text);
    a.accept();
    publish(a);
}

#[test]
fn a_script_and_a_command_from_the_other_machine_wait_for_this_one() {
    let mut case = Case::new("G9");
    let pair = Pair::sharing(&SHARED, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    let first = b.agents();

    // A lives here. B changes a script and a command, and the words of a note.
    let press = "transport = \"stdio\"\ncommand = \"press-b\"\nargs = []\n";
    a.write("mcp", "press", None, press);
    a.accept();
    a.write("note", "rules", None, "Label every folder twice.\n");
    crease(a, "B");
    let round = b.alone();
    let second = texts_of(&first, &a.agents());
    case.tree("B: only the words arrive", &second, &b.agents());
    case.fact("B: what waits", json!(RUNS), json!(b.waiting()));

    // C changes only the words of the skill, which arrive by themselves where B was agreed to.
    let words = SHARED[1].1.replace("once", "twice");
    a.write("skill", "fold", None, &words);
    publish(a);
    b.alone();
    case.tree("C: every agent still reads A", &second, &b.agents());
    let held = b.ok("sync.held", json!({}))["held"].clone();
    for item in held.as_array().unwrap() {
        if item["item"].as_str().unwrap().ends_with("skill:fold") {
            case.fact(
                &format!("C: {} shows A to C", item["item"]),
                json!([
                    ["skills/fold/SKILL.md", ["+Fold twice.", "-Fold once."]],
                    ["skills/fold/scripts/crease.sh", ["+echo B", "-echo A"]],
                ]),
                lines(&item["changes"]),
            );
        }
    }

    // Nobody else can agree, and writing the agents again does not let it through.
    for (who, caller) in [
        ("web", Caller::web(Policy::FULL)),
        ("mcp", Caller::mcp(Policy::FULL)),
        ("background", Caller::background(Policy::FULL)),
        ("script", Caller::cli_batch(Policy::FULL)),
    ] {
        let params = json!({"item": RUNS[1], "decision": "accept"});
        case.refused(
            &format!("C: {who} cannot accept"),
            "needs_local_confirmation",
            b.by(caller, "sync.decide", params),
        );
    }
    for target in TWO {
        let applied = b.ok("local.apply", json!({"target": target}));
        case.fact(
            &format!("C: applying {target} does not go around it"),
            json!(0),
            applied["writes"].clone(),
        );
    }
    case.tree("C: nothing changed", &second, &b.agents());

    b.accept();
    case.tree("C: accepted", &a.agents(), &b.agents());

    // The words of B are taken back here only, and stay so.
    let head = || b.ok("sync.status", json!({}))["head"].clone();
    let before = head();
    b.ok(
        "sync.undo_apply",
        json!({"record": round["apply"]["record"]}),
    );
    case.fact("undone: the library keeps them", before, head());
    let back = texts_of(&a.agents(), &first);
    case.tree("undone: the earlier words", &back, &b.agents());
    b.alone();
    case.tree("undone: they do not come back", &back, &b.agents());

    // The first machine changes them again: now this one is asked.
    a.write("note", "rules", None, "Label every folder in blue.\n");
    publish(a);
    b.alone();
    case.tree("changed again: it asks first", &back, &b.agents());
    case.fact(
        "changed again: what waits",
        json!(["claude-code:always:rules", "hermes:always:rules"]),
        json!(b.waiting()),
    );
    b.accept();
    case.tree("changed again: accepted", &a.agents(), &b.agents());
}

/// The approved copy of the script that the agents read while the library is ahead.
fn copy(m: &Machine) -> PathBuf {
    let link = fs::read_link(m.home.join(".claude/skills/fold")).unwrap();
    let copies = m.home.join(".config/continuo/out/held");
    assert!(link.starts_with(&copies), "{link:?}");
    link.join("scripts/crease.sh")
}

#[test]
fn nothing_but_an_answer_lets_it_through() {
    let mut case = Case::new("G19");
    // A program at a fixed place reads nothing of the library, so the library may move on and
    // Claude Code gets a copy of what was approved. (In G9 the library itself waits.)
    let press = SHARED[3].1.replace("press-a", "/usr/local/bin/press-a");
    let mut files = SHARED;
    files[3].1 = &press;
    let pair = Pair::sharing(&files, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    let config = b.home.join(".config/continuo");
    crease(a, "B");
    b.alone();
    // While it waits Claude Code reads a copy of what was approved.
    let approved = b.agents();
    let script = copy(b);
    case.fact(
        "what Claude Code reads",
        json!(SHARED[2].1),
        json!(fs::read_to_string(&script).unwrap()),
    );

    // What can be made again is gone.
    for cache in ["cache", "index"] {
        let _ = fs::remove_dir_all(config.join(cache));
    }
    b.alone();
    case.tree("caches gone", &approved, &b.agents());
    case.fact("caches gone: it waits", json!(SKILLS), json!(b.waiting()));

    // Nothing at all is taken automatically.
    let local = fs::read_to_string(config.join("local.toml")).unwrap();
    b.put(
        ".config/continuo/local.toml",
        &format!("auto_apply = \"off\"\n{local}"),
    );
    a.write("note", "rules", None, "Label every folder twice.\n");
    publish(a);
    b.alone();
    case.tree("automatic off", &approved, &b.agents());
    let mut both = [
        &SKILLS[..],
        &["claude-code:always:rules", "hermes:always:rules"],
    ]
    .concat();
    both.sort();
    case.fact("automatic off: it waits", json!(both), json!(b.waiting()));
    b.put(".config/continuo/local.toml", &local);

    // Hermes is of a version nobody has checked: only read.
    let version = ".hermes/hermes-agent/VERSION";
    let known = fs::read_to_string(b.home.join(version)).unwrap();
    b.put(version, "99.0.0\n");
    let hermes = |tree: Tree| -> Tree {
        let mine = tree.into_iter();
        mine.filter(|(path, _)| path.starts_with("~/.hermes") && !path.ends_with("VERSION"))
            .collect()
    };
    let before = hermes(b.agents());
    b.alone();
    case.tree("Hermes unknown: not touched", &before, &hermes(b.agents()));
    case.fact(
        "Hermes unknown: the script waits everywhere",
        json!([true, true]),
        SKILLS
            .map(|s| b.waiting().iter().any(|w| w == s))
            .to_vec()
            .into(),
    );
    let answer = b.call(
        "sync.decide",
        json!({"item": SKILLS[1], "decision": "accept"}),
    );
    case.refused("Hermes unknown: nor by an answer", "blocked", answer);
    b.put(version, &known);
    // The next round still compares with what the unknown version could do; the one after applies.
    b.alone();
    b.alone();
    let words = texts_of(&approved, &a.agents());
    case.tree("Hermes known again: the words", &words, &b.agents());

    // Somebody wrote into the approved copy.
    let was = fs::read(&script).unwrap();
    fs::write(&script, "#!/bin/sh\necho not from here\n").unwrap();
    let theirs = b.agents();
    let round = b
        .by(Caller::background(Policy::FULL), "sync.run", json!({}))
        .unwrap();
    case.fact(
        "copy changed: the round says so",
        json!("external_change"),
        round["apply"]["error"]["code"].clone(),
    );
    case.tree("copy changed: kept as evidence", &theirs, &b.agents());
    case.refused(
        "copy changed: nothing is applied on top of it",
        "external_change",
        b.call(
            "sync.decide",
            json!({"item": SKILLS[0], "decision": "accept"}),
        ),
    );
    case.tree("copy changed: still kept", &theirs, &b.agents());
    fs::write(&script, was).unwrap();

    b.accept();
    case.tree("accepted", &a.agents(), &b.agents());
}
