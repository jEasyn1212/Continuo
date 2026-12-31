//! What is left of a released value in an agent's file, whoever changed the file since. One rule
//! for all of it: every place the value stands in is found ([`spots`]), and any of them counts
//! unless a setting of the person's had the value there before it was released, or another
//! release put it there. Only when there is no place at all is the value gone. Another value the
//! library has for the secret, or this device until it is published, counts the same: the person
//! was faster and wrote it by hand.
use super::{
    keep::{connection, Released},
    known::{handle, member, tokens, Known, Token},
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
                "第 {} 行还有同样的内容，允许使用密钥以前就在那里，是你自己的，不动",
                numbers(&self.own)
            ));
        }
        out.extend(self.used.iter().map(|(server, lines)| {
            format!(
                "第 {} 行还有同样的内容，是允许连接「{server}」用的，要单独收回",
                numbers(lines)
            )
        }));
        out
    }
}

/// What of the released values a file still has.
#[derive(Default)]
pub(super) struct Rest {
    /// The lines that keep the value in the file. None: it is gone.
    pub lines: Vec<usize>,
    /// Another connection that was released with the value; taking it back clears these lines.
    pub first: Option<String>,
    /// Those of the lines that have a longer value the value is a part of, by the connection
    /// that was released with it: that one goes first.
    pub longer: BTreeMap<String, BTreeSet<usize>>,
    /// Those of the lines that only have what a new value nobody published says as well
    /// ([`Token::vague`]).
    pub vague: BTreeSet<usize>,
    /// Those of the lines that may be the person's own ([`Token::back`]).
    pub back: BTreeSet<usize>,
    /// There is yet another value and nobody here can open it ([`Known::closed`]): it may be there.
    pub closed: bool,
    pub apart: Apart,
}

/// Somebody changed the connection, or the file cannot be read as it is: a value may be there.
pub(crate) struct Unsure {
    path: PathBuf,
    server: String,
    /// A landing it was released for.
    target: String,
    how: How,
    /// No landing takes the connection from this file any more.
    left: bool,
    /// The connection is as this machine wrote it last.
    whole: bool,
    /// It is on record, and not as this machine wrote it last.
    changed: bool,
    /// The lines that hold one, counted from 1. Empty: nobody can tell.
    lines: Vec<usize>,
    /// Those of the lines that have a value nobody released yet: the library has it since.
    ahead: BTreeSet<usize>,
    /// Those that have a new value this device did not publish yet.
    draft: BTreeSet<usize>,
    /// Those outside the connection: a release does not write there.
    beside: BTreeSet<usize>,
    /// The connection itself is not in the file any more.
    gone: bool,
    /// As [`Rest::longer`].
    longer: BTreeMap<String, BTreeSet<usize>>,
    /// As [`Rest::vague`], when nobody can tell which of them is the value.
    vague: BTreeSet<usize>,
    /// As [`Rest::back`].
    back: BTreeSet<usize>,
    /// Nothing on this machine says what the value was.
    unknown: bool,
    /// As [`Rest::closed`].
    closed: bool,
    /// The connection is as it was written but for its value.
    kept: bool,
    /// That, and it can be released as it stands.
    again: bool,
    /// It stands outside the connection, and nothing on this machine says whether it was there
    /// before the release.
    guessed: bool,
    /// What keeps the file from being read, for the person to mend.
    error: Option<crate::Error>,
    /// The file with names where the values were, when each of them is accounted for, and the
    /// digest to record for the connection then: as the library has it, or where nobody takes it
    /// here any more, as it stands. None: its record stays.
    named: Option<(NodeState, Option<String>)>,
    apart: Apart,
}

/// Why the connection is not the one this machine wrote.
#[derive(Clone, Copy, PartialEq)]
enum How {
    Edited,
    /// The person took it out of Continuo's hands.
    Unmanaged,
    /// The landing that had it here left, went to another directory or gave it up, and it stayed.
    Left,
    /// Its record is damaged, so we cannot say the landing has left.
    Paused,
    /// The file cannot be read now.
    Unread,
    /// Its directory is not there.
    Away,
}

impl Unsure {
    pub fn lines(&self) -> &[usize] {
        &self.lines
    }

    /// The lines a release of the connection writes over, and those it leaves as they are.
    pub fn split(&self) -> (Vec<usize>, Vec<usize>) {
        let all = self.lines.iter().copied();
        all.partition(|line| !self.beside.contains(line))
    }

    pub fn apart(&self) -> &Apart {
        &self.apart
    }

    pub fn named(&self) -> Option<(&NodeState, Option<&String>)> {
        self.named
            .as_ref()
            .map(|(node, name)| (node, name.as_ref()))
    }

    /// No landing takes the connection from this file any more.
    pub fn left(&self) -> bool {
        self.left
    }

    /// What a person is told of the rest of the connection when only the value goes.
    pub fn others(&self) -> &'static str {
        match (self.gone, self.changed && !self.kept) {
            (true, _) => "文件的其他内容都留着",
            (false, true) => "这一条的其他内容不是 Continuo 写的，都留着",
            // What the person let go of has no record to compare it with.
            (false, false) => "这一条的其他内容都留着",
        }
    }

    /// [`Rest::closed`].
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Somebody wrote another value of the secret where the released one was, and nothing else.
    pub fn again(&self) -> bool {
        self.again
    }

    /// What a release writes over is not published yet: it writes another value there.
    pub fn draft(&self) -> bool {
        !self.draft.is_subset(&self.beside)
    }

    /// Why nobody can look for the value.
    fn blind(&self) -> &'static str {
        match self.closed {
            true => {
                "这个密钥在知识库里重新加密过，或者存了新值还没发布，可能换了值，本机现在解不开"
            }
            false => "写进去的那份副本不在了，知识库里的也解不开",
        }
    }

    /// The lines that may be the person's own, when there is nothing else in the file.
    pub fn back(&self) -> Option<&BTreeSet<usize>> {
        let all = self.lines.iter().all(|line| self.back.contains(line));
        Some(&self.back).filter(|back| !back.is_empty() && all)
    }

    /// Only the person can say that the value is gone, or that it is their own: what they are
    /// asked then.
    pub fn asks(&self) -> Option<String> {
        if let Some(back) = self.back() {
            return Some(format!(
                "{} {}。确认是你自己的，就只取消许可记录，不改文件，以后不再提醒，别的配置也可以读它。不是你的就先别确认，打开这个文件把那几行里的密钥删掉，再收回一次",
                self.path.display(),
                perhaps(back)
            ));
        }
        self.unknown.then(|| {
            format!(
                "本机查不了 {} 里还有没有密钥：{}。请自己打开这个文件，确认已经删干净。确认以后只取消许可记录，不改文件",
                self.path.display(),
                self.blind()
            )
        })
    }

    /// Where it is, what is known about it and what to do.
    pub fn words(&self) -> String {
        let was = match self.gone {
            true => "原来",
            false => "",
        };
        let place = format!("连接「{}」{was}写在 {}", self.server, self.path.display());
        let theirs: BTreeSet<usize> = self.longer.values().flatten().copied().collect();
        let mine = self.lines.iter();
        let mine = mine.filter(|line| {
            !theirs.contains(line) && !self.vague.contains(line) && !self.back.contains(line)
        });
        let (draft, mine): (BTreeSet<usize>, BTreeSet<usize>) =
            mine.partition(|line| self.draft.contains(line));
        let (ahead, old): (BTreeSet<usize>, BTreeSet<usize>) =
            mine.into_iter().partition(|line| self.ahead.contains(line));
        let mut there = Vec::new();
        if !old.is_empty() {
            there.push(format!("第 {} 行还有允许使用的密钥", numbers(&old)));
        }
        if !ahead.is_empty() {
            let at = numbers(&ahead);
            there.push(format!("第 {at} 行有这个密钥在知识库里换过的值"));
        }
        if !draft.is_empty() {
            let at = numbers(&draft);
            there.push(format!("第 {at} 行有这个密钥存好、还没发布的新值"));
        }
        there.extend(longer(&self.longer));
        there.extend(vague(&self.vague));
        there.extend((!self.back.is_empty()).then(|| perhaps(&self.back)));
        if there.is_empty() {
            there.push(match self.closed {
                true => "可能还有这个密钥".to_owned(),
                false => "可能还有允许使用的密钥".to_owned(),
            });
        }
        let there = there.join("，");
        if let Some(e) = &self.error {
            return format!("{place}，里面{there}。{}", e.message);
        }
        let how = match self.how {
            How::Edited => "被手工改过",
            How::Unmanaged => "已经不归 Continuo 管",
            How::Paused => "配置记录读不了，连接的密钥使用许可记录还在",
            How::Left if self.gone => "已经没有配置用它，这一条也拿掉了，但文件里另有一份",
            How::Left => "已经没有配置用它，但还留在文件里",
            How::Unread => {
                return format!("{place}，现在读不到这个文件，里面{there}。等能读到了再试一次");
            }
            How::Away => {
                return format!(
                    "{place}，它的目录现在不在，现在读不到这个文件，里面{there}。目录放回来以后再试一次；不会再回来了，就取消密钥使用许可（命令行是 secret.revoke，target 填 {}，entry 填 {}），由你确认里面的密钥已经处理掉",
                    self.target, self.server
                );
            }
        };
        if self.unknown {
            let how = match self.how {
                How::Left => "已经没有配置用它",
                _ => how,
            };
            return format!(
                "{place}，{how}，里面{there}，说不准，本机查不了：{}。打开这个文件，确认密钥已经删干净，再取消密钥使用许可（命令行是 secret.revoke，target 填 {}，entry 填 {}）：只取消记录，不改文件",
                self.blind(),
                self.target,
                self.server
            );
        }
        let guessed = match self.guessed {
            true => "（允许时留的副本不在了，分不清是不是你原来就有的）",
            false => "",
        };
        let place = format!("{place}，{how}，{there}{guessed}");
        if !self.back.is_empty() {
            let first = match self.back() {
                Some(_) => "",
                None => "先处理别的几行，",
            };
            return format!(
                "{place}。{first}{}（命令行是 secret.revoke，target 填 {}，entry 填 {}）",
                WHOSE, self.target, self.server
            );
        }
        let new = !ahead.is_empty() || !draft.is_empty();
        if old.is_empty() && !new && !(theirs.is_empty() && self.vague.is_empty()) {
            return format!("{place}，再处理这一条");
        }
        // A release writes what the library has.
        let publish = match draft.is_empty() {
            true => "",
            false => "先发布新值（命令行是 secret.publish），再",
        };
        if self.again {
            return format!(
                "{place}。还要用就{publish}再允许一次（命令行是 secret.grant），不用了就取消密钥使用许可（secret.revoke），只去掉密钥，别的内容都留着"
            );
        }
        let whole = self.named.is_some() || self.guessed;
        let what = match (self.how == How::Edited, new) {
            (true, true) if whole => {
                format!("把这一条里别的改动改回去，就可以{publish}再允许一次，密钥不用改；或者删掉这几行里的密钥")
            }
            (true, true) => {
                format!("只留这一条自己用的那一份，别处的都删掉，就可以{publish}再允许一次，或者取消密钥使用许可（secret.revoke）")
            }
            (true, false) => "把这一条改回原样，或者删掉这几行里的密钥".to_owned(),
            _ => "删掉这几行里的密钥".to_owned(),
        };
        let first = match (
            self.named.is_some(),
            matches!(self.how, How::Left | How::Paused),
        ) {
            (true, true) => {
                // Reapplying a paused landing would bring the connection back.
                let all = match self.whole && self.how == How::Left {
                    true => format!(
                        "想连这一条一起拿掉，就对配置 {} 再写入一次（命令行是 local.apply）；",
                        self.target
                    ),
                    false => String::new(),
                };
                format!(
                    "可以直接取消密钥使用许可（命令行是 secret.revoke，target 填 {}，entry 填 {}），只去掉密钥，别的内容都留着；{all}也可以",
                    self.target, self.server
                )
            }
            (true, false) => {
                "可以取消密钥使用许可（命令行是 secret.revoke），只去掉密钥，别的内容都留着；也可以"
                    .to_owned()
            }
            (false, _) => String::new(),
        };
        format!("{place}。{first}打开这个文件，{what}")
    }

    /// Nothing is written over the edit. What `local.reclaim` offers leaves the secret there.
    pub fn refuses(&self, mut details: Value) -> crate::Error {
        details["entry"] = json!(self.server);
        details["lines"] = json!(self.lines);
        let revoke = self.named.is_some() || self.asks().is_some();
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

/// What a person is told about the lines whose value is a part of another connection's.
pub(super) fn longer(all: &BTreeMap<String, BTreeSet<usize>>) -> Vec<String> {
    let each = all.iter().map(|(server, lines)| {
        format!(
            "第 {} 行是连接「{server}」允许使用的密钥，里面包含这一个，不要删，先收回「{server}」（命令行是 secret.revoke）",
            numbers(lines)
        )
    });
    each.collect()
}

/// The same about lines that have what a new value says that is like other text ([`Token::vague`]).
pub(super) fn vague(lines: &BTreeSet<usize>) -> Option<String> {
    (!lines.is_empty()).then(|| {
        format!(
            "第 {} 行和这个密钥还没发布的新值有同样的内容，新值太短或太常见，分不清是不是它：换一个长一点的新值就行（命令行是 secret.set）；真是你手写进去的，就把那一份删掉",
            numbers(lines)
        )
    })
}

/// The same about lines that may be the person's own ([`Token::back`]).
pub(super) fn perhaps(lines: &BTreeSet<usize>) -> String {
    format!(
        "第 {} 行和允许使用的密钥一样，退回以后文件里就是这样，可能是你自己原来写的",
        numbers(lines)
    )
}

/// What to do about them.
pub(super) const WHOSE: &str =
    "是你自己的就不用删，确认不再允许用密钥，不改文件。不是你的，先打开这个文件把那几行里的密钥删掉，再取消许可";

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

pub(super) fn text(node: Option<&NodeState>) -> Option<Zeroizing<String>> {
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
    longer: BTreeMap<String, BTreeSet<usize>>,
    /// The lines with nothing else than a [`Token::vague`] one.
    vague: BTreeSet<usize>,
    /// The lines with nothing else than what may be the person's own ([`Token::back`]).
    back: BTreeSet<usize>,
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
        let Some(server) = connection(f).filter(|_| self.has(path, f)) else {
            return Found::Nothing(Apart::default());
        };
        let op = self.op(path, f);
        let mut all = f.readers.iter();
        let target = all.find(|r| self.evidence(r, &server).is_some());
        let mut here = f.readers.iter();
        let target = target
            .or_else(|| here.find(|r| self.live.landings.contains_key(*r)))
            .or(f.readers.first());
        let mut unsure = Unsure {
            path: path.to_owned(),
            target: target.cloned().unwrap_or_default(),
            server,
            left: op.is_none(),
            whole: false,
            changed: false,
            how: match (&op, &f.sha256) {
                (None, _) if target.is_some_and(|id| self.live.available(id).is_err()) => {
                    How::Paused
                }
                (None, _) => How::Left,
                (_, None) => How::Unmanaged,
                _ => How::Edited,
            },
            lines: Vec::new(),
            ahead: BTreeSet::new(),
            draft: BTreeSet::new(),
            beside: BTreeSet::new(),
            gone: false,
            longer: BTreeMap::new(),
            vague: BTreeSet::new(),
            back: BTreeSet::new(),
            unknown: false,
            closed: false,
            kept: false,
            again: false,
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
            Ok(None) => {
                unsure.how = How::Away;
                return Found::Unsure(unsure);
            }
            Err(_) => {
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
        if seen.rest.is_empty() && known.sure && !known.closed {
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
        unsure.closed = known.closed;
        let guessed = |(n, spot): &(usize, Spot)| known.tokens[*n].guessed && !spot.within(&at);
        unsure.guessed = seen.rest.iter().any(guessed);
        let lines: BTreeSet<usize> = seen.rest.iter().map(|(_, spot)| spot.line).collect();
        unsure.lines = lines.into_iter().collect();
        let of = |is: fn(&Token) -> bool| {
            let those = seen.rest.iter().filter(|(n, _)| is(&known.tokens[*n]));
            those.map(|(_, spot)| spot.line).collect()
        };
        unsure.ahead = of(|token| token.ahead);
        unsure.draft = of(|token| token.draft);
        let inside = seen.rest.iter().filter(|(_, spot)| spot.within(&at));
        let inside: BTreeSet<usize> = inside.map(|(_, spot)| spot.line).collect();
        let outside = unsure.lines.iter().filter(|line| !inside.contains(line));
        unsure.beside = outside.copied().collect();
        unsure.longer = seen.longer;
        if known.sure && !known.closed && unsure.longer.is_empty() {
            unsure.back = seen.back;
        }
        let now = member(format, &at, Some(node));
        unsure.gone = unsure.error.is_none() && now.is_none();
        let same = now.map(|(_, sha256)| sha256) == f.sha256;
        unsure.whole = f.sha256.is_some() && same;
        unsure.changed = f.sha256.is_some() && !same;
        // Elsewhere in the file such a value is hardly the one the person wrote.
        let clear = seen.vague.is_disjoint(&unsure.beside);
        let known_ones = known.sure && !unsure.guessed && unsure.longer.is_empty() && clear;
        let known_ones = known_ones && unsure.back.is_empty();
        if unsure.error.is_none() && known_ones {
            let after = names(format, node, &text, &known, seen.rest);
            unsure.named = after.map(|after| {
                let sha256 = match op {
                    Some(FileOp::StructKey { value, .. }) => value
                        .as_ref()
                        .and_then(|v| transforms::structured::canonical_digest(v).ok()),
                    // Nobody says any more how it is written with names: the file does.
                    _ => {
                        let stands = member(format, &at, Some(&after)).filter(|_| unsure.whole);
                        stands.map(|(_, sha256)| sha256)
                    }
                };
                (after, sha256)
            });
        }
        if unsure.named.is_none() {
            unsure.vague = seen.vague;
        }
        unsure.kept = unsure.named.as_ref().is_some_and(|(named, _)| {
            let member = member(format, &at, Some(named));
            member.is_some_and(|(member, _)| written_as(&member.0, &known, f.sha256.as_ref()))
        });
        unsure.again = unsure.how == How::Edited && unsure.kept;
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
        let mut out = Rest::default();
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
                for (_, spot) in &more.rest {
                    seen.vague.remove(&spot.line);
                    seen.back.remove(&spot.line);
                }
                seen.rest.extend(more.rest);
                seen.longer.extend(more.longer);
                seen.apart.own.extend(more.apart.own);
                seen.apart.used.extend(more.apart.used);
                seen
            };
            let left = look(&after);
            // As long as nobody knows all there is to look for, more may be there.
            out.closed = known.closed || !known.sure;
            if !left.rest.is_empty() {
                let now = text(now).map(|now| look(&now));
                let now = now.filter(|now| !now.rest.is_empty());
                let seen = now.as_ref().unwrap_or(&left);
                let lines = seen.lines(&at);
                out.longer.clone_from(&seen.longer);
                for there in out.longer.values_mut() {
                    there.retain(|line| lines.contains(line));
                }
                out.longer.retain(|_, there| !there.is_empty());
                // What goes with this change is still there now, and is not what is in the way.
                let vague = |(_, spot): &(usize, Spot)| left.vague.contains(&spot.line);
                out.vague = match left.rest.iter().all(vague) {
                    true => lines.clone(),
                    false => &seen.vague & &lines,
                };
                out.back = &seen.back & &lines;
                out.lines = lines.into_iter().collect();
            }
            out.apart = left.apart;
        }
        if out.longer.is_empty() {
            out.first = self.first(path, f, now, &out.lines);
        }
        out
    }

    /// Whether the file `f` is in still has a value of `f` anywhere once it is `after`, whoever
    /// answers for it there; `more` as in [`Self::rest`]. `None`: nobody can tell.
    pub(super) fn anywhere(
        &self,
        path: &Path,
        f: &Fragment,
        after: Option<&NodeState>,
        more: &[(&FileOp, Option<&NodeState>)],
    ) -> Option<bool> {
        self.shape(path, f).zip(text(after))?;
        let rest = self.rest(path, f, None, after, more);
        let there = !rest.lines.is_empty() || rest.apart != Apart::default();
        (there || !rest.closed).then_some(there)
    }

    /// Whether `node`, the file `f` is in, has none of the secrets `ids`, each of which is one that
    /// `f` answers for.
    pub(super) fn none_of(
        &self,
        path: &Path,
        f: &Fragment,
        ids: &BTreeSet<String>,
        node: &NodeState,
    ) -> bool {
        let known = self.known(path, f);
        let (Some((format, at)), Some(text)) = (self.shape(path, f), text(Some(node))) else {
            return false;
        };
        if !known.sure || known.closed {
            return false;
        }
        // One that has the same value as another is known by the name of that one.
        let named = |id: &String| known.tokens.iter().any(|t| &t.name == id);
        let all = !ids.iter().all(named);
        let seen = self.seen((path, &at), format, &text, &known.tokens);
        let mut rest = seen.rest.iter();
        !rest.any(|(n, _)| all || ids.contains(&known.tokens[*n].name))
    }

    /// The connection `f` stands in `node` as it was released. What is said of the secrets that
    /// were released into the file before and that nobody takes any more, when they are there or
    /// nobody can tell.
    pub fn left_behind(&self, path: &Path, f: &Fragment, node: &NodeState) -> Option<String> {
        let strays = self.strays(path);
        if strays.is_empty() || self.none_of(path, f, &strays, node) {
            return None;
        }
        let lines: BTreeSet<usize> = self.beside(path, f, Some(node)).into_iter().collect();
        let file = path.display();
        if !lines.is_empty() {
            return Some(format!(
                "{file} 第 {} 行还有以前允许使用的密钥，打开这个文件把那几行里的删掉",
                numbers(&lines)
            ));
        }
        let known = self.known(path, f);
        let target = f
            .readers
            .iter()
            .find(|r| self.live.landings.contains_key(*r));
        (known.closed || !known.sure).then(|| {
            format!(
                "{file} 里可能还有以前允许使用的密钥{}，本机查不了。打开这个文件，确认没有以后，取消许可就不再提醒（命令行是 secret.revoke，target 填 {}，entry 填 {}），还要用就再允许一次",
                quoted(&strays),
                target.or(f.readers.first()).map_or("", String::as_str),
                connection(f).unwrap_or_default()
            )
        })
    }

    /// `op` stands in `node` as it was written: the lines beside it that have a value of `f` as
    /// well, whoever put it there. Taking the release back does not clear those.
    pub fn beside(&self, path: &Path, f: &Fragment, node: Option<&NodeState>) -> Vec<usize> {
        let Some(op) = self.op(path, f) else {
            return Vec::new();
        };
        match transforms::materialize(&op.op, node) {
            Ok(named) => {
                let named = private::Node(named);
                let more = [(&op.op, node)];
                self.rest(path, f, node, named.0.as_ref(), &more).lines
            }
            Err(_) => Vec::new(),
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
        let inside = |spot: &Spot, all: &[Spot]| {
            let (from, to) = (spot.range.start, spot.range.end);
            let longer = |s: &Spot| s.range.len() > spot.range.len();
            all.iter()
                .any(|s| longer(s) && s.range.start <= from && to <= s.range.end)
        };
        // A part of another value of the same connection is that one.
        let all: Vec<Spot> = out.rest.iter().map(|(_, spot)| spot.clone()).collect();
        out.rest.retain(|(_, spot)| !inside(spot, &all));
        if out.rest.is_empty() {
            return out;
        }
        let of = |vague: bool| {
            let those = out.rest.iter().filter(|(n, _)| tokens[*n].vague == vague);
            those.map(|(_, spot)| spot.line).collect::<BTreeSet<_>>()
        };
        out.vague = &of(true) - &of(false);
        let of = |back: bool| {
            let all = out.rest.iter();
            let is = |n: &usize, spot: &Spot| {
                !spot.keys.is_empty() && spot.keys.is_subset(&tokens[*n].back)
            };
            let those = all.filter(|(n, spot)| is(n, spot) == back);
            those.map(|(_, spot)| spot.line).collect::<BTreeSet<_>>()
        };
        out.back = &of(true) - &of(false);
        let others = self.here().iter();
        for (_, g) in others.filter(|(p, g)| p == here.0 && g.locator.as_deref() != Some(here.1)) {
            let known = self.known(here.0, g);
            for token in &known.tokens {
                let part = |(n, _): &&(usize, Spot)| {
                    let value = &*tokens[*n].text;
                    token.text.len() > value.len() && token.text.contains(value)
                };
                let mine: Vec<&Spot> = out.rest.iter().filter(part).map(|(_, s)| s).collect();
                if mine.is_empty() {
                    continue;
                }
                let theirs = spots(format, text, &token.text);
                let lines = mine.into_iter().filter(|spot| inside(spot, &theirs));
                let lines: BTreeSet<usize> = lines.map(|spot| spot.line).collect();
                if let Some(server) = connection(g).filter(|_| !lines.is_empty()) {
                    out.longer.entry(server).or_default().extend(lines);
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

/// The file with the name of each value where `rest` has it. `None` when somebody may take
/// something else for the value, or it stands where nobody reads it.
fn names(
    format: StructFormat,
    node: &NodeState,
    text: &str,
    known: &Known,
    mut rest: Vec<(usize, Spot)>,
) -> Option<NodeState> {
    rest.sort_by_key(|(_, spot)| spot.range.start);
    let apart = |two: &[(usize, Spot)]| two[0].1.range.end <= two[1].1.range.start;
    let read = |spot: &Spot| !spot.keys.is_empty() && spot.keys.iter().all(|key| !key.name);
    // Whichever of its values it is, a secret is in no more places than the connection has it.
    let once = |token: &Token| {
        let here = rest
            .iter()
            .filter(|(of, _)| known.tokens[*of].name == token.name);
        let here = here.count();
        here == 0 || here <= token.times && !token.name.is_empty()
    };
    if !rest.windows(2).all(apart)
        || !rest.iter().all(|(_, spot)| read(spot))
        || !known.tokens.iter().all(once)
    {
        return None;
    }
    let ranges: Vec<_> = rest.iter().map(|(_, spot)| spot.range.clone()).collect();
    let name = |n: usize| handle(&known.tokens[rest[n].0].name);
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
    Some(NodeState::file_mode(
        after.as_bytes().to_vec(),
        node.mode()?,
    ))
}

/// `named`, with one of the values each secret had in the place of its name, is what has the
/// digest `sha256`: nobody changed more than the value.
fn written_as(named: &Value, known: &Known, sha256: Option<&String>) -> bool {
    /// More ways than this to put them together are not tried.
    const WAYS: usize = 256;
    let mut all = vec![private::Json(named.clone())];
    for id in secret_ids(named) {
        let values: Vec<&Token> = known.tokens.iter().filter(|t| t.name == id).collect();
        if all.len() * values.len() > WAYS {
            return false;
        }
        let with = |one: &private::Json, token: &&Token| {
            let mut one = private::Json(one.0.clone());
            renamed(&mut one.0, &handle(&id), &token.text);
            one
        };
        let next = all
            .iter()
            .flat_map(|one| values.iter().map(move |t| with(one, t)));
        all = next.collect();
    }
    let digest = |one: &private::Json| transforms::structured::canonical_digest(&one.0).ok();
    sha256.is_some() && all.iter().any(|one| digest(one).as_ref() == sha256)
}

fn renamed(node: &mut Value, value: &str, name: &str) {
    match node {
        Value::String(text) if text.contains(value) => *text = text.replace(value, name),
        Value::Array(items) => items.iter_mut().for_each(|v| renamed(v, value, name)),
        Value::Object(map) => map.values_mut().for_each(|v| renamed(v, value, name)),
        _ => {}
    }
}

/// The names of `ids` in brackets, as far as they have any.
pub(super) fn quoted(ids: &BTreeSet<String>) -> String {
    let ids: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| !id.is_empty())
        .collect();
    match ids.is_empty() {
        true => String::new(),
        false => format!("（{}）", ids.join("、")),
    }
}
