//! Never serialize native MCP values, including arguments and non-secret headers.
//! The service can pass the approved values directly to C2's private LocalInput.
use super::*;
use crate::v2::{
    adapter::{
        host::filter::{field_label, literal_ref, literal_warning, pasted_reference, PASTED_NAME},
        transforms::mcp::find_secret_handles,
    },
    compose::home,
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
    "命令、参数和工作目录不支持密钥引用。是密钥请先改放到环境变量 env，确认不是密钥再选照旧明文，会明文进库。";
const UNCERTAIN_URL_NOTICE: &str =
    "这里不支持密钥引用。是密钥请先改放到请求头或带名称的查询参数，确认不是密钥再选照旧明文，会明文进库。";

pub(super) fn inspect(
    row: &mut Candidate,
    fields: &Value,
    ledger: &SecretLedger,
    batch: &Batch<'_>,
) -> Result<()> {
    // Inspect possible plaintext without changing any bytes destined for encryption.
    let mut preview = fields.clone();
    // Keep the path review on decoded values. Check the storage format on
    // escaped query values and real reference syntax, never on display labels.
    let mut proposed = fields.clone();
    let location = &row.sources[0].source;
    let parent = location.locator.as_deref().ok_or_else(invalid)?;
    let mut fingerprints = vec![];
    row.fields = fields
        .as_object()
        .ok_or_else(invalid)?
        .keys()
        .cloned()
        .collect();
    if let Some(index) = fields
        .get("args")
        .and_then(Value::as_array)
        .and_then(|args| args.iter().position(|v| !v.is_string()))
    {
        row.selectable = false;
        row.warnings.push(format!(
            "连接「{}」的第 {} 个参数不是文字，请改成文字再收进来。",
            row.id,
            index + 1
        ));
    }
    let serialized = fields.to_string();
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
            row.warnings.push(format!(
                "连接「{}」有未解析的密钥引用，请在本机重新配置后再收进来。",
                row.id
            ));
            continue;
        };
        let tail = &record.pointer[parent.len()..];
        let field = field_label(tail, &record.key_hint);
        let key = format!(
            "import-{}",
            &digest_json(&(&row.key, tail, row.secrets.len()))?[..24]
        );
        let command = tail.starts_with("/args/") || matches!(tail, "/command" | "/cwd");
        let token = format!("${{secret:{}}}", handle.0);
        let bytes = ledger.raw_value(&handle).ok_or_else(invalid)?;
        let raw = std::str::from_utf8(bytes.as_bytes()).map_err(|_| invalid())?;
        if serialized.matches(&token).count() != 1 {
            row.selectable = false;
            row.warnings.push(format!(
                "连接「{}」的{field}含有重复的密钥引用，请移除后再收进来。",
                row.id
            ));
        }
        // Reassemble the entire URL too. A single path component such as
        // "home" is only a local-path marker with the surrounding slashes.
        fingerprints.push((tail.to_owned(), record.value_sha256.clone()));
        if literal_ref(raw) {
            row.selectable = false;
            row.warnings.push(literal_warning(&row.id, &field));
            substitute(&mut preview, &token, Some("（占位符）"))?;
            continue;
        }
        if (tail.starts_with("/headers/") || tail.starts_with("/http_headers/"))
            && batch.local_path(raw)
        {
            row.selectable = false;
            row.warnings.push(format!(
                "连接「{}」的请求头 {field} 含有不能同步的本机路径，请移除这处路径或跳过这条连接。",
                row.id
            ));
            substitute(&mut preview, &token, Some("（本机路径）"))?;
            continue;
        }
        let shown = if record.uncertain {
            raw
        } else {
            "（密钥）"
        };
        substitute(&mut preview, &token, Some(shown))?;
        let stored = if record.uncertain {
            plain_value(&field, raw)
        } else {
            format!("${{secret:{key}}}")
        };
        substitute(&mut proposed, &token, Some(&stored))?;
        let literal = command || tail == "/url" || tail.starts_with("/url/");
        let options = match (record.uncertain, literal) {
            (false, false) => vec![
                Destination::Encrypted,
                Destination::LocalOnly,
                Destination::Discard,
            ],
            (false, true) => {
                row.selectable = false;
                if tail.starts_with("/args/") {
                    row.warnings.push(format!(
                        "连接「{}」的{field}里直接写着密钥 {}。请改放到环境变量 env，再收进来。",
                        row.id, record.key_hint
                    ));
                } else {
                    let advice = if command {
                        "命令、参数和工作目录不能含密钥，请先改放到环境变量 env"
                    } else {
                        "请移除网址中的账号、密码或片段，将密钥改放到请求头或带名称的查询参数"
                    };
                    row.warnings.push(format!(
                        "连接「{}」的{field}不能直接收进来。{advice}，再收进来。",
                        row.id
                    ));
                }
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
        } else if command {
            Some(UNCERTAIN_ARG_NOTICE)
        } else if literal {
            Some(UNCERTAIN_URL_NOTICE)
        } else {
            Some(UNCERTAIN_NOTICE)
        };
        row.secrets.push(SecretField {
            key,
            field,
            options,
            uncertain: record.uncertain,
            notice,
        });
    }
    for (key, value) in preview.as_object_mut().ok_or_else(invalid)? {
        if pasted_reference(key, value, None) {
            row.selectable = false;
            row.warnings.push(format!(
                "连接「{}」的 {key} 无法收进来。{PASTED_NAME}，或跳过这条连接。",
                row.id
            ));
            continue;
        }
        if home::FIELDS.contains(&key.as_str()) {
            match home::fold(&row.id, key, value, batch.guard.home()) {
                Ok(notices) => row.warnings.extend(notices),
                Err(e) => {
                    row.selectable = false;
                    row.warnings.push(e.message);
                    continue;
                }
            }
        }
        let field = match key.as_str() {
            "headers" => "请求头",
            "url" => "网址",
            "x" => "扩展设置",
            "cwd" => "工作目录 cwd",
            "command" => "启动命令",
            "args" => "参数",
            "env" => "环境变量",
            _ => "连接设置",
        };
        let text = value.to_string();
        if batch.local_path(&text) {
            row.selectable = false;
            row.warnings.push(format!(
                "连接「{}」的{field}含有不能同步的本机路径，请移除这处路径或跳过这条连接。",
                row.id
            ));
        } else if text.contains("host-secret-") || redact::suspect(text.as_bytes()).is_some() {
            row.selectable = false;
            row.warnings.push(format!(
                "连接「{}」的{field}含有受保护的值或保留引用，请移除后再收进来。",
                row.id
            ));
        }
    }
    if row.selectable
        && row
            .secrets
            .iter()
            .any(|s| s.options.contains(&Destination::Encrypted))
    {
        if let Some(words) =
            crate::v2::secrets::grants::import_warning(batch.guard, batch.library, &proposed)
        {
            row.grant_warning = Some(words.clone());
            row.warnings.push(words);
        }
    }
    if row.selectable {
        if let Err(e) = encode(row, &row.id, proposed, batch.guard.home()) {
            row.selectable = false;
            row.warnings.push(e.message);
        }
    }
    if !row.secrets.is_empty() || !row.selectable {
        if row
            .secrets
            .iter()
            .any(|s| s.options.contains(&Destination::Encrypted))
        {
            row.encryption_prompt = Some(encrypt::preview(true));
        }
        let has_detected = row.secrets.iter().any(|s| !s.uncertain);
        let has_uncertain = row.secrets.iter().any(|s| s.uncertain);
        row.column = attention(if !row.selectable {
            "这条连接有不能直接收进来的字段，请按提示修改后再收进来"
        } else {
            match (has_detected, has_uncertain) {
                (true, true) => "有密钥和认不出来的字段，需逐项选加密或明文（不加密会明文进库）",
                (false, true) => "有认不出来的字段，需逐项确认，选照旧明文会明文进库",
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
                    return Err(Code::Blocked
                        .err("删除参数会改变后续参数的位置，请保留参数或跳过这条连接。"));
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
    encoded.strip_prefix("k=").unwrap_or(&encoded).to_owned()
}

pub(super) fn refuse(id: &str) -> crate::Error {
    Code::Blocked.err(format!(
        "连接「{id}」含有不能直接写入的本机路径、密钥或保留引用。请检查原配置或跳过这条连接。"
    ))
}

pub(super) fn connection(
    row: &Candidate,
    mut fields: Value,
    ledger: &SecretLedger,
    home: &Path,
    choice: &Choice,
    inputs: &mut PrivateInputs,
) -> Result<(String, BTreeSet<Vec<u8>>)> {
    let rejected = || refuse(&choice.id);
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
        return Err(Code::InvalidParams.err(format!(
            "连接「{}」的待确认字段已变化，请重新预览并选择。",
            choice.id
        )));
    }
    let missing: Vec<&str> = row
        .secrets
        .iter()
        .filter(|f| choice.route_for(f).is_none())
        .map(|f| f.field.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(Code::InvalidParams.err(format!(
            "连接「{}」还有未选择的字段（{}）：请按每项支持的方式确认，未选择不会写入知识库",
            choice.id,
            missing.join("、")
        )));
    }
    let mut protected_values: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut plain_handles = Vec::new();
    for (handle, field) in handles.into_iter().zip(&row.secrets) {
        let route = choice.route_for(field).ok_or_else(invalid)?;
        if !field.options.contains(&route) {
            return Err(Code::Blocked.err(format!(
                "连接「{}」的{}不支持该选项。{}",
                choice.id,
                field.field,
                field
                    .notice
                    .unwrap_or("请为密钥选择加密同步、只留本机或丢弃。")
            )));
        }
        let token = format!("${{secret:{}}}", handle.0);
        // Reject a literal look-alike reference, even inside the same server.
        if fields.to_string().matches(&token).count() != 1 {
            return Err(rejected());
        }
        match route {
            Destination::Encrypted | Destination::LocalOnly => {
                let value = ledger.raw_value(&handle).ok_or_else(rejected)?;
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
        let value = ledger.raw_value(&handle).ok_or_else(rejected)?;
        // Never allow a value chosen for encryption on the same connection to also go in plain.
        if protected_values.contains(value.as_bytes())
            || redact::suspect(value.as_bytes()).is_some()
        {
            return Err(Code::Blocked.err(format!(
                "连接「{}」的{}含有受保护的值，请改为加密或移除后重新收进来。",
                choice.id, field.field
            )));
        }
        let text_val = std::str::from_utf8(value.as_bytes()).map_err(|_| rejected())?;
        let replacement = plain_value(&field.field, text_val);
        substitute(&mut fields, &token, Some(replacement.as_str()))?;
    }
    Ok((encode(row, &choice.id, fields, home)?, protected_values))
}

fn plain_value(field: &str, raw: &str) -> String {
    if field.starts_with("/url?") {
        encode_query_value(raw)
    } else {
        raw.to_owned()
    }
}

/// Discovery checks the most literal permitted choices. Check the exact
/// selected bytes too, before the batch can be confirmed.
fn encode(row: &Candidate, id: &str, mut fields: Value, home: &Path) -> Result<String> {
    let rejected = || refuse(id);
    for key in home::FIELDS {
        if let Some(value) = fields.get_mut(key) {
            home::fold(id, key, value, home)?;
        }
    }
    if let Some(x) = fields.as_object_mut().ok_or_else(invalid)?.remove("x") {
        fields["x"] = serde_json::json!({(row.sources[0].agent.clone()): x});
    }
    let text = toml_edit::ser::to_string_pretty(&fields).map_err(|_| rejected())?;
    if text.contains("host-secret-") {
        return Err(rejected());
    }
    let path = format!("连接「{id}」");
    let table = crate::format_v1::parse(&path, &text)?;
    let names = row.secrets.iter().map(|s| s.key.clone()).collect();
    crate::format_v1::check_mcp(&path, table, &names)?;
    Ok(text)
}
