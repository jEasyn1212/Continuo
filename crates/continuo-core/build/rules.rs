// The number of the rules a program checks a library with (`service::unchanged`): a digest of
// all the code they are built from. `build.rs` gives it to the program; nobody counts it up.
//
// It takes the whole crate, since a list of "the files with rules" would be wrong one day,
// and both lock files, of the workspace and of the App. So the App and the CLI built from the
// same code have the same number, although each only follows its own lock file, and an edit
// that was not committed gives another one.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

/// Relative to the root of the repository.
pub const CODE: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "apps/desktop/src-tauri/Cargo.lock",
    "crates/continuo-core/Cargo.toml",
    "crates/continuo-core/build.rs",
    "crates/continuo-core/build",
    "crates/continuo-core/src",
    "packaging/launchd/dev.continuo.sync.plist.template",
];

/// `None` when any of it cannot be read or is a link: such a build recognizes no record.
pub fn number(root: &Path, features: &[String]) -> Option<String> {
    let mut all = Sha256::new();
    let mut add = |part: &[u8]| {
        all.update((part.len() as u64).to_le_bytes());
        all.update(part);
    };
    add(features.join(" ").as_bytes());
    let mut left: Vec<String> = CODE.iter().rev().map(|p| p.to_string()).collect();
    while let Some(name) = left.pop() {
        let path = root.join(&name);
        let meta = fs::symlink_metadata(&path).ok()?;
        if meta.is_dir() {
            let mut names = Vec::new();
            for entry in fs::read_dir(&path).ok()? {
                names.push(format!("{name}/{}", entry.ok()?.file_name().to_str()?));
            }
            names.sort_unstable_by(|a, b| b.cmp(a));
            left.extend(names);
        } else if meta.is_file() {
            add(name.as_bytes());
            add(&fs::read(&path).ok()?);
        } else {
            return None;
        }
    }
    Some(all.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
