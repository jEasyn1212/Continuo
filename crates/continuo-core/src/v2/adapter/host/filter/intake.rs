//! Extra screening only when native values would enter the library.
//! Keep the original spelling of positional values, including URL escaping.
use super::*;

pub(super) fn suspect(s: &str) -> bool {
    redact::suspect(s.as_bytes()).is_some() || crate::v2::git::scan::secret_value(s)
}

fn placeholder(
    ledger: &mut SecretLedger,
    file: &Path,
    ptr: &str,
    hint: &str,
    raw: &str,
    known: bool,
) -> String {
    let h = if known {
        ledger.issue(file, ptr, hint, raw)
    } else {
        ledger.issue_uncertain(file, ptr, hint, raw)
    };
    format!("${{secret:{}}}", h.0)
}

pub(super) fn capture(
    key: &str,
    node: &mut Value,
    ptr: &str,
    file: &Path,
    ledger: &mut SecretLedger,
) -> bool {
    match (key, node) {
        ("args", Value::Array(args)) => {
            for (index, value) in args.iter_mut().enumerate() {
                let Value::String(arg) = value else { continue };
                if (is_symbolic_ref(arg) && !arg.contains("${secret:"))
                    || matches!(
                        arg.as_str(),
                        "-y" | "--yes"
                            | "--quiet"
                            | "--verbose"
                            | "--help"
                            | "--version"
                            | "--stdio"
                    )
                {
                    continue;
                }
                // No flag names in the ledger: even the first token can contain the value.
                let known = arg.contains("${secret:")
                    || suspect(arg)
                    || arg
                        .strip_prefix('-')
                        .and_then(|s| s.get(1..))
                        .is_some_and(suspect);
                *arg = placeholder(ledger, file, &format!("{ptr}/{index}"), "args", arg, known);
            }
        }
        ("command", Value::String(command)) => {
            let known = command.contains("${secret:") || suspect(command);
            if known || command.contains(char::is_whitespace) {
                *command = placeholder(ledger, file, ptr, "command", command, known);
            }
        }
        ("url", Value::String(url)) => *url = address(url, ptr, file, ledger),
        _ => return false,
    }
    true
}

fn address(raw: &str, ptr: &str, file: &Path, ledger: &mut SecretLedger) -> String {
    // Format 1 cannot carry userinfo or a fragment. Never silently remove either.
    let invalid =
        |hint: &str, ledger: &mut SecretLedger| placeholder(ledger, file, ptr, hint, raw, true);
    let Ok(url) = url::Url::parse(raw) else {
        return invalid("网址", ledger);
    };
    let Some((scheme, rest)) = raw.split_once("://") else {
        return invalid("网址", ledger);
    };
    let (base, query) = rest
        .split_once('?')
        .map_or((rest, None), |(b, q)| (b, Some(q)));
    let mut parts = base.split('/');
    let authority = parts.next().unwrap_or_default();
    if authority.contains('@') || !url.username().is_empty() || url.password().is_some() {
        return invalid("网址中的用户名或密码", ledger);
    }
    if url.fragment().is_some() {
        return invalid("网址片段", ledger);
    }
    if authority.is_empty() || suspect(authority) || !matches!(url.scheme(), "http" | "https") {
        return invalid("网址", ledger);
    }

    // The commit scanner checks entropy over an entire run, including slashes.
    // A run of short path segments may be recognised only when read together.
    if suspect(base) && !parts.clone().any(suspect) {
        return invalid("网址路径", ledger);
    }
    let mut out = format!("{scheme}://{authority}");
    for (i, part) in parts.enumerate() {
        out.push('/');
        if matches!(part, "" | "mcp" | "sse" | "api" | "v1") {
            out.push_str(part);
        } else {
            out.push_str(&placeholder(
                ledger,
                file,
                &format!("{ptr}/path/{i}"),
                "path",
                part,
                suspect(part),
            ));
        }
    }
    if let Some(query) = query {
        out.push('?');
        for (i, pair) in query.split('&').enumerate() {
            if i != 0 {
                out.push('&');
            }
            if pair.is_empty() {
                continue;
            }
            // Padding on a nameless base64 value is not a key/value separator.
            let Some((name, _)) = pair
                .split_once('=')
                .filter(|(_, rest)| !rest.trim_matches('=').is_empty())
            else {
                out.push_str(&placeholder(
                    ledger,
                    file,
                    &format!("{ptr}/query/{i}"),
                    "query",
                    pair,
                    suspect(pair),
                ));
                continue;
            };
            let Some((key, value)) = url::form_urlencoded::parse(pair.as_bytes()).next() else {
                continue;
            };
            if suspect(&key) {
                return invalid("网址查询参数名", ledger);
            }
            let known = is_sensitive_key_name(&key) || suspect(&value);
            if is_symbolic_ref(&value) || (!known && is_harmless_query_param(&key)) {
                out.push_str(pair);
            } else {
                out.push_str(name);
                out.push('=');
                out.push_str(&placeholder(
                    ledger,
                    file,
                    &format!("{ptr}?{key}"),
                    &key,
                    &value,
                    known,
                ));
            }
        }
    }
    out
}

pub(crate) fn field_label(tail: &str, hint: &str) -> String {
    let ordinal = |prefix: &str| {
        tail.strip_prefix(prefix)?
            .parse::<usize>()
            .ok()?
            .checked_add(1)
    };
    if let Some(i) = ordinal("/args/") {
        format!("第 {i} 个参数")
    } else if let Some(i) = ordinal("/url/path/") {
        format!("网址路径第 {i} 段")
    } else if let Some(i) = ordinal("/url/query/") {
        format!("网址第 {i} 个查询参数")
    } else if tail == "/command" {
        "启动命令".into()
    } else if tail == "/url" {
        hint.to_owned()
    } else {
        tail.to_owned()
    }
}

/// Reclaim has no per-field choices. Only a changed value requires a new decision.
pub(crate) fn review_edit(
    id: &str,
    key: &str,
    old: &Value,
    new: &Value,
    home: &Path,
) -> Result<()> {
    let ptr = format!("/{key}");
    let inspect = |value: &Value| {
        let mut ledger = SecretLedger::new();
        if let ("env", Value::Object(env)) = (key, value) {
            for (name, value) in env {
                if let Some(raw) = value.as_str() {
                    placeholder(
                        &mut ledger,
                        Path::new(""),
                        &format!("/env/{name}"),
                        name,
                        raw,
                        is_sensitive_key_name(name) || suspect(raw),
                    );
                }
            }
        } else {
            capture(key, &mut value.clone(), &ptr, Path::new(""), &mut ledger);
        }
        ledger
    };
    let before = inspect(old);
    let after = inspect(new);
    for record in after.records() {
        if !before
            .records()
            .iter()
            .any(|r| r.pointer == record.pointer && r.value_sha256 == record.value_sha256)
        {
            // The only new literal reclaim can recognise without asking is
            // a home path. Never infer that an entire command is safe merely
            // because it contains a path.
            if record.uncertain
                && key != "url"
                && after
                    .raw_value(&record.handle)
                    .and_then(|bytes| std::str::from_utf8(bytes.as_bytes()).ok())
                    .is_some_and(|s| {
                        Path::new(s).starts_with(home)
                            && (key != "command" || !s.contains(char::is_whitespace))
                    })
            {
                continue;
            }
            let field = field_label(&record.pointer, &record.key_hint);
            return Err(Code::Blocked.err(format!("连接「{id}」的{field}可能含有密钥，不能直接收回知识库。请改回原值，或先选「不再管理这一处」，再到导入页换个名字导入并逐项确认。")));
        }
    }
    Ok(())
}
