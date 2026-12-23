//! Stable error codes. Every v2 error is a `crate::Error` whose `code` is one of these strings,
//! so interfaces can switch on it. Messages are for people and may change; codes may not.
//! Messages and details never carry secret values, native file contents or remote credentials.
use crate::Error;
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The method is not in the catalog.
    UnknownMethod,
    /// Parameters fail the operation schema, or try to carry a local confirmation.
    InvalidParams,
    /// Request larger than 1 MiB.
    InputTooLarge,
    /// The caller's policy does not enable write, network or admin access for this operation.
    PermissionDenied,
    /// The actual plan needs a local interactive confirmation this caller cannot give.
    NeedsLocalConfirmation,
    /// The confirmation was given for a different binding; preview again.
    ConfirmationStale,
    /// The person declined the confirmation.
    ConfirmationDeclined,
    /// The branch exists in the contract but has no implementation yet. Never has side effects.
    NotImplemented,
    /// The plan contains a blocked degradation, an undetermined effect, or input outside the
    /// supported batch scope. Nothing was written.
    Blocked,
    /// A preview or plan digest no longer matches current inputs; preview again.
    PlanChanged,
    /// Bytes on disk differ from every state the transaction knows about; the scene is kept.
    ExternalChange,
    /// An unfinished write-ahead journal exists; recovery must run first.
    JournalPending,
    /// The local transaction lock is held by another process.
    Busy,
    /// Another sync round, or an operation that publishes or changes the remote, is running.
    Syncing,
    /// An agent that is installed did not say its version (too slow, failed). Not a version
    /// change and not a missing agent: nothing was written, and trying again is right.
    ProbeFailed,
    NotFound,
    AlreadyExists,
    /// The data repository fails format-1 validation (same code as `format_v1`).
    InvalidFormat,
    /// `repo_id` differs from the trusted repository.
    RepoMismatch,
    /// A path is outside the declared roots, escapes through a symlink, or is not portable.
    OutOfScope,
    /// A file exceeds the read or storage limit.
    TooLarge,
    /// The path is, contains, or lies inside a 0.7 data directory.
    LegacyPathRefused,
    /// Pre-commit or pre-push scan found secrets, absolute paths, symlinks, unreviewed binaries
    /// or unknown paths. Details list paths and rules only, never matched bytes.
    ScanRejected,
    /// Remote moved (non-fast-forward or concurrent push); nothing was forced.
    PushRejected,
    /// A Git subprocess failed, timed out or exceeded its output cap.
    GitFailed,
    /// Same code as `From<std::io::Error>` in `lib.rs`.
    Io,
    /// A contract invariant was broken inside Continuo.
    Internal,
    /// The interface cancelled the call before it committed anything (MCP
    /// `notifications/cancelled`, a closed Web request). Nothing was written.
    Cancelled,
}

impl Code {
    pub const ALL: [Code; 28] = [
        Code::UnknownMethod,
        Code::InvalidParams,
        Code::InputTooLarge,
        Code::PermissionDenied,
        Code::NeedsLocalConfirmation,
        Code::ConfirmationStale,
        Code::ConfirmationDeclined,
        Code::NotImplemented,
        Code::Blocked,
        Code::PlanChanged,
        Code::ExternalChange,
        Code::JournalPending,
        Code::Busy,
        Code::Syncing,
        Code::ProbeFailed,
        Code::NotFound,
        Code::AlreadyExists,
        Code::InvalidFormat,
        Code::RepoMismatch,
        Code::OutOfScope,
        Code::TooLarge,
        Code::LegacyPathRefused,
        Code::ScanRejected,
        Code::PushRejected,
        Code::GitFailed,
        Code::Io,
        Code::Internal,
        Code::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Code::UnknownMethod => "unknown_method",
            Code::InvalidParams => "invalid_params",
            Code::InputTooLarge => "input_too_large",
            Code::PermissionDenied => "permission_denied",
            Code::NeedsLocalConfirmation => "needs_local_confirmation",
            Code::ConfirmationStale => "confirmation_stale",
            Code::ConfirmationDeclined => "confirmation_declined",
            Code::NotImplemented => "not_implemented",
            Code::Blocked => "blocked",
            Code::PlanChanged => "plan_changed",
            Code::ExternalChange => "external_change",
            Code::JournalPending => "journal_pending",
            Code::Busy => "busy",
            Code::Syncing => "syncing",
            Code::ProbeFailed => "probe_failed",
            Code::NotFound => "not_found",
            Code::AlreadyExists => "already_exists",
            Code::InvalidFormat => "invalid_format_v1",
            Code::RepoMismatch => "repo_mismatch",
            Code::OutOfScope => "out_of_scope",
            Code::TooLarge => "too_large",
            Code::LegacyPathRefused => "legacy_path_refused",
            Code::ScanRejected => "scan_rejected",
            Code::PushRejected => "push_rejected",
            Code::GitFailed => "git_failed",
            Code::Io => "io_error",
            Code::Internal => "internal_error",
            Code::Cancelled => "cancelled",
        }
    }

    pub fn err(self, message: impl Into<String>) -> Error {
        Error::new(self.as_str(), message)
    }

    /// True when `error` carries this code.
    pub fn is(self, error: &Error) -> bool {
        error.code == self.as_str()
    }
}

/// The only way package stubs and unregistered operations fail. `what` names the function or
/// method, `owner` the package that will implement it. Callers must return this before any
/// file, Git or network access.
pub fn not_implemented(what: &str, owner: &str) -> Error {
    Code::NotImplemented
        .err(format!("{what} is not implemented yet ({owner})"))
        .details(json!({"what": what, "owner": owner}))
}
