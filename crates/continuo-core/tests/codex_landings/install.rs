//! A skill directory three Codex landings read, applied one landing at a time (§12.17): they all
//! install it the same way, or the one that would change it is refused.
use super::*;

const LOCAL: &str = ".config/continuo/local.toml";
const WITH_FOLD: &[u8] = b"title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\"]\n";

/// Every landing has the skill `fold`, which no layout says how to install.
pub(super) fn folded() -> (Lab, PathBuf) {
    let lab = house();
    lab.reviewed(&[
        ("skills/fold/SKILL.md", FOLD.as_bytes(), false),
        ("sets/common.toml", WITH_FOLD, false),
    ]);
    let edge = lab.home.join(".agents/skills/fold");
    (lab, edge)
}

/// This machine's own choice of how some landings install skills.
pub(super) fn install(lab: &Lab, choices: &[(&str, &str)]) {
    let path = lab.home.join(LOCAL);
    let text = fs::read_to_string(&path).unwrap();
    let own = "\n[skills.per_target]\n";
    let kept = text.split_once(own).map_or(&*text, |(kept, _)| kept);
    let mut text = format!("{kept}{own}");
    for (target, way) in choices {
        text += &format!("\"{target}\" = \"{way}\"\n");
    }
    fs::write(&path, text).unwrap();
}

pub(super) fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).unwrap().is_symlink()
}

/// Both operations refuse, name the place and every landing on both sides, and change nothing.
fn refused(lab: &Lab, target: &str, edge: &Path, both: &[&str]) {
    let now = || {
        let receipts = lab.ok("local.receipts", json!({}));
        (
            fs::read_link(edge).ok(),
            text(lab, ".config/continuo/effective.json"),
            receipts,
        )
    };
    let before = now();
    let plan = lab.fail("local.plan", json!({"target": target}), "blocked");
    let (written, shown) = lab.confirmed("local.apply", json!({"target": target}));
    assert!(shown.is_empty(), "{shown:?}");
    for error in [plan, written.unwrap_err()] {
        assert_eq!(error.code, "blocked", "{error}");
        let details = error.details.unwrap();
        let conflicts = details["conflicts"].as_array().unwrap();
        assert_eq!(conflicts.len(), 1, "{details}");
        assert_eq!(conflicts[0]["kind"], "install_mode");
        assert_eq!(conflicts[0]["targets"], json!(both));
        let path = conflicts[0]["path"].as_str().unwrap();
        assert!(path.ends_with(".agents/skills/fold"), "{path}");
    }
    assert_eq!(now(), before);
}

#[test]
fn one_landing_cannot_change_how_the_others_install_a_shared_skill() {
    let (lab, edge) = folded();
    apply(&lab, "codex");
    assert!(is_link(&edge));

    // Only the root is in effect.
    install(&lab, &[("codex/work", "copy")]);
    refused(&lab, "codex/work", &edge, &["codex", "codex/work"]);
    // One that installs it as the root does is not in the way of anything.
    apply(&lab, "codex/personal");
    refused(
        &lab,
        "codex/work",
        &edge,
        &["codex", "codex/personal", "codex/work"],
    );
    let again = lab.ok("local.apply", json!({"target": "codex"}));
    assert_eq!(again["writes"], 0, "{again}");

    // Once all of them say so, the first one changes it and the others have nothing to write.
    let all = ["codex", "codex/work", "codex/personal"];
    install(&lab, &all.map(|id| (id, "copy")));
    apply(&lab, "codex/work");
    assert!(!is_link(&edge));
    // A round in between leaves it alone.
    lab.ok("sync.run", json!({}));
    assert!(!is_link(&edge));
    for target in ["codex", "codex/personal"] {
        apply(&lab, target);
        assert!(!is_link(&edge), "{target}");
    }
    let round = lab.ok("sync.run", json!({}));
    assert!(round["apply"]["error"].is_null(), "{round:#}");
    // And back, the other way round.
    install(&lab, &[("codex/work", "copy"), ("codex/personal", "copy")]);
    let named = ["codex", "codex/personal", "codex/work"];
    refused(&lab, "codex", &edge, &named);
    install(&lab, &[]);
    apply(&lab, "codex");
    assert!(is_link(&edge));
    lab.sentinel_intact();
}

/// Of the landings in effect, one the library no longer gives the skill has no say. A paused one
/// has: its agent still reads what is there.
#[test]
fn only_landings_that_still_use_a_shared_skill_have_a_say() {
    let (lab, edge) = folded();
    for target in ["codex", "codex/work", "codex/personal"] {
        apply(&lab, target);
    }
    lab.reviewed(&[
        (
            "sets/common.toml",
            b"title = \"Shared\"\nalways = [\"house\"]\n",
            false,
        ),
        (
            "sets/work.toml",
            b"title = \"Work\"\nalways = [\"desk\"]\nskills = [\"fold\"]\n",
            false,
        ),
        (
            "sets/personal.toml",
            b"title = \"Personal\"\nalways = [\"trip\"]\nskills = [\"fold\"]\n",
            false,
        ),
    ]);
    install(&lab, &[("codex/work", "copy")]);
    let path = lab.home.join(LOCAL);
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("disabled = [\"codex/personal\"]\n{text}")).unwrap();
    refused(&lab, "codex/work", &edge, &["codex/personal", "codex/work"]);

    install(
        &lab,
        &["codex/work", "codex/personal"].map(|id| (id, "copy")),
    );
    apply(&lab, "codex/work");
    assert!(!is_link(&edge));
    assert!(edge.join("SKILL.md").is_file());
}
