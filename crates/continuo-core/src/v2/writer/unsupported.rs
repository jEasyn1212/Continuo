//! The M1 writer needs pinned Unix directories and POSIX link and mode semantics.
use super::{
    places::{DirId, Places},
    Code, NodeState, Result, Step, Writer,
};
use std::{collections::BTreeSet, ffi::OsString, path::Path};

fn unsupported<T>() -> Result<T> {
    Err(Code::Blocked.err("transactional native writes require Unix"))
}

pub(super) fn validate(_: &Path) -> Result<()> {
    unsupported()
}
pub(super) fn private_dir(_: &Path) -> Result<()> {
    unsupported()
}
pub(super) fn read(_: &Path) -> Result<Option<NodeState>> {
    unsupported()
}
pub(super) fn unfinished(_: &Path, _: usize) -> Result<bool> {
    unsupported()
}
pub(super) fn read_in(_: &Path, _: &[&str]) -> Result<Vec<Option<NodeState>>> {
    unsupported()
}
pub(super) fn detached(_: &BTreeSet<&Path>, _: &Path) -> bool {
    false
}
pub(super) fn read_among(_: &BTreeSet<&Path>, _: &Path) -> Result<Option<NodeState>> {
    unsupported()
}
pub(super) fn dir_id(_: &Path) -> Result<Option<DirId>> {
    unsupported()
}
pub(super) fn names(_: &Path) -> Result<Vec<OsString>> {
    unsupported()
}
pub(super) fn remove(_: &Path) -> Result<()> {
    unsupported()
}
pub(super) fn append(_: &Path, _: bool, _: &str) -> Result<()> {
    unsupported()
}
pub(super) fn sync_parent(_: &Path) -> Result<()> {
    unsupported()
}
pub(super) fn make_parent(_: &Path) -> Result<()> {
    unsupported()
}
pub(super) fn displaced(_: &Path) -> crate::Error {
    Code::Blocked.err("transactional native writes require Unix")
}

impl Writer {
    pub(super) fn drop_unfinished(&self, _: &Path, _: usize, _: &Places) -> Result<()> {
        unsupported()
    }

    pub(super) fn replace(
        &self,
        _: &str,
        _: &Path,
        _: &Option<NodeState>,
        _: &Option<NodeState>,
        _: &str,
        _: Option<Step<'_>>,
    ) -> Result<()> {
        unsupported()
    }
}
