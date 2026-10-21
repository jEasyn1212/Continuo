//! Read-only, bounded directory navigation on the selected execution host. Never reads file bodies.
use crate::{native, Error, Result};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
pub fn browse(path: Option<&str>, hidden: bool) -> Result<Value> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| Error::new("directory_unavailable", "Home directory unavailable"))?;
    let path = path.map(PathBuf::from).unwrap_or(home.clone());
    if !path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err(Error::new("invalid_path", "Choose an absolute directory"));
    }
    native::guard(&path)?;
    let path = fs::canonicalize(&path)?;
    if !path.is_dir() {
        return Err(Error::new("invalid_path", "Choose an existing directory"));
    }
    let mut dirs = vec![];
    let mut truncated = false;
    for entry in fs::read_dir(&path)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            continue;
        }
        if entry.file_type()?.is_dir() {
            dirs.push(json!({"name":name,"path":entry.path()}));
        }
        if dirs.len() >= 500 {
            truncated = true;
            break;
        }
    }
    dirs.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(
        json!({"path":path,"parent":path.parent(),"home":home,"entries":dirs,"truncated":truncated,"read_only":true}),
    )
}
