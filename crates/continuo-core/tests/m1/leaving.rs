//! G21: what stops being written stays as it is left: given back after a takeover, out of the
//! layout, or for an agent that this machine does not have.
use crate::{
    lab::{for_three, Pair, THREE},
    mainline::{connect, furnish, import, imported, DESK, LANDINGS},
    record::{and_empty, Case, Node, Tree},
};
use serde_json::json;
use std::fs;

/// After the takeover is given back, edits from both machines leave the files of the earlier
/// tools alone, until all of it is taken over again.
#[test]
fn what_was_given_back_is_left_alone() {
    let mut case = Case::new("G21-back");
    let pair = Pair::new();
    let a = &pair.a;
    furnish(&pair);
    let original = a.agents();
    connect(&pair);
    import(a, &original);
    let take = || {
        let preview = a.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
        a.ok("local.takeover", json!({"plan": preview["plan"]}))
    };
    let batch = take()["batch_id"].clone();
    let mut now = imported(a);
    a.ok("local.takeover_revert", json!({ "batch": batch }));
    case.tree("given back", &original, &a.agents());

    now.work = "Use the red swatches.\n";
    a.write("note", "work-instructions", None, now.work);
    case.tree("an edit here", &original, &a.agents());
    now.rules = "Label every folder twice.\n";
    pair.by_hand(&[("notes/rules.md", now.rules)]);
    let round = a.alone();
    let mut all = LANDINGS;
    all.sort();
    case.fact(
        "who is passed over",
        json!(all),
        round["apply"]["given_back"].clone(),
    );
    case.tree("an edit from elsewhere", &original, &a.agents());

    take();
    case.tree("taken over again", &now.agents(DESK), &a.agents());
    a.alone();
    case.tree("a round later", &now.agents(DESK), &a.agents());
}

const DESKTOP_ONLY: &str = r#"title = "Desk only"

[[targets]]
id = "claude-code"
agent = "claude-code"
home = "~/.claude"
"#;

/// The places of `agents` as in `tree`.
fn of(tree: &Tree, places: &[&str]) -> Tree {
    let here = |path: &&String| places.iter().any(|p| path.starts_with(&format!("~/{p}")));
    let all = tree.iter().filter(|(path, _)| here(path));
    all.map(|(path, node)| (path.clone(), node.clone()))
        .collect()
}

/// Two of three agents are in no layout any more, and later all three are again.
#[test]
fn what_leaves_the_layout_takes_only_its_own_things_along() {
    let mut case = Case::new("G21-layout");
    let pair = Pair::new();
    let mut fresh = pair.b.agents();
    let mut files = for_three().to_vec();
    files.push(("layouts/desk.toml", DESKTOP_ONLY));
    let pair = pair.share(&files, &THREE);
    let b = &pair.b;
    let all = b.agents();

    let choose = |layout: &str| {
        let switch = b.ok("layout.preview_switch", json!({ "layout": layout }));
        b.ok(
            "layout.select",
            json!({"layout": layout, "plan": switch["digest"]}),
        );
    };
    choose("desk");
    b.accept();
    // What was there before any of it, and the folders made for the skills.
    let claude = [".claude", ".claude.json", ".claude-personal"];
    fresh.extend(of(&all, &claude));
    let mut left = and_empty(&fresh, &[".agents", ".agents/skills", ".hermes/skills"]);
    // Only its own words and keys go, not the file or the table around them.
    for (path, rest) in [
        (".codex/AGENTS.md", ""),
        (".hermes/SOUL.md", ""),
        (".hermes/config.yaml", "model: paper\nmcp_servers: {}\n"),
    ] {
        left.insert(format!("~/{path}"), Node::File(rest.into(), 0o644));
    }
    case.tree("out of the layout", &left, &b.agents());
    // P18 in docs/acceptance-m1.md: the one that stays is asked about once, for the other layout.
    pair.by_hand(&[("notes/rules.md", "Label every box.\n")]);
    b.alone();
    case.fact(
        "the first edit after it is asked about",
        json!(["claude-code:always:rules"]),
        json!(b.waiting()),
    );
    case.tree("the first edit after it", &left, &b.agents());
    b.accept();
    pair.by_hand(&[("notes/rules.md", "Label every folder twice.\n")]);
    b.alone();
    let mut later = left;
    pair.a.ok("sync.run", json!({}));
    later.extend(of(&pair.a.agents(), &claude));
    case.tree("the next edit", &later, &b.agents());

    choose("default");
    let round = b.alone();
    case.fact(
        "back in the layout: started by hand",
        json!(["codex", "hermes"]),
        round["apply"]["not_started"].clone(),
    );
    case.tree("back in the layout", &later, &b.agents());
    for target in ["codex", "hermes"] {
        b.ok("local.apply", json!({ "target": target }));
    }
    // The same but for the table that stayed: it is filled where it stood.
    let mut again = pair.a.agents();
    let table = r#"mcp_servers: { "press": {"command":"press-a","enabled":true}}"#;
    let config = Node::File(format!("model: paper\n{table}\n").into(), 0o644);
    again.insert("~/.hermes/config.yaml".into(), config);
    case.tree("written again", &again, &b.agents());
}

/// Hermes is in the layout and not on the second machine. Nothing is made for it there until it
/// is installed and its landing started.
#[test]
fn an_agent_that_is_not_here_is_passed_over() {
    let mut case = Case::new("G21-absent");
    let pair = Pair::new();
    let hermes = pair.b.home.join(".hermes");
    fs::rename(&hermes, pair.b.home.join("later")).unwrap();
    let (a, b) = (&pair.a, &pair.b);
    a.ok(
        "repo.init",
        json!({"device": "desk", "repo": "~/library", "remote": pair.remote}),
    );
    a.ok("sync.run", json!({}));
    pair.by_hand(&for_three());
    a.ok("sync.run", json!({}));
    a.settle(&THREE);
    b.ok(
        "repo.join",
        json!({"device": "travel", "repo": "~/library", "remote": pair.remote}),
    );
    b.ok("sync.run", json!({}));
    b.settle(&["claude-code", "codex"]);
    let without = |mut tree: Tree| {
        tree.retain(|path, _| !path.starts_with("~/.hermes"));
        tree
    };
    case.tree("the other two", &without(a.agents()), &b.agents());
    case.refused(
        "nothing can be written for it",
        "not_found",
        b.call("local.apply", json!({"target": "hermes"})),
    );
    a.write("note", "rules", None, "Label every folder twice.\n");
    a.ok("sync.run", json!({}));
    b.alone();
    case.tree("an edit arrives", &without(a.agents()), &b.agents());

    fs::rename(b.home.join("later"), &hermes).unwrap();
    let installed = b.agents();
    let round = b.alone();
    case.fact(
        "installed: started by hand",
        json!(["hermes"]),
        round["apply"]["not_started"].clone(),
    );
    case.tree("installed", &installed, &b.agents());
    b.ok("local.apply", json!({"target": "hermes"}));
    case.tree("all three", &a.agents(), &b.agents());
}
