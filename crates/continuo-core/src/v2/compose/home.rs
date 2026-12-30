//! Portable home references in stdio connections. A command or option may
//! contain more than one path. Keep quoting, spaces and separators verbatim.
use crate::{
    v2::{contract::Code, git::scan},
    Result,
};
use serde_json::Value;
use std::path::Path;

pub(crate) const FIELDS: [&str; 4] = ["command", "args", "env", "cwd"];
const HOME: &str = "${home}";

/// A path can bypass review only when it occupies the entire value. Reject
/// ambiguous shell tokens, option assignments, quotes and list separators.
/// Folding embedded paths is still possible after explicit plaintext review.
pub(crate) fn single_path(text: &str, home: &Path) -> bool {
    Path::new(text).starts_with(home)
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-".contains(c))
        && !text.split('/').any(|part| part == "..")
}

fn visit(key: &str, value: &mut Value, mut f: impl FnMut(&str, &mut String)) {
    match (key, value) {
        ("cwd", Value::String(s)) => f("工作目录 cwd", s),
        ("command", Value::String(s)) => f("启动命令", s),
        ("args", Value::Array(args)) => {
            for (i, arg) in args.iter_mut().enumerate() {
                if let Value::String(s) = arg {
                    f(&format!("第 {} 个参数", i + 1), s);
                }
            }
        }
        ("env", Value::Object(env)) => {
            for (name, value) in env {
                if let Value::String(s) = value {
                    f(&format!("环境变量 {name}"), s);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn expand(key: &str, value: &mut Value, home: &Path) {
    visit(key, value, |_, s| {
        if s.contains(HOME) {
            *s = s.replace(HOME, &home.to_string_lossy());
        }
    });
}

// Keep the batch importer's stricter exclusions in addition to the Git scan.
pub(crate) fn local_marker(text: &str) -> bool {
    [
        "/Users/",
        "/home/",
        "/private/",
        "/tmp/",
        "file://",
        ":\\Users\\",
    ]
    .iter()
    .any(|p| text.contains(p))
}

fn portable(text: &str, home: &Path) -> Option<String> {
    let root = home.to_str()?;
    if root.is_empty() || (text.contains(root) && text.split('/').any(|part| part == "..")) {
        return None;
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some((prefix, tail)) = rest.split_once(root) {
        // Neither a similarly named sibling nor a nested copy of the home
        // prefix is a path relative to this user's home.
        let delimiter = |c: char| c.is_whitespace() || "=:'\",;".contains(c);
        if !prefix.is_empty() && !prefix.ends_with(delimiter)
            || !tail.is_empty() && !tail.starts_with('/') && !tail.starts_with(delimiter)
            || tail
                .split(delimiter)
                .next()?
                .split('/')
                .any(|part| part == "..")
        {
            return None;
        }
        out.push_str(prefix);
        out.push_str(HOME);
        rest = tail;
    }
    out.push_str(rest);
    (!local_marker(&out) && !scan::absolute_path(&out)).then_some(out)
}

fn blocked(id: &str, field: &str) -> String {
    format!(
        "连接「{id}」的{field}含有不能同步的本机路径。请改用本人主目录下的路径，或跳过这条连接。"
    )
}

fn notice(field: &str) -> String {
    format!("{field}按明文入库时，本机主目录会写成 {HOME}，恢复时会换成那台电脑的主目录。")
}

pub(crate) fn fold(id: &str, key: &str, value: &mut Value, home: &Path) -> Result<Vec<String>> {
    let mut notices = Vec::new();
    let mut error = None;
    visit(key, value, |field, text| match portable(text, home) {
        None => error = Some(Code::Blocked.err(blocked(id, field))),
        Some(stored) if stored != *text => {
            notices.push(notice(field));
            *text = stored;
        }
        _ => {}
    });
    error.map_or(Ok(notices), Err)
}
