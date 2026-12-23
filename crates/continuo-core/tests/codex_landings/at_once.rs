//! One change of library code stops every connection that may load it, in every landing. That
//! is one question (`code_changes`, §12.16): all of them or some, and nothing that also waits
//! for something else.
use super::{
    decide::{decide, round, waiting, Decided, Meanwhile, LEDGER},
    halfway::{refused, stopped, tree},
    install::install,
    *,
};
use std::collections::{BTreeMap, BTreeSet};

const RUN: &str = "skills/fold/scripts/run.sh";
const SCRIPT: &str = "scripts/run.sh";
const MCPS: [&str; 3] = ["crane", "kite", "press"];

/// Every landing has a skill with a script, and three connections that have nothing to do with
/// it but start in a way that does not say what they load.
fn unrelated() -> Lab {
    let lab = house();
    let server = |id: &str, command: &str, arg: &str| {
        let text = format!("transport = \"stdio\"\ncommand = \"{command}\"\nargs = [\"{arg}\"]\n");
        lab.reviewed(&[(&format!("mcp/{id}.toml"), text.as_bytes(), false)]);
    };
    server("crane", "npx", "paper-crane");
    server("kite", "npx", "paper-kite");
    server("press", "python3", "-mpress");
    lab.reviewed(&[
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        (RUN, b"#!/bin/sh\necho one\n", true),
        ("sets/common.toml", &common(&["fold"]), false),
    ]);
    LANDINGS.map(|target| apply(&lab, target));
    lab
}

fn common(skills: &[&str]) -> Vec<u8> {
    let rest = format!("skills = {skills:?}\nmcp = {MCPS:?}\n");
    format!("title = \"Shared\"\nalways = [\"house\"]\n{rest}").into_bytes()
}

/// The person saves another script of the skill, as the page does.
fn script(lab: &Lab, path: &str, says: &str) {
    script_of(lab, "fold", path, says);
}

fn script_of(lab: &Lab, id: &str, path: &str, says: &str) {
    let edit = json!({
        "kind": "skill", "id": id, "path": path, "executable": true,
        "content": format!("#!/bin/sh\necho {says}\n"),
        "expected": lab.read("skill", id)["version"],
    });
    done(lab.confirmed("library.write", edit));
}

/// The connections `ids` of `targets`.
fn connections(targets: &[&str], ids: &[&str]) -> BTreeSet<String> {
    let of = |t: &&str| {
        ids.iter()
            .map(|id| format!("{t}:mcp:{id}"))
            .collect::<Vec<_>>()
    };
    targets.iter().flat_map(of).collect()
}

fn skills() -> BTreeSet<String> {
    LANDINGS.iter().map(|t| format!("{t}:skill:fold")).collect()
}

/// `item` and `version` of the only change of library code that is listed.
fn listed(changes: &Value) -> BTreeMap<String, Value> {
    let all = changes.as_array().unwrap();
    assert_eq!(all.len(), 1, "{changes:#}");
    let items = all[0]["items"].as_array().unwrap().iter();
    items
        .map(|i| (i["item"].as_str().unwrap().to_owned(), i.clone()))
        .collect()
}

fn named(items: &Value) -> BTreeSet<String> {
    let items = items.as_array().unwrap().iter();
    items.map(|i| i.as_str().unwrap().to_owned()).collect()
}

fn changes(lab: &Lab) -> Value {
    lab.ok("sync.held", json!({}))["code_changes"].clone()
}

fn asked(lab: &Lab) -> BTreeMap<String, Value> {
    listed(&changes(lab))
}

fn all_of(lab: &Lab, items: Vec<Value>, decision: &str) -> Decided {
    lab.confirmed("sync.decide", json!({"items": items, "decision": decision}))
}

fn keys(items: &BTreeMap<String, Value>) -> BTreeSet<String> {
    items.keys().cloned().collect()
}

/// What the agents read. The ledger also records what waits.
fn files(lab: &Lab) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    let mut all = tree(lab);
    all.remove(&lab.home.join(LEDGER));
    all
}

fn says(lab: &Lab, word: &str) {
    for home in [
        ".agents/skills/fold",
        ".claude-desk/skills/fold",
        ".claude-trip/skills/fold",
        ".hermes/skills/fold",
        ".hermes/profiles/postcards/skills/fold",
    ] {
        let run = text(lab, &format!("{home}/scripts/run.sh"));
        assert!(run.contains(word), "{home}: {run}");
    }
}

#[test]
fn one_answer_for_every_connection_and_landing() {
    let lab = unrelated();
    let was = files(&lab);
    assert_eq!(changes(&lab), json!([]));
    script(&lab, SCRIPT, "two");

    // Until it is answered every connection stays, with the code it had.
    let report = lab.ok("sync.run", json!({}));
    assert_eq!(files(&lab), was);
    says(&lab, "one");
    let mut all = connections(&LANDINGS, &MCPS);
    all.extend(skills());
    assert_eq!(all.len(), 28);
    let held = lab.ok("sync.held", json!({}));
    let list = &held["code_changes"];
    let items = listed(list);
    assert_eq!(keys(&items), all);
    assert_eq!(&report["apply"]["code_changes"], list);
    let mut landings = Vec::from(LANDINGS);
    landings.sort();
    let change = &list[0];
    assert_eq!(change["connections"], json!(MCPS));
    assert_eq!(change["skills"], json!(["fold"]));
    assert_eq!(change["targets"], json!(landings));
    assert_eq!(change["files"], json!({"total": 1, "paths": [RUN]}));
    // The version of each is the one its row has.
    for row in held["held"].as_array().unwrap() {
        let item = &items[row["item"].as_str().unwrap()];
        assert_eq!(item["version"], row["version"]);
    }
    // Applying a landing in the meantime writes what is approved, which is there already.
    for target in LANDINGS {
        let kept = lab.ok("local.apply", json!({ "target": target }));
        assert_eq!(kept["writes"], 0, "{target}: {kept:#}");
    }

    let (result, shown) = grades::check("sync.decide accept script", || {
        all_of(&lab, items.values().cloned().collect(), "accept")
    });
    let report = done((result, shown.clone()));
    assert_eq!(report["with"], json!([]), "{report:#}");
    assert_eq!(named(&report["items"]), all);
    assert_eq!(shown.len(), 1);
    let everywhere = format!("落点 7 个：{}", landings.join("、"));
    let entry = |id: &str, runs: &str| {
        let first = format!("更新 MCP 连接「{id}」，{everywhere}");
        [first, format!("「{id}」的命令（不变）：{runs}")]
    };
    let mut lines = vec![
        "一次接受同一处代码改动：连接 3 个、技能 1 个、落点 7 个，共 28 项".to_owned(),
        format!("变了 1 个文件：{RUN}"),
        format!("更新技能「fold」，{everywhere}"),
    ];
    lines.extend(entry("crane", "npx paper-crane"));
    lines.extend(entry("kite", "npx paper-kite"));
    lines.extend(entry("press", "python3 -mpress"));
    lines.extend(
        ["skills", "profiles/postcards/skills"]
            .map(|at| format!("写入 ~/.hermes/{at}/fold/scripts/run.sh")),
    );
    assert_eq!(shown[0].summary, lines);
    // Said once for each connection, not once more for every landing.
    assert_eq!(shown[0].effects.0.len(), 4, "{:#?}", shown[0].effects);
    says(&lab, "two");
    assert!(waiting(&lab).is_empty());
    for (path, node) in &was {
        if !path.ends_with("scripts/run.sh") {
            assert_eq!(files(&lab).get(path), Some(node), "{}", path.display());
        }
    }
    round(&lab);
    assert!(waiting(&lab).is_empty());
    for target in LANDINGS {
        let again = lab.ok("local.apply", json!({ "target": target }));
        assert_eq!(again["writes"], 0, "{target}: {again:#}");
    }
    lab.sentinel_intact();
}

#[test]
fn none_of_it_is_one_answer_too() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let was = files(&lab);
    let items = || asked(&lab).into_values().collect::<Vec<_>>();
    let (later, shown) = grades::check("sync.decide defer", || all_of(&lab, items(), "defer"));
    assert_eq!(later.unwrap()["decision"], "defer");
    assert_eq!(shown.len(), 1);
    assert_eq!(items().len(), 28);

    let (never, shown) = grades::check("sync.decide revoke", || all_of(&lab, items(), "revoke"));
    let never = never.unwrap();
    assert_eq!(never["decision"], "revoke");
    assert_eq!(never["items"].as_array().unwrap().len(), 28);
    assert_eq!(shown.len(), 1);
    let lines = &shown[0].summary;
    assert!(lines[0].starts_with("不要同一处代码改动"), "{lines:#?}");
    assert!(lines[0].ends_with("连接 3 个、技能 1 个、落点 7 个，共 28 项"));
    assert_eq!(lines[1], format!("变了 1 个文件：{RUN}"));
    let entries = [
        "技能「fold」",
        "MCP 连接「crane」",
        "MCP 连接「kite」",
        "MCP 连接「press」",
    ];
    assert_eq!(lines.len(), 2 + entries.len());
    for (line, entry) in lines[2..].iter().zip(entries) {
        assert!(
            line.starts_with(&format!("{entry}，落点 7 个：claude-desk、")),
            "{line}"
        );
    }
    for _ in 0..2 {
        assert!(waiting(&lab).is_empty());
        assert_eq!(files(&lab), was);
        round(&lab);
    }
    // Nor does it come back with something else.
    edit(&lab, "note", "trip", &note("Trip", "Sort by country.\n"));
    round(&lab);
    assert_eq!(waiting(&lab), BTreeMap::new());
    says(&lab, "one");
    // Other code is another question.
    script(&lab, SCRIPT, "three");
    round(&lab);
    assert_eq!(items().len(), 28);
    done(all_of(&lab, items(), "accept"));
    says(&lab, "three");
}

/// Part of it goes, and the rest waits on. The connections all start in the one checkout of the
/// library, so that moves when nothing waits for its code any more; a skill has its own files.
#[test]
fn part_of_it() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let was = files(&lab);
    let mut left = asked(&lab);
    let some = connections(&["claude-desk", "hermes-trip"], &["crane"]);
    let chosen = some.iter().map(|k| left.remove(k).unwrap()).collect();
    let (result, shown) = all_of(&lab, chosen, "accept");
    let report = done((result, shown.clone()));
    let line = "更新 MCP 连接「crane」，落点 2 个：claude-desk、hermes-trip";
    assert_eq!(shown[0].summary[2], line, "{:#?}", shown[0].summary);
    let two = (named(&report["items"]), named(&report["with"]));
    assert_eq!(two, (some, BTreeSet::new()));
    assert_eq!(asked(&lab), left);
    let checkout = || fs::read_to_string(lab.library().join(RUN)).unwrap();
    assert!(checkout().contains("one"));
    assert_eq!(files(&lab), was);
    round(&lab);
    assert_eq!(asked(&lab), left);

    // One of `items` is the same as `item`, and takes along what shares its place.
    let one = left.remove("codex/work:skill:fold").unwrap();
    let report = done(all_of(&lab, vec![one], "accept"));
    assert_eq!(report["items"], json!(["codex/work:skill:fold"]));
    let along = ["codex:skill:fold", "codex/personal:skill:fold"].map(str::to_owned);
    assert_eq!(named(&report["with"]), BTreeSet::from(along.clone()));
    along.map(|k| left.remove(&k).unwrap());
    let run = |home: &str| text(&lab, &format!("{home}/skills/fold/scripts/run.sh"));
    assert!(run(".agents").contains("two") && run(".claude-desk").contains("one"));
    assert!(checkout().contains("one"));

    done(all_of(&lab, left.into_values().collect(), "accept"));
    assert!(waiting(&lab).is_empty());
    round(&lab);
    assert!(checkout().contains("two"));
    says(&lab, "two");
}

/// Scripts that have nothing to do with each other are asked about by themselves, and landings
/// that share one place are one question already.
#[test]
fn two_changes_are_two_questions() {
    let lab = house();
    let save = |says: &str| {
        ["fold", "wave"].map(|id| script_of(&lab, id, SCRIPT, says));
        round(&lab);
    };
    let wave = FOLD.replace("fold", "wave");
    let set = b"title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\", \"wave\"]\n";
    lab.reviewed(&[
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        ("skills/wave/SKILL.md", wave.as_bytes(), false),
        ("sets/common.toml", set, false),
    ]);
    save("one");
    for target in ["codex", "codex/work", "codex/personal"] {
        apply(&lab, target);
    }
    save("two");
    assert_eq!(changes(&lab), json!([]));
    assert_eq!(waiting(&lab)["codex:skill:fold"].len(), 2);
    for id in ["fold", "wave"] {
        done(decide(&lab, &format!("codex:skill:{id}"), "accept"));
    }

    for target in ["claude-desk", "claude-trip"] {
        apply(&lab, target);
    }
    save("three");
    let both = changes(&lab);
    let ids: Vec<&Value> = both
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["skills"])
        .collect();
    assert_eq!(ids, [&json!(["fold"]), &json!(["wave"])]);
    let items = |n: usize| both[n]["items"].as_array().unwrap().clone();
    assert_eq!((items(0).len(), items(1).len()), (5, 5));
    let mut mixed = items(0);
    mixed.push(items(1)[0].clone());
    let e = all_of(&lab, mixed, "accept").0.unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(e.details.unwrap()["items"], json!([items(1)[0]["item"]]));
    done(all_of(&lab, items(0), "accept"));
    assert_eq!(changes(&lab), json!([both[1]]));
}

/// What also waits for something else is decided by itself, and never with the rest.
#[test]
fn what_else_there_is_to_decide_stays() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    // Other words in the same skill, a new skill with a script, another definition, a change by
    // hand, and a landing that is set up another way.
    let words = FOLD.replace("once", "twice");
    let wave = FOLD.replace("fold", "wave");
    let press = b"transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"-mprinter\"]\n";
    lab.reviewed(&[
        ("skills/fold/SKILL.md", words.as_bytes(), false),
        ("skills/wave/SKILL.md", wave.as_bytes(), false),
        ("skills/wave/scripts/run.sh", b"echo one\n", true),
        ("mcp/press.toml", press, false),
        ("sets/common.toml", &common(&["fold", "wave"]), false),
    ]);
    let config = lab.home.join(".claude-desk/.claude.json");
    let edited = fs::read_to_string(&config).unwrap();
    fs::write(&config, edited.replace("paper-kite", "paper-boat")).unwrap();
    install(&lab, &[("claude-trip", "copy")]);
    round(&lab);

    let free = asked(&lab);
    let others: Vec<&str> = LANDINGS
        .into_iter()
        .filter(|t| !t.starts_with("claude"))
        .collect();
    let mut wanted = connections(&others, &["crane", "kite"]);
    wanted.insert("claude-desk:mcp:crane".to_owned());
    assert_eq!(keys(&free), wanted);

    let list = waiting(&lab);
    let was = (files(&lab), text(&lab, LEDGER));
    for other in [
        "codex:skill:fold",
        "codex:skill:wave",
        "codex:mcp:press",
        "claude-desk:mcp:kite",
        "claude-trip:mcp:crane",
    ] {
        assert!(list.contains_key(other), "{other} in {list:?}");
        for decision in ["accept", "revoke", "defer"] {
            let mut items: Vec<Value> = free.values().cloned().collect();
            items.push(json!({ "item": other }));
            let (e, shown) = all_of(&lab, items, decision);
            let e = e.unwrap_err();
            assert_eq!(e.code, "invalid_params", "{other}: {e}");
            assert_eq!(e.details.unwrap()["items"], json!([other]));
            assert!(shown.is_empty());
        }
    }
    assert_eq!((files(&lab), text(&lab, LEDGER)), was);

    done(all_of(&lab, free.into_values().collect(), "accept"));
    let left = waiting(&lab);
    let gone: BTreeSet<&String> = list.keys().filter(|k| !left.contains_key(*k)).collect();
    assert_eq!(gone, wanted.iter().collect());
}

/// A connection may start inside a skill. Then it changes with it, and other words in that skill
/// are something else to decide for both.
#[test]
fn a_connection_that_starts_in_the_skill() {
    let lab = house();
    let crane = b"transport = \"stdio\"\ncommand = \"${skill_dir:fold}/scripts/run.sh\"\n";
    let set = b"title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\"]\nmcp = [\"crane\"]\n";
    lab.reviewed(&[
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        (RUN, b"#!/bin/sh\necho one\n", true),
        ("mcp/crane.toml", crane, false),
        ("sets/common.toml", set, false),
    ]);
    for target in ["claude-desk", "claude-trip"] {
        apply(&lab, target);
    }
    script(&lab, SCRIPT, "two");
    round(&lab);
    let items = asked(&lab);
    assert_eq!(items.len(), 4, "{items:?}");
    assert_eq!(
        changes(&lab)[0]["files"],
        json!({"total": 1, "paths": [RUN]})
    );
    done(all_of(&lab, items.into_values().collect(), "accept"));

    script(&lab, SCRIPT, "three");
    assert_eq!(asked(&lab).len(), 4);
    let words = json!({
        "kind": "skill", "id": "fold", "path": "SKILL.md",
        "content": FOLD.replace("once", "twice"),
        "expected": lab.read("skill", "fold")["version"],
    });
    done(lab.confirmed("library.write", words));
    round(&lab);
    assert_eq!(waiting(&lab).len(), 4);
    assert_eq!(changes(&lab), json!([]));
}

/// Nobody can decide anything for an agent whose version is not known.
#[test]
fn a_landing_that_waits_for_its_agent_is_not_in_it() {
    let lab = unrelated();
    let version = lab
        .home
        .join(".local/lib/node_modules/@openai/codex/package.json");
    let known = fs::read(&version).unwrap();
    fs::write(&version, r#"{"name": "@openai/codex", "version": "0.1.0"}"#).unwrap();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let codex = |k: &String| k.starts_with("codex");
    let free = asked(&lab);
    assert_eq!(free.len(), 28 - 12);
    assert!(!free.keys().any(codex));
    let waits: Vec<String> = waiting(&lab).into_keys().filter(codex).collect();
    assert_eq!(waits.len(), 12);
    let mut mixed: Vec<Value> = free.values().cloned().collect();
    mixed.push(json!({ "item": waits[0] }));
    let e = all_of(&lab, mixed, "accept").0.unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(e.details.unwrap()["items"], json!([waits[0]]));

    fs::write(&version, known).unwrap();
    round(&lab);
    assert_eq!(asked(&lab).len(), 28);
}

#[test]
fn what_cannot_be_asked_that_way() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let (crane, kite) = ("codex:mcp:crane", "codex:mcp:kite");
    let refused = |params: Value, code: &str| {
        let (e, shown) = lab.confirmed("sync.decide", params);
        let e = e.unwrap_err();
        assert_eq!(e.code, code, "{e}");
        assert!(shown.is_empty());
        e.details.unwrap_or_default()
    };
    let accept = |items: Value| json!({"items": items, "decision": "accept"});
    let one = |item: &str| json!({ "item": item });
    refused(json!({"decision": "accept"}), "invalid_params");
    refused(accept(json!([])), "invalid_params");
    refused(accept(json!([one(crane), one(crane)])), "invalid_params");
    let mut both = accept(json!([one(crane), one(kite)]));
    both["item"] = json!(crane);
    refused(both, "invalid_params");
    let gone = "codex:mcp:boat";
    let details = refused(accept(json!([one(crane), one(gone)])), "not_found");
    assert_eq!(details["items"], json!([gone]));
    let old = json!({"item": kite, "version": "0".repeat(64)});
    let details = refused(accept(json!([one(crane), old])), "plan_changed");
    assert_eq!(details["item"], kite);
    // Nobody but the person at this machine answers it.
    let caller = Caller::mcp(Policy::FULL);
    let e = lab.service.call(
        &caller,
        "sync.decide",
        accept(json!([one(crane), one(kite)])),
    );
    assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
}

/// Whatever becomes different while the person reads, none of it goes through.
#[test]
fn a_change_to_any_of_them_while_the_person_reads_refuses_all() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let once = |then: fn(&Lab), seen: bool| {
        let mut items: Vec<Value> = asked(&lab).into_values().collect();
        if !seen {
            for item in &mut items {
                item.as_object_mut().unwrap().remove("version");
            }
        }
        let home = lab.home.clone();
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Meanwhile { home, then }));
        let params = json!({"items": items, "decision": "accept"});
        let e = lab.service.call(&caller, "sync.decide", params);
        says(&lab, "one");
        e.unwrap_err()
    };
    let newer = |lab: &Lab| {
        script(lab, SCRIPT, "three");
        round(lab);
    };
    assert_eq!(once(newer, false).code, "confirmation_stale");
    let more = |lab: &Lab| {
        script(lab, "scripts/more.sh", "more");
        round(lab);
    };
    assert_eq!(once(more, true).code, "plan_changed");
    let kite = |lab: &Lab| {
        let text = "transport = \"stdio\"\ncommand = \"npx\"\nargs = [\"paper-boat\"]\n";
        let (_, write) = lab.previewed(
            "write",
            json!({"kind": "mcp", "id": "kite", "content": text}),
        );
        done(lab.confirmed("library.write", write));
        round(lab);
    };
    let e = once(kite, false);
    assert_eq!(e.code, "invalid_params", "{e}");
    assert_eq!(e.details.unwrap()["items"].as_array().unwrap().len(), 7);
    let refused = |lab: &Lab| {
        decide(lab, "hermes-trip:mcp:press", "revoke").0.unwrap();
    };
    let e = once(refused, false);
    assert_eq!(e.code, "not_found", "{e}");
    assert_eq!(
        e.details.unwrap()["items"],
        json!(["hermes-trip:mcp:press"])
    );
    // What is left is asked again, and goes through.
    let left: Vec<Value> = asked(&lab).into_values().collect();
    assert_eq!(left.len(), 28 - 7 - 1);
    done(all_of(&lab, left, "accept"));
}

#[test]
fn a_write_that_fails_leaves_all_of_them_waiting() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let items = asked(&lab);
    let accept = || all_of(&lab, items.values().cloned().collect(), "accept");
    let dir = ".hermes/profiles/postcards/skills/fold/scripts";
    let e = stopped(&lab, dir, || refused(accept()));
    assert_eq!(e["code"], "io_error");
    says(&lab, "one");
    assert_eq!(asked(&lab), items);
    done(accept());
    says(&lab, "two");
}

/// How many files there are comes first, and the ones a connection names come before the rest.
#[test]
fn many_files() {
    const SERVER: &str = "skills/tool/server.py";
    const NAMED: &str = "skills/tool/words/zebra.py";
    let lab = house();
    let crane = format!(
        "transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"{SERVER}\", \"zebra.py\"]\n"
    );
    let paths: Vec<String> = (0..60)
        .map(|n| format!("skills/tool/lib/m{n:02}.py"))
        .collect();
    let put = |text: &str| {
        let mut all: Vec<(&str, &[u8], bool)> = paths
            .iter()
            .map(|p| (p.as_str(), text.as_bytes(), false))
            .collect();
        all.extend([SERVER, NAMED].map(|p| (p, text.as_bytes(), false)));
        lab.reviewed(&all);
    };
    lab.reviewed(&[
        ("skills/tool/SKILL.md", FOLD.as_bytes(), false),
        ("mcp/crane.toml", crane.as_bytes(), false),
        (
            "sets/common.toml",
            b"title = \"Shared\"\nalways = [\"house\"]\nmcp = [\"crane\"]\n",
            false,
        ),
    ]);
    put("one = 1\n");
    for target in ["claude-desk", "claude-trip"] {
        apply(&lab, target);
    }
    put("two = 2\n");
    round(&lab);
    let files = changes(&lab)[0]["files"].clone();
    assert_eq!(files["total"], 62);
    let shown = files["paths"].as_array().unwrap();
    assert_eq!(shown.len(), 50);
    let first = [SERVER, NAMED, &paths[0]];
    assert_eq!(shown[..3], first.map(|p| json!(p)));
    let start = format!("62 个文件变了：{}", first.join("、"));
    // With the library at the new code nothing can be applied, and that says where it is decided.
    for method in ["local.plan", "local.apply"] {
        let e = lab.fail(method, json!({"target": "claude-desk"}), "blocked");
        let details = e.details.unwrap();
        assert_eq!(details["code_changes"], changes(&lab), "{method}");
        let next = details["next"].as_str().unwrap();
        assert!(next.contains("sync.decide") && next.contains("at once"));
        assert_eq!(details["items"], json!(["claude-desk:mcp:crane"]));
    }

    let (result, shown) = all_of(&lab, asked(&lab).into_values().collect(), "accept");
    done((result, shown.clone()));
    let line = format!("变了 62 个文件：{}", first.join("、"));
    let lines = &shown[0].summary;
    assert!(lines.iter().any(|l| l.starts_with(&line)), "{lines:#?}");
    let effects = &shown[0].effects.0;
    assert!(
        effects.iter().all(|e| e.detail.contains(&start)),
        "{effects:#?}"
    );
}
