//! Third-party skills through the service (core-model 6.9): the person names the folder a skill
//! link leads to, the source is worked out from its checkout, the batch stores lock and snapshot,
//! and an update is previewed before it is confirmed. Temporary HOME, fictional content, and a
//! local repository standing in for the source.
#![cfg(unix)]

mod grades;
use continuo_core::{
    v2::{
        contract::{Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy},
        git::{control::Git, publish::Staging},
        service::{Service, ServiceEnv},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tempfile::TempDir;

#[derive(Clone, Default)]
struct Approve(Arc<Mutex<Vec<ConfirmationRequest>>>);

impl LocalConfirmer for Approve {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.0.lock().unwrap().push(request.clone());
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

const REPO: &str = "https://source.invalid/art/paper-kit.git";
const VENDOR: &str = "hub/.skills-vendor/paper-kit";
const LIST: &str = "hub/skills.external.json";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dpaper";

fn skill(text: &str) -> String {
    format!("---\nname: fold\ndescription: Folds paper.\n---\n\n{text}\n")
}

fn git(repo: &Path, args: &[&str]) -> String {
    String::from_utf8(Git::default().run(repo, args, None).unwrap())
        .unwrap()
        .trim()
        .to_owned()
}

/// A home whose Claude and Codex skills lead into a checkout an earlier tool made.
struct Studio {
    _tmp: TempDir,
    home: PathBuf,
    service: Service,
    staging: Staging,
}

impl Studio {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("home");
        fs::create_dir(&home).unwrap();
        let source = home.join("source.git");
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None))
            .unwrap()
            .with_mirror(REPO, source.to_str().unwrap());
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let studio = Self {
            _tmp: tmp,
            home,
            service: Service::new(env),
            staging,
        };
        studio.put(
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
        studio.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            r#"{"name":"@openai/codex","version":"0.177.4"}"#,
        );
        for bare in ["origin.git", "source.git"] {
            let dir = studio.home.join(bare);
            fs::create_dir(&dir).unwrap();
            git(
                &dir,
                &["init", "--bare", "--template=", "--initial-branch=main"],
            );
        }
        let origin = studio.home.join("origin.git");
        studio.ok(
            "repo.init",
            json!({"device": "paper-desk", "repo": "~/library", "remote": origin}),
        );
        studio.ok("sync.run", json!({}));

        let checkout = studio.home.join(VENDOR);
        fs::create_dir_all(&checkout).unwrap();
        git(&checkout, &["init", "--template=", "-b", "main"]);
        git(&checkout, &["remote", "add", "origin", REPO]);
        studio.put(
            &format!("{VENDOR}/claude/fold/SKILL.md"),
            &skill("Fold twice."),
        );
        studio.put(
            &format!("{VENDOR}/codex/fold/SKILL.md"),
            &skill("Fold once."),
        );
        studio.publish("first");
        studio.put(
            LIST,
            &json!({"skills": {"fold": {
                "repo": REPO, "branch": "main", "license": "MIT",
                "path": {"claude": "claude/fold", "codex": "codex/fold"},
            }}})
            .to_string(),
        );
        for (agent, dir) in [(".claude", "claude"), (".codex", "codex")] {
            let skills = studio.home.join(agent).join("skills");
            fs::create_dir_all(&skills).unwrap();
            symlink(format!("../../{VENDOR}/{dir}/fold"), skills.join("fold")).unwrap();
        }
        studio.put(".claude/CLAUDE.md", "Press the sheets.\n");
        studio
    }

    /// Commit everything in the checkout and hand it to the source.
    fn publish(&self, message: &str) -> String {
        let checkout = self.home.join(VENDOR);
        git(&checkout, &["add", "--", "."]);
        git(&checkout, &["commit", "-m", message]);
        let source = self.home.join("source.git");
        git(
            &checkout,
            &["push", source.to_str().unwrap(), "HEAD:refs/heads/main"],
        );
        git(&checkout, &["rev-parse", "HEAD"])
    }

    fn put(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn asked(&self, method: &str, params: Value) -> (Result<Value>, Vec<ConfirmationRequest>) {
        grades::nobody_else(|caller| self.service.call(caller, method, params.clone()));
        let approve = Approve::default();
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(approve.clone()));
        let result = self.service.call(&caller, method, params);
        let shown = approve.0.lock().unwrap().clone();
        (result, shown)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.asked(method, params)
            .0
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn at_main(&self, path: &str) -> Option<String> {
        let head = self.staging.head().unwrap().unwrap();
        self.staging
            .show(&head, path)
            .unwrap()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn sources() -> Value {
        json!([
            {"agent": "claude-code", "root": "~/.claude"},
            {"agent": "codex", "root": "~/.codex"}
        ])
    }

    /// The folders the links of `found` lead to, named back the way the wizard does.
    fn grant(&self, found: &Value) -> Value {
        let rows: Vec<&Value> = rows(found, "fold");
        json!({
            "id": "fold",
            "manifest": rows[0]["external"]["manifest"],
            "sources": rows
                .iter()
                .flat_map(|row| row["sources"].as_array().unwrap().iter().map(|s| {
                    json!({"agent": s["agent"], "path": row["external"]["path"]})
                }))
                .collect::<Vec<_>>(),
        })
    }

    fn preview(&self, vendors: Value, choices: Value) -> Value {
        self.ok(
            "import.batch_preview",
            json!({"sources": Self::sources(), "vendors": vendors, "choices": choices}),
        )
    }

    /// Store `fold` for everyone, the way the preview offers it.
    fn import(&self, grant: &Value) -> (Value, Vec<ConfirmationRequest>) {
        let found = self.preview(json!([grant]), json!({}));
        let row = rows(&found, "fold")[0];
        let mut choices = json!({});
        choices[row["key"].as_str().unwrap()] = json!({"id": "fold", "set": "common"});
        let preview = self.preview(json!([grant]), choices.clone());
        let (done, asked) = self.asked(
            "import.batch_commit",
            json!({
                "sources": Self::sources(), "vendors": [grant], "choices": choices,
                "preview": preview["digest"],
            }),
        );
        (
            done.unwrap_or_else(|e| panic!("{e} {:?}", e.details)),
            asked,
        )
    }
}

fn rows<'a>(found: &'a Value, id: &str) -> Vec<&'a Value> {
    found["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == id)
        .collect()
}

#[test]
fn a_named_checkout_becomes_a_lock_and_a_snapshot_for_each_agent() {
    let studio = Studio::new();
    // Before a folder is named, only the text of the link is known.
    let found = studio.preview(json!([]), json!({}));
    let links = rows(&found, "fold");
    assert_eq!(links.len(), 2, "{found:#}");
    for row in &links {
        assert_eq!(row["selectable"], false);
        assert_eq!(row["column"]["column"], "local");
        assert_eq!(
            row["external"]["manifest"],
            studio.home.join(LIST).to_str().unwrap()
        );
    }
    let grant = studio.grant(&found);

    // An agent cannot open the folder to itself.
    let e = studio
        .service
        .call(
            &Caller::mcp(Policy::FULL),
            "import.batch_preview",
            json!({"sources": Studio::sources(), "vendors": [grant]}),
        )
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");

    let found = studio.preview(json!([grant]), json!({}));
    let commit = git(&studio.home.join(VENDOR), &["rev-parse", "HEAD"]);
    let view = &found["vendors"][0];
    assert_eq!(view["repo"], REPO);
    assert_eq!(view["repo_from"], "checkout");
    assert_eq!(view["license"], "MIT");
    assert_eq!(view["missing"], json!([]));
    assert_eq!(view["warnings"], json!([]), "{view:#}");
    let row = match rows(&found, "fold").as_slice() {
        [row] => (*row).clone(),
        other => panic!("both links are one skill: {other:#?}"),
    };
    assert_eq!(row["selectable"], true, "{row:#}");
    assert_eq!(row["column"]["column"], "attention");
    assert_eq!(row["sources"].as_array().unwrap().len(), 2);
    assert_eq!(row["suggestion"]["basis"], "shared");
    let pins = row["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 2);
    assert!(pins.iter().all(|p| p["commit"] == commit.as_str()));

    let (done, asked) = studio.import(&grant);
    assert_eq!(done["published"], true);
    assert_eq!(done["incomplete"], json!([]));
    let summary = asked[0].summary.join("\n");
    assert!(summary.contains(REPO), "{summary}");
    let details = asked[0].details.join("\n");
    assert!(details.contains(&commit), "{details}");
    let lock = studio.at_main("vendor/fold/lock.toml").unwrap();
    assert!(lock.contains(&commit) && !lock.contains(studio.home.to_str().unwrap()));
    for (variant, text) in [("default", "Fold twice."), ("codex", "Fold once.")] {
        assert_eq!(
            studio.at_main(&format!("vendor/fold/{variant}/SKILL.md")),
            Some(skill(text))
        );
    }
    assert!(studio
        .at_main("skills.d/fold.toml")
        .unwrap()
        .contains("codex = \"codex\""));
    // The links of the earlier tool stay until a takeover, and it is not offered again.
    assert!(studio.home.join(".claude/skills/fold").is_symlink());
    let again = studio.preview(json!([grant]), json!({}));
    assert!(rows(&again, "fold").is_empty(), "{again:#}");
}

#[test]
fn what_is_missing_or_wrong_stays_with_that_skill() {
    let studio = Studio::new();
    let grant = studio.grant(&studio.preview(json!([]), json!({})));
    let checkout = studio.home.join(VENDOR);

    // Uncommitted changes: not what the commit says.
    studio.put(&format!("{VENDOR}/claude/fold/SKILL.md"), skill("Crumple."));
    let found = studio.preview(json!([grant]), json!({}));
    assert!(found["vendors"][0]["problem"]
        .as_str()
        .unwrap()
        .contains("没提交的改动"));
    assert!(rows(&found, "fold")
        .iter()
        .all(|r| r["selectable"] == false));
    // The rest can still be imported.
    assert!(found["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["kind"] == "note" && r["selectable"] == true));
    git(&checkout, &["checkout", "--", "."]);

    // A checkout that names no source: the list does, else the person has to.
    git(&checkout, &["remote", "remove", "origin"]);
    let mut bare = grant.clone();
    bare.as_object_mut().unwrap().remove("manifest");
    let found = studio.preview(json!([bare]), json!({}));
    assert_eq!(found["vendors"][0]["missing"], json!(["repo"]));
    let found = studio.preview(json!([grant]), json!({}));
    assert_eq!(found["vendors"][0]["repo_from"], "manifest");
    bare["repo"] = json!(REPO);
    let found = studio.preview(json!([bare]), json!({}));
    assert_eq!(found["vendors"][0]["repo_from"], "person");
    let row = rows(&found, "fold")[0];
    assert_eq!(row["selectable"], true, "{row:#}");
    let warnings = row["warnings"].to_string();
    assert!(
        warnings.contains("没有核对过") && warnings.contains("许可不明"),
        "{warnings}"
    );
    // An address with a token never gets into a lock.
    bare["repo"] = json!("https://me:token@source.invalid/art/paper-kit.git");
    let found = studio.preview(json!([bare]), json!({}));
    assert!(found["vendors"][0]["problem"].is_string());
    assert!(rows(&found, "fold")
        .iter()
        .all(|r| r["selectable"] == false));

    // Not a checkout at all.
    fs::rename(checkout.join(".git"), studio.home.join("moved.git")).unwrap();
    let found = studio.preview(json!([grant]), json!({}));
    assert_eq!(found["vendors"][0]["missing"], json!(["checkout"]));
}

/// The address in a lock comes with the library, from another machine: the same rule as for a
/// pasted one.
#[test]
fn an_update_never_asks_an_address_on_this_machine() {
    let studio = Studio::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let checkout = studio.home.join(VENDOR);
    let here = format!("https://127.0.0.1:{port}/art/paper-kit.git");
    git(&checkout, &["remote", "set-url", "origin", &here]);
    let mut grant = studio.grant(&studio.preview(json!([]), json!({})));
    grant.as_object_mut().unwrap().remove("manifest");
    studio.import(&grant);
    let commit = git(&checkout, &["rev-parse", "HEAD"]);
    for (method, params) in [
        ("vendor.preview_update", json!({"id": "fold"})),
        ("vendor.update", json!({"id": "fold", "commit": commit})),
    ] {
        let (e, asked) = studio.asked(method, params);
        let e = e.unwrap_err();
        assert_eq!(e.code, "blocked", "{method}: {e}");
        assert!(e.message.contains("IP"), "{method}: {e}");
        assert!(asked.is_empty());
    }
    assert!(listener.accept().is_err(), "nobody came");
}

#[test]
fn an_update_is_previewed_and_confirmed_and_the_snapshot_outlives_its_source() {
    let studio = Studio::new();
    let grant = studio.grant(&studio.preview(json!([]), json!({})));
    studio.import(&grant);
    // Claude reads the snapshot from now on; the earlier link was the person's to remove.
    let installed = studio.home.join(".claude/skills/fold");
    fs::remove_file(&installed).unwrap();
    fs::remove_file(studio.home.join(".claude/CLAUDE.md")).unwrap();
    studio.ok("local.apply", json!({"target": "claude-code"}));
    let reads = || fs::read_to_string(installed.join("SKILL.md")).unwrap();
    assert_eq!(reads(), skill("Fold twice."));

    // Where it comes from is in the library: shown without asking the source.
    let pins = studio.ok("library.read", json!({"kind": "skill", "id": "fold"}))["pins"].clone();
    assert_eq!(pins[0]["repo"], REPO);
    assert_eq!(pins[0]["variant"], "default");
    assert_eq!(pins[0]["subdir"], "claude/fold");
    assert!(studio
        .at_main("vendor/fold/lock.toml")
        .unwrap()
        .contains(pins[0]["commit"].as_str().unwrap()));

    // Nothing new: nothing to confirm.
    let same = studio.ok("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(same["unchanged"], true, "{same:#}");

    // Only words change.
    studio.put(
        &format!("{VENDOR}/claude/fold/SKILL.md"),
        skill("Fold three times."),
    );
    let second = studio.publish("second");
    let p = studio.ok("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(p["source"]["commit"], second.as_str());
    let changed: Vec<&str> = p["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        changed,
        ["vendor/fold/default/SKILL.md", "vendor/fold/lock.toml"]
    );
    assert!(p["changes"].to_string().contains("Fold three times."));
    assert_eq!(reads(), skill("Fold twice."), "a preview stores nothing");
    let edit = json!({"id": "fold", "commit": second, "plan": p["plan"]});
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::web(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        let e = studio
            .service
            .call(&caller, "vendor.update", edit.clone())
            .unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation");
    }
    // The source goes away between the preview and the confirmation: nothing of the preview is
    // kept to go on with.
    let source = studio.home.join("source.git");
    let away = studio.home.join("away.git");
    fs::rename(&source, &away).unwrap();
    let (e, _) = studio.asked("vendor.update", edit.clone());
    assert_eq!(e.unwrap_err().code, "git_failed");
    assert_eq!(reads(), skill("Fold twice."));
    fs::rename(&away, &source).unwrap();
    let done = grades::check("vendor.update text", || studio.ok("vendor.update", edit));
    assert_eq!(done["written"], true);
    assert_eq!(reads(), skill("Fold three times."));
    assert!(studio
        .at_main("vendor/fold/lock.toml")
        .unwrap()
        .contains(&second));

    // Gone again: said so, and what is stored keeps working.
    fs::rename(&source, &away).unwrap();
    let (e, _) = studio.asked("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(e.unwrap_err().code, "git_failed");
    assert_eq!(reads(), skill("Fold three times."));
    let applied = studio.ok("local.apply", json!({"target": "claude-code"}));
    assert_eq!(applied["writes"], 0);
    fs::rename(&away, &source).unwrap();

    // A script and a picture: shown before, confirmed by the owner, held back from no one's eyes.
    let script = format!("{VENDOR}/claude/fold/scripts/fold.sh");
    studio.put(&script, "#!/bin/sh\necho fold\n");
    fs::set_permissions(studio.home.join(&script), fs::Permissions::from_mode(0o755)).unwrap();
    studio.put(&format!("{VENDOR}/claude/fold/crease.png"), PNG);
    let third = studio.publish("third");
    let p = studio.ok("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(p["source"]["binaries"], json!(["default/crease.png"]));
    assert_eq!(p["assurance"], "owner");
    grades::check("vendor.update script", || {
        studio.ok(
            "vendor.update",
            json!({"id": "fold", "commit": third, "plan": p["plan"]}),
        )
    });
    assert!(studio
        .at_main("vendor/fold/default/scripts/fold.sh")
        .is_some());

    // The folder moved in the source: refused, nothing replaced.
    fs::rename(
        studio.home.join(VENDOR).join("claude"),
        studio.home.join(VENDOR).join("elsewhere"),
    )
    .unwrap();
    studio.publish("moved");
    let (e, _) = studio.asked("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(e.unwrap_err().code, "not_found");
}

/// A new version is where somebody else gets to write into what an agent reads: what nobody sees
/// is refused by the name of its file. A line that was stored with one before is no news.
#[test]
fn an_update_brings_nothing_hidden_that_was_not_there_before() {
    let studio = Studio::new();
    let at = |path: &str| studio.home.join(VENDOR).join("claude/fold").join(path);
    let old = "Keep\u{200b} dry.\nFold flat.\n";
    fs::write(at("notes.md"), old).unwrap();
    studio.publish("an old mark");
    let grant = studio.grant(&studio.preview(json!([]), json!({})));
    studio.import(&grant);
    let stored = || studio.at_main("vendor/fold/default/notes.md").unwrap();
    assert_eq!(stored(), old);

    let more = format!("{old}Press\u{200b} hard.\n");
    let twice = format!("{old}Keep\u{200b} dry.\n");
    for (path, text, named) in [
        ("notes.md", more.as_str(), "「notes.md」第 3 行"),
        ("notes.md", &twice, "「notes.md」第 3 行"),
        ("more.dat", "Turn\u{200b} over.\n", "「more.md」第 1 行"),
        ("turn.sh", "echo \u{202e}flat\n", "「turn.sh」第 1 行"),
    ] {
        fs::write(at(path), text).unwrap();
        if path == "more.dat" {
            std::os::unix::fs::symlink(path, at("more.md")).unwrap();
        }
        let commit = studio.publish(named);
        let update = json!({"id": "fold", "commit": commit});
        for (method, params) in [
            ("vendor.preview_update", json!({"id": "fold"})),
            ("vendor.update", update),
        ] {
            let (e, asked) = studio.asked(method, params);
            let e = e.unwrap_err();
            assert_eq!(e.code, "blocked", "{method} {path}: {e}");
            assert!(e.message.contains(named), "{method} {path}: {e}");
            assert!(e.message.contains("看不见的字符"), "{e}");
            assert!(asked.is_empty());
        }
        fs::remove_file(at(path)).unwrap();
        let _ = fs::remove_file(at("more.md"));
        fs::write(at("notes.md"), old).unwrap();
    }
    assert_eq!(stored(), old);

    // The old line stays where it is while others change.
    let next = "Press.\nKeep\u{200b} dry.\nFold twice.\n";
    fs::write(at("notes.md"), next).unwrap();
    let commit = studio.publish("around it");
    studio.ok("vendor.update", json!({"id": "fold", "commit": commit}));
    assert_eq!(stored(), next);
}

/// The branch an update looks at is written down only when the person names or confirms it, and
/// never decides which version is stored.
#[test]
fn the_branch_to_follow_is_recorded_only_when_it_is_named() {
    let studio = Studio::new();
    let lock = || studio.at_main("vendor/fold/lock.toml").unwrap();
    let grant = studio.grant(&studio.preview(json!([]), json!({})));

    // The list names one: said, not taken. A name that is none stays with that skill.
    let seen = studio.preview(json!([grant]), json!({}));
    assert_eq!(seen["vendors"][0]["listed_branch"], "main");
    assert_eq!(seen["vendors"][0]["branch"], Value::Null);
    let mut bad = grant.clone();
    bad["branch"] = json!("--upload-pack=touch");
    let refused = studio.preview(json!([bad]), json!({}));
    let problem = refused["vendors"][0]["problem"].as_str().unwrap();
    assert!(problem.contains("分支名不能用"), "{problem}");
    let (_, asked) = studio.import(&grant);
    assert!(!lock().contains("branch"));
    assert!(!asked[0].summary.iter().any(|l| l.contains("分支")));
    let first = lock();

    // A lock without the field is written back byte for byte.
    let same = studio.ok("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(same["unchanged"], true);

    studio.put(
        &format!("{VENDOR}/claude/fold/SKILL.md"),
        skill("Fold sideways."),
    );
    let checkout = studio.home.join(VENDOR);
    git(&checkout, &["commit", "-am", "sideways"]);
    let source = studio.home.join("source.git");
    let to = source.to_str().unwrap();
    git(&checkout, &["push", to, "HEAD:refs/heads/next"]);
    let next = git(&checkout, &["rev-parse", "HEAD"]);

    for name in ["--upload-pack=touch", "next~1", "refs/heads/next", "a:b"] {
        for (method, params) in [
            (
                "vendor.preview_update",
                json!({"id": "fold", "branch": name}),
            ),
            (
                "vendor.update",
                json!({"id": "fold", "commit": next, "branch": name}),
            ),
        ] {
            let (e, asked) = studio.asked(method, params);
            assert_eq!(e.unwrap_err().code, "invalid_params", "{method} {name}");
            assert!(asked.is_empty());
        }
    }

    // The default branch has nothing new; the named one has.
    let same = studio.ok("vendor.preview_update", json!({"id": "fold", "branch": ""}));
    assert_eq!(same["unchanged"], true);
    let p = studio.ok(
        "vendor.preview_update",
        json!({"id": "fold", "branch": "next"}),
    );
    assert_eq!(p["source"]["commit"], next.as_str());
    assert_eq!(p["source"]["from_branch"], Value::Null);
    assert_eq!(p["source"]["branch"], "next");
    assert_eq!(lock(), first);
    // Confirming another branch than the one that was looked at is another plan.
    let mut edit = json!({"id": "fold", "commit": next, "plan": p["plan"]});
    let (e, _) = studio.asked("vendor.update", edit.clone());
    assert_eq!(e.unwrap_err().code, "plan_changed");
    edit["branch"] = json!("next");
    let (done, asked) = studio.asked("vendor.update", edit);
    done.unwrap();
    let line = "以后看新版本，从跟来源的默认分支改成跟「next」分支";
    assert!(asked[0].summary.iter().any(|l| l == line), "{asked:?}");
    assert_eq!(lock().matches("branch = \"next\"").count(), 2, "{}", lock());
    let read = studio.ok("library.read", json!({"kind": "skill", "id": "fold"}));
    assert_eq!(read["pins"][0]["branch"], "next");

    // From now on it need not be named, and naming none keeps it.
    let same = studio.ok("vendor.preview_update", json!({"id": "fold"}));
    assert_eq!(same["unchanged"], true, "{same:#}");
    let same = studio.ok(
        "vendor.preview_update",
        json!({"id": "fold", "commit": next}),
    );
    assert_eq!(same["unchanged"], true);

    // Back to the default branch at the same version: only the lock changes, and it is asked.
    let back = json!({"id": "fold", "commit": next, "branch": ""});
    let p = studio.ok("vendor.preview_update", back.clone());
    let changed = p["changes"].as_array().unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["path"], "vendor/fold/lock.toml");
    let e = studio
        .service
        .call(&Caller::mcp(Policy::FULL), "vendor.update", back.clone())
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    let (done, asked) = studio.asked("vendor.update", back);
    done.unwrap();
    assert!(asked[0].summary[0].contains("版本不变"), "{asked:?}");
    assert!(!lock().contains("branch"));
    assert!(lock().contains(&next));

    // Taken from the list by the person.
    let other = Studio::new();
    let mut grant = other.grant(&other.preview(json!([]), json!({})));
    grant["branch"] = json!("main");
    let (_, asked) = other.import(&grant);
    let line = "「fold」以后看新版本，跟来源的「main」分支";
    assert!(asked[0].summary.iter().any(|l| l == line), "{asked:?}");
    let stored = other.at_main("vendor/fold/lock.toml").unwrap();
    assert_eq!(stored.matches("branch = \"main\"").count(), 2);
}
