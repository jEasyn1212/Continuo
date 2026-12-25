//! What is to go while the file it is in is not there. The agent has it again once the file is
//! back, so nothing is taken for gone as long as the landing goes on (§12.17).
use super::{
    at_once::{all_of, checkout},
    away::{all, aside, back, held_up, leave, says, sent, WAYS},
    decide::{decide, round, waiting},
    halfway::refused,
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
    a_landing_leaves_and_says_what_stays_in_its_file,
    taking_a_removal_back_waits_for_the_file,
    a_file_with_nothing_in_it_is_made_again,
    a_new_connection_waits_for_the_file,
    a_skill_that_is_not_there_is_named_when_it_goes,
    a_note_with_a_folder_that_is_not_there_is_named_as_well,
    a_directory_that_is_not_there_is_said_in_words,
    an_earlier_apply_says_what_is_to_be_taken_back_first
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
        // The skill is in another directory of Codex.
        let skill = format!(
            "{agent} 的技能「fold」现在不在（~/{dir}/skills/fold）。哪天放回来，它还在那里，「本机应用」页会列出来，在那里拿掉"
        );
        let gone = whole && target != "codex";
        assert_eq!(summary.contains(&skill), gone, "{summary:#?}");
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

/// What was accepted last.
fn last(lab: &Lab) -> Value {
    json!({ "record": lab.ok("sync.held", json!({}))["records"][0]["id"] })
}

/// Everything of `target` that waits is accepted, `item` as the last one.
fn accept_each(lab: &Lab, target: &str, item: &str) {
    let items = waiting(lab).into_keys();
    let mut items: Vec<String> = items.filter(|i| i.starts_with(target)).collect();
    items.sort_by_key(|i| i.ends_with(item));
    for item in &items {
        done(decide(lab, item, "accept"));
    }
}

/// A connection or a text that was taken out goes back in when that is taken back, but not into
/// a new file while the one it was in is not there. The same when it was the only one in there.
fn taking_a_removal_back_waits_for_the_file((target, agent, texts): Case) {
    for (item, texts_left, mcp_left) in [
        ("mcp:kite", HOUSE_ONLY, "\"crane\", \"press\""),
        ("mcp:kite", HOUSE_ONLY, ""),
        ("always:house", "always = []", ALL),
    ] {
        println!("{item}, with {mcp_left}");
        let lab = with(target);
        let id = item.split(':').nth(1).unwrap();
        let file = match id {
            "house" => texts.to_owned(),
            _ => file_of(target),
        };
        // Somebody else has something in there as well.
        if id == "house" {
            let own = format!("{}\n# Mine\n", text(&lab, &file));
            fs::write(lab.home.join(&file), own).unwrap();
        }
        keeps(&lab, texts_left, mcp_left);
        accept_each(&lab, target, item);
        let undo = last(&lab);
        let mark = match id {
            "house" => "Label every folder.",
            _ => "paper-kite",
        };
        let was = text(&lab, &file);
        assert!(!was.contains(mark), "{was}");

        aside(&lab, &file);
        let named = held_up(&lab, "blocked", || {
            lab.confirmed("sync.undo_apply", undo.clone())
        });
        let at = format!("{agent} 的 ~/{file}");
        says(
            &named,
            &[&format!("{target}:{item}"), &at, "这个文件现在不在"],
        );
        says(&named, &WAYS);
        assert!(!lab.home.join(&file).exists());
        // It is gone for good and there is nothing to restore: an empty one is as good.
        if mcp_left.is_empty() {
            fs::write(lab.home.join(&file), "").unwrap();
            done(lab.confirmed("sync.undo_apply", undo));
            assert!(has(&lab, target, mark));
            continue;
        }

        back(&lab, &file);
        done(lab.confirmed("sync.undo_apply", undo));
        let now = text(&lab, &file);
        assert!(now.contains(mark), "{now}");
        assert!(id != "house" || now.contains("# Mine"), "{now}");
        assert_eq!(odd(&lab), Vec::<String>::new());
    }
}

/// Nothing is lost with a file that was left empty, and nobody waits for one that was never there.
fn a_file_with_nothing_in_it_is_made_again((target, _, texts): Case) {
    let lab = with(target);
    let file = lab.home.join(texts);
    let all = text(&lab, texts);
    let start = all.find("<!-- continuo:start").unwrap();
    fs::write(&file, &all[start..]).unwrap();
    for set in ["work", "personal"] {
        let none = format!("title = \"{set}\"\n");
        lab.landed(&[(&format!("sets/{set}.toml"), none.as_bytes(), false)]);
    }
    keeps(&lab, "always = []", ALL);
    accept_each(&lab, target, "always:house");
    assert_eq!(text(&lab, texts).trim(), "");
    fs::remove_file(&file).unwrap();
    done(lab.confirmed("sync.undo_apply", last(&lab)));
    assert!(text(&lab, texts).contains("Label every folder."));

    let lab = house();
    let file = file_of(target);
    let _ = fs::remove_file(lab.home.join(&file));
    apply(&lab, target);
    let clip = server("npx", "\"paper-clip\"");
    lab.landed(&[
        ("mcp/clip.toml", clip.as_bytes(), false),
        (
            "sets/common.toml",
            format!("title = \"Shared\"\n{HOUSE_ONLY}\nmcp = [\"clip\"]\n").as_bytes(),
            false,
        ),
    ]);
    round(&lab);
    assert!(!lab.home.join(&file).exists());
    done(decide(&lab, &format!("{target}:mcp:clip"), "accept"));
    assert!(has(&lab, target, "paper-clip"));
}

/// One that was never in the file is no reason to make another file either.
fn a_new_connection_waits_for_the_file((target, agent, _): Case) {
    let lab = with(target);
    let file = file_of(target);
    aside(&lab, &file);
    let clip = server("npx", "\"paper-clip\"");
    lab.landed(&[("mcp/clip.toml", clip.as_bytes(), false)]);
    keeps(&lab, HOUSE_ONLY, &format!("{ALL}, \"clip\""));
    let item = format!("{target}:mcp:clip");
    let named = held_up(&lab, "blocked", || decide(&lab, &item, "accept"));
    says(
        &named,
        &[&item, &format!("{agent} 的 ~/{file}"), "这个文件现在不在"],
    );
    back(&lab, &file);
    round(&lab);
    done(decide(&lab, &item, "accept"));
    assert!(has(&lab, target, "paper-clip"));
    assert_eq!(odd(&lab), Vec::<String>::new());
}

/// Where the skill of a landing is, below home.
fn skill_of(target: &str) -> String {
    let root = match target {
        "codex" => ".agents",
        "hermes-desk" => ".hermes",
        _ => ".claude-trip",
    };
    format!("{root}/skills/fold")
}

/// A skill that is not there is taken for gone, so nothing waits for it. Whoever only put it
/// somewhere else for a while is told that it is theirs from then on.
fn a_skill_that_is_not_there_is_named_when_it_goes((target, agent, _): Case) {
    for leaves in [false, true] {
        for there in [true, false] {
            println!("the landing leaves: {leaves}, the skill is there: {there}");
            let lab = with(target);
            let skill = skill_of(target);
            if !there {
                aside(&lab, &skill);
            }
            if leaves {
                let ids: &[&str] = match target {
                    "hermes-desk" => &["hermes-desk", "hermes-trip"],
                    _ => &[target],
                };
                leave(&lab, ids);
            } else {
                let set = format!("title = \"Shared\"\n{HOUSE_ONLY}\nmcp = [{ALL}]\n");
                lab.landed(&[("sets/common.toml", set.as_bytes(), false)]);
            }
            round(&lab);
            let (out, asked) = decide(&lab, &format!("{target}:skill:fold"), "accept");
            out.unwrap();
            let line = format!(
                "{agent} 的技能「fold」现在不在（~/{skill}）。哪天放回来，它还在那里，Continuo 不再管，要你自己删"
            );
            let summary = &asked[0].summary;
            let said = summary.iter().filter(|s| **s == line).count();
            assert_eq!(said, usize::from(!there), "{summary:#?}");

            // As it was said.
            if !there {
                back(&lab, &skill);
            }
            round(&lab);
            let here = lab.home.join(&skill).symlink_metadata().is_ok();
            assert_eq!(here, !there);
            assert_eq!(lab.ok("local.status", json!({}))["left"], json!([]));
        }
    }
}

/// A note on demand has a folder like that, which is on nobody's record.
fn a_note_with_a_folder_that_is_not_there_is_named_as_well((target, agent, _): Case) {
    let lab = with(target);
    let set = |more: &str| {
        let text =
            format!("title = \"Shared\"\n{HOUSE_ONLY}\nskills = [\"fold\"]\nmcp = [{ALL}]\n{more}");
        lab.landed(&[
            (
                "notes/fare.md",
                note("Fare", "Ask for a window seat.\n").as_bytes(),
                false,
            ),
            ("sets/common.toml", text.as_bytes(), false),
        ]);
        round(&lab);
    };
    set("on_demand = [{ note = \"fare\", when = \"Booking a train\" }]\n");
    let item = format!("{target}:on_demand:fare");
    if waiting(&lab).contains_key(&item) {
        done(decide(&lab, &item, "accept"));
    }
    let folder = skill_of(target).replace("fold", "fare");
    aside(&lab, &folder);
    set("");
    let (out, asked) = decide(&lab, &item, "accept");
    out.unwrap();
    let line = format!(
        "{agent} 的按需文字「fare」现在不在（~/{folder}/SKILL.md）。哪天放回来，它还在那里，Continuo 不再管，要你自己删"
    );
    let summary = &asked[0].summary;
    assert!(summary.contains(&line), "{summary:#?}");
}

/// A whole directory that is not there: the same words as everywhere, for a person.
fn a_directory_that_is_not_there_is_said_in_words((target, _, texts): Case) {
    let lab = with(target);
    let dir = texts.split('/').next().unwrap();
    aside(&lab, dir);
    keeps(&lab, HOUSE_ONLY, "\"crane\", \"press\"");
    let e = refused(decide(&lab, &format!("{target}:mcp:kite"), "accept"));
    assert_eq!(e["code"], "blocked", "{e:#}");
    let message = e["message"].as_str().unwrap();
    assert_eq!(
        message,
        "现在判断不了这次改动会带来什么，所以先停着，什么都没改"
    );
    let reason = e["details"]["reason"].as_str().unwrap();
    assert!(reason.contains("这个目录现在不在"), "{e:#}");
}

/// What was accepted first can only be taken back once the later one is.
fn an_earlier_apply_says_what_is_to_be_taken_back_first((target, _, _): Case) {
    let lab = with(target);
    let loud = server("npx", "\"paper-kite\", \"--loud\"");
    lab.landed(&[("mcp/kite.toml", loud.as_bytes(), false)]);
    round(&lab);
    done(decide(&lab, &format!("{target}:mcp:kite"), "accept"));
    let first = last(&lab);
    keeps(&lab, HOUSE_ONLY, "\"crane\", \"press\"");
    done(decide(&lab, &format!("{target}:mcp:kite"), "accept"));
    let later = last(&lab);
    let e = refused(lab.confirmed("sync.undo_apply", first.clone()));
    assert_eq!(e["code"], "blocked", "{e:#}");
    assert_eq!(
        e["message"], "这一条在那次写入以后又变过，先撤回后来的那一次，再来撤回这一次",
        "{e:#}"
    );
    // As it was said.
    done(lab.confirmed("sync.undo_apply", later));
    assert!(has(&lab, target, "--loud"));
    done(lab.confirmed("sync.undo_apply", first));
    assert!(has(&lab, target, "paper-kite") && !has(&lab, target, "--loud"));
}
