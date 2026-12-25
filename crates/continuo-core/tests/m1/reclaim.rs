//! G13: what a person changed in the file of an agent is taken into the library, put back, or
//! left to them. What the agents share changes everywhere and nothing else is lost.
use crate::{
    lab::{for_three, Pair, THREE},
    record::{Case, Node, Tree},
};
use continuo_core::v2::contract::{Caller, Policy};
use serde_json::{json, Value};
use std::fs;

const TEXTS: [&str; 3] = [".claude/CLAUDE.md", ".codex/AGENTS.md", ".hermes/SOUL.md"];
const CONNECTIONS: [&str; 3] = [".claude.json", ".codex/config.toml", ".hermes/config.yaml"];

/// `tree` with `from` replaced in these files.
fn with(tree: &Tree, files: &[&str], from: &str, to: &str) -> Tree {
    let mut tree = tree.clone();
    for path in files {
        let Some(Node::File(bytes, _)) = tree.get_mut(&format!("~/{path}")) else {
            panic!("{path}")
        };
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{path}: {text}");
        *bytes = text.replace(from, to).into_bytes();
    }
    tree
}

fn kinds(effects: &Value) -> Vec<&str> {
    let effects = effects.as_array().unwrap().iter();
    let mut kinds: Vec<_> = effects.map(|e| e["kind"].as_str().unwrap()).collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

#[test]
fn a_hand_edit_of_each_agent_is_taken_into_the_library_and_reaches_the_others() {
    let mut case = Case::new("G13");
    let pair = Pair::sharing(&for_three(), &THREE);
    let (a, b) = (&pair.a, &pair.b);
    let mut words = "Label every folder.".to_owned();
    for (i, target) in THREE.into_iter().enumerate() {
        let file = TEXTS[i];
        let new = format!("Label every folder, says {target}.");
        // Their own words around the managed part stay where they are.
        let own = format!("My own line for {target}.\n");
        let was = fs::read_to_string(a.home.join(file)).unwrap();
        a.put(file, &format!("{own}{}", was.replace(&words, &new)));
        let before = a.agents();
        let params = json!({"target": target, "path": format!("~/{file}"), "action": "reclaim"});
        let preview = a.ok("local.reclaim_preview", params.clone());
        let others: Vec<_> = THREE.into_iter().filter(|t| *t != target).collect();
        case.fact(
            &format!("{target}: who else reads it"),
            json!(others),
            preview["other_targets"].clone(),
        );
        for (who, caller) in [
            ("web", Caller::web(Policy::FULL)),
            ("mcp", Caller::mcp(Policy::FULL)),
            ("background", Caller::background(Policy::FULL)),
        ] {
            case.refused(
                &format!("{target}: {who} cannot take it in"),
                "needs_local_confirmation",
                a.by(caller, "local.reclaim", params.clone()),
            );
        }
        a.asked();
        a.ok("local.reclaim", params);
        let asked = a.asked();
        let said = asked[0].text().body.join("\n");
        for other in &others {
            assert!(said.contains(other), "{other} is not named: {said}");
        }
        let rest: Vec<_> = TEXTS.into_iter().filter(|f| *f != file).collect();
        let after = with(&before, &rest, &words, &new);
        case.tree(
            &format!("{target}: every agent has it"),
            &after,
            &a.agents(),
        );
        a.ok("sync.run", json!({}));
        b.alone();
        words = new;
        for file in TEXTS {
            let text = fs::read_to_string(b.home.join(file)).unwrap();
            assert!(text.contains(&words), "{file}: {text}");
        }
    }

    // A connection: what an agent starts waits for an answer, also where the person wrote it
    // (P13: until then no round may fail over it). Their file keeps what they wrote.
    let before = a.agents();
    let edited = with(&before, &[CONNECTIONS[1]], "press-a", "press-b");
    let text = fs::read_to_string(a.home.join(CONNECTIONS[1])).unwrap();
    a.put(CONNECTIONS[1], &text.replace("press-a", "press-b"));
    let status = a.ok("local.status", json!({}));
    let rows = status["targets"].as_array().unwrap().iter();
    let mut regions = rows.flat_map(|t| t["regions"].as_array().unwrap());
    let region = regions.find(|r| r["status"] == "edited").unwrap()["region"].clone();
    let params = json!({
        "target": "codex",
        "path": region["path"],
        "locator": region["locator"],
        "action": "reclaim",
    });
    a.ok("local.reclaim", params);
    a.ok("sync.run", json!({}));
    case.tree("connection: the others wait", &edited, &a.agents());
    case.fact(
        "connection: what waits",
        json!(THREE.map(|t| format!("{t}:mcp:press"))),
        json!(a.waiting()),
    );
    a.accept();
    let all = with(&before, &CONNECTIONS, "press-a", "press-b");
    case.tree("connection: agreed to", &all, &a.agents());

    // Putting one text back asks about that text, not about the script and the program that
    // stand beside it.
    let text = fs::read_to_string(a.home.join(TEXTS[0])).unwrap();
    a.put(TEXTS[0], &text.replace(&words, "Label nothing."));
    let params =
        json!({"target": THREE[0], "path": format!("~/{}", TEXTS[0]), "action": "restore"});
    let preview = a.ok("local.reclaim_preview", params.clone());
    case.fact(
        "restored: only what it does itself",
        json!([] as [&str; 0]),
        json!(kinds(&preview["effects"])),
    );
    a.ok("local.reclaim", params);
    case.tree("restored: as it was", &all, &a.agents());

    // Left to the person: Continuo no longer writes it, and nothing of it is lost.
    let params =
        json!({"target": THREE[2], "path": format!("~/{}", TEXTS[2]), "action": "unmanage"});
    let text = fs::read_to_string(a.home.join(TEXTS[2])).unwrap();
    a.put(TEXTS[2], &text.replace(&words, "Mine."));
    let mine = a.agents();
    a.ok("local.reclaim", params);
    case.tree("unmanaged: the file stays", &mine, &a.agents());
}
