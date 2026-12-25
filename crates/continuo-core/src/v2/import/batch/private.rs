//! Never serialize native MCP values, including arguments and non-secret headers.
//! The service can pass the approved values directly to C2's private LocalInput.
use super::*;
use crate::v2::{
    adapter::transforms::mcp::find_secret_handles,
    secrets::envelope::{LocalInput, Secret},
};
use age::secrecy::SecretString;

#[derive(Default)]
pub struct PrivateInputs {
    values: BTreeMap<String, (Destination, Secret)>,
}

impl PrivateInputs {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    /// IDs for credentials, repository-relative ciphertext destinations for whole files.
    pub fn routes(&self) -> impl Iterator<Item = (&str, Destination)> {
        self.values
            .iter()
            .map(|(key, (route, _))| (key.as_str(), *route))
    }
    pub(super) fn insert(&mut self, key: String, route: Destination, value: Vec<u8>) -> Result<()> {
        if self
            .values
            .insert(key, (route, Secret::new(value)))
            .is_some()
        {
            return Err(invalid());
        }
        Ok(())
    }
    pub(super) fn digest(&self) -> Result<String> {
        digest_json(
            &self
                .values
                .iter()
                .map(|(id, (route, bytes))| (id, route, sha256_hex(bytes)))
                .collect::<Vec<_>>(),
        )
    }
}

impl LocalInput for PrivateInputs {
    fn value(&self, id: &str) -> Result<Secret> {
        self.values
            .get(id)
            .map(|(_, v)| v.clone())
            .ok_or_else(blocked)
    }
    fn passphrase(&self) -> Result<SecretString> {
        Err(blocked())
    }
    fn retype(&self, _: &SecretString) -> Result<SecretString> {
        Err(blocked())
    }
}

const UNCERTAIN_NOTICE: &str = "认不出是不是密钥；不加密的话会明文进库";
const UNCERTAIN_ARG_NOTICE: &str =
    "认不出是不是密钥；不加密会明文进库。命令行参数 args 不支持密钥引用：如果是密钥请先取消勾选并改放到环境变量 env，确认不是密钥再选照旧明文";

fn field_label(pointer_tail: &str, key_hint: &str) -> String {
    if pointer_tail.starts_with("/args/")
        && !pointer_tail.contains('?')
        && !key_hint.is_empty()
        && !key_hint.starts_with("args[")
        && key_hint
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        format!("{pointer_tail} ({key_hint})")
    } else {
        pointer_tail.to_owned()
    }
}

pub(super) fn inspect(row: &mut Candidate, fields: &Value, ledger: &SecretLedger) -> Result<()> {
    let location = &row.sources[0].source;
    let parent = location.locator.as_deref().ok_or_else(invalid)?;
    let mut fingerprints = vec![];
    row.fields = fields
        .as_object()
        .ok_or_else(invalid)?
        .keys()
        .cloned()
        .collect();
    for handle in find_secret_handles(fields) {
        // An existing symbolic reference must not borrow a handle issued for
        // another server in this document.
        let Some(record) = ledger.records().iter().find(|r| {
            r.handle == handle
                && r.path == location.path
                && r.pointer
                    .strip_prefix(parent)
                    .is_some_and(|s| s.starts_with('/'))
        }) else {
            row.selectable = false;
            row.warnings.push("未解析的密钥引用，需本机重新配置".into());
            continue;
        };
        let tail = &record.pointer[parent.len()..];
        let field = field_label(tail, &record.key_hint);
        let key = format!(
            "import-{}",
            &digest_json(&(&row.key, tail, row.secrets.len()))?[..24]
        );
        let in_args = tail.starts_with("/args/");
        let options = match (record.uncertain, in_args) {
            (false, false) => vec![
                Destination::Encrypted,
                Destination::LocalOnly,
                Destination::Discard,
            ],
            (false, true) => {
                row.selectable = false;
                row.warnings.push(format!(
                    "命令行参数 {} 含有密钥，不能直接导入：Continuo 不允许在 args 里引用密钥，请先改放到环境变量 env 后再导入",
                    field
                ));
                vec![]
            }
            (true, false) => vec![
                Destination::Encrypted,
                Destination::Plain,
                Destination::LocalOnly,
                Destination::Discard,
            ],
            (true, true) => vec![Destination::Plain],
        };
        let notice = if !record.uncertain {
            None
        } else if in_args {
            Some(UNCERTAIN_ARG_NOTICE)
        } else {
            Some(UNCERTAIN_NOTICE)
        };
        fingerprints.push((tail.to_owned(), record.value_sha256.clone()));
        row.secrets.push(SecretField {
            key,
            field,
            options,
            uncertain: record.uncertain,
            notice,
        });
    }
    if !row.secrets.is_empty() {
        if row
            .secrets
            .iter()
            .any(|s| s.options.contains(&Destination::Encrypted))
        {
            row.encryption_prompt = Some(encrypt::preview(true));
        }
        let has_blocked_arg = row
            .secrets
            .iter()
            .any(|s| !s.uncertain && s.options.is_empty());
        let has_detected = row.secrets.iter().any(|s| !s.uncertain);
        let has_uncertain = row.secrets.iter().any(|s| s.uncertain);
        row.column = attention(if has_blocked_arg {
            "命令行参数里含有密钥，不能直接导入，请先改放到环境变量 env"
        } else {
            match (has_detected, has_uncertain) {
                (true, true) => "有密钥和认不出来的字段，需逐项选加密或明文（不加密会明文进库）",
                (false, true) => "有认不出来的字段，不加密会明文进库，需逐项选择或全选加密",
                (true, false) => "每个密钥须选择加密同步、只留本机或丢弃",
                (false, false) => unreachable!(),
            }
        });
    }
    // Handle numbers are assigned per document. They must not prevent a
    // match between equivalent servers in documents with different order.
    let mut normalized = fields.clone();
    for (i, handle) in find_secret_handles(fields).into_iter().enumerate() {
        let token = format!("${{secret:{}}}", handle.0);
        substitute(&mut normalized, &token, Some(&format!("#credential-{i}")))?;
    }
    let namespace = fields.get("x").map(|_| &row.sources[0].agent);
    row.sha256 = digest_json(&(namespace, normalized, fingerprints))?;
    Ok(())
}

pub(super) fn substitute(node: &mut Value, from: &str, to: Option<&str>) -> Result<bool> {
    match node {
        Value::String(s) if s.contains(from) => {
            if let Some(to) = to {
                *s = s.replace(from, to)
            } else if let Some((base, query)) = s.split_once('?') {
                let keep = query
                    .split('&')
                    .filter(|q| !q.contains(from))
                    .collect::<Vec<_>>()
                    .join("&");
                *s = if keep.is_empty() {
                    base.into()
                } else {
                    format!("{base}?{keep}")
                };
            } else {
                return Ok(false);
            }
        }
        Value::Object(map) => {
            let mut remove = vec![];
            for (key, value) in map.iter_mut() {
                if !substitute(value, from, to)? {
                    remove.push(key.clone());
                }
            }
            for key in remove {
                map.remove(&key);
            }
        }
        Value::Array(items) => {
            // Dropping a positional argument can change command semantics.
            for v in items {
                if !substitute(v, from, to)? {
                    return Err(blocked());
                }
            }
        }
        _ => {}
    }
    Ok(true)
}

pub(super) fn encode_query_value(raw: &str) -> String {
    let encoded: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("k", raw)
        .finish();
    encoded
        .strip_prefix("k=")
        .unwrap_or(&encoded)
        .to_owned()
}

pub(super) fn connection(
    row: &Candidate,
    mut fields: Value,
    ledger: &SecretLedger,
    choice: &Choice,
    inputs: &mut PrivateInputs,
) -> Result<(String, BTreeSet<Vec<u8>>)> {
    let handles = find_secret_handles(&fields);
    if handles.len() != row.secrets.len() {
        return Err(invalid());
    }
    let known_keys: BTreeSet<&str> = row.secrets.iter().map(|f| f.key.as_str()).collect();
    if choice
        .secrets
        .keys()
        .any(|k| !known_keys.contains(k.as_str()))
    {
        return Err(invalid());
    }
    let missing: Vec<&str> = row
        .secrets
        .iter()
        .filter(|f| choice.route_for(f).is_none())
        .map(|f| f.field.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(Code::InvalidParams.err(format!(
            "连接「{}」还有未选择的字段（{}）：请逐项选择加密或明文，或全选加密；未选择不会写入知识库",
            choice.id,
            missing.join("、")
        )));
    }
    let mut protected_values: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut plain_handles = Vec::new();
    for (handle, field) in handles.into_iter().zip(&row.secrets) {
        let route = choice.route_for(field).ok_or_else(invalid)?;
        if !field.options.contains(&route) {
            if field.field.starts_with("/args/")
                && matches!(route, Destination::Encrypted | Destination::LocalOnly)
            {
                return Err(Code::Blocked.err(format!(
                    "连接「{}」的命令行参数 {} 不支持密钥引用：Continuo 不允许在 args 里放密钥，请先改放到环境变量 env，或确认不是密钥后显式选 plain",
                    choice.id, field.field
                )));
            }
            return Err(invalid());
        }
        let token = format!("${{secret:{}}}", handle.0);
        // Reject a literal look-alike reference, even inside the same server.
        if fields.to_string().matches(&token).count() != 1 {
            return Err(blocked());
        }
        match route {
            Destination::Encrypted | Destination::LocalOnly => {
                let value = ledger.raw_value(&handle).ok_or_else(blocked)?;
                inputs.insert(field.key.clone(), route, value.as_bytes().to_vec())?;
                protected_values.insert(value.as_bytes().to_vec());
                let target = format!("${{secret:{}}}", field.key);
                substitute(&mut fields, &token, Some(target.as_str()))?;
            }
            Destination::Discard => {
                substitute(&mut fields, &token, None)?;
            }
            Destination::Plain => {
                if !field.uncertain {
                    return Err(invalid());
                }
                plain_handles.push((handle, field, token));
            }
        }
    }
    for (handle, field, token) in plain_handles {
        let value = ledger.raw_value(&handle).ok_or_else(blocked)?;
        // Never allow a value chosen for encryption on the same connection to also go in plain.
        if protected_values.contains(value.as_bytes())
            || redact::suspect(value.as_bytes()).is_some()
        {
            return Err(blocked());
        }
        let text_val = std::str::from_utf8(value.as_bytes()).map_err(|_| blocked())?;
        let replacement = if field.field.contains('?') {
            encode_query_value(text_val)
        } else {
            text_val.to_owned()
        };
        substitute(&mut fields, &token, Some(replacement.as_str()))?;
    }
    if let Some(x) = fields.as_object_mut().ok_or_else(invalid)?.remove("x") {
        fields["x"] = serde_json::json!({(row.sources[0].agent.clone()): x});
    }
    let text = toml_edit::ser::to_string_pretty(&fields).map_err(|_| blocked())?;
    if ledger.leaks_into(text.as_bytes()) || text.contains("host-secret-") {
        return Err(blocked());
    }
    Ok((text, protected_values))
}
