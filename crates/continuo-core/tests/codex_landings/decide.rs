//! Codex landings read one skill directory and one `AGENTS.md` (§12.17): accepting what one of
//! them waits for there accepts it for the others that wait for the same, or is refused.
use super::{
    install::{folded, install, is_link},
    *,
};
use std::{collections::BTreeMap, os::unix::fs::PermissionsExt};

const CODEX: [&str; 3] = ["codex", "codex/personal", "codex/work"];
pub(super) const LEDGER: &str = ".config/continuo/effective.json";

pub(super) fn fold(target: &str) -> String {
    format!("{target}:skill:fold")
}

/// `item` → `with` of everything that waits.
pub(super) fn waiting(lab: &Lab) -> BTreeMap<String, Vec<String>> {
    let held = lab.ok("sync.held", json!({}))["held"].clone();
    let held = held.as_array().unwrap().iter();
    held.map(|h| {
        let with = h["with"].as_array().unwrap().iter();
        (
            h["item"].as_str().unwrap().to_owned(),
            with.map(|i| i.as_str().unwrap().to_owned()).collect(),
        )
    })
    .collect()
}

pub(super) fn round(lab: &Lab) {
    let round = lab.ok("sync.run", json!({}));
    assert!(round["apply"]["error"].is_null(), "{round:#}");
}

pub(super) type Decided = (Result<Value, Error>, Vec<ConfirmationRequest>);

pub(super) fn decide(lab: &Lab, item: &str, decision: &str) -> Decided {
    lab.confirmed("sync.decide", json!({"item": item, "decision": decision}))
}

/// All seven landings installed the skill as a link; the three of Codex now want a copy.
fn turned() -> (Lab, PathBuf) {
    let (lab, edge) = folded();
    for target in LANDINGS {
        apply(&lab, target);
    }
    install(&lab, &CODEX.map(|id| (id, "copy")));
    round(&lab);
    assert!(is_link(&edge));
    (lab, edge)
}

/// The links of the skill directory and what this machine has on record.
fn kept(lab: &Lab, edge: &Path) -> (Option<PathBuf>, String) {
    (fs::read_link(edge).ok(), text(lab, LEDGER))
}

#[test]
fn accepting_another_way_to_install_goes_for_every_landing_there() {
    let (lab, edge) = turned();
    let linked = kept(&lab, &edge).0;
    // One of them also waits for something that is only its own: a plain text, which waits
    // because the layout of that landing changed. Other landings have it at once.
    let desk = note("Desk", "Use the red swatches.\n");
    lab.reviewed(&[("notes/desk.md", desk.as_bytes(), false)]);
    round(&lab);
    let own = "codex/work:always:desk";
    let list = waiting(&lab);
    for id in CODEX {
        let others = CODEX.iter().filter(|o| **o != id);
        let mut others: Vec<String> = others.map(|o| fold(o)).collect();
        // The layout of a landing changes as a whole when that landing is the one chosen.
        if id == "codex/work" {
            others.push(own.into());
        }
        assert_eq!(list[&fold(id)], others, "{list:?}");
    }
    assert_eq!(list[own], CODEX.map(fold), "{list:?}");
    let profile = text(&lab, ".codex/work.config.toml");
    assert!(profile.contains("blue swatches"), "{profile}");
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("red swatches"));

    let (done, shown) = decide(&lab, &fold("codex/personal"), "accept");
    let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown.len(), 1);
    let summary = shown[0].summary.join("\n");
    assert!(
        summary.contains("一起接受：codex、codex/personal、codex/work"),
        "{summary}"
    );
    for id in CODEX {
        assert!(
            summary.contains(&format!("更新落点 {id} 的技能「fold」")),
            "{summary}"
        );
    }
    assert_eq!(done["with"], json!([fold("codex"), fold("codex/work")]));
    assert!(!is_link(&edge));
    assert_eq!(fs::read_to_string(edge.join("SKILL.md")).unwrap(), FOLD);

    // Only that: the text goes on waiting for a decision, also after other rounds.
    let alone = |after: &str| {
        for _ in 0..2 {
            let list = waiting(&lab);
            assert_eq!(list.keys().collect::<Vec<_>>(), [own], "{after}: {list:?}");
            assert_eq!(text(&lab, ".codex/work.config.toml"), profile, "{after}");
            round(&lab);
        }
    };
    alone("accepted");
    assert!(!is_link(&edge));
    for target in ["codex", "codex/personal"] {
        let again = lab.ok("local.apply", json!({"target": target}));
        assert_eq!(again["writes"], 0, "{target}: {again}");
    }

    // Taking it back is one step too, and accepting it again afterwards.
    let undo = json!({"record": done["record"]});
    super::done(lab.confirmed("sync.undo_apply", undo));
    assert_eq!(kept(&lab, &edge).0, linked);
    alone("taken back");
    assert!(is_link(&edge));
    for id in CODEX {
        super::done(lab.confirmed("sync.unpin", json!({"item": fold(id)})));
    }
    round(&lab);
    super::done(decide(&lab, &fold("codex"), "accept"));
    assert!(!is_link(&edge));
    lab.sentinel_intact();
}

/// What refused `item`, with nothing changed: the landings that keep something else there.
fn stopped(lab: &Lab, edge: &Path, item: &str) -> Vec<(String, String, Value)> {
    let before = (kept(lab, edge), waiting(lab));
    let (e, shown) = decide(lab, item, "accept");
    let e = e.unwrap_err();
    assert!(shown.is_empty(), "{shown:?}");
    assert_eq!(e.code, "blocked", "{e}");
    assert_eq!((kept(lab, edge), waiting(lab)), before);
    let details = e.details.unwrap();
    let path = details["conflicts"][0]["path"].as_str().unwrap();
    assert!(path.ends_with(".agents/skills/fold"), "{details}");
    assert!(details["next"].is_string(), "{details}");
    let others = details["others"].as_array().unwrap().iter();
    let part = |v: &Value| v.as_str().unwrap().to_owned();
    others
        .map(|o| {
            assert_eq!(o["item"], fold(o["target"].as_str().unwrap()));
            (part(&o["target"]), part(&o["state"]), o["wants"].clone())
        })
        .collect()
}

#[test]
fn a_landing_that_keeps_something_else_there_stops_it() {
    let (lab, edge) = folded();
    for target in LANDINGS {
        apply(&lab, target);
    }
    // One of the three goes on wanting the link.
    install(&lab, &[("codex", "copy"), ("codex/work", "copy")]);
    round(&lab);
    let list = waiting(&lab);
    assert_eq!(list[&fold("codex")], [fold("codex/work")]);
    assert_eq!(list[&fold("codex/work")], [fold("codex")]);
    let link = json!({"install": "symlink", "same_content": true});
    let personal = |state: &str| ("codex/personal".to_owned(), state.to_owned(), link.clone());
    assert_eq!(
        stopped(&lab, &edge, &fold("codex")),
        [personal("unchanged")]
    );

    // New text for all three: it waits as well, for the link.
    let newer = FOLD.replace("Fold once.", "Fold twice.");
    lab.reviewed(&[("skills/fold/SKILL.md", newer.as_bytes(), false)]);
    round(&lab);
    let list = waiting(&lab);
    assert_eq!(list[&fold("codex")], [fold("codex/work")]);
    assert_eq!(list[&fold("codex/personal")], [""; 0]);
    assert_eq!(stopped(&lab, &edge, &fold("codex")), [personal("waiting")]);
    assert_eq!(stopped(&lab, &edge, &fold("codex/personal")).len(), 2);

    // It wants the copy too, and the person refuses that for it alone.
    install(&lab, &CODEX.map(|id| (id, "copy")));
    round(&lab);
    assert_eq!(waiting(&lab)[&fold("codex")].len(), 2);
    for decision in ["defer", "revoke"] {
        let (done, shown) = decide(&lab, &fold("codex/personal"), decision);
        done.unwrap();
        let summary = shown[0].summary.join("\n");
        assert!(summary.contains("codex/personal"), "{summary}");
        assert!(!summary.contains("codex/work"), "{summary}");
    }
    let list = waiting(&lab);
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!(list[&fold("codex")], [fold("codex/work")]);
    let older = json!({"install": "symlink", "same_content": false});
    let personal = ("codex/personal".to_owned(), "kept".to_owned(), older);
    assert_eq!(stopped(&lab, &edge, &fold("codex")), [personal]);
    done(lab.confirmed("sync.unpin", json!({"item": fold("codex/personal")})));
    round(&lab);
    done(decide(&lab, &fold("codex/work"), "accept"));
    assert!(!is_link(&edge));

    // Two of them wait for the skill to go, the third for the link again: they go first.
    let own = b"title = \"Work\"\nalways = [\"desk\"]\nskills = [\"fold\"]\n";
    let common = b"title = \"Shared\"\nalways = [\"house\"]\n";
    lab.reviewed(&[
        ("sets/common.toml", common, false),
        ("sets/work.toml", own, false),
    ]);
    install(&lab, &[("codex", "copy"), ("codex/personal", "copy")]);
    round(&lab);
    let gone = |t: &str| (t.to_owned(), "waiting".to_owned(), json!({"removed": true}));
    assert_eq!(
        stopped(&lab, &edge, &fold("codex/work")),
        [gone("codex"), gone("codex/personal")]
    );
    for target in ["codex", "codex/personal"] {
        let left = done(decide(&lab, &fold(target), "accept"));
        assert_eq!(left["with"], json!([]), "{left}");
        assert!(!is_link(&edge));
    }
    done(decide(&lab, &fold("codex/work"), "accept"));
    assert!(is_link(&edge));
    lab.sentinel_intact();
}

/// Approves, after something else happened on this machine.
pub(super) struct Meanwhile {
    pub home: PathBuf,
    pub then: fn(&Lab),
}

impl LocalConfirmer for Meanwhile {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        (self.then)(&Lab {
            _tmp: TempDir::new().unwrap(),
            home: self.home.clone(),
            service: Service::new(env),
        });
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

#[test]
fn a_change_to_any_of_them_while_the_person_reads_refuses_all() {
    let (lab, edge) = turned();
    let once = |then: fn(&Lab), version: bool| {
        let held = lab.ok("sync.held", json!({}))["held"].clone();
        let mut held = held.as_array().unwrap().iter();
        let row = held.find(|h| h["item"] == fold("codex")).unwrap();
        let mut params = json!({"item": row["item"], "decision": "accept"});
        if version {
            params["version"] = row["version"].clone();
        }
        let home = lab.home.clone();
        let asked = Meanwhile { home, then };
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(asked));
        let e = lab.service.call(&caller, "sync.decide", params);
        assert!(is_link(&edge));
        let ledger: Value = serde_json::from_str(&text(&lab, LEDGER)).unwrap();
        for id in CODEX {
            let skill = &ledger["landings"][id]["target"]["skills"][0];
            assert_eq!(skill["install"], "symlink", "{id}: {skill}");
        }
        e.unwrap_err()
    };
    // Another version arrives for all of them.
    let newer = |lab: &Lab| {
        let text = FOLD.replace("Fold once.", "Fold twice.");
        lab.reviewed(&[("skills/fold/SKILL.md", text.as_bytes(), false)]);
        round(lab);
    };
    assert_eq!(once(newer, false).code, "confirmation_stale");
    // One of the others wants the link again, or is refused by the person: it is out, and what
    // was confirmed for three does not go through for two.
    let back = |lab: &Lab| {
        install(lab, &[("codex", "copy"), ("codex/work", "copy")]);
        round(lab);
    };
    let e = once(back, true);
    assert_eq!(e.code, "plan_changed", "{e}");
    install(&lab, &CODEX.map(|id| (id, "copy")));
    round(&lab);
    let refused = |lab: &Lab| {
        decide(lab, &fold("codex/personal"), "revoke").0.unwrap();
    };
    let e = once(refused, false);
    assert_eq!(e.code, "blocked", "{e}");
    assert_eq!(e.details.unwrap()["others"][0]["state"], "kept");
    assert_eq!(waiting(&lab).len(), 2);
}

#[test]
fn a_write_that_fails_leaves_all_of_them_waiting() {
    let (lab, edge) = turned();
    let before = kept(&lab, &edge);
    let dir = edge.parent().unwrap();
    let mode = |mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let (e, _) = decide(&lab, &fold("codex"), "accept");
    let e = e.unwrap_err();
    mode(0o700);
    assert_eq!(e.code, "blocked", "{e} {:?}", e.details);
    let details = e.details.unwrap();
    assert_eq!(details["path"], "~/.agents/skills", "{details}");
    assert_eq!(kept(&lab, &edge), before);
    assert_eq!(waiting(&lab).len(), 3);
    done(decide(&lab, &fold("codex"), "accept"));
    assert!(!is_link(&edge));
    assert_eq!(waiting(&lab), BTreeMap::new());
}

/// Not only how a skill is installed: a script that changed and a text with a command wait for
/// a decision too, and the three landings read the same skill and the same `AGENTS.md`.
#[test]
fn a_new_script_and_a_shared_text_go_for_all_that_read_them() {
    let (lab, edge) = folded();
    lab.reviewed(&[("skills/fold/run.sh", b"#!/bin/sh\necho one\n", true)]);
    // One profile is new here: it has nothing there yet.
    for target in LANDINGS.iter().filter(|t| **t != "codex/personal") {
        apply(&lab, target);
    }
    let text = note("House rules", "Write the test first.\n!`date`\n");
    lab.reviewed(&[
        ("skills/fold/run.sh", b"#!/bin/sh\necho two\n", true),
        ("notes/house.md", text.as_bytes(), false),
    ]);
    // The library on this machine still is what was approved.
    lab.ok("sync.run", json!({}));
    let list = waiting(&lab);
    let house = |target: &str| format!("{target}:always:house");
    assert_eq!(list[&house("codex")], [house("codex/work")], "{list:?}");
    assert_eq!(list[&fold("codex")], [fold("codex/work")], "{list:?}");
    assert_eq!(list[&house("claude-desk")], [""; 0], "{list:?}");
    assert!(!list.keys().any(|k| k.starts_with("codex/personal")));

    let agents = || super::text(&lab, ".codex/AGENTS.md");
    assert!(!agents().contains("!`date`"));
    done(decide(&lab, &house("codex/work"), "accept"));
    assert!(agents().contains("!`date`"));
    let script = || fs::read_to_string(edge.join("run.sh")).unwrap();
    assert_eq!(script(), "#!/bin/sh\necho one\n");
    let list = waiting(&lab);
    assert!(!list.contains_key(&house("codex")), "{list:?}");
    assert!(list.contains_key(&house("claude-desk")), "{list:?}");
    assert_eq!(list[&fold("codex")], [fold("codex/work")], "{list:?}");

    // The first apply of the new one would hand the script to the other two undecided. It waits
    // for them, also when one of them kept its old version.
    let personal = json!({"target": "codex/personal"});
    for reader in ["codex", "codex/work"] {
        let e = lab.fail("local.apply", personal.clone(), "blocked");
        let items = e.details.unwrap()["items"].to_string();
        assert!(items.contains(&fold(reader)), "{items}");
    }
    done(decide(&lab, &fold("codex"), "revoke"));
    lab.fail("local.apply", personal, "blocked");
    lab.ok("sync.run", json!({}));
    assert_eq!(script(), "#!/bin/sh\necho one\n");
    done(lab.confirmed("sync.unpin", json!({"item": fold("codex")})));
    lab.ok("sync.run", json!({}));
    done(decide(&lab, &fold("codex"), "accept"));
    apply(&lab, "codex/personal");
    lab.ok("sync.run", json!({}));
    assert_eq!(script(), "#!/bin/sh\necho two\n");
    let list = waiting(&lab);
    assert!(!list.keys().any(|k| k.starts_with("codex")), "{list:?}");
    lab.sentinel_intact();
}

/// Two Codex installations have an `AGENTS.md` each and one skill directory. Another note is a
/// file in that directory, which both read; a text for their own files is still accepted at one
/// of them alone. A new note that goes into the directory is accepted for both.
#[test]
fn only_what_goes_to_one_place_is_accepted_together() {
    let lab = Lab::new();
    let version = r#"{"name": "@openai/codex", "version": "0.177.4"}"#;
    for (path, text) in [
        (
            ".local/lib/node_modules/@openai/codex/package.json",
            version,
        ),
        (".codex/config.toml", "model = \"paper\"\n"),
        (".codex-b/config.toml", "model = \"card\"\n"),
    ] {
        let path = lab.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    lab.ok(
        "repo.init",
        json!({"repo": "~/library", "device": "paper-desk"}),
    );
    let target = |id: &str, home: &str| {
        format!("\n[[targets]]\nid = \"{id}\"\nagent = \"codex\"\nhome = \"{home}\"\n")
    };
    let layout = ["title = \"Two\"\n".to_owned()]
        .into_iter()
        .chain([target("one", "~/.codex"), target("two", "~/.codex-b")])
        .collect::<String>();
    let set = |always: &str, on_demand: &[&str]| {
        let read = |id: &&str| format!("\n[[on_demand]]\nnote = \"{id}\"\nwhen = \"packing\"\n");
        let read: String = on_demand.iter().map(read).collect();
        format!("title = \"Shared\"\nalways = [{always}]\n{read}")
    };
    let text = |title: &str| note(title, "Extra line.\n\nRead @~/elsewhere.md first.\n");
    let (guide, extra) = (note("Guide", "Pack it flat.\n"), text("Extra"));
    lab.reviewed(&[
        ("notes/guide.md", guide.as_bytes(), false),
        ("sets/common.toml", set("", &["guide"]).as_bytes(), false),
        ("layouts/default.toml", layout.as_bytes(), false),
    ]);
    let preview = lab.ok("layout.preview_switch", json!({"layout": "default"}));
    let select = json!({"layout": "default", "plan": preview["digest"]});
    done(lab.confirmed("layout.select", select));
    for target in ["one", "two"] {
        apply(&lab, target);
    }
    lab.reviewed(&[
        ("notes/extra.md", extra.as_bytes(), false),
        (
            "sets/common.toml",
            set("\"extra\"", &["guide"]).as_bytes(),
            false,
        ),
    ]);
    round(&lab);
    let (one, two) = ("one:always:extra", "two:always:extra");
    let list = waiting(&lab);
    assert_eq!((&list[one], &list[two]), (&vec![], &vec![]), "{list:?}");
    let (accepted, shown) = decide(&lab, one, "accept");
    accepted.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let summary = shown[0].summary.join("\n");
    assert!(!summary.contains("一起接受"), "{summary}");
    let has = |home: &str| {
        let text = fs::read_to_string(lab.home.join(home).join("AGENTS.md"));
        text.is_ok_and(|text| text.contains("Extra line."))
    };
    assert_eq!((has(".codex"), has(".codex-b")), (true, false));
    assert_eq!(waiting(&lab).keys().collect::<Vec<_>>(), [two]);
    done(decide(&lab, two, "accept"));
    assert!(has(".codex-b"));

    let more = text("More");
    lab.reviewed(&[
        ("notes/more.md", more.as_bytes(), false),
        (
            "sets/common.toml",
            set("\"extra\"", &["guide", "more"]).as_bytes(),
            false,
        ),
    ]);
    round(&lab);
    let list = waiting(&lab);
    assert_eq!(list["one:on_demand:more"], ["two:on_demand:more"]);
    done(decide(&lab, "one:on_demand:more", "accept"));
    assert_eq!(waiting(&lab).len(), 0);
    lab.sentinel_intact();
}
