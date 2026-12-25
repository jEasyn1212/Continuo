//! What a refusal or a preview says is what the person can do, and only what changes.
use super::{
    decide::{decide, round, waiting},
    doors::effects,
    install::{folded, install},
    *,
};
use continuo_core::v2::contract::{Effect, EffectKind};

const TARGET: &str = "claude-desk";
const RULES: &str = "claude-desk:always:house";

fn next(details: &Value) -> &str {
    details["next"].as_str().unwrap()
}

/// An entry the person kept at its old version waits for no decision any more: what helps is
/// to let it follow the library again.
#[test]
fn a_change_that_was_kept_out_points_to_following_again() {
    let lab = house();
    apply(&lab, TARGET);
    round(&lab);
    let command = note("House rules", &format!("{HOUSE}!`paper-date`\n"));
    lab.reviewed(&[("notes/house.md", command.as_bytes(), false)]);
    round(&lab);
    assert!(waiting(&lab).contains_key(RULES));
    let plan = || lab.fail("local.plan", json!({"target": TARGET}), "blocked");
    let list = || lab.ok("layout.list", json!({}))["held_back"].clone();
    let follow = ["sync.unpin", "continuo unpin --item"];
    let says = |text: &str| {
        (
            text.contains("sync.decide"),
            follow.iter().any(|w| text.contains(w)),
        )
    };
    assert_eq!(says(next(&plan().details.unwrap())), (true, false));

    done(decide(&lab, RULES, "revoke"));
    assert!(!waiting(&lab).contains_key(RULES));
    assert_eq!(says(next(&plan().details.unwrap())), (false, true));

    // It says so where the library itself is ahead of what this machine reads, too.
    let (_, write) = lab.previewed(
        "write",
        json!({"kind": "note", "id": "desk", "content": note("Desk", "Trim after noon.\n")}),
    );
    lab.ok("library.write", write);
    if !list().is_null() {
        assert_eq!(says(next(&list())), (false, true), "{}", list());
    }

    done(lab.confirmed("sync.unpin", json!({"item": RULES})));
    round(&lab);
    done(decide(&lab, RULES, "accept"));
    lab.ok("local.plan", json!({"target": TARGET}));
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("!`paper-date`"));
}

/// Something Continuo wrote is gone: the refusal names the place, and what it points to is there.
#[test]
fn what_somebody_deleted_is_named_and_can_be_put_back() {
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    apply(&lab, TARGET);
    let skill = lab.home.join(".claude-desk/skills/fold");
    let rules = lab.home.join(".claude-desk/CLAUDE.md");
    for path in [&skill.join("SKILL.md"), &rules] {
        let written = fs::read(path).unwrap();
        fs::remove_file(path).unwrap();
        let e = lab.fail("local.apply", json!({"target": TARGET}), "external_change");
        assert!(e.message.contains(path.to_str().unwrap()), "{e}");
        assert!(next(&e.details.unwrap()).contains("local.reclaim"));
        let status = lab.ok("local.status", json!({}));
        let targets = status["targets"].as_array().unwrap().iter();
        let mut rows = targets.flat_map(|t| t["regions"].as_array().unwrap());
        let gone = rows.find(|r| r["status"] == "deleted").expect("a region");
        let mut params = gone["region"].clone();
        params.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        params["action"] = json!("restore");
        done(lab.confirmed("local.reclaim", params));
        // All of a file of Continuo's own, its part of one that had a heading by hand.
        let back = fs::read(path).unwrap();
        assert!(!back.is_empty() && written.ends_with(&back));
        lab.ok("local.plan", json!({"target": TARGET}));
    }
}

/// Putting back plain words of a text that also has a reference and a command: those are in the
/// file already, so nothing about them is new.
#[test]
fn putting_words_back_names_no_reference_the_file_still_has() {
    let lab = house();
    let body = "Use the blue swatches.\n\n@~/desk-extra.md\n\nToday: !`paper-date`\n";
    lab.reviewed(&[("notes/desk.md", note("Desk", body).as_bytes(), false)]);
    apply(&lab, TARGET);
    let file = lab.home.join(".claude-desk/CLAUDE.md");
    let written = fs::read_to_string(&file).unwrap();
    let back = |by_hand: &str| {
        fs::write(&file, by_hand).unwrap();
        let params = json!({
            "target": TARGET, "path": "~/.claude-desk/CLAUDE.md", "action": "restore",
        });
        let preview = lab.ok("local.reclaim_preview", params.clone());
        done(lab.confirmed("local.reclaim", params));
        assert_eq!(fs::read_to_string(&file).unwrap(), written);
        let kinds = effects(&preview).into_iter().map(|e| (e.kind, e.detail));
        kinds.collect::<Vec<_>>()
    };
    assert_eq!(back(&written.replace("blue", "red")), []);
    for (gone, kind) in [
        ("@~/desk-extra.md", EffectKind::ExternalReference),
        ("!`paper-date`", EffectKind::DynamicCommand),
    ] {
        let said = back(&written.replace(gone, "nothing"));
        let kinds: Vec<EffectKind> = said.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [kind], "{said:?}");
    }
}

/// A skill that holds another one, taken over as it was: giving it back changes nothing, though
/// what comes back is a folder with two `SKILL.md` and what goes is one link.
#[test]
fn a_skill_inside_a_skill_is_no_new_one_when_it_comes_back() {
    let inner = "---\nname: inner\ndescription: In.\nallowed-tools: Read\n---\n\nIn !`x`\n";
    let files = [
        ("SKILL.md", FOLD),
        ("inner/SKILL.md", inner),
        ("inner/notes.md", "Plain words.\n"),
    ];
    for way in ["copy", "symlink"] {
        let (lab, _) = folded();
        install(&lab, &[(TARGET, way)]);
        for (file, text) in files {
            let path = format!("skills/fold/{file}");
            if file != "SKILL.md" {
                lab.reviewed(&[(&path, text.as_bytes(), false)]);
            }
            let own = lab.home.join(".claude-desk").join(path);
            fs::create_dir_all(own.parent().unwrap()).unwrap();
            fs::write(own, text).unwrap();
        }
        let preview = lab.ok("local.takeover_preview", json!({}));
        assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
        let taken = done(lab.confirmed("local.takeover", json!({"plan": preview["plan"]})));
        let batch = json!({"batch": taken["batch_id"]});
        let back = || {
            let preview = lab.ok("local.takeover_revert_preview", batch.clone());
            let of = |e: &Effect| e.detail.clone();
            let all = effects(&preview);
            let content = [EffectKind::DynamicCommand, EffectKind::ToolPermission];
            let all = all.iter().filter(|e| content.contains(&e.kind));
            all.map(of).collect::<Vec<_>>()
        };
        assert_eq!(back(), [""; 0], "{way}");

        // The library's inner skill lost both; they come back by its own name.
        let plain = "---\nname: inner\ndescription: In.\n---\n\nIn\n";
        lab.reviewed(&[("skills/fold/inner/SKILL.md", plain.as_bytes(), false)]);
        round(&lab);
        while let Some(item) = waiting(&lab).into_keys().next() {
            done(decide(&lab, &item, "accept"));
        }
        assert_eq!(back().len(), 2, "{way}: {:?}", back());
    }
}
