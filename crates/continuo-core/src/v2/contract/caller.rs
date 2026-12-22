//! Who is calling (调用来源) and what they may do. The interface that receives a request builds the
//! `Caller`; request parameters never influence it. Only App and an interactive CLI can carry a
//! `LocalConfirmer`, and the constructors make that structural: Web, MCP, background and
//! non-interactive CLI callers have no way to attach one.
use super::{cancel::Cancel, confirm::ConfirmationRequest};
use crate::Result;
use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use zeroize::Zeroizing;

/// Secret bytes read on this machine; zeroed on drop.
pub type Secret = Zeroizing<Vec<u8>>;

/// Secure local input (本机安全输入): passphrases and secret values typed on this machine,
/// never carried by a request, a confirmation summary, a journal, a log or a response. Only an
/// interactive host (App dialog, controlling terminal with echo off) implements it, and only a
/// `LocalConfirmer` can hand it to the service, so Web, MCP, background and batch callers can
/// never provide one. Supplying input never authorizes anything by itself.
pub trait LocalInput {
    /// Ask the person to type back a value shown to them once (a new recovery passphrase).
    fn retype(&self, displayed_once: &SecretString) -> Result<SecretString>;
    /// Ask for an existing passphrase.
    fn passphrase(&self) -> Result<SecretString>;
    /// Ask for the value of secret `id`.
    fn value(&self, id: &str) -> Result<Secret>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    App,
    Cli,
    Web,
    Mcp,
    Background,
}

/// Interface policy: read is always allowed; the rest are opt-in per interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Persistent changes: library, local state or native files.
    pub write: bool,
    /// Contact a Git remote.
    pub network: bool,
    /// Touch this machine beyond the library: native agent files, devices, trust, local settings.
    pub admin: bool,
}

impl Policy {
    pub const READ_ONLY: Policy = Policy {
        write: false,
        network: false,
        admin: false,
    };
    pub const FULL: Policy = Policy {
        write: true,
        network: true,
        admin: true,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approve,
    Decline,
    /// The confirmer approved a different binding than the one presented (preview again).
    Stale,
}

/// Interface-side confirmation: a TTY prompt in the CLI, the App's native dialog. It sees the
/// binding digest, summary, effects and assurance, never secret values. For `Assurance::Owner`
/// its approval is followed by macOS device-owner verification in `authorize`.
pub trait LocalConfirmer: Send + Sync {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision;

    /// The secure input channel of the same interactive host, if it has one. `Service::call`
    /// installs it for the duration of one call.
    fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        None
    }
}

/// Approves exactly one binding digest; anything else is `Stale`, so a changed plan always
/// needs a new preview. The App no longer confirms with it alone (review B M3): its native
/// dialog must be confirmed too, and high-risk effects still need macOS to verify the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedBinding(String);

impl ApprovedBinding {
    pub fn new(binding: impl Into<String>) -> Self {
        Self(binding.into())
    }
}

impl LocalConfirmer for ApprovedBinding {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        if request.binding == self.0 {
            Decision::Approve
        } else {
            Decision::Stale
        }
    }
}

pub struct Caller {
    origin: Origin,
    policy: Policy,
    confirmer: Option<Box<dyn LocalConfirmer>>,
    cancel: Cancel,
}

impl Caller {
    /// The desktop App, with its own native dialog.
    pub fn app(policy: Policy, confirmer: Box<dyn LocalConfirmer>) -> Self {
        Self {
            origin: Origin::App,
            policy,
            confirmer: Some(confirmer),
            cancel: Cancel::new(),
        }
    }

    /// CLI attached to a terminal that can prompt the person.
    pub fn cli_interactive(policy: Policy, confirmer: Box<dyn LocalConfirmer>) -> Self {
        Self {
            origin: Origin::Cli,
            policy,
            confirmer: Some(confirmer),
            cancel: Cancel::new(),
        }
    }

    /// CLI without a terminal (scripts, pipes, `--quiet`).
    pub fn cli_batch(policy: Policy) -> Self {
        Self::without_confirmer(Origin::Cli, policy)
    }

    /// Browser through the loopback bridge. Local confirmation is sent to the App or CLI.
    pub fn web(policy: Policy) -> Self {
        Self::without_confirmer(Origin::Web, policy)
    }

    pub fn mcp(policy: Policy) -> Self {
        Self::without_confirmer(Origin::Mcp, policy)
    }

    /// launchd template or App timer.
    pub fn background(policy: Policy) -> Self {
        Self::without_confirmer(Origin::Background, policy)
    }

    fn without_confirmer(origin: Origin, policy: Policy) -> Self {
        Self {
            origin,
            policy,
            confirmer: None,
            cancel: Cancel::new(),
        }
    }

    /// Attach the interface's cancellation token (MCP `notifications/cancelled`).
    pub fn with_cancel(mut self, cancel: Cancel) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn cancel(&self) -> &Cancel {
        &self.cancel
    }

    /// Secure local input of the confirming host. Callers without a confirmer have none.
    pub fn local_input(&self) -> Option<Arc<dyn LocalInput + Send + Sync>> {
        self.confirmer.as_ref().and_then(|c| c.local_input())
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    pub fn can_confirm(&self) -> bool {
        self.confirmer.is_some()
    }

    pub(super) fn confirmer(&self) -> Option<&dyn LocalConfirmer> {
        self.confirmer.as_deref()
    }
}
