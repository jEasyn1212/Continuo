//! A release for a landing nobody applied yet, or that was given back: it is recorded, and the
//! apply or takeover that opens the landing writes the secret with everything else.
use super::*;

const WORK: &str = "codex/work";

impl Desk {
    /// Everything given back: no landing is to be written.
    pub fn given_back(self) -> Self {
        self.ok("local.takeover_revert", json!({ "batch": self.batch }));
        assert!(self.found() == self.original);
        self.asked();
        self
    }

    /// Codex has no connections of its own: with some of the same name only a takeover writes.
    fn no_connections(self) -> Self {
        let own = others(&self.text(CONFIG)) + "\n";
        fs::write(self.d.home.join(CONFIG), own).unwrap();
        self
    }

    /// Recorded, with nothing written.
    pub fn record(&self, target: &str, entry: &str) -> ConfirmationRequest {
        let before = self.found();
        self.asked();
        let done = self.grant(target, entry);
        let done = done.unwrap_or_else(|e| panic!("{target} {entry}: {e} {:?}", e.details));
        assert_eq!(done["status"], "已记下", "{done}");
        assert_eq!(self.found(), before);
        assert_eq!(self.status(target, entry), "recorded");
        self.asked().pop().unwrap()
    }

    fn status(&self, target: &str, entry: &str) -> String {
        self.uses()[&(target.to_owned(), entry.to_owned())].clone()
    }

    pub fn said(&self) -> String {
        let asked = self.asked().pop().unwrap();
        asked.summary.join("\n")
    }

    /// How often the secret is in `path`.
    pub fn values(&self, path: &str) -> usize {
        self.text(path).matches(PRIVATE).count()
    }

    fn held(&self) -> Value {
        self.ok("sync.held", json!({}))["held"].clone()
    }
}

pub fn says(text: &str, words: &[&str]) {
    for word in words {
        assert!(text.contains(word), "{word}: {text}");
    }
}

/// One confirmation of the takeover, which names every place, writes all of it.
#[test]
fn a_takeover_writes_what_was_released_while_nothing_was_managed() {
    let desk = Desk::new().given_back();
    let asked = desk.record("codex", "fold");
    says(
        &asked.summary.join("\n"),
        &["只记下放行，不改它的文件", "环境变量 PAPER_TOKEN", CONFIG],
    );
    assert!(asked
        .effects
        .0
        .iter()
        .any(|e| { e.kind == continuo_core::v2::contract::EffectKind::SecretDestination }));
    // One place: the other landings that take the same there are confirmed with it.
    assert_eq!(desk.has("fold"), all(&[]));
    for target in CODEX {
        assert_eq!(desk.status(target, "fold"), "recorded", "{target}");
    }
    assert_eq!(desk.status("hermes-work", "fold"), "pending");
    desk.record("claude-code-work", "press");
    let before = desk.found();
    desk.d.timed().unwrap();
    assert_eq!(desk.found(), before, "a round writes nothing");

    let preview = desk.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let effects = preview["effects"].to_string();
    says(
        &effects,
        &["放行过的密钥", "一起写进连接「fold」的环境变量 PAPER_TOKEN"],
    );
    // What names the connection waits for a release: those of the places nothing goes into.
    let waits = |entry: &str, path: &str| {
        let mut all = preview["effects"].as_array().unwrap().iter();
        let path = desk.d.home.join(path).canonicalize().unwrap();
        all.any(|e| {
            e["kind"] == "secret_destination"
                && e["entry"] == entry
                && e["path"] == path.to_str().unwrap()
        })
    };
    assert!(
        !waits("fold", CONFIG) && !waits("press", ACCOUNT),
        "{:#}",
        preview["effects"]
    );
    assert!(waits("press", CONFIG), "{:#}", preview["effects"]);
    // Nobody released those: nothing about them changed since.
    let steps = preview["manual_steps"].to_string();
    assert!(!steps.contains("放行过的密钥这次不写"), "{steps}");
    let done = desk.ok("local.takeover", json!({"plan": preview["plan"]}));
    says(
        &desk.said(),
        &[
            "这次一起写进放行过的密钥",
            "放在环境变量 PAPER_TOKEN；密钥写进",
            CONFIG,
            "连接「press」，去向 https://press.paper.invalid/mcp",
            "放在请求头 Authorization",
            ACCOUNT,
            "都用得到上面的密钥：codex、codex/personal、codex/work",
        ],
    );
    assert_eq!((desk.values(CONFIG), desk.values(ACCOUNT)), (1, 1));
    assert_eq!(desk.has("fold"), all(&CODEX));
    assert_eq!(desk.has("press"), all(&["claude-code-work"]));
    let mode = fs::metadata(desk.d.home.join(CONFIG)).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    desk.settled(&SEVEN);
    assert_eq!(desk.has("fold"), all(&CODEX));
    assert_eq!(desk.held(), json!([]));

    // Going back takes it away again, and it was used up: the next takeover writes the name.
    desk.ok("local.takeover_revert", json!({"batch": done["batch_id"]}));
    assert!(desk.found() == desk.original);
    // The person's originals already held the same values. The grants have
    // ended, but the file traces stay until Continuo writes the values away.
    assert_eq!(desk.has("fold"), all(&[]));
    assert_eq!(desk.status("codex", "fold"), "unknown");
    let known = BTreeSet::from([desk.fold.clone(), desk.press.clone()]);
    assert_eq!(expired::traced(&desk), known);
    let again = desk.ok("local.takeover_preview", json!({}));
    desk.ok("local.takeover", json!({"plan": again["plan"]}));
    assert!(!desk.said().contains("放行过的密钥"));
    assert_eq!((desk.values(CONFIG), desk.values(ACCOUNT)), (0, 0));
    assert_eq!(expired::traced(&desk), BTreeSet::new());
    assert_eq!(desk.status("codex", "fold"), "pending");
    desk.release_all();
}

/// Applied one after the other, a landing neither loses the value for those that have it nor
/// asks for another release; a rollback leaves the others what they had.
#[test]
fn landings_of_one_file_are_applied_one_by_one() {
    let desk = Desk::new().given_back().no_connections();
    desk.record(WORK, "fold");
    let apply = |target: &str| {
        let done = desk.ok("local.apply", json!({ "target": target }));
        (desk.said(), done)
    };
    let (said, _) = apply("codex");
    says(&said, &["这次一起写进放行过的密钥", CONFIG]);
    assert_eq!(desk.values(CONFIG), 1);
    assert_eq!(desk.has("fold"), all(&["codex"]));
    assert_eq!(desk.status(WORK, "fold"), "recorded");
    let (said, done) = apply(WORK);
    assert!(!said.contains("收回"), "{said}");
    assert_eq!(desk.values(CONFIG), 1);
    assert_eq!(desk.has("fold"), all(&["codex", WORK]));
    desk.settled(&["codex", WORK]);

    let back = json!({"receipt": done["receipt"]});
    desk.ok("local.rollback", back);
    desk.d.timed().unwrap();
    // As before that apply: `codex` still has it, and it is still recorded for the other two.
    assert_eq!(desk.values(CONFIG), 1);
    assert_eq!(desk.has("fold"), all(&["codex"]));
    assert_eq!(desk.status(WORK, "fold"), "recorded");
    let status = desk.ok("local.status", json!({}));
    let mut rows = status["targets"].as_array().unwrap().iter();
    let work = rows.find(|r| r["target"] == WORK).unwrap();
    assert!(work["given_back"].is_object(), "{work:#}");
}

/// What was recorded is for that content, that place and those readers. For anything else the
/// apply says so and writes the name.
#[test]
fn a_recorded_release_is_for_what_was_confirmed() {
    let desk = Desk::new().given_back().no_connections();
    fs::write(desk.d.home.join(ACCOUNT), "{\"oauthAccount\": \"paper\"}\n").unwrap();
    desk.record("claude-code-work", "press");
    desk.record("codex", "press");
    let press = fs::read_to_string(desk.d.root().join("mcp/press.toml")).unwrap();
    let moved = press.replace("press.paper.invalid", "other.paper.invalid");
    assert_ne!(moved, press);
    desk.d.reviewed("mcp/press.toml", &moved);
    desk.d.timed().unwrap();
    assert_eq!(desk.status("claude-code-work", "press"), "pending");
    let target = json!({"target": "claude-code-work"});
    let plan = desk.ok("local.plan", target.clone());
    let words = [
        "连接「press」放行过的密钥这次不写进",
        "变了",
        "重新放行一次",
    ];
    says(&plan["manual_steps"].to_string(), &words);
    desk.ok("local.apply", target);
    says(&desk.said(), &words);
    assert_eq!(desk.values(ACCOUNT), 0);
    desk.release("claude-code-work", "press");
    assert_eq!(desk.values(ACCOUNT), 1);

    // One more reader of the file nobody was asked about.
    desk.record("codex", "press");
    desk.spare();
    assert_eq!(desk.status("codex", "press"), "pending");
    desk.ok("local.apply", json!({"target": "codex"}));
    assert_eq!(desk.values(CONFIG), 0);

    // Changed while the person looks at the apply: nothing at all is written.
    desk.record("hermes-work", "fold");
    let (before, dir) = (desk.found(), desk.d.programs());
    let person = Person {
        meanwhile: Some(Arc::new(move || {
            fs::write(&dir, "# nothing is mapped\n").unwrap();
        })),
        ..Person::default()
    };
    let e = desk
        .by(&person, "local.apply", json!({"target": "hermes-work"}))
        .unwrap_err();
    assert_eq!(e.code, "confirmation_stale", "{e}");
    assert_eq!(desk.found(), before);
}

/// Taken back before anything was written: the files stay, and the apply writes the name.
#[test]
fn a_recorded_release_can_be_taken_back() {
    let desk = Desk::new().given_back().no_connections();
    desk.record("codex", "fold");
    let (before, id) = (desk.found(), desk.fold.clone());
    let revoke = json!({"target": "codex", "id": id, "entry": "fold"});
    let e = desk
        .d
        .svc
        .call(&Caller::mcp(Policy::FULL), "secret.revoke", revoke.clone())
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    desk.ok("secret.revoke", revoke);
    says(
        &desk.said(),
        &["取消为落点 codex 记下的放行", "不改 agent 的文件"],
    );
    assert_eq!(desk.found(), before);
    assert_eq!(desk.status(WORK, "fold"), "pending");
    desk.ok("local.apply", json!({"target": "codex"}));
    assert_eq!(desk.values(CONFIG), 0);
}

/// An agent that is not managed and has its own connection of the same name, or something else
/// than the library where the others read, is no obstacle for the others.
#[test]
fn landings_that_are_not_managed_do_not_stop_a_release() {
    let desk = Desk::new().given_back().no_connections();
    assert_eq!(desk.values(ACCOUNT), 1, "Claude Code has its own");
    desk.ok("local.apply", json!({"target": "hermes-work"}));
    desk.release("hermes-work", "press");
    assert_eq!(desk.has("press"), all(&["hermes-work"]));
    // Its profiles take the program from somewhere else now: `codex` does not wait for them.
    desk.ok("local.apply", json!({"target": "codex"}));
    let other = desk.d.home.join("bin/other");
    fs::write(&other, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
    let own = format!("fold-mcp = {other:?}\n");
    desk.map(&[(WORK, &own)]);
    desk.release("codex", "fold");
    assert_eq!(desk.has("fold"), all(&["codex"]));
    // Theirs is another one: it cannot be recorded for the same place.
    let details = desk.stopped(WORK, "fold");
    assert_eq!(details["reason"], "readers_differ", "{details:#}");
    // Nor does one that is installed later, by hand, take what is released from anybody.
    let own = desk
        .text(ACCOUNT)
        .replace("press.paper.invalid", "own.paper.invalid");
    fs::write(desk.d.home.join(ACCOUNT), own).unwrap();
    desk.d.timed().unwrap();
    assert_eq!(desk.has("press"), all(&["hermes-work"]));
    assert_eq!(desk.has("fold"), all(&["codex"]));
}
