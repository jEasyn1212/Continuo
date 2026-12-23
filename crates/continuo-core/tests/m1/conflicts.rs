//! G8, G17: both machines change the same thing. Everything stops, a person chooses a side, and
//! both machines end up with the same library and the same agents.
use crate::{
    lab::{git, Machine, Pair, SHARED, SOURCE, TWO},
    record::{Case, Tree},
};
use serde_json::json;
use std::{collections::BTreeMap, fs};

/// What the library is on this machine: the files of the last commit.
fn library(m: &Machine) -> String {
    let staging = m.home.join(".config/continuo/staging");
    git(&staging, &["ls-tree", "-r", "--full-tree", "main"])
}

/// Both machines changed `entry`; the second one chooses.
fn choose(case: &mut Case, pair: &Pair, entry: &str, choice: &str) {
    let (a, b) = (&pair.a, &pair.b);
    a.ok("sync.run", json!({}));
    let before = (b.agents(), library(b), pair.published());
    case.refused(
        &format!("{choice}: the second machine stops"),
        "blocked",
        b.call("sync.run", json!({})),
    );
    let status = b.ok("sync.status", json!({}));
    case.fact(
        &format!("{choice}: one thing to choose"),
        json!([entry]),
        status["conflicts"].clone(),
    );
    case.tree(&format!("{choice}: nothing moved"), &before.0, &b.agents());
    case.fact(
        &format!("{choice}: neither did the libraries"),
        json!([before.1, before.2]),
        json!([library(b), pair.published()]),
    );
    let seen = b.ok("sync.held", json!({}))["conflicts"][0]["version"].clone();
    b.ok(
        "sync.resolve",
        json!({"entry": entry, "choice": choice, "version": seen}),
    );
}

/// Both machines take what the other did and are in the same state.
fn settled(case: &mut Case, pair: &Pair, step: &str) -> Tree {
    let (a, b) = (&pair.a, &pair.b);
    for m in [a, b, a] {
        m.ok("sync.run", json!({}));
        if !m.waiting().is_empty() {
            m.accept();
        }
    }
    case.fact(
        &format!("{step}: the same library"),
        json!([library(a), pair.published()]),
        json!([
            library(b),
            b.ok("sync.status", json!({}))["head"].as_str().unwrap()
        ]),
    );
    case.tree(
        &format!("{step}: the same agents"),
        &a.agents(),
        &b.agents(),
    );
    a.agents()
}

fn text(tree: &Tree, path: &str) -> String {
    match tree.get(path) {
        Some(crate::record::Node::File(bytes, _)) => String::from_utf8(bytes.clone()).unwrap(),
        _ => String::new(),
    }
}

/// P12 in docs/acceptance-m1.md: keeping the edit leaves the note in no set, so no agent reads
/// it any more. `false` is how it has to be; remove this with the fix.
const P12: bool = true;

/// The first machine deletes a note, the second one edits it.
#[test]
fn a_deletion_against_an_edit_goes_either_way() {
    let mut case = Case::new("G8");
    for choice in ["remote", "local"] {
        let pair = Pair::sharing(&SHARED, &TWO);
        let (a, b) = (&pair.a, &pair.b);
        let note = json!({"kind": "note", "id": "rules"});
        let mut delete = note.clone();
        delete["expected"] = a.ok("library.read", note.clone())["version"].clone();
        a.ok("library.delete", delete);
        a.accept();
        b.write("note", "rules", None, "Label every folder twice.\n");
        choose(&mut case, &pair, "notes/rules", choice);
        let agents = settled(&mut case, &pair, choice);
        let kept = choice == "local";
        let listed = b.ok("library.list", json!({}))["entries"].clone();
        let mut listed = listed.as_array().unwrap().iter();
        let row = listed.find(|e| e["id"] == "rules");
        case.fact(
            &format!("{choice}: the note is there"),
            json!(kept),
            json!(row.is_some()),
        );
        for path in ["~/.claude/CLAUDE.md", "~/.hermes/SOUL.md"] {
            case.fact(
                &format!("{choice}: {path} has it"),
                json!(kept && !P12),
                json!(text(&agents, path).contains("Label every folder twice.")),
            );
        }
    }
}

/// The first machine changes the words of a skill, the second one its script.
#[test]
fn a_skill_is_one_thing() {
    let mut case = Case::new("G17-skill");
    let words = SHARED[1].1.replace("once", "twice");
    let script = "#!/bin/sh\necho B\n";
    for (choice, expected) in [
        ("remote", [&words, SHARED[2].1]),
        ("local", [SHARED[1].1, script]),
    ] {
        let pair = Pair::sharing(&SHARED, &TWO);
        let (a, b) = (&pair.a, &pair.b);
        a.write("skill", "fold", None, &words);
        b.write("skill", "fold", Some("scripts/crease.sh"), script);
        b.accept();
        choose(&mut case, &pair, "skills/fold", choice);
        let agents = settled(&mut case, &pair, choice);
        for place in ["~/.claude/skills/fold", "~/.hermes/skills/fold"] {
            case.fact(
                &format!("{choice}: {place} is all of one side"),
                json!(expected),
                json!(["SKILL.md", "scripts/crease.sh"]
                    .map(|f| text(&agents, &format!("{place}/{f}")))),
            );
        }
    }
}

/// A new version of the third-party skill at its source. Returns the commit.
fn release(pair: &Pair, text: &str) -> String {
    let work = pair.source().with_file_name("crane");
    let source = pair.source();
    if !work.exists() {
        fs::create_dir(&work).unwrap();
        git(&work, &["init", "--template=", "--initial-branch=main"]);
    }
    fs::create_dir_all(work.join("skills/crane")).unwrap();
    fs::write(work.join("skills/crane/SKILL.md"), crane(text)).unwrap();
    git(&work, &["add", "--", "."]);
    git(&work, &["commit", "-m", text]);
    let to = source.to_str().unwrap();
    git(&work, &["push", to, "HEAD:refs/heads/main"]);
    git(&work, &["rev-parse", "HEAD"])
}

fn crane(text: &str) -> String {
    format!("---\nname: crane\ndescription: Hang the finished crane\n---\n{text}\n")
}

/// The digest of the third-party skill with this text.
fn digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let file = Sha256::digest(crane(text)).into();
    continuo_core::v2::library::logical_digest(BTreeMap::from([("SKILL.md", (false, file))]))
}

/// The lock of the third-party skill at this version.
fn lock(commit: &str, text: &str) -> String {
    let digest = digest(text);
    format!(
        "[[snapshot]]\nid = \"crane\"\nvariant = \"default\"\nrepo = \"{SOURCE}\"\ncommit = \"{commit}\"\nsubdir = \"skills/crane\"\nroot = \"vendor/crane/default\"\nsha256 = \"{digest}\"\nlicense = \"MIT\"\n"
    )
}

/// Both machines update a third-party skill, each to another version of it.
#[test]
fn a_snapshot_and_its_lock_are_one_thing() {
    let mut case = Case::new("G17-vendor");
    for choice in ["remote", "local"] {
        let pair = Pair::new();
        let first = release(&pair, "Use a cotton thread.");
        let (lock1, snapshot) = (
            lock(&first, "Use a cotton thread."),
            crane("Use a cotton thread."),
        );
        let set = SHARED[4].1.replace("\"fold\"", "\"crane\"");
        let files = [
            SHARED[0],
            SHARED[3],
            ("vendor/crane/lock.toml", &lock1),
            ("vendor/crane/default/SKILL.md", &snapshot),
            ("sets/common.toml", &set),
            SHARED[5],
        ];
        let pair = pair.share(&files, &TWO);
        let versions = [
            (&pair.a, "Use a silk thread."),
            (&pair.b, "Use a paper thread."),
        ]
        .map(|(m, text)| {
            let commit = release(&pair, text);
            let plan = m.ok("vendor.preview_update", json!({"id": "crane"}));
            assert_eq!(plan["source"]["commit"], json!(commit), "{plan:#}");
            m.ok(
                "vendor.update",
                json!({"id": "crane", "commit": commit, "plan": plan["plan"]}),
            );
            json!([commit, digest(text), crane(text)])
        });
        choose(&mut case, &pair, "skills/crane", choice);
        let agents = settled(&mut case, &pair, choice);
        let version = &versions[usize::from(choice == "local")];
        let vendor = pair.b.home.join("library/vendor/crane");
        let read = |file: &str| fs::read_to_string(vendor.join(file)).unwrap();
        let lock: toml::Value = toml::from_str(&read("lock.toml")).unwrap();
        let lock = &lock["snapshot"][0];
        case.fact(
            &format!("{choice}: lock and snapshot of one side"),
            version.clone(),
            json!([lock["commit"], lock["sha256"], read("default/SKILL.md")]),
        );
        for place in ["~/.claude/skills/crane", "~/.hermes/skills/crane"] {
            case.fact(
                &format!("{choice}: {place}"),
                version[2].clone(),
                json!(text(&agents, &format!("{place}/SKILL.md"))),
            );
        }
    }
}
