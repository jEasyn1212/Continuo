//! A4 · read-only import and review (`docs/m1-interfaces.md` § A4).
//!
//! Scans the chosen root through the adapter and the host's `ReadOnlyView`, shows sources,
//! repository targets and content digests, and on commit hands over only a `RepoChangeset`
//! (for A5). Native files are never written. The preview digest covers the source bytes, the
//! library state, the selection and `parent`, so any change after the preview makes `commit`
//! fail with `plan_changed`. Items carry their effects; batch 1 imports none that have any.
//! Stub: both functions return `not_implemented`.
use crate::{
    v2::{
        contract::{
            api::ImportPreview, not_implemented, Adapter, Instance, ReadOnlyView, RepoChangeset,
        },
        library::Library,
    },
    Result,
};
use std::path::Path;

const OWNER: &str = "A4";

/// Everything one import reads. Built by the service (A6).
pub struct ImportRequest<'a> {
    pub library: &'a Library,
    pub adapter: &'a dyn Adapter,
    pub instance: &'a Instance,
    /// Built by the host from `adapter.scope(instance).read` (and its field rules).
    pub view: &'a dyn ReadOnlyView,
    /// Staging `main` at preview time; becomes `RepoChangeset::parent`.
    pub parent: Option<&'a str>,
    /// User home, to store the root as a portable `~/…` path in the generated layout.
    pub home: &'a Path,
    /// Layout to create when the library has none yet (batch 1: one target per layout).
    pub layout: &'a str,
    /// Limit to these proposed IDs; `None` means everything importable.
    pub select: Option<&'a [String]>,
}

/// Build the review: items, skipped things and the exact repository change set.
pub fn preview(request: &ImportRequest) -> Result<ImportPreview> {
    let _ = request;
    Err(not_implemented("import::preview", OWNER))
}

/// Recompute the preview, require `expected == preview.digest` (else `plan_changed`), and
/// return exactly its change set.
pub fn commit(request: &ImportRequest, expected: &str) -> Result<RepoChangeset> {
    let _ = (request, expected);
    Err(not_implemented("import::commit", OWNER))
}
