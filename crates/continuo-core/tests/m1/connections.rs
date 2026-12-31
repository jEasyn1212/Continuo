//! G11: a credential goes to the address or the program it was released to, and nowhere else.
use crate::{
    lab::{chmod, for_three, git, Machine, Pair, THREE, TOKEN},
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

/// Two connections that ask for a credential each, both released to all three agents of the
/// first machine.
fn released(case: &mut Case) -> Pair {
    let pair = Pair::sharing(&for_three(), &THREE);
    let (a, b) = (&pair.a, &pair.b);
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
    a.asked();
    a.ok("secret.publish", json!({}));
    let said = a.asked()[0].text().body.join("\n");
    assert!(!said.contains("再允许一次"), "nothing was released: {said}");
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
    pair
}

/// `m` follows `layout` from now on: what the person was asked.
fn follow(m: &Machine, layout: &str) -> String {
    let switch = m.ok("layout.preview_switch", json!({"layout": layout}));
    m.asked();
    let chosen = json!({"layout": layout, "plan": switch["digest"]});
    m.ok("layout.select", chosen);
    m.asked().pop().unwrap().text().body.join("\n")
}

/// The three landings are the same in another layout, but a credential was released to them
/// where they were: nothing is taken out or asked in the background, words still arrive, and
/// each is released again.
#[test]
fn another_layout_leaves_the_credentials_and_asks_for_each_again() {
    let mut case = Case::new("G11-layout");
    let pair = released(&mut case);
    let (a, b) = (&pair.a, &pair.b);
    let layout = git(
        &a.home.join("library"),
        &["show", "HEAD:layouts/default.toml"],
    );
    pair.by_hand(&[("layouts/travel.toml", &layout)]);
    a.ok("sync.run", json!({}));
    let before = a.agents();
    let said = follow(a, "travel");
    let again =
        "切换以后有 6 处密钥要再允许一次：gate、press。在那之前，agent 文件里原来的密钥还在";
    assert!(said.contains(again), "{said}");
    a.alone();
    case.tree("in the other layout", &before, &a.agents());
    for entry in ["gate", "press"] {
        case.fact(
            &format!("{entry}: released for the layout before"),
            json!(vec!["lapsed"; 3]),
            json!(uses(a, entry)),
        );
    }

    for row in a.ok("secret.list", json!({}))["uses"].as_array().unwrap() {
        let step = row["manual_steps"][0].as_str().unwrap();
        assert!(step.contains("换了配置") && step.contains("还在"), "{row}");
    }

    // Back at once: what was released there counts again, and the question says so.
    let said = follow(a, "default");
    let counts =
        "「default」这套配置以前有 6 处允许用密钥，这些许可将恢复，不用再允许：gate、press";
    assert!(said.contains(counts), "{said}");
    assert!(!said.contains("要再允许一次"), "{said}");
    for entry in ["gate", "press"] {
        case.fact(
            &format!("{entry}: back in the first layout"),
            json!(vec!["granted"; 3]),
            json!(uses(a, entry)),
        );
    }
    let said = follow(a, "travel");
    assert!(said.contains(again), "{said}");

    b.write("note", "rules", None, "Label every drawer.\n");
    b.ok("sync.run", json!({}));
    a.alone();
    let mut after = before;
    for path in [
        "~/.claude/CLAUDE.md",
        "~/.codex/AGENTS.md",
        "~/.hermes/SOUL.md",
    ] {
        let Some(Node::File(bytes, _)) = after.get_mut(path) else {
            panic!("{path}")
        };
        let text = String::from_utf8(bytes.clone()).unwrap();
        *bytes = text.replace("every folder.", "every drawer.").into_bytes();
    }
    case.tree("words that arrive", &after, &a.agents());
    case.fact("what waits", json!([]), json!(a.waiting()));
    assert_eq!(a.asked().len(), 0);

    a.ok(
        "secret.grant",
        json!({"id": "paper-token", "target": THREE[0]}),
    );
    case.tree("released again", &after, &a.agents());
    case.fact(
        "gate: released for this layout to one of them",
        json!(["granted", "lapsed", "lapsed"]),
        json!(uses(a, "gate")),
    );

    // That release took the place of those for the layout before.
    let said = follow(a, "default");
    let again = "切换以后有 1 处密钥要再允许一次：gate。";
    assert!(
        said.contains(again) && !said.contains("这些许可将恢复"),
        "{said}"
    );
    for entry in ["gate", "press"] {
        case.fact(
            &format!("{entry}: back in the first layout after a release"),
            json!(vec!["lapsed"; 3]),
            json!(uses(a, entry)),
        );
    }
}

#[test]
fn a_changed_address_or_program_gets_no_credential_until_it_is_released_again() {
    let mut case = Case::new("G11");
    let pair = released(&mut case);
    let (a, b) = (&pair.a, &pair.b);
    let home = a.home.to_str().unwrap();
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

/// The remote takes the next push, and nobody hears of it: the connection is gone until
/// `back_online`.
fn cut_after_the_push(pair: &Pair) {
    let hooks = pair.remote.join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("reference-transaction");
    let (here, away) = (pair.remote.display(), pair.remote.with_extension("away"));
    let text = format!(
        "#!/bin/sh\ncat >/dev/null\n[ \"$1\" = committed ] || exit 0\n\
         mv \"{here}\" \"{}\" && kill -9 $PPID\n",
        away.display()
    );
    fs::write(&hook, text).unwrap();
    chmod(&hook, 0o755);
}

fn back_online(pair: &Pair) {
    fs::rename(pair.remote.with_extension("away"), &pair.remote).unwrap();
    fs::remove_file(pair.remote.join("hooks/reference-transaction")).unwrap();
}

/// A release is for one version of a secret. Whether its successor is known to be published at
/// once or a round finds out later, the same releases end, and the same is said about them.
#[test]
fn a_secret_published_without_an_answer_ends_the_same_releases_later() {
    let mut case = Case::new("G11-unanswered");
    let pair = released(&mut case);
    let a = &pair.a;
    let told = |entry: &str| {
        let uses = a.ok("secret.list", json!({}))["uses"].clone();
        let uses = uses.as_array().unwrap().iter();
        let steps = uses.filter(|u| u["entry"] == entry);
        steps
            .map(|u| u["manual_steps"].to_string().replace(entry, "<entry>"))
            .collect::<Vec<_>>()
    };
    // What the confirmation says has to be released again.
    let ends = |entry: &str| {
        let at = THREE.join("、");
        format!("发布以后有 3 处密钥要再允许一次：{entry}（{at}）。在那之前，agent 用的还是文件里现在的值")
    };
    let before = a.agents();

    a.ok("secret.set", json!({"id": "press-token"}));
    a.asked();
    a.ok("secret.publish", json!({}));
    let said = a.asked()[0].text().body;
    assert!(said.contains(&ends("press")), "{said:?}");
    a.alone();
    case.fact(
        "published at once: its releases ended",
        json!(vec!["lapsed"; 3]),
        json!(uses(a, "press")),
    );
    let at_once = told("press");
    for step in &at_once {
        assert!(step.contains("还在里面"), "{step}");
    }
    case.fact(
        "published at once: those of the other secret did not",
        json!(vec!["granted"; 3]),
        json!(uses(a, "gate")),
    );

    a.ok("secret.set", json!({"id": "paper-token"}));
    cut_after_the_push(&pair);
    a.asked();
    let error = a.call("secret.publish", json!({})).unwrap_err();
    let said = a.asked()[0].text().body;
    assert!(said.contains(&ends("gate")), "{said:?}");
    case.fact(
        "no answer",
        json!("unknown"),
        error.details.unwrap()["publication"].clone(),
    );
    a.unattended().unwrap_err();
    back_online(&pair);
    a.asked();
    let round = a.alone();
    case.fact(
        "the next round finds out",
        json!({"operation": "secret.publish", "publication": "published"}),
        json!({
            "operation": round["settled"]["operation"],
            "publication": round["settled"]["publication"],
        }),
    );
    case.fact(
        "found out later: its releases ended",
        json!(vec!["lapsed"; 3]),
        json!(uses(a, "gate")),
    );
    assert_eq!(told("gate"), at_once);
    case.tree("nothing was taken out or written", &before, &a.agents());
    assert_eq!(a.asked().len(), 0);

    for (id, entry) in [("press-token", "press"), ("paper-token", "gate")] {
        a.ok("secret.grant", json!({"id": id, "target": THREE[0]}));
        case.fact(
            &format!("{entry}: released again"),
            json!(["granted", "lapsed", "lapsed"]),
            json!(uses(a, entry)),
        );
    }
}

/// (connection, landing) of every release that counts.
fn counting(m: &Machine) -> Vec<[String; 2]> {
    let uses = m.ok("secret.list", json!({}))["uses"].clone();
    let uses = uses.as_array().unwrap().iter();
    let mut out: Vec<_> = uses
        .filter(|u| u["status"] == "granted")
        .map(|u| ["entry", "target"].map(|k| u[k].as_str().unwrap().to_owned()))
        .collect();
    out.sort();
    out
}

/// Releases are given by the list of devices this one trusts. Whatever puts another list in
/// its place says which of them have to be given again, and those are the ones that end.
#[test]
fn another_list_of_devices_ends_every_release_and_says_so() {
    let mut case = Case::new("G11-devices");
    let pair = released(&mut case);
    let (a, b) = (&pair.a, &pair.b);
    let files = a.agents();
    let release = || {
        for (id, target) in [("paper-token", THREE[0]), ("press-token", THREE[1])] {
            a.ok("secret.grant", json!({"id": id, "target": target}));
        }
        a.asked();
        counting(a)
    };
    let mut ends = |method: &str, params: Value, counted: &[[String; 2]]| {
        a.asked();
        a.ok(method, params);
        let said = a.asked()[0].text().body;
        let said: Vec<_> = said
            .iter()
            .filter(|line| line.contains("再允许一次"))
            .collect();
        let at = |entry: &str| {
            let at = counted.iter().filter(|c| c[0] == entry);
            format!(
                "{entry}（{}）",
                Vec::from_iter(at.map(|c| c[1].as_str())).join("、")
            )
        };
        let line = format!(
            "做完以后有 {} 处密钥要再允许一次：{}、{}。在那之前，agent 用的还是文件里现在的值",
            counted.len(),
            at("gate"),
            at("press")
        );
        case.fact(&format!("{method}: said"), json!([line]), json!(said));
        a.alone();
        case.fact(
            &format!("{method}: what counts"),
            json!([]),
            json!(counting(a)),
        );
        case.tree(&format!("{method}: the files"), &files, &a.agents());
    };

    let six = counting(a);
    assert_eq!(six.len(), 6);
    let c = pair.another("third");
    c.ok("device.setup", json!({"backend": "file"}));
    c.ok("device.request", json!({}));
    a.ok("sync.run", json!({}));
    ends("device.approve", json!({"device": "third"}), &six);
    ends("device.revoke", json!({"device": "third"}), &release());
    ends("recovery.create", json!({}), &release());

    // The other machine makes a new list, and this one is asked whether it trusts that.
    let two = release();
    let generation = |m: &Machine| {
        let error = m.call("sync.run", json!({})).unwrap_err();
        json!({"generation": error.details.unwrap()["generation"]})
    };
    b.ok("device.confirm_recipient", generation(b));
    b.ok("sync.run", json!({}));
    b.ok("recovery.create", json!({}));
    ends("device.confirm_recipient", generation(a), &two);
}

/// A secret that a connection still asks for is not removed, which is said before anybody is
/// asked anything.
#[test]
fn a_secret_a_connection_asks_for_cannot_be_removed() {
    let mut case = Case::new("G11-forget");
    let pair = released(&mut case);
    let a = &pair.a;
    let forget = || a.call("secret.forget", json!({"id": "press-token"}));
    let counted = counting(a);
    a.asked();
    let error = case.refused("press asks for it", "blocked", forget());
    assert!(
        error.message.contains("「press-token」：press。"),
        "{error}"
    );
    assert_eq!(error.details.unwrap()["connections"], json!(["press"]));
    assert_eq!(a.asked().len(), 0);
    case.fact("nothing ended", json!(counted), json!(counting(a)));

    let press = a.ok("library.read", json!({"kind": "mcp", "id": "press"}));
    a.ok(
        "library.delete",
        json!({"kind": "mcp", "id": "press", "expected": press["version"]}),
    );
    a.accept();
    a.ok("sync.run", json!({}));
    forget().unwrap();
    let left = a.ok("secret.list", json!({}))["published"].clone();
    case.fact("nobody asks for it: removed", json!(["paper-token"]), left);
}
