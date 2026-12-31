//! macOS device-owner verification for high-risk confirmations (review B M3).
//!
//! A `y` at the controlling terminal or a click in a dialog proves that something at this
//! machine answered, not that the person did: any process can open its own pseudo-terminal
//! (`pty.fork`, `script`, `expect`) and become that terminal's session leader. So when the
//! effects of a confirmation need the device owner ([`Assurance::Owner`]: code, connections,
//! credential destinations and device trust, takeover, another remote), `contract::authorize`
//! asks macOS after the interface approved: LocalAuthentication's `deviceOwnerAuthentication`
//! policy, Touch ID when the Mac has it and the login password otherwise. Neither the CLI nor
//! the App can leave it out, because they never see this step.
//!
//! * The system dialog shows the operation, the binding's short code, the first summary line
//!   and how many effects of each high-risk kind the plan has; the CLI and the App show the
//!   same code next to the full summary. All of it is display-safe (`contract::display`).
//! * One verification confirms one call: `authorize` runs it with a fresh `LAContext` (no
//!   reuse window) for the request it is deciding, and its only result is the `Confirmation`
//!   for that binding, which is not `Clone` and which `Service::call` hands to that call's
//!   commit. Nothing is stored that a changed plan or a second call could reuse; the next
//!   confirmation verifies again. A plan that changes after the verification is refused as
//!   stale when it is prepared again under the lock.
//! * Failure, cancellation, a timeout and unavailability (not macOS, no login password, no
//!   graphical session) are refusals, with the reason in the error.
//! * Nothing turns it off: no environment variable, configuration key or argument. The test
//!   double below exists only under `cfg(test)` or the `test-owner-auth` feature, which only
//!   `[dev-dependencies]` enable and which a release build refuses to compile. A build that
//!   has it says so ([`mode`], `system.version`).
//!
//! * After several dialogs in a row that did not end in a verification, none comes up for a
//!   while (`contract::attempts`): the call is refused with `needs_local_confirmation` and how
//!   long to wait, before the interface asks anything.
//!
//! Remaining risk: whoever controls this Mac's desktop and knows the login password (or has a
//! registered finger) can pass the verification. It proves the device owner, not intent.
//!
//! [`Assurance::Owner`]: super::effects::Assurance::Owner
use super::{
    attempts::{self, Attempts},
    confirm::ConfirmationRequest,
    display,
    effects::counts,
    error::Code,
    paths::{LegacyDirs, PathGuard},
};
use crate::{Error, Result};
use serde_json::json;
use std::path::Path;

#[cfg(all(feature = "test-owner-auth", not(debug_assertions)))]
compile_error!(
    "`test-owner-auth` replaces the macOS device-owner verification with a test double; \
     it is only for debug test builds and can never be part of a release build"
);

/// Longest summary excerpt in the system dialog.
const EXCERPT: usize = 120;

/// How this build verifies the device owner: `test-double` (a test build with the stand-in),
/// `macos`, or `unavailable` (not macOS: high-risk changes cannot be confirmed).
pub fn mode() -> &'static str {
    if cfg!(any(test, feature = "test-owner-auth")) {
        "test-double"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "unavailable"
    }
}

/// How the system verification ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Verified,
    Failed,
    Cancelled,
    /// The verification cannot run here; the text says why.
    Unavailable(&'static str),
    /// The same, and macOS says that no dialog appeared.
    NotShown(&'static str),
}

/// Whether a dialog may appear at all. Asked before the interface shows `request`, so nobody
/// reads and confirms something that cannot go on.
pub(super) fn open(request: &ConfirmationRequest) -> Result<()> {
    attempts()
        .and_then(|attempts| match attempts {
            Some(attempts) => attempts.open(),
            None => Ok(()),
        })
        .map_err(|e| about(request, e))
}

/// Ask macOS to verify the device owner for `request`. `Ok` only when it did, for this call.
pub(super) fn verify(request: &ConfirmationRequest) -> Result<()> {
    let code = request.code();
    let attempts = attempts().map_err(|e| about(request, e))?;
    let mut shown = None;
    let outcome = evaluate(&reason(request), &mut || {
        if let Some(attempts) = &attempts {
            shown = Some(attempts.show()?);
        }
        Ok(())
    })
    .map_err(|e| about(request, e))?;
    if let (Some(attempts), Some(shown)) = (&attempts, shown) {
        match outcome {
            Outcome::Verified => attempts.passed(),
            Outcome::NotShown(_) => attempts.never_shown(shown),
            // Whatever else macOS says, the dialog was asked for and may have been there.
            Outcome::Failed | Outcome::Cancelled | Outcome::Unavailable(_) => {
                attempts.refused(shown)
            }
        }
    }
    match outcome {
        Outcome::Verified => Ok(()),
        Outcome::Failed => Err(refused(
            &code,
            "failed",
            None,
            "macOS did not verify the device owner (Touch ID or login password); nothing was changed",
        )),
        Outcome::Cancelled => Err(refused(
            &code,
            "cancelled",
            None,
            "the macOS verification was cancelled or timed out; nothing was changed",
        )),
        Outcome::Unavailable(why) | Outcome::NotShown(why) => Err(refused(
            &code,
            "unavailable",
            Some(why),
            "this change needs macOS to verify the device owner (Touch ID or login password), \
             which is not available here; nothing was changed",
        )),
    }
}

/// What the macOS dialog says Continuo is trying to do: the operation, the short code, the
/// first summary line and the high-risk effects by kind, e.g. `确认「接管」（确认码
/// 3F9A-1C2E）：三家整批接管…；需要机主验证：可执行内容 5、MCP 连接 4、接管`. Built only from
/// the request `authorize` made, whose lines are already display-safe.
pub fn reason(request: &ConfirmationRequest) -> String {
    let mut text = format!("确认「{}」（确认码 {}）", request.title, request.code());
    if let Some(line) = request.summary.first() {
        let line = display::bounded(line.trim(), EXCERPT);
        if !line.is_empty() {
            text.push('：');
            text.push_str(&line);
        }
    }
    let kinds = request.effects.0.iter().map(|e| e.kind);
    let kinds = counts(kinds.filter(|kind| kind.needs_owner()));
    if !kinds.is_empty() {
        text.push_str("；需要机主验证：");
        text.push_str(&kinds);
    }
    text
}

fn refused(code: &str, reason: &str, why: Option<&str>, message: &str) -> Error {
    Code::ConfirmationDeclined.err(message).details(json!({
        "assurance": "owner",
        "code": code,
        "reason": reason,
        "why": why,
        "next": "confirm again on this Mac and pass the macOS verification (Touch ID or login password); \
                 MCP, Web, background and batch callers can never do this step",
    }))
}

/// A refusal of the count, with the request it stopped.
fn about(request: &ConfirmationRequest, error: Error) -> Error {
    let mut details = request.fields();
    if let (Some(all), Some(serde_json::Value::Object(own))) =
        (details.as_object_mut(), error.details.clone())
    {
        all.extend(own);
    }
    error.details(details)
}

/// The count of this account. HOME may say something else; that would be another count.
#[cfg(not(any(test, feature = "test-owner-auth")))]
fn attempts() -> Result<Option<Attempts>> {
    let guard = super::paths::account_home()
        .ok_or_else(|| Code::Internal.err("this account has no home directory"))
        .and_then(guard);
    Ok(Some(Attempts::new(guard.map_err(attempts::unreadable)?)))
}

/// The account of a test is the HOME it calls the service for.
#[cfg(any(test, feature = "test-owner-auth"))]
fn attempts() -> Result<Option<Attempts>> {
    let guard = testing::home().map(guard).transpose();
    Ok(guard.map_err(attempts::unreadable)?.map(Attempts::new))
}

fn guard(home: std::path::PathBuf) -> Result<PathGuard> {
    let legacy = LegacyDirs::from_env(&home);
    PathGuard::new(home, legacy)
}

/// Run `call` of the service that works in `home`. Only the test double needs to know.
#[cfg(not(any(test, feature = "test-owner-auth")))]
pub(crate) fn within<T>(_: &Path, call: impl FnOnce() -> T) -> T {
    call()
}

#[cfg(any(test, feature = "test-owner-auth"))]
pub(crate) fn within<T>(home: &Path, call: impl FnOnce() -> T) -> T {
    testing::within(home, call)
}

/// Seconds a test lets pass.
pub(super) fn skew() -> u64 {
    #[cfg(any(test, feature = "test-owner-auth"))]
    return testing::skew();
    #[cfg(not(any(test, feature = "test-owner-auth")))]
    0
}

/// `show` runs right before the dialog appears, and not at all when there is none.
#[cfg(not(any(test, feature = "test-owner-auth")))]
fn evaluate(reason: &str, show: &mut dyn FnMut() -> Result<()>) -> Result<Outcome> {
    system(reason, show)
}

#[cfg(any(test, feature = "test-owner-auth"))]
fn evaluate(reason: &str, show: &mut dyn FnMut() -> Result<()>) -> Result<Outcome> {
    testing::evaluate(reason, show)
}

/// LocalAuthentication `deviceOwnerAuthentication`, blocking this thread until the person
/// answers, cancels, or the dialog times out. The reply arrives on a private queue, so the
/// calling thread (the CLI's main thread, the App's worker) only waits.
#[cfg(target_os = "macos")]
#[cfg_attr(any(test, feature = "test-owner-auth"), allow(dead_code))]
fn system(reason: &str, show: &mut dyn FnMut() -> Result<()>) -> Result<Outcome> {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};
    use std::{sync::mpsc, time::Duration};

    /// The dialog is cancelled (a refusal) when nobody answers it in this time.
    const TIMEOUT: Duration = Duration::from_secs(120);

    let policy = LAPolicy::DeviceOwnerAuthentication;
    // SAFETY: a fresh context, used only on this call; LocalAuthentication's methods are
    // thread-safe and the reply block only sends on a channel.
    let context = unsafe { LAContext::new() };
    if let Err(error) = unsafe { context.canEvaluatePolicy_error(policy) } {
        return Ok(match classify(error.code()) {
            Outcome::Unavailable(why) | Outcome::NotShown(why) => Outcome::Unavailable(why),
            _ => Outcome::Unavailable("macOS cannot verify the device owner now"),
        });
    }
    show()?;
    let (tx, rx) = mpsc::sync_channel::<isize>(1);
    let reply = RcBlock::new(move |ok: Bool, error: *mut NSError| {
        // SAFETY: LocalAuthentication passes a valid error, or null, for the call.
        let code = match unsafe { error.as_ref() } {
            _ if ok.as_bool() => 0,
            Some(error) => error.code(),
            None => FAILED,
        };
        let _ = tx.send(code);
    });
    let text = NSString::from_str(reason);
    // SAFETY: the reason and the block outlive the call; the block is sendable.
    unsafe { context.evaluatePolicy_localizedReason_reply(policy, &text, &reply) };
    let code = rx.recv_timeout(TIMEOUT);
    // SAFETY: invalidating closes the dialog if it is still open (its reply is ignored).
    unsafe { context.invalidate() };
    Ok(match code {
        Ok(0) => Outcome::Verified,
        Ok(code) => classify(code),
        Err(_) => Outcome::Cancelled,
    })
}

/// `LAErrorAuthenticationFailed`.
#[cfg(target_os = "macos")]
const FAILED: isize = -1;

/// A LocalAuthentication error code as an outcome.
#[cfg(target_os = "macos")]
#[cfg_attr(any(test, feature = "test-owner-auth"), allow(dead_code))]
fn classify(code: isize) -> Outcome {
    use objc2_local_authentication::LAError;
    match LAError(code) {
        LAError::AuthenticationFailed | LAError::BiometryLockout => Outcome::Failed,
        LAError::UserCancel
        | LAError::SystemCancel
        | LAError::AppCancel
        | LAError::UserFallback => Outcome::Cancelled,
        LAError::PasscodeNotSet => Outcome::Unavailable("no login password is set on this Mac"),
        LAError::NotInteractive => {
            Outcome::NotShown("no graphical session can show the macOS dialog")
        }
        _ => Outcome::Unavailable("macOS cannot verify the device owner on this Mac"),
    }
}

#[cfg(not(target_os = "macos"))]
#[cfg_attr(any(test, feature = "test-owner-auth"), allow(dead_code))]
fn system(_: &str, _: &mut dyn FnMut() -> Result<()>) -> Result<Outcome> {
    Ok(Outcome::Unavailable(
        "device-owner verification needs macOS",
    ))
}

/// Test double for the macOS verification. It exists only in `cfg(test)` builds and with the
/// `test-owner-auth` feature (`[dev-dependencies]` only; a release build does not compile with
/// it). Outcomes are scripted per thread and used up one verification at a time; nothing
/// passes for a whole process. Unscripted, it answers like a Mac that cannot show the dialog,
/// except that a spawned test binary reads `CONTINUO_TEST_OWNER_AUTH` (it has no other
/// channel).
#[cfg(any(test, feature = "test-owner-auth"))]
pub mod testing {
    use crate::v2::contract::{
        caller::{Decision, LocalConfirmer, LocalInput},
        confirm::ConfirmationRequest,
        effects::Assurance,
    };
    use crate::Result;
    use std::{
        cell::{Cell, RefCell},
        collections::VecDeque,
        path::{Path, PathBuf},
        sync::Arc,
        time::Duration,
    };

    /// What the simulated person does in the system dialog.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Outcome {
        Pass,
        Fail,
        Cancel,
        Unavailable,
        /// A dialog was asked for, and macOS says that there was none.
        NotShown,
        /// The dialog ends with something nobody knows the meaning of.
        Unclear,
    }

    thread_local! {
        static SCRIPT: RefCell<VecDeque<Outcome>> = const { RefCell::new(VecDeque::new()) };
        static SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static APPROVED: RefCell<Vec<(String, Assurance)>> = const { RefCell::new(Vec::new()) };
        static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        static SKEW: Cell<u64> = const { Cell::new(0) };
    }

    /// Let `time` pass on this thread, for the pause after declined dialogs only.
    pub fn later(time: Duration) {
        SKEW.set(SKEW.get() + time.as_secs());
    }

    pub(super) fn skew() -> u64 {
        SKEW.get()
    }

    pub(super) fn home() -> Option<PathBuf> {
        HOME.with_borrow(Clone::clone)
    }

    pub(super) fn within<T>(home: &Path, call: impl FnOnce() -> T) -> T {
        struct Restore(Option<PathBuf>);
        impl Drop for Restore {
            fn drop(&mut self) {
                HOME.set(self.0.take());
            }
        }
        let _restore = Restore(HOME.replace(Some(home.to_owned())));
        call()
    }

    /// A test confirmer approves `request`: it is logged ([`take_approved`]) and, only when the
    /// request needs the device owner, the simulated owner passes the macOS verification that
    /// `authorize` runs right after, for this one request. Presence requests script nothing,
    /// so a grade that is wrong shows up as a missing or an extra verification.
    pub fn approve(request: &ConfirmationRequest) -> Decision {
        APPROVED.with(|a| {
            a.borrow_mut()
                .push((request.method.clone(), request.assurance))
        });
        if request.assurance == Assurance::Owner {
            script([Outcome::Pass]);
        }
        Decision::Approve
    }

    /// The requests test confirmers approved on this thread, oldest first; clears the list.
    pub fn take_approved() -> Vec<(String, Assurance)> {
        APPROVED.with(|a| std::mem::take(&mut *a.borrow_mut()))
    }

    /// Wraps a test confirmer: whenever it approves, [`approve`] runs for that request.
    pub struct OwnerPresent<C>(pub C);

    impl<C: LocalConfirmer> LocalConfirmer for OwnerPresent<C> {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            match self.0.confirm(request) {
                Decision::Approve => approve(request),
                other => other,
            }
        }

        fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
            self.0.local_input()
        }
    }

    /// The next verifications on this thread end like this, in order.
    pub fn script(outcomes: impl IntoIterator<Item = Outcome>) {
        SCRIPT.with(|s| s.borrow_mut().extend(outcomes));
    }

    /// What the system dialog would have shown on this thread, oldest first; clears the list.
    pub fn take_shown() -> Vec<String> {
        SHOWN.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    fn unscripted() -> Outcome {
        match std::env::var("CONTINUO_TEST_OWNER_AUTH").as_deref() {
            Ok("pass") => Outcome::Pass,
            Ok("fail") => Outcome::Fail,
            Ok("cancel") => Outcome::Cancel,
            _ => Outcome::Unavailable,
        }
    }

    pub(super) fn evaluate(
        reason: &str,
        show: &mut dyn FnMut() -> Result<()>,
    ) -> Result<super::Outcome> {
        SHOWN.with(|s| s.borrow_mut().push(reason.to_owned()));
        let outcome = SCRIPT
            .with(|s| s.borrow_mut().pop_front())
            .unwrap_or_else(unscripted);
        if outcome != Outcome::Unavailable {
            show()?;
        }
        Ok(match outcome {
            Outcome::Pass => super::Outcome::Verified,
            Outcome::Fail => super::Outcome::Failed,
            Outcome::Cancel => super::Outcome::Cancelled,
            Outcome::Unavailable | Outcome::Unclear => {
                super::Outcome::Unavailable("the test double has no answer")
            }
            Outcome::NotShown => super::Outcome::NotShown("the test double showed nothing"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::{effects::EffectKind, Effects};

    #[test]
    fn the_dialog_names_the_operation_code_first_line_and_high_risk_kinds() {
        let mut effects = Effects::none();
        for _ in 0..5 {
            effects.push(EffectKind::ExecutableContent, None, "script");
        }
        for _ in 0..4 {
            effects.push(EffectKind::McpConnection, None, "server");
        }
        effects.push(EffectKind::Takeover, None, "takeover");
        effects.push(EffectKind::LayoutChange, None, "layout");
        let request = ConfirmationRequest {
            method: "local.takeover".into(),
            title: "换过去".into(),
            details: Vec::new(),
            binding: "3f9a1c2e".to_owned() + &"0".repeat(56),
            summary: vec!["交接 3 个 agent".into(), "second".into()],
            effects,
            assurance: Default::default(),
        };
        assert_eq!(
            reason(&request),
            "确认「换过去」（确认码 3F9A-1C2E）：交接 3 个 agent；需要机主验证：可执行内容 5、MCP 连接 4、交接"
        );
        let long = ConfirmationRequest {
            summary: vec!["x".repeat(500)],
            effects: Effects::none(),
            ..request
        };
        assert_eq!(
            reason(&long).chars().filter(|c| *c == 'x').count(),
            EXCERPT - 1
        );
    }

    #[test]
    fn this_build_reports_the_test_double() {
        assert_eq!(mode(), "test-double");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn local_authentication_errors_are_refusals() {
        assert_eq!(classify(-1), Outcome::Failed);
        assert_eq!(classify(-2), Outcome::Cancelled);
        assert_eq!(classify(-4), Outcome::Cancelled);
        assert_eq!(classify(-9), Outcome::Cancelled);
        assert!(matches!(classify(-5), Outcome::Unavailable(_)));
        assert!(matches!(classify(-1004), Outcome::NotShown(_)));
        assert!(matches!(classify(-12345), Outcome::Unavailable(_)));
    }
}
