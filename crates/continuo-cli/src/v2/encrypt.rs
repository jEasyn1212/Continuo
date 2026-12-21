//! D1 passes the arguments after "encrypt" and dispatches the resulting
//! operation through the same service as the library. Never open a user path.
use continuo_core::{v2::contract::is_id, Error, Result};
use serde_json::{json, Value};

pub fn parse(args: &[String]) -> Result<(&'static str, Value)> {
    let usage = || Error::new("usage", "continuo encrypt notes/ID.md | skills/ID");
    let [path] = args else { return Err(usage()) };
    let (kind, id) = if let Some(note) = path
        .strip_prefix("notes/")
        .and_then(|p| p.strip_suffix(".md"))
    {
        ("note", note)
    } else if let Some(skill) = path.strip_prefix("skills/") {
        ("skill", skill.strip_suffix('/').unwrap_or(skill))
    } else {
        return Err(usage());
    };
    if !is_id(id) {
        return Err(usage());
    }
    Ok(("library.encrypt", json!({"kind":kind,"id":id})))
}
