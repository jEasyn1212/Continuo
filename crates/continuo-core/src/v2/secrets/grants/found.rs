//! What is left of a released value in an agent's file, whoever changed the file since. One rule
//! for all of it: every place the value stands in is found ([`spots`]), and any of them counts
//! unless a setting of the person's had the value there before it was released, or another
//! release put it there. Only when there is no place at all is the value gone.
use super::{
    keep::{connection, Released},
    known::{member, tokens, Known, Token},
    spots::{replaced, spots, Spot},
    *,
};
use crate::v2::{
    adapter::planner::retire::away,
    contract::{Ownership, StructFormat},
};
use zeroize::Zeroizing;

/// What stands where a secret was released.
pub(crate) enum Found {
    /// No released value is in the file, but where it is none of this release's business.
    Nothing(Apart),
    /// The connection as it was written, for these landings.
    Standing(Vec<String>),
    Unsure(Unsure),
}

/// The lines a value stands in that a release does not answer for.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Apart {
    /// The person's own: a setting that had it before.
    pub own: BTreeSet<usize>,
    /// Another connection it was released for.
    pub used: BTreeMap<String, BTreeSet<usize>>,
}

impl Apart {
    /// What a person is told about them; empty when the value stands nowhere else.
    pub fn words(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.own.is_empty() {
            out.push(format!(
                "第 {} 行还有同样的内容，放行以前就在那里，是你自己的，不动",
                numbers(&self.own)
            ));
        }
        out.extend(self.used.iter().map(|(server, lines)| {
            format!(
                "第 {} 行还有同样的内容，是连接「{server}」放行的，要单独收回",
                numbers(lines)
            )
        }));
        out
    }
}

/// What of the released values a file still has.
pub(super) struct Rest {
    /// The lines that keep the value in the file. None: it is gone.
    pub lines: Vec<usize>,
    /// Another connection that was released with the value; taking it back clears these lines.
    pub first: Option<String>,
    pub apart: Apart,
}

/// Somebody changed the connection, or the file cannot be read as it is: a value may be there.
pub(crate) struct Unsure {
    path: PathBuf,
    server: String,
    readers: Vec<String>,
    how: How,
    /// The lines that hold one, counted from 1. Empty: nobody can tell.
    lines: Vec<usize>,
    /// Nothing on this machine says what the value was.
    unknown: bool,
    /// It stands outside the connection, and nothing on this machine says whether it was there
    /// before the release.
    guessed: bool,
    /// What keeps the file from being read, for the person to mend.
    error: Option<crate::Error>,
    /// The file with names where the values were, when each of them is accounted for, and the
    /// digest of the connection as the library has it.
    named: Option<(NodeState, String)>,
    apart: Apart,
}

/// Why the connection is not the one this machine wrote.
#[derive(Clone, Copy, PartialEq)]
enum How {
    Edited,
    /// The person took it out of Continuo's hands.
    Unmanaged,
    /// The landing that had it left, and it stayed.
    Left,
    /// The file cannot be read now.
    Unread,
}

impl Unsure {
    pub fn lines(&self) -> &[usize] {
        &self.lines
    }

    pub fn apart(&self) -> &Apart {
        &self.apart
    }

    pub fn named(&self) -> Option<(&NodeState, &str)> {
        self.named
            .as_ref()
            .map(|(node, name)| (node, name.as_str()))
    }

    /// Only the person can say that the value is gone: what they are asked then.
    pub fn asks(&self) -> Option<String> {
        self.unknown.then(|| {
            format!(
                "本机查不了 {} 里还有没有密钥：写进去的那份副本不在了，知识库里的也解不开。请自己打开这个文件，确认已经删干净。确认以后只取消放行记录，不改文件",
                self.path.display()
            )
        })
    }

    /// Where it is, what is known about it and what to do.
    pub fn words(&self) -> String {
        let place = format!("连接「{}」写在 {}", self.server, self.path.display());
        let there = match self.lines.is_empty() {
            true => "可能还有放行过的密钥".to_owned(),
            false => format!(
                "第 {} 行还有放行过的密钥",
                numbers(&self.lines.iter().copied().collect())
            ),
        };
        if let Some(e) = &self.error {
            return format!("{place}，里面{there}。{}", e.message);
        }
        let (how, back) = match self.how {
            How::Edited => ("被手工改过", "把这一条改回原样，或者"),
            How::Unmanaged => ("已经不归 Continuo 管", ""),
            How::Left => ("已经没有落点用它，但还留在文件里", ""),
            How::Unread => {
                return format!("{place}，现在读不到这个文件，里面{there}。等能读到了再试一次");
            }
        };
        if self.unknown {
            let how = match self.how {
                How::Left => "已经没有落点用它",
                _ => how,
            };
            return format!(
                "{place}，{how}，里面{there}，本机查不了：写进去的那份副本不在了，知识库里的也解不开。打开这个文件，确认密钥已经删干净，再收回放行（命令行是 secret.revoke，target 填 {}，entry 填 {}）：只取消记录，不改文件",
                self.readers.first().map_or("", String::as_str),
                self.server
            );
        }
        let what = match self.lines.is_empty() {
            true => "整条删掉",
            false => "删掉这几行里的密钥",
        };
        let first = match self.named.is_some() {
            true => "可以收回放行（命令行是 secret.revoke），只去掉密钥，别的内容都留着；也可以",
            false => "",
        };
        let perhaps = match self.guessed {
            true => "（放行时留的副本不在了，分不清是不是你原来就有的）",
            false => "",
        };
        format!("{place}，{how}，{there}{perhaps}。{first}打开这个文件，{back}{what}")
    }

    /// Nothing is written over the edit. What `local.reclaim` offers leaves the secret there.
    pub fn refuses(&self, mut details: Value) -> crate::Error {
        details["entry"] = json!(self.server);
        details["lines"] = json!(self.lines);
        let revoke = self.named.is_some() || self.unknown;
        details["next"] = json!(revoke.then_some("secret.revoke"));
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

pub(super) fn numbers(lines: &BTreeSet<usize>) -> String {
    let all: Vec<String> = lines.iter().map(usize::to_string).collect();
    all.join("、")
}

/// The name of an environment variable stands there, which is no secret.
pub(super) fn variable(value: &str) -> bool {
    let name = value.strip_prefix("${").and_then(|v| v.strip_suffix('}'));
    let name = name.map(|n| n.strip_prefix("env:").unwrap_or(n));
    name.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Whether the connection of `op` has a secret itself in `node`, not just names of variables.
pub(super) fn holds(op: &FileOp, node: Option<&NodeState>) -> bool {
    !written(op, node).0.is_empty()
}

/// The values the connection of `op` has in `node`, each with its name.
fn written(op: &FileOp, node: Option<&NodeState>) -> private::Pairs {
    let FileOp::StructKey {
        format,
        pointer,
        value: Some(named),
        ..
    } = op
    else {
        return private::Pairs(Vec::new());
    };
    match member(*format, pointer, node) {
        Some((raw, _)) => tokens(named, &raw.0),
        None => private::Pairs(Vec::new()),
    }
}

fn text(node: Option<&NodeState>) -> Option<Zeroizing<String>> {
    let Some(NodeState::File { content, .. }) = node else {
        return None;
    };
    String::from_utf8(content.clone()).ok().map(Zeroizing::new)
}

/// Where values stand in one text.
#[derive(Default)]
struct Seen {
    /// Which value, and where: what a release answers for.
    rest: Vec<(usize, Spot)>,
    apart: Apart,
}

impl Seen {
    /// The lines of what is not part of the member at `pointer`, or of all of it.
    fn lines(&self, pointer: &str) -> BTreeSet<usize> {
        let of = |all: &mut dyn Iterator<Item = &(usize, Spot)>| all.map(|(_, s)| s.line).collect();
        let others: BTreeSet<usize> =
            of(&mut self.rest.iter().filter(|(_, spot)| !spot.within(pointer)));
        match others.is_empty() {
            true => of(&mut self.rest.iter()),
            false => others,
        }
    }
}

impl Released<'_> {
    /// What of `f`, a connection on record in `path`, is in the file now.
    pub fn found(&self, path: &Path, f: &Fragment, node: &Result<Option<NodeState>>) -> Found {
        let Some(server) = connection(f).filter(|_| self.has(f)) else {
            return Found::Nothing(Apart::default());
        };
        let op = self.op(path, f);
        let mut unsure = Unsure {
            path: path.to_owned(),
            server,
            readers: f.readers.clone(),
            how: match (&op, &f.sha256) {
                (None, _) => How::Left,
                (_, None) => How::Unmanaged,
                _ => How::Edited,
            },
            lines: Vec::new(),
            unknown: false,
            guessed: false,
            error: None,
            named: None,
            apart: Apart::default(),
        };
        let node = match node {
            Ok(Some(node)) => node,
            Ok(None) if away(&Ownership::new(), path).is_none() => {
                return Found::Nothing(Apart::default())
            }
            // Of a directory that is not there nobody can say what is in it.
            _ => {
                unsure.how = How::Unread;
                return Found::Unsure(unsure);
            }
        };
        if let Some(op) = op.as_ref().filter(|_| f.sha256.is_some()) {
            // Nobody but the person writes what they took out of Continuo's hands.
            if let Ok(readers) = self.standing_as(op, f, Some(node)) {
                if !readers.is_empty() {
                    return Found::Standing(readers);
                }
            }
        }
        self.look(op.as_ref().map(|op| &op.op), path, f, node, unsure)
    }

    /// The secrets `f` was released for, as far as anybody can say.
    pub fn secrets(&self, path: &Path, f: &Fragment) -> BTreeSet<String> {
        let known = self.known(path, f);
        let names = known.tokens.iter().map(|t| t.name.clone());
        let mut all: BTreeSet<String> = names.filter(|name| !name.is_empty()).collect();
        all.extend(self.uses(f));
        all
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

    fn look(
        &self,
        op: Option<&FileOp>,
        path: &Path,
        f: &Fragment,
        node: &NodeState,
        mut unsure: Unsure,
    ) -> Found {
        let (Some((format, at)), Some(text)) = (self.shape(path, f), text(Some(node))) else {
            return Found::Unsure(unsure);
        };
        let known = self.known(path, f);
        let seen = self.seen((path, &at), format, &text, &known.tokens);
        if seen.rest.is_empty() && known.sure {
            return Found::Nothing(seen.apart);
        }
        let shape = FileOp::StructKey {
            path: path.to_owned(),
            format,
            pointer: at.clone(),
            value: None,
        };
        unsure.error = transforms::unambiguous(&shape, Some(node)).err();
        unsure.unknown = seen.rest.is_empty();
        let guessed = |(n, spot): &(usize, Spot)| known.tokens[*n].guessed && !spot.within(&at);
        unsure.guessed = seen.rest.iter().any(guessed);
        let lines: BTreeSet<usize> = seen.rest.iter().map(|(_, spot)| spot.line).collect();
        unsure.lines = lines.into_iter().collect();
        // Without a landing there is no release left to take back.
        let known_ones = known.sure && !unsure.guessed;
        if let (Some(op), None, true) = (op, &unsure.error, known_ones) {
            unsure.named = names(op, format, node, &text, &known, seen.rest);
        }
        unsure.apart = seen.apart;
        Found::Unsure(unsure)
    }

    /// What of the values of `f` is in its file once that is `after`; `now` is what a person
    /// sees there, and gives the lines. `more` are connections whose values count as well, each
    /// with the file it is in.
    pub(super) fn rest(
        &self,
        path: &Path,
        f: &Fragment,
        now: Option<&NodeState>,
        after: Option<&NodeState>,
        more: &[(&FileOp, Option<&NodeState>)],
    ) -> Rest {
        let (mut lines, mut apart) = (Vec::new(), Apart::default());
        if let (Some((format, at)), Some(after)) = (self.shape(path, f), text(after)) {
            let known = self.known(path, f);
            let mut all: Vec<Token> = Vec::new();
            for (op, node) in more {
                for (name, value) in &written(op, *node).0 {
                    let mut old = known.tokens.iter().chain(&all);
                    if !old.any(|t| *t.text == *value) {
                        all.push(Token::bare(name, value));
                    }
                }
            }
            let look = |text: &str| {
                let mut seen = self.seen((path, &at), format, text, &known.tokens);
                let more = self.seen((path, &at), format, text, &all);
                seen.rest.extend(more.rest);
                seen.apart.own.extend(more.apart.own);
                seen.apart.used.extend(more.apart.used);
                seen
            };
            let left = look(&after);
            if !left.rest.is_empty() {
                let now = text(now)
                    .map(|now| look(&now).lines(&at))
                    .unwrap_or_default();
                let now = Some(now).filter(|now| !now.is_empty());
                let now = now.unwrap_or_else(|| left.lines(&at));
                lines = now.into_iter().collect();
            }
            apart = left.apart;
        }
        let first = self.first(path, f, now, &lines);
        Rest {
            lines,
            first,
            apart,
        }
    }

    /// The connection beside `f` whose release answers for all of `lines` and can be taken back:
    /// somebody changed it, so nobody can say whose value it is while `f` has the same.
    fn first(
        &self,
        path: &Path,
        f: &Fragment,
        now: Option<&NodeState>,
        lines: &[usize],
    ) -> Option<String> {
        let now = Ok(Some(now.filter(|_| !lines.is_empty())?.clone()));
        let others = self.here().iter();
        let mut others = others.filter(|(p, g)| p == path && g.locator != f.locator);
        others.find_map(|(_, g)| match self.found(path, g, &now) {
            Found::Unsure(it) if it.named.is_some() => {
                (lines.iter().all(|line| it.lines.contains(line))).then_some(it.server)
            }
            _ => None,
        })
    }

    /// Where `tokens`, the values of the connection at `here`, stand in `text`.
    fn seen(
        &self,
        here: (&Path, &str),
        format: StructFormat,
        text: &str,
        tokens: &[Token],
    ) -> Seen {
        let mut out = Seen::default();
        for (n, token) in tokens.iter().enumerate() {
            for spot in spots(format, text, &token.text) {
                if !spot.keys.is_empty() && spot.keys.is_subset(&token.own) {
                    out.apart.own.insert(spot.line);
                } else if let Some(server) = self.used(here, &spot, &token.text) {
                    out.apart.used.entry(server).or_default().insert(spot.line);
                } else {
                    out.rest.push((n, spot));
                }
            }
        }
        out
    }

    /// The other connection `value` was released for that has it at `spot`: that one is looked
    /// at for itself.
    fn used(&self, (path, at): (&Path, &str), spot: &Spot, value: &str) -> Option<String> {
        let others = self.here().iter().filter(|(p, _)| p == path);
        others
            .filter(|(_, g)| {
                let member = g.locator.as_deref().filter(|member| *member != at);
                member.is_some_and(|member| spot.within(member))
            })
            .find(|(_, g)| {
                let known = self.known(path, g);
                !known.sure || known.tokens.iter().any(|t| *t.text == value)
            })
            .and_then(|(_, g)| connection(g))
    }
}

/// The file with the name of each value where `rest` has it, and the digest of the connection
/// as `op` has it. `None` when somebody may take something else for the value, or it stands where
/// nobody reads it.
fn names(
    op: &FileOp,
    format: StructFormat,
    node: &NodeState,
    text: &str,
    known: &Known,
    mut rest: Vec<(usize, Spot)>,
) -> Option<(NodeState, String)> {
    let FileOp::StructKey {
        value: Some(value), ..
    } = op
    else {
        return None;
    };
    rest.sort_by_key(|(_, spot)| spot.range.start);
    let apart = |two: &[(usize, Spot)]| two[0].1.range.end <= two[1].1.range.start;
    let read = |spot: &Spot| !spot.keys.is_empty() && spot.keys.iter().all(|key| !key.name);
    let once = |(n, token): (usize, &Token)| {
        let here = rest.iter().filter(|(of, _)| *of == n).count();
        here == 0 || here <= token.times && !token.name.is_empty()
    };
    if !rest.windows(2).all(apart)
        || !rest.iter().all(|(_, spot)| read(spot))
        || !known.tokens.iter().enumerate().all(once)
    {
        return None;
    }
    let ranges: Vec<_> = rest.iter().map(|(_, spot)| spot.range.clone()).collect();
    let name = |n: usize| format!("${{secret:{}}}", known.tokens[rest[n].0].name);
    let after = replaced(text, &ranges, name);
    // Read again it says what it said, with names where the values were.
    let mark = |n: usize| format!("continuoname{n}z");
    let parse = |text: &str| {
        let doc = transforms::structured::parse_document(format, Some(text)).ok();
        doc.map(private::Json)
    };
    let mut wanted = parse(&replaced(text, &ranges, mark))?;
    for n in 0..ranges.len() {
        renamed(&mut wanted.0, &mark(n), &name(n));
    }
    if parse(&after)?.0 != wanted.0 {
        return None;
    }
    let mode = node.mode()?;
    let node = NodeState::file_mode(after.as_bytes().to_vec(), mode);
    let symbolic = transforms::structured::canonical_digest(value).ok()?;
    Some((node, symbolic))
}

fn renamed(node: &mut Value, value: &str, name: &str) {
    match node {
        Value::String(text) if text.contains(value) => *text = text.replace(value, name),
        Value::Array(items) => items.iter_mut().for_each(|v| renamed(v, value, name)),
        Value::Object(map) => map.values_mut().for_each(|v| renamed(v, value, name)),
        _ => {}
    }
}
