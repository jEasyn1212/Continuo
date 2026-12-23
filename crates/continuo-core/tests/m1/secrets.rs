//! G10: after the whole main line, where the credential is and where it is not; and what
//! happens to a secret that somebody commits behind Continuo's back.
use crate::{
    lab::{git, Machine, Pair, TOKEN},
    record::{walk, Case, Node, Tree},
};
use continuo_core::v2::{
    contract::{catalog, Caller, Confirm, Policy},
    git::control::Git,
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};

/// `TOKEN`, and how it would look inside an encoded value.
fn forms(secret: &str) -> [String; 2] {
    use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
    [secret.into(), STANDARD_NO_PAD.encode(secret)]
}

fn has(bytes: &[u8], secret: &str) -> bool {
    forms(secret)
        .iter()
        .any(|form| bytes.windows(form.len()).any(|w| w == form.as_bytes()))
}

/// Every object of a repository, reachable or not.
fn objects(dir: &Path) -> Vec<u8> {
    let args = ["cat-file", "--batch-all-objects", "--batch"];
    let out = Git::default().run(dir, &args, None).unwrap();
    assert!(!out.is_empty());
    out
}

/// Answers of everything that only reads, to everybody who can ask.
fn read_everything(m: &Machine) {
    for op in catalog().iter().filter(|op| op.confirm == Confirm::Never) {
        let params = match op.method {
            "library.read" => json!({"kind": "mcp", "id": "press"}),
            "library.preview" => json!({"action": "delete", "kind": "mcp", "id": "press"}),
            "import.preview" => json!({"agent": "claude-code", "root": "~/.claude"}),
            "import.batch_preview" => json!({"sources": [
                {"agent": "claude-code", "root": "~/.claude", "persona": "work"},
                {"agent": "hermes", "root": "~/.hermes", "persona": "work"}]}),
            "local.plan" | "local.rollback_preview" => json!({"target": "claude-code-work"}),
            // What still needs a parameter is refused; that is an answer too.
            _ => json!({}),
        };
        for caller in [
            Caller::web(Policy::FULL),
            Caller::mcp(Policy::FULL),
            Caller::background(Policy::FULL),
            Caller::cli_batch(Policy::FULL),
        ] {
            let _ = m.by(caller, op.method, params.clone());
        }
    }
}

pub fn sweep(pair: &Pair) {
    let mut case = Case::new("G10");
    let (a, b) = (&pair.a, &pair.b);
    refused(&mut case, a, pair);
    for (name, m) in [("A", a), ("B", b)] {
        read_everything(m);
        case.fact(
            &format!("{name}: no answer, error or confirmation has it"),
            json!(false),
            json!(has(m.said().as_bytes(), TOKEN)),
        );
        for dir in ["library", ".config/continuo/staging"] {
            case.fact(
                &format!("{name}: no Git object of ~/{dir} has it"),
                json!(false),
                json!(has(&objects(&m.home.join(dir)), TOKEN)),
            );
        }
        // Plaintext is in the connections that asked for it and in the backups of those files,
        // and only this user can read them.
        let mut tree = Tree::new();
        walk(&m.home, &m.home, &mut tree);
        let mut places = BTreeSet::new();
        for (path, node) in &tree {
            let Node::File(bytes, mode) = node else {
                continue;
            };
            if !has(bytes, TOKEN) {
                continue;
            }
            case.fact(
                &format!("{name}: {path} is private"),
                json!("600"),
                json!(format!("{mode:o}")),
            );
            places.insert(match path.strip_prefix("~/.config/continuo/state/") {
                Some(rest) => format!("state/{}", rest.split('/').next().unwrap()),
                None => path.clone(),
            });
        }
        case.fact(
            &format!("{name}: nothing else has it"),
            json!([
                "state/writer",
                "~/.claude-personal/.claude.json",
                "~/.claude.json",
                "~/.hermes/config.yaml",
                "~/.hermes/profiles/mambo/config.yaml",
            ]),
            json!(places),
        );
    }
    case.fact(
        "no object of the shared repository has it",
        json!(false),
        json!(has(&objects(&pair.remote), TOKEN)),
    );
}

/// A token is committed by hand and deleted again: it is still in the history, so nothing of
/// that history leaves this machine.
fn refused(case: &mut Case, a: &Machine, pair: &Pair) {
    let leak = ["gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"].concat();
    let staging = a.home.join(".config/continuo/staging");
    let before = (pair.published(), a.agents());
    let polluted = commit(&staging, Some(&format!("token = {leak}\n")));
    commit(&staging, None);
    let answer = a.call("sync.run", json!({}));
    let error = case.refused(
        "A: a secret in the outgoing history stops the push",
        "blocked",
        answer,
    );
    let found = &error.details.as_ref().unwrap()["findings"][0];
    case.fact(
        "A: it says where, not what",
        json!(["notes/leak.md", polluted, false]),
        json!([
            found["path"],
            found["commit"],
            has(a.said().as_bytes(), &leak)
        ]),
    );
    let answer = a.by(Caller::background(Policy::FULL), "sync.run", json!({}));
    case.refused("A: nor does the scheduled round send it", "blocked", answer);
    case.fact(
        "the shared repository did not move",
        json!(before.0),
        json!(pair.published()),
    );
    case.fact(
        "no object of the shared repository has it",
        json!(false),
        json!(has(&objects(&pair.remote), &leak)),
    );
    case.tree("A: the agents are as they were", &before.1, &a.agents());
}

/// Commit `notes/leak.md` with this text without Continuo, or what was there before it.
fn commit(staging: &Path, text: Option<&str>) -> String {
    let index: PathBuf = staging.with_file_name("by-hand.index");
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .current_dir(staging)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let file = staging.with_file_name("by-hand.txt");
    if let Some(text) = text {
        run(&["read-tree", "main"]);
        std::fs::write(&file, text).unwrap();
        let blob = run(&["hash-object", "-w", "--no-filters", file.to_str().unwrap()]);
        let entry = format!("100644,{blob},notes/leak.md");
        run(&["update-index", "--add", "--cacheinfo", &entry]);
        std::fs::remove_file(&file).unwrap();
    } else {
        run(&["read-tree", "main^"]);
    }
    let tree = run(&["write-tree"]);
    let commit = run(&["commit-tree", &tree, "-p", "main", "-m", "edit: by hand"]);
    git(staging, &["update-ref", "refs/heads/main", &commit]);
    std::fs::remove_file(&index).unwrap();
    commit
}
