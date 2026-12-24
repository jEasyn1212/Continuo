//! The settings at the head of a `SKILL.md` are found however the file is written: line endings,
//! a byte order mark or spaces do not make them ordinary text, for the first install any more
//! than for a round.
use super::{
    install::{folded, install},
    *,
};

const TARGET: &str = "claude-desk";
const FILE: &str = ".claude-desk/skills/fold/SKILL.md";
/// What the library takes for a skill, and what it leaves out of every agent: its first line has to be `---`.
const HEADS: [(&str, &str); 13] = [
    (
        "lf",
        "---\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---\n",
    ),
    (
        "crlf",
        "---\r\nname: fold\r\ndescription: Folds.\r\nallowed-tools: Bash\r\n---\r\n",
    ),
    (
        "mixed",
        "---\r\nname: fold\ndescription: Folds.\r\nallowed-tools: Bash\n---\r\n",
    ),
    (
        "cr inside",
        "---\nname: fold\ndescription: Folds.\rallowed-tools: Bash\n---\n",
    ),
    (
        "line separator",
        "---\nname: fold\ndescription: Folds.\u{2028}allowed-tools: Bash\n---\n",
    ),
    (
        "paragraph separator",
        "---\nname: fold\ndescription: Folds.\u{2029}allowed-tools: Bash\n---\n",
    ),
    (
        "next line",
        "---\nname: fold\ndescription: Folds.\u{85}allowed-tools: Bash\n---\n",
    ),
    (
        "nothing after the separator",
        "---\nname: fold\ndescription: Folds.\u{2028} Unfolds.\n---\n",
    ),
    (
        "tag",
        "---\nname: fold\ndescription: !!python/name:os.system Folds.\n---\n",
    ),
    (
        "bom",
        "\u{feff}---\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---\n",
    ),
    (
        "cr",
        "---\rname: fold\rdescription: Folds.\rallowed-tools: Bash\r---\r",
    ),
    (
        "spaces after",
        "--- \t\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---  \n",
    ),
    (
        "space before",
        " ---\nname: fold\ndescription: Folds.\nallowed-tools: Bash\n---\n",
    ),
];
const TAKEN: usize = 9;

fn skill(lab: &Lab, head: &str, body: &str) {
    let text = format!("{head}\n{body}\n");
    lab.reviewed(&[("skills/fold/SKILL.md", text.as_bytes(), false)]);
}

#[test]
fn a_first_install_asks_about_them() {
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    for (at, (name, head)) in HEADS.into_iter().enumerate() {
        skill(&lab, head, name);
        let params = json!({ "target": TARGET });
        let plan = lab.ok("local.plan", params.clone());
        let mut files = plan["files"].as_array().unwrap().iter();
        let written = files.any(|f| f["path"].as_str().unwrap().ends_with(FILE));
        assert_eq!(written, at < TAKEN, "{name}: {plan:#}");
        if at < TAKEN {
            let effects = plan["effects"].as_array().unwrap();
            let asks = effects.iter().any(|e| e["kind"] == "tool_permission");
            assert!(asks, "{name}: {plan:#}");
        } else {
            let steps = plan["manual_steps"].to_string();
            assert!(steps.contains("「fold」"), "{name}: {steps}");
        }
        let caller = Caller::mcp(Policy::FULL);
        let refused = lab.service.call(&caller, "local.apply", params);
        assert_eq!(refused.unwrap_err().code, "needs_local_confirmation");
    }
    // The last one is refused by the library: the landing is applied without it.
    apply(&lab, TARGET);
    assert!(!lab.home.join(FILE).exists());
}

#[test]
fn a_round_leaves_them_for_the_person() {
    let (lab, _) = folded();
    install(&lab, &[(TARGET, "copy")]);
    apply(&lab, TARGET);
    let was = text(&lab, FILE);
    for (at, (name, head)) in HEADS.into_iter().enumerate() {
        skill(&lab, head, name);
        lab.ok("sync.run", json!({}));
        assert_eq!(text(&lab, FILE), was, "{name}");
        if at < TAKEN {
            let held = lab.ok("sync.held", json!({}))["held"].clone();
            let mut held = held.as_array().unwrap().iter();
            let row = held.find(|h| h["item"] == format!("{TARGET}:skill:fold"));
            let effects = row.unwrap()["effects"].as_array().unwrap();
            let asks = effects.iter().any(|e| e["kind"] == "tool_permission");
            assert!(asks, "{name}: {effects:#?}");
        }
    }
}

/// An on-demand note is announced by when to read it, which some agents always load.
#[test]
fn another_import_in_when_to_read_a_note_waits() {
    let lab = house();
    let said = |when: &str, body: &str| {
        let text = format!("---\ntitle: Folders\ndescription: \"{when}\"\n---\n{body}\n");
        lab.reviewed(&[
            ("notes/folders.md", text.as_bytes(), false),
            (
                "sets/common.toml",
                b"title = \"Shared\"\n[[on_demand]]\nnote = \"folders\"\n",
                false,
            ),
        ]);
    };
    const SHOWN: &str = ".claude-desk/skills/folders/SKILL.md";
    said("Before tidying, see @~/one.md", "Blue.");
    apply(&lab, TARGET);
    let was = text(&lab, SHOWN);
    assert!(was.contains("@~/one.md"), "{was}");
    for (when, body, waits) in [
        ("Before tidying, see @~/two.md", "Blue.", true),
        (
            "Before tidying, see @~/one.md\u{2028}@~/two.md",
            "Blue.",
            true,
        ),
        ("After tidying, see @~/one.md", "Blue.", true),
        ("Before tidying, see @~/one.md", "Green.", false),
    ] {
        said(when, body);
        lab.ok("sync.run", json!({}));
        assert_eq!(text(&lab, SHOWN) == was, waits, "{when}");
    }
}
