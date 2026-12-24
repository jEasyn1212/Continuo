//! What an old commit may have wrong and still be passed over, once the newest version is right
//! and the person agrees. This is a whitelist: whatever does not go through [`Slips::past`]
//! stops the history it is in, and so does every check that is added later.
use super::{assets, id, Result, Tree};
use crate::v2::contract::redact;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fault {
    /// `sets/<id>.toml`: how it is written, or an entry it names is not there.
    Set,
    /// `layouts/<id>.toml`, likewise.
    Layout,
    /// `mcp/<id>.toml`, likewise.
    Connection,
    /// `skills.d/<id>.toml` names a skill that is not there.
    Skill,
    /// `deleted/<kind>/<id>.toml`: how it is written.
    Marker,
    /// A deletion marker with another digest than what was deleted.
    Digest,
    /// An entry that went without a deletion marker.
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Slip {
    pub path: String,
    pub fault: Fault,
    /// For the person, in words of our own.
    pub why: String,
}

/// Collects them, or stops at the first one like at anything else.
pub(super) struct Slips<'a>(pub Option<&'a mut Vec<Slip>>);

impl Slips<'_> {
    /// Go on without `result` where `fault` is all that is wrong with `path`. A file that cannot
    /// be judged as a whole has to be free of what the rules for it look for.
    pub fn past<T>(
        &mut self,
        tree: &Tree,
        path: &str,
        fault: Fault,
        result: Result<T>,
    ) -> Result<Option<T>> {
        let e = match result {
            Ok(value) => return Ok(Some(value)),
            Err(e) => e,
        };
        let Some(found) = &mut self.0 else {
            return Err(e);
        };
        // Ciphertext and adapters are no matter of how a marker is written.
        let kept = ["deleted/secrets/", "deleted/adapters/"];
        if kept.iter().any(|dir| path.starts_with(dir)) {
            return Err(e);
        }
        if tree.paths.contains(path) && exposes(path, &tree.text(path)?) {
            return Err(e);
        }
        let reason = e.message.split_once(": ").map_or("", |(_, why)| why);
        // Only where it says so itself is a reason worded for the person, without anything the
        // file says.
        let told = e.details.is_some();
        found.push(Slip {
            path: path.to_owned(),
            fault,
            why: if told {
                reason.to_owned()
            } else {
                words(fault, reason)
            },
        });
        Ok(None)
    }
}

fn words(fault: Fault, reason: &str) -> String {
    let missing = [
        ("missing note ", "笔记"),
        ("missing skill ", "技能"),
        ("missing MCP ", "连接"),
        ("missing persona set ", "组合"),
        ("missing common set ", "组合"),
    ];
    for (start, kind) in missing {
        if let Some(name) = reason.strip_prefix(start) {
            return match id(name) && redact::suspect(name.as_bytes()).is_none() {
                true => format!("用到的{kind}「{name}」不在库里"),
                false => format!("用到的{kind}不在库里"),
            };
        }
    }
    match fault {
        Fault::Set => "同一篇笔记用了两种用法，或者少写了什么时候读它",
        Fault::Layout => "内容不合布局的写法",
        Fault::Connection => "内容不合连接的写法",
        Fault::Skill => "用到的技能不在库里",
        Fault::Marker => "写得不对，或者它说删掉的内容还在",
        Fault::Digest => "里的摘要和删掉的内容对不上",
        Fault::Removed => "被直接删掉了，没有留下删除标记",
    }
    .to_owned()
}

pub(crate) fn told(fault: Fault) -> String {
    words(fault, "")
}

const REFERENCE: char = '\u{1}';

/// Whether a file that is not understood may hold a credential, or in a layout the path of one
/// machine. It goes line by line and says yes rather too often.
fn exposes(path: &str, text: &str) -> bool {
    let layout = path.starts_with("layouts/");
    text.lines().any(|line| {
        let line = referenced(line);
        credential(&line)
            || credentials_in_url(&line, layout)
            || layout && (["\"/", "'/", "\\"].iter().any(|start| line.contains(start)))
    })
}

/// `line` with every whole reference to a secret as one character.
fn referenced(line: &str) -> String {
    let mut parts = line.split("${secret:");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        match part.split_once('}').filter(|(name, _)| id(name)) {
            Some((_, rest)) => {
                out.push(REFERENCE);
                out.push_str(rest);
            }
            None => {
                out.push_str("${secret:");
                out.push_str(part);
            }
        }
    }
    out
}

fn credential(line: &str) -> bool {
    let word = |text: &str| assets::sensitive(text) || text.to_ascii_uppercase().contains("PASSWD");
    let parts: Vec<&str> = line.split('=').collect();
    if parts.len() == 1 {
        // An entry of a list may be called that.
        return word(line) && !id(line.trim().trim_matches([',', '"', '\'', '[', ']']));
    }
    parts.windows(2).any(|pair| {
        let name = pair[0].rsplit([',', '{', '?', '&']).next();
        let value = pair[1].trim_start().trim_start_matches(['"', '\'']);
        let value = value.strip_prefix("Bearer ").unwrap_or(value);
        let mut rest = value.chars();
        let reference =
            rest.next() == Some(REFERENCE) && (rest.next()).is_none_or(|c| "\"'&#,} ".contains(c));
        name.is_some_and(word) && !reference
    })
}

fn credentials_in_url(line: &str, layout: bool) -> bool {
    let ends = |c: char| "/\"'".contains(c) || c.is_whitespace();
    if layout {
        // An address of a companion may do without a scheme: `git@host:path`.
        let mut users = line.split('@').collect::<Vec<_>>();
        users.pop();
        return (users.iter()).any(|user| user.rsplit(ends).next() != Some("git"));
    }
    line.split("://").skip(1).any(|rest| {
        let end = rest.find(|c: char| ends(c) || "?#".contains(c));
        rest[..end.unwrap_or(rest.len())].contains('@')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_may_hold_a_credential_is_noticed() {
        for line in [
            "API_TOKEN = \"quokka\"",
            "API_TOKEN \"quokka\"",
            "API_TOKEN: quokka",
            "API_TOKEN =",
            "\"x-api-key\" = 'quokka'",
            "env = { MODE = \"fast\", PASSWD = \"quokka\" }",
            "env.KITE_SECRET = \"\"\"",
            "Authorization = \"Bearer quokka\"",
            "Authorization = \"${secret:kite}quokka\"",
            "Authorization = \"${secret:Not An Id}\"",
            "# old KEY = quokka",
            "url = \"https://kite.invalid/?token=quokka\"",
            "url = \"https://quokka@kite.invalid/\"",
            "url = \"https://me:quokka@kite.invalid/",
        ] {
            assert!(exposes("mcp/kite.toml", line), "{line}");
            assert!(exposes("sets/kite.toml", line), "{line}");
        }
        for line in [
            "home = \"/opt/desk",
            "home = '/opt/desk'",
            "home = \"C:\\\\desk\"",
            "remote = \"https://quokka@kite.invalid/x.git\"",
            "remote = \"quokka@kite.invalid:x.git\"",
        ] {
            assert!(exposes("layouts/desk.toml", line), "{line}");
        }
    }

    #[test]
    fn an_ordinary_slip_is_only_that() {
        for line in [
            "",
            "transport = http",
            "description = \"needs a key",
            "Authorization = \"Bearer ${secret:kite}\"",
            "env = { KITE_TOKEN = \"${secret:kite}\", MODE = fast }",
            "url = \"https://kite.invalid/?token=${secret:kite}&page=2",
            "command = \"/usr/bin/env\"",
            "  \"auth-rules\",",
            "always = [\"auth-rules\" \"desk\"]",
        ] {
            assert!(!exposes("mcp/kite.toml", line), "{line}");
        }
        for line in [
            "home = \"~/desk",
            "remote = \"ssh://git@kite.invalid/x.git\"",
            "remote = \"git@kite.invalid:x.git",
        ] {
            assert!(!exposes("layouts/desk.toml", line), "{line}");
        }
    }
}
