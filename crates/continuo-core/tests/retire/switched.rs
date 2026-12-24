//! A landing that stays when the person follows another layout is the same landing: the switch
//! was confirmed, and what arrives afterwards is judged by what it does.
use super::*;
use continuo_core::v2::{contract::Changeset, effective::Ledger, writer::Writer};

const TWO_LAMPS: &str = "# Desk\n\nTwo lamps.\n";

/// The three landings of `default`; `more` belongs to the first one.
fn all_three(more: &str) -> String {
    [
        &target("claude-code", "claude-code", ".claude"),
        more,
        &target("codex", "codex", ".codex"),
        &target("hermes", "hermes", ".hermes"),
        "install = \"copy\"\n",
    ]
    .concat()
}

/// Where the three agents read the note on demand.
fn desks(lab: &Lab) -> [String; 3] {
    ROOTS.map(|root| {
        fs::read_to_string(lab.home.join(root).join("desk/SKILL.md")).unwrap_or_default()
    })
}

/// `target:slot:ID` of what waits, with why.
fn reasons(lab: &Lab) -> BTreeMap<String, String> {
    let held = lab.ok("sync.held", json!({}))["held"].clone();
    let rows = held.as_array().unwrap().iter();
    rows.map(|h| (h["item"].as_str().unwrap().into(), h["reasons"].to_string()))
        .collect()
}

#[test]
fn what_stays_in_another_layout_is_not_asked_about_again() {
    let lab = furnished();
    layouts(&lab, "travel", &all_three(""));
    round(&lab);
    switch(&lab, "travel");
    let quiet = round(&lab);
    assert_eq!(quiet["apply"]["applied"], json!([]), "{quiet}");

    lab.reviewed_files(&[("notes/desk.md", TWO_LAMPS.as_bytes(), false)]);
    round(&lab);
    assert_eq!(held(&lab), [""; 0]);
    for text in desks(&lab) {
        assert!(text.contains("Two lamps."), "{text}");
    }
    lab.reviewed_files(&[("skills/fold/scripts/run.sh", b"#!/bin/sh\necho two\n", true)]);
    round(&lab);
    // The script, and the connection that starts it.
    let waits = reasons(&lab);
    let asked: BTreeSet<_> = AGENTS
        .iter()
        .flat_map(|agent| ["mcp:crane", "skill:fold"].map(|what| format!("{agent}:{what}")))
        .collect();
    assert!(waits.keys().eq(&asked), "{waits:?}");
    assert!(
        waits.values().all(|why| !why.contains("layout")),
        "{waits:?}"
    );
    lab.sentinel_intact();
}

/// Before, the landings on record kept the name of the layout they were first written for, and
/// everything of them was asked about once more.
#[test]
fn a_record_that_names_the_layout_before_is_of_the_same_landing() {
    let lab = furnished();
    layouts(&lab, "travel", &all_three(""));
    round(&lab);
    switch(&lab, "travel");
    {
        let env = lab.service.env();
        let lock = env.lock().unwrap();
        let writer = Writer::new(env.paths());
        let mut loaded = Ledger::load(env.paths(), &writer).unwrap();
        for agent in AGENTS {
            let landing = loaded.ledger.landings.get_mut(agent).unwrap();
            landing.target.layout = "default".into();
        }
        let change = loaded.ledger.change(env.paths(), &loaded.node).unwrap();
        let changes = Changeset {
            changes: vec![change],
            reverts: None,
            links: Vec::new(),
        };
        writer.apply(&lock, &changes).unwrap();
    }
    let before = files(&natives(&lab));
    let quiet = round(&lab);
    assert_eq!(quiet["apply"]["applied"], json!([]), "{quiet}");
    for list in ["held", "not_started", "given_back"] {
        let named = quiet["apply"][list].as_array();
        assert!(named.is_none_or(Vec::is_empty), "{list}: {quiet}");
    }
    same(&files(&natives(&lab)), &before);

    lab.reviewed_files(&[("notes/desk.md", TWO_LAMPS.as_bytes(), false)]);
    round(&lab);
    assert_eq!(held(&lab), [""; 0]);
    for text in desks(&lab) {
        assert!(text.contains("Two lamps."), "{text}");
    }
    lab.sentinel_intact();
}

/// Another persona is another landing at the same place: what it brings is asked about, and the
/// two that stay as they are go on.
#[test]
fn what_the_other_layout_brings_is_still_asked_about() {
    let lab = furnished();
    lab.reviewed_files(&[
        ("notes/trip.md", b"# Trip\n\nPack light.\n", false),
        (
            "sets/trip.toml",
            b"title = \"Trip\"\nalways = [\"trip\"]\n",
            false,
        ),
    ]);
    layouts(&lab, "travel", &all_three("set = \"trip\"\n"));
    round(&lab);
    switch(&lab, "travel");
    round(&lab);
    let waits = reasons(&lab);
    assert!(waits.keys().eq(["claude-code:always:trip"]), "{waits:?}");
    assert!(waits["claude-code:always:trip"].contains("layout"));
    assert!(!lab.claude_md().contains("Pack light."));

    lab.reviewed_files(&[("notes/desk.md", TWO_LAMPS.as_bytes(), false)]);
    round(&lab);
    let [_, codex, hermes] = desks(&lab);
    assert!(codex.contains("Two lamps.") && hermes.contains("Two lamps."));
    accept_all(&lab);
    assert!(lab.claude_md().contains("Pack light."));
    assert!(desks(&lab)[0].contains("Two lamps."));
    lab.sentinel_intact();
}

/// Following another layout starts nothing: what nobody applied stays unwritten, also when text
/// arrives that a sync applies by itself elsewhere.
#[test]
fn a_landing_nobody_started_is_not_started_by_another_layout() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.reviewed_files(&[("notes/desk.md", DESK.as_bytes(), false)]);
    uses(
        &lab,
        "\n[[on_demand]]\nnote = \"desk\"\nwhen = \"tidying up\"\n",
    );
    layouts(&lab, "travel", &all_three(""));
    apply(&lab, "codex");
    switch(&lab, "travel");
    let before = desks(&lab);
    assert_eq!((before[0].as_str(), before[2].as_str()), ("", ""));
    lab.reviewed_files(&[("notes/desk.md", TWO_LAMPS.as_bytes(), false)]);
    let out = round(&lab);
    assert_eq!(
        out["apply"]["not_started"],
        json!(["claude-code", "hermes"]),
        "{out}"
    );
    let after = desks(&lab);
    assert!(after[1].contains("Two lamps."), "{}", after[1]);
    assert_eq!((after[0].as_str(), after[2].as_str()), ("", ""));
    lab.sentinel_intact();
}
