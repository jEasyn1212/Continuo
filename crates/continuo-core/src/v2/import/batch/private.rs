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
        let field = record.pointer[parent.len()..].to_owned();
        let key = format!(
            "import-{}",
            &digest_json(&(&row.key, &field, row.secrets.len()))?[..24]
        );
        fingerprints.push((field.clone(), record.value_sha256.clone()));
        row.secrets.push(SecretField {
            key,
            field,
            options: [
                Destination::Encrypted,
                Destination::LocalOnly,
                Destination::Discard,
            ],
        });
    }
    if !row.secrets.is_empty() {
        row.encryption_prompt = Some(encrypt::preview(true));
        row.column = attention("每个密钥须选择加密同步、只留本机或丢弃");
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

pub(super) fn connection(
    row: &Candidate,
    mut fields: Value,
    ledger: &SecretLedger,
    choice: &Choice,
    inputs: &mut PrivateInputs,
) -> Result<String> {
    let handles = find_secret_handles(&fields);
    if handles.len() != row.secrets.len() || choice.secrets.len() != handles.len() {
        return Err(invalid());
    }
    for (handle, field) in handles.into_iter().zip(&row.secrets) {
        let route = *choice.secrets.get(&field.key).ok_or_else(invalid)?;
        let token = format!("${{secret:{}}}", handle.0);
        // Reject a literal look-alike reference, even inside the same server.
        if fields.to_string().matches(&token).count() != 1 {
            return Err(blocked());
        }
        let target = format!("${{secret:{}}}", field.key);
        if route != Destination::Discard {
            let value = ledger.raw_value(&handle).ok_or_else(blocked)?;
            inputs.insert(field.key.clone(), route, value.as_bytes().to_vec())?;
        }
        substitute(
            &mut fields,
            &token,
            (route != Destination::Discard).then_some(target.as_str()),
        )?;
    }
    if let Some(x) = fields.as_object_mut().ok_or_else(invalid)?.remove("x") {
        fields["x"] = serde_json::json!({(row.sources[0].agent.clone()): x});
    }
    let text = toml_edit::ser::to_string_pretty(&fields).map_err(|_| blocked())?;
    if ledger.leaks_into(text.as_bytes()) || text.contains("host-secret-") {
        return Err(blocked());
    }
    Ok(text)
}
