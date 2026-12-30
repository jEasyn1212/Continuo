//! Cross-file checks for skill packages, snapshots, secrets and MCP.
use super::{id, invalid, Error, Map, Names, Result, SkillMetadata, Tree};
use super::{
    slips::{Fault, Slips},
    SnapshotFile, SnapshotVerifier,
};
use crate::v2::contract::redact;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::Path;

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
    #[serde(default)]
    branch: Option<String>,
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

/// M0 implementation. Unknown lock fields (including chunks) fail closed.
pub struct UnchunkedSnapshots;

impl SnapshotVerifier for UnchunkedSnapshots {
    fn verify(&self, root: &Path, paths: &Names) -> Result<Map<SnapshotFile>> {
        let tree = &Tree {
            root,
            paths: paths.clone(),
        };
        let mut files = Map::new();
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
            if !id(skill) || snapshots.is_empty() {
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
                    || s.branch.as_deref().is_some_and(|name| !git_branch(name))
                    || (s.subdir != "." && !relative(&s.subdir))
                    || s.license.trim().is_empty()
                    || s.root != format!("vendor/{}/{}", s.id, s.variant)
                {
                    return Err(invalid(lock, "invalid snapshot"));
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
                    let bytes = tree.read(path)?;
                    let sha256: [u8; 32] = Sha256::digest(&bytes).into();
                    hash.update(sha256);
                    files.insert(
                        path.clone(),
                        SnapshotFile {
                            sha256,
                            executable,
                            len: bytes.len() as u64,
                        },
                    );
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
        Ok(files)
    }
}

fn relative(path: &str) -> bool {
    !path.contains([':', '\\', '\0']) && !path.split('/').any(|s| matches!(s, "" | "." | ".."))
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

/// Prefix kept outside a credential handle at intake and when filling it.
pub(crate) fn credential_prefix(value: &str) -> &'static str {
    ["Bearer ", "Basic ", "Token "]
        .into_iter()
        .find(|p| value.starts_with(p))
        .unwrap_or("")
}

/// Configuration switches and short counts can have names like MCP_AUTH_ENABLED.
/// Import still requires an explicit choice before storing one in plaintext.
pub(crate) fn setting_literal(value: &str) -> bool {
    !value.is_empty()
        && value.len() < 8
        && (value.bytes().all(|b| b.is_ascii_digit())
            || matches!(
                value.to_ascii_lowercase().as_str(),
                "true" | "false" | "yes" | "no" | "on" | "off" | "none" | "null" | "auto"
            ))
}

/// References in a library need not follow the naming conventions used
/// when importing a bare name from a native configuration.
fn forwarded_env(raw: &str) -> bool {
    raw.strip_prefix("${env:")
        .and_then(|s| s.strip_suffix('}'))
        .is_some_and(|name| {
            !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && redact::suspect(name.as_bytes()).is_none()
                && !crate::v2::git::scan::secret_value(name)
        })
}

/// Keep reading existing libraries. Native names get the stricter intake check above.
pub(crate) fn bearer_env(raw: &str) -> bool {
    raw.strip_prefix("Bearer ${env:")
        .and_then(|s| s.strip_suffix('}'))
        .is_some_and(|name| {
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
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

pub(crate) fn git_remote(remote: &str) -> bool {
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

/// The plain name of a branch, as `git check-ref-format` takes it below `refs/heads/`. Never an
/// option, an expression (`main~1`, `@{u}`), a full ref or something that reads as a commit.
pub(crate) fn git_branch(name: &str) -> bool {
    let commit = matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit());
    !commit
        && (1..=200).contains(&name.len())
        && !matches!(name, "@" | "HEAD")
        && !name.starts_with(['-', '/'])
        && !name.starts_with("refs/")
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains(['~', '^', ':', '?', '*', '[', '\\'])
        && !name.chars().any(char::is_whitespace)
        && crate::v2::contract::display_safe(name) == name
        && super::nfc(name) == name
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn valid_query(url: &url::Url, secrets: &Names) -> bool {
    url.query_pairs().all(|(key, value)| {
        if key.contains("${secret:") {
            return false;
        }
        if (sensitive(&key) && !setting_literal(&value)) || value.contains("${secret:") {
            return value
                .strip_prefix("${secret:")
                .and_then(|v| v.strip_suffix('}'))
                .is_some_and(|id| secrets.contains(id));
        }
        true
    })
}

/// A rejected field of a connection: which one, for the page to mark, and what it has to be.
/// Never what it holds.
fn wrong(path: &str, field: &str, reason: &str) -> Error {
    invalid(path, format!("{field}：{reason}"))
        .details(serde_json::json!({ "path": path, "field": field }))
}

/// `headers.Authorization`: the name of a value, unless something else was put there.
fn entry(table: &str, key: &str) -> String {
    let name = key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && redact::suspect(key.as_bytes()).is_none();
    match name {
        true => format!("{table}.{key}"),
        false => table.to_owned(),
    }
}

const MCP_FIELDS: [&str; 10] = [
    "description",
    "transport",
    "url",
    "headers",
    "command",
    "args",
    "env",
    "cwd",
    "targets",
    "x",
];

pub(crate) fn check_mcp(path: &str, mcp: toml::Table, secrets: &Names) -> Result<()> {
    if mcp.keys().any(|k| !MCP_FIELDS.contains(&k.as_str())) {
        return Err(invalid(
            path,
            format!("有不认识的字段，可以用的是 {}", MCP_FIELDS.join("、")),
        )
        .details(serde_json::json!({ "path": path })));
    }
    if let Some(targets) = mcp.get("targets") {
        let fields = targets
            .as_table()
            .ok_or_else(|| wrong(path, "targets", "要写成一张表"))?;
        if fields.keys().any(|k| k != "exclude")
            || fields.get("exclude").is_some_and(|v| {
                v.as_array()
                    .is_none_or(|a| a.iter().any(|v| !v.as_str().is_some_and(id)))
            })
        {
            return Err(wrong(
                path,
                "targets.exclude",
                "targets 里只能有 exclude，内容是 agent 的 ID",
            ));
        }
    }
    if mcp.get("x").is_some_and(|v| {
        v.as_table()
            .is_none_or(|t| t.iter().any(|(k, v)| !id(k) || !v.is_table()))
    }) {
        return Err(wrong(path, "x", "每一项的名字是 agent 的 ID，内容是一张表"));
    }
    if mcp.get("args").is_some_and(|v| {
        v.as_array().is_none_or(|a| {
            a.iter()
                .any(|v| v.as_str().is_none_or(|s| s.contains("${secret:")))
        })
    }) {
        return Err(wrong(
            path,
            "args",
            "每一项都是文字，不能引用密钥；密钥放在 env 里",
        ));
    }
    for field in ["command", "cwd"] {
        if mcp.get(field).is_some_and(|v| {
            v.as_str()
                .is_none_or(|s| s.contains("${secret:") || s.contains(['\r', '\n']))
        }) {
            return Err(wrong(
                path,
                field,
                "是一行文字，不能引用密钥；密钥放在 env 里",
            ));
        }
    }
    let (unwanted, kind): (&[&str], _) = match mcp.get("transport").and_then(|s| s.as_str()) {
        Some("http") => (&["command", "args", "env", "cwd"], "http"),
        Some("stdio") => (&["url", "headers"], "stdio"),
        _ => return Err(wrong(path, "transport", "要写 http 或 stdio")),
    };
    if let Some(field) = unwanted.iter().find(|k| mcp.contains_key(**k)) {
        return Err(wrong(
            path,
            field,
            &format!("transport 是 {kind} 时不能有这个字段"),
        ));
    }
    if kind == "http" {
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
        if !url.is_some_and(|u| {
            matches!(u.scheme(), "http" | "https") && uncredentialed(&u) && valid_query(&u, secrets)
        }) {
            return Err(wrong(
                path,
                "url",
                "要写完整的 http 或 https 地址（URL），不能直接带账号、密码或密钥；查询参数里的密钥只能写成引用",
            ));
        }
    } else if !mcp
        .get("command")
        .and_then(|s| s.as_str())
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(wrong(path, "command", "transport 是 stdio 时必须填"));
    }
    for field in ["headers", "env"] {
        let Some(values) = mcp.get(field) else {
            continue;
        };
        let mut headers = Names::new();
        let table = values
            .as_table()
            .ok_or_else(|| wrong(path, field, "要写成一张表"))?;
        for (key, value) in table {
            let at = entry(field, key);
            let raw = value
                .as_str()
                .ok_or_else(|| wrong(path, &at, "要写成文字"))?;
            if field == "headers"
                && (raw.contains(['\r', '\n'])
                    || key.contains(['\r', '\n'])
                    || !headers.insert(key.to_ascii_lowercase()))
            {
                return Err(wrong(path, &at, "不能换行，名字也不能重复（不分大小写）"));
            }
            let value = if field == "env" {
                &raw[credential_prefix(raw).len()..]
            } else {
                raw.strip_prefix("Bearer ").unwrap_or(raw)
            };
            if sensitive(key)
                && !forwarded_env(raw)
                && !(field == "headers"
                    && key.eq_ignore_ascii_case("authorization")
                    && bearer_env(raw))
                && !setting_literal(raw)
                && !value
                    .strip_prefix("${secret:")
                    .and_then(|v| v.strip_suffix('}'))
                    .is_some_and(id)
            {
                if let Some(prefix) = ["Basic", "Token"]
                    .into_iter()
                    .find(|p| raw.strip_prefix(p).is_some_and(|s| s.starts_with(" ${")))
                {
                    return Err(wrong(
                        path,
                        &at,
                        &format!("知识库不支持带 {prefix} 前缀的引用。请核对服务支持的认证方式"),
                    ));
                }
                return Err(wrong(
                    path,
                    &at,
                    "这里放的是密钥，要写成引用 ${secret:名字}，不能直接写值",
                ));
            }
            for part in raw.split("${secret:").skip(1) {
                let (name, _) = part
                    .split_once('}')
                    .ok_or_else(|| wrong(path, &at, "引用密钥时少了右边的 }"))?;
                if !secrets.contains(name) {
                    return Err(wrong(path, &at, "引用的密钥不在知识库里，先添加这个密钥"));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn check(
    tree: &Tree,
    skills: &mut Names,
    connections: &Names,
    verifier: &dyn SnapshotVerifier,
    slips: &mut Slips,
) -> Result<(Map<SnapshotFile>, Names)> {
    let needs_attrs = tree.paths.contains(".gitattributes")
        || tree
            .paths
            .iter()
            .any(|p| p.starts_with("vendor/") || p.starts_with("skills/") || p.ends_with(".age"));
    if needs_attrs && tree.text(".gitattributes")?.replace("\r\n", "\n") != super::GITATTRIBUTES {
        return Err(invalid(
            ".gitattributes",
            "expected fixed format 1 attributes",
        ));
    }
    let paths: Names = tree
        .paths
        .iter()
        .filter(|p| p.starts_with("vendor/"))
        .cloned()
        .collect();
    let vendor = verifier.verify(tree.root, &paths)?;
    let mut third_party = Names::new();
    for path in &paths {
        let mut parts = path.split('/');
        let Some(name) = parts.nth(1).filter(|n| id(n)) else {
            return Err(invalid(path, "invalid vendor skill"));
        };
        if !tree.paths.contains(&format!("vendor/{name}/lock.toml")) {
            return Err(invalid(path, "missing vendor lock"));
        }
        if third_party.insert(name.to_owned()) && !skills.insert(name.to_owned()) {
            return Err(invalid(path, "duplicate vendor skill"));
        }
    }
    let mut verified = Names::new();
    for path in vendor.keys() {
        let mut parts = path.splitn(4, '/');
        let (Some("vendor"), Some(name), Some(variant), Some(file)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid("vendor", "invalid logical file"));
        };
        if !third_party.contains(name)
            || !id(variant)
            || !relative(file)
            || !vendor.contains_key(&format!("vendor/{name}/{variant}/SKILL.md"))
        {
            return Err(invalid("vendor", "invalid verified snapshot"));
        }
        verified.insert(name.to_owned());
    }
    if verified != third_party {
        return Err(invalid("vendor", "missing verified snapshot"));
    }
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
            let reason = format!("missing skill or invalid requires for {name}");
            slips.past::<()>(path, Fault::Skill, Err(invalid(path, reason)))?;
        }
        meta.check_fields(path)?;
        for variant in meta.variants.values() {
            if third_party.contains(name) {
                if !id(variant)
                    || !vendor.contains_key(&format!("vendor/{name}/{variant}/SKILL.md"))
                {
                    return Err(invalid(path, "missing locked variant"));
                }
            } else if !tree.paths.contains(&format!("skills/{name}.tar.age"))
                && !tree
                    .paths
                    .contains(&format!("skills/{name}/{variant}/SKILL.md"))
            {
                return Err(invalid(path, "missing variant SKILL.md"));
            }
        }
        check_binaries(tree, &format!("skills/{name}"), &meta.binary_sha256)?;
    }
    let names = secrets(tree)?;
    for name in connections {
        let path = format!("mcp/{name}.toml");
        check_mcp(&path, tree.toml(&path)?, &names)?;
    }
    Ok((vendor, names))
}

impl SkillMetadata {
    pub(crate) fn check_fields(&self, path: &str) -> Result<()> {
        if self
            .requires
            .iter()
            .chain(&self.exclude)
            .chain(self.variants.keys())
            .any(|v| !id(v))
            || self.variants.values().any(|v| !relative(v))
            || self
                .binary_sha256
                .iter()
                .any(|(p, d)| !relative(p) || !hex_digest(d))
        {
            return Err(invalid(path, "invalid skill metadata"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::git_branch;

    #[test]
    fn a_branch_is_a_plain_name() {
        for name in ["main", "release/2.x", "纸样", "feature/a_b-c", "v1.lock.d"] {
            assert!(git_branch(name), "{name}");
        }
        let oid = "4fd7dc1342c2fe9f3b086068ae89b02a7b722ec4";
        for name in [
            "",
            "@",
            "HEAD",
            "-x",
            "--upload-pack=x",
            "/a",
            "a/",
            "a//b",
            ".a",
            "a/.b",
            "a.",
            "a.lock",
            "a.lock/b",
            "a..b",
            "a b",
            "a\tb",
            "a\nb",
            "a~1",
            "a^",
            "a:b",
            "+a:b",
            "a?",
            "a*",
            "a[b",
            "a\\b",
            "@{-1}",
            "a@{u}",
            "refs/heads/main",
            "a\u{202e}b",
            "e\u{301}",
            oid,
        ] {
            assert!(!git_branch(name), "{name:?}");
        }
        assert!(!git_branch(&"a".repeat(201)));
    }
}
