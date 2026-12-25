//! The file a connection was written to is not there for a while: an agent is installed again, a
//! disk is out, somebody moved it. What Continuo has on record still loads the code of the
//! checkout once the file is back, so it is decided with the others as before (§12.17).
use super::{
    at_once::{all_of, asked, checkout, goes},
    decide::{decide, round, waiting, Decided},
    halfway::{refused, tree},
    one_code::{file_of, ledger, odd, trio, SERVER, TRIO},
    *,
};
use continuo_core::v2::contract::NodeState;

pub(super) const ASIDE: &str = "aside";
/// The file alone, or the whole directory of the agent.
const PLACES: [(&str, &str); 2] = [
    (".codex/config.toml", "这个文件现在不在"),
    (".codex", "这个目录现在不在"),
];
pub(super) const WAYS: [&str; 2] = ["把它放回来", "把这个落点移出布局，再接受移除"];

pub(super) fn aside(lab: &Lab, path: &str) {
    fs::rename(lab.home.join(path), lab.home.join(ASIDE)).unwrap();
}

pub(super) fn back(lab: &Lab, path: &str) {
    fs::rename(lab.home.join(ASIDE), lab.home.join(path)).unwrap();
}

/// Another device sends new code.
pub(super) fn sent(lab: &Lab, n: u32) {
    lab.landed(&[(SERVER, format!("n = {n}\n").as_bytes(), false)]);
}

/// The landings `ids` are in the layout no more.
pub(super) fn leave(lab: &Lab, ids: &[&str]) {
    let mut parts = LAYOUT.split("[[targets]]\n");
    let mut layout = parts.next().unwrap().to_owned();
    for part in parts {
        if !ids
            .iter()
            .any(|id| part.starts_with(&format!("id = \"{id}\"\n")))
        {
            layout += &format!("[[targets]]\n{part}");
        }
    }
    lab.landed(&[("layouts/default.toml", layout.as_bytes(), false)]);
}

fn runs(lab: &Lab) -> String {
    text(lab, &format!("library/{SERVER}"))
}

pub(super) fn all(lab: &Lab) -> Vec<Value> {
    asked(lab).into_values().collect()
}

/// `crane` and `kite` of every landing, which load the code.
fn whole() -> Vec<String> {
    let of = |t: &str| ["crane", "kite"].map(|id| format!("{t}:mcp:{id}"));
    TRIO.iter().flat_map(|t| of(t)).collect()
}

fn state(lab: &Lab) -> impl PartialEq {
    (tree(lab), checkout(lab), runs(lab))
}

/// Refused before anybody is asked, with nothing changed, and `holding` says it in the words of
/// a person.
pub(super) fn held_up(lab: &Lab, code: &str, call: impl FnOnce() -> Decided) -> Vec<String> {
    let was = state(lab);
    let out = call();
    assert!(out.1.is_empty(), "nobody is asked: {:#?}", out.1);
    let e = refused(out);
    assert!(state(lab) == was, "{e:#}");
    assert_eq!(e["code"], code, "{e:#}");
    let rows = e["details"]["holding"].as_array().unwrap().iter();
    rows.map(|row| format!("{} {}", row["item"], row["reason"].as_str().unwrap()))
        .collect()
}

pub(super) fn says(all: &[String], words: &[&str]) {
    for word in words {
        assert!(all.iter().any(|s| s.contains(word)), "{word} in {all:#?}");
    }
}

/// The new code goes nowhere, the rest goes on: texts, and what is read from a copy. Nobody can
/// accept for the others alone; once the file is back all of them can be accepted.
#[test]
fn nothing_goes_past_a_connection_whose_file_is_not_there() {
    for (path, why) in PLACES {
        println!("{path}");
        let lab = trio();
        let old = checkout(&lab);
        aside(&lab, path);
        let skill = FOLD.replace("once", "twice");
        lab.landed(&[
            (SERVER, b"n = 1\n", false),
            ("skills/fold/SKILL.md", skill.as_bytes(), false),
            (
                "notes/house.md",
                note("House rules", "Label twice.\n").as_bytes(),
                false,
            ),
        ]);
        let background = Caller::background(Policy::FULL);
        let run = lab.service.call(&background, "sync.run", json!({}));
        assert!(run.unwrap()["apply"]["error"].is_null());

        assert_eq!(
            (checkout(&lab), runs(&lab)),
            (old.clone(), "zero = 0\n".into())
        );
        for home in [".claude-desk", ".claude-trip"] {
            assert!(text(&lab, &format!("{home}/CLAUDE.md")).contains("Label twice."));
            let skill = text(&lab, &format!("{home}/skills/fold/SKILL.md"));
            assert!(skill.contains("twice"), "{skill}");
        }
        // The other files of that agent, as long as they can be told from what was taken away.
        if path != ".codex" {
            assert!(text(&lab, ".codex/AGENTS.md").contains("Label twice."));
        }
        let mut waits: Vec<String> = waiting(&lab).into_keys().collect();
        waits.retain(|item| whole().contains(item));
        assert_eq!(waits, whole());

        // With the others, or by itself.
        let every: Vec<Value> = whole().iter().map(|i| json!({ "item": i })).collect();
        for items in [every, vec![json!({"item": "codex:mcp:kite"})]] {
            let one = items.len() == 1;
            let (e, asked) = all_of(&lab, items, "accept");
            assert!(asked.is_empty());
            let e = e.unwrap_err();
            assert_eq!(checkout(&lab), old);
            assert_eq!(e.code == "blocked", !one, "{e} {:?}", e.details);
        }
        let named = held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
        assert_eq!(named.len(), 1, "one line for a file: {named:#?}");
        says(
            &named,
            &["codex:mcp:crane", "Codex", &format!("~/{path}"), why],
        );
        says(&named, &WAYS);

        back(&lab, path);
        round(&lab);
        assert_eq!(odd(&lab), Vec::<String>::new());
        let all = all(&lab);
        assert_eq!(all.len(), whole().len());
        let (done, asked) = all_of(&lab, all, "accept");
        done.unwrap();
        says(&asked[0].summary, &[&goes("换", &old, &lab.head())]);
        assert_eq!((checkout(&lab), runs(&lab)), (lab.head(), "n = 1\n".into()));
        assert_eq!(odd(&lab), Vec::<String>::new());
        // `press` starts the skill that changed, which is a question of its own.
        let left = waiting(&lab);
        assert!(!whole().iter().any(|i| left.contains_key(i)), "{left:#?}");
    }
}

/// Nobody has it any more: the landing leaves the layout, the person accepts that, and the others
/// go on. That is said while the file may still come back, and it is nobody's then.
#[test]
fn a_landing_that_is_gone_for_good_leaves_the_layout() {
    for (path, _) in PLACES {
        for refuses in [false, true] {
            println!("{path}, refused first: {refuses}");
            let lab = trio();
            let old = checkout(&lab);
            aside(&lab, path);
            sent(&lab, 1);
            round(&lab);
            if refuses {
                done(all_of(&lab, all(&lab), "revoke"));
            } else {
                held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
            }
            leave(&lab, &["codex"]);
            round(&lab);
            assert_eq!(checkout(&lab), old);

            let (out, asked) = decide(&lab, "codex:mcp:crane", "accept");
            out.unwrap();
            let summary = &asked[0].summary;
            says(summary, &["移除落点 codex 的 MCP 连接「crane」"]);
            says(
                summary,
                &["Codex 的文件 ~/.codex/config.toml 现在不在，里面的连接 crane、kite、press 拿不掉"],
            );
            assert!(ledger(&lab)["landings"]["codex"].is_null());
            assert!(!lab.home.join(path).exists());
            assert_eq!(odd(&lab), Vec::<String>::new());
            assert_eq!(checkout(&lab), old);

            if refuses {
                let items = lab.ok("sync.held", json!({}))["declined"][0]["items"].clone();
                assert_eq!(items.as_array().unwrap().len(), 4, "{items:#}");
                done(lab.confirmed("sync.unpin", json!({ "items": items })));
            }
            done(all_of(&lab, all(&lab), "accept"));
            assert_eq!((checkout(&lab), runs(&lab)), (lab.head(), "n = 1\n".into()));
            back(&lab, path);
            round(&lab);
            assert_eq!(odd(&lab), Vec::<String>::new());
            assert!(waiting(&lab).is_empty());
            // What was in a directory that was away is on record until it is taken away.
            let left = lab.ok("local.status", json!({}))["left"].clone();
            assert_eq!(
                left.as_array().unwrap().len(),
                usize::from(path == ".codex")
            );
        }
    }
}

/// The agent itself is gone as well. As long as there is a directory of it nothing in there is
/// judged, and it is said what to do then.
#[test]
fn an_agent_that_was_uninstalled_leaves_with_its_directory() {
    let lab = trio();
    let old = checkout(&lab);
    let package = ".local/lib/node_modules/@openai/codex";
    fs::rename(lab.home.join(package), lab.home.join("package")).unwrap();
    fs::remove_file(lab.home.join(PLACES[0].0)).unwrap();
    sent(&lab, 1);
    round(&lab);
    let named = held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
    says(&named, &["Codex 的 ~/.codex/config.toml", WAYS[1]]);
    leave(&lab, &["codex"]);
    round(&lab);
    let named = held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
    says(&named, &["把它的目录 ~/.codex 挪走或者删掉"]);
    aside(&lab, ".codex");
    round(&lab);
    assert_eq!(checkout(&lab), old);
    done(decide(&lab, "codex:mcp:crane", "accept"));
    assert!(ledger(&lab)["landings"]["codex"].is_null());
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!((checkout(&lab), runs(&lab)), (lab.head(), "n = 1\n".into()));
    assert_eq!(odd(&lab), Vec::<String>::new());
}

/// The landing gets another name while the file is not there. It is to be written in the same
/// place, so nothing is taken for gone.
#[test]
fn a_landing_with_another_name_waits_for_the_file() {
    let lab = trio();
    let old = checkout(&lab);
    let (path, why) = PLACES[0];
    aside(&lab, path);
    let layout = LAYOUT.replace("id = \"codex\"\n", "id = \"paper\"\n");
    assert_ne!(layout, LAYOUT);
    lab.landed(&[
        (SERVER, b"n = 1\n", false),
        ("layouts/default.toml", layout.as_bytes(), false),
    ]);
    round(&lab);
    let named = held_up(&lab, "blocked", || {
        decide(&lab, "paper:mcp:crane", "accept")
    });
    says(&named, &["Codex 的 ~/.codex/config.toml", why]);
    assert!(!lab.home.join(path).exists());
    back(&lab, path);
    round(&lab);
    assert_eq!((checkout(&lab), odd(&lab)), (old, Vec::new()));
    done(all_of(&lab, all(&lab), "accept"));
    assert!(ledger(&lab)["landings"]["codex"].is_null());
    assert_eq!((checkout(&lab), runs(&lab)), (lab.head(), "n = 1\n".into()));
    assert!(text(&lab, path).contains(SERVER));
    assert!(waiting(&lab).is_empty());
}

/// The new code is refused while the file is not there: it is said of whom nobody can tell what
/// runs, and once the file is back it runs what the others do.
#[test]
fn refusing_says_whose_file_is_not_there() {
    for (path, _) in PLACES {
        println!("{path}");
        let lab = trio();
        let old = checkout(&lab);
        aside(&lab, path);
        sent(&lab, 1);
        round(&lab);
        for decision in ["defer", "revoke"] {
            let (done, asked) = all_of(&lab, all(&lab), decision);
            done.unwrap();
            let at = &old[..12];
            let runs = format!("从那里加载代码的连接继续跑现在的代码（版本 {at}）");
            let not = "Codex 的连接 crane、kite 现在没在跑：它的文件现在不在（~/.codex/config.toml）。放回来以后，跑的也是这一版";
            says(&asked[0].summary, &["共 6 项", &runs, not]);
        }
        back(&lab, path);
        round(&lab);
        assert_eq!((checkout(&lab), runs(&lab)), (old, "zero = 0\n".into()));
        assert_eq!(odd(&lab), Vec::<String>::new());
        assert!(waiting(&lab).is_empty());
        let declined = lab.ok("sync.held", json!({}))["declined"].clone();
        assert_eq!(declined[0]["items"].as_array().unwrap().len(), 6);
    }
}

/// The person accepts while one file is not there, puts it back, and refuses then: what was
/// refused runs nowhere.
#[test]
fn refused_once_the_file_is_back() {
    let lab = trio();
    let old = checkout(&lab);
    let (path, _) = PLACES[0];
    aside(&lab, path);
    sent(&lab, 1);
    round(&lab);
    held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
    back(&lab, path);
    round(&lab);
    let (done, asked) = all_of(&lab, all(&lab), "revoke");
    done.unwrap();
    let summary = &asked[0].summary;
    says(summary, &["共 6 项", &format!("（版本 {}）", &old[..12])]);
    assert!(
        !summary.iter().any(|s| s.contains("现在不在")),
        "{summary:#?}"
    );
    for n in [2, 3] {
        assert_eq!(
            (checkout(&lab), runs(&lab)),
            (old.clone(), "zero = 0\n".into())
        );
        assert_eq!(odd(&lab), Vec::<String>::new());
        sent(&lab, n);
        round(&lab);
    }
}

/// None of the files is there, for as long as a round in the background takes.
#[test]
fn a_round_while_no_file_is_there() {
    let lab = trio();
    let old = checkout(&lab);
    sent(&lab, 1);
    round(&lab);
    let files = TRIO.map(|target| lab.home.join(file_of(target)));
    let other = |file: &PathBuf| file.with_extension(ASIDE);
    files.iter().for_each(|f| fs::rename(f, other(f)).unwrap());
    let background = Caller::background(Policy::FULL);
    let run = lab.service.call(&background, "sync.run", json!({}));
    assert!(run.unwrap()["apply"]["error"].is_null());

    let named = held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
    says(
        &named,
        &[
            "Claude Code 的 ~/.claude-desk/.claude.json",
            "Claude Code 的 ~/.claude-trip/.claude.json",
            "Codex 的 ~/.codex/config.toml",
        ],
    );
    let (_, asked) = all_of(&lab, all(&lab), "defer");
    let summary = &asked[0].summary;
    says(summary, &["知识库目录不动，还是现在的代码"]);
    assert!(
        !summary.iter().any(|s| s.contains("继续跑")),
        "{summary:#?}"
    );

    files.iter().for_each(|f| fs::rename(other(f), f).unwrap());
    assert_eq!((checkout(&lab), runs(&lab)), (old, "zero = 0\n".into()));
    assert_eq!(odd(&lab), Vec::<String>::new());
    round(&lab);
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(odd(&lab), Vec::<String>::new());
    assert_eq!(checkout(&lab), lab.head());
}

/// Taking code back needs all of them as well.
#[test]
fn taking_back_waits_for_the_file_too() {
    let lab = trio();
    let old = checkout(&lab);
    sent(&lab, 1);
    round(&lab);
    done(all_of(&lab, all(&lab), "accept"));
    let record = lab.ok("sync.held", json!({}))["records"][0]["id"].clone();
    let undo = json!({ "record": record });
    let (path, why) = PLACES[0];
    aside(&lab, path);
    let named = held_up(&lab, "blocked", || {
        lab.confirmed("sync.undo_apply", undo.clone())
    });
    says(
        &named,
        &["codex:mcp:crane", "Codex 的 ~/.codex/config.toml", why],
    );
    back(&lab, path);
    done(lab.confirmed("sync.undo_apply", undo));
    assert_eq!(checkout(&lab), old);
    assert_eq!(odd(&lab), Vec::<String>::new());
}

/// The only way on for a connection that was edited by hand gives the edit up: that is said
/// first, with where the file as it was can be found then.
#[test]
fn an_edit_by_hand_is_given_up_knowingly() {
    let lab = trio();
    let config = lab.home.join(file_of("codex"));
    let mine = text(&lab, &file_of("codex")).replace(SERVER, &format!("{SERVER}\", \"--mine"));
    fs::write(&config, &mine).unwrap();
    sent(&lab, 1);
    round(&lab);
    let named = held_up(&lab, "external_change", || {
        all_of(&lab, all(&lab), "accept")
    });
    says(
        &named,
        &[
            "codex:mcp:crane",
            "它在 agent 的文件里被手改过",
            "你改的内容会被换掉；想留着，先自己另存一份",
            "~/.config/continuo/state/writer",
        ],
    );
    let mut place = json!({
        "target": "codex", "path": "~/.codex/config.toml", "locator": "/mcp_servers/crane",
    });
    let mut settle = |action: &str| {
        place["action"] = json!(action);
        lab.confirmed("local.reclaim", place.clone())
    };
    for (why, then) in [
        ("知识库的新版本还在等你决定", "sync.decide"),
        ("知识库的新版本你选了不要", "sync.unpin"),
    ] {
        for action in ["reclaim", "unmanage"] {
            let e = refused(settle(action));
            assert_eq!(e["code"], "blocked", "{e:#}");
            assert!(e["message"].as_str().unwrap().contains(why), "{e:#}");
            let next = e["details"]["next"].as_str().unwrap();
            for word in [then, "restore", "先自己另存一份", "~/.config/continuo/"] {
                assert!(next.contains(word), "{word} in {next}");
            }
        }
        if then == "sync.decide" {
            done(all_of(&lab, all(&lab), "revoke"));
        }
    }
    let restored = done(settle("restore"));
    let kept: Value =
        serde_json::from_str(&text(&lab, &restored["backup"].as_str().unwrap()[2..])).unwrap();
    let NodeState::File { content, .. } = serde_json::from_value(kept["data"].clone()).unwrap()
    else {
        panic!("{kept:#}");
    };
    assert_eq!(content, mine.as_bytes());
    assert!(!text(&lab, &file_of("codex")).contains("--mine"));

    let items = lab.ok("sync.held", json!({}))["declined"][0]["items"].clone();
    done(lab.confirmed("sync.unpin", json!({ "items": items })));
    done(all_of(&lab, all(&lab), "accept"));
    assert_eq!(odd(&lab), Vec::<String>::new());
    assert_eq!(checkout(&lab), lab.head());
}

/// The person deleted a skill that is to go before they accepted that: there is nothing to bring
/// back first. One that stays in the library is still an edit.
#[test]
fn what_is_to_go_and_is_gone_already_is_accepted() {
    let lab = trio();
    let folder = lab.home.join(".claude-desk/skills/fold");
    fs::rename(&folder, lab.home.join(ASIDE)).unwrap();
    lab.landed(&[(
        "skills/fold/SKILL.md",
        FOLD.replace("once", "twice").as_bytes(),
        false,
    )]);
    round(&lab);
    let e = refused(decide(&lab, "claude-desk:skill:fold", "accept"));
    assert_eq!(e["code"], "external_change", "{e:#}");
    assert!(!folder.exists());

    let set = b"title = \"Shared\"\nalways = [\"house\"]\nmcp = [\"crane\", \"kite\"]\n";
    lab.landed(&[("sets/common.toml", set, false)]);
    round(&lab);
    done(decide(&lab, "claude-desk:skill:fold", "accept"));
    assert!(!folder.exists());
    let skills = |target: &str| ledger(&lab)["landings"][target]["target"]["skills"].clone();
    assert_eq!(skills("claude-desk"), json!([]));
    assert_eq!(skills("claude-trip").as_array().unwrap().len(), 1);
    assert!(lab.home.join(".claude-trip/skills/fold/SKILL.md").exists());
}

/// Whatever keeps one of them, `holding` says it in Chinese and not in a word for programs.
#[test]
fn what_holds_the_others_up_is_said_to_a_person() {
    let package = ".local/lib/node_modules/@openai/codex/package.json";
    let local = ".config/continuo/local.toml";
    for (file, from, to, code, why) in [
        (package, "0.177.4", "9.x", "blocked", "认不出 Codex 的版本"),
        (local, "", "disabled = [\"codex\"]\n", "blocked", "停用了"),
        (
            ".codex/config.toml",
            "model = ",
            "model = [[[",
            "blocked",
            "读不出它在 agent 的文件里是什么样",
        ),
    ] {
        println!("{why}");
        let lab = trio();
        sent(&lab, 1);
        round(&lab);
        let was = text(&lab, file);
        fs::write(lab.home.join(file), was.replacen(from, to, 1).as_str()).unwrap();
        if from.is_empty() {
            fs::write(lab.home.join(file), format!("{to}{was}")).unwrap();
        }
        round(&lab);
        let named = held_up(&lab, code, || all_of(&lab, all(&lab), "accept"));
        says(&named, &["codex:mcp:", why]);
        for line in &named {
            assert!(!line.contains("version_unknown"), "{line}");
            assert!(!line.contains("this "), "{line}");
        }
        fs::write(lab.home.join(file), was).unwrap();
        round(&lab);
        done(all_of(&lab, all(&lab), "accept"));
        assert_eq!(odd(&lab), Vec::<String>::new());
    }
}

/// An earlier write cannot be taken back once its file was written again: it says which file.
#[test]
fn a_rollback_names_the_file_that_changed_since() {
    let lab = trio();
    let receipts = lab.ok("local.receipts", json!({}));
    let first = receipts["receipts"].as_array().unwrap().iter();
    let first = first
        .filter(|r| r.to_string().contains(".codex/AGENTS.md"))
        .last();
    let first = first.unwrap_or_else(|| panic!("{receipts:#}"))["id"].clone();
    let body = note("House rules", "Label twice.\n");
    lab.landed(&[("notes/house.md", body.as_bytes(), false)]);
    round(&lab);
    let was = tree(&lab);
    let e = refused(lab.confirmed("local.rollback", json!({ "receipt": first })));
    assert_eq!(e["code"], "external_change", "{e:#}");
    assert_eq!(e["details"]["path"], "~/.codex/AGENTS.md", "{e:#}");
    let said = e["message"].as_str().unwrap();
    assert!(said.starts_with("~/.codex/AGENTS.md "), "{e:#}");
    assert!(tree(&lab) == was);
}
