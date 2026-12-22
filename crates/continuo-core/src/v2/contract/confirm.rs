//! Local confirmation bound to the actual plan (core-model 7.6, AGENTS.md).
//!
//! A confirmation is never a request parameter. `Service::call` prepares the real plan, builds a
//! `ConfirmationBinding` over the old content digest, target version, expanded operations and
//! scope, and asks the caller's `LocalConfirmer` about exactly that digest. Any change in those
//! inputs changes the digest, so an earlier approval becomes `confirmation_stale`. Callers
//! without a confirmer get `needs_local_confirmation` with the digest and summary.
//!
//! Review B M3: what the confirmation must prove comes from its effects
//! ([`Effects::assurance`]). Presence is the interface's own answer (`y` at the controlling
//! terminal, the App's native dialog). Owner adds macOS device-owner verification for this one
//! binding, run here after the interface approved, so no interface can leave it out
//! (`contract::owner`).
//!
//! Every line a request shows (summary, effect details, paths and entries) is redacted and
//! then made display-safe here (`contract::display`, recheck F1): names an agent can write
//! never reach a terminal, the App's dialog or the macOS prompt as control, direction or
//! invisible characters. Interfaces print only these lines.
use super::{
    caller::{Caller, Decision},
    catalog::Confirm,
    digest_json,
    display::display_safe,
    effects::{Assurance, Effect, Effects, Tier},
    error::Code,
    owner,
    redact::redact,
};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationBinding {
    pub method: String,
    /// Sorted target IDs, resource paths or entry IDs the plan touches.
    pub scope: Vec<String>,
    /// Digest of the current local content the plan was computed from
    /// (e.g. `Changeset` before-states, staging head, native bytes).
    pub before: String,
    /// Version the plan renders (e.g. `ResolvedTarget::digest()` or a commit ID).
    pub target_version: String,
    /// Digest of the expanded operations (e.g. `Changeset::digest()`).
    pub operations: String,
}

impl ConfirmationBinding {
    pub fn new(
        method: &str,
        mut scope: Vec<String>,
        before: impl Into<String>,
        target_version: impl Into<String>,
        operations: impl Into<String>,
    ) -> Self {
        scope.sort();
        scope.dedup();
        Self {
            method: method.into(),
            scope,
            before: before.into(),
            target_version: target_version.into(),
            operations: operations.into(),
        }
    }

    pub fn digest(&self) -> Result<String> {
        digest_json(self)
    }
}

/// What a confirmer is shown. Summary lines and effect details pass through `redact` first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    pub method: String,
    /// `ConfirmationBinding::digest()`.
    pub binding: String,
    /// Human-readable lines: affected targets and files, versions, counts.
    pub summary: Vec<String>,
    pub effects: Effects,
    /// What the confirmation must prove, from `effects` alone.
    #[serde(default)]
    pub assurance: Assurance,
}

impl ConfirmationRequest {
    /// Short form of the binding digest (`3F9A-1C2E`) that the CLI, the App's dialog and the
    /// macOS verification all show, so the person can see they are about the same change.
    pub fn code(&self) -> String {
        short_code(&self.binding)
    }
}

/// The first eight hex digits of a binding digest, upper case, in two groups.
pub fn short_code(binding: &str) -> String {
    let head: String = binding
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(8)
        .collect::<String>()
        .to_ascii_uppercase();
    match head.len() {
        8 => format!("{}-{}", &head[..4], &head[4..]),
        _ => head,
    }
}

/// Proof that the person approved one binding. Only `authorize` can create it, and it is not
/// `Clone`: `Service::call` hands it to that one commit, which consumes it. Every confirmation
/// is a new `authorize` call (and, for the device owner, a new macOS verification).
#[derive(Debug, PartialEq, Eq)]
pub struct Confirmation {
    binding: String,
}

impl Confirmation {
    pub fn binding(&self) -> &str {
        &self.binding
    }
}

/// A line as a confirmation shows it: credentials redacted, then display-safe.
fn shown(line: &str) -> String {
    display_safe(&redact(line))
}

/// Decide whether the prepared plan may proceed for this caller.
///
/// * undetermined effects → `blocked` (cannot be confirmed);
/// * no high-risk effect and the operation is not `Confirm::Always` → `Ok(None)`;
/// * otherwise the caller's confirmer must approve this exact binding, else
///   `needs_local_confirmation`, `confirmation_declined` or `confirmation_stale`;
/// * when the effects need the device owner, macOS must then verify them for this binding
///   (`contract::owner`); failure, cancellation or unavailability is `confirmation_declined`
///   with the reason. Callers without a confirmer never get that far, so MCP, Web, background
///   and batch calls never bring up a system dialog.
pub fn authorize(
    confirm: Confirm,
    caller: &Caller,
    binding: &ConfirmationBinding,
    effects: &Effects,
    summary: &[String],
) -> Result<Option<Confirmation>> {
    let tier = effects.tier();
    if tier == Tier::Pause {
        return Err(
            Code::Blocked.err("the effect of this change could not be determined; it stays paused")
        );
    }
    if confirm != Confirm::Always && tier == Tier::Auto {
        return Ok(None);
    }
    let request = ConfirmationRequest {
        method: binding.method.clone(),
        binding: binding.digest()?,
        summary: summary.iter().map(|line| shown(line)).collect(),
        effects: Effects(
            effects
                .0
                .iter()
                .map(|e| Effect {
                    kind: e.kind,
                    path: e.path.as_deref().map(shown),
                    entry: e.entry.as_deref().map(shown),
                    detail: shown(&e.detail),
                })
                .collect(),
        ),
        assurance: effects.assurance(),
    };
    let Some(confirmer) = caller.confirmer() else {
        return Err(Code::NeedsLocalConfirmation
            .err("confirm this change in the Continuo App or an interactive CLI")
            .details(json!({
                "method": request.method,
                "binding": request.binding,
                "code": request.code(),
                "assurance": request.assurance,
                "summary": request.summary,
                "effects": request.effects,
            })));
    };
    match confirmer.confirm(&request) {
        Decision::Approve => {
            if request.assurance == Assurance::Owner {
                owner::verify(&request)?;
            }
            Ok(Some(Confirmation {
                binding: request.binding,
            }))
        }
        Decision::Decline => Err(Code::ConfirmationDeclined.err("the change was not confirmed")),
        Decision::Stale => Err(Code::ConfirmationStale
            .err("the plan changed since it was confirmed; preview again")
            .details(json!({"binding": request.binding}))),
    }
}
