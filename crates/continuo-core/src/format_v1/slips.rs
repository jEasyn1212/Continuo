//! What an old commit may have wrong and still be passed over, once the newest version is right
//! and the person agrees. This is a whitelist: whatever does not go through [`Slips::past`]
//! stops the history it is in, and so does every check that is added later. A connection and a
//! layout are never on it: they are where credentials and the paths of one machine may be, and
//! nobody can tell without reading them. The files that are on it hold neither, and their text
//! is scanned for both like any other before it comes to this.
use super::{id, Result};
use crate::v2::contract::redact;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Fault {
    /// `sets/<id>.toml`: how it is written, or an entry it names is not there.
    Set,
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
    /// Go on without `result` where `fault` is all that is wrong with `path`.
    pub fn past<T>(&mut self, path: &str, fault: Fault, result: Result<T>) -> Result<Option<T>> {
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
