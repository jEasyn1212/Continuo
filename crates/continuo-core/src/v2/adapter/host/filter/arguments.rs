//! One policy for argument intake, release and human-readable descriptions.
//! Keep argv boundaries: a flag and its operand occupy different slots.
use super::{intake::suspect, is_sensitive_key_name, is_single_ref, Value};

const HIDDEN: &str = "（不显示）";

fn path(value: &str) -> bool {
    ["/", "~", "./", "../", "${home}"]
        .iter()
        .any(|p| value.starts_with(p))
}

fn auth_scheme(value: &str) -> bool {
    ["bearer", "basic", "token"]
        .iter()
        .any(|s| value.eq_ignore_ascii_case(s))
}

fn references(mut value: &str) -> bool {
    if let Some((scheme, rest)) = value.split_once(char::is_whitespace) {
        if auth_scheme(scheme) {
            value = rest.trim_start();
        }
    }
    while let Some((one, rest)) = value.split_once('}') {
        if !is_single_ref(&value[..=one.len()]) {
            return false;
        }
        if rest.is_empty() {
            return true;
        }
        value = rest;
    }
    false
}

fn protected(key: &str, value: &str) -> bool {
    let value = value.trim();
    if suspect(value) {
        return true;
    }
    let key = key.to_ascii_lowercase();
    (is_sensitive_key_name(&key) || key.contains("signature") || key.contains("session"))
        && !value.is_empty()
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "true"
                | "false"
                | "on"
                | "off"
                | "yes"
                | "no"
                | "none"
                | "null"
                | "basic"
                | "bearer"
                | "token"
                | "oauth"
                | "default"
                | "auto"
        )
        && !(value.len() <= 8 && value.bytes().all(|c| c.is_ascii_digit()))
        && !path(value)
        && !references(value)
}

fn json_secret(key: &str, value: &Value) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(name, v)| suspect(name) || json_secret(name, v)),
        Value::Array(items) => items.iter().any(|v| json_secret(key, v)),
        Value::String(s) => protected(key, s),
        Value::Null => false,
        other => protected(key, &other.to_string()),
    }
}

// Split words for inspection only. Nothing is executed or expanded.
fn words(command: &str) -> Vec<String> {
    let mut out = vec![];
    let mut word = String::new();
    let mut quote = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote != Some('\'') => word.push(chars.next().unwrap_or(c)),
            _ if quote == Some(c) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(c),
            _ if quote.is_none() && (c.is_whitespace() || ";|&()".contains(c)) => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

pub(super) fn matches_format(arg: &str) -> bool {
    suspect(arg)
        || arg
            .strip_prefix('-')
            .and_then(|s| s.get(1..))
            .is_some_and(suspect)
}

fn operand(previous: &str, arg: &str) -> Option<String> {
    if matches_format(arg) {
        return Some(HIDDEN.into());
    }
    if arg.trim_start().starts_with(['{', '[']) {
        if let Ok(json) = serde_json::from_str::<Value>(arg) {
            return json_secret(previous.strip_prefix("--").unwrap_or(""), &json)
                .then(|| HIDDEN.into());
        }
    }
    if previous.starts_with('-')
        && !previous.contains('=')
        && previous != "--no-auth"
        && !arg.starts_with('-')
        && protected(previous, arg)
    {
        return Some(HIDDEN.into());
    }
    let (prefix, rest) = ["--env=", "-e=", "--header=", "-H="]
        .into_iter()
        .find_map(|p| arg.strip_prefix(p).map(|v| (p, v)))
        .unwrap_or(("", arg));
    let header = matches!(previous, "--header" | "-H") || matches!(prefix, "--header=" | "-H=");
    if let Some((_, query)) = rest.split_once('?').filter(|(s, _)| {
        s.split_once("://")
            .is_some_and(|(scheme, _)| !scheme.contains('='))
    }) {
        return query
            .split('&')
            .any(|part| part.split_once('=').is_some_and(|(k, v)| protected(k, v)))
            .then(|| HIDDEN.into());
    }
    let (name, value, sep) = if header && rest.contains(':') {
        let (name, value) = rest.split_once(':')?;
        (name.trim(), value, ": ")
    } else {
        let (name, value) = rest.split_once('=')?;
        (name.trim(), value, "=")
    };
    if name.contains('/') {
        return None;
    }
    if value.trim_start().starts_with(['{', '[']) {
        if let Ok(json) = serde_json::from_str::<Value>(value) {
            return json_secret(name, &json).then(|| HIDDEN.into());
        }
    }
    if !protected(name, value) {
        return None;
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        || opaque(name)
    {
        return Some(HIDDEN.into());
    }
    Some(format!("{prefix}{name}{sep}{HIDDEN}"))
}

fn compound(command: &str) -> bool {
    let parts = words(command);
    let mut previous = "";
    for (i, part) in parts.iter().enumerate() {
        if operand(previous, part).is_some() {
            return true;
        }
        // In an unquoted shell header the scheme alone is public. Check
        // the following credential with the scheme before deciding.
        if matches!(previous, "--header" | "-H")
            || part.starts_with("--header=")
            || part.starts_with("-H=")
        {
            if let Some((_, rest)) = part.split_once(':') {
                let mut header = part.clone();
                let mut value = rest;
                let mut tail = parts.iter().skip(i + 1);
                if value.is_empty() {
                    if let Some(next) = tail.next() {
                        value = next;
                        header.push(' ');
                        header.push_str(next);
                    }
                }
                if auth_scheme(value) {
                    if let Some(next) = tail.next().filter(|s| !s.starts_with('-')) {
                        header.push(' ');
                        header.push_str(next);
                    }
                }
                if operand(previous, &header).is_some() {
                    return true;
                }
            }
        }
        previous = part;
    }
    false
}

/// None means that the argument need not block import or release.
pub(crate) fn mask(args: &[Value], i: usize) -> Option<String> {
    let arg = args[i].as_str()?;
    let previous = i
        .checked_sub(1)
        .and_then(|n| args[n].as_str())
        .unwrap_or("");
    let direct = operand(previous, arg);
    if arg.trim_start().starts_with(['{', '['])
        || arg
            .strip_prefix("--env=")
            .or_else(|| arg.strip_prefix("-e="))
            .unwrap_or(arg)
            .split_once('=')
            .is_some_and(|(name, v)| !name.contains(char::is_whitespace) && references(v))
        || matches!(previous, "-H" | "--header")
        || arg.starts_with("--header=")
        || arg.starts_with("-H=")
    {
        return direct;
    }
    if (arg.contains(char::is_whitespace) || previous == "-c") && compound(arg) {
        return Some(HIDDEN.into());
    }
    direct
}

// A last display precaution, never used to decide what to store, bind or release.
fn opaque(word: &str) -> bool {
    word.len() >= 20
        && word.bytes().any(|b| b.is_ascii_alphabetic())
        && word.bytes().any(|b| b.is_ascii_digit())
}

fn obscure(arg: &str) -> bool {
    arg.split_whitespace().any(|part| {
        let value = part.split_once('=').map_or(part, |(_, v)| v);
        if path(part)
            || part.contains("://")
            || path(value)
            || value.contains('/')
            || value.contains('@')
            || references(value)
        {
            return false;
        }
        value
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
            .any(opaque)
    })
}

// Bare package and image names may have long version numbers, too. Limit
// this exemption to the program's package operand, never arbitrary flags.
fn package_index(fields: &Value) -> Option<usize> {
    let name = std::path::Path::new(fields["command"].as_str()?)
        .file_name()?
        .to_str()?;
    let args = fields["args"].as_array()?;
    let first = match name {
        "npx" | "bunx" | "uvx" => 0,
        "pnpm" => args.iter().position(|v| v == "dlx")? + 1,
        "docker" | "pipx" => args.iter().position(|v| v == "run")? + 1,
        _ => return None,
    };
    let mut words = args.iter().enumerate().skip(first);
    while let Some((index, value)) = words.next() {
        let value = value.as_str()?;
        match value {
            "-e" | "--env" | "-v" | "--volume" | "--name" | "--network" if name == "docker" => {
                words.next();
            }
            "-p" | "--package" | "--from" => return Some(index + 1),
            "--" | "--rm" | "-i" | "-t" | "-it" | "--yes" | "-y" | "-q" | "--quiet" => (),
            _ if value.starts_with('-') => return None,
            _ => return Some(index),
        }
    }
    None
}

pub(crate) fn display(fields: &Value) -> Value {
    let package = package_index(fields);
    let mut shown = fields.clone();
    if let Some(args) = shown.get_mut("args").and_then(Value::as_array_mut) {
        for i in (0..args.len()).rev() {
            if let Some(text) = mask(args, i) {
                args[i] = Value::String(text);
            } else if args[i].as_str().is_some_and(|v| {
                obscure(v)
                    && !(Some(i) == package
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b)))
            }) {
                args[i] = Value::String(HIDDEN.into());
            }
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recognize_the_operand_without_printing_it() {
        let public = json!({"args":["https://auth.paper.invalid/mcp?locale=zh","owner/key=value"]});
        assert_eq!(display(&public), public);
        let shaped = format!("ghp_{}", "abc123".repeat(6));
        let input = json!({"args":[
            "API_KEY=fiction", "--env=MY_PASSWORD=fiction", "-H","Authorization: Bearer fiction",
            "--header=Cookie: fiction", "--token", "fiction", format!("OTHER={shaped}"),
            "-e", "GITHUB_TOKEN", "TOKEN=${NAME}", "--header", "Authorization: Bearer ${AUTH_TOKEN}"
        ]});
        assert_eq!(
            display(&input)["args"],
            json!([
                "API_KEY=（不显示）",
                "--env=MY_PASSWORD=（不显示）",
                "-H",
                "Authorization: （不显示）",
                "--header=Cookie: （不显示）",
                "--token",
                "（不显示）",
                "（不显示）",
                "-e",
                "GITHUB_TOKEN",
                "TOKEN=${NAME}",
                "--header",
                "Authorization: Bearer ${AUTH_TOKEN}"
            ])
        );
    }

    #[test]
    fn only_values_outside_the_exceptions_are_protected() {
        for text in [
            "",
            "true",
            "false",
            "on",
            "off",
            "yes",
            "no",
            "none",
            "NULL",
            "Basic",
            "bEaReR",
            "token",
            "OAuth",
            "default",
            "AUTO",
            "12345678",
            "/etc/key",
            "~/key",
            "./key",
            "../key",
            "${home}/key",
            "${KEY}${NAME}",
            "token ${NAME}",
            "BEARER ${NAME}",
            "Basic ${NAME}",
        ] {
            let args = json!([
                "--client-secret",
                text,
                format!("API_KEY={text}"),
                "-H",
                format!("Authorization: {text}")
            ]);
            for i in [1, 2, 4] {
                assert_eq!(mask(args.as_array().unwrap(), i), None, "{text}, {i}");
            }
        }
        for text in [
            "123456789",
            "none-other",
            "fold",
            "certs/a.pem",
            "${NAME}suffix",
            "literal ${NAME}",
        ] {
            assert!(protected("apiKey", text));
        }
        for arg in [
            r#"{"args":[{"apiKey":"fiction"}]}"#,
            r#"--config={"token":"fiction"}"#,
            r#"curl --header 'Authorization: Bearer fiction'"#,
            r#"npx tool --config '{"secret":"fiction"}'"#,
            "OTHER=1;API_KEY=fiction node x",
            "node tool --auth-token fiction",
            "node tool --auth-token fiction TEAM=${NAME}",
            "curl --header=Authorization: Bearer fiction",
            "curl -H Authorization:Token fiction",
            "curl --header Authorization: Basic fiction",
        ] {
            let data = json!({"args":["-c",arg]});
            assert_eq!(display(&data)["args"][1], HIDDEN, "{arg}");
        }
    }

    #[test]
    fn fallback_hides_only_display_text_and_preserves_package_operands() {
        let opaque = "paper0123456789cloud";
        let raw = json!({"command":"npx","args":["-y",opaque,"--label",opaque,format!("label={opaque}"),format!("https://example.invalid/{opaque}"),format!("/tmp/{opaque}")]});
        let shown = display(&raw);
        for i in 0..7 {
            assert!(mask(raw["args"].as_array().unwrap(), i).is_none());
            assert_eq!(shown["args"][i] == HIDDEN, matches!(i, 3 | 4));
        }
        let docker = json!({"command":"docker","args":["run","-e","MODE",opaque]});
        assert_eq!(display(&docker), docker);
    }

    #[test]
    fn a_blocked_argument_does_not_disable_unrelated_connections() {
        use super::super::SecretLedger;
        let mut ledger = SecretLedger::new();
        let file = std::path::Path::new("fixture.json");
        ledger.issue(file, "/servers/other/args/1", HIDDEN, "fold");
        let servers = json!({"fold":{"command":"node"}});
        assert!(!ledger.in_values(&servers));
        assert!(ledger.note_overlap(b"an unrelated folder").is_none());
        assert!(ledger.in_values(&json!({"env":{"KEY":"fold"}})));
        assert!(ledger.note_overlap(b"a duplicate fold value").is_none());
        assert!(ledger.leaks_into(b"a duplicate fold value"));
        assert!(ledger.leaks_into(b"folder"));
        ledger.issue(file, "/servers/other/env/TOKEN", "TOKEN", "fold");
        assert!(ledger.in_values(&servers));
        assert!(ledger.note_overlap(b"an unrelated folder").is_some());
    }

    #[test]
    fn ordinary_reads_preserve_argument_bytes_for_drift_checks() {
        use super::super::{filter_structured_file, FieldRule, SecretLedger};
        let rule = FieldRule {
            path: "fixture.json".into(),
            format: crate::v2::contract::StructFormat::Json,
            portable: vec!["/servers/*/args".into()],
            secret: vec![],
        };
        let config = json!({"servers":{"demo":{"args":["--max-tokens=4096","--env=OTHER_API_KEY=fiction","-H","Authorization: Bearer fiction","-e","GITHUB_TOKEN"]}}});
        let mut ledger = SecretLedger::new();
        let clean =
            filter_structured_file(&rule, config.to_string().as_bytes(), &mut ledger).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&clean.bytes).unwrap(),
            config
        );
        assert!(ledger.records().is_empty());
    }
}
