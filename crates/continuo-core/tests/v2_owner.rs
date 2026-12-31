//! Review B M3: high-risk confirmations need macOS to verify the device owner.
//!
//! What a confirmation must prove is graded from its effects, never from the method name; a
//! high-risk one needs the interface's own confirmation and then the macOS verification for
//! exactly that binding, once. The verification is the test double from
//! `contract::owner::testing` (this test build only), scripted per thread: pass, fail, cancel
//! or unavailable. MCP, Web, background and batch callers never reach it. Temporary HOMEs and
//! bare repositories only.
use continuo_core::v2::{
    contract::{
        authorize,
        owner::testing::{later, script, take_shown, Outcome},
        ApprovedBinding, Assurance, Caller, Confirm, ConfirmationBinding, ConfirmationRequest,
        Decision, EffectKind, Effects, LegacyDirs, LocalConfirmer, Policy,
    },
    service::{Service, ServiceEnv},
};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::TempDir;

const ALL: [EffectKind; 14] = [
    EffectKind::DynamicCommand,
    EffectKind::ExternalReference,
    EffectKind::ToolPermission,
    EffectKind::ExecutableBit,
    EffectKind::ExecutableContent,
    EffectKind::McpConnection,
    EffectKind::SecretDestination,
    EffectKind::Deletion,
    EffectKind::LayoutChange,
    EffectKind::VisibilityExpansion,
    EffectKind::RemoteChange,
    EffectKind::RepositoryRevert,
    EffectKind::Takeover,
    EffectKind::Unknown,
];

fn effects(kinds: &[EffectKind]) -> Effects {
    let mut out = Effects::none();
    for kind in kinds {
        out.push(*kind, None, "sample");
    }
    out
}

fn binding(operations: &str) -> ConfirmationBinding {
    ConfirmationBinding::new(
        "local.apply",
        vec!["claude-desk".into()],
        "before",
        "target-version",
        operations,
    )
}

/// The interface's own confirmation (terminal `y`, App dialog) for every request; records what
/// it was shown.
struct Yes(Arc<Mutex<Vec<ConfirmationRequest>>>);

impl LocalConfirmer for Yes {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.0.lock().unwrap().push(request.clone());
        Decision::Approve
    }
}

fn yes() -> (Caller, Arc<Mutex<Vec<ConfirmationRequest>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    (
        Caller::cli_interactive(Policy::FULL, Box::new(Yes(seen.clone()))),
        seen,
    )
}

#[test]
fn assurance_is_graded_from_effects() {
    let owner = [
        EffectKind::DynamicCommand,
        EffectKind::ExternalReference,
        EffectKind::ToolPermission,
        EffectKind::ExecutableBit,
        EffectKind::ExecutableContent,
        EffectKind::McpConnection,
        EffectKind::SecretDestination,
        EffectKind::RemoteChange,
        EffectKind::Takeover,
    ];
    for kind in ALL {
        assert_eq!(kind.needs_owner(), owner.contains(&kind), "{kind:?}");
    }
    // Plain text (no effects), a layout switch, deletions, wider visibility and repository
    // reverts keep the terminal `y` / App dialog.
    assert_eq!(effects(&[]).assurance(), Assurance::Presence);
    for low in [
        EffectKind::LayoutChange,
        EffectKind::Deletion,
        EffectKind::VisibilityExpansion,
        EffectKind::RepositoryRevert,
    ] {
        assert_eq!(effects(&[low]).assurance(), Assurance::Presence, "{low:?}");
    }
    // One high-risk effect among low-risk ones is enough.
    for high in owner {
        let mixed = effects(&[EffectKind::LayoutChange, high, EffectKind::Deletion]);
        assert_eq!(mixed.assurance(), Assurance::Owner, "{high:?}");
    }
}

#[test]
fn presence_never_asks_macos_and_owner_asks_once_per_confirmation() {
    let _ = take_shown();
    let b = binding("ops");
    let summary = vec!["switch the layout".to_owned()];
    let (cli, seen) = yes();
    // Low risk: the interface's answer is the confirmation.
    let layout = effects(&[EffectKind::LayoutChange]);
    assert!(authorize(Confirm::Always, &cli, &b, &layout, &summary)
        .unwrap()
        .is_some());
    assert_eq!(seen.lock().unwrap()[0].assurance, Assurance::Presence);
    assert!(take_shown().is_empty());
    // High risk: approved by the interface, then verified by macOS for this binding.
    let script_effects = effects(&[EffectKind::DynamicCommand]);
    let summary = vec!["adds a dynamic command to CLAUDE.md".to_owned()];
    script([Outcome::Pass]);
    let ok = authorize(Confirm::IfHighRisk, &cli, &b, &script_effects, &summary)
        .unwrap()
        .unwrap();
    assert_eq!(ok.binding(), b.digest().unwrap());
    let request = seen.lock().unwrap()[1].clone();
    assert_eq!(request.assurance, Assurance::Owner);
    let shown = take_shown();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].contains("写进 agent"), "{shown:?}");
    assert!(shown[0].contains(&request.code()), "{shown:?}");
    assert!(shown[0].contains("adds a dynamic command"), "{shown:?}");
    // The pass counted once: the same binding confirmed again asks macOS again.
    script([Outcome::Fail]);
    let e = authorize(Confirm::IfHighRisk, &cli, &b, &script_effects, &summary).unwrap_err();
    assert_eq!(e.code, "confirmation_declined");
    assert_eq!(take_shown().len(), 1);
}

#[test]
fn failed_cancelled_and_unavailable_verifications_are_refusals() {
    let _ = take_shown();
    let b = binding("ops");
    let mcp = effects(&[EffectKind::McpConnection]);
    let summary = vec!["adds an MCP server".to_owned()];
    let (cli, _) = yes();
    for (outcome, reason) in [
        (Outcome::Fail, "failed"),
        (Outcome::Cancel, "cancelled"),
        (Outcome::Unavailable, "unavailable"),
    ] {
        script([outcome]);
        let e = authorize(Confirm::IfHighRisk, &cli, &b, &mcp, &summary).unwrap_err();
        assert_eq!(e.code, "confirmation_declined", "{outcome:?}");
        let details = e.details.unwrap();
        assert_eq!(details["assurance"], "owner");
        assert_eq!(details["reason"], reason);
        assert_eq!(details["code"].as_str().unwrap().len(), 9);
        assert!(!e.message.is_empty());
    }
    assert_eq!(take_shown().len(), 3);
}

#[test]
fn a_verification_never_carries_over_to_a_changed_plan() {
    let _ = take_shown();
    let shown_to = binding("ops");
    let secret = effects(&[EffectKind::SecretDestination]);
    let summary = vec!["releases a secret to claude-desk".to_owned()];
    // The person approved (and macOS verified) the plan they saw ...
    let app = Caller::app(
        Policy::FULL,
        Box::new(ApprovedBinding::new(shown_to.digest().unwrap())),
    );
    script([Outcome::Pass]);
    authorize(Confirm::Always, &app, &shown_to, &secret, &summary)
        .unwrap()
        .unwrap();
    assert_eq!(take_shown().len(), 1);
    // ... then the plan and its summary changed: the old approval is stale before macOS is
    // asked, so nothing can be replayed for it, even with a pass waiting.
    let changed = binding("other operations");
    let summary = vec!["releases a secret to another destination".to_owned()];
    script([Outcome::Pass]);
    let e = authorize(Confirm::Always, &app, &changed, &secret, &summary).unwrap_err();
    assert_eq!(e.code, "confirmation_stale");
    assert!(take_shown().is_empty());
    // A fresh confirmation of the changed plan is verified on its own, with its own code.
    let again = Caller::app(
        Policy::FULL,
        Box::new(ApprovedBinding::new(changed.digest().unwrap())),
    );
    authorize(Confirm::Always, &again, &changed, &secret, &summary)
        .unwrap()
        .unwrap();
    let shown = take_shown();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].contains("another destination"), "{shown:?}");
}

#[test]
fn automation_never_reaches_the_system_dialog() {
    let _ = take_shown();
    let b = binding("ops");
    let remote = effects(&[EffectKind::RemoteChange]);
    let summary = vec!["pushes to a new remote".to_owned()];
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::web(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        script([Outcome::Pass]);
        let e = authorize(Confirm::Always, &caller, &b, &remote, &summary).unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation");
        let details = e.details.unwrap();
        assert_eq!(details["assurance"], "owner");
        assert_eq!(details["binding"], b.digest().unwrap());
        assert!(take_shown().is_empty());
    }
    // The waiting passes were never used.
    let _ = take_shown();
}

struct Lab {
    _tmp: TempDir,
    home: PathBuf,
    remote: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let remote = tmp.path().join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        let ok = Command::new("git")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "init",
                "--bare",
                "--quiet",
            ])
            .current_dir(&remote)
            .env("GIT_ASKPASS", "/usr/bin/true")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &home)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        Self {
            _tmp: tmp,
            home,
            remote,
        }
    }

    fn service(&self) -> Service {
        let legacy = LegacyDirs::from_env(&self.home);
        Service::new(ServiceEnv::new(self.home.clone(), legacy).unwrap())
    }

    fn init(&self) -> Value {
        json!({"repo": "~/library", "device": "paper-desk", "remote": self.remote.to_str().unwrap()})
    }

    fn created(&self) -> bool {
        self.home.join(".config/continuo/state/repo.toml").exists()
            || self.home.join("library").exists()
    }
}

/// Through `Service::call`: a new remote is graded from its `remote_change` effect, automation
/// only learns it needs a local confirmation, and an interactive caller gets it only when
/// macOS verifies the owner.
#[test]
fn service_calls_grade_the_actual_plan() {
    let _ = take_shown();
    let lab = Lab::new();
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::web(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        let e = lab
            .service()
            .call(&caller, "repo.init", lab.init())
            .unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation", "{e}");
        assert_eq!(e.details.unwrap()["assurance"], "owner");
    }
    assert!(take_shown().is_empty());
    assert!(!lab.created());
    let (cli, seen) = yes();
    script([Outcome::Cancel]);
    let e = lab
        .service()
        .call(&cli, "repo.init", lab.init())
        .unwrap_err();
    assert_eq!(e.code, "confirmation_declined");
    assert!(!lab.created());
    script([Outcome::Pass]);
    lab.service().call(&cli, "repo.init", lab.init()).unwrap();
    assert!(lab.created());
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|r| r.assurance == Assurance::Owner));
    assert!(seen.iter().all(|r| r
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::RemoteChange)));
    assert_eq!(take_shown().len(), 2);
}

/// Only macOS saying that there was no dialog takes one back; anything else it says after it was
/// asked may have been on the screen.
#[test]
fn a_dialog_counts_unless_macos_says_there_was_none() {
    let _ = take_shown();
    let lab = Lab::new();
    let (cli, _) = yes();
    let ask = |outcome| {
        script([outcome]);
        let e = lab.service().call(&cli, "repo.init", lab.init());
        let details = e.unwrap_err().details.unwrap();
        assert_eq!(details["reason"], "unavailable", "{details}");
        assert_eq!(take_shown().len(), 1);
    };
    for _ in 0..4 {
        ask(Outcome::NotShown);
    }
    for _ in 0..3 {
        ask(Outcome::Unclear);
    }
    let e = lab.service().call(&cli, "repo.init", lab.init());
    assert_eq!(e.unwrap_err().details.unwrap()["reason"], "owner_paused");
}

/// Review B recheck M3 F7: nobody is asked again and again until they give in. The count is the
/// computer's, whichever process, interface or operation asks.
#[test]
fn three_dialogs_in_a_row_that_do_not_pass_are_followed_by_a_pause() {
    let _ = take_shown();
    let lab = Lab::new();
    let ask = |caller: &Caller| lab.service().call(caller, "repo.init", lab.init());
    let (cli, seen) = yes();
    let app = Caller::app(Policy::FULL, Box::new(Yes(seen.clone())));
    let paused = |caller: &Caller| {
        let asked = seen.lock().unwrap().len();
        let e = ask(caller).unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation", "{e}");
        assert!(e.message.contains("再等"), "{e}");
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "owner_paused");
        assert_eq!(details["assurance"], "owner");
        assert_eq!(details["method"], "repo.init");
        assert!(take_shown().is_empty(), "no dialog");
        assert_eq!(seen.lock().unwrap().len(), asked, "nobody is asked");
        details["wait_seconds"].as_u64().unwrap()
    };
    let declined = |caller: &Caller, outcome| {
        script([outcome]);
        let e = ask(caller).unwrap_err();
        assert_eq!(e.code, "confirmation_declined", "{e}");
        assert_eq!(take_shown().len(), 1);
    };
    declined(&cli, Outcome::Fail);
    declined(&app, Outcome::Cancel);
    declined(&cli, Outcome::Cancel);
    assert!((290..=300).contains(&paused(&app)));
    assert!((290..=300).contains(&paused(&cli)));
    later(Duration::from_secs(240));
    assert!((50..=60).contains(&paused(&cli)));
    // Another reason to refuse stays the same: automation has no dialog to wait for.
    let e = ask(&Caller::mcp(Policy::FULL)).unwrap_err();
    assert_eq!(e.details.unwrap().get("reason"), None);

    // One dialog after the pause, and one more pause unless it passes.
    later(Duration::from_secs(60));
    declined(&cli, Outcome::Fail);
    assert!((290..=300).contains(&paused(&cli)));
    assert!(!lab.created());
    later(Duration::from_secs(300));
    script([Outcome::Pass]);
    ask(&cli).unwrap();
    assert_eq!(take_shown().len(), 1);
    // It counts from the beginning again.
    let remote = json!({"remote": lab.remote.to_str().unwrap()});
    for outcome in [Outcome::Fail, Outcome::Cancel, Outcome::Pass] {
        script([outcome]);
        let done = lab.service().call(&cli, "repo.remote", remote.clone());
        assert_eq!(done.is_ok(), outcome == Outcome::Pass, "{done:?}");
    }
}

/// Only a dialog that was on the screen counts, and only dialogs wait.
#[test]
fn what_never_became_a_dialog_does_not_count() {
    struct Says(Decision);
    impl LocalConfirmer for Says {
        fn confirm(&self, _: &ConfirmationRequest) -> Decision {
            self.0
        }
    }
    let _ = take_shown();
    let lab = Lab::new();
    let ask = |caller: &Caller| lab.service().call(caller, "repo.init", lab.init());
    let (cli, _) = yes();
    for _ in 0..4 {
        for (answer, code) in [
            (Decision::Decline, "confirmation_declined"),
            (Decision::Stale, "confirmation_stale"),
        ] {
            let caller = Caller::cli_interactive(Policy::FULL, Box::new(Says(answer)));
            assert_eq!(ask(&caller).unwrap_err().code, code);
        }
        assert!(take_shown().is_empty());
        script([Outcome::Unavailable]);
        let e = ask(&cli).unwrap_err();
        assert_eq!(e.details.unwrap()["reason"], "unavailable");
        let _ = take_shown();
    }
    assert!(!lab.home.join(".config").exists());

    // A change that needs no dialog is made during the pause as well.
    for _ in 0..3 {
        script([Outcome::Cancel]);
        assert_eq!(ask(&cli).unwrap_err().code, "confirmation_declined");
    }
    assert_eq!(ask(&cli).unwrap_err().code, "needs_local_confirmation");
    let local = json!({"repo": "~/library", "device": "paper-desk"});
    lab.service().call(&cli, "repo.init", local).unwrap();
}

/// Review B M3 recheck F1: an MCP server whose name carries terminal controls (the report's
/// repro: clear the screen, turn red, start a line that looks like a different confirmation,
/// reverse what follows) goes through the real batch import, and the confirmation request every
/// interface shows, and the macOS prompt built from it, carry it only escaped.
#[test]
fn a_hostile_server_name_reaches_every_confirmation_surface_escaped() {
    use continuo_core::v2::contract::{display::is_unsafe, owner::reason};
    const HOSTILE: &str =
        "paper\x1b[2J\x1b[1;31m\n确认 repo.init（确认码 0000-0000）：创建空库\u{202e}";
    let lab = Lab::new();
    let desk = lab.home.join("desk");
    std::fs::create_dir_all(&desk).unwrap();
    // What npm leaves: the version without starting a program.
    let package = lab
        .home
        .join(".local/lib/node_modules/@anthropic-ai/claude-code");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
    )
    .unwrap();
    let native = json!({"mcpServers": {HOSTILE: {"type": "stdio", "command": "paper-server"}}});
    std::fs::write(desk.join(".claude.json"), native.to_string()).unwrap();
    let service = lab.service();
    let batch = Caller::cli_batch(Policy::FULL);
    // A batch import publishes, so the library needs its (approved) remote first.
    let (cli, _) = yes();
    script([Outcome::Pass]);
    service.call(&cli, "repo.init", lab.init()).unwrap();
    service.call(&batch, "sync.run", json!({})).unwrap();
    let mut params = json!({"sources": [{"agent": "claude-code", "root": "~/desk"}]});
    let found = service
        .call(&batch, "import.batch_preview", params.clone())
        .unwrap();
    let mut choices = json!({});
    for row in found["items"].as_array().unwrap() {
        choices[row["key"].as_str().unwrap()] =
            json!({"id": "paper", "set": "common", "encrypt": false, "secrets": {}});
    }
    params["choices"] = choices;
    let preview = service
        .call(&batch, "import.batch_preview", params.clone())
        .unwrap();
    params["preview"] = preview["digest"].clone();

    let _ = take_shown();
    script([Outcome::Fail]);
    let (cli, seen) = yes();
    let e = service
        .call(&cli, "import.batch_commit", params)
        .unwrap_err();
    assert_eq!(e.code, "confirmation_declined", "{e} {:?}", e.details);
    let request = seen.lock().unwrap().pop().unwrap();
    assert_eq!(request.assurance, Assurance::Owner);
    let mut lines: Vec<&str> = request.summary.iter().map(String::as_str).collect();
    for effect in &request.effects.0 {
        lines.push(&effect.detail);
        lines.extend(effect.path.as_deref());
        lines.extend(effect.entry.as_deref());
    }
    let prompt = reason(&request);
    let shown = take_shown();
    assert_eq!(shown, [prompt.clone()]);
    lines.push(&prompt);
    for line in lines {
        assert!(!line.chars().any(is_unsafe), "{line:?}");
    }
    // The report's carriers: the effect's detail and entry name the server as written.
    let effect = &request.effects.0[0];
    for carrier in [&effect.detail, effect.entry.as_ref().unwrap()] {
        assert!(
            carrier.contains("paper\\x1b[2J\\x1b[1;31m\\n确认 repo.init"),
            "the name is shown, escaped: {carrier}"
        );
        assert!(carrier.ends_with("\\u{202e}") || carrier.contains("\\u{202e}」"));
    }
    // The macOS prompt counts the high-risk kinds; no line of it can pose as another.
    assert!(prompt.ends_with("；需要机主验证：MCP 连接"), "{prompt}");
    assert!(!prompt.contains('\n'), "{prompt}");
}
