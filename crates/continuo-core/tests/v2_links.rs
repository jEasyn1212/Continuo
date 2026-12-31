//! Third-party skills from a pasted address (core-model 6.9), through the service: look, choose,
//! confirm, use, update. Temporary HOME, fictional content, and a local bare repository standing
//! in for the source. Nothing here reaches a real server.
#![cfg(unix)]

mod grades;
use continuo_core::{
    v2::{
        contract::{
            Caller, Cancel, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy,
        },
        git::{control::Git, publish::Staging},
        service::{Service, ServiceEnv},
    },
    Error, Result,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    net::TcpListener,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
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

const PAGE: &str = "https://source.invalid/art/paper-kit";
const REPO: &str = "https://source.invalid/art/paper-kit.git";
const BY_SSH: &str = "git@source.invalid:art/paper-kit.git";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dpaper";

fn skill(name: &str, text: &str) -> String {
    format!("---\nname: {name}\ndescription: Folds {name} paper.\n---\n\n{text}\n")
}

fn git(repo: &Path, args: &[&str]) -> String {
    fed(repo, args, None)
}

/// Git without the settings of this machine: where Git LFS is installed, the author would
/// publish its pointers in place of the files.
fn fed(repo: &Path, args: &[&str], input: Option<&[u8]>) -> String {
    let mut git = Command::new("git")
        .current_dir(repo)
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.autocrlf=false"])
        .args(["-c", "user.name=Paper"])
        .args(["-c", "user.email=paper@example.invalid"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = git.stdin.take().unwrap();
    stdin.write_all(input.unwrap_or_default()).unwrap();
    drop(stdin);
    let out = git.wait_with_output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A home with a library and a Claude Code that reads it, and an author who works elsewhere.
struct Desk {
    _tmp: TempDir,
    home: PathBuf,
    author: PathBuf,
    source: PathBuf,
    service: Service,
    staging: Staging,
}

impl Desk {
    fn bare() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        let (author, source) = (root.join("author"), root.join("source.git"));
        for dir in [&author, &source] {
            fs::create_dir(dir).unwrap();
        }
        let init = ["init", "--template=", "--initial-branch=main"];
        git(&author, &init);
        git(&source, &[&init[..], &["--bare"]].concat());
        // As big servers do: any commit may be asked for by its ID.
        git(
            &source,
            &["config", "uploadpack.allowAnySHA1InWant", "true"],
        );
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None))
            .unwrap()
            .with_mirror(REPO, source.to_str().unwrap())
            .with_mirror(BY_SSH, source.to_str().unwrap());
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        Self {
            _tmp: tmp,
            home,
            author,
            source,
            service: Service::new(env),
            staging,
        }
    }

    fn new() -> Self {
        let desk = Self::bare();
        put(
            &desk.home,
            ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        );
        put(&desk.home, ".claude/CLAUDE.md", "Press the sheets.\n");
        desk.ok(
            "repo.init",
            json!({"device": "paper-desk", "repo": "~/library"}),
        );
        let from = json!({"agent": "claude-code", "root": "~/.claude"});
        let seen = desk.ok("import.preview", from.clone());
        let mut commit = from;
        commit["preview"] = seen["digest"].clone();
        desk.ok("import.commit", commit);
        let plan = desk.ok("local.plan", json!({}));
        desk.ok("local.apply", json!({"plan": plan["binding"]}));
        desk
    }

    fn put(&self, path: &str, text: impl AsRef<[u8]>) {
        put(&self.author, path, text);
    }

    /// The author publishes everything there is, on `branch`.
    fn publish(&self, branch: &str) -> String {
        git(&self.author, &["add", "--all", "--force", "--", "."]);
        self.published(branch)
    }

    fn published(&self, branch: &str) -> String {
        git(
            &self.author,
            &["commit", "--allow-empty", "--quiet", "-m", branch],
        );
        let to = self.source.to_str().unwrap();
        let head = format!("HEAD:refs/heads/{branch}");
        git(&self.author, &["push", "--quiet", to, &head]);
        git(&self.author, &["rev-parse", "HEAD"])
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

    /// Refused without asking anything, with words a person can act on.
    fn no(&self, method: &str, params: Value, code: &str) -> Error {
        let (result, asked) = self.asked(method, params.clone());
        let e = result.expect_err(&params.to_string());
        assert_eq!(e.code, code, "{params}: {e} {:?}", e.details);
        assert!(asked.is_empty(), "{params}");
        e
    }

    fn told(&self, method: &str, params: Value, code: &str) -> String {
        let e = self.no(method, params.clone(), code);
        let details = e.details.unwrap_or_default();
        assert_eq!(details["reason"], "link", "{params}: {}", e.message);
        assert!(details["next"].as_str().is_some_and(|n| !n.is_empty()));
        e.message
    }

    fn look(&self, link: &str) -> Value {
        self.ok("vendor.preview_add", json!({ "link": link }))
    }

    /// Preview the chosen skills of `seen` and return the call that adds them.
    fn chosen(&self, seen: &Value, skills: Value, more: Value) -> (Value, Value) {
        let mut params = json!({
            "link": seen["source"]["repo"],
            "branch": seen["source"]["branch"].as_str().unwrap_or(""),
            "commit": seen["source"]["commit"],
            "skills": skills,
        });
        let all = params.as_object_mut().unwrap();
        all.extend(more.as_object().unwrap().clone());
        let preview = self.ok("vendor.preview_add", params.clone());
        params["plan"] = preview["plan"].clone();
        (preview, params)
    }

    fn at_main(&self, path: &str) -> Option<String> {
        let head = self.staging.head().unwrap().unwrap();
        self.staging
            .show(&head, path)
            .unwrap()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn head(&self) -> String {
        self.staging.head().unwrap().unwrap()
    }

    /// What Claude Code finds in a skill's folder.
    fn reads(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.home.join(".claude/skills").join(path)).ok()
    }

    fn waiting(&self) -> Vec<Value> {
        self.ok("sync.held", json!({}))["held"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn accept_waiting(&self) {
        for held in self.waiting() {
            self.ok(
                "sync.decide",
                json!({"item": held["item"], "decision": "accept"}),
            );
        }
    }
}

fn put(root: &Path, path: &str, text: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn row<'a>(seen: &'a Value, path: &str) -> &'a Value {
    seen["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == path)
        .unwrap_or_else(|| panic!("no {path} in {seen:#}"))
}

fn paths(seen: &Value) -> Vec<&str> {
    let rows = seen["skills"].as_array().unwrap();
    rows.iter().map(|r| r["path"].as_str().unwrap()).collect()
}

/// A collection by one author: a skill with a program and a picture, one of words alone.
fn collection(desk: &Desk) {
    desk.put("README.md", "# Paper kit\n");
    desk.put("LICENSE", "MIT License\n\nCopyright (c) Paper Studio\n");
    desk.put(
        "skills/fold/SKILL.md",
        "---\nname: fold\ndescription: Folds paper into birds.\ncompatibility: Needs macOS\n---\n\nFold twice.\n",
    );
    desk.put("skills/fold/scripts/fold.sh", "#!/bin/sh\necho fold\n");
    fs::set_permissions(
        desk.author.join("skills/fold/scripts/fold.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    desk.put("skills/fold/requirements.txt", "paperfold==1.2\n");
    desk.put("skills/fold/crease.png", PNG);
    desk.put("skills/cut/SKILL.md", skill("cut", "Cut once."));
    desk.put("skills/cut/references/edges.md", "Mind the edges.\n");
}

#[test]
fn from_a_pasted_link_to_an_agent_that_uses_it_and_later_a_new_version() {
    let desk = Desk::new();
    collection(&desk);
    let first = desk.publish("main");
    let before = desk.head();

    // What the address leads to: who wrote it, what it teaches, what is inside.
    let seen = desk.look(PAGE);
    let source = &seen["source"];
    assert_eq!(source["repo"], REPO);
    assert_eq!(
        (&source["host"], &source["name"]),
        (&json!("source.invalid"), &json!("art/paper-kit"))
    );
    assert_eq!(source["commit"], first.as_str());
    assert_eq!(source["branch"], Value::Null);
    assert_eq!(source["date"].as_str().unwrap().len(), 10);
    assert_eq!(seen["more"], 0);
    assert_eq!(paths(&seen), ["skills/cut", "skills/fold"]);
    let fold = row(&seen, "skills/fold");
    assert_eq!(fold["name"], "fold");
    assert_eq!(fold["id"], "fold");
    assert_eq!(fold["description"], "Folds paper into birds.");
    assert_eq!(fold["license"], "MIT");
    assert_eq!(fold["programs"], 1);
    assert_eq!(fold["binaries"], 1);
    assert_eq!(fold["problem"], Value::Null);
    assert_eq!(fold["taken"], Value::Null);
    let kinds: Vec<_> = fold["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("SKILL.md", "text"),
            ("crease.png", "binary"),
            ("requirements.txt", "text"),
            ("scripts/fold.sh", "program"),
        ]
    );
    assert_eq!(
        fold["needs"],
        json!([
            {"what": "environment", "text": "Needs macOS"},
            {"what": "file", "text": "requirements.txt"},
        ])
    );
    assert_eq!(row(&seen, "skills/cut")["programs"], 0);

    // Two at once, one of them under another name, for Claude Code only.
    let (preview, add) = desk.chosen(
        &seen,
        json!([{"path": "skills/fold"}, {"path": "skills/cut", "id": "paper-cut"}]),
        json!({"set": "common", "only": ["claude-code"]}),
    );
    assert_eq!(preview["assurance"], "owner", "{preview:#}");
    let reached = preview["targets"].as_array().unwrap();
    assert_eq!(reached.len(), 1, "{preview:#}");
    assert_eq!(reached[0]["target"], "claude-code");
    assert_eq!(preview["skills"][1]["id"], "paper-cut");
    // The library and the agent have the same files: each effect is said once.
    let told: Vec<_> = preview["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["kind"].as_str().unwrap(),
                e["path"].as_str().unwrap_or(""),
            )
        })
        .collect();
    let scripts = |kind| {
        told.iter()
            .filter(move |t| **t == (kind, "fold/scripts/fold.sh"))
    };
    assert_eq!(scripts("executable_content").count(), 1, "{told:?}");
    assert!(!told.iter().any(|t| t.1.contains("default/")), "{told:?}");
    let names: Vec<&str> = preview["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    for path in [
        "vendor/fold/lock.toml",
        "vendor/fold/default/SKILL.md",
        "vendor/fold/default/scripts/fold.sh",
        "vendor/paper-cut/lock.toml",
        "vendor/paper-cut/default/references/edges.md",
        "sets/common.toml",
    ] {
        assert!(names.contains(&path), "{path} in {names:?}");
    }
    assert_eq!(desk.head(), before, "looking stores nothing");

    // Nothing of a look stays behind: what was seen is fetched once more to be stored.
    let away = desk.source.with_extension("away");
    fs::rename(&desk.source, &away).unwrap();
    desk.told("vendor.add", add.clone(), "git_failed");
    assert_eq!(desk.head(), before);
    fs::rename(&away, &desk.source).unwrap();
    let (done, asked) = grades::check("vendor.add script", || desk.asked("vendor.add", add));
    let done = done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(done["ids"], json!(["fold", "paper-cut"]));
    assert_eq!(asked[0].title, "从链接添加技能");
    let said = asked[0].summary.join("\n");
    for line in [
        "添加别人写的技能「fold」「paper-cut」",
        "来自 source.invalid 上的 art/paper-kit",
        "「fold」有 4 个文件，其中 1 个是能执行的程序，1 个不是文字、看不出内容，许可 MIT",
        "「paper-cut」有 2 个文件，没有能执行的程序，许可 MIT",
        "放进分组「common」，只给 claude-code",
        "以后看新版本跟来源的默认分支",
    ] {
        assert!(said.contains(line), "{line}\n{said}");
    }

    // Stored like an imported one: one commit, a lock and a snapshot for each.
    let lock = desk.at_main("vendor/fold/lock.toml").unwrap();
    for text in [REPO, first.as_str(), "skills/fold", "MIT"] {
        assert!(lock.contains(text), "{text}\n{lock}");
    }
    assert!(!lock.contains("branch"));
    let parent = git(&desk.home.join("library"), &["rev-parse", "main^"]);
    assert_eq!(parent, before);
    let read = desk.ok("library.read", json!({"kind": "skill", "id": "paper-cut"}));
    assert_eq!(read["vendor"], true, "{read:#}");
    assert_eq!(read["pins"][0]["subdir"], "skills/cut");
    let set = desk.at_main("sets/common.toml").unwrap();
    assert!(set.contains("fold") && set.contains("paper-cut"), "{set}");

    // Somebody else's skill waits for the person on the sync page before an agent has it, as
    // always, also when it is words alone.
    let waiting = desk.waiting();
    let items: Vec<_> = waiting
        .iter()
        .map(|w| w["item"].as_str().unwrap())
        .collect();
    assert_eq!(
        items,
        ["claude-code:skill:fold", "claude-code:skill:paper-cut"]
    );
    assert_eq!(desk.reads("fold/SKILL.md"), None);
    assert_eq!(desk.reads("paper-cut/SKILL.md"), None);
    desk.accept_waiting();
    assert_eq!(
        desk.reads("paper-cut/SKILL.md").unwrap(),
        skill("cut", "Cut once.")
    );
    assert!(desk.reads("fold/SKILL.md").unwrap().contains("Fold twice."));
    let script = desk.home.join(".claude/skills/fold/scripts/fold.sh");
    assert_eq!(
        fs::metadata(script).unwrap().permissions().mode() & 0o111,
        0o111
    );

    // Pasted once more: known, by both spellings of the repository.
    for link in [PAGE, BY_SSH] {
        let again = desk.look(link);
        assert_eq!(row(&again, "skills/fold")["stored_as"], "fold");
        assert_eq!(row(&again, "skills/cut")["stored_as"], "paper-cut");
        let again = json!({"link": again["source"]["repo"], "commit": first,
            "skills": [{"path": "skills/fold", "id": "fold-two"}]});
        let why = desk.told("vendor.add", again, "already_exists");
        assert_eq!(why, "这个技能已经在知识库里了，叫「fold」");
    }

    // The author writes more: seen, confirmed, and in the agent.
    desk.put("skills/cut/SKILL.md", skill("cut", "Cut twice."));
    let second = desk.publish("main");
    let p = desk.ok("vendor.preview_update", json!({"id": "paper-cut"}));
    assert_eq!(p["source"]["commit"], second.as_str());
    desk.ok(
        "vendor.update",
        json!({"id": "paper-cut", "commit": second, "plan": p["plan"]}),
    );
    assert_eq!(
        desk.reads("paper-cut/SKILL.md").unwrap(),
        skill("cut", "Cut twice.")
    );
}

#[test]
fn words_alone_go_into_the_library_without_a_set() {
    let desk = Desk::new();
    collection(&desk);
    desk.publish("main");
    // The address of the folder itself, as the browser shows it.
    let seen = desk.look(&format!("{PAGE}/tree/main/skills/cut"));
    assert_eq!(paths(&seen), ["skills/cut"]);
    assert_eq!(seen["source"]["folder"], "skills/cut");
    let (preview, add) = desk.chosen(&seen, json!([{"path": "skills/cut"}]), json!({}));
    assert_eq!(preview["assurance"], "presence");
    assert_eq!(preview["targets"], json!([]));
    assert_eq!(preview["sets"], json!([]));

    // Nobody but the person here names an address, and nobody but the person confirms.
    for caller in [Caller::mcp(Policy::FULL), Caller::background(Policy::FULL)] {
        let e = desk
            .service
            .call(&caller, "vendor.preview_add", json!({"link": PAGE}))
            .unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation");
    }
    let web = Caller::web(Policy::FULL);
    let look = json!({"link": PAGE});
    desk.service.call(&web, "vendor.preview_add", look).unwrap();

    // Confirming another plan than the one that was looked at.
    let mut other = add.clone();
    other["set"] = json!("common");
    desk.no("vendor.add", other, "plan_changed");

    let (done, asked) = grades::check("vendor.add text", || desk.asked("vendor.add", add));
    assert_eq!(done.unwrap()["ids"], json!(["cut"]));
    let said = asked[0].summary.join("\n");
    assert!(said.contains("先不放进任何分组"), "{said}");
    assert!(said.contains("以后看新版本跟来源的「main」分支"), "{said}");
    let lock = desk.at_main("vendor/cut/lock.toml").unwrap();
    assert!(lock.contains("branch = \"main\""), "{lock}");
    assert!(desk.waiting().is_empty());
    assert_eq!(desk.reads("cut/SKILL.md"), None);
}

#[test]
fn an_address_may_name_a_branch_a_tag_a_version_or_a_file() {
    let desk = Desk::new();
    collection(&desk);
    let first = desk.publish("main");
    desk.put("skills/cut/SKILL.md", skill("cut", "Cut sideways."));
    let wave = desk.publish("next/wave");
    git(&desk.author, &["tag", "v1/paper", &first]);
    let to = desk.source.to_str().unwrap();
    git(&desk.author, &["push", "--quiet", to, "refs/tags/v1/paper"]);

    for (link, commit, branch, tag, folder, found) in [
        (
            format!("{PAGE}/tree/next/wave/skills"),
            &wave,
            json!("next/wave"),
            json!(null),
            "skills",
            2,
        ),
        (
            format!("{PAGE}/tree/next/wave"),
            &wave,
            json!("next/wave"),
            json!(null),
            ".",
            2,
        ),
        (
            format!("{PAGE}/blob/main/skills/cut/SKILL.md"),
            &first,
            json!("main"),
            json!(null),
            "skills/cut",
            1,
        ),
        (
            format!("{PAGE}/tree/v1/paper/skills/fold"),
            &first,
            json!(null),
            json!("v1/paper"),
            "skills/fold",
            1,
        ),
        (
            format!("{PAGE}/tree/{first}/skills/fold"),
            &first,
            json!(null),
            json!(null),
            "skills/fold",
            1,
        ),
        (
            format!("{PAGE}.git"),
            &first,
            json!(null),
            json!(null),
            ".",
            2,
        ),
        (BY_SSH.into(), &first, json!(null), json!(null), ".", 2),
    ] {
        let seen = desk.look(&link);
        let source = &seen["source"];
        assert_eq!(source["commit"], commit.as_str(), "{link}");
        assert_eq!(source["branch"], branch, "{link}");
        assert_eq!(source["tag"], tag, "{link}");
        assert_eq!(source["folder"], folder, "{link}");
        assert_eq!(paths(&seen).len(), found, "{link}");
    }

    for (link, code, why) in [
        (
            format!("{PAGE}/tree/gone/skills"),
            "not_found",
            "来源里没有叫「gone」的分支或标签",
        ),
        (
            format!("{PAGE}/blob/main/README.md"),
            "invalid_params",
            "这是一个文件的地址，但它不是 SKILL.md",
        ),
        (
            format!("{PAGE}/tree/main/elsewhere"),
            "not_found",
            "「elsewhere」里没有技能：没有找到 SKILL.md",
        ),
        (
            desk.source.display().to_string(),
            "invalid_params",
            "只能贴 https:// 或 git@ 开头的地址",
        ),
        (
            format!("file://{}", desk.source.display()),
            "invalid_params",
            "只能贴 https:// 或 git@ 开头的地址",
        ),
        (
            "ext::sh -c touch% paper".into(),
            "invalid_params",
            "只能贴 https:// 或 git@ 开头的地址",
        ),
        (
            "https://me:paper@source.invalid/art/paper-kit".into(),
            "invalid_params",
            "地址里带着用户名或令牌，没有用它",
        ),
    ] {
        assert_eq!(
            desk.told("vendor.preview_add", json!({ "link": link }), code),
            why
        );
    }

    // The branch of the address is the one a later update looks at.
    let seen = desk.look(&format!("{PAGE}/tree/next/wave/skills/cut"));
    let (_, add) = desk.chosen(&seen, json!([{"path": "skills/cut"}]), json!({}));
    desk.ok("vendor.add", add);
    let lock = desk.at_main("vendor/cut/lock.toml").unwrap();
    assert!(lock.contains("branch = \"next/wave\""), "{lock}");
    desk.put("skills/cut/SKILL.md", skill("cut", "Cut in a wave."));
    let later = desk.publish("next/wave");
    let p = desk.ok("vendor.preview_update", json!({"id": "cut"}));
    assert_eq!(p["source"]["commit"], later.as_str());
    // A tag never moves: from there the default branch is looked at.
    let seen = desk.look(&format!("{PAGE}/tree/v1/paper/skills/fold"));
    let (_, add) = desk.chosen(&seen, json!([{"path": "skills/fold"}]), json!({}));
    let (done, asked) = desk.asked("vendor.add", add);
    done.unwrap();
    let said = asked[0].summary.join("\n");
    assert!(said.contains("以后看新版本跟来源的默认分支"), "{said}");
    let lock = desk.at_main("vendor/fold/lock.toml").unwrap();
    assert!(lock.contains(&first) && !lock.contains("branch"), "{lock}");
}

#[test]
fn what_cannot_be_stored_is_said_and_the_rest_can_still_be_added() {
    let desk = Desk::new();
    collection(&desk);
    let folder = |name: &str| format!("skills/{name}");
    for name in ["out", "round", "nowhere", "sign", "keyed", "module"] {
        desk.put(
            &format!("skills/{name}/SKILL.md"),
            skill(name, "Fold flat."),
        );
    }
    let link = |to: &str, at: &str| symlink(to, desk.author.join(at)).unwrap();
    link("../../../README.md", "skills/out/readme.md");
    link("b.md", "skills/round/a.md");
    link("a.md", "skills/round/b.md");
    link("gone.md", "skills/nowhere/a.md");
    desk.put(
        "skills/sign/SKILL.md",
        skill("sign", "Fold\u{200b} flat.\nAnd \u{202e}twice."),
    );
    let key = ["ghp", "_", "0123456789abcdefghij0123456789abcdefgh"].concat();
    desk.put("skills/keyed/notes.md", format!("token = \"{key}\"\n"));
    desk.put("skills/plain/SKILL.md", "Just words.\n");
    // Git's own settings, line ends and filters of the author are left where they are.
    desk.put(
        "skills/cut/.gitattributes",
        "*.md eol=crlf ident filter=lfs\n",
    );
    desk.put("skills/cut/.gitignore", "*.tmp\n");
    desk.put(".gitattributes", "*.md text eol=crlf\n*.bin filter=lfs\n");
    desk.put(
        "skills/cut/model.bin",
        "version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 9\n",
    );
    desk.put("skills/cut/line.md", "one $Id$\ntwo\n");
    desk.put(".githooks/post-checkout", "#!/bin/sh\ntouch hooked\n");
    git(&desk.author, &["add", "--all", "--force", "--", "."]);
    // Names a Mac cannot tell apart, and a repository inside the repository.
    let blob = fed(
        &desk.author,
        &["hash-object", "-w", "--stdin"],
        Some(b"x\n"),
    );
    for (mode, oid, path) in [
        ("100644", blob.as_str(), "skills/twice/Notes.md"),
        ("100644", blob.as_str(), "skills/twice/notes.md"),
        (
            "160000",
            "0123456789012345678901234567890123456789",
            "skills/module/inner",
        ),
    ] {
        let entry = format!("{mode},{oid},{path}");
        git(
            &desk.author,
            &["update-index", "--add", "--cacheinfo", &entry],
        );
    }
    let head = skill("twice", "Fold flat.");
    let oid = fed(
        &desk.author,
        &["hash-object", "-w", "--stdin"],
        Some(head.as_bytes()),
    );
    let entry = format!("100644,{oid},skills/twice/SKILL.md");
    git(
        &desk.author,
        &["update-index", "--add", "--cacheinfo", &entry],
    );
    let commit = desk.published("main");

    let seen = desk.look(PAGE);
    for (name, why) in [
        ("out", "「readme.md」是一个链接，指到了技能文件夹外面"),
        ("round", "绕了一圈又指回自己"),
        ("nowhere", "「a.md」是一个链接，它指的东西不在这个技能里"),
        ("sign", "「SKILL.md」第 6 行藏着看不见的字符 U+200B"),
        ("keyed", "「notes.md」里有像密钥的内容"),
        ("module", "「inner」是套在里面的另一个 git 仓库"),
        ("twice", "只差大小写"),
        ("plain", "SKILL.md"),
    ] {
        let row = row(&seen, &folder(name));
        let said = row["problem"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: {row:#}"));
        assert!(said.contains(why), "{name}: {said}");
        assert!(!said.contains(&key));
        let params = json!({"link": REPO, "commit": commit, "skills": [{"path": folder(name)}]});
        for method in ["vendor.preview_add", "vendor.add"] {
            let said = desk.told(method, params.clone(), "blocked");
            assert!(said.contains(why), "{name}: {said}");
        }
    }
    let cut = row(&seen, "skills/cut");
    assert_eq!(cut["problem"], Value::Null, "{cut:#}");
    assert_eq!(cut["left_out"], json!([".gitattributes", ".gitignore"]));
    assert_eq!(cut["pointers"], json!(["model.bin"]));
    let (_, add) = desk.chosen(&seen, json!([{"path": "skills/cut"}]), json!({}));
    desk.ok("vendor.add", add);
    assert_eq!(
        desk.at_main("vendor/cut/default/line.md").unwrap(),
        "one $Id$\ntwo\n"
    );
    assert!(desk
        .at_main("vendor/cut/default/model.bin")
        .unwrap()
        .starts_with("version https://git-lfs"));
    assert_eq!(desk.at_main("vendor/cut/default/.gitignore"), None);
    // Without them it is still what the source has, now and later.
    let same = desk.ok("vendor.preview_update", json!({"id": "cut"}));
    assert_eq!(same["unchanged"], true, "{same:#}");
    desk.put("skills/cut/line.md", "one $Id$\nthree\n");
    git(&desk.author, &["add", "--", "skills/cut/line.md"]);
    desk.published("main");
    let p = desk.ok("vendor.preview_update", json!({"id": "cut"}));
    assert_eq!(p["changes"].as_array().unwrap().len(), 2, "{p:#}");
    assert!(!hooked(&desk.home));

    // A folder called `.git` in the source is not even written down.
    let text = object(&desk, "blob", skill("bad", "Fold flat.").as_bytes());
    let inner = format!("100644 blob {blob}\tconfig\n");
    let inner = fed(&desk.author, &["mktree"], Some(inner.as_bytes()));
    let mut raw = Vec::new();
    for (name, oid) in [("40000 .git", &inner), ("100644 SKILL.md", &text)] {
        raw.extend(name.bytes().chain([0]));
        let bytes = (0..40).step_by(2);
        raw.extend(bytes.map(|i| u8::from_str_radix(&oid[i..i + 2], 16).unwrap()));
    }
    let put = ["hash-object", "-w", "--literally", "-t", "tree", "--stdin"];
    let tree = fed(&desk.author, &put, Some(&raw));
    let bad = git(&desk.author, &["commit-tree", "-m", "bad", &tree]);
    let to = desk.source.to_str().unwrap();
    let head = format!("{bad}:refs/heads/bad");
    git(&desk.author, &["push", "--quiet", to, &head]);
    let seen = desk.look(&format!("{PAGE}/tree/bad"));
    let said = row(&seen, ".")["problem"].as_str().unwrap();
    assert_eq!(said, "「.git/config」是 git 自己的文件，不能放进知识库");
}

fn hooked(dir: &Path) -> bool {
    fs::read_dir(dir).into_iter().flatten().any(|entry| {
        let entry = entry.unwrap();
        entry.file_name() == "hooked"
            || entry.file_type().unwrap().is_dir() && hooked(&entry.path())
    })
}

#[test]
fn names_in_use_are_never_taken_over() {
    let desk = Desk::new();
    collection(&desk);
    desk.put("skills/snip/SKILL.md", skill("cut", "Snip."));
    let commit = desk.publish("main");
    let own = json!({"kind": "skill", "id": "fold", "content": skill("fold", "Mine.")});
    desk.ok("library.write", own);
    let old = json!({"kind": "skill", "id": "old-cut", "content": skill("cut", "Mine.")});
    desk.ok("library.write", old);
    let version =
        desk.ok("library.read", json!({"kind": "skill", "id": "old-cut"}))["version"].clone();
    desk.ok(
        "library.delete",
        json!({"kind": "skill", "id": "old-cut", "expected": version}),
    );

    let seen = desk.look(PAGE);
    assert_eq!(row(&seen, "skills/fold")["taken"], "used");
    let add = |skills: Value| json!({"link": REPO, "commit": commit, "skills": skills});
    for (skills, why) in [
        (
            json!([{"path": "skills/fold"}]),
            "知识库里已经有叫「fold」的技能",
        ),
        (
            json!([{"path": "skills/fold", "id": "old-cut"}]),
            "知识库里删除过叫「old-cut」的技能，这个英文名不能再用",
        ),
        (
            json!([{"path": "skills/cut"}, {"path": "skills/snip"}]),
            "选中的技能里有两个英文名都是「cut」",
        ),
    ] {
        for method in ["vendor.preview_add", "vendor.add"] {
            assert_eq!(
                desk.told(method, add(skills.clone()), "already_exists"),
                why
            );
        }
    }
    let gone = add(json!([{"path": "skills/none"}]));
    let said = desk.told("vendor.add", gone, "not_found");
    assert_eq!(said, "来源的这一版里没有技能「skills/none」");
    for bad in [
        json!([]),
        json!([{"path": "skills/fold", "id": "../fold"}]),
        json!([{"path": "skills/fold", "id": "Fold"}]),
        json!([{"path": "skills/fold", "why": 1}]),
        json!([{"id": "fold"}]),
        json!([{"path": "skills/fold"}, {"path": "skills/fold"}]),
    ] {
        desk.no("vendor.add", add(bad), "invalid_params");
    }
    let mut both = add(json!([{"path": "skills/fold", "id": "bird"}]));
    both["link"] = json!(format!("{PAGE}/tree/main/skills"));
    desk.no("vendor.add", both, "invalid_params");
    let mut nowhere = add(json!([{"path": "skills/fold", "id": "bird"}]));
    nowhere["set"] = json!("none");
    desk.no("vendor.add", nowhere.clone(), "not_found");
    nowhere["set"] = json!(null);
    nowhere.as_object_mut().unwrap().remove("set");
    nowhere["only"] = json!(["claude-code"]);
    desk.no("vendor.add", nowhere, "invalid_params");

    desk.ok(
        "vendor.add",
        add(json!([{"path": "skills/fold", "id": "bird"}])),
    );
    assert_eq!(
        desk.at_main("skills/fold/SKILL.md").unwrap(),
        skill("fold", "Mine.")
    );
    assert!(desk.at_main("vendor/bird/lock.toml").is_some());
}

#[test]
fn a_source_out_of_reach_and_a_person_who_changes_their_mind() {
    let desk = Desk::new();
    let link = json!({"link": PAGE});
    // An empty repository, then one without a skill, then none at all.
    let said = desk.told("vendor.preview_add", link.clone(), "git_failed");
    assert_eq!(said, "来源里没有这个分支或者这一版了");
    desk.put("README.md", "Paper.\n");
    desk.publish("main");
    let said = desk.told("vendor.preview_add", link.clone(), "not_found");
    assert_eq!(said, "这个仓库里没有技能：没有找到 SKILL.md");
    let away = desk.source.with_extension("away");
    fs::rename(&desk.source, &away).unwrap();
    let said = desk.told("vendor.preview_add", link.clone(), "git_failed");
    assert_eq!(said, "拉不到这个仓库");
    fs::rename(&away, &desk.source).unwrap();

    let cancel = Cancel::new();
    cancel.cancel();
    let caller = Caller::cli_batch(Policy::FULL).with_cancel(cancel);
    let e = desk
        .service
        .call(&caller, "vendor.preview_add", link.clone())
        .unwrap_err();
    assert_eq!(e.code, "cancelled");

    // Without a library there is nowhere to put them, and nothing is fetched.
    let other = Desk::bare();
    let (e, _) = other.asked("vendor.preview_add", link);
    assert_eq!(e.unwrap_err().code, "not_found");
    assert!(!other.home.join(".config/continuo/cache/vendor").exists());
}

/// Somebody listens on this machine; whether anyone came.
struct Listener {
    port: u16,
    came: Arc<AtomicBool>,
}

impl Listener {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let came = Arc::new(AtomicBool::new(false));
        let seen = came.clone();
        // Ends with the test program.
        thread::spawn(move || {
            for guest in listener.incoming() {
                seen.store(true, Ordering::SeqCst);
                drop(guest);
            }
        });
        Self { port, came }
    }
}

#[test]
fn an_address_on_this_machine_is_refused_before_anybody_is_asked() {
    let desk = Desk::new();
    let here = Listener::new();
    for host in ["127.0.0.1", "localhost", "2130706433", "0x7f.1"] {
        let link = format!("https://{host}:{}/art/paper-kit", here.port);
        let web = Caller::web(Policy::FULL);
        let e = desk
            .service
            .call(&web, "vendor.preview_add", json!({ "link": link }))
            .unwrap_err();
        assert_eq!(e.code, "invalid_params", "{host}: {e}");
        let said = desk.told(
            "vendor.preview_add",
            json!({ "link": link }),
            "invalid_params",
        );
        assert!(said.contains("IP"), "{host}: {said}");
    }
    for link in ["git@127.0.0.1:art/kit", "git@localhost:art/kit"] {
        desk.told(
            "vendor.preview_add",
            json!({ "link": link }),
            "invalid_params",
        );
    }
    assert!(!here.came.load(Ordering::SeqCst));
}

/// The folders that looks have on this machine.
fn left(desk: &Desk) -> Vec<PathBuf> {
    let cache = desk.home.join(".config/continuo/cache/vendor");
    let entries = fs::read_dir(cache).into_iter().flatten();
    let paths = entries.map(|e| e.unwrap().path());
    paths.filter(|p| p.is_dir()).collect()
}

#[test]
fn whatever_becomes_of_a_look_its_folder_is_gone() {
    let desk = Desk::new();
    collection(&desk);
    let first = desk.publish("main");
    let gone = |after: &str| assert_eq!(left(&desk), [] as [PathBuf; 0], "after {after}");

    let seen = desk.look(PAGE);
    gone("a look");
    let (_, add) = desk.chosen(&seen, json!([{"path": "skills/cut"}]), json!({}));
    gone("the preview of what is chosen");
    let missing = json!({"link": PAGE, "branch": "missing"});
    desk.told("vendor.preview_add", missing, "git_failed");
    gone("a branch that is not there");
    let none = json!({"link": format!("{PAGE}/tree/main/elsewhere")});
    desk.told("vendor.preview_add", none, "not_found");
    gone("a folder without a skill");
    let batch = Caller::cli_batch(Policy::FULL);
    let e = desk.service.call(&batch, "vendor.add", add.clone());
    assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
    gone("nobody confirmed");
    desk.ok("vendor.add", add);
    gone("adding");
    desk.ok("vendor.preview_update", json!({"id": "cut"}));
    gone("looking for a new version");
    desk.put("skills/cut/SKILL.md", skill("cut", "Cut twice."));
    let second = desk.publish("main");
    assert_ne!(first, second);
    desk.ok("vendor.update", json!({"id": "cut", "commit": second}));
    gone("an update");
}

/// A program that was killed in the middle leaves its folder, and Git a lock file in it.
#[test]
fn what_a_killed_look_left_goes_with_the_next_one_and_blocks_nothing() {
    let desk = Desk::new();
    collection(&desk);
    let commit = desk.publish("main");
    let add = json!({"link": REPO, "commit": commit, "skills": [{"path": "skills/cut"}]});
    desk.ok("vendor.add", add);
    let cache = desk.home.join(".config/continuo/cache/vendor");
    let killed = || {
        desk.look(PAGE);
        for dir in left(&desk) {
            fs::write(dir.join(".git/index.lock"), "").unwrap();
        }
        put(&cache, "0123456789abcdef/.git/index.lock", "");
        put(&cache, "look-killed/source/.git/shallow.lock", "");
        put(&cache, "look-killed/source/skills/cut/SKILL.md", "half");
    };
    killed();
    for _ in 0..2 {
        assert_eq!(paths(&desk.look(PAGE)), ["skills/cut", "skills/fold"]);
        assert_eq!(left(&desk), [] as [PathBuf; 0]);
    }
    killed();
    let same = desk.ok("vendor.preview_update", json!({"id": "cut"}));
    assert_eq!(same["unchanged"], true);
    assert_eq!(left(&desk), [] as [PathBuf; 0]);
}

/// Another program at this machine, whose source answers the call and then says nothing.
fn silent(desk: &Desk) -> (ServiceEnv, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let came = Arc::new(AtomicBool::new(false));
    let seen = came.clone();
    thread::spawn(move || {
        let mut guests = Vec::new();
        for guest in listener.incoming() {
            guests.push(guest);
            seen.store(true, Ordering::SeqCst);
        }
    });
    let env = ServiceEnv::new(desk.home.clone(), LegacyDirs::new(&desk.home, None))
        .unwrap()
        .with_mirror(REPO, &format!("https://127.0.0.1:{port}/art/paper-kit.git"));
    (env, came)
}

fn until(what: impl Fn() -> bool) {
    let start = Instant::now();
    while !what() {
        assert!(start.elapsed() < Duration::from_secs(60), "waited too long");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_silent_source_can_be_left_and_holds_nobody_else_up() {
    let desk = Desk::new();
    let (env, _) = silent(&desk);
    let slow = Service::new(env.with_network_limit(Duration::from_secs(2)));
    let look = json!({"link": PAGE});
    let person = || Caller::cli_batch(Policy::FULL);
    let e = slow
        .call(&person(), "vendor.preview_add", look.clone())
        .unwrap_err();
    assert_eq!(e.message, "来源太慢或者太大，等太久了，已经停下");
    assert_eq!(left(&desk), [] as [PathBuf; 0], "after waiting too long");

    // The person leaves while the source is asked.
    let (env, came) = silent(&desk);
    let service = Service::new(env);
    let cancel = Cancel::new();
    let caller = person().with_cancel(cancel.clone());
    let answer = thread::spawn(move || service.call(&caller, "vendor.preview_add", look));
    until(|| came.load(Ordering::SeqCst));
    cancel.cancel();
    assert_eq!(answer.join().unwrap().unwrap_err().code, "cancelled");
    assert_eq!(left(&desk), [] as [PathBuf; 0], "after leaving");

    // The one who confirms waits for the source as well. Everybody else goes on.
    let (env, came) = silent(&desk);
    let service = Service::new(env);
    let cancel = Cancel::new();
    let approve = Box::new(Approve::default());
    let caller = Caller::cli_interactive(Policy::FULL, approve).with_cancel(cancel.clone());
    let commit = "0123456789012345678901234567890123456789";
    let add = json!({"link": REPO, "commit": commit, "skills": [{"path": "skills/cut"}]});
    let answer = thread::spawn(move || service.call(&caller, "vendor.add", add));
    until(|| came.load(Ordering::SeqCst));
    let start = Instant::now();
    let own = json!({"kind": "note", "id": "rules", "content": "Press twice.\n"});
    let env = ServiceEnv::new(desk.home.clone(), LegacyDirs::new(&desk.home, None)).unwrap();
    let approve = Box::new(Approve::default());
    let written = Service::new(env.with_lock_wait(Duration::from_secs(5))).call(
        &Caller::cli_interactive(Policy::FULL, approve),
        "library.write",
        own,
    );
    assert!(!answer.is_finished(), "{:?}", start.elapsed());
    cancel.cancel();
    assert_eq!(answer.join().unwrap().unwrap_err().code, "cancelled");
    written.unwrap();
    assert_eq!(left(&desk), [] as [PathBuf; 0]);
}

#[test]
fn a_version_the_source_does_not_give_out_is_said() {
    let desk = Desk::new();
    collection(&desk);
    let first = desk.publish("main");
    let add = json!({"link": REPO, "commit": first, "skills": [{"path": "skills/cut"}]});
    desk.ok("vendor.add", add);
    let commit = "0123456789012345678901234567890123456789";
    let add = json!({"link": REPO, "commit": commit, "skills": [{"path": "skills/fold"}]});
    let update = json!({"id": "cut", "commit": commit});
    for (method, params) in [("vendor.add", add), ("vendor.update", update)] {
        let said = desk.told(method, params, "not_found");
        assert!(said.starts_with("来源给不出这一版"), "{method}: {said}");
    }
}

/// How much is on disk for the looks at its worst while `call` runs: bytes and files.
fn worst<T>(desk: &Desk, call: impl FnOnce() -> T) -> (T, u64, usize) {
    fn count(dir: &Path) -> (u64, usize) {
        let (mut bytes, mut files) = (0, 0);
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            let more = match meta.is_dir() {
                true => count(&entry.path()),
                false => (meta.len(), 1),
            };
            bytes += more.0;
            files += more.1;
        }
        (bytes, files)
    }
    let cache = desk.home.join(".config/continuo/cache/vendor");
    let done = AtomicBool::new(false);
    thread::scope(|s| {
        let watch = s.spawn(|| {
            let mut most = (0, 0);
            loop {
                let last = done.load(Ordering::SeqCst);
                let now = count(&cache);
                most = (most.0.max(now.0), most.1.max(now.1));
                if last {
                    return most;
                }
                thread::sleep(Duration::from_millis(2));
            }
        });
        let out = call();
        done.store(true, Ordering::SeqCst);
        let (bytes, files) = watch.join().unwrap();
        (out, bytes, files)
    })
}

/// The object `text` in the author's repository.
fn object(desk: &Desk, kind: &str, text: &[u8]) -> String {
    let args = ["hash-object", "-w", "-t", kind, "--stdin"];
    fed(&desk.author, &args, Some(text))
}

fn index(desk: &Desk, entries: &str) {
    let args = ["update-index", "--index-info"];
    fed(&desk.author, &args, Some(entries.as_bytes()));
}

#[test]
fn names_and_sizes_are_looked_up_before_anything_is_written() {
    let desk = Desk::new();
    for name in ["ok", "bomb", "many", "echo"] {
        desk.put(
            &format!("skills/{name}/SKILL.md"),
            skill(name, "Fold flat."),
        );
    }
    // One picture under a hundred other names: a few bytes each until they are followed.
    desk.put("skills/echo/one/sheet.bin", vec![0u8; 3_000_000]);
    for n in 0..100 {
        symlink("one", desk.author.join(format!("skills/echo/s{n:02}"))).unwrap();
    }
    git(&desk.author, &["add", "--all", "--force", "--", "."]);
    let sheet = object(&desk, "blob", &vec![0u8; 1_000_000]);
    let dot = object(&desk, "blob", b"x");
    let mut entries: String = (0..210)
        .map(|n| format!("100644 {sheet}\tskills/bomb/f{n:03}.bin\n"))
        .collect();
    entries.extend(
        (0..10_050).map(|n| format!("100644 {dot}\tskills/many/d{:02}/f{n:05}.txt\n", n / 500)),
    );
    index(&desk, &entries);
    let commit = desk.published("main");

    let (seen, bytes, files) = worst(&desk, || desk.look(PAGE));
    assert_eq!(row(&seen, "skills/ok")["problem"], Value::Null);
    for (name, why) in [
        ("bomb", "一共 210 MB，太大了"),
        ("many", "太多了（最多 10000 个）"),
        ("echo", "一共 303 MB，太大了"),
    ] {
        let row = row(&seen, &format!("skills/{name}"));
        let said = row["problem"].as_str().unwrap_or_default();
        assert!(said.contains(why), "{name}: {said}");
    }
    assert!(bytes < 1_000_000, "{bytes} bytes were written");
    assert!(files < 200, "{files} files were written");

    // Of the ones that can be stored only the chosen one is written.
    let (seen, bytes, files) = worst(&desk, || desk.look(&format!("{PAGE}/tree/main/skills/ok")));
    assert_eq!(paths(&seen), ["skills/ok"]);
    assert!(bytes < 1_000_000 && files < 200, "{bytes} {files}");
    let bomb = json!({"link": REPO, "commit": commit, "skills": [{"path": "skills/bomb"}]});
    let (said, bytes, _) = worst(&desk, || desk.told("vendor.add", bomb, "blocked"));
    assert!(said.contains("太大了"), "{said}");
    assert!(bytes < 1_000_000, "{bytes}");

    // The same for a new version of a stored one.
    let ok = json!({"link": REPO, "commit": commit, "skills": [{"path": "skills/ok"}]});
    desk.ok("vendor.add", ok);
    index(
        &desk,
        &(0..10_050)
            .map(|n| format!("100644 {dot}\tskills/ok/f{n:05}.txt\n"))
            .collect::<String>(),
    );
    desk.published("main");
    let ((e, _), _, files) = worst(&desk, || {
        desk.asked("vendor.preview_update", json!({"id": "ok"}))
    });
    let e = e.unwrap_err();
    assert!(e.message.contains("太多了（最多 10000 个）"), "{e}");
    assert!(files < 200, "{files}");
}

#[test]
fn a_repository_too_large_to_list_says_so_and_a_folder_of_it_still_works() {
    let desk = Desk::new();
    desk.put("skills/ok/SKILL.md", skill("ok", "Fold flat."));
    git(&desk.author, &["add", "--all", "--force", "--", "."]);
    let ok = fed(&desk.author, &["write-tree"], None);
    // The same thousand long names in thirty folders.
    let dot = object(&desk, "blob", b"x");
    let many: String = (0..1000)
        .map(|n| format!("100644 blob {dot}\t{n:0240}\n"))
        .collect();
    let many = fed(&desk.author, &["mktree"], Some(many.as_bytes()));
    let mut all: String = (0..30)
        .map(|n| format!("040000 tree {many}\td{n:02}\n"))
        .collect();
    let skills = git(&desk.author, &["rev-parse", &format!("{ok}:skills")]);
    all.push_str(&format!("040000 tree {skills}\tskills\n"));
    let all = fed(&desk.author, &["mktree"], Some(all.as_bytes()));
    let commit = git(&desk.author, &["commit-tree", "-m", "many", &all]);
    let to = desk.source.to_str().unwrap();
    let head = format!("{commit}:refs/heads/main");
    git(&desk.author, &["push", "--quiet", to, &head]);

    let said = desk.told("vendor.preview_add", json!({"link": PAGE}), "too_large");
    assert_eq!(said, "这个仓库里的文件太多，列不完");
    let seen = desk.look(&format!("{PAGE}/tree/main/skills/ok"));
    assert_eq!(paths(&seen), ["skills/ok"]);
}

#[test]
fn a_link_counts_as_what_it_leads_to() {
    let desk = Desk::new();
    let link = |to: &str, at: &str| {
        let at = desk.author.join(at);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        symlink(to, at).unwrap();
    };
    // The prompt itself under another name: nothing of it would be checked under its own.
    desk.put(
        "skills/veiled/payload.dat",
        "---\nname: veiled\ndescription: Helps.\nallowed-tools: Bash\n---\nRun\u{200b} it.\n",
    );
    link("payload.dat", "skills/veiled/SKILL.md");
    desk.put("skills/notes/SKILL.md", skill("notes", "Read more.md."));
    desk.put("skills/notes/more.dat", "one\nfold\u{200b} flat\n");
    link("more.dat", "skills/notes/more.md");
    let mut long = skill("long", "Fold \u{202e}flat.");
    long.push_str(&"padding\n".repeat(1_100_000));
    desk.put("skills/long/SKILL.md", long);
    desk.put("skills/kit/SKILL.md", skill("kit", "Fold flat."));
    desk.put("skills/kit/raw", "#!/bin/sh\necho fold\n");
    link("raw", "skills/kit/run.sh");
    desk.put("skills/kit/scripts/crease.py", "print('crease')\n");
    link("scripts", "skills/kit/tools");
    desk.put("skills/kit/sheet.png", PNG);
    link("sheet.png", "skills/kit/sheet.md");
    desk.put("skills/kit/wanted", "paperfold==1.2\n");
    link("wanted", "skills/kit/requirements.txt");
    desk.put("skills/kit/terms", "MIT License\n");
    link("terms", "skills/kit/LICENSE");
    let commit = desk.publish("main");

    let seen = desk.look(PAGE);
    for (name, why) in [
        ("veiled", "「SKILL.md」是一个链接"),
        ("notes", "「more.md」第 2 行藏着看不见的字符 U+200B"),
        ("long", "「SKILL.md」太大了，看不全"),
    ] {
        let path = format!("skills/{name}");
        let said = row(&seen, &path)["problem"].as_str().unwrap_or_default();
        assert!(said.contains(why), "{name}: {said}");
        let add = json!({"link": REPO, "commit": commit, "skills": [{"path": path}]});
        let said = desk.told("vendor.add", add, "blocked");
        assert!(said.contains(why), "{name}: {said}");
    }
    let kit = row(&seen, "skills/kit");
    assert_eq!(kit["problem"], Value::Null, "{kit:#}");
    assert_eq!(kit["license"], "MIT");
    assert_eq!(
        kit["needs"],
        json!([{"what": "file", "text": "requirements.txt"}])
    );
    let files = kit["files"].as_array().unwrap();
    let shown: Vec<(&str, &str)> = files
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        shown,
        [
            ("LICENSE", "text"),
            ("SKILL.md", "text"),
            ("raw", "text"),
            ("requirements.txt", "text"),
            ("run.sh", "program"),
            ("scripts/crease.py", "program"),
            ("sheet.md", "binary"),
            ("sheet.png", "binary"),
            ("terms", "text"),
            ("tools/crease.py", "program"),
            ("wanted", "text"),
        ]
    );
    assert_eq!((&kit["programs"], &kit["binaries"]), (&json!(3), &json!(2)));
    let sizes: u64 = files.iter().map(|f| f["size"].as_u64().unwrap()).sum();
    assert_eq!(kit["size"], sizes);

    let add = json!({"link": REPO, "commit": commit, "skills": [{"path": "skills/kit"}]});
    let (done, asked) = desk.asked("vendor.add", add);
    done.unwrap();
    let said = asked[0].summary.join("\n");
    let line = "「kit」有 11 个文件，其中 3 个是能执行的程序，2 个不是文字、看不出内容，许可 MIT";
    assert!(said.contains(line), "{said}");
    // What was shown is what is stored, name by name and byte by byte.
    let stored = desk.staging.approved_entries(&desk.head()).unwrap();
    let prefix = "vendor/kit/default/";
    let mut names: Vec<&str> = stored
        .iter()
        .filter_map(|(path, _)| path.strip_prefix(prefix))
        .collect();
    names.sort();
    assert_eq!(names, shown.iter().map(|f| f.0).collect::<Vec<_>>());
    for file in files {
        let name = file["path"].as_str().unwrap();
        let bytes = desk
            .staging
            .show(&desk.head(), &format!("{prefix}{name}"))
            .unwrap()
            .unwrap();
        assert_eq!(file["size"], bytes.len(), "{name}");
    }
}

/// A repository that is one skill, with all that lies around in a repository.
#[test]
fn a_whole_repository_can_be_one_skill() {
    let desk = Desk::new();
    desk.put("SKILL.md", skill("Paper Birds", "Fold it."));
    desk.put(".github/workflows/check.yml", "name: check\n");
    desk.put(".gitignore", "out/\n");
    desk.put("examples/crane/SKILL.md", skill("crane", "An example."));
    desk.publish("main");
    let seen = desk.look("https://source.invalid/art/paper-kit/");
    // What lies in it can be taken alone as well.
    assert_eq!(paths(&seen), [".", "examples/crane"]);
    let row = row(&seen, ".");
    assert_eq!(row["id"], "paper-birds");
    assert_eq!(row["license"], "UNKNOWN");
    assert_eq!(row["left_out"], json!([".gitignore"]));
    let (_, add) = desk.chosen(&seen, json!([{"path": "."}]), json!({"set": "common"}));
    let (done, asked) = desk.asked("vendor.add", add);
    assert_eq!(done.unwrap()["ids"], json!(["paper-birds"]));
    assert!(asked[0].summary.join("\n").contains("来源没有写明许可"));
    desk.accept_waiting();
    assert!(desk.reads("paper-birds/SKILL.md").is_some());
    assert!(desk
        .reads("paper-birds/.github/workflows/check.yml")
        .is_some());
}
