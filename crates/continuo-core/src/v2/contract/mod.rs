//! Frozen M1 contract (A0). Every package and interface builds on these types.
//! Changes are serialized through the integrator; see `docs/m1-interfaces.md`.
pub mod adapter;
pub mod api;
mod attempts;
pub(crate) mod b64;
pub mod caller;
pub mod cancel;
pub mod catalog;
pub mod confirm;
pub mod display;
pub mod effects;
pub mod error;
pub mod import;
pub(crate) mod limits;
pub mod links;
mod lock_line;
pub mod overview;
pub mod owner;
pub mod paths;
pub mod plan;
pub mod receipt;
pub mod redact;
pub mod repo;
pub mod target;
pub mod view;

pub use adapter::{
    Adapter, AdapterInfo, Capabilities, Capability, HostEnv, Instance, InstanceScope, Resource,
};
pub use age::secrecy::{ExposeSecret, SecretString};
pub(crate) use attempts::boot;
pub use caller::{
    ApprovedBinding, Caller, Decision, LocalConfirmer, LocalInput, Origin, Policy, Secret,
};
pub use cancel::Cancel;
pub use catalog::{catalog, operation, Access, Confirm, Operation};
pub(in crate::v2) use confirm::UNDETERMINED;
pub use confirm::{
    authorize, authorize_with, Confirmation, ConfirmationBinding, ConfirmationRequest,
};
pub use display::display_safe;
pub use effects::{Assurance, Effect, EffectKind, Effects, Tier};
pub use error::{not_implemented, Code};
pub use import::{
    Column, EntryKind, ImportClass, ImportContent, ImportItem, ImportSet, LoadMode, SecretHandle,
    SkipReason, Skipped, SourceRef,
};
pub use links::DirLink;
pub use paths::{LegacyDirs, LocalPaths, PathGuard, RoundLock, TxLock};
pub use plan::{
    node_sha256, Budget, BundleFile, Changeset, Degradation, FileChange, FileOp, Fragment,
    FragmentSource, NodeState, Ownership, Plan, PlanOp, StructFormat, Support,
};
pub use receipt::{OwnedRegion, OwnedState, Receipt, ReceiptEntry, Recovery, RecoveryReport};
pub use repo::{RepoBlob, RepoChangeset, RepoEntry, RepoFileChange};
pub use target::{
    Layer, ResolvedMcp, ResolvedNote, ResolvedOnDemand, ResolvedSkill, ResolvedTarget, SkillFile,
    SkillInstall,
};
pub use view::{FieldRule, MemoryView, NodeKind, PathScope, ReadOnlyView, ScopedView, Stat};

use sha2::{Digest, Sha256};

/// Lowercase hex SHA-256 of raw bytes. All v2 digests use this.
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// SHA-256 of the value's serde_json encoding. Contract types only use ordered
/// containers (`Vec`, `BTreeMap`), so the encoding is deterministic. Fails (never panics) when
/// a value cannot be encoded, e.g. a path that is not UTF-8.
pub fn digest_json(value: &impl serde::Serialize) -> crate::Result<String> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| Code::InvalidParams.err("a value cannot be encoded (paths must be UTF-8)"))?;
    Ok(sha256_hex(&bytes))
}

/// Format-1 ID rule, re-exported for contract checks.
pub fn is_id(value: &str) -> bool {
    crate::format_v1::is_id(value)
}

/// 64 lowercase hexadecimal characters.
pub fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
