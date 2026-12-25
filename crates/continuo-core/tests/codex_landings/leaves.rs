//! What is to go while the file it is in is not there. The agent has it again once the file is
//! back, so nothing is taken for gone as long as the landing goes on (§12.17).
use super::{
    at_once::{all_of, checkout},
    away::{all, aside, back, held_up, leave, says, sent, WAYS},
    decide::{decide, round, waiting},
    one_code::{file_of, ledger, odd, server, trio, SERVER},
    *,
};

/// A landing, the name of its agent and the file its texts are in.
type Case = (&'static str, &'static str, &'static str);

/// Each of these once for every agent.
macro_rules! every {
    ($($name:ident),*) => {
        every!(claude, ("claude-trip", "Claude Code", ".claude-trip/CLAUDE.md"), $($name)*);
        every!(codex, ("codex", "Codex", ".codex/AGENTS.md"), $($name)*);
        every!(hermes, ("hermes-desk", "Hermes", ".hermes/SOUL.md"), $($name)*);
    };
    ($agent:ident, $case:expr, $($name:ident)*) => {
        mod $agent {
            $(#[test]
            fn $name() {
                super::$name($case)
            })*
        }
    };
}
every!(
    a_connection_waits_for_its_file,
    a_connection_taken_out_by_hand_goes_at_once,
    a_text_waits_for_its_file,
    another_definition_waits_for_the_file,
    taking_a_new_one_back_waits_for_the_file,
    a_landing_leaves_and_says_what_stays_in_its_file
);

const HOUSE_ONLY: &str = "always = [\"house\"]";
const ALL: &str = "\"crane\", \"kite\", \"press\"";

/// Every landing of the library has the text, the skill and the connections, `target` as well.
fn with(target: &str) -> Lab {
    let lab = trio();
    if target == "hermes-desk" {
        fs::write(lab.home.join(file_of(target)), "model: paper\n").unwrap();
        apply(&lab, target);
    }
    lab
}

/// The landings have these texts and connections from now on.
fn keeps(lab: &Lab, texts: &str, mcp: &str) {
    let set = format!("title = \"Shared\"\n{texts}\nskills = [\"fold\"]\nmcp = [{mcp}]\n");
    lab.landed(&[("sets/common.toml", set.as_bytes(), false)]);
    round(lab);
}

fn has(lab: &Lab, target: &str, id: &str) -> bool {
    text(lab, &file_of(target)).contains(id)
}

/// The person takes the connection `id` out of the file.
fn take_out(lab: &Lab, target: &str, id: &str) {
    let (file, was) = (lab.home.join(file_of(target)), text(lab, &file_of(target)));
    let without = |mut config: Value, table: &str| {
        let gone = config[table].as_object_mut().unwrap().remove(id);
        assert!(gone.is_some(), "{was}");
        config
    };
    let now = match target {
        "codex" => {
            let config = without(toml::from_str(&was).unwrap(), "mcp_servers");
            toml_edit::ser::to_string(&config).unwrap()
        }
        "hermes-desk" => {
            let config = without(serde_yaml::from_str(&was).unwrap(), "mcp_servers");
            serde_yaml::to_string(&config).unwrap()
        }
        _ => without(serde_json::from_str(&was).unwrap(), "mcpServers").to_string(),
    };
    fs::write(file, now).unwrap();
}

/// `press` starts a program from its own copy, `kite` may load code from the checkout: neither is
/// gone because the file is not there. Once it is back they are taken out of it.
fn a_connection_waits_for_its_file((target, agent, _): Case) {
    let lab = with(target);
    let file = file_of(target);
    aside(&lab, &file);
    keeps(&lab, HOUSE_ONLY, "\"crane\"");
    let items = ["press", "kite"].map(|id| format!("{target}:mcp:{id}"));
    for item in &items {
        let named = held_up(&lab, "blocked", || decide(&lab, item, "accept"));
        says(
            &named,
            &[item, &format!("{agent} 的 ~/{file}"), "这个文件现在不在"],
        );
        says(&named, &WAYS);
    }

    back(&lab, &file);
    round(&lab);
    for item in &items {
        let (out, asked) = decide(&lab, item, "accept");
        out.unwrap();
        let summary = &asked[0].summary;
        assert!(
            !summary.iter().any(|s| s.contains("拿不掉")),
            "{summary:#?}"
        );
    }
    assert!(!has(&lab, target, "press") && !has(&lab, target, "kite"));
    assert!(has(&lab, target, SERVER));
    let mcp = &ledger(&lab)["landings"][target]["target"]["mcp"];
    assert_eq!(mcp.as_array().unwrap().len(), 1, "{mcp:#}");
    assert_eq!(odd(&lab), Vec::<String>::new());
    let waits = waiting(&lab);
    assert!(
        !items.iter().any(|item| waits.contains_key(item)),
        "{waits:#?}"
    );
}

/// The file is there and the person took one out of it: there is nothing to bring back first.
fn a_connection_taken_out_by_hand_goes_at_once((target, _, _): Case) {
    let lab = with(target);
    for id in ["press", "kite"] {
        take_out(&lab, target, id);
    }
    keeps(&lab, HOUSE_ONLY, "\"crane\"");
    for id in ["press", "kite"] {
        let (out, asked) = decide(&lab, &format!("{target}:mcp:{id}"), "accept");
        out.unwrap();
        let summary = &asked[0].summary;
        assert!(
            !summary.iter().any(|s| s.contains("拿不掉")),
            "{summary:#?}"
        );
    }
    assert!(has(&lab, target, SERVER));
    assert_eq!(odd(&lab), Vec::<String>::new());
}

/// The same for a text, which is a part of a file as well.
fn a_text_waits_for_its_file((target, agent, file): Case) {
    let lab = with(target);
    let mine = |lab: &Lab| text(lab, file).contains("Label every folder.");
    assert!(mine(&lab));
    aside(&lab, file);
    keeps(&lab, "always = []", ALL);
    let item = format!("{target}:always:house");
    let named = held_up(&lab, "blocked", || decide(&lab, &item, "accept"));
    says(
        &named,
        &[&item, &format!("{agent} 的 ~/{file}"), "这个文件现在不在"],
    );
    back(&lab, file);
    assert!(mine(&lab));
    round(&lab);
    done(decide(&lab, &item, "accept"));
    assert!(!lab.home.join(file).exists() || !mine(&lab));
}

/// A connection that only gets another definition: the file is not there, nobody edited it.
fn another_definition_waits_for_the_file((target, agent, _): Case) {
    let lab = with(target);
    let file = file_of(target);
    aside(&lab, &file);
    let loud = server("python3", &format!("\"{SERVER}\", \"--loud\""));
    lab.landed(&[("mcp/crane.toml", loud.as_bytes(), false)]);
    round(&lab);
    let item = format!("{target}:mcp:crane");
    let named = held_up(&lab, "blocked", || decide(&lab, &item, "accept"));
    says(
        &named,
        &[&item, &format!("{agent} 的 ~/{file}"), "这个文件现在不在"],
    );
    assert!(!named.iter().any(|s| s.contains("手改")), "{named:#?}");
    back(&lab, &file);
    round(&lab);
    done(decide(&lab, &item, "accept"));
    assert!(has(&lab, target, "--loud"));
    assert_eq!(odd(&lab), Vec::<String>::new());
}

/// A connection that was accepted goes again when that is taken back, but not while the file it
/// is in is not there.
fn taking_a_new_one_back_waits_for_the_file((target, agent, _): Case) {
    let lab = with(target);
    let file = file_of(target);
    let clip = server("npx", "\"paper-clip\"");
    lab.landed(&[("mcp/clip.toml", clip.as_bytes(), false)]);
    keeps(&lab, HOUSE_ONLY, &format!("{ALL}, \"clip\""));
    done(decide(&lab, &format!("{target}:mcp:clip"), "accept"));
    assert!(has(&lab, target, "paper-clip"));
    let records = lab.ok("sync.held", json!({}))["records"].clone();
    let undo = json!({ "record": records[0]["id"] });
    aside(&lab, &file);
    let named = held_up(&lab, "blocked", || {
        lab.confirmed("sync.undo_apply", undo.clone())
    });
    says(&named, &["clip", &format!("{agent} 的 ~/{file}")]);
    back(&lab, &file);
    done(lab.confirmed("sync.undo_apply", undo));
    assert!(!has(&lab, target, "paper-clip"));
    assert_eq!(odd(&lab), Vec::<String>::new());
}

/// The landing leaves the layout while its file, or its whole directory, is not there. That can
/// be accepted, and everything that stays in there is named. Where links in that directory keep
/// the others, it is said what comes first.
fn a_landing_leaves_and_says_what_stays_in_its_file((target, agent, texts): Case) {
    let dir = texts.split('/').next().unwrap();
    for whole in [false, true] {
        let lab = with(target);
        let file = file_of(target);
        let path = if whole { dir } else { &file };
        println!("{path}");
        aside(&lab, path);
        sent(&lab, 1);
        let ids: &[&str] = match target {
            // Both have the same directory.
            "hermes-desk" => &["hermes-desk", "hermes-trip"],
            _ => &[target],
        };
        leave(&lab, ids);
        round(&lab);
        // Only what Claude Code has in there links to the library.
        if whole && target == "claude-trip" {
            let named = held_up(&lab, "blocked", || all_of(&lab, all(&lab), "accept"));
            let first = format!("先单独接受移除它（例如 {target}:always:house），再接受其余的");
            says(&named, &["落点 claude-trip 已经移出布局", &first]);
        }

        let (out, asked) = match target {
            // With the new code for the others.
            "hermes-desk" => all_of(&lab, all(&lab), "accept"),
            _ => decide(&lab, &format!("{target}:mcp:crane"), "accept"),
        };
        out.unwrap();
        let summary = &asked[0].summary;
        let stays = |file: &str, what: &str| {
            format!("{agent} 的文件 ~/{file} 现在不在，里面的{what} 拿不掉")
        };
        says(summary, &[&stays(&file, "连接 crane、kite、press")]);
        let text = stays(texts, "文字 ");
        let text = text.strip_suffix(" 拿不掉").unwrap();
        assert_eq!(
            summary.iter().any(|s| s.contains(text)),
            whole,
            "{summary:#?}"
        );
        assert!(ledger(&lab)["landings"][target].is_null());

        if target != "hermes-desk" {
            done(all_of(&lab, all(&lab), "accept"));
        }
        assert_eq!(checkout(&lab), lab.head());
        back(&lab, path);
        round(&lab);
        assert_eq!(odd(&lab), Vec::<String>::new());
        // As it was said.
        assert!(["crane", "kite", "press"]
            .iter()
            .all(|id| has(&lab, target, id)));
        let left = lab.ok("local.status", json!({}))["left"].clone();
        assert_eq!(left.as_array().unwrap().is_empty(), !whole, "{left:#}");
    }
}
