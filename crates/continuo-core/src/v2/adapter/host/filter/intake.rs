//! Extra screening only when native values would enter the library.
//! Keep the original spelling of positional values, including URL escaping.
use super::*;

// Unlike explicit references, native name-only slots can be mistaken for
// credential inputs. Apply this convention only at the intake boundary.
fn ordinary_env_name(name: &str) -> bool {
    let proxy = matches!(
        name,
        "http_proxy" | "https_proxy" | "all_proxy" | "no_proxy" | "ftp_proxy"
    );
    let uppercase = name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && (name.contains('_')
            || name.len() < 12
            || (name.len() <= 20 && !name.bytes().any(|b| b.is_ascii_digit())));
    (proxy || uppercase) && !suspect(name)
}

/// Strip unsafe variable slots before the codec can turn their values into
/// header references or even map keys. Only the native field name travels
/// through ImportItem.untranslatable, never the rejected text.
pub(super) fn screen_variables(
    doc: &mut Value,
    stripped: &mut BTreeMap<String, Vec<String>>,
    importing: bool,
) {
    let Some(tables) = doc.as_object_mut() else {
        return;
    };
    for (table, servers) in tables {
        let Some(servers) = servers.as_object_mut() else {
            continue;
        };
        for (id, server) in servers {
            let Some(fields) = server.as_object_mut() else {
                continue;
            };
            let mut rejected = Vec::new();
            for (key, value) in fields.iter() {
                let valid = match key.as_str() {
                    "bearer_token_env_var" => value.as_str().is_some_and(ordinary_env_name),
                    "env_vars" => value.as_array().is_some_and(|vars| {
                        let mut seen = BTreeSet::new();
                        fields.contains_key("command")
                            && vars.iter().all(|v| {
                                v.as_str().is_some_and(|name| {
                                    ordinary_env_name(name)
                                        && seen.insert(name)
                                        && fields.get("env").and_then(|m| m.get(name)).is_none()
                                })
                            })
                    }),
                    "env_http_headers" => value.as_object().is_some_and(|headers| {
                        let mut seen = BTreeSet::new();
                        if let Some(map) = fields.get("http_headers").and_then(Value::as_object) {
                            seen.extend(map.keys().map(|k| k.to_ascii_lowercase()));
                        }
                        fields.contains_key("url")
                            && headers.iter().all(|(k, v)| {
                                !k.contains(['\r', '\n'])
                                    && seen.insert(k.to_ascii_lowercase())
                                    && v.as_str().is_some_and(ordinary_env_name)
                            })
                    }),
                    k if REFERENCES.contains(&k) => value.as_object().is_none_or(|map| {
                        map.iter().all(|(name, v)| {
                            let forwarded = (k == "env").then_some(name.as_str());
                            v.as_str().is_none_or(|s| {
                                (!importing && !is_symbolic_ref(s))
                                    || (portable_variable(s) && !pasted_name(s, forwarded))
                            })
                        })
                    }),
                    _ => continue,
                };
                if !valid {
                    rejected.push(key.clone());
                }
            }
            if !rejected.is_empty() {
                for key in &rejected {
                    fields.remove(key);
                }
                let at = structured::encode_pointer([table.as_str(), id.as_str()]);
                stripped.entry(at).or_default().extend(rejected);
            }
        }
    }
}

/// Inspect just the variable name, not its default or surrounding text.
/// A same-name env forwarding is unambiguous. It still gets the existing
/// credential-format checks in portable_variable.
fn pasted_name(raw: &str, forwarded: Option<&str>) -> bool {
    raw.split("${").skip(1).any(|part| {
        let Some((body, _)) = part.split_once('}') else {
            return false;
        };
        let name = body.split_once(":-").map_or(body, |(name, _)| name);
        Some(name) != forwarded
            && !name.contains(':')
            && name.chars().count() >= 16
            && !name.contains('_')
            && name.bytes().any(|b| b.is_ascii_lowercase())
            && name.bytes().any(|b| b.is_ascii_digit())
    })
}

pub(crate) const PASTED_NAME: &str = "这里应填变量名，看着像填了值。请移除密钥值，改用变量名";

/// Check only new native values. A pre-existing reference must not prevent
/// an unrelated edit or change how the stored connection renders.
pub(crate) fn pasted_reference(field: &str, value: &Value, previous: Option<&Value>) -> bool {
    let check = |v: &Value, before: Option<&Value>, forwarded: Option<&str>| {
        Some(v) != before && v.as_str().is_some_and(|s| pasted_name(s, forwarded))
    };
    match (field, value) {
        ("env" | "headers" | "http_headers", Value::Object(map)) => map.iter().any(|(key, v)| {
            check(
                v,
                previous.and_then(|p| p.get(key)),
                (field == "env").then_some(key.as_str()),
            )
        }),
        ("args", Value::Array(args)) => args
            .iter()
            .enumerate()
            .any(|(i, v)| check(v, previous.and_then(|p| p.get(i)), None)),
        ("command" | "url" | "cwd", _) => check(value, previous, None),
        _ => false,
    }
}

fn portable_variable(raw: &str) -> bool {
    if !raw.contains("${") || literal_ref(raw) {
        // Literal library markers get their own position-specific warning.
        return true;
    }
    !suspect(raw)
        && raw.split("${").skip(1).all(|part| {
            let Some((body, _)) = part.split_once('}') else {
                return true;
            };
            body.split(":-").all(|piece| !suspect(piece))
        })
}

pub(super) fn suspect(s: &str) -> bool {
    redact::suspect(s.as_bytes()).is_some() || crate::v2::git::scan::secret_value(s)
}

pub(crate) fn literal_ref(s: &str) -> bool {
    ["${home}", "${var:", "${secret:", "${env:", "${skill_dir:"]
        .iter()
        .any(|marker| s.contains(marker))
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
    home: &Path,
) -> bool {
    match (key, node) {
        ("args", Value::Array(args)) => {
            let masks = (0..args.len())
                .map(|i| {
                    let mut fragments = vec![];
                    let label = arguments::inspect(args, i, &mut |value| {
                        fragments.push(SecretBytes(value.as_bytes().to_vec()));
                    });
                    (label, fragments)
                })
                .collect::<Vec<_>>();
            for (index, (hidden, fragments)) in masks.into_iter().enumerate() {
                let Value::String(arg) = &mut args[index] else {
                    continue;
                };
                if let Some(label) = hidden {
                    let handle = ledger.issue(file, &format!("{ptr}/{index}"), &label, arg);
                    if arguments::name_only_word(arg) {
                        ledger.argument_words.insert(handle.0.clone());
                    }
                    if !fragments.is_empty() {
                        ledger.fragments.insert(handle.0.clone(), fragments);
                    }
                    *arg = format!("${{secret:{}}}", handle.0);
                    continue;
                }
                if (is_symbolic_ref(arg) && !literal_ref(arg))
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
                if !home::single_path(arg, home) {
                    *arg = placeholder(ledger, file, &format!("{ptr}/{index}"), "args", arg, false);
                }
            }
        }
        ("command" | "cwd", Value::String(s)) => {
            let known = suspect(s);
            if known
                || literal_ref(s)
                || (!home::single_path(s, home)
                    && (key == "cwd"
                        || s.contains(home.to_string_lossy().as_ref())
                        || s.contains(char::is_whitespace)))
            {
                *s = placeholder(ledger, file, ptr, key, s, known);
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
    if literal_ref(raw) {
        return placeholder(ledger, file, ptr, "网址", raw, suspect(raw));
    }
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
            let Some((name, encoded)) = pair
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
            let known = sensitive_value(&key, &value) || suspect(&value);
            if is_symbolic_ref(&value) || (!known && is_harmless_query_param(&key, &value)) {
                out.push_str(pair);
            } else {
                out.push_str(name);
                out.push('=');
                let ptr = format!("{ptr}?{key}");
                if known && arguments::check_fragment(&value) {
                    let handle = ledger.issue(file, &ptr, &key, &value);
                    let mut fragments = vec![SecretBytes(value.as_bytes().to_vec())];
                    if encoded != value {
                        fragments.push(SecretBytes(encoded.as_bytes().to_vec()));
                    }
                    ledger.fragments.insert(handle.0.clone(), fragments);
                    out.push_str(&format!("${{secret:{}}}", handle.0));
                } else {
                    out.push_str(&placeholder(ledger, file, &ptr, &key, &value, known));
                }
            }
        }
    }
    out
}

pub(crate) fn literal_warning(id: &str, field: &str) -> String {
    format!("连接「{id}」的{field}原文含有知识库的占位符，写回时可能会替换原文。请先改成实际值或跳过这条连接。")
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
    } else if tail == "/cwd" {
        "工作目录 cwd".into()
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
                    if !is_sensitive_key_name(name) && !suspect(raw) && home::single_path(raw, home)
                    {
                        continue;
                    }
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
            capture(
                key,
                &mut value.clone(),
                &ptr,
                Path::new(""),
                &mut ledger,
                home,
            );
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
            let field = field_label(&record.pointer, &record.key_hint);
            if after
                .raw_value(&record.handle)
                .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
                .is_some_and(literal_ref)
            {
                return Err(Code::Blocked.err(literal_warning(id, &field)));
            }
            return Err(Code::Blocked.err(format!("连接「{id}」的{field}可能含有密钥，不能直接收回知识库。请改回原值，或先选「不再管理这一处」，再到导入页换个名字导入并逐项确认。")));
        }
    }
    Ok(())
}
