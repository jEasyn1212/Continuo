//! Commits of the private repository that were wrong and are not any more. A few kinds may be
//! passed over, once the newest version is right and the person at each machine agrees; nothing
//! else that is wrong in the history ever is, and then the error says what a person can do.
use super::{
    bad_note::{web, web_files, File},
    *,
};

const COMMON: &str = "sets/common.toml";
const LAYOUT: &str = "layouts/default.toml";
const MISSING: &str = "always = [\"claude-code-instructions\", \"rug\"]\n";
const RIGHT: &str = "always = [\"claude-code-instructions\"]\n";
const TYPO: &str = "always = [\"claude-code-instructions\"\n";
const CONNECTION: &str = "transport = \"http\"\nurl = \"https://desk.invalid/mcp\"\n";
const DESK: &str = "# Desk\n\nKeep it clear.\n";

fn skip() -> Value {
    json!({"action": "skip_history"})
}

fn details(e: &continuo_core::Error) -> &Value {
    e.details.as_ref().unwrap_or_else(|| panic!("{e}"))
}

/// The kinds and places an error lists.
fn places(rows: &Value) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or("-").to_owned();
    (rows.as_array().unwrap().iter())
        .map(|row| (text(&row["kind"]), text(&row["path"])))
        .collect()
}

impl Device {
    fn stops(&self) -> continuo_core::Error {
        let had = (self.head(), self.instructions());
        let e = self.timed().unwrap_err();
        assert_eq!((self.head(), self.instructions()), had);
        e
    }

    /// The round stops because the person was not asked yet; the places.
    fn asks(&self) -> Vec<(String, String)> {
        let e = self.stops();
        let d = details(&e);
        assert_eq!(
            (&d["reason"], &d["now"], &d["next"], &d["action"]),
            (
                &json!("history_slip"),
                &json!(false),
                &json!("sync.repair"),
                &json!("skip_history")
            ),
            "{e} {d:#}"
        );
        places(&d["slips"])
    }

    /// Runs `during` while the question is on the screen, and agrees.
    fn skip_while(&self, during: impl Fn() + Send + Sync + 'static) -> Result<Value> {
        struct Meanwhile<F>(F);
        impl<F: Fn() + Send + Sync> LocalConfirmer for Meanwhile<F> {
            fn confirm(&self, r: &ConfirmationRequest) -> Decision {
                (self.0)();
                continuo_core::v2::contract::owner::testing::approve(r)
            }
        }
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Meanwhile(during)));
        self.svc.call(&caller, "sync.repair", skip())
    }
}

fn move_main(a: &Device, to: &str) {
    git(&a.remote(), &["update-ref", "refs/heads/main", to], None);
}

/// Every kind there is, each put right by the next commit.
fn wrong_and_right(a: &Device) -> usize {
    web(a, &[("notes/desk.md", Some(DESK))]);
    let marker = format!("id = \"desk\"\nprevious = \"{}\"\n", "0".repeat(64));
    let steps: [(&str, Option<&str>, Option<&str>); 4] = [
        (COMMON, Some(TYPO), Some(RIGHT)),
        (COMMON, Some(MISSING), Some(RIGHT)),
        ("notes/desk.md", None, Some(DESK)),
        ("deleted/notes/rug.toml", Some("id = \"mat\"\n"), None),
    ];
    for (path, wrong, right) in steps {
        web(a, &[(path, wrong)]);
        web(a, &[(path, right)]);
    }
    // A deletion marker somebody wrote by hand, with a digest of nothing.
    let deletion = [
        ("notes/desk.md", None),
        ("deleted/notes/desk.toml", Some(marker.as_str())),
    ];
    web(a, &deletion);
    steps.len() + 1
}

#[test]
fn what_was_wrong_once_is_passed_over_after_one_question_at_each_machine() {
    let (a, b) = Device::sync_pair();
    // This machine has something to publish as well.
    b.reviewed("notes/lamp.md", "# Lamp\n");
    let count = wrong_and_right(&a);
    for d in [&b, &a] {
        let asked = d.asks();
        let expected = [
            ("set", COMMON),
            ("set", COMMON),
            ("removed", "notes/desk"),
            ("marker", "deleted/notes/rug.toml"),
            ("digest", "deleted/notes/desk.toml"),
        ]
        .map(|(kind, path)| (kind.to_owned(), path.to_owned()));
        let mut sorted = asked.clone();
        sorted.sort();
        let mut wanted = expected.to_vec();
        wanted.sort();
        assert_eq!(sorted, wanted);
        d.deny("sync.repair", skip());
        assert_eq!(d.asks(), asked);

        let review = Review::default();
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(review.clone()));
        let done = d.svc.call(&caller, "sync.repair", skip()).unwrap();
        assert_eq!(
            (&done["skipped"], &done["next"]),
            (&json!(count), &json!("sync.run"))
        );
        let summary = review.0.lock().unwrap().join("\n");
        for words in [
            "分组「common」第 ",
            "分组「common」用到的笔记「rug」不在库里",
            "笔记「desk」被直接删掉了",
            "笔记「rug」的删除标记",
            "笔记「desk」的删除标记里的摘要",
            "没有经过 Continuo",
            " 年 ",
            "只对这台电脑",
        ] {
            assert!(summary.contains(words), "{words}: {summary}");
        }
        assert!(!summary.contains(&a.published()), "{summary}");
        assert!(review.1.lock().unwrap().join("\n").contains(&a.published()));

        // From here on nothing asks, nor does a check of the whole history.
        d.timed().unwrap();
        d.timed().unwrap();
        assert_eq!(d.head(), a.published());
        d.ok("sync.repair", json!({"action": "review_main"}));
        let e = d.call("sync.repair", skip()).unwrap_err();
        assert_eq!(e.code, "not_found", "{e}");
        assert!(d.s.show(&d.head(), "notes/lamp.md").unwrap().is_some());
    }
}

/// While the newest version still has it there is nothing to agree to: somebody has to correct
/// it, and the error says what, since when, and how.
#[test]
fn as_long_as_the_newest_version_is_wrong_everything_waits() {
    let (a, b) = Device::sync_pair();
    web(&a, &[("notes/desk.md", Some(DESK))]);
    b.timed().unwrap();
    let cases = [
        (COMMON, Some(TYPO), Some(RIGHT), COMMON, "改对"),
        (
            "notes/desk.md",
            None,
            Some(DESK),
            "notes/desk",
            "到 Continuo 里删",
        ),
    ];
    for (path, wrong, right, place, fix) in cases {
        let bad = web(&a, &[(path, wrong)]);
        web(&a, &[(PAPER, Some(UPDATED))]);
        for e in [b.stops(), b.call("sync.repair", skip()).unwrap_err()] {
            let d = details(&e);
            assert_eq!(e.code, "scan_rejected");
            assert_eq!(
                (&d["reason"], &d["now"], &d["action"]),
                (&json!("history_slip"), &json!(true), &Value::Null)
            );
            let row = &d["slips"][0];
            assert_eq!(
                (&row["path"], &row["commit"], &row["outside"]),
                (&json!(place), &json!(bad), &json!(true))
            );
            assert!(e.message.contains(fix), "{e}");
            assert!(!e.message.contains(&bad), "{e}");
        }
        web(&a, &[(path, right), (PAPER, Some(RULES))]);
        assert_eq!(b.asks().len(), 1);
        b.ok("sync.repair", skip());
        b.timed().unwrap();
        assert_eq!(b.head(), a.published());
    }
}

/// The commit with the slip is checked for all the rest like any other, also where the file
/// itself cannot be read as a whole.
#[test]
fn a_slip_hides_nothing_from_the_other_checks() {
    let (a, b) = Device::sync_pair();
    let token = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    let header = git(&a.remote(), &["show", "main:continuo.toml"], None);
    let own = header.split("repo_id").nth(1).unwrap();
    let own = own.split('"').nth(1).unwrap();
    let other = header.replace(own, "0b0f5c1e-6f0a-4a53-9a55-0d6f0c5e9a11");
    let noted = format!("Ink with {token}\n");
    let in_set = format!("always = [\"{token}\"\n");
    let connection = |line: &str| format!("transport = \"http\"\n{line}\nurl = \n");
    let quoted = connection("headers = { \"X-Api-Key\" = \"quokka\" }");
    let bare_key = connection("API_TOKEN quokka");
    let account = "transport = \"http\"\nurl = \"https://me:quokka@desk.invalid/mcp\n".to_owned();
    let home = "[[targets]]\nid = \"desk\"\nhome = \"/Users/easel/desk\n".to_owned();
    let elsewhere = "vars = { desk = \"/opt/quokka\" \n".to_owned();
    let text = "100644";
    let cases: [(&str, &str, &str, &[u8], &str); 23] = [
        (
            "a credential in the set",
            COMMON,
            text,
            in_set.as_bytes(),
            "secret_value",
        ),
        (
            "a path in the set",
            COMMON,
            text,
            b"always = [\n# /Users/easel/desk\n",
            "absolute_path",
        ),
        (
            "a credential in a marker",
            "deleted/notes/lamp.toml",
            text,
            in_set.as_bytes(),
            "secret_value",
        ),
        (
            "a mark on a secret",
            "deleted/secrets/lamp.toml",
            text,
            b"id = \"mat\"\n",
            "invalid_format_v1",
        ),
        (
            "a credential",
            PAPER,
            text,
            noted.as_bytes(),
            "secret_value",
        ),
        (
            "a path",
            PAPER,
            text,
            b"See /Users/easel/desk.\n",
            "absolute_path",
        ),
        ("a link", PAPER, "120000", b"../continuo.toml", "symlink"),
        (
            "a program",
            PAPER,
            "100755",
            b"# Ink\n",
            "unexpected_executable",
        ),
        ("a binary", PAPER, text, b"\x7fELF\0\0", "unreviewed_binary"),
        (
            "a stray file",
            "desk/quokka.txt",
            text,
            b"ink\n",
            "unknown_path",
        ),
        (
            "Git's own",
            "skills/desk/.gitattributes",
            text,
            b"* text\n",
            "git_metadata",
        ),
        (
            "no cipher",
            "secrets/lamp.age",
            text,
            b"ink\n",
            "invalid_ciphertext",
        ),
        (
            "a cipher nobody listed",
            "secrets/lamp.age",
            text,
            b"age-encryption.org/v1\n-> X25519 a\nb\n--- c\n",
            "invalid_format_v1",
        ),
        (
            "recipients",
            "secrets/recipients.toml",
            text,
            b"generation = 1\n",
            "invalid_format_v1",
        ),
        (
            "a lock",
            "vendor/lamp/lock.toml",
            text,
            b"id = \"lamp\"\n",
            "invalid_format_v1",
        ),
        (
            "a review record",
            "skills.d/lamp.toml",
            text,
            b"quokka = 1\n",
            "invalid_format_v1",
        ),
        (
            "an adapter",
            "adapters/lamp.toml",
            text,
            b"id = 3\n",
            "invalid_format_v1",
        ),
        (
            "another library",
            "continuo.toml",
            text,
            other.as_bytes(),
            "repo_mismatch",
        ),
        (
            "a key",
            SERVER,
            text,
            quoted.as_bytes(),
            "invalid_format_v1",
        ),
        (
            "a bare key",
            SERVER,
            text,
            bare_key.as_bytes(),
            "invalid_format_v1",
        ),
        (
            "an account",
            SERVER,
            text,
            account.as_bytes(),
            "secret_value",
        ),
        (
            "a home",
            "layouts/desk.toml",
            text,
            home.as_bytes(),
            "absolute_path",
        ),
        (
            "a directory",
            "layouts/desk.toml",
            text,
            elsewhere.as_bytes(),
            "invalid_format_v1",
        ),
    ];
    let before = web(&a, &[("notes/desk.md", Some(DESK))]);
    for (what, path, mode, bytes, rule) in cases {
        let mut files: Vec<File> = vec![(COMMON, Some((text, TYPO.as_bytes())))];
        files.push((path, Some((mode, bytes))));
        let bad = web_files(&a, &files, "Update");
        // Everything is right again in the newest version.
        let was = match path {
            PAPER => Some(RULES.to_owned()),
            COMMON => Some(RIGHT.to_owned()),
            "continuo.toml" => Some(header.clone() + "\n"),
            _ => None,
        };
        let right = [
            (COMMON, Some((text, RIGHT.as_bytes()))),
            (path, was.as_deref().map(|w| (text, w.as_bytes()))),
        ];
        web_files(&a, &right, "Put it right");
        for e in [b.stops(), b.call("sync.repair", skip()).unwrap_err()] {
            let d = details(&e);
            assert_eq!(d["reason"], "history_refused", "{what}: {e} {d:#}");
            let row = &d["refused"][0];
            assert_eq!(
                (&row["rule"], &row["commit"]),
                (&json!(rule), &json!(bad)),
                "{what}"
            );
            assert_eq!(d["back"]["commit"], before, "{what}");
            assert!(e.message.contains("退回到"), "{what}: {e}");
            assert_eq!(
                rule == "secret_value" || path == SERVER,
                e.message.contains("作废"),
                "{what}: {e}"
            );
            let shown = format!("{e:?}");
            for hidden in [token.as_str(), "quokka", "easel"] {
                assert!(!shown.contains(hidden), "{what}: {shown}");
            }
        }
        move_main(&a, &before);
    }
    let bad = web_files(&a, &[(COMMON, Some((text, TYPO.as_bytes())))], &noted);
    web(&a, &[(COMMON, Some(RIGHT))]);
    let e = b.stops();
    assert_eq!(details(&e)["refused"][0]["commit"], bad);
    assert_eq!(details(&e)["refused"][0]["path"], Value::Null);
    assert!(e.message.contains("一次提交的说明文字"), "{e}");
    // What the error says to do is a way on.
    move_main(&a, &before);
    b.timed().unwrap();
    assert_eq!(b.head(), before);
}

/// Connections and layouts may hold a credential or a path of one machine in ways nobody finds
/// line by line. They stop the history, whatever is wrong with them and however right they are now.
#[test]
fn a_connection_or_a_layout_is_never_passed_over() {
    let (a, b) = Device::sync_pair();
    let stdio = |rest: &str| format!("transport = \"stdio\"\ncommand = \"node\"\n[env]\n{rest}\n");
    let http = |url: &str| format!("transport = \"http\"\nurl = {url}\n");
    let bearer = http("\"https://desk.invalid/mcp\"")
        + "[headers]\nAuthorization = \"Bearer ${secret:kite} my-quokka-token-2026\"\n";
    let home = "[[targets]]\nid = \"claude-code\"\nagent = \"claude-code\"\nhome = \"\"\"\n/opt/quokka/claude\n\"\"\"\n";
    let layout = git(&a.remote(), &["show", &format!("main:{LAYOUT}")], None) + "\n";
    let desk = "mcp/desk.toml";
    let cases = [
        (desk, stdio("API_TOKEN = \"${secret:kite} myquokka\"")),
        (
            desk,
            stdio("API_TOKEN = \"${secret:kite} myquokka\"").replace("\"node\"", ""),
        ),
        (desk, stdio("API_TOKEN = \"${secret:kite},myquokka\"")),
        (desk, stdio("API_TOKEN = \"${secret:kite}#myquokka\"")),
        (desk, bearer),
        (desk, stdio("\"API_\\u004BEY\" = \"myquokka\"")),
        (
            desk,
            http("\"https://desk.invalid/mcp?token=${secret:kite} myquokka\""),
        ),
        (
            desk,
            http("\"https://desk.invalid/mcp?api_\\u006Bey=myquokka\""),
        ),
        (
            desk,
            http("\"\"\"https://\\\nme:quokka@desk.invalid/mcp\"\"\""),
        ),
        (LAYOUT, home.to_owned()),
        // And where nothing of the kind is to be seen.
        (desk, "transport = http\n".to_owned()),
        (desk, http("\"desk\"")),
        (LAYOUT, "targets = 3\n".to_owned()),
    ];
    let before = web(&a, &[(desk, Some(CONNECTION))]);
    for (path, wrong) in cases {
        let bad = web(&a, &[(path, Some(&wrong))]);
        let right = if path == LAYOUT {
            layout.as_str()
        } else {
            CONNECTION
        };
        web(&a, &[(path, Some(right))]);
        let new = Device::new();
        let join = json!({"device": "chalk", "repo": "~/library", "remote": a.remote()});
        for e in [
            b.stops(),
            b.call("sync.repair", skip()).unwrap_err(),
            new.call("repo.join", join).unwrap_err(),
        ] {
            let d = details(&e);
            assert_eq!(d["reason"], "history_refused", "{wrong}: {e} {d:#}");
            assert_eq!(d["action"], Value::Null);
            assert_eq!(
                (&d["refused"][0]["path"], &d["refused"][0]["commit"]),
                (&json!(path), &json!(bad)),
                "{wrong}"
            );
            assert_eq!(d["back"]["commit"], before, "{wrong}");
            assert!(e.message.contains("退回到"), "{e}");
            assert_eq!(e.message.contains("作废"), path == desk, "{e}");
            assert!(!format!("{e:?}").contains("quokka"), "{e:?}");
        }
        assert!(!new.root().exists());
        move_main(&a, &before);
    }
    b.timed().unwrap();
    assert_eq!(b.head(), before);
}

/// The answer is about the places on the screen and the version that was the newest then.
#[test]
fn an_answer_ends_with_the_version_it_was_given_for() {
    let (a, b) = Device::sync_pair();
    let bad = web(&a, &[(COMMON, Some(TYPO))]);
    web(&a, &[(COMMON, Some(RIGHT))]);
    assert_eq!(b.asks().len(), 1);
    let remote = a.remote();
    let to = {
        let remote = remote.clone();
        move |to: &str| {
            let old = git(&remote, &["rev-parse", "main"], None);
            git(&remote, &["update-ref", "refs/heads/main", to, &old], None);
        }
    };
    let tip = a.published();
    // Somebody publishes more while the question is on the screen.
    let more = web(&a, &[(PAPER, Some(UPDATED))]);
    move_main(&a, &tip);
    let (go, target) = (to.clone(), more.clone());
    let e = b.skip_while(move || go(&target)).unwrap_err();
    assert_eq!(e.code, "confirmation_stale", "{e}");
    assert_eq!(b.asks().len(), 1);

    // Or somebody rewrites the history then.
    move_main(&a, &bad);
    let rewritten = web(&a, &[(COMMON, Some(RIGHT)), (PAPER, Some(UPDATED))]);
    move_main(&a, &more);
    let (go, target) = (to.clone(), rewritten.clone());
    let e = b.skip_while(move || go(&target)).unwrap_err();
    assert_eq!(e.code, "confirmation_stale", "{e}");

    // After the answer: a rewritten history is another one, also with the same mistake in it.
    move_main(&a, &more);
    b.ok("sync.repair", skip());
    move_main(&a, &rewritten);
    assert_eq!(b.asks().len(), 1);
    // More of the same history is not, and a new mistake is asked about by itself.
    move_main(&a, &more);
    web(&a, &[(COMMON, Some(MISSING))]);
    web(&a, &[(COMMON, Some(RIGHT))]);
    assert_eq!(b.asks(), [("set".to_owned(), COMMON.to_owned())]);
    b.ok("sync.repair", skip());
    b.timed().unwrap();
    assert_eq!(b.head(), a.published());
    b.ok("sync.repair", json!({"action": "review_main"}));

    // Without the record the whole history is a question again.
    let state = b.svc.env().paths().git_state().join("remote.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    assert_eq!(record["skipped"]["slips"].as_array().unwrap().len(), 2);
    record.as_object_mut().unwrap().remove("skipped");
    fs::write(&state, record.to_string()).unwrap();
    b.timed().unwrap();
    let review = json!({"action": "review_main"});
    let e = b.call("sync.repair", review.clone()).unwrap_err();
    assert_eq!(details(&e)["action"], "skip_history", "{e}");
    b.ok("sync.repair", skip());
    b.ok("sync.repair", review);
}

/// A commit made by hand on this machine is not on the remote: nothing there needs correcting, and
/// nothing is passed over.
#[test]
fn what_this_machine_committed_itself_is_no_old_mistake() {
    let (a, b) = Device::sync_pair();
    b.reviewed(COMMON, TYPO);
    b.reviewed(COMMON, RIGHT);
    let review = json!({"action": "review_main"});
    for e in [b.stops(), b.call("sync.repair", review).unwrap_err()] {
        assert_eq!(e.code, "scan_rejected");
        let reason = e.details.as_ref().map_or(&Value::Null, |d| &d["reason"]);
        assert_eq!(reason, &Value::Null, "{e} {:?}", e.details);
        assert!(!e.message.contains("私有仓库"), "{e}");
    }
    assert_eq!(b.call("sync.repair", skip()).unwrap_err().code, "not_found");
    assert_ne!(a.published(), b.head());
}

/// A new machine is asked in the review it has anyway, and trusts nothing before the answer.
#[test]
fn a_machine_that_joins_sees_them_in_its_own_review() {
    let a = Device::imported();
    let bad = web(&a, &[(COMMON, Some(TYPO))]);
    let b = Device::new();
    let join = json!({"device": "bravo", "repo": "~/library", "remote": a.remote()});
    let e = b.call("repo.join", join.clone()).unwrap_err();
    assert_eq!(details(&e)["now"], true, "{e}");
    assert!(!b.root().exists());

    web(&a, &[(COMMON, Some(RIGHT))]);
    b.deny("repo.join", join.clone());
    let review = Review::default();
    struct Declines(Review);
    impl LocalConfirmer for Declines {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            self.0.confirm(r);
            Decision::Decline
        }
    }
    let caller = Caller::cli_interactive(Policy::FULL, Box::new(Declines(review.clone())));
    for _ in 0..2 {
        let e = b.svc.call(&caller, "repo.join", join.clone()).unwrap_err();
        assert_eq!(e.code, "confirmation_declined");
        let summary = review.0.lock().unwrap().join("\n");
        assert!(
            summary.contains("1 处写坏过") && summary.contains("分组「common」第 "),
            "{summary}"
        );
        assert!(review.1.lock().unwrap().join("\n").contains(&bad));
        assert!(!b.root().exists());
        let state = b.svc.env().paths().git_state().join("remote.json");
        let record: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert_eq!(
            (&record["commit"], &record["skipped"]),
            (&json!(""), &Value::Null)
        );
    }
    b.ok("repo.join", join);
    assert_eq!(b.head(), a.published());
    b.timed().unwrap();
    b.ok("sync.repair", json!({"action": "review_main"}));

    // Where it never was right there is nothing to go back to, and the error says so.
    let c = Device::new();
    bare(&c.remote());
    let root = a.published();
    let tree = git(
        &a.remote(),
        &["rev-parse", &format!("{root}^{{tree}}")],
        None,
    );
    let message = "Desk at /Users/easel/desk";
    let first = git(&a.remote(), &["commit-tree", &tree, "-m", message], None);
    git(
        &a.remote(),
        &[
            "push",
            c.remote().to_str().unwrap(),
            &format!("{first}:refs/heads/main"),
        ],
        None,
    );
    let join = json!({"device": "chalk", "repo": "~/library", "remote": c.remote()});
    let e = c.call("repo.join", join).unwrap_err();
    assert_eq!(details(&e)["reason"], "history_refused", "{e}");
    assert_eq!(details(&e)["back"], Value::Null);
    assert!(e.message.contains("这一版没有办法"), "{e}");
}
