//! G14: what arrives is graded by what it does where it ends up. Only words come in by
//! themselves; everything else waits for a person, and says what it is.
use crate::{
    lab::{for_three, Machine, Pair, SHARED, THREE},
    mainline::from_a_copy,
    record::Case,
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs};

struct Edit {
    name: &'static str,
    act: fn(&Machine),
    /// The entries that wait at every agent, and what each is said to do. None for words.
    waits: &'static [(&'static str, &'static [&'static str])],
}

const SAME: &str = "Fold once.\nToday is !`paper-date`.\n";

fn note(m: &Machine, text: &str) {
    m.write("note", "rules", None, text);
}

fn skill(m: &Machine, head: &str, body: &str) {
    let text = format!("---\nname: fold\ndescription: Fold a paper crane\n{head}---\n{body}");
    m.write("skill", "fold", None, &text);
}

fn file(m: &Machine, path: &str, text: &str, executable: bool) {
    let read = m.ok("library.read", json!({"kind": "skill", "id": "fold"}));
    m.ok(
        "library.write",
        json!({"kind": "skill", "id": "fold", "path": path, "content": text,
            "executable": executable, "expected": read["version"]}),
    );
}

fn press(m: &Machine, args: &str) {
    let text = format!("transport = \"stdio\"\ncommand = \"press-a\"\nargs = [{args}]\n");
    m.write("mcp", "press", None, &text);
}

const EDITS: [Edit; 12] = [
    Edit {
        name: "words of a note",
        act: |m| note(m, "Label every folder twice.\n"),
        waits: &[],
    },
    Edit {
        name: "words of a skill",
        act: |m| skill(m, "", "Fold once.\nThen rest.\n"),
        waits: &[],
    },
    Edit {
        name: "a command in a note",
        act: |m| note(m, SAME),
        waits: &[("always:rules", &["dynamic_command"])],
    },
    Edit {
        name: "the same text in a skill",
        act: |m| skill(m, "", SAME),
        waits: &[("skill:fold", &["dynamic_command"])],
    },
    Edit {
        name: "words beside that command",
        act: |m| note(m, &format!("{SAME}\nLabel every folder.\n")),
        waits: &[],
    },
    Edit {
        name: "a tool a skill may use",
        act: |m| skill(m, "allowed-tools: Bash(*)\n", SAME),
        waits: &[("skill:fold", &["tool_permission"])],
    },
    Edit {
        name: "a plain file of the skill",
        act: |m| file(m, "references/size.md", "Seven by seven.\n", false),
        waits: &[],
    },
    Edit {
        name: "the same file made executable",
        act: |m| file(m, "references/size.md", "Seven by seven.\n", true),
        waits: &[("skill:fold", &["executable_bit", "executable_content"])],
    },
    Edit {
        name: "what a script needs",
        act: |m| file(m, "scripts/requirements.txt", "paper-press==2\n", false),
        // `press-a` is no fixed path, so nobody knows that it does not load this.
        waits: &[
            ("mcp:press", &["executable_content"]),
            ("skill:fold", &["executable_content"]),
        ],
    },
    Edit {
        name: "a file from outside",
        act: |m| note(m, &format!("{SAME}\n@~/paper-extra.md\n")),
        waits: &[("always:rules", &["external_reference"])],
    },
    Edit {
        name: "an argument of a connection",
        act: |m| press(m, "\"--tray\", \"two\""),
        waits: &[("mcp:press", &["mcp_connection"])],
    },
    Edit {
        name: "the last use of a skill",
        act: |m| {
            m.write(
                "set",
                "common",
                None,
                "title = \"Common\"\nalways = [\"rules\"]\nmcp = [\"press\"]\n",
            )
        },
        waits: &[("skill:fold", &["deletion"])],
    },
];

/// What waits, and what it is said to do there.
fn waiting(m: &Machine) -> Value {
    let held = m.ok("sync.held", json!({}))["held"].clone();
    let mut rows: Vec<(String, BTreeSet<String>)> = (held.as_array().unwrap().iter())
        .map(|row| {
            let kinds = row["effects"].as_array().unwrap().iter();
            let kinds = kinds.map(|e| e["kind"].as_str().unwrap().to_owned());
            (row["item"].as_str().unwrap().to_owned(), kinds.collect())
        })
        .collect();
    rows.sort();
    json!(rows)
}

fn expected(waits: &[(&str, &[&str])]) -> Value {
    let at = |t| {
        waits
            .iter()
            .map(move |(e, kinds)| json!([format!("{t}:{e}"), kinds]))
    };
    json!(THREE.into_iter().flat_map(at).collect::<Vec<_>>())
}

#[test]
fn only_words_come_in_by_themselves() {
    let mut case = Case::new("G14");
    let pair = Pair::sharing(&for_three(), &THREE);
    let (a, b) = (&pair.a, &pair.b);
    for edit in &EDITS {
        (edit.act)(a);
        if !edit.waits.is_empty() {
            a.accept();
        }
        a.ok("sync.run", json!({}));
        let before = b.agents();
        b.alone();
        case.fact(
            &format!("{}: what waits", edit.name),
            expected(edit.waits),
            waiting(b),
        );
        if edit.waits.is_empty() {
            case.tree(&format!("{}: there", edit.name), &a.agents(), &b.agents());
            continue;
        }
        let found = b.agents();
        // While a connection waits for the code it may load, the library stays where it was.
        let places: &[&str] = match edit.waits {
            [("skill:fold", _)] => &[".claude", ".agents"],
            _ => &[],
        };
        let before = from_a_copy(before, &found, places);
        case.tree(&format!("{}: not yet", edit.name), &before, &found);
        b.accept();
        case.tree(&format!("{}: agreed", edit.name), &a.agents(), &b.agents());
    }
}

/// A hand edit is settled first, and what waited behind it is still asked about. A file nobody
/// can read stops only the entry it holds.
#[test]
fn a_hand_edit_and_an_unreadable_file_come_first() {
    let mut case = Case::new("G14-first");
    let pair = Pair::sharing(&for_three(), &THREE);
    let (a, b) = (&pair.a, &pair.b);
    let text = fs::read_to_string(b.home.join(".claude/CLAUDE.md")).unwrap();
    let words = SHARED[0].1;
    b.put(".claude/CLAUDE.md", &text.replace(words, "Mine.\n"));
    let config = fs::read_to_string(b.home.join(".hermes/config.yaml")).unwrap();
    let broken = format!("{config}tools: [\n");
    b.put(".hermes/config.yaml", &broken);
    let mine = b.agents();

    note(a, SAME);
    press(a, "\"--tray\", \"two\"");
    a.accept();
    a.ok("sync.run", json!({}));
    b.alone();
    case.tree("nothing arrives by itself", &mine, &b.agents());
    for (item, code) in [
        ("claude-code:always:rules", "external_change"),
        ("hermes:mcp:press", "blocked"),
    ] {
        let answer = b.call("sync.decide", json!({"item": item, "decision": "accept"}));
        case.refused(&format!("{item}: accepted too early"), code, answer);
    }
    case.tree("no answer goes over them", &mine, &b.agents());

    b.ok(
        "local.reclaim",
        json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": "restore"}),
    );
    b.put(".hermes/config.yaml", &config);
    b.alone();
    case.fact(
        "both are still asked about",
        json!([
            ["claude-code:always:rules", ["dynamic_command"]],
            ["claude-code:mcp:press", ["mcp_connection"]],
            ["codex:always:rules", ["dynamic_command"]],
            ["codex:mcp:press", ["mcp_connection"]],
            ["hermes:always:rules", ["dynamic_command"]],
            ["hermes:mcp:press", ["mcp_connection"]],
        ]),
        waiting(b),
    );
    b.accept();
    case.tree("agreed", &a.agents(), &b.agents());
}
