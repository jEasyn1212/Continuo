//! G11: a credential goes to the address or the program it was released to, and nowhere else.
use crate::{
    lab::{for_three, Machine, Pair, THREE, TOKEN},
    record::{Case, Node, Tree},
};
use continuo_core::v2::contract::{Caller, Policy};
use serde_json::{json, Value};
use std::{fs, os::unix::fs::PermissionsExt};

const FILES: [&str; 3] = [".claude.json", ".codex/config.toml", ".hermes/config.yaml"];
const GATE: &str = r#"transport = "http"
url = "https://gate.paper.invalid/mcp"

[headers]
Authorization = "Bearer ${secret:paper-token}"
"#;
const PRESS: &str = r#"transport = "stdio"
command = "press-a"
args = ["--tray", "one"]

[env]
PRESS_TOKEN = "${secret:press-token}"
"#;

/// The three files, spelled one way: how a member of a JSON file is laid out is not the matter
/// here.
fn native(m: &Machine) -> Tree {
    let mut tree = m.agents();
    if let Some(Node::File(bytes, _)) = tree.get_mut("~/.claude.json") {
        let value: Value = serde_json::from_slice(bytes).unwrap();
        *bytes = serde_json::to_vec_pretty(&value).unwrap();
    }
    tree
}

/// `tree` with the text of all three files changed.
fn with(tree: &Tree, edit: impl Fn(&str) -> String) -> Tree {
    let mut tree = tree.clone();
    for file in FILES {
        let Some(Node::File(bytes, _)) = tree.get_mut(&format!("~/{file}")) else {
            panic!("{file}")
        };
        let text = String::from_utf8(bytes.clone()).unwrap();
        let new = edit(&text);
        assert_ne!(new, text, "{file}");
        *bytes = new.into_bytes();
    }
    tree
}

/// What the files say of a connection that has not been given its secret: its name in place of
/// the value, and the program by its name in place of the file it was released to.
fn without(tree: &Tree, home: &str, id: &str) -> Tree {
    with(tree, |text| {
        let bearer = format!("Bearer {TOKEN}");
        if id == "paper-token" {
            return text.replace(&bearer, "Bearer ${secret:paper-token}");
        }
        let text = text.replace(&bearer, "<other>");
        let text = text.replace(TOKEN, "${secret:press-token}");
        let text = text.replace(&format!("{home}/bin/"), "");
        let lines = text.split_inclusive('\n');
        let kept = lines.filter(|line| !line.contains(&format!("{home}/library")));
        kept.collect::<String>().replace("<other>", &bearer)
    })
}

fn uses(m: &Machine, entry: &str) -> Vec<String> {
    let uses = m.ok("secret.list", json!({}))["uses"].clone();
    let uses = uses.as_array().unwrap().iter();
    uses.filter(|u| u["entry"] == entry)
        .map(|u| u["status"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_changed_address_or_program_gets_no_credential_until_it_is_released_again() {
    let mut case = Case::new("G11");
    let pair = Pair::sharing(&for_three(), &THREE);
    let (a, b) = (&pair.a, &pair.b);
    let home = a.home.to_str().unwrap();
    let mut programs = String::new();
    for target in THREE {
        programs += &format!("[programs.{target}]\n");
        for name in ["press-a", "press-b"] {
            a.put(&format!("bin/{name}"), &format!("#!/bin/sh\necho {name}\n"));
            let bin = a.home.join("bin").join(name);
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            programs += &format!("{name} = {bin:?}\n");
        }
    }
    a.put(".config/continuo/programs.toml", &programs);
    for m in [a, b] {
        m.ok("sync.run", json!({}));
        m.ok("device.setup", json!({"backend": "file"}));
        m.ok("recovery.create", json!({}));
    }
    let error = a.call("sync.run", json!({})).unwrap_err();
    let generation = error.details.unwrap()["generation"].clone();
    a.ok(
        "device.confirm_recipient",
        json!({"generation": generation}),
    );
    a.ok("sync.run", json!({}));
    for id in ["paper-token", "press-token"] {
        a.ok("secret.set", json!({"id": id}));
    }
    a.ok("secret.publish", json!({}));
    a.write("mcp", "press", None, PRESS);
    a.ok(
        "library.write",
        json!({"kind": "mcp", "id": "gate", "content": GATE}),
    );
    let set = a.ok("library.read", json!({"kind": "set", "id": "common"}));
    let set = set["content"].as_str().unwrap();
    a.write(
        "set",
        "common",
        None,
        &set.replace("[\"press\"]", "[\"gate\", \"press\"]"),
    );
    a.accept();
    a.ok("sync.run", json!({}));
    b.ok("sync.run", json!({}));
    for id in ["paper-token", "press-token"] {
        for target in THREE {
            a.ok("secret.grant", json!({"id": id, "target": target}));
        }
    }
    for entry in ["gate", "press"] {
        case.fact(
            &format!("{entry}: released to all three"),
            json!(vec!["granted"; 3]),
            json!(uses(a, entry)),
        );
    }

    let mut texts = [("gate", GATE.to_owned()), ("press", PRESS.to_owned())];
    for (what, entry, id, from, to) in [
        ("address", 0, "paper-token", "gate.paper", "other.paper"),
        ("program", 1, "press-token", "press-a", "press-b"),
        ("arguments", 1, "press-token", "one", "two"),
    ] {
        let (name, text) = &mut texts[entry];
        *text = text.replace(from, to);
        b.write("mcp", name, None, text);
        b.ok("sync.run", json!({}));

        let before = native(a);
        a.alone();
        case.tree(
            &format!("{what}: until it is accepted nothing changes"),
            &before,
            &native(a),
        );
        case.fact(
            &format!("{what}: what waits"),
            json!(THREE.map(|t| format!("{t}:mcp:{name}"))),
            json!(a.waiting()),
        );
        let release = |target: &str| json!({"id": id, "target": target});
        for target in THREE {
            let answer = a.call("secret.grant", release(target));
            let error = case.refused(
                &format!("{what}: {target}: not released while it waits"),
                "blocked",
                answer,
            );
            assert_eq!(error.details.unwrap()["reason"], "held", "{target}");
        }

        a.accept();
        let after = with(&before, |text| text.replace(from, to));
        case.tree(
            &format!("{what}: accepted, without the secret"),
            &without(&after, home, id),
            &native(a),
        );
        a.alone();
        case.fact(
            &format!("{what}: it has to be released again"),
            json!(vec!["pending"; 3]),
            json!(uses(a, name)),
        );
        let other = texts[1 - entry].0;
        case.fact(
            &format!("{what}: the other connection keeps its own"),
            json!(vec!["granted"; 3]),
            json!(uses(a, other)),
        );
        for (who, caller) in [
            ("web", Caller::web(Policy::FULL)),
            ("mcp", Caller::mcp(Policy::FULL)),
            ("background", Caller::background(Policy::FULL)),
        ] {
            case.refused(
                &format!("{what}: {who} cannot release it"),
                "needs_local_confirmation",
                a.by(caller, "secret.grant", release(THREE[0])),
            );
        }
        a.asked();
        for target in THREE {
            a.ok("secret.grant", release(target));
            let said = a.asked()[0].text().body.join("\n");
            assert!(said.contains(to), "{what}: {target}: {to} not in {said}");
        }
        case.tree(&format!("{what}: released again"), &after, &native(a));
    }
}
