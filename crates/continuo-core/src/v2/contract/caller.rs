//! Who is calling (调用来源) and what they may do. The interface that receives a request builds the
//! `Caller`; request parameters never influence it. Only App and an interactive CLI can carry a
//! `LocalConfirmer`, and the constructors make that structural: Web, MCP, background and
//! non-interactive CLI callers have no way to attach one.
use super::confirm::ConfirmationRequest;
use serde::{Deserialize, Serialize};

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

/// Interface-side confirmation: a TTY prompt in the CLI, a dialog or a pre-approved binding in
/// the App. It sees the binding digest, summary and effects, never secret values.
pub trait LocalConfirmer: Send + Sync {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision;
}

/// Approves exactly one binding digest, e.g. the one the App showed when the person pressed
/// "confirm". Anything else is `Stale`, so a changed plan always needs a new preview.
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
}

impl Caller {
    /// The desktop App, with its own dialog or `ApprovedBinding`.
    pub fn app(policy: Policy, confirmer: Box<dyn LocalConfirmer>) -> Self {
        Self {
            origin: Origin::App,
            policy,
            confirmer: Some(confirmer),
        }
    }

    /// CLI attached to a terminal that can prompt the person.
    pub fn cli_interactive(policy: Policy, confirmer: Box<dyn LocalConfirmer>) -> Self {
        Self {
            origin: Origin::Cli,
            policy,
            confirmer: Some(confirmer),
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
        }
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
