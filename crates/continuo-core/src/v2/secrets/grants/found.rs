//! What is left of a released value in an agent's file, whoever changed the file since. The
//! values are known from this machine's own copy of what it wrote; none of them leaves here.
use super::{
    keep::{connection, times, values, Released},
    *,
};
use crate::v2::{adapter::planner::retire::removal, contract::Ownership};
use zeroize::Zeroizing;

/// What stands where a secret was released.
pub(crate) enum Found {
    /// No released value is in the file, that is certain.
    Nothing,
    /// The connection as it was written, for these landings.
    Standing(Vec<String>),
    Unsure(Unsure),
}

/// Somebody changed the connection, or the file cannot be read as it is: a value may be there.
pub(crate) struct Unsure {
    path: PathBuf,
    server: String,
    how: How,
    /// The lines that hold one, counted from 1. Empty: nobody can tell.
    lines: Vec<usize>,
    /// What keeps the file from being read, for the person to mend.
    error: Option<crate::Error>,
    /// The file with names where the values were, when each of them is accounted for, and the
    /// digest of the connection as the library has it.
    named: Option<(NodeState, String)>,
}

/// Why the connection is not the one this machine wrote.
#[derive(Clone, Copy, PartialEq)]
enum How {
    Edited,
    /// The person took it out of Continuo's hands.
    Unmanaged,
    /// The landing that had it left, and it stayed.
    Left,
}

impl Unsure {
    pub fn lines(&self) -> &[usize] {
        &self.lines
    }

    pub fn named(&self) -> Option<(&NodeState, &str)> {
        self.named
            .as_ref()
            .map(|(node, name)| (node, name.as_str()))
    }

    /// Where it is, what is known about it and what to do.
    pub fn words(&self) -> String {
        let place = format!("连接「{}」写在 {}", self.server, self.path.display());
        let there = match self.lines.is_empty() {
            true => "可能还有放行过的密钥".to_owned(),
            false => format!("第 {} 行还有放行过的密钥", numbers(&self.lines)),
        };
        if let Some(e) = &self.error {
            return format!("{place}，里面{there}。{}", e.message);
        }
        let (how, back) = match self.how {
            How::Edited => ("被手工改过", "把这一条改回原样，或者"),
            How::Unmanaged => ("已经不归 Continuo 管", ""),
            How::Left => ("已经没有落点用它，但还留在文件里", ""),
        };
        let what = match self.lines.is_empty() {
            true => "整条删掉",
            false => "删掉这几行里的密钥",
        };
        let first = match self.named.is_some() {
            true => "可以收回放行（命令行是 secret.revoke），只去掉密钥，别的内容都留着；也可以",
            false => "",
        };
        format!("{place}，{how}，{there}。{first}打开这个文件，{back}{what}")
    }

    /// Nothing is written over the edit. What `local.reclaim` offers leaves the secret there.
    pub fn refuses(&self, mut details: Value) -> crate::Error {
        details["entry"] = json!(self.server);
        details["lines"] = json!(self.lines);
        details["next"] = json!(self.named.is_some().then_some("secret.revoke"));
        Code::ExternalChange.err(self.words()).details(details)
    }

    pub fn error(&self) -> crate::Error {
        let mut details = json!({
            "reason": "native_changed",
            "path": self.path,
            "entry": self.server,
            "lines": self.lines,
        });
        if let Some(more) = self.error.as_ref().and_then(|e| e.details.as_ref()) {
            for (key, value) in more.as_object().into_iter().flatten() {
                details[key] = value.clone();
            }
        }
        Code::Blocked.err(self.words()).details(details)
    }
}

pub(super) fn numbers(lines: &[usize]) -> String {
    let all: Vec<String> = lines.iter().map(usize::to_string).collect();
    all.join("、")
}

/// The line of each place `value` stands in, counted from 1.
pub(super) fn lines_of(text: &str, value: &str) -> BTreeSet<usize> {
    let hits = text.match_indices(value);
    hits.map(|(at, _)| text[..at].matches('\n').count() + 1)
        .collect()
}

/// The name of an environment variable stands there, which is no secret.
fn variable(value: &str) -> bool {
    let name = value.strip_prefix("${").and_then(|v| v.strip_suffix('}'));
    name.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

fn renamed(node: &mut Value, value: &str, name: &str) {
    match node {
        Value::String(text) if text.contains(value) => *text = text.replace(value, name),
        Value::Array(items) => items.iter_mut().for_each(|v| renamed(v, value, name)),
        Value::Object(map) => map.values_mut().for_each(|v| renamed(v, value, name)),
        _ => {}
    }
}

/// Whether the connection of `op` has a secret itself in `node`, not just names of variables.
pub(super) fn holds(op: &FileOp, node: Option<&NodeState>) -> bool {
    let FileOp::StructKey {
        format,
        pointer,
        value: Some(named),
        ..
    } = op
    else {
        return false;
    };
    let Some(NodeState::File { content, .. }) = node else {
        return false;
    };
    let text = std::str::from_utf8(content).unwrap_or_default();
    let raw = transforms::structured::extract(*format, text, pointer);
    let Some(raw) = raw.ok().flatten().map(private::Json) else {
        return false;
    };
    let mut all = private::Pairs(Vec::new());
    values(named, &raw.0, &mut all.0);
    all.0.iter().any(|(_, value)| !variable(value))
}

/// The stored copies that say which values may be in a file: (receipt, file).
#[derive(Default)]
pub(crate) struct Copies {
    /// Read now. Without one, a value that is still there would count as gone.
    pub now: BTreeSet<(String, PathBuf)>,
    /// Read once no landing has the connection any more.
    pub later: BTreeSet<(String, PathBuf)>,
}

/// A file this machine wrote with a value in it.
struct Was {
    receipt: String,
    file: private::Json,
    member: private::Json,
}

impl Released<'_> {
    /// What of `f`, a connection on record in `path`, is in the file now. A file that cannot be
    /// read, or that says something else than what was written, is never taken for one without
    /// a value unless the value is known and not in there.
    pub fn found(&self, path: &Path, f: &Fragment, node: &Result<Option<NodeState>>) -> Found {
        let Some(server) = connection(f).filter(|_| self.has(f)) else {
            return Found::Nothing;
        };
        let op = self.op(path, f);
        let unsure = Unsure {
            path: path.to_owned(),
            server,
            how: match (&op, &f.sha256) {
                (None, _) => How::Left,
                (_, None) => How::Unmanaged,
                _ => How::Edited,
            },
            lines: Vec::new(),
            error: None,
            named: None,
        };
        let node = match node {
            Ok(None) => return Found::Nothing,
            Ok(Some(node)) => node,
            Err(_) => return Found::Unsure(unsure),
        };
        let Some(op) = op else {
            let Some((op, _)) = self.remembered(path, f) else {
                return Found::Unsure(unsure);
            };
            let mut found = self.look(&op, f, node, unsure);
            if let Found::Unsure(unsure) = &mut found {
                // There is no release left to take back.
                unsure.named = None;
            }
            return found;
        };
        match self.standing_as(&op, f, Some(node)) {
            // Nobody but the person writes what they took out of Continuo's hands.
            Ok(readers) if !readers.is_empty() && f.sha256.is_some() => Found::Standing(readers),
            _ => self.look(&op.op, f, node, unsure),
        }
    }

    /// What is known about the first of the places `wanted` that somebody changed and that a
    /// value may still be in.
    pub fn unsure(
        &self,
        owned: &Ownership,
        read: &dyn Fn(&Path) -> Result<Option<NodeState>>,
        wanted: impl Fn(&Path, &Fragment) -> bool,
    ) -> Option<Unsure> {
        let places = self.places(owned).into_iter();
        let mut places = places.filter(|(path, f)| wanted(path, f));
        places.find_map(|(path, f)| match self.found(&path, &f, &read(&path)) {
            Found::Unsure(unsure) => Some(unsure),
            _ => None,
        })
    }

    /// `e` refuses to write over what somebody edited. Where a value may still be in there it
    /// says which connection it is and what to do.
    pub fn edited(
        &self,
        owned: &Ownership,
        read: &dyn Fn(&Path) -> Result<Option<NodeState>>,
        e: crate::Error,
    ) -> crate::Error {
        let Some(details) = e.details.clone().filter(|_| Code::ExternalChange.is(&e)) else {
            return e;
        };
        let here = |path: &Path, f: &Fragment| {
            details["path"] == json!(path) && details["locator"] == json!(f.locator)
        };
        match self.unsure(owned, read, here) {
            Some(unsure) => unsure.refuses(details),
            None => e,
        }
    }

    /// The copies [`Self::found`] reads for the places of `owned`.
    pub fn copies(&self, owned: &Ownership) -> Copies {
        let mut out = Copies::default();
        for (path, f) in self.places(owned) {
            let approved = self.op(&path, &f).map(|p| p.op);
            let remembered = self.remembered(&path, &f);
            if let Some((_, receipt)) = &remembered {
                let list = match approved {
                    Some(_) => &mut out.later,
                    None => &mut out.now,
                };
                list.insert((receipt.clone(), path.clone()));
            }
            let Some(op) = approved.or(remembered.map(|(op, _)| op)) else {
                continue;
            };
            out.now
                .extend(self.wrote(&op, &f).map(|was| (was.receipt, path)));
        }
        out
    }

    /// The connection of a landing that has none any more, from the last copy with names in it,
    /// and the receipt of that one.
    fn remembered(&self, path: &Path, f: &Fragment) -> Option<(FileOp, String)> {
        let mut op = removal(path, f.locator.as_deref(), &self.fields())?;
        let handles = |_: &str, member: &Value| !mcp_codec::find_secret_handles(member).is_empty();
        let named = self.copy(&op, f, &handles)?;
        if let FileOp::StructKey { value, .. } = &mut op {
            *value = Some(named.member.0.clone());
        }
        Some((op, named.receipt))
    }

    /// The last copy with something else than the names of `op` in the connection.
    fn wrote(&self, op: &FileOp, f: &Fragment) -> Option<Was> {
        let FileOp::StructKey {
            value: Some(named), ..
        } = op
        else {
            return None;
        };
        let symbolic = transforms::structured::canonical_digest(named).ok()?;
        self.copy(op, f, &|sha256, _| sha256 != symbolic)
    }

    fn look(&self, op: &FileOp, f: &Fragment, node: &NodeState, mut unsure: Unsure) -> Found {
        let (
            FileOp::StructKey {
                format,
                value: Some(named),
                ..
            },
            NodeState::File { content, mode },
        ) = (op, node)
        else {
            return Found::Unsure(unsure);
        };
        let Ok(text) = String::from_utf8(content.clone()).map(Zeroizing::new) else {
            return Found::Unsure(unsure);
        };
        let parse = |text: &str| transforms::structured::parse_document(*format, Some(text));
        let now = parse(&text).ok().map(private::Json);
        unsure.error = transforms::unambiguous(op, Some(node)).err();
        let Ok(symbolic) = transforms::structured::canonical_digest(named) else {
            return Found::Unsure(unsure);
        };
        let Some(was) = self.wrote(op, f) else {
            // No copy with a value is known. Only the name says for certain that there is none,
            // and that the connection is gone.
            return match transforms::fragment_sha256(op, Some(node)) {
                Ok(here) if here.is_none() || here == Some(symbolic) => Found::Nothing,
                _ => Found::Unsure(unsure),
            };
        };
        let mut all = private::Pairs(Vec::new());
        values(named, &was.member.0, &mut all.0);
        (all.0).retain(|(_, value)| !value.is_empty() && !variable(value));
        let mut lines = BTreeSet::new();
        // Each value stands where the connection had it, and no value is part of another.
        let mut exact = all.0.iter().all(|(name, value)| {
            let mut others = all
                .0
                .iter()
                .filter(|other| *other != &(name.clone(), value.clone()));
            others.all(|(_, other)| !other.contains(value.as_str()))
        });
        let mut there = false;
        for (name, value) in &all.0 {
            let had = times(&was.member.0, value);
            let others = times(&was.file.0, value).saturating_sub(had);
            let text_has = text.matches(value.as_str()).count();
            let read = now.as_ref().map(|now| times(&now.0, value));
            // What other settings had before is theirs; a copy nobody reads never counts as that.
            let left = match read {
                Some(read) => read.saturating_sub(others) + text_has.saturating_sub(read),
                None => text_has,
            };
            if left == 0 {
                continue;
            }
            there = true;
            lines.extend(lines_of(&text, value));
            exact &= !name.is_empty() && others == 0 && read == Some(text_has) && text_has <= had;
        }
        let Some(now) = now.filter(|_| there) else {
            return match there || unsure.error.is_some() || parse(&text).is_err() {
                true => {
                    unsure.lines = lines.into_iter().collect();
                    Found::Unsure(unsure)
                }
                false => Found::Nothing,
            };
        };
        unsure.lines = lines.into_iter().collect();
        if exact && unsure.error.is_none() {
            let (mut after, mut expected) = (text.clone(), private::Json(now.0.clone()));
            for (name, value) in &all.0 {
                let name = format!("${{secret:{name}}}");
                *after = after.replace(value.as_str(), &name);
                renamed(&mut expected.0, value, &name);
            }
            if parse(&after).is_ok_and(|now| now == expected.0) {
                let node = NodeState::file_mode(after.as_bytes().to_vec(), *mode);
                unsure.named = Some((node, symbolic));
            }
        }
        Found::Unsure(unsure)
    }

    /// The newest copy of the file as this machine wrote it whose connection is `wanted`, by
    /// its digest and what it says.
    fn copy(
        &self,
        op: &FileOp,
        f: &Fragment,
        wanted: &dyn Fn(&str, &Value) -> bool,
    ) -> Option<Was> {
        let FileOp::StructKey {
            format,
            path,
            pointer,
            ..
        } = op
        else {
            return None;
        };
        let writer = Writer::new(self.paths);
        for receipt in self.receipts().iter().rev() {
            for entry in receipt.entries.iter().filter(|e| &e.path == path) {
                let mut fragments = entry.fragments.iter();
                let wrote = fragments.find(|g| g.locator == f.locator);
                let Some(wrote) = wrote.and_then(|g| g.sha256.as_ref()) else {
                    continue;
                };
                let node = private::Node(writer.baseline(&receipt.id, path).ok().flatten());
                // A copy made after somebody changed the connection is not what was written.
                let here = transforms::fragment_sha256(op, node.0.as_ref());
                if !here.is_ok_and(|here| here.as_ref() == Some(wrote)) {
                    continue;
                }
                let Some(NodeState::File { content, .. }) = &node.0 else {
                    continue;
                };
                let text = std::str::from_utf8(content).ok()?;
                let member = transforms::structured::extract(*format, text, pointer).ok()??;
                let member = private::Json(member);
                if wanted(wrote, &member.0) {
                    let file = transforms::structured::parse_document(*format, Some(text)).ok()?;
                    let file = private::Json(file);
                    let receipt = receipt.id.clone();
                    return Some(Was {
                        receipt,
                        file,
                        member,
                    });
                }
            }
        }
        None
    }
}
