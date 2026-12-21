//! Cross-file checks for the sample's unchunked snapshots, secrets and MCP.
use super::{id, invalid, Map, Names, Result, SkillMetadata, Tree};
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    snapshot: Vec<Snapshot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    id: String,
    variant: String,
    repo: String,
    commit: String,
    subdir: String,
    root: String,
    sha256: String,
    license: String,
    #[serde(default)]
    binary_sha256: Map<String>,
}

pub(super) fn hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn check_binaries(tree: &Tree, root: &str, approved: &Map<String>) -> Result<()> {
    for (relative, digest) in approved {
        let path = format!("{root}/{relative}");
        if !hex_digest(digest) || format!("{:x}", Sha256::digest(tree.read(&path)?)) != *digest {
            return Err(invalid(&path, "binary approval digest mismatch"));
        }
    }
    let prefix = format!("{root}/");
    for path in tree.paths.iter().filter(|p| p.starts_with(&prefix)) {
        if !approved.contains_key(&path[prefix.len()..]) {
            let bytes = tree.read(path)?;
            if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
                return Err(invalid(path, "missing binary approval digest"));
            }
        }
    }
    Ok(())
}

fn check_vendor(tree: &Tree, skills: &mut Names) -> Result<()> {
    let mut remaining: Names = tree
        .paths
        .iter()
        .filter(|p| p.starts_with("vendor/"))
        .cloned()
        .collect();
    for lock in tree.paths.iter().filter(|p| {
        p.starts_with("vendor/") && p.ends_with("/lock.toml") && p.matches('/').count() == 2
    }) {
        let skill = lock.split('/').nth(1).unwrap_or_default();
        let snapshots = tree.toml::<Lock>(lock)?.snapshot;
        if !id(skill) || snapshots.is_empty() || !skills.insert(skill.to_owned()) {
            return Err(invalid(lock, "invalid, empty or duplicate vendor skill"));
        }
        remaining.remove(lock);
        for s in snapshots {
            if s.id != skill
                || !id(&s.variant)
                || !matches!(s.commit.len(), 40 | 64)
                || !s
                    .commit
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || !git_remote(&s.repo)
                || s.subdir.is_empty()
                || s.license.trim().is_empty()
                || s.root != format!("vendor/{}/{}", s.id, s.variant)
            {
                return Err(invalid(lock, format!("invalid snapshot {}", s.id)));
            }
            let prefix = format!("{}/", s.root);
            if !remaining.contains(&format!("{prefix}SKILL.md")) {
                return Err(invalid(
                    lock,
                    format!("duplicate or missing {prefix}SKILL.md"),
                ));
            }
            check_binaries(tree, &s.root, &s.binary_sha256)?;
            let mut hash = Sha256::new();
            for path in tree.paths.iter().filter(|p| p.starts_with(&prefix)) {
                remaining.remove(path);
                #[cfg(unix)]
                let executable = {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::metadata(tree.root.join(path))?
                        .permissions()
                        .mode()
                        & 0o111
                        != 0
                };
                #[cfg(not(unix))]
                let executable = false;
                hash.update(&path.as_bytes()[prefix.len()..]);
                hash.update([0, u8::from(executable)]);
                hash.update(Sha256::digest(tree.read(path)?));
            }
            if format!("{:x}", hash.finalize()) != s.sha256 {
                return Err(invalid(
                    lock,
                    format!("{} snapshot digest mismatch", s.root),
                ));
            }
        }
    }
    if let Some(path) = remaining.first() {
        return Err(invalid(
            path,
            "missing matching vendor/<id>/lock.toml entry",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default)]
    local_only: Vec<String>,
    #[serde(default)]
    files: Vec<Ciphertext>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ciphertext {
    path: String,
    generation: u64,
    sha256: String,
}

fn secrets(tree: &Tree) -> Result<Names> {
    const MANIFEST: &str = "secrets/manifest.toml";
    const RECIPIENTS: &str = "secrets/recipients.toml";
    const RECOVERY: &str = "secrets/recovery-key.age";
    let mut encrypted = Names::new();
    for path in &tree.paths {
        if let Some(file) = path.strip_prefix("secrets/") {
            if path == MANIFEST
                || path == RECIPIENTS
                || path == RECOVERY
                || file
                    .strip_prefix("pending/")
                    .and_then(|n| n.strip_suffix(".toml"))
                    .is_some_and(id)
            {
                continue;
            }
            if !file.strip_suffix(".age").is_some_and(id) {
                return Err(invalid(path, "unexpected secret file"));
            }
        } else if !(path.starts_with("notes/")
            || path.starts_with("skills/") && path.matches('/').count() == 1)
        {
            continue;
        }
        if path.ends_with(".age") {
            encrypted.insert(path.clone());
        }
    }
    if encrypted.is_empty()
        && !tree.paths.contains(MANIFEST)
        && !tree.paths.contains(RECIPIENTS)
        && !tree.paths.contains(RECOVERY)
    {
        return Ok(Names::new());
    }
    let manifest: Manifest = tree.toml(MANIFEST)?;
    let recipients: toml::Table = tree.toml(RECIPIENTS)?;
    let generation = recipients
        .get("generation")
        .and_then(|n| n.as_integer())
        .filter(|&n| n > 0)
        .ok_or_else(|| invalid(RECIPIENTS, "invalid generation"))?;
    if !tree.paths.contains(RECOVERY) {
        return Err(invalid(RECOVERY, "missing recovery key envelope"));
    }
    let mut names = Names::new();
    for f in manifest.files {
        if !encrypted.remove(&f.path) || f.generation != generation as u64 {
            return Err(invalid(
                MANIFEST,
                format!("unexpected path or generation for {}", f.path),
            ));
        }
        if format!("{:x}", Sha256::digest(tree.read(&f.path)?)) != f.sha256 {
            return Err(invalid(
                MANIFEST,
                format!("{} ciphertext digest mismatch", f.path),
            ));
        }
        if let Some(file) = f.path.strip_prefix("secrets/") {
            names.insert(file.trim_end_matches(".age").to_owned());
        }
    }
    if let Some(path) = encrypted.first() {
        return Err(invalid(MANIFEST, format!("unlisted ciphertext {path}")));
    }
    for name in manifest.local_only {
        if name == "recovery-key" || !id(&name) || !names.insert(name.clone()) {
            return Err(invalid(
                MANIFEST,
                format!("invalid or duplicate local_only {name}"),
            ));
        }
    }
    Ok(names)
}

fn sensitive(key: &str) -> bool {
    let key = key.to_ascii_uppercase();
    ["TOKEN", "KEY", "SECRET", "PASSWORD", "AUTH"]
        .iter()
        .any(|word| key.contains(word))
}

fn uncredentialed(url: &url::Url) -> bool {
    url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

pub(super) fn git_remote(remote: &str) -> bool {
    if remote.contains("${")
        || remote.contains(['?', '#'])
        || remote.chars().any(char::is_whitespace)
    {
        return false;
    }
    // The SSH transport account "git" is not a password or personal credential.
    if let Some((host, repo)) = remote.strip_prefix("git@").and_then(|s| s.split_once(':')) {
        return !host.is_empty()
            && !host.contains(['@', '/'])
            && !repo.is_empty()
            && !repo.contains('@');
    }
    url::Url::parse(remote).is_ok_and(|url| {
        !url.path().trim_matches('/').is_empty()
            && match url.scheme() {
                "https" => uncredentialed(&url),
                "ssh" => {
                    url.host_str().is_some()
                        && matches!(url.username(), "" | "git")
                        && url.password().is_none()
                }
                _ => false,
            }
    })
}

fn valid_query(url: &url::Url, secrets: &Names) -> bool {
    url.query_pairs().all(|(key, value)| {
        if key.contains("${secret:") {
            return false;
        }
        if sensitive(&key) || value.contains("${secret:") {
            return value
                .strip_prefix("${secret:")
                .and_then(|v| v.strip_suffix('}'))
                .is_some_and(|id| secrets.contains(id));
        }
        true
    })
}

fn check_mcp(path: &str, mcp: toml::Table, secrets: &Names) -> Result<()> {
    let url = mcp
        .get("url")
        .and_then(|s| s.as_str())
        .filter(|s| {
            !s.split('?')
                .next()
                .unwrap_or_default()
                .contains("${secret:")
        })
        .and_then(|s| url::Url::parse(s).ok());
    match mcp.get("transport").and_then(|s| s.as_str()) {
        Some("http")
            if url.is_some_and(|u| {
                matches!(u.scheme(), "http" | "https")
                    && uncredentialed(&u)
                    && valid_query(&u, secrets)
            }) && !["command", "args", "env", "cwd"]
                .iter()
                .any(|k| mcp.contains_key(*k)) =>
        {
            ()
        }
        Some("stdio")
            if mcp
                .get("command")
                .and_then(|s| s.as_str())
                .is_some_and(|s| !s.trim().is_empty())
                && !mcp.contains_key("url")
                && !mcp.contains_key("headers") =>
        {
            ()
        }
        _ => return Err(invalid(path, "invalid transport, URL or command")),
    }
    for field in ["headers", "env"] {
        let Some(values) = mcp.get(field) else {
            continue;
        };
        for (key, value) in values.as_table().ok_or_else(|| invalid(path, field))? {
            let raw = value
                .as_str()
                .ok_or_else(|| invalid(path, "expected string value"))?;
            let value = raw.strip_prefix("Bearer ").unwrap_or(raw);
            if sensitive(key)
                && !value
                    .strip_prefix("${secret:")
                    .and_then(|v| v.strip_suffix('}'))
                    .is_some_and(id)
            {
                return Err(invalid(path, format!("{key} requires a secret reference")));
            }
            for part in raw.split("${secret:").skip(1) {
                let (name, _) = part
                    .split_once('}')
                    .ok_or_else(|| invalid(path, "unclosed secret reference"))?;
                if !secrets.contains(name) {
                    return Err(invalid(path, format!("unknown secret {name}")));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn check(tree: &Tree, skills: &mut Names, connections: &Names) -> Result<()> {
    const ATTRS: &str = concat!(
        "*.md merge=continuo\n",
        "*.toml merge=continuo\n",
        "skills/** -text\n",
        "vendor/** -text -merge\n",
        "*.age binary\n",
        "*.part-[0-9]* binary\n",
    );
    let needs_attrs = tree.paths.contains(".gitattributes")
        || tree
            .paths
            .iter()
            .any(|p| p.starts_with("vendor/") || p.starts_with("skills/") || p.ends_with(".age"));
    if needs_attrs && tree.text(".gitattributes")?.replace("\r\n", "\n") != ATTRS {
        return Err(invalid(
            ".gitattributes",
            "expected fixed format 1 attributes",
        ));
    }
    check_vendor(tree, skills)?;
    for skill in skills.iter() {
        let root = format!("skills/{skill}");
        if tree.paths.contains(&format!("{root}/SKILL.md"))
            && !tree.paths.contains(&format!("skills.d/{skill}.toml"))
        {
            check_binaries(tree, &root, &Map::new())?;
        }
    }
    for path in tree.paths.iter().filter(|p| p.starts_with("skills.d/")) {
        let name = path
            .trim_start_matches("skills.d/")
            .trim_end_matches(".toml");
        let meta: SkillMetadata = tree.toml(path)?;
        if !skills.contains(name)
            || meta
                .requires
                .iter()
                .any(|r| !skills.contains(r) || r == name)
        {
            return Err(invalid(
                path,
                format!("missing skill or invalid requires for {name}"),
            ));
        }
        check_binaries(tree, &format!("skills/{name}"), &meta.binary_sha256)?;
    }
    let names = secrets(tree)?;
    for name in connections {
        let path = format!("mcp/{name}.toml");
        check_mcp(&path, tree.toml(&path)?, &names)?;
    }
    Ok(())
}
