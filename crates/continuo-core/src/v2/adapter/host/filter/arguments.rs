//! One policy for argument intake and all human-readable command descriptions.
//! Never concatenate argv first: a flag and its operand occupy different slots.
use super::{intake::suspect, is_sensitive_key_name, is_symbolic_ref, Value};

const HIDDEN: &str = "（不显示）";

fn sensitive(key: &str) -> bool {
    is_sensitive_key_name(key)
        || ["signature", "session"]
            .iter()
            .any(|k| key.to_ascii_lowercase().contains(k))
}

/// Return only display-safe text for a protected argument. None means the
/// original spelling is public. Always inspect the original preceding flag.
pub(crate) fn mask(args: &[Value], i: usize) -> Option<String> {
    let arg = args[i].as_str()?;
    if suspect(arg)
        || arg
            .strip_prefix('-')
            .and_then(|s| s.get(1..))
            .is_some_and(suspect)
    {
        return Some(HIDDEN.into());
    }
    let previous = i
        .checked_sub(1)
        .and_then(|n| args[n].as_str())
        .unwrap_or("");
    // Match value-taking credential flags, not switches or counts such as
    // --no-auth, --key-file and --max-tokens.
    if matches!(
        previous,
        "--api-key" | "--token" | "--access-token" | "--password" | "--secret" | "--key"
    ) {
        return (!is_symbolic_ref(arg)).then(|| HIDDEN.into());
    }
    let (prefix, rest) = ["--env=", "-e=", "--header=", "-H="]
        .into_iter()
        .find_map(|p| arg.strip_prefix(p).map(|v| (p, v)))
        .unwrap_or(("", arg));
    let header = matches!(previous, "--header" | "-H") || matches!(prefix, "--header=" | "-H=");
    let (name, value, sep) = if header && rest.contains(':') {
        let (name, value) = rest.split_once(':')?;
        (name.trim(), value.trim(), ": ")
    } else {
        let (name, value) = rest.split_once('=')?;
        (name.trim(), value, "=")
    };
    // The first '=' of an ordinary URL or path is not an assignment.
    // URL passwords and credential-shaped text were checked above.
    if !header && prefix.is_empty() && name.contains('/') {
        return name
            .rsplit_once(['?', '&'])
            .filter(|(_, key)| sensitive(key) && !is_symbolic_ref(value))
            .map(|_| HIDDEN.into());
    }
    if !sensitive(name) || is_symbolic_ref(value) {
        return None;
    }
    // Never repeat a malformed name, e.g. the leading text of a URL.
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Some(HIDDEN.into());
    }
    Some(format!("{prefix}{name}{sep}{HIDDEN}"))
}

pub(crate) fn display(fields: &Value) -> Value {
    let mut shown = fields.clone();
    if let Some(args) = shown.get_mut("args").and_then(Value::as_array_mut) {
        for i in (0..args.len()).rev() {
            if let Some(text) = mask(args, i) {
                args[i] = Value::String(text);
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
    fn ordinary_native_reads_hide_credentials_from_adapters() {
        use super::super::{filter_structured_file, FieldRule, SecretLedger};
        let rule = FieldRule {
            path: "fixture.json".into(),
            format: crate::v2::contract::StructFormat::Json,
            portable: vec!["/servers/*/args".into()],
            secret: vec![],
        };
        let config = json!({"servers":{"demo":{"args":["--env=OTHER_API_KEY=fiction","-H","Authorization: Bearer fiction","-e","GITHUB_TOKEN"]}}});
        let mut ledger = SecretLedger::new();
        let clean =
            filter_structured_file(&rule, config.to_string().as_bytes(), &mut ledger).unwrap();
        let text = String::from_utf8(clean.bytes).unwrap();
        assert!(!text.contains("fiction"));
        assert!(text.contains("GITHUB_TOKEN"));
        assert_eq!(ledger.records().len(), 2);
    }
}
