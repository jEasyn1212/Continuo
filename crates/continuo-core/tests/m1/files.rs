//! G6: what was written to a landing is taken back by itself, byte for byte, and with the
//! permissions, folders and links that were there.
use crate::{
    lab::Pair,
    mainline::{connect, furnish, import, LANDINGS},
    record::{and_empty, changed, Case},
};
use serde_json::json;

/// Folders for skills that the second machine did not have, by the landing that needs them.
const MADE: [(&str, &[&str]); 5] = [
    ("claude-code-work", &[".claude/skills"]),
    ("claude-code-personal", &[".claude-personal/skills"]),
    ("codex", &[".agents", ".agents/skills"]),
    ("hermes-work", &[".hermes/skills"]),
    ("hermes-personal", &[".hermes/profiles/mambo/skills"]),
];

/// Text, two skills and a connection arrive at a machine that never had any of them. The last
/// landing written is the first to be taken back.
#[test]
fn every_landing_is_taken_back_to_what_was_there() {
    let mut case = Case::new("G6");
    let pair = Pair::new();
    let (a, b) = (&pair.a, &pair.b);
    furnish(&pair);
    connect(&pair);
    import(a, &a.agents());
    b.ok(
        "repo.join",
        json!({"device": "travel", "repo": "~/library", "remote": pair.remote}),
    );
    b.ok("device.setup", json!({"backend": "file"}));
    b.ok("recovery.create", json!({}));
    b.ok("sync.run", json!({}));
    b.settle(&[]);

    let mut written = vec![];
    for target in LANDINGS {
        let before = b.agents();
        let done = b.ok("local.apply", json!({"target": target}));
        case.receipt(&format!("{target}: written"), &done["receipt"]);
        assert_ne!(changed(&before, &b.agents()), [""; 0], "{target}");
        written.push((target, before, done["receipt"].clone()));
    }
    // The folders for skills that a write made stay, with nothing in them.
    let mut empty = vec![];
    for (target, before, receipt) in written.iter().rev() {
        b.ok("local.rollback", json!({ "receipt": receipt }));
        let made = MADE.iter().filter(|(of, _)| of == target);
        empty.extend(made.flat_map(|(_, folders)| folders.iter().copied()));
        case.tree(
            &format!("{target}: as it was before"),
            &and_empty(before, &empty),
            &b.agents(),
        );
    }

    // And once more, to the same files.
    for target in LANDINGS {
        b.ok("local.apply", json!({"target": target}));
    }
    let all = b.agents();
    for target in LANDINGS {
        let again = b.ok("local.apply", json!({"target": target}));
        case.fact(
            &format!("{target}: nothing left to write"),
            json!(0),
            again["writes"].clone(),
        );
    }
    case.tree("written again", &all, &b.agents());
}
