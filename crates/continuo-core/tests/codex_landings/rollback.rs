//! Rolling back one of several landings that read the same file (§12.16): the others keep what
//! they read, whether they came later or approved a newer text since.
use super::{
    install::{folded, install, is_link},
    *,
};

const AGENTS: &str = ".codex/AGENTS.md";

/// The state of `AGENTS.md` as `target` reads it; `None` when it does not.
fn state(lab: &Lab, target: &str) -> Option<String> {
    let status = lab.ok("local.status", json!({}));
    let targets = status["targets"].as_array().unwrap();
    let row = targets.iter().find(|t| t["target"] == target)?;
    let regions = row["regions"].as_array().unwrap();
    regions
        .iter()
        .find(|r| r["region"]["path"].as_str().unwrap().ends_with(AGENTS))
        .map(|r| r["status"].as_str().unwrap().to_owned())
}

fn reads(lab: &Lab) -> Vec<&'static str> {
    let codex = ["codex", "codex/work", "codex/personal"];
    let reads = |t: &&str| match state(lab, t).as_deref() {
        None => false,
        Some("clean" | "update") => true,
        other => panic!("{t}: {other:?}"),
    };
    codex.into_iter().filter(reads).collect()
}

fn listed(lab: &Lab) -> Vec<String> {
    let rows = lab.ok("local.receipts", json!({}));
    let rows = rows["receipts"].as_array().unwrap();
    let id = |r: &Value| r["id"].as_str().unwrap().to_owned();
    rows.iter().map(id).collect()
}

/// Previews and runs the rollback of the receipt of `done`.
fn back(lab: &Lab, applied: &Value) -> Value {
    let receipt = &applied["receipt"];
    let preview = lab.ok("local.rollback_preview", json!({ "receipt": receipt }));
    let rolled = done(lab.confirmed(
        "local.rollback",
        json!({"receipt": receipt, "plan": preview["binding"]}),
    ));
    assert_eq!(&rolled["reverted"], receipt);
    preview
}

fn changed(preview: &Value) -> Vec<(&str, &str)> {
    let files = preview["files"].as_array().unwrap();
    files
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["change"].as_str().unwrap()))
        .filter(|(_, change)| *change != "unchanged")
        .map(|(path, change)| (path.split_once(".codex/").unwrap().1, change))
        .collect()
}

fn house_rules(lab: &Lab, text: &str) {
    lab.reviewed(&[(
        "notes/house.md",
        note("House rules", text).as_bytes(),
        false,
    )]);
}

#[test]
fn what_a_later_landing_reads_stays() {
    let lab = house();
    let first = apply(&lab, "codex");
    let shared = text(&lab, AGENTS);
    let config = text(&lab, ".codex/work.config.toml");
    let second = apply(&lab, "codex/work");
    assert_eq!(reads(&lab), ["codex", "codex/work"]);

    let preview = back(&lab, &first);
    assert_eq!(changed(&preview), []);
    assert_eq!(preview["effects"], json!([]));
    let kept = preview["kept"].as_array().unwrap();
    assert_eq!(kept.len(), 1, "{preview:#}");
    assert!(kept[0]["path"].as_str().unwrap().ends_with(AGENTS));
    assert_eq!(kept[0]["targets"], json!(["codex/work"]));
    assert_eq!(text(&lab, AGENTS), shared);
    assert_eq!(reads(&lab), ["codex/work"]);
    // The profile is still what this machine approved: nothing to write.
    let again = lab.ok("local.apply", json!({"target": "codex/work"}));
    assert_eq!(again["writes"], 0, "{again}");

    // The last reader takes the text along.
    let preview = back(&lab, &second);
    let mut files = changed(&preview);
    files.sort();
    assert_eq!(
        files,
        [("AGENTS.md", "modify"), ("work.config.toml", "modify")]
    );
    assert_eq!(preview["effects"][0]["kind"], "deletion", "{preview:#}");
    assert_eq!(text(&lab, AGENTS), "");
    assert_eq!(text(&lab, ".codex/work.config.toml"), config);
    assert_eq!(reads(&lab), Vec::<&str>::new());
    apply(&lab, "codex/work");
    assert_eq!(text(&lab, AGENTS), shared);
}

/// The apply of the profile wrote no byte of the shared file, only who reads it.
#[test]
fn a_receipt_that_only_added_a_reader_takes_only_that_reader_back() {
    let lab = house();
    apply(&lab, "codex");
    let work = apply(&lab, "codex/work");
    apply(&lab, "codex/personal");
    assert_eq!(
        changed(&back(&lab, &work)),
        [("work.config.toml", "modify")]
    );
    assert_eq!(reads(&lab), ["codex", "codex/personal"]);

    // The text moved on since: what is recorded is the text that is there.
    let work = apply(&lab, "codex/work");
    house_rules(&lab, "Sweep first.\n");
    apply(&lab, "codex");
    let shared = text(&lab, AGENTS);
    assert!(shared.contains("Sweep first."));
    back(&lab, &work);
    assert_eq!(reads(&lab), ["codex", "codex/personal"]);
    assert_eq!(text(&lab, AGENTS), shared);
}

/// Two landings read the file in both versions. It has one text, so the older one comes back
/// only while nobody else approved the newer.
#[test]
fn a_newer_text_another_landing_approved_is_not_taken_back() {
    let lab = house();
    for target in ["codex", "codex/work"] {
        apply(&lab, target);
    }
    let old = text(&lab, AGENTS);
    house_rules(&lab, "Sweep first.\n");
    let newer = apply(&lab, "codex");
    assert_ne!(text(&lab, AGENTS), old);
    // The profile still stands at the older text.
    back(&lab, &newer);
    assert_eq!(text(&lab, AGENTS), old);
    assert_eq!(reads(&lab), ["codex", "codex/work"]);

    let newer = apply(&lab, "codex");
    let work = apply(&lab, "codex/work");
    let new = text(&lab, AGENTS);
    let receipt = newer["receipt"].as_str().unwrap().to_owned();
    assert!(!listed(&lab).contains(&receipt));
    for method in ["local.rollback_preview", "local.rollback"] {
        let e = lab.fail(method, json!({ "receipt": receipt }), "blocked");
        let details = e.details.unwrap();
        assert_eq!(details["targets"], json!(["codex/work"]));
        let paths = details["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].as_str().unwrap().ends_with(AGENTS));
    }
    assert_eq!(text(&lab, AGENTS), new);
    // Newest first, it works.
    back(&lab, &work);
    assert!(listed(&lab).contains(&receipt));
    back(&lab, &newer);
    assert_eq!(text(&lab, AGENTS), old);

    // A landing that joined at the newer text, over an older one: also refused.
    let lab = house();
    apply(&lab, "codex");
    house_rules(&lab, "Sweep first.\n");
    let newer = apply(&lab, "codex");
    apply(&lab, "codex/personal");
    let e = lab.fail(
        "local.rollback",
        json!({ "receipt": newer["receipt"] }),
        "blocked",
    );
    assert_eq!(e.details.unwrap()["targets"], json!(["codex/personal"]));
}

/// A linked skill and the key of a connection in the shared directory, one node or key each.
#[test]
fn shared_skills_and_connections_stay_with_their_readers() {
    let lab = house();
    lab.reviewed(&[
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        (
            "mcp/crane.toml",
            b"transport = \"stdio\"\ncommand = \"paper-crane\"\n",
            false,
        ),
        (
            "sets/common.toml",
            b"title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\"]\nmcp = [\"crane\"]\n",
            false,
        ),
    ]);
    let config = text(&lab, ".codex/config.toml");
    let first = apply(&lab, "codex");
    let link = lab.home.join(".agents/skills/fold");
    let target = fs::read_link(&link).unwrap();
    let with = text(&lab, ".codex/config.toml");
    assert!(with.contains("paper-crane"));
    let second = apply(&lab, "codex/work");

    let preview = back(&lab, &first);
    let shown: Vec<String> = preview["kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            assert_eq!(k["targets"], json!(["codex/work"]));
            let path = k["path"].as_str().unwrap();
            path.rsplit_once('/').unwrap().1.to_owned()
        })
        .collect();
    assert_eq!(shown.len(), 3, "{shown:?}");
    for name in ["AGENTS.md", "config.toml", "fold"] {
        assert!(shown.contains(&name.to_owned()), "{shown:?}");
    }
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(text(&lab, ".codex/config.toml"), with);
    let again = lab.ok("local.apply", json!({"target": "codex/work"}));
    assert_eq!(again["writes"], 0, "{again}");

    let preview = back(&lab, &second);
    let gone: Vec<&Value> = preview["effects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "deletion")
        .collect();
    assert_eq!(gone.len(), 3, "{preview:#}");
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(text(&lab, ".codex/config.toml"), config);
    apply(&lab, "codex");
    assert_eq!(fs::read_link(&link).unwrap(), target);
}

/// The last reader of a copied skill goes back, and a file of the person is in its folder: the
/// skill stays as a whole, and both the preview and the question say so.
#[test]
fn a_skill_with_something_of_the_person_in_it_stays_and_is_named() {
    let (lab, edge) = super::install::folded();
    super::install::install(&lab, &["codex", "codex/work"].map(|id| (id, "copy")));
    let first = apply(&lab, "codex");
    let second = apply(&lab, "codex/work");
    back(&lab, &first);
    fs::write(edge.join("mine.txt"), "Scissors in the drawer.\n").unwrap();

    let receipt = json!({ "receipt": second["receipt"] });
    let preview = lab.ok("local.rollback_preview", receipt.clone());
    let kept = preview["kept_packages"].as_array().unwrap();
    assert_eq!(kept.len(), 1, "{preview:#}");
    assert_eq!(kept[0]["entry"], "fold");
    assert_eq!(kept[0]["targets"], json!(["codex/work"]));
    let files = kept[0]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{preview:#}");
    assert_eq!(files[0]["reason"], "foreign");
    let gone = |p: &Value| p["effects"].to_string().contains("skills/fold");
    assert!(!gone(&preview), "{preview:#}");

    let (rolled, shown) = lab.confirmed("local.rollback", receipt);
    rolled.unwrap();
    let told = |line: &String| line.contains("skills/fold 整个留下") && line.contains("mine.txt");
    assert!(shown[0].summary.iter().any(told), "{:?}", shown[0].summary);
    assert_eq!(fs::read_to_string(edge.join("SKILL.md")).unwrap(), FOLD);
    assert!(!text(&lab, AGENTS).contains(HOUSE));
}

/// A hand edit that `restore` replaced comes back with that receipt, but not under a landing
/// that took over the library's text since.
#[test]
fn a_replaced_hand_edit_does_not_come_back_under_another_landing() {
    let lab = house();
    apply(&lab, "codex");
    let path = lab.home.canonicalize().unwrap().join(AGENTS);
    let ours = text(&lab, AGENTS);
    let edited = ours.replace("Write the test first.", "Write it down.");
    let restore = || {
        fs::write(&path, &edited).unwrap();
        let status = lab.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap();
        let row = rows.iter().find(|r| r["target"] == "codex").unwrap();
        let regions = &row["regions"];
        let region = regions.as_array().unwrap().iter().find(|r| {
            let at = r["region"]["path"].as_str().unwrap();
            at.ends_with(AGENTS)
        });
        let locator = region.unwrap()["region"]["locator"].clone();
        let params =
            json!({"target": "codex", "path": path, "locator": locator, "action": "restore"});
        let done = done(lab.confirmed("local.reclaim", params));
        assert_eq!(text(&lab, AGENTS), ours);
        done
    };
    back(&lab, &restore());
    assert_eq!(text(&lab, AGENTS), edited);
    let restored = restore();
    apply(&lab, "codex/work");
    let e = lab.fail(
        "local.rollback",
        json!({ "receipt": restored["receipt"] }),
        "blocked",
    );
    assert_eq!(e.details.unwrap()["targets"], json!(["codex/work"]));
    assert_eq!(text(&lab, AGENTS), ours);
}

/// Three landings change from a link to a copy, or back, one after the other. The first write
/// alone would need both in one place, and the preview says so and whose way it is.
#[test]
fn a_change_of_install_others_followed_is_not_taken_back_alone() {
    const TRIO: [&str; 3] = ["codex", "codex/work", "codex/personal"];
    for (old, new) in [("symlink", "copy"), ("copy", "symlink")] {
        let (lab, edge) = folded();
        install(&lab, &TRIO.map(|t| (t, old)));
        TRIO.map(|t| apply(&lab, t));
        install(&lab, &TRIO.map(|t| (t, new)));
        let [first, second, third] = TRIO.map(|t| apply(&lab, t));
        let linked = is_link(&edge);
        assert_eq!(linked, new == "symlink");
        let ledger = text(&lab, ".config/continuo/effective.json");

        let params = json!({ "receipt": first["receipt"] });
        let preview = lab.fail("local.rollback_preview", params.clone(), "blocked");
        let (rolled, shown) = lab.confirmed("local.rollback", params);
        assert!(shown.is_empty(), "{shown:?}");
        for error in [preview, rolled.unwrap_err()] {
            assert_eq!(error.code, "blocked", "{error}");
            let details = error.details.unwrap();
            let conflicts = details["conflicts"].as_array().unwrap();
            assert_eq!(conflicts.len(), 1, "{details}");
            assert_eq!(conflicts[0]["kind"], "install_mode");
            assert_eq!(
                conflicts[0]["targets"],
                json!(["codex/personal", "codex/work"])
            );
            let path = conflicts[0]["path"].as_str().unwrap();
            assert!(path.ends_with(".agents/skills/fold"), "{path}");
            let first = details["first"].as_array().unwrap().iter();
            let first: Vec<_> = first.map(|row| &row["receipt"]).collect();
            assert_eq!(first, [&third["receipt"], &second["receipt"]]);
        }
        assert_eq!(is_link(&edge), linked);
        assert_eq!(text(&lab, ".config/continuo/effective.json"), ledger);

        // What it says to do first.
        for applied in [&third, &second, &first] {
            back(&lab, applied);
        }
        assert_eq!(is_link(&edge), old == "symlink");
        assert!(edge.join("SKILL.md").is_file());
    }
}
