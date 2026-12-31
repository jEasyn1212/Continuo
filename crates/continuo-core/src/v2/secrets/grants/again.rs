//! `secret.grant_again`: what was released before and does not count any more is released again
//! together, with one confirmation and one verification of the owner. The device list, the
//! layout, a set, the agent's version or a secret's value may have changed since; the
//! connection, its program and everybody who reads it have not.
//!
//! What was never released, or left its file since with a landing that was given back or left the
//! layout, goes with them only where the person names it: it is told in full, and never comes
//! along by itself. What the person wrote by hand, what waits for a decision and what cannot be
//! told now is refused here: `secret.grant` asks about it alone.
use super::{
    keep::released_as,
    known::{member, tokens},
    ledger::{only_reads, Basis},
    *,
};
use crate::v2::secrets::publish::Reader;

/// What changed since the release. The connection itself did not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Because {
    DeviceList,
    Layout,
    /// It was encrypted again, although the list is the same.
    Secret,
    AgentVersion,
    /// A set, the connection or a script of it was edited, and says the same about this one.
    Library,
    Permissions,
    /// Something changed and changed back.
    Meanwhile,
}

impl Because {
    fn words(&self) -> &'static str {
        match self {
            Self::DeviceList => "能打开密钥的电脑变了",
            Self::Layout => "这台电脑用的那套配置变了",
            Self::Secret => "密钥重新发布过",
            Self::AgentVersion => "agent 版本变了",
            Self::Library => "分组或连接文件改过，这条连接没变",
            Self::Permissions => "配置文件的权限不再是只有你能读",
            Self::Meanwhile => "中间变过，现在又和上次允许时一样",
        }
    }
}

/// This device cannot open the secret now.
const CLOSED: &str = "closed";

/// Said of [`First::Back`].
const BACK: &str =
    "以前允许过，整批还原或换配置时从文件里拿掉了。连接的命令、地址、程序和读它的配置都没变";

/// Why one is released on its own.
#[derive(Clone, Debug)]
struct Alone {
    reason: &'static str,
    words: String,
}

fn alone(reason: &'static str, words: impl Into<String>) -> Alone {
    Alone {
        reason,
        words: words.into(),
    }
}

/// Nothing of a release is in the file.
#[derive(Clone, Debug)]
enum First {
    /// No release of it is on record.
    Never,
    /// It was released, and left the file with its landing.
    Back,
    /// So it was, and it is another connection now, or others read it.
    Other(Alone),
}

/// What a person looks at before they release a place.
#[derive(Clone, Debug)]
struct Shown {
    to: String,
    writes: Vec<String>,
    only_read: Vec<String>,
    beside: Vec<String>,
}

impl Shown {
    fn of(route: &Route) -> Self {
        let slots: Vec<usize> = (0..route.asks.slots.len()).collect();
        Self {
            to: route.display.clone(),
            writes: route.writes(&slots),
            only_read: only_read(route).into_iter().map(str::to_owned).collect(),
            beside: route.looking_on().collect(),
        }
    }
}

/// One place that was released and does not count any more, or that has no release at all.
#[derive(Clone, Debug)]
pub(crate) struct Lapsed {
    /// Which of the routes, where it can be judged.
    index: Option<usize>,
    target: String,
    /// Who reads it too.
    with: Vec<String>,
    entry: String,
    ids: Vec<String>,
    /// `None`: what was released is still in the file.
    first: Option<First>,
    /// `None`: it cannot be judged.
    shown: Option<Shown>,
    program: Option<Value>,
    /// Everything that changed, or why it is not among those released together.
    how: std::result::Result<Vec<Because>, Alone>,
    /// Every ciphertext is the one of the release, so every value is. Without a value in the
    /// file there is none to compare either.
    same: bool,
    /// The secrets that have another value now. `None`: nobody looked, or could.
    new: Option<Vec<String>>,
}

impl Lapsed {
    /// See [`State::compare`].
    pub(super) fn compare(&mut self, batch: &Batch, reader: &Reader) {
        let Some(index) = self.index.filter(|_| self.how.is_ok() && !self.same) else {
            return;
        };
        match renewed(batch, &batch.routes[index], Some(reader)) {
            Ok(new) => self.new = Some(new),
            // It may be opened when the person asks for it.
            Err(alone) if alone.reason == CLOSED => {}
            Err(alone) => self.how = Err(alone),
        }
    }

    /// As `secret.list` has it.
    fn row(&self) -> Value {
        let mut out = json!({
            "target": self.target, "with": self.with, "entry": self.entry, "ids": self.ids,
            "message": self.words(),
        });
        let shown = self.shown.as_ref();
        out["program"] = json!(self.program);
        out["to"] = json!(shown.map(|s| &s.to));
        out["writes"] = json!(shown.map(|s| &s.writes));
        out["only_read"] = json!(shown.map(|s| &s.only_read));
        out["beside"] = json!(shown.map(|s| &s.beside));
        match &self.how {
            Ok(_) if self.first.is_some() => out["before"] = json!(self.as_before()),
            Ok(because) => {
                out["because"] = json!(because);
                let new = self.new.as_ref().map(|new| !new.is_empty());
                out["new_value"] = json!(new.or(self.same.then_some(false)));
            }
            Err(alone) => out["reason"] = json!(alone.reason),
        }
        out
    }

    /// It was released, and only left with its landing: a page may tick it by itself.
    fn as_before(&self) -> bool {
        use Because::*;
        let with_it = |b: &Because| matches!(b, Layout | Library | Permissions | Meanwhile);
        let how = self.how.as_ref();
        matches!(self.first, Some(First::Back)) && how.is_ok_and(|all| all.iter().all(with_it))
    }

    fn words(&self) -> String {
        let because = match &self.how {
            Ok(because) => because,
            Err(alone) => return alone.words.clone(),
        };
        let back = matches!(self.first, Some(First::Back));
        // The file is as open as it was before the takeover; writing it closes it again.
        let moot = |b: &Because| back && matches!(b, Because::Permissions | Because::Meanwhile);
        let all = because.iter().filter(|b| !moot(b)).map(Because::words);
        let all: Vec<_> = all.collect();
        match &self.first {
            None => all.join("；"),
            Some(First::Never) => "这台电脑还没允许过它".to_owned(),
            Some(First::Other(alone)) => format!("以前允许过，但{}", alone.words),
            Some(First::Back) if all.is_empty() => BACK.to_owned(),
            Some(First::Back) => format!("{BACK}。后来{}", all.join("；")),
        }
    }

    fn named(&self) -> String {
        let mut all = vec![self.target.as_str()];
        all.extend(self.with.iter().map(String::as_str));
        format!("连接「{}」（配置 {}）", self.entry, all.join("、"))
    }

    fn is(&self, target: &str, entry: &str) -> bool {
        self.entry == entry && (self.target == target || self.with.iter().any(|t| t == target))
    }
}

/// `again`, `alone` and `first` of `secret.list`.
#[derive(Default)]
pub(crate) struct Rows {
    pub again: Vec<Value>,
    pub alone: Vec<Value>,
    pub first: Vec<Value>,
}

pub(crate) fn rows(all: &[Lapsed]) -> Rows {
    let mut out = Rows::default();
    for l in all {
        match (&l.first, &l.how) {
            (None, Ok(_)) => out.again.push(l.row()),
            (None, Err(_)) => out.alone.push(l.row()),
            (Some(_), Ok(_)) => out.first.push(l.row()),
            // The use says what is the matter with it.
            (Some(_), Err(_)) => {}
        }
    }
    out
}

/// Everything on this machine that takes a secret and has no release that counts now. `ledger`
/// was compared with `batch` already.
pub(super) fn lapsed(batch: &Batch, ledger: &Ledger) -> Result<Vec<Lapsed>> {
    let live = &batch.effective.ledger.released;
    let mut out: Vec<Lapsed> = Vec::new();
    for (index, route) in batch.routes.iter().enumerate() {
        let readers = route.readers();
        if !route.active() || ledger.ready(route)? {
            continue;
        }
        let mut had = readers.iter();
        let had = had.any(|id| live.contains_key(&released_as(id, &route.server)));
        let mut takers = route.takers.iter().filter(|(_, bound)| bound.is_some());
        let Some((target, _)) = takers.next() else {
            continue;
        };
        let was = ledger.was(route)?;
        // What it rests on is read from the history of the library.
        let now = match had || was.is_some() {
            true => Some(batch.basis(route)?),
            false => None,
        };
        let ids: BTreeSet<&String> = route.asks.slots.iter().map(|s| &s.id).collect();
        let judged = |live| match &now {
            Some(now) => judge(live, route, was, now, &ledger.came(route)?),
            None => Ok(Ok(Vec::new())),
        };
        let (how, first) = if readers.iter().any(|id| batch.written_back.contains(*id)) {
            let why = "旧工具又写了这个文件，先停掉它，删掉它写的内容";
            (Err(alone("written_back", why)), None)
        } else if had {
            (judged(Some(live))?, None)
        } else if !route.by_hand.is_empty() {
            (Err(by_hand()), None)
        } else {
            match (was, judged(None)?) {
                (None, _) => (Ok(Vec::new()), Some(First::Never)),
                (Some(_), Ok(because)) => (Ok(because), Some(First::Back)),
                (Some(_), Err(alone)) => (Ok(Vec::new()), Some(First::Other(alone))),
            }
        };
        let first = first.or((!had).then_some(First::Never));
        let secrets = |was: &Basis| now.as_ref().is_some_and(|now| was.secrets == now.secrets);
        out.push(Lapsed {
            index: Some(index),
            target: target.clone(),
            with: readers
                .iter()
                .filter(|id| *id != target)
                .map(|id| id.to_string())
                .collect(),
            entry: route.server.clone(),
            ids: ids.into_iter().cloned().collect(),
            same: first.is_some() || was.is_some_and(secrets),
            first,
            shown: Some(Shown::of(route)),
            program: route.asks.program.info.as_ref().map(|p| json!(p)),
            how,
            new: None,
        });
    }
    // What cannot be released now cannot be released with others either.
    // One that is not to be written yet has nothing there.
    let awake = |s: &&place::Stopped| !s.unsettled && !batch.asleep.contains(&s.target);
    for s in batch.stopped.iter().filter(awake) {
        let details = s.error.details.as_ref();
        let shared = details.and_then(|d| serde_json::from_value(d["targets"].clone()).ok());
        let all: Vec<String> = shared.unwrap_or_else(|| vec![s.target.clone()]);
        let mut entries: BTreeMap<&String, Vec<String>> = BTreeMap::new();
        for (entry, id) in &s.uses {
            entries.entry(entry).or_default().push(id.clone());
        }
        for (entry, ids) in entries {
            if out.iter().any(|l| l.is(&s.target, entry)) {
                continue;
            }
            let had = live.contains_key(&released_as(&s.target, entry));
            out.push(Lapsed {
                index: None,
                target: s.target.clone(),
                with: all.iter().filter(|id| **id != s.target).cloned().collect(),
                entry: entry.clone(),
                ids,
                first: (!had).then_some(First::Never),
                shown: None,
                program: details.and_then(|d| d.get("program")).cloned(),
                how: Err(alone(
                    "not_now",
                    details
                        .and_then(|d| d["says"].as_str())
                        .unwrap_or("现在还不能允许它用密钥，单独操作时会说明原因"),
                )),
                same: false,
                new: None,
            });
        }
    }
    Ok(out)
}

fn by_hand() -> Alone {
    alone("by_hand", "文件里的密钥是手写的新值")
}

/// What changed since `was`, or why the person has to look at this one alone. `live`: what is
/// on record of the files; `None` where nothing of a release is there.
fn judge(
    live: Option<&BTreeMap<String, String>>,
    route: &Route,
    was: Option<&Basis>,
    now: &Basis,
    came: &[&str],
) -> Result<std::result::Result<Vec<Because>, Alone>> {
    if !route.by_hand.is_empty() {
        return Ok(Err(by_hand()));
    }
    let Some(was) = was else {
        return Ok(Err(alone(
            "no_record",
            "原来的许可记录太旧，或者丢过，没法判断哪里变了。这次请单独允许，下次就能一起处理",
        )));
    };
    if was.device != now.device {
        return Ok(Err(alone(
            "device",
            "这台机器的钥匙、设备名或者知识库的远端换过",
        )));
    }
    // An explicitly selected replacement for a broken executable gets
    // a full review. Still check the old destination, scripts and readers.
    let replacement =
        route.asks.program.replaces.as_ref() == Some(&was.connection) && was.edits == now.edits;
    if was.program != now.program && !replacement {
        return Ok(Err(alone("program", "连接用的程序或脚本换过")));
    }
    if was.connection != now.connection && !replacement {
        return Ok(Err(alone(
            "connection",
            "连接的命令、地址或别的设置和上次允许时不一样",
        )));
    }
    let only_reads = only_reads()?;
    let mut newcomers = Vec::new();
    let (mut layout, mut sets) = (false, false);
    for id in route.readers() {
        let bound = route.takers.get(id).and_then(Option::as_ref);
        let at = sha256_hex(id.as_bytes());
        let then = was.readers.get(&at);
        if then.is_none() || bound.is_some() && then == Some(&only_reads) {
            newcomers.push(id);
        }
        if bound.is_some() {
            layout |= was.layouts.get(&at) != now.layouts.get(&at);
            sets |= was.sets.get(&at) != now.sets.get(&at);
        }
    }
    if !newcomers.is_empty() {
        return Ok(Err(alone(
            "reader",
            format!("还没有允许配置 {} 用这个密钥", newcomers.join("、")),
        )));
    }
    if !came.is_empty() {
        return Ok(Err(alone(
            "reader",
            format!("允许以后，读这个文件的又多了：{}", came.join("、")),
        )));
    }
    let evidence = digest_json(&(&route.asks.op, &route.current))?;
    let there = |live: &BTreeMap<String, String>| {
        let mut readers = route.readers().into_iter();
        readers.all(|id| live.get(&released_as(id, &route.server)) == Some(&evidence))
    };
    if !live.is_none_or(there) {
        return Ok(Err(alone(
            "not_there",
            "文件里的密钥不是上次允许时写的那一份",
        )));
    }
    let list = was.list != now.list;
    let mut because = Vec::new();
    for (changed, what) in [
        (list, Because::DeviceList),
        (layout, Because::Layout),
        (!list && was.secrets != now.secrets, Because::Secret),
        (was.version != now.version, Because::AgentVersion),
        (sets || was.edits != now.edits, Because::Library),
        (loose(route).is_some(), Because::Permissions),
    ] {
        because.extend(changed.then_some(what));
    }
    if because.is_empty() {
        because.push(Because::Meanwhile);
    }
    Ok(Ok(because))
}

/// The secrets of the connection with another value now than the one in its file.
fn renewed(
    batch: &Batch,
    route: &Route,
    reader: Option<&Reader>,
) -> std::result::Result<Vec<String>, Alone> {
    let closed = || {
        alone(
            CLOSED,
            "密钥重新加密过，这台机器现在解不开，说不准是不是换了新值",
        )
    };
    let reader = reader.ok_or_else(closed)?;
    let asks = &route.asks;
    let mut now = private::Json(asks.entry.clone());
    for slot in asks.slots.iter().filter(|s| s.variable.is_none()) {
        let value = batch
            .cipher(&slot.id)
            .and_then(|cipher| reader.decrypt(&cipher))
            .map_err(|_| closed())?;
        let text = std::str::from_utf8(&value).map_err(|_| closed())?;
        let around = asks.entry.to_string();
        if known::common([&around, &route.pointer], text) {
            return Err(alone(
                keep::COMMON,
                "密钥换了新值，新的那个太短或太常见，要换一个再允许用密钥",
            ));
        }
        slot.fill(&asks.codec, &mut now.0, text).map_err(|_| {
            alone(
                "unusual_value",
                "密钥换了新值，新的那个有写不进配置的字符，要换一个再允许用密钥",
            )
        })?;
    }
    let there = member(asks.codec.format, &route.pointer, route.before.as_ref());
    let (there, _) = there.ok_or_else(closed)?;
    let (old, new) = (tokens(&asks.entry, &there.0), tokens(&asks.entry, &now.0));
    let of = |all: &private::Pairs, id: &String| -> BTreeSet<Vec<u8>> {
        let mine = all.0.iter().filter(|(name, _)| name == id);
        mine.map(|(_, value)| value.clone().into_bytes()).collect()
    };
    let ids: BTreeSet<&String> = new.0.iter().map(|(id, _)| id).collect();
    let changed = ids.into_iter().filter(|id| of(&old, id) != of(&new, id));
    Ok(changed.cloned().collect())
}

pub(crate) fn handler() -> Handler {
    Handler::Mutate { prepare, commit }
}

struct Together {
    ledger: Ledger,
    batch: Batch,
    /// Which places, with all of their secrets.
    all: Vec<(usize, Lapsed)>,
}

/// The places the person asks for; `None`: all that were released before and are still there.
fn asked(params: &Value) -> Option<Vec<(&str, &str)>> {
    let items = params["items"].as_array()?;
    let item = items
        .iter()
        .filter_map(|i| Some((i["target"].as_str()?, i["entry"].as_str()?)));
    Some(item.collect())
}

fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let batch = Batch::chosen(ctx.env, params)?;
    let mut ledger = Ledger::or_afresh(ctx.env)?;
    ledger.retain(&batch)?;
    let mut found = lapsed(&batch, &ledger)?;
    // Nothing can be applied either until the record is back.
    let takeover = load_state(ctx.env.paths()).map_err(|_| reason("takeover_state"))?;
    if let Some(l) = found.first().filter(|_| takeover.lost) {
        Standing::Lost.check(&l.target)?;
    }
    if let Some(items) = asked(params) {
        let missing = |(target, entry): &&(&str, &str)| !found.iter().any(|l| l.is(target, entry));
        if let Some((target, entry)) = items.iter().find(missing) {
            return Err(Code::Blocked
                .err(format!(
                    "配置 {target} 的连接「{entry}」不能一起允许用密钥。可能是许可还有效，也可能还在等你决定、还没写进 agent 或现在无法判断。请重新看一遍列表"
                ))
                .details(json!({"reason": "not_lapsed", "target": target, "entry": entry})));
        }
        found.retain(|l| items.iter().any(|(target, entry)| l.is(target, entry)));
    } else {
        found.retain(|l| l.first.is_none());
    }
    // Another ciphertext may be another value: only now it is worth opening.
    let mut reader = None;
    let mut all = Vec::new();
    let mut left = Vec::new();
    for mut l in found {
        let Some(index) = l.index.filter(|_| l.how.is_ok()) else {
            left.push(l);
            continue;
        };
        batch.routes[index].require_program()?;
        if l.first.is_none() && batch.routes[index].asks.program.replaces.is_some() {
            l.first = Some(First::Other(alone(
                "program",
                "原程序不可用，本次改用新选的程序",
            )));
        }
        let new = match l.same {
            true => Ok(Vec::new()),
            false => {
                let reader = reader.get_or_insert_with(|| Reader::open(ctx.env).ok());
                renewed(&batch, &batch.routes[index], reader.as_ref())
            }
        };
        match new {
            Ok(new) => all.push((index, l, new)),
            Err(alone) => {
                l.how = Err(alone);
                left.push(l);
            }
        }
    }
    let said: Vec<String> = left
        .iter()
        .map(|l| format!("{}：{}", l.named(), l.words()))
        .collect();
    if all.is_empty() {
        // Confirmed a moment ago.
        if ctx.confirmed.is_some() {
            return Err(pending());
        }
        let message = match said.is_empty() {
            true => {
                "以前允许过的都还有效，不用再允许。第一次允许用密钥时，要逐条指明连接".to_owned()
            }
            false => format!(
                "没有能一起允许的连接，请逐条允许用密钥（命令行是 secret.grant）。{}",
                said.join("。")
            ),
        };
        let alone: Vec<Value> = left.iter().map(Lapsed::row).collect();
        return Err(Code::Blocked
            .err(message)
            .details(json!({"reason": "none_together", "alone": alone})));
    }

    let mut effects = Effects::none();
    // One that is to be looked at from the start says so in front.
    let mark = |l: &Lapsed| match l.first {
        Some(First::Never) => "【第一次允许】",
        Some(First::Other(_)) => "【和上次不一样】",
        Some(First::Back) | None => "",
    };
    let new = |l: &Lapsed| !mark(l).is_empty();
    let mut summary = vec![match all.iter().filter(|(_, l, _)| new(l)).count() {
        0 => format!(
            "再允许 {} 处用密钥。以前都允许过，现在许可失效了，连接的命令、地址和程序都没变",
            all.len()
        ),
        n => format!(
            "一起允许 {} 处用密钥，请逐条核对去向。其中 {n} 处是第一次允许，或和上次允许时不一样{}",
            all.len(),
            match all.len() - n {
                0 => String::new(),
                rest => format!("；{rest} 处以前允许过，连接的命令、地址和程序都没变"),
            }
        ),
    }];
    let mut details = vec![format!("能打开密钥的电脑名单，第 {} 代", batch.generation)];
    let (mut files, mut operations, mut scope) = (Vec::new(), Vec::new(), BTreeSet::new());
    for (index, l, renewed) in &all {
        let route = &batch.routes[*index];
        let slots: Vec<usize> = (0..route.asks.slots.len()).collect();
        let quoted = |ids: &[String]| {
            let ids: Vec<String> = ids.iter().map(|id| format!("「{id}」")).collect();
            ids.concat()
        };
        let users = route.recorded().join("、");
        // One line for each place, so that what a long confirmation leaves out counts places.
        let mut line = format!(
            "{}{}密钥{}给连接「{}」，配置 {users}。去向：{}。{}",
            mark(l),
            match renewed.is_empty() {
                true => "",
                false => "【新值】",
            },
            quoted(&l.ids),
            l.entry,
            route.display,
            route.placed(&slots).join("；")
        );
        let only = only_read(route);
        if !only.is_empty() {
            line.push_str(&format!(
                "。没有这个连接、但也读得到密钥的配置：{}",
                only.join("、")
            ));
        }
        for who in route.looking_on() {
            line.push_str(&format!("。{who}"));
        }
        if let Some(mode) = loose(route) {
            line.push_str(&format!("。文件的权限从 {mode:04o} 收紧到 0600"));
        }
        match &l.first {
            None => line.push_str(&format!("。不算数的原因：{}", l.words())),
            Some(_) => line.push_str(&format!("。{}", l.words())),
        }
        if !renewed.is_empty() {
            line.push_str(&format!(
                "。密钥{}换了新值，这次写进去的是知识库里现在的值",
                quoted(renewed)
            ));
        }
        // What else it sends or is given, as for one that is released alone.
        for (name, value) in settings(&route.asks.entry) {
            if new(l) && !["命令", "地址", "工作目录"].contains(&name.as_str()) {
                line.push_str(&format!("。{name}：{value}"));
            }
        }
        summary.push(line);
        for id in &l.ids {
            effects.push(
                EffectKind::SecretDestination,
                None,
                format!("密钥「{id}」会交给连接「{}」：{}", l.entry, route.display),
            );
        }
        details.push(format!(
            "「{}」写进 {} 的 {}，全部设置 {}，许可指纹 {}",
            l.entry,
            route.path.display(),
            route.pointer,
            arguments::display(&route.asks.entry),
            route.fingerprint
        ));
        files.push((node_sha256(&route.before), &route.owners));
        operations.push((
            (&route.path, &route.pointer, &route.fingerprint),
            (
                &route.asks.entry,
                &route.takers,
                route.readers(),
                &route.beside,
            ),
            (l.words(), renewed),
        ));
        scope.insert(format!("entry:{}", l.entry));
        scope.extend(l.ids.iter().map(|id| format!("secret:{id}")));
        scope.extend(route.readers().iter().map(|id| format!("reader:{id}")));
        scope.extend(route.beside.keys().map(|id| format!("beside:{id}")));
    }
    effects.push(
        EffectKind::McpConnection,
        None,
        "连接的密钥写进 agent 的配置",
    );
    summary
        .extend(said.into_iter().map(|said| {
            format!("这次不包括它，请单独允许用密钥（命令行是 secret.grant）：{said}")
        }));
    summary.extend(ledger.lost());
    let before = digest_json(&(
        ledger.revision(),
        node_sha256(&batch.effective.node),
        &batch.inputs,
        files,
    ))?;
    let binding = ConfirmationBinding::new(
        "secret.grant_again",
        scope.into_iter().collect(),
        before,
        &batch.head,
        digest_json(&operations)?,
    );
    let all = all.into_iter().map(|(index, l, _)| (index, l)).collect();
    Ok(Prepared {
        binding,
        effects,
        summary,
        details,
        state: Box::new(Together { ledger, batch, all }),
    })
}

fn commit(ctx: &Ctx, tx: Tx, prepared: Prepared, proof: Option<Confirmation>) -> Result<Value> {
    if !ctx.caller.can_confirm()
        || proof.as_ref().map(Confirmation::binding) != Some(prepared.binding.digest()?.as_str())
    {
        return Err(Code::NeedsLocalConfirmation.err(WAIT));
    }
    let Together {
        mut ledger,
        mut batch,
        all,
    } = *prepared
        .state
        .downcast::<Together>()
        .map_err(|_| pending())?;
    // Nothing is written unless everything is what was confirmed.
    let routes = all.iter().map(|(index, _)| &batch.routes[*index]);
    batch.check_release(ctx.env, routes).map_err(changed)?;
    let mut results = Vec::new();
    for (index, l) in all {
        let route = &batch.routes[index];
        let path = route.path.display().to_string();
        let slots: Vec<usize> = (0..route.asks.slots.len()).collect();
        let mut row = json!({
            "target": l.target, "entry": l.entry, "ids": l.ids, "targets": route.recorded(),
            "status": Status::Pending, "receipt": null,
        });
        // One that cannot be written leaves the others alone.
        match release(ctx.env, &tx.lock, &mut ledger, &mut batch, index, &slots) {
            Ok((status, receipt)) => {
                row["status"] = json!(status);
                row["receipt"] = json!(receipt);
            }
            Err(failed) => {
                let why = match failed {
                    Failed::Changed(_) => "写到这里的时候情况又变了".to_owned(),
                    Failed::Refused(e) if refused(&e) => {
                        "现在还不能允许它用密钥，单独操作时会说明原因".to_owned()
                    }
                    Failed::Refused(e) | Failed::Writing(e) => e.message,
                };
                row["message"] = json!(format!(
                    "没允许连接「{}」用密钥，{path} 没有动：{why}",
                    l.entry
                ));
            }
        }
        results.push(row);
    }
    Ok(json!({ "results": results }))
}
