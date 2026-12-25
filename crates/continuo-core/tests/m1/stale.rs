//! G15: what a person agreed to is what happens. Anything that changes while they decide makes
//! the answer void, and nothing is written.
use crate::{
    lab::{for_three, Machine, Pair, SHARED, THREE, WITH_CODEX},
    mainline::{connect, furnish, import},
    record::{Case, Node},
};
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf};

const LINE: &[u8] = b"A line of my own.\n";

/// Somebody adds a line to an agent's file.
fn line(path: PathBuf) -> impl FnOnce() + Send + 'static {
    move || {
        let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(LINE).unwrap();
    }
}

#[test]
fn a_takeover_is_void_when_a_file_changes_meanwhile() {
    let mut case = Case::new("G15-takeover");
    let pair = Pair::new();
    let a = &pair.a;
    furnish(&pair);
    connect(&pair);
    import(a, &a.agents());
    let plan = || {
        let preview = a.ok("local.takeover_preview", json!({}));
        json!([preview["ready"], preview["plan"]])
    };
    // Something else with a name of its own: the text a takeover keeps, and a file it moves.
    // The changed skill is no longer the one in the library, which stops the takeover itself.
    for (name, path, code) in [
        ("a text", ".hermes/SOUL.md", "plan_changed"),
        ("a skill", ".claude/skills/fold/SKILL.md", "blocked"),
    ] {
        let was = fs::read(a.home.join(path)).unwrap();
        let before = plan();
        assert_eq!(before[0], true, "{before}");
        let mut expected = a.agents();
        if let Some(Node::File(text, _)) = expected.get_mut(&format!("~/{path}")) {
            text.extend(LINE);
        }
        a.meanwhile(line(a.home.join(path)));
        let answer = a.call("local.takeover", json!({"plan": before[1]}));
        case.refused(&format!("{name}: refused"), code, answer);
        case.tree(
            &format!("{name}: only the line is there"),
            &expected,
            &a.agents(),
        );
        case.fact(
            &format!("{name}: nothing was taken over"),
            json!(null),
            a.ok("local.status", json!({}))["takeover"].clone(),
        );
        fs::write(a.home.join(path), was).unwrap();
        case.fact(&format!("{name}: the old plan fits again"), before, plan());
    }
}

#[test]
fn a_change_of_layout_is_void_when_the_library_changes_meanwhile() {
    let mut case = Case::new("G15-layout");
    let mut files = for_three().to_vec();
    let alone = WITH_CODEX
        .split("\n[[targets]]\nid = \"codex\"")
        .next()
        .unwrap();
    files.push(("layouts/alone.toml", alone));
    let pair = Pair::sharing(&files, &THREE);
    let a = &pair.a;
    let layout = |m: &Machine| m.ok("local.status", json!({}))["layout"].clone();
    let active = layout(a);
    let before = a.agents();
    let preview = a.ok("layout.preview_switch", json!({"layout": "alone"}));
    // Another window saves an edit of the very layout.
    let other = a.again();
    a.meanwhile(move || {
        let read = other.ok("library.read", json!({"kind": "layout", "id": "alone"}));
        let text = read["content"]
            .as_str()
            .unwrap()
            .replace("Paper hall", "Paper desk");
        other.ok(
            "library.write",
            json!({"kind": "layout", "id": "alone", "content": text, "expected": read["version"]}),
        );
    });
    let params = json!({"layout": "alone", "plan": preview["digest"]});
    let answer = a.call("layout.select", params);
    case.refused("refused", "confirmation_stale", answer);
    case.fact("the layout stays", active, layout(a));
    case.tree("the agents stay", &before, &a.agents());
}

#[test]
fn taking_an_arrival_back_is_void_when_the_file_changes_meanwhile() {
    let mut case = Case::new("G15-undo");
    let pair = Pair::sharing(&SHARED, &["claude-code", "hermes"]);
    let (a, b) = (&pair.a, &pair.b);
    a.write(
        "skill",
        "fold",
        Some("scripts/crease.sh"),
        "#!/bin/sh\necho B\n",
    );
    a.accept();
    a.ok("sync.run", json!({}));
    b.alone();
    let accepted = b.ok(
        "sync.decide",
        json!({"item": "hermes:skill:fold", "decision": "accept"}),
    );
    let record: Value = json!({"record": accepted["record"]});
    let script = b.home.join(".hermes/skills/fold/scripts/crease.sh");
    let was = fs::read(&script).unwrap();
    b.meanwhile(line(script.clone()));
    let answer = b.call("sync.undo_apply", record.clone());
    case.refused("refused", "external_change", answer);
    let text = fs::read_to_string(&script).unwrap();
    case.fact(
        "the line stays",
        json!("#!/bin/sh\necho B\nA line of my own.\n"),
        json!(text),
    );
    fs::write(&script, was).unwrap();
    b.ok("sync.undo_apply", record);
    case.fact(
        "then it goes",
        json!("#!/bin/sh\necho A\n"),
        json!(fs::read_to_string(&script).unwrap()),
    );
}
