//! A2 · marked block transform (`docs/m1-interfaces.md` § A2).
//!
//! Pure text functions over the managed block between `START` and `END` marker lines. Bytes
//! outside the block are never changed. Duplicate, nested or unbalanced markers are errors
//! (`blocked`), never repaired. Recognizing legacy my-hub / my-skills blocks is C5's.
//! Stub: both functions return `not_implemented`.
use crate::{v2::contract::not_implemented, Result};

const OWNER: &str = "A2";

pub const START: &str = "<!-- continuo:start -->";
pub const END: &str = "<!-- continuo:end -->";

/// Body between the markers, `None` when the file has no block.
pub fn extract(text: &str, start: &str, end: &str) -> Result<Option<String>> {
    let _ = (text, start, end);
    Err(not_implemented(
        "adapter::transforms::marked::extract",
        OWNER,
    ))
}

/// New file text with the block set to `body` (inserted when absent, removed with its markers
/// when `body` is `None`). `current: None` means the file does not exist.
pub fn splice(current: Option<&str>, start: &str, end: &str, body: Option<&str>) -> Result<String> {
    let _ = (current, start, end, body);
    Err(not_implemented(
        "adapter::transforms::marked::splice",
        OWNER,
    ))
}
