//! Scan rules shared by the pre-commit and pre-push checks. They look at one path and its exact
//! bytes and return rule names, never the matched text. Keyword rules miss things; they are a
//! last line of defence, not a security guarantee (`docs/sync.md`).
use crate::format_v1::is_id;

/// Files above this size are refused (`docs/sync.md`, 50 MB).
pub(super) const MAX_FILE: u64 = 50 * 1024 * 1024;

pub(super) const SECRET: &str = "secret_value";
pub(super) const ABSOLUTE: &str = "absolute_path";
pub(super) const SYMLINK: &str = "symlink";
pub(super) const SUBMODULE: &str = "submodule";
pub(super) const BINARY: &str = "unreviewed_binary";
pub(super) const UNKNOWN: &str = "unknown_path";
pub(super) const GIT_METADATA: &str = "git_metadata";
pub(super) const TOO_LARGE: &str = "too_large";
pub(super) const EXECUTABLE: &str = "unexpected_executable";
pub(super) const CIPHERTEXT: &str = "invalid_ciphertext";
pub(super) const ATTRIBUTES: &str = "gitattributes";

/// Path shape problems that make a path unusable even for a deletion.
pub(super) fn shape(path: &str) -> Option<&'static str> {
    let segments: Vec<&str> = path.split('/').collect();
    if path.is_empty()
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || segments
            .iter()
            .any(|s| s.is_empty() || *s == "." || *s == "..")
    {
        return Some(UNKNOWN);
    }
    let only_root_attributes = segments.len() == 1 && segments[0] == ".gitattributes";
    if !only_root_attributes
        && segments.iter().any(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                ".git" | ".gitattributes" | ".gitignore" | ".gitmodules" | ".lfsconfig"
            )
        })
    {
        return Some(GIT_METADATA);
    }
    None
}

/// The format-1 path whitelist (`format_v1::validate` path table, `docs/sync.md` whitelist).
/// Cross-file rules (references, locks, manifests) stay with `format_v1::validate`.
pub(crate) fn known(path: &str) -> bool {
    let (dir, file) = path.split_once('/').unwrap_or(("", path));
    let name = file.split('.').next().unwrap_or_default();
    match dir {
        "" => matches!(file, "continuo.toml" | ".gitattributes" | "README.md"),
        "notes" => is_id(name) && matches!(file.strip_prefix(name), Some(".md" | ".md.age")),
        "skills" => match file.split_once('/') {
            Some((skill, rest)) => is_id(skill) && !rest.is_empty(),
            None => is_id(name) && file.strip_prefix(name) == Some(".tar.age"),
        },
        "sets" | "layouts" | "mcp" => is_id(name) && file.strip_prefix(name) == Some(".toml"),
        "adapters" | "skills.d" => file.strip_suffix(".toml").is_some_and(is_id),
        "deleted" => file.split_once('/').is_some_and(|(kind, leaf)| {
            matches!(
                kind,
                "notes" | "skills" | "mcp" | "sets" | "layouts" | "secrets" | "adapters"
            ) && leaf.strip_suffix(".toml").is_some_and(is_id)
        }),
        "secrets" | "vendor" => !file.is_empty(),
        _ => false,
    }
}

/// Only skill package files may carry the executable bit (format v1 section 1).
pub(super) fn may_execute(path: &str) -> bool {
    let depth = path.split('/').count();
    (path.starts_with("skills/") && depth >= 3) || (path.starts_with("vendor/") && depth >= 4)
}

/// Content verdict for one file.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Verdict {
    pub rules: Vec<&'static str>,
    /// Not UTF-8 or contains NUL: allowed only with a recorded review digest.
    pub binary: bool,
}

/// Check one file's bytes. Ciphertext must look like age and is not keyword-scanned. `local`
/// lists this machine's own directories (see `Host::roots`), refused like the fixed roots.
pub(super) fn content(path: &str, bytes: &[u8], local: &[String]) -> Verdict {
    let mut verdict = Verdict::default();
    if bytes.len() as u64 > MAX_FILE {
        verdict.rules.push(TOO_LARGE);
        return verdict;
    }
    if path.ends_with(".age") {
        if !(bytes.starts_with(b"age-encryption.org/v1\n")
            || bytes.starts_with(b"-----BEGIN AGE ENCRYPTED FILE-----"))
        {
            verdict.rules.push(CIPHERTEXT);
        }
        return verdict;
    }
    if path == ".gitattributes" && bytes != crate::format_v1::GITATTRIBUTES.as_bytes() {
        verdict.rules.push(ATTRIBUTES);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => {
            verdict
                .rules
                .extend(text_rules(text, !path.starts_with("vendor/"), local))
        }
        _ => verdict.binary = true,
    }
    verdict
}

/// Rules for free text (file content or a commit message).
pub(super) fn text_rules(text: &str, entropy: bool, local: &[String]) -> Vec<&'static str> {
    let mut rules = Vec::new();
    if private_key(text)
        || text.contains("AGE-SECRET-KEY-1")
        || token_prefix(text)
        || bearer(text)
        || url_credentials(text)
        || query_secret(text)
        || jwt(text)
        || (entropy && high_entropy(text))
    {
        rules.push(SECRET);
    }
    if absolute_path(text) || local_root(text, local) {
        rules.push(ABSOLUTE);
    }
    rules
}

/// One of this machine's own directories (home, configuration root, active worktree, each also
/// in its physical form), followed by a path separator or the end of a word: such a path only
/// exists here. `~/…` stays portable.
fn local_root(text: &str, local: &[String]) -> bool {
    local.iter().any(|root| {
        text.match_indices(root.as_str()).any(|(i, _)| {
            let before = i.checked_sub(1).map(|j| text.as_bytes()[j]);
            let after = text.as_bytes().get(i + root.len());
            !before.is_some_and(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
                && !after.is_some_and(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
        })
    })
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Previous byte is not part of the same word.
fn boundary_before(text: &str, i: usize) -> bool {
    i == 0 || !word_byte(text.as_bytes()[i - 1])
}

fn has_digit_and_letter(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit()) && s.bytes().any(|b| b.is_ascii_alphabetic())
}

/// `-----BEGIN … PRIVATE KEY-----` (RSA, EC, OpenSSH, PKCS#8, PGP private key blocks).
fn private_key(text: &str) -> bool {
    text.match_indices("-----BEGIN ").any(|(i, _)| {
        let line = &text[i..];
        line[..line.find('\n').unwrap_or(line.len())].contains("PRIVATE KEY")
    })
}

/// Well-known token prefixes: (prefix, minimum tail length, extra tail bytes).
const PREFIXES: &[(&str, usize, &[u8])] = &[
    ("ghp_", 30, b""),
    ("gho_", 30, b""),
    ("ghu_", 30, b""),
    ("ghs_", 30, b""),
    ("ghr_", 30, b""),
    ("github_pat_", 30, b"_"),
    ("glpat-", 20, b"_-"),
    ("xoxb-", 10, b"-"),
    ("xoxp-", 10, b"-"),
    ("xoxa-", 10, b"-"),
    ("xoxr-", 10, b"-"),
    ("xoxs-", 10, b"-"),
    ("xapp-", 10, b"-"),
    ("sk-ant-", 20, b"_-"),
    ("sk-proj-", 20, b"_-"),
    ("sk-", 32, b"_-"),
    ("sk_live_", 16, b""),
    ("rk_live_", 16, b""),
    ("AKIA", 16, b""),
    ("ASIA", 16, b""),
    ("AIza", 35, b"_-"),
    ("npm_", 36, b""),
    ("hf_", 30, b""),
];

fn token_prefix(text: &str) -> bool {
    PREFIXES.iter().any(|(prefix, min, extra)| {
        text.match_indices(prefix).any(|(i, _)| {
            if !boundary_before(text, i) {
                return false;
            }
            let tail = &text[i + prefix.len()..];
            let len = tail
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || extra.contains(b))
                .count();
            len >= *min && has_digit_and_letter(&tail[..len])
        })
    })
}

/// `Bearer <long token>` that is not a `${secret:…}` reference.
fn bearer(text: &str) -> bool {
    ["Bearer ", "bearer ", "BEARER "].iter().any(|word| {
        text.match_indices(word).any(|(i, _)| {
            if !boundary_before(text, i) {
                return false;
            }
            let rest = text[i + word.len()..].trim_start_matches(' ');
            if rest.starts_with("${") {
                return false;
            }
            let len = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(b))
                .count();
            len >= 20 && has_digit_and_letter(&rest[..len])
        })
    })
}

/// `scheme://user:password@host` with a literal password.
fn url_credentials(text: &str) -> bool {
    text.match_indices("://").any(|(i, _)| {
        let rest = &text[i + 3..];
        let end = rest
            .find(|c: char| {
                matches!(
                    c,
                    '/' | '?' | '#' | '"' | '\'' | '<' | '>' | '`' | '(' | ')' | '[' | ']'
                ) || c.is_whitespace()
            })
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        let Some(at) = authority.rfind('@') else {
            return false;
        };
        let userinfo = &authority[..at];
        !userinfo.contains("${")
            && userinfo
                .split_once(':')
                .is_some_and(|(_, password)| !password.is_empty())
    })
}

const SENSITIVE: [&str; 6] = ["TOKEN", "KEY", "SECRET", "PASSWORD", "PASSWD", "AUTH"];

/// `?token=…` / `&api_key=…` style query parameters with a literal value.
fn query_secret(text: &str) -> bool {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .filter(|&i| bytes[i] == b'?' || bytes[i] == b'&')
        .any(|i| {
            let rest = &text[i + 1..];
            let key_len = rest.bytes().take_while(|b| word_byte(*b)).count();
            if key_len == 0 || rest.as_bytes().get(key_len) != Some(&b'=') {
                return false;
            }
            // `api_key`, `access_token`, `password` … but not `keyword` or `author`.
            let key = rest[..key_len].to_ascii_uppercase();
            if !SENSITIVE.iter().any(|w| key.ends_with(w)) {
                return false;
            }
            let value = &rest[key_len + 1..];
            if value.starts_with("${") || value.starts_with('<') || value.starts_with('{') {
                return false;
            }
            value
                .bytes()
                .take_while(|b| !b.is_ascii_whitespace() && !b"&#\"'<>`)]".contains(b))
                .count()
                >= 8
        })
}

/// Three-part JSON Web Token (`eyJ….eyJ….…`).
fn jwt(text: &str) -> bool {
    text.match_indices("eyJ").any(|(i, _)| {
        if !boundary_before(text, i) {
            return false;
        }
        let run: &str = {
            let rest = &text[i..];
            &rest[..rest
                .bytes()
                .take_while(|b| word_byte(*b) || *b == b'.')
                .count()]
        };
        let parts: Vec<&str> = run.split('.').collect();
        parts.len() >= 3 && parts[1].starts_with("eyJ") && parts[..3].iter().all(|p| p.len() >= 10)
    })
}

fn shannon(s: &str) -> f64 {
    let mut counts = [0u32; 256];
    for b in s.bytes() {
        counts[b as usize] += 1;
    }
    let n = s.len() as f64;
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// Long random-looking runs: at least 32 base64/url-safe characters mixing upper case, lower
/// case and digits, with Shannon entropy near the maximum for their length (`log2(len) - 0.8`,
/// capped at 4.8 bits). Hex digests and UUIDs never qualify (no upper case), nor do
/// subresource-integrity digests; camel-case identifiers fall under the threshold.
fn high_entropy(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "+/=_-".contains(c)))
        .filter(|run| run.len() >= 32)
        .any(|run| {
            !["sha1-", "sha256-", "sha384-", "sha512-"]
                .iter()
                .any(|p| run.starts_with(p))
                && run.bytes().any(|b| b.is_ascii_uppercase())
                && run.bytes().any(|b| b.is_ascii_lowercase())
                && run.bytes().filter(|b| b.is_ascii_digit()).count() >= 2
                && shannon(run) >= ((run.len() as f64).log2() - 0.8).min(4.8)
        })
}

/// Home and temporary directories that only exist on one machine.
const LOCAL_ROOTS: [&str; 6] = [
    "/Users/",
    "/home/",
    "/root/",
    "/var/folders/",
    "/private/var/",
    "/Volumes/",
];

/// The start of a name below a local root.
fn named(rest: &str) -> bool {
    rest.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
}

/// Whether the local root found at `at` starts a path (not the middle of a URL or a name).
fn unix_path(text: &str, at: usize, root: &str) -> bool {
    let before = at.checked_sub(1).map(|j| text.as_bytes()[j]);
    !before.is_some_and(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
        && named(&text[at + root.len()..])
}

/// `text` with every path under a local root replaced, for diffs shown to a person.
pub(crate) fn mask_local_paths(text: &str) -> String {
    let mut found: Vec<(usize, usize)> = LOCAL_ROOTS
        .iter()
        .flat_map(|root| {
            text.match_indices(root)
                .filter(|(at, _)| unix_path(text, *at, root))
                .map(|(at, _)| (at, at + root.len()))
        })
        .collect();
    found.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, tail) in found {
        if at < from {
            continue;
        }
        out.push_str(&text[from..at]);
        out.push_str("[local path]");
        from = text[tail..]
            .find(|c: char| c.is_whitespace() || "\\\"'`<>()[]{},;|".contains(c))
            .map_or(text.len(), |n| tail + n);
    }
    out.push_str(&text[from..]);
    out
}

pub(crate) fn absolute_path(text: &str) -> bool {
    let unix = LOCAL_ROOTS.iter().any(|root| {
        text.match_indices(root)
            .any(|(i, _)| unix_path(text, i, root))
    });
    let windows = [":\\Users\\", ":/Users/"].iter().any(|root| {
        text.match_indices(root).any(|(i, _)| {
            i >= 1
                && text.as_bytes()[i - 1].is_ascii_alphabetic()
                && (i < 2 || !text.as_bytes()[i - 2].is_ascii_alphanumeric())
                && named(&text[i + root.len()..])
        })
    });
    unix || windows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(text: &str) -> bool {
        text_rules(text, true, &[]).contains(&SECRET)
    }

    #[test]
    fn ordinary_text_passes() {
        for text in [
            "# Guardrails\n\nUse `${secret:archive-pass}` instead of pasting keys.\n",
            "Authorization = \"Bearer ${secret:archive-pass}\"\n",
            "commit = \"4fd7dc1342c2fe9f3b086068ae89b02a7b722ec4\"\n",
            "sha256 = \"e2ceb778acde8448a83e278e6fa455219568c785638ba5ce8dab993861123b08\"\n",
            "repo_id = \"0b7d4f8e-3c55-4a5f-9a43-1f6f7cd0b8a1\"\n",
            "recovery = \"age1wguymncyxycahxyqa3q35lrr678a59naqauvq0msa25hut7wtpssmtfm55\"\n",
            "see https://github.com/anthropics/claude-code/blob/main/README.md\n",
            "home = \"~/paper-lab/cc-desk\" and ${var:studio}/cx\n",
            "task-manager-and-other-long-kebab-identifiers-without-digits\n",
            "https://example.invalid/home/page and https://example.invalid/Users/list\n",
            "integrity sha512-AbCdEf0123456789AbCdEf0123456789AbCdEf0123456789==\n",
            "ThisIsAVeryLongCamelCaseIdentifierName2024 is fine\n",
            "ssh://git@github.com/org/repo.git and git@github.com:org/repo.git\n",
            "?page=2&sort=desc&keyword=continuo\n",
        ] {
            assert_eq!(text_rules(text, true, &[]), Vec::<&str>::new(), "{text}");
        }
    }

    /// Fake secrets are assembled at run time so no scanner flags this source file.
    fn fakes() -> Vec<String> {
        [
            &["-----BEGIN OPENSSH ", "PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n"][..],
            &["-----BEGIN RSA ", "PRIVATE KEY-----"],
            &["key = AGE-SECRET", "-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ"],
            &["token: gh", "p_aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3fG5"],
            &["AWS_ACCESS_KEY_ID=AK", "IAIOSFODNN7EXAMPLE"],
            &["curl -H 'Authorization: Bear", "er abc123def456ghi789jkl012'"],
            &["remote = https://me:hunter22", "@git.example.invalid/repo.git"],
            &["https://api.example.invalid/v1?to", "ken=abcd1234efgh5678"],
            &["OPENAI_API_KEY=sk-", "proj-Ab12Cd34Ef56Gh78Ij90Kl12"],
            &["xo", "xb-123456789012-abcdefABCDEF"],
            &["ey", "JhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"],
            &["secret: Zm9vYmFyQmF6UXV4MTIz", "NDU2Nzg5MEFiQ2RFZkdoSWpLbE1u"],
        ]
        .iter()
        .map(|parts| parts.concat())
        .collect()
    }

    #[test]
    fn fake_secrets_are_caught() {
        for text in fakes() {
            assert!(secret(&text), "{text}");
        }
    }

    #[test]
    fn local_absolute_paths_are_caught() {
        for text in [
            "open /Users/alice/notes.md",
            "path = \"/home/bob/.config\"",
            "file:///Users/alice/x",
            "C:\\Users\\carol\\AppData",
            "tmp at /var/folders/tk/abc/T/x",
        ] {
            assert!(text_rules(text, true, &[]).contains(&ABSOLUTE), "{text}");
        }
        assert!(!absolute_path("~/notes and /usr/bin/env and /tmp/x"));
    }

    #[test]
    fn this_machines_own_directories_are_caught() {
        let local = [
            "/tmp/lab-x1/home".to_owned(),
            "/private/tmp/lab-x1/home".to_owned(),
        ];
        for text in [
            "see /tmp/lab-x1/home/Documents/meeting.md",
            "path = \"/private/tmp/lab-x1/home\"",
            "file:///tmp/lab-x1/home/a",
        ] {
            assert!(text_rules(text, true, &local).contains(&ABSOLUTE), "{text}");
        }
        for text in [
            "~/Documents/meeting.md",
            "/tmp/lab-x1/homework.md",
            "/tmp/lab-x1/home2/a",
            "https://example.invalid/tmp/lab-x1/home/x",
        ] {
            assert!(
                !text_rules(text, true, &local).contains(&ABSOLUTE),
                "{text}"
            );
        }
    }

    #[test]
    fn paths_follow_the_format_whitelist() {
        for path in [
            "continuo.toml",
            ".gitattributes",
            "README.md",
            "notes/guardrails.md",
            "notes/vault.md.age",
            "skills/folio/SKILL.md",
            "skills/folio/scripts/run.sh",
            "skills/folio.tar.age",
            "sets/common.toml",
            "layouts/mini.toml",
            "mcp/archive.toml",
            "adapters/codex.toml",
            "skills.d/folio.toml",
            "deleted/notes/old.toml",
            "secrets/manifest.toml",
            "vendor/swatches/lock.toml",
        ] {
            assert_eq!(shape(path), None, "{path}");
            assert!(known(path), "{path}");
        }
        for path in [
            "random.txt",
            "notes/Guardrails.md",
            "notes/a/b.md",
            "notes/x.txt",
            "sets/common.json",
            "deleted/other/x.toml",
            "skills/folio",
        ] {
            assert_eq!(shape(path), None, "{path}");
            assert!(!known(path), "{path}");
        }
        for (path, rule) in [
            ("", UNKNOWN),
            ("/etc/passwd", UNKNOWN),
            ("notes/../x.md", UNKNOWN),
            ("notes//x.md", UNKNOWN),
            ("notes\\x.md", UNKNOWN),
            (".git/config", GIT_METADATA),
            ("skills/folio/.git/HEAD", GIT_METADATA),
            ("notes/.gitignore", GIT_METADATA),
            (".GitAttributes", GIT_METADATA),
            (".gitmodules", GIT_METADATA),
        ] {
            assert_eq!(shape(path), Some(rule), "{path}");
        }
    }

    #[test]
    fn binaries_ciphertext_attributes_and_size() {
        assert!(content("skills/folio/tool", b"\x7fELF\0\0", &[]).binary);
        assert!(content("skills/folio/tool", &[0xff, 0xfe, 0x41], &[]).binary);
        assert_eq!(
            content("secrets/x.age", b"plain text pretending", &[]).rules,
            vec![CIPHERTEXT]
        );
        assert_eq!(
            content("secrets/x.age", b"age-encryption.org/v1\n\0\x01", &[]).rules,
            Vec::<&str>::new()
        );
        assert_eq!(
            content(
                ".gitattributes",
                crate::format_v1::GITATTRIBUTES.as_bytes(),
                &[]
            ),
            Verdict::default()
        );
        let crlf = crate::format_v1::GITATTRIBUTES.replace('\n', "\r\n");
        assert_eq!(
            content(".gitattributes", crlf.as_bytes(), &[]).rules,
            vec![ATTRIBUTES]
        );
        assert!(may_execute("skills/folio/run.sh"));
        assert!(may_execute("vendor/swatches/default/run.sh"));
        assert!(!may_execute("notes/x.md"));
        assert!(!may_execute("vendor/swatches/lock.toml"));
    }
}
