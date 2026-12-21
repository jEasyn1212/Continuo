//! A1 · single-target layout (`docs/m1-interfaces.md` § A1).
//!
//! Generates a layout with one `[[targets]]` binding and expands it with the common set into one
//! `ResolvedTarget` for A2 (render), A4 (import) and A6 (plan/apply). Anything beyond batch 1 is
//! refused, not guessed: a missing entry, a wrong repository, several targets, `native_profiles`,
//! a persona set, skills, MCP or encrypted notes → `blocked` or `invalid_format_v1`.
//! Stub: every function returns `not_implemented` before touching the file system.
use crate::{
    v2::{
        contract::{not_implemented, RepoFileChange, ResolvedTarget},
        library::Library,
    },
    Result,
};
use std::{collections::BTreeMap, path::Path};

const OWNER: &str = "A1";

/// The one binding of a generated layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSpec {
    /// Binding ID (format-1 ID).
    pub id: String,
    /// Adapter ID, e.g. `claude-code`.
    pub agent: String,
    /// Portable root: `~/…` or `${var:name}/…`, never absolute.
    pub home: String,
}

/// Change that writes `layouts/<layout>.toml` with exactly one target.
pub fn generate(layout: &str, target: &TargetSpec) -> Result<RepoFileChange> {
    let _ = (layout, target);
    Err(not_implemented("layout::single::generate", OWNER))
}

/// Expand the only target of `layouts/<layout>.toml` with the common set.
/// `home` expands `~/` and `${home}`; `vars` are `local.toml` overrides of layout `vars`.
/// The expanded root must not be a 0.7 data directory (callers check with `ServiceEnv`).
pub fn resolve(
    library: &Library,
    layout: &str,
    home: &Path,
    vars: &BTreeMap<String, String>,
) -> Result<ResolvedTarget> {
    let _ = (library, layout, home, vars);
    Err(not_implemented("layout::single::resolve", OWNER))
}
