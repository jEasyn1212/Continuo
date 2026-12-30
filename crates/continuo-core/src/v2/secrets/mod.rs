//! C2. Device-only drafts, serial encrypted publication and local copy install.
pub mod encrypt;
pub mod envelope;
pub mod grants;
pub mod identity;
pub mod publish;
pub mod sealed;

use crate::{
    v2::contract::{is_id, Code},
    Error, Result,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
pub(crate) const MAX: usize = 50 * 1024 * 1024;
const LIST: &str = "secrets/recipients.toml";
const MANIFEST: &str = "secrets/manifest.toml";
const WRAP: &str = "secrets/recovery-key.age";

fn blocked() -> Error {
    Code::Blocked
        .err("sensitive operation paused; verify device, recipients and publication state locally")
}
fn invalid() -> Error {
    Code::InvalidFormat.err("invalid encrypted entry or recipient metadata")
}
/// Why nothing was typed. A host's own error is never passed on, only that the person stopped.
fn refused(e: Error) -> Error {
    match e.code == Code::ConfirmationDeclined.as_str() {
        true => Code::ConfirmationDeclined
            .err("没有输入完，什么都没有改")
            .details(json!({"reason": "input_cancelled"})),
        false => blocked(),
    }
}

fn checked(s: &str) -> Result<&str> {
    if is_id(s) {
        Ok(s)
    } else {
        Err(invalid())
    }
}
fn parse<T: DeserializeOwned>(data: &[u8]) -> Result<T> {
    std::str::from_utf8(data)
        .ok()
        .and_then(|s| toml::from_str(s).ok())
        .ok_or_else(invalid)
}
fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    toml_edit::ser::to_string(value)
        .map(String::into_bytes)
        .map_err(|_| invalid())
}
