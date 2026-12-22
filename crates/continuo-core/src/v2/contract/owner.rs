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
//! * The system dialog shows the operation, the binding's short code and the first summary
//!   line; the CLI and the App show the same code next to the full summary.
//! * A verification is good for one binding digest, once: every request gets a fresh
//!   `LAContext` with no reuse window, and the result is redeemed in `authorize` against that
//!   digest and a one-time nonce. It never leaves this module, so it cannot be replayed for a
//!   changed plan or a second call.
//! * Failure, cancellation, a timeout and unavailability (not macOS, no login password, no
//!   graphical session) are refusals, with the reason in the error.
//! * Nothing turns it off: no environment variable, configuration key or argument. The test
//!   double below exists only under `cfg(test)` or the `test-owner-auth` feature, which only
//!   `[dev-dependencies]` enable and which a release build refuses to compile.
//!
//! Remaining risk: whoever controls this Mac's desktop and knows the login password (or has a
//! registered finger) can pass the verification. It proves the device owner, not intent.
//!
//! [`Assurance::Owner`]: super::effects::Assurance::Owner
use super::{confirm::ConfirmationRequest, error::Code};
use crate::{Error, Result};
use serde_json::json;
use std::{collections::BTreeSet, sync::Mutex};

#[cfg(all(feature = "test-owner-auth", not(debug_assertions)))]
compile_error!(
    "`test-owner-auth` replaces the macOS device-owner verification with a test double; \
     it is only for debug test builds and can never be part of a release build"
);

/// Longest summary excerpt in the system dialog.
const EXCERPT: usize = 120;

/// How the system verification ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Verified,
    Failed,
    Cancelled,
    /// The verification cannot run here; the text says why.
    Unavailable(&'static str),
}

/// Ask macOS to verify the device owner for `request`, then redeem the result for its binding.
pub(super) fn verify(request: &ConfirmationRequest) -> Result<()> {
    let code = request.code();
    match evaluate(&reason(request)) {
        Outcome::Verified => Proof::issue(&request.binding).redeem(&request.binding),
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
        Outcome::Unavailable(why) => Err(refused(
            &code,
            "unavailable",
            Some(why),
            "this change needs macOS to verify the device owner (Touch ID or login password), \
             which is not available here; nothing was changed",
        )),
    }
}

/// What the macOS dialog says Continuo is trying to do: the operation, the short code and the
/// first summary line (already redacted by `authorize`).
pub fn reason(request: &ConfirmationRequest) -> String {
    let head = format!("确认 {}（确认码 {}）", request.method, request.code());
    match request.summary.first().map(|line| excerpt(line)) {
        Some(line) if !line.is_empty() => format!("{head}：{line}"),
        _ => head,
    }
}

fn excerpt(line: &str) -> String {
    let line = line.trim();
    if line.chars().count() <= EXCERPT {
        return line.to_owned();
    }
    let mut out: String = line.chars().take(EXCERPT - 1).collect();
    out.push('…');
    out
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

/// Nonces of verifications already redeemed in this process.
static REDEEMED: Mutex<BTreeSet<u128>> = Mutex::new(BTreeSet::new());

/// One successful verification: for one binding, redeemable once. Only `verify` issues and
/// redeems it.
struct Proof {
    binding: String,
    nonce: u128,
}

impl Proof {
    fn issue(binding: &str) -> Self {
        Self {
            binding: binding.to_owned(),
            nonce: rand::random(),
        }
    }

    fn redeem(self, binding: &str) -> Result<()> {
        if self.binding != binding {
            return Err(Code::ConfirmationStale
                .err("the macOS verification was for a different change; confirm again"));
        }
        let mut used = REDEEMED
            .lock()
            .map_err(|_| Code::Internal.err("the verification record is unavailable"))?;
        if !used.insert(self.nonce) {
            return Err(
                Code::ConfirmationDeclined.err("a macOS verification counts once; confirm again")
            );
        }
        Ok(())
    }
}

#[cfg(not(any(test, feature = "test-owner-auth")))]
fn evaluate(reason: &str) -> Outcome {
    system(reason)
}

#[cfg(any(test, feature = "test-owner-auth"))]
fn evaluate(reason: &str) -> Outcome {
    testing::evaluate(reason)
}

/// LocalAuthentication `deviceOwnerAuthentication`, blocking this thread until the person
/// answers, cancels, or the dialog times out. The reply arrives on a private queue, so the
/// calling thread (the CLI's main thread, the App's worker) only waits.
#[cfg(target_os = "macos")]
#[cfg_attr(any(test, feature = "test-owner-auth"), allow(dead_code))]
fn system(reason: &str) -> Outcome {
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
        return classify(error.code());
    }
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
    match code {
        Ok(0) => Outcome::Verified,
        Ok(code) => classify(code),
        Err(_) => Outcome::Cancelled,
    }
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
            Outcome::Unavailable("no graphical session can show the macOS dialog")
        }
        _ => Outcome::Unavailable("macOS cannot verify the device owner on this Mac"),
    }
}

#[cfg(not(target_os = "macos"))]
#[cfg_attr(any(test, feature = "test-owner-auth"), allow(dead_code))]
fn system(_: &str) -> Outcome {
    Outcome::Unavailable("device-owner verification needs macOS")
}

/// Test double for the macOS verification. It exists only in `cfg(test)` builds and with the
/// `test-owner-auth` feature (`[dev-dependencies]` only; a release build does not compile with
/// it). Unless a test scripts an outcome, it answers like a Mac that cannot show the dialog.
#[cfg(any(test, feature = "test-owner-auth"))]
pub mod testing {
    use std::{
        cell::RefCell,
        collections::VecDeque,
        sync::atomic::{AtomicU8, Ordering},
    };

    /// What the simulated person does in the system dialog.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Outcome {
        Pass,
        Fail,
        Cancel,
        Unavailable,
    }

    /// Process default when nothing is scripted on the thread: unset, then read once from the
    /// test-only `CONTINUO_TEST_OWNER_AUTH` (a spawned test binary has no other channel).
    static DEFAULT: AtomicU8 = AtomicU8::new(UNSET);
    const UNSET: u8 = u8::MAX;

    thread_local! {
        static SCRIPT: RefCell<VecDeque<Outcome>> = const { RefCell::new(VecDeque::new()) };
        static SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// The next verifications on this thread end like this, in order.
    pub fn script(outcomes: impl IntoIterator<Item = Outcome>) {
        SCRIPT.with(|s| s.borrow_mut().extend(outcomes));
    }

    /// Verifications in this process that nothing scripted end like this.
    pub fn set_default(outcome: Outcome) {
        DEFAULT.store(outcome as u8, Ordering::SeqCst);
    }

    /// What the system dialog would have shown on this thread, oldest first; clears the list.
    pub fn take_shown() -> Vec<String> {
        SHOWN.with(|s| std::mem::take(&mut *s.borrow_mut()))
    }

    fn decode(value: u8) -> Option<Outcome> {
        [
            Outcome::Pass,
            Outcome::Fail,
            Outcome::Cancel,
            Outcome::Unavailable,
        ]
        .into_iter()
        .find(|o| *o as u8 == value)
    }

    fn default() -> Outcome {
        let value = DEFAULT.load(Ordering::SeqCst);
        if let Some(outcome) = decode(value) {
            return outcome;
        }
        let outcome = match std::env::var("CONTINUO_TEST_OWNER_AUTH").as_deref() {
            Ok("pass") => Outcome::Pass,
            Ok("fail") => Outcome::Fail,
            Ok("cancel") => Outcome::Cancel,
            _ => Outcome::Unavailable,
        };
        let _ = DEFAULT.compare_exchange(UNSET, outcome as u8, Ordering::SeqCst, Ordering::SeqCst);
        outcome
    }

    pub(super) fn evaluate(reason: &str) -> super::Outcome {
        SHOWN.with(|s| s.borrow_mut().push(reason.to_owned()));
        let outcome = SCRIPT
            .with(|s| s.borrow_mut().pop_front())
            .unwrap_or_else(default);
        match outcome {
            Outcome::Pass => super::Outcome::Verified,
            Outcome::Fail => super::Outcome::Failed,
            Outcome::Cancel => super::Outcome::Cancelled,
            Outcome::Unavailable => super::Outcome::Unavailable("the test double has no answer"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_is_for_one_binding_and_counts_once() {
        let stale = Proof::issue("a").redeem("b").unwrap_err();
        assert_eq!(stale.code, "confirmation_stale");
        let nonce = rand::random();
        Proof {
            binding: "a".into(),
            nonce,
        }
        .redeem("a")
        .unwrap();
        let replay = Proof {
            binding: "a".into(),
            nonce,
        }
        .redeem("a")
        .unwrap_err();
        assert_eq!(replay.code, "confirmation_declined");
    }

    #[test]
    fn the_dialog_names_the_operation_code_and_first_summary_line() {
        let request = ConfirmationRequest {
            method: "local.takeover".into(),
            binding: "3f9a1c2e".to_owned() + &"0".repeat(56),
            summary: vec!["接管 3 个 agent".into(), "second".into()],
            effects: Default::default(),
            assurance: Default::default(),
        };
        assert_eq!(
            reason(&request),
            "确认 local.takeover（确认码 3F9A-1C2E）：接管 3 个 agent"
        );
        let long = ConfirmationRequest {
            summary: vec!["x".repeat(500)],
            ..request
        };
        assert_eq!(
            reason(&long).chars().filter(|c| *c == 'x').count(),
            EXCERPT - 1
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn local_authentication_errors_are_refusals() {
        assert_eq!(classify(-1), Outcome::Failed);
        assert_eq!(classify(-2), Outcome::Cancelled);
        assert_eq!(classify(-4), Outcome::Cancelled);
        assert_eq!(classify(-9), Outcome::Cancelled);
        assert!(matches!(classify(-5), Outcome::Unavailable(_)));
        assert!(matches!(classify(-1004), Outcome::Unavailable(_)));
        assert!(matches!(classify(-12345), Outcome::Unavailable(_)));
    }
}
