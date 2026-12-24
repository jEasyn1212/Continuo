//! One change of library code stops every connection that may load it, in every landing. That
//! is one question (`code_changes`, §12.16). The connections run the one checkout of the library,
//! so they are decided together; a skill has its own files and may be decided alone.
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

fn whole() -> BTreeSet<String> {
    connections(&LANDINGS, &MCPS)
}

/// The commit of the checkout, which is the code that every connection runs.
pub(super) fn checkout(lab: &Lab) -> String {
    git(&lab.library(), &["rev-parse", "HEAD"])
}

/// What the confirmation says when the checkout goes along.
pub(super) fn goes(how: &str, from: &str, to: &str) -> String {
    let (from, to) = (&from[..12], &to[..12]);
    format!("知识库目录从版本 {from} {how}到 {to}，从那里加载代码的连接都跑那一版的代码")
}

/// `item` and `version` of the only change of library code that is listed.
fn listed(changes: &Value) -> BTreeMap<String, Value> {
    let all = changes.as_array().unwrap();
    assert_eq!(all.len(), 1, "{changes:#}");
    rows_of(&all[0]["items"])
}

fn rows_of(items: &Value) -> BTreeMap<String, Value> {
    let items = items.as_array().unwrap().iter();
    items
        .map(|i| (i["item"].as_str().unwrap().to_owned(), i.clone()))
        .collect()
}

pub(super) fn named(items: &Value) -> BTreeSet<String> {
    let items = items.as_array().unwrap().iter();
    items.map(|i| i.as_str().unwrap().to_owned()).collect()
}

pub(super) fn changes(lab: &Lab) -> Value {
    lab.ok("sync.held", json!({}))["code_changes"].clone()
}

pub(super) fn asked(lab: &Lab) -> BTreeMap<String, Value> {
    listed(&changes(lab))
}

pub(super) fn all_of(lab: &Lab, items: Vec<Value>, decision: &str) -> Decided {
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
    assert_eq!(change["together"].as_array().unwrap().len(), 1);
    assert_eq!(named(&change["together"][0]), whole());
    assert!(items.values().all(|i| i["more"].is_null()), "{change:#}");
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

    let old = checkout(&lab);
    assert_ne!(old, lab.head());
    let (result, shown) = grades::check("sync.decide accept script", || {
        all_of(&lab, items.values().cloned().collect(), "accept")
    });
    assert_eq!(checkout(&lab), lab.head());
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
        goes("换", &old, &lab.head()),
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
    assert_eq!(lines.len(), 2 + entries.len() + 1);
    let stays = &checkout(&lab)[..12];
    assert_eq!(
        lines[6],
        format!("知识库目录不动，从那里加载代码的连接继续跑现在的代码（版本 {stays}）")
    );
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

/// Some of the connections cannot run other code than the rest, so whatever is said about a part
/// of them is refused, and what is missing is named. A skill has its own files.
#[test]
fn part_of_it() {
    let lab = unrelated();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let (all, list) = (asked(&lab), waiting(&lab));
    let was = (files(&lab), text(&lab, LEDGER), checkout(&lab));
    let some = connections(&["claude-desk", "hermes-trip"], &["crane"]);
    let mut most = whole();
    most.pop_last();
    let mixed = BTreeSet::from(["codex:mcp:kite", "claude-desk:skill:fold"].map(str::to_owned));
    let one = BTreeSet::from(["codex:mcp:press".to_owned()]);
    for decision in ["accept", "revoke", "defer"] {
        for chosen in [&some, &most, &mixed, &one] {
            let items: Vec<Value> = chosen.iter().map(|k| all[k].clone()).collect();
            let mut tries = vec![all_of(&lab, items, decision)];
            if chosen.len() == 1 {
                tries.push(decide(&lab, chosen.first().unwrap(), decision));
            }
            for (e, shown) in tries {
                let e = e.unwrap_err();
                assert!(shown.is_empty());
                assert_eq!(e.code, "invalid_params", "{e}");
                let details = e.details.unwrap();
                let mut missing: BTreeSet<_> = whole().difference(chosen).cloned().collect();
                // What accepting one takes along anyway is not missing.
                if decision == "accept" {
                    let along: Vec<_> = chosen.iter().flat_map(|k| &list[k]).collect();
                    missing.retain(|k| !along.contains(&k));
                }
                assert_eq!(named(&details["missing"]), missing);
                let mut rows = all.clone();
                rows.retain(|k, _| whole().contains(k));
                assert_eq!(rows_of(&details["together"]), rows);
                let next = details["next"].as_str().unwrap();
                assert!(next.contains("`together`"), "{next}");
            }
        }
    }
    let now = (files(&lab), text(&lab, LEDGER), checkout(&lab));
    assert!(now == was);

    // One of `items` is the same as `item`, and takes along what shares its place.
    let mut left = all;
    let one = left.remove("codex/work:skill:fold").unwrap();
    let (result, shown) = all_of(&lab, vec![one], "accept");
    let stays = &was.2[..12];
    let line = format!("从知识库目录加载代码的连接还没决定，继续跑那里现在的代码（版本 {stays}）");
    assert!(shown[0].summary.contains(&line), "{:#?}", shown[0].summary);
    let report = done((result, shown));
    assert_eq!(report["items"], json!(["codex/work:skill:fold"]));
    let along = ["codex:skill:fold", "codex/personal:skill:fold"].map(str::to_owned);
    assert_eq!(named(&report["with"]), BTreeSet::from(along.clone()));
    along.map(|k| left.remove(&k).unwrap());
    let run = |home: &str| text(&lab, &format!("{home}/skills/fold/scripts/run.sh"));
    assert!(run(".agents").contains("two") && run(".claude-desk").contains("one"));
    assert_eq!(checkout(&lab), was.2);

    // The connections alone, and the skills that are left after them.
    let rest: Vec<Value> = whole().iter().map(|k| left.remove(k).unwrap()).collect();
    let (result, shown) = all_of(&lab, rest, "accept");
    let line = goes("换", &was.2, &lab.head());
    assert_eq!(shown[0].summary[2], line, "{:#?}", shown[0].summary);
    let report = done((result, shown));
    assert_eq!(named(&report["items"]), whole());
    assert_eq!(checkout(&lab), lab.head());
    assert_eq!(asked(&lab), left);
    assert_eq!(changes(&lab)[0]["together"], json!([]));
    assert!(run(".claude-desk").contains("one"));
    done(all_of(&lab, left.into_values().collect(), "accept"));
    assert!(waiting(&lab).is_empty());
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
    // Skills have their own files: the library is at the new code already, so nothing can be
    // applied, and that says where it is decided.
    assert_eq!(checkout(&lab), lab.head());
    for method in ["local.plan", "local.apply"] {
        let e = lab.fail(method, json!({"target": "claude-desk"}), "blocked");
        let details = e.details.unwrap();
        assert_eq!(details["code_changes"], both, "{method}");
        let next = details["next"].as_str().unwrap();
        assert!(next.contains("sync.decide") && next.contains("at once"));
        let two = ["claude-desk:skill:fold", "claude-desk:skill:wave"];
        assert_eq!(details["items"], json!(two));
    }
    let mut mixed = items(0);
    mixed.push(items(1)[0].clone());
    let e = all_of(&lab, mixed, "accept").0.unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(e.details.unwrap()["items"], json!([items(1)[0]["item"]]));
    done(all_of(&lab, items(0), "accept"));
    assert_eq!(changes(&lab), json!([both[1]]));
}

/// What a skill also waits for is decided by itself. A connection comes with the others whatever
/// else it waits for, and as long as one of them cannot be accepted none of them is.
#[test]
fn what_else_there_is_to_decide() {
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
    let kept = fs::read_to_string(&config).unwrap();
    fs::write(&config, kept.replace("paper-kite", "paper-boat")).unwrap();
    install(&lab, &[("claude-trip", "copy")]);
    round(&lab);

    let free = asked(&lab);
    assert_eq!(keys(&free), whole());
    let mut more = connections(&LANDINGS, &["press"]);
    more.extend(connections(&["claude-trip"], &MCPS));
    more.insert("claude-desk:mcp:kite".to_owned());
    let said: BTreeSet<String> = free
        .iter()
        .filter(|(_, row)| row["more"] == true)
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(said, more);

    let list = waiting(&lab);
    let was = (files(&lab), text(&lab, LEDGER), checkout(&lab));
    let now = || (files(&lab), text(&lab, LEDGER), checkout(&lab));
    let all = || free.values().cloned().collect::<Vec<_>>();
    for other in ["codex:skill:fold", "codex:skill:wave"] {
        assert!(list.contains_key(other), "{other} in {list:?}");
        for decision in ["accept", "revoke", "defer"] {
            let mut items = all();
            items.push(json!({ "item": other }));
            let (e, shown) = all_of(&lab, items, decision);
            let e = e.unwrap_err();
            assert_eq!(e.code, "invalid_params", "{other}: {e}");
            assert_eq!(e.details.unwrap()["items"], json!([other]));
            assert!(shown.is_empty());
        }
    }
    // The edit by hand is in the way of one, so in the way of all of them.
    let (e, shown) = all_of(&lab, all(), "accept");
    let e = e.unwrap_err();
    assert!(shown.is_empty());
    assert_eq!(e.code, "external_change", "{e}");
    let details = e.details.unwrap();
    assert_eq!(details["item"], "claude-desk:mcp:kite");
    assert_eq!(details["holding"][0]["item"], "claude-desk:mcp:kite");
    let why = details["holding"][0]["reason"].as_str().unwrap();
    assert!(why.contains("被手改过"), "{why}");
    assert!(now() == was);

    fs::write(&config, kept).unwrap();
    round(&lab);
    let items = asked(&lab).into_values().collect();
    let report = done(all_of(&lab, items, "accept"));
    assert_eq!(checkout(&lab), lab.head());
    let mut gone = whole();
    // The landing that is set up another way changes whole.
    gone.extend(named(&report["with"]));
    let (left, before) = (waiting(&lab), list.keys().cloned());
    assert!(left.contains_key("codex:skill:fold"));
    let still: BTreeSet<String> = left.into_keys().collect();
    assert_eq!(
        before
            .filter(|k| !still.contains(k))
            .collect::<BTreeSet<_>>(),
        gone
    );
    let desk = fs::read_to_string(&config).unwrap();
    assert!(desk.contains("-mprinter") && desk.contains("paper-kite"));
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

/// Nobody can decide anything for an agent whose version is not known. Its skills stay out of
/// it; its connections run the same code as all others, so those wait for it as well.
#[test]
fn a_landing_that_waits_for_its_agent() {
    let lab = unrelated();
    let version = lab
        .home
        .join(".local/lib/node_modules/@openai/codex/package.json");
    let known = fs::read(&version).unwrap();
    fs::write(&version, r#"{"name": "@openai/codex", "version": "0.1.0"}"#).unwrap();
    script(&lab, SCRIPT, "two");
    round(&lab);
    let codex = |k: &&String| k.starts_with("codex");
    let free = asked(&lab);
    assert_eq!(free.len(), 28 - 3);
    assert!(!free.contains_key("codex:skill:fold"));
    let more = free.iter().filter(|(_, row)| row["more"] == true);
    let more: BTreeSet<&String> = more.map(|(k, _)| k).collect();
    assert_eq!(more, free.keys().filter(codex).collect());

    let mut mixed: Vec<Value> = free.values().cloned().collect();
    mixed.push(json!({ "item": "codex:skill:fold" }));
    let e = all_of(&lab, mixed, "accept").0.unwrap_err();
    assert_eq!(e.code, "invalid_params");
    assert_eq!(e.details.unwrap()["items"], json!(["codex:skill:fold"]));
    let was = (files(&lab), text(&lab, LEDGER), checkout(&lab));
    let (e, shown) = all_of(&lab, free.values().cloned().collect(), "accept");
    let e = e.unwrap_err();
    assert!(shown.is_empty());
    assert_eq!(e.code, "blocked", "{e}");
    let details = e.details.unwrap();
    let holding = details["holding"][0]["item"].as_str().unwrap();
    assert!(holding.starts_with("codex"), "{details:#}");
    assert!((files(&lab), text(&lab, LEDGER), checkout(&lab)) == was);

    fs::write(&version, known).unwrap();
    round(&lab);
    let items = asked(&lab);
    assert_eq!(items.len(), 28);
    done(all_of(&lab, items.into_values().collect(), "accept"));
    says(&lab, "two");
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
    assert_eq!(once(kite, false).code, "confirmation_stale");
    let refused = |lab: &Lab| {
        decide(lab, "hermes-trip:skill:fold", "revoke").0.unwrap();
    };
    let e = once(refused, false);
    assert_eq!(e.code, "not_found", "{e}");
    assert_eq!(
        e.details.unwrap()["items"],
        json!(["hermes-trip:skill:fold"])
    );
    // What is left is asked again, and goes through.
    let left: Vec<Value> = asked(&lab).into_values().collect();
    assert_eq!(left.len(), 28 - 1);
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
/// The details name every one of them, however many lines that takes.
#[test]
fn many_files() {
    const SERVER: &str = "skills/tool/server.py";
    const NAMED: &str = "skills/tool/words/zebra.py";
    let lab = house();
    let crane = format!(
        "transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"{SERVER}\", \"zebra.py\"]\n"
    );
    let long = "long/".repeat(8);
    let paths: Vec<String> = (0..599)
        .map(|n| format!("skills/tool/{long}m{n:03}.py"))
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
    assert_eq!(files["total"], 601);
    let shown = files["paths"].as_array().unwrap();
    assert_eq!(shown.len(), 50);
    let first = [SERVER, NAMED, &paths[0]];
    assert_eq!(shown[..3], first.map(|p| json!(p)));
    let start = format!("601 个文件变了：{}", first.join("、"));
    let (result, shown) = all_of(&lab, asked(&lab).into_values().collect(), "accept");
    done((result, shown.clone()));
    let line = format!("变了 601 个文件：{}", first.join("、"));
    let lines = &shown[0].summary;
    assert!(lines.iter().any(|l| l.starts_with(&line)), "{lines:#?}");
    let effects = &shown[0].effects.0;
    assert!(
        effects.iter().all(|e| e.detail.contains(&start)),
        "{effects:#?}"
    );
    let details = shown[0].details.concat();
    let missing: Vec<_> = paths.iter().filter(|p| !details.contains(*p)).collect();
    assert!(missing.is_empty(), "{missing:?}");
}
