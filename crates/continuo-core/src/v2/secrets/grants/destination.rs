//! Identify complete, unambiguous slots on the host. Never expand secrets
//! in adapter code or perform substring replacement in a serialized file.
use super::*;
use crate::v2::adapter::transforms::mcp::SecretStyle;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Serialize)]
pub(super) enum Field {
    Header(String, String),
    Environment(String),
    Query(String, usize),
}
#[derive(Clone, Serialize)]
pub(super) struct Slot {
    pub id: String,
    pub field: Field,
    pub variable: Option<String>,
    // Keep existing grant fingerprints unchanged when there is no scheme.
    #[serde(skip_serializing_if = "str::is_empty")]
    env_prefix: &'static str,
}

fn handle(text: &str) -> Option<&str> {
    text.strip_prefix("${secret:")?
        .strip_suffix('}')
        .filter(|s| is_id(s) && *s != "recovery-key")
}
fn safe(text: &str) -> bool {
    !text.chars().any(char::is_control)
        && !text.contains("${")
        && redact::suspect(text.as_bytes()).is_none()
}
fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn sensitive(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    [
        "token",
        "key",
        "password",
        "secret",
        "auth",
        "cookie",
        "credential",
        "signature",
        "pass",
        "private",
        "session",
    ]
    .iter()
    .any(|v| lower.contains(v))
}

/// Only arguments and ordinary values may carry agent-side variable names.
/// Keep commands, working directories and addresses on the literal-only path.
/// Never consult the process environment, or interpret other template syntax.
/// With a required prefix, only that prefix plus one whole name is valid.
fn variable_names<'a>(mut text: &'a str, required_prefix: Option<&str>) -> Result<Vec<&'a str>> {
    let mut names = Vec::new();
    while let Some((before, tail)) = text.split_once("${") {
        let (body, after) = tail.split_once('}').ok_or_else(pending)?;
        let name = body.strip_prefix("env:").unwrap_or(body);
        if !safe(before)
            || !identifier(name)
            || !safe(name)
            || crate::v2::git::scan::secret_value(name)
            || required_prefix.is_some_and(|prefix| before != prefix || !after.is_empty())
        {
            return Err(pending());
        }
        names.push(name);
        text = after;
    }
    if !safe(text) || required_prefix.is_some() && names.is_empty() {
        return Err(pending());
    }
    Ok(names)
}

fn allowed_transport(raw: &str, url: &Url) -> bool {
    let Some(rest) = raw.strip_prefix(&format!("{}://", url.scheme())) else {
        return false;
    };
    let host = match url.host() {
        Some(url::Host::Domain(_)) => return url.scheme() == "https",
        Some(ip) => ip.to_string(),
        None => return false,
    };
    // The URL parser normalizes numeric IP spellings. Require the literal
    // authority too, including brackets for IPv6 and an optional decimal port.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let literal = authority == host
        || url
            .port_or_known_default()
            .is_some_and(|port| authority == format!("{host}:{port}"));
    literal
        && (url.scheme() == "https"
            || url.scheme() == "http" && matches!(host.as_str(), "127.0.0.1" | "[::1]"))
}

fn url_problem(words: &str) -> crate::Error {
    about(reason("unsafe_url"), "says", json!(words))
}

fn query(raw: &str, slots: &mut Vec<Slot>) -> Result<String> {
    check_query(raw, slots).map_err(|e| {
        if why(&e) == "unsafe_destination" {
            url_problem(
                "这个网址或查询参数还不能用密钥。请移除账号、密码和片段，并使用名字不重复的有名参数",
            )
        } else {
            e
        }
    })
}

fn check_query(raw: &str, slots: &mut Vec<Slot>) -> Result<String> {
    let host_variable = raw.split_once("://").is_some_and(|(_, tail)| {
        tail.split(['/', '?', '#'])
            .next()
            .is_some_and(|host| host.contains('$'))
    });
    if host_variable
        || raw
            .split("${")
            .skip(1)
            .any(|part| !part.starts_with("secret:"))
    {
        return Err(about(
            reason("variable_url"),
            "says",
            json!("网址含变量引用，无法确定密钥会交给谁。请把连接的网址改成固定地址，再允许用密钥"),
        ));
    }
    let url = Url::parse(raw).map_err(|_| pending())?;
    let base = raw.split('?').next().ok_or_else(pending)?;
    if !allowed_transport(raw, &url) {
        return Err(url_problem(
            "请使用固定的 https 网址，只有 127.0.0.1 和 [::1] 可以使用 http",
        ));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !safe(base)
        || base.contains('@')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.match_indices('%').any(|(i, _)| {
            raw.as_bytes()
                .get(i + 1..i + 3)
                .is_none_or(|v| !v.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return Err(pending());
    }
    let mut names = BTreeSet::new();
    if let Some((_, query)) = raw.split_once('?') {
        for (index, pair) in query.split('&').enumerate() {
            let (_, value) = pair.split_once('=').ok_or_else(pending)?;
            let (name, decoded) = url::form_urlencoded::parse(pair.as_bytes())
                .next()
                .ok_or_else(pending)?;
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                || decoded.contains('\u{fffd}')
                || pair.contains(';')
            {
                return Err(pending());
            }
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(url_problem(
                    "网址里有重名的查询参数，请改成不同的名字再允许用密钥",
                ));
            }
            if let Some(id) = handle(value) {
                slots.push(Slot {
                    id: id.into(),
                    field: Field::Query(name.into_owned(), index),
                    variable: None,
                    env_prefix: "",
                });
            } else if (sensitive(&name) && !crate::format_v1::setting_literal(&decoded))
                || !safe(&decoded)
                || decoded.contains('%')
            {
                return Err(pending());
            }
        }
    }
    // Query values are never shown, even in an interactive prompt.
    Ok(format!(
        "{}{}",
        url.origin().ascii_serialization(),
        url.path()
    ))
}

pub(super) struct Destination {
    pub display: String,
    pub slots: Vec<Slot>,
    pub references: Vec<String>,
}

fn remote(name: &str) -> bool {
    name == "mcp-remote" || name.starts_with("mcp-remote@")
}

fn explanation(error: &crate::Error) -> &str {
    error
        .details
        .as_ref()
        .and_then(|d| d["says"].as_str())
        .unwrap_or("这个网址或请求头还不能用密钥，请检查变量引用和密钥位置")
}

/// Only report positions. This also runs over unconfirmed native input.
pub(super) fn stdio<'a>(
    fields: &'a Value,
    references: &mut Vec<String>,
    slots: &mut Vec<Slot>,
) -> std::result::Result<&'a str, String> {
    let command = fields["command"]
        .as_str()
        .ok_or("命令、参数或工作目录的格式有误")?;
    if command.is_empty()
        || !safe(command)
        || !Path::new(command).is_absolute()
            && (command.starts_with('-')
                || command
                    .chars()
                    .any(|c| c.is_whitespace() || ";|&`$<>()\"'".contains(c)))
    {
        return Err("启动命令不完整或混有其他内容，请把程序和参数分开填写".into());
    }
    if let Some(args) = fields.get("args") {
        let args = args.as_array().ok_or("命令、参数或工作目录的格式有误")?;
        let executable = Path::new(command).file_name().and_then(|n| n.to_str());
        let endpoint = if executable.is_some_and(remote) {
            Some(0)
        } else {
            args.iter()
                .position(|v| {
                    v.as_str()
                        .is_some_and(|a| remote(a.strip_prefix("--package=").unwrap_or(a)))
                })
                .map(|i| i + 1)
        };
        for (i, arg) in args.iter().enumerate() {
            if let Some(label) = arguments::mask(args, i) {
                return Err(format!(
                    "第 {} 个参数里直接写着密钥 {label}，请改放在环境变量中",
                    i + 1
                ));
            }
            let arg = arg.as_str().ok_or("命令、参数或工作目录的格式有误")?;
            if let Some(first) = endpoint {
                let address = arg.strip_prefix("--url=").unwrap_or(arg);
                if address.contains("://") || (i == first && !address.starts_with('-')) {
                    query(address, &mut vec![]).map_err(|e| {
                        format!(
                            "第 {} 个参数是 mcp-remote 的网址。{}",
                            i + 1,
                            explanation(&e)
                        )
                    })?;
                }
            }
            let vars = variable_names(arg, None).map_err(|_| {
                format!(
                    "第 {} 个参数含无效引用或受保护的值，请把密钥放在环境变量中",
                    i + 1
                )
            })?;
            if !vars.is_empty() {
                references.push(format!("第 {} 个参数 引用 {}", i + 1, vars.join("、")));
            }
        }
    }
    if let Some(cwd) = fields.get("cwd") {
        if !safe(cwd.as_str().ok_or("命令、参数或工作目录的格式有误")?) {
            return Err("工作目录含不支持的引用或受保护的值，请使用固定路径".into());
        }
    }
    if let Some(env) = fields.get("env") {
        for (name, value) in env
            .as_object()
            .ok_or("环境变量的格式有误，请逐项填写名称和值")?
        {
            if !identifier(name) || !safe(name) {
                let shown = if safe(name) && !crate::v2::git::scan::secret_value(name) {
                    name
                } else {
                    "（不显示）"
                };
                return Err(format!(
                    "环境变量 {shown} 名称无效，请使用字母、数字和下划线，不能以数字开头"
                ));
            }
            let value = value
                .as_str()
                .ok_or_else(|| format!("环境变量 {name} 的值必须是文字"))?;
            let prefix = crate::format_v1::credential_prefix(value);
            if let Some(id) = handle(&value[prefix.len()..]) {
                slots.push(Slot {
                    id: id.into(),
                    field: Field::Environment(name.clone()),
                    variable: None,
                    env_prefix: prefix,
                });
            } else {
                let name_only = sensitive(name) && !crate::format_v1::setting_literal(value);
                let vars = variable_names(value, name_only.then_some(prefix)).map_err(|_| {
                    format!("环境变量 {name} 的值不是可识别的引用。请使用完整的密钥或变量引用，密钥前只支持 Bearer、Basic 或 Token 加一个空格")
                })?;
                if !vars.is_empty() {
                    references.push(format!("环境变量 {name} 引用 {}", vars.join("、")));
                }
            }
        }
    }
    Ok(command)
}

pub(super) fn parse(mcp: &ResolvedMcp) -> Result<Destination> {
    parse_fields(&mcp.transport, &mcp.fields).map_err(|e| {
        if mcp.transport == "http" && why(&e) == "unsafe_destination" {
            url_problem(explanation(&e))
        } else {
            e
        }
    })
}

pub(super) fn http_warning(fields: &Value) -> Option<String> {
    parse_fields("http", fields)
        .err()
        .map(|e| explanation(&e).to_owned())
}

fn parse_fields(transport: &str, fields: &Value) -> Result<Destination> {
    let mut references = vec![];
    let mut slots = vec![];
    let http = transport == "http";
    let destination = if http {
        query(fields["url"].as_str().ok_or_else(pending)?, &mut slots)?
    } else if transport == "stdio" {
        let command = stdio(fields, &mut references, &mut slots).map_err(|message| {
            let error = about(reason("program_invalid"), "says", json!(message));
            match fields["command"]
                .as_str()
                .filter(|s| safe(s) && !s.contains(char::is_whitespace))
            {
                Some(command) => about(
                    error,
                    "program",
                    program::invalid_arguments(command, fields, message),
                ),
                None => error,
            }
        })?;
        format!(
            "{command} {}",
            arguments::display(fields)
                .get("args")
                .cloned()
                .unwrap_or_else(|| json!([]))
        )
    } else {
        return Err(pending());
    };

    let mut names = BTreeSet::new();
    if let Some(map) = fields.get("headers").filter(|_| http) {
        for (name, v) in map.as_object().ok_or_else(pending)? {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || !names.insert(name.to_ascii_lowercase())
                || name.eq_ignore_ascii_case("host")
            {
                return Err(pending());
            }
            let value = v.as_str().ok_or_else(pending)?;
            let prefix = if value.starts_with("Bearer ") {
                "Bearer "
            } else {
                ""
            };
            let payload = &value[prefix.len()..];
            let Some(id) = handle(payload) else {
                // A credential-shaped field still cannot carry literal data
                // alongside a name, even if the name itself is valid.
                let name_only = sensitive(name) && !crate::format_v1::setting_literal(value);
                let vars = variable_names(value, name_only.then_some(prefix)).map_err(|_| {
                    url_problem("请求头含不支持的密钥或变量写法。请使用完整引用，密钥前只支持 Bearer 加一个空格")
                })?;
                if !vars.is_empty() {
                    references.push(format!("请求头 {name} 引用 {}", vars.join("、")));
                }
                continue;
            };
            slots.push(Slot {
                id: id.into(),
                field: Field::Header(name.clone(), prefix.into()),
                variable: None,
                env_prefix: "",
            });
        }
    }
    // Every handle has to be in a place this function knows.
    if slots.len() != mcp_codec::count_secret_handles(fields) {
        return Err(pending());
    }
    Ok(Destination {
        display: destination,
        slots,
        references,
    })
}

impl Slot {
    pub fn label(&self) -> String {
        match &self.field {
            Field::Header(name, _) => format!("headers.{name}"),
            Field::Environment(name) => format!("env.{name}"),
            Field::Query(name, _) => format!("query.{name}"),
        }
    }

    /// Same native location as the record produced by the adapter read filter.
    pub fn pointer(&self, codec: &McpCodec, root: &str) -> Result<String> {
        use transforms::structured::encode_pointer;
        let tail = match &self.field {
            Field::Header(name, _) => {
                encode_pointer([codec.http.headers.as_deref().ok_or_else(pending)?, name])
            }
            Field::Environment(name) => {
                encode_pointer([codec.stdio.env.as_deref().ok_or_else(pending)?, name])
            }
            Field::Query(name, _) => {
                format!("{}?{name}", encode_pointer([codec.http.url.as_str()]))
            }
        };
        Ok(format!("{root}{tail}"))
    }

    /// Where the value goes, for a person.
    pub fn words(&self) -> String {
        match &self.field {
            Field::Header(name, _) => format!("请求头 {name}"),
            Field::Environment(name) => format!("环境变量 {name}"),
            Field::Query(name, _) => format!("地址里的参数 {name}"),
        }
    }

    /// Only explicitly provisioned names from the local host. Never read
    /// the process environment or derive a variable from the repository.
    pub fn prefer_reference(
        &mut self,
        codec: &McpCodec,
        fields: &mut Value,
        name: &str,
    ) -> Result<()> {
        if !identifier(name) {
            return Err(pending());
        }
        let (family, key, prefix) = match &self.field {
            Field::Query(..) => return Ok(()),
            Field::Header(k, prefix) => {
                if codec.secret_style == SecretStyle::EnvKey
                    && !(prefix.is_empty() && codec.http.headers_env.is_some()
                        || k.eq_ignore_ascii_case("authorization")
                            && prefix == "Bearer "
                            && codec.http.bearer_env.is_some())
                {
                    return Ok(());
                }
                ("headers", k, prefix.as_str())
            }
            Field::Environment(k) => {
                if codec.secret_style == SecretStyle::EnvKey
                    && (!self.env_prefix.is_empty() || name != k || codec.stdio.env_vars.is_none())
                {
                    return Ok(());
                }
                ("env", k, self.env_prefix)
            }
        };
        if codec.secret_style == SecretStyle::Handle {
            return Ok(());
        }
        fields[family][key] = if !self.env_prefix.is_empty() {
            Value::String(format!("{prefix}${{{name}}}"))
        } else {
            Value::String(format!("{prefix}${{env:{name}}}"))
        };
        self.variable = Some(name.into());
        Ok(())
    }

    pub fn fill(&self, codec: &McpCodec, entry: &mut Value, value: &str) -> Result<()> {
        if value.is_empty() || value.chars().any(char::is_control) || value.contains("${") {
            return Err(pending());
        }
        let expected = format!("${{secret:{}}}", self.id);
        let (family, key, prefix) = match &self.field {
            Field::Query(_, index) => {
                let url = entry.get_mut(&codec.http.url).ok_or_else(pending)?;
                let (base, query) = url
                    .as_str()
                    .and_then(|s| s.split_once('?'))
                    .ok_or_else(pending)?;
                let mut terms =
                    Zeroizing::new(query.split('&').map(str::to_owned).collect::<Vec<_>>());
                let pair = terms.get_mut(*index).ok_or_else(pending)?;
                let (name, placeholder) = pair.split_once('=').ok_or_else(pending)?;
                if placeholder != expected {
                    return Err(pending());
                }
                let encoded = Zeroizing::new(
                    url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>(),
                );
                *pair = format!("{name}={}", encoded.as_str());
                let combined = Zeroizing::new(terms.join("&"));
                let next = format!("{base}?{}", combined.as_str());
                if let Value::String(old) = url {
                    old.zeroize();
                }
                *url = Value::String(next);
                return Ok(());
            }
            Field::Header(k, prefix) => (codec.http.headers.as_ref(), k, prefix.as_str()),
            Field::Environment(k) => (codec.stdio.env.as_ref(), k, self.env_prefix),
        };
        let current = entry
            .get_mut(family.ok_or_else(pending)?)
            .and_then(|m| m.get_mut(key))
            .ok_or_else(pending)?;
        if current.as_str() != Some(format!("{prefix}{expected}").as_str()) {
            return Err(pending());
        }
        *current = Value::String(format!("{prefix}{value}"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::Layer;
    fn rejected(transport: &str, fields: Value) {
        let result = parse(&ResolvedMcp {
            id: "archive".into(),
            layer: Layer::Common,
            transport: transport.into(),
            fields,
            sha256: sha256_hex(b"sample"),
        });
        assert!(matches!(result,Err(e) if e.message==WAIT));
    }
    #[test]
    fn plain_http_accepts_only_literal_loopback_hosts() {
        for url in [
            "http://127.0.0.1",
            "http://127.0.0.1:80/mcp",
            "http://127.0.0.1:1234/mcp",
            "http://[::1]/mcp",
            "http://[::1]:8080/mcp",
            "https://service.invalid/mcp",
            "https://192.168.1.2:443/mcp",
        ] {
            let mut slots = vec![];
            query(&format!("{url}?token=${{secret:paper}}"), &mut slots).unwrap();
            assert_eq!(slots.len(), 1);
        }
        for url in [
            "http://localhost:8080/",
            "http://127.0.0.2/",
            "http://0.0.0.0/",
            "http://192.168.1.2/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[0:0:0:0:0:0:0:1]/",
            "http://127.0.0.1.example.invalid/",
            "http://127.0.0.1@site.invalid/",
            "http://user:pass@127.0.0.1/",
            "http://user:pass@[::1]:8080/",
            "https://user:pass@site.invalid/",
            "http://127.0.0.1./",
            "http://127.1/",
            "http://2130706433/",
            "http://0177.0.0.1/",
            "http://0x7f000001/",
            "http://%31%32%37.0.0.1/",
            "http:////127.0.0.1/",
            "https://2130706433/",
            "https://0177.0.0.1/",
        ] {
            rejected(
                "http",
                json!({"url":url,"headers":{"Authorization":"Bearer ${secret:paper}"}}),
            );
        }
    }
    #[test]
    fn reject_unsafe_endpoints_and_hidden_or_ambiguous_credentials() {
        for url in [
            "https://user@site.invalid/",
            "https://site.invalid/#hidden",
            "https://site.invalid/?k%65y=literal",
            "https://site.invalid/?auth=Bearer-${secret:paper}",
            "https://site.invalid/?key=${secret:paper}&KEY=${secret:another}",
            "https://site.invalid/?token=%24%7Bsecret%3Apaper%7D",
            "https://site.invalid/?key%ZZ=bad",
            "https://site.invalid/?k=%0a",
            "https://site.invalid/?a=%2526key",
            "https://site.invalid/?${secret:paper}=k",
            "https://site.invalid/${secret:paper}",
            "https://${secret:paper}.invalid/",
            "file:///never",
        ] {
            rejected("http", json!({"url":url}));
        }
        for headers in [
            json!({"Authorization":"Bearer literal"}),
            json!({"Host":"${secret:paper}"}),
            json!({"Authorization":"${secret:paper}","authorization":"${secret:another}"}),
            json!({"X-Token":"${secret:paper}\r\nInjected"}),
            json!({"Authorization":"Bearer ${secret:recovery-key}"}),
        ] {
            rejected(
                "http",
                json!({"url":"https://site.invalid/","headers":headers}),
            );
        }
    }
    /// The same secret in several places is one release that shows each of them, so each has to
    /// be known.
    #[test]
    fn a_secret_in_several_places_is_taken_only_where_each_is_known() {
        let places = |transport: &str, fields: Value| -> Vec<String> {
            let mcp = ResolvedMcp {
                id: "archive".into(),
                layer: Layer::Common,
                transport: transport.into(),
                fields,
                sha256: sha256_hex(b"sample"),
            };
            let slots = parse(&mcp).unwrap().slots;
            assert!(slots.iter().all(|s| s.id == "paper"));
            slots.iter().map(Slot::words).collect()
        };
        let headers = json!({"X-Token":"${secret:paper}","X-Key":"Bearer ${secret:paper}"});
        let mut http = json!({"url":"https://site.invalid/?key=${secret:paper}","headers":headers});
        let known = ["地址里的参数 key", "请求头 X-Key", "请求头 X-Token"];
        assert_eq!(places("http", http.clone()), known);
        let mut stdio = json!({"command":"test","args":["one"],"env":{
            "API_KEY":"${secret:paper}","TOKEN":"${secret:paper}"}});
        assert_eq!(
            places("stdio", stdio.clone()),
            ["环境变量 API_KEY", "环境变量 TOKEN"]
        );

        // One more place somewhere else, and all of it is refused.
        for (field, value) in [
            ("url", json!("https://site.invalid/${secret:paper}")),
            ("url", json!("https://site.invalid/?key=x${secret:paper}")),
            ("x", json!({"note":"${secret:paper}"})),
            ("x", json!({"note":["one",{"two":"${secret:paper}"}]})),
        ] {
            let was = std::mem::replace(&mut http[field], value);
            rejected("http", http.clone());
            http[field] = was;
        }
        for name in ["X-Sheet", "X-Key"] {
            let mut http = http.clone();
            http["headers"][name] = json!("${secret:paper} ${secret:paper}");
            rejected("http", http);
        }
        for (field, value) in [
            ("command", json!("test-${secret:paper}")),
            ("args", json!(["one", "${secret:paper}"])),
            ("args", json!(["--desk=${secret:paper}"])),
            ("cwd", json!("/${secret:paper}")),
            ("x", json!({"note":"${secret:paper}"})),
        ] {
            let was = std::mem::replace(&mut stdio[field], value);
            rejected("stdio", stdio.clone());
            stdio[field] = was;
        }
    }
    #[test]
    fn names_do_not_exempt_other_text_or_dynamic_destinations() {
        assert_eq!(
            variable_names("--team=${env:TEAM}-${REGION}", None).unwrap(),
            ["TEAM", "REGION"]
        );
        assert_eq!(
            variable_names("Bearer ${env:API_KEY}", Some("Bearer ")).unwrap(),
            ["API_KEY"]
        );
        let literal = format!("Bearer {}", "x".repeat(20));
        rejected(
            "http",
            json!({"url":"https://site.invalid","headers":{"X-Team":literal}}),
        );
        for fields in [
            json!({"command":"${APP}"}),
            json!({"command":"test","cwd":"${DIR}"}),
            json!({"command":"test","env":{"TOKEN":"value-${NAME}"}}),
            json!({"command":"test","env":{"TEAM":"${secret:paper}-${NAME}"}}),
            json!({"command":"test","args":["${NAME}\nextra"]}),
            json!({"command":"test","args":["${var:other}"]}),
            json!({"command":"test","args":["${env:}"]}),
        ] {
            rejected("stdio", fields);
        }
    }

    #[test]
    fn never_expand_into_argv_or_shell_and_leave_oauth_to_native_login() {
        rejected("oauth", json!({}));
        for fields in [
            json!({"command":"test | other"}),
            json!({"command":"${secret:paper}"}),
            json!({"command":"test","args":["--auth","literal"]}),
            json!({"command":"test","args":["--arg=${secret:paper}"]}),
            json!({"command":"test","cwd":"${secret:paper}"}),
            json!({"command":"test","env":{"A-B":"${secret:paper}"}}),
            json!({"command":"test","env":{"TOKEN":"literal"}}),
        ] {
            rejected("stdio", fields);
        }
    }
}
