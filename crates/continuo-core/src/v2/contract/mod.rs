//! Frozen M1 contract (A0). Every package and interface builds on these types.
//! Changes are serialized through the integrator; see `docs/m1-interfaces.md`.
pub mod adapter;
pub mod api;
pub(crate) mod b64;
pub mod caller;
pub mod catalog;
pub mod confirm;
pub mod effects;
pub mod error;
pub mod import;
pub mod paths;
pub mod plan;
pub mod receipt;
pub mod repo;
pub mod target;
pub mod view;

pub use adapter::{Adapter, AdapterInfo, Capabilities, Capability, HostEnv, Instance, Resource};
pub use caller::{ApprovedBinding, Caller, Decision, LocalConfirmer, Origin, Policy};
pub use catalog::{catalog, operation, Access, Confirm, Operation};
pub use confirm::{authorize, Confirmation, ConfirmationBinding, ConfirmationRequest};
pub use effects::{Effect, EffectKind, Effects, Tier};
pub use error::{not_implemented, Code};
pub use import::{
    Column, EntryKind, ImportClass, ImportContent, ImportItem, ImportSet, LoadMode, SecretHandle,
    SkipReason, Skipped, SourceRef,
};
pub use paths::{LegacyDirs, LocalPaths, TxLock};
pub use plan::{
    BundleFile, Changeset, Degradation, FileChange, FileOp, NodeState, Plan, StructFormat, Support,
};
pub use receipt::{OwnedRegion, OwnedState, Receipt, ReceiptEntry, Recovery, RecoveryReport};
pub use repo::{RepoBlob, RepoChangeset, RepoFileChange};
pub use target::{
    Layer, ResolvedMcp, ResolvedNote, ResolvedOnDemand, ResolvedSkill, ResolvedTarget, SkillInstall,
};
pub use view::{MemoryView, NodeKind, ReadOnlyView, ScopedView, Stat};

use sha2::{Digest, Sha256};

/// Lowercase hex SHA-256 of raw bytes. All v2 digests use this.
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// SHA-256 of the value's serde_json encoding. Contract types only use ordered
/// containers (`Vec`, `BTreeMap`), so the encoding is deterministic.
pub fn digest_json(value: &impl serde::Serialize) -> String {
    sha256_hex(&serde_json::to_vec(value).expect("contract types serialize"))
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
