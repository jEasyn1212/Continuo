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
        owner::testing::{script, take_shown, Outcome},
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
    assert!(shown[0].contains("local.apply"), "{shown:?}");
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
        self.home.join(".config").exists()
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
