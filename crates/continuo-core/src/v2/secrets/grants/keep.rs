//! Who reads what is released, and what happens to a released value when something else is
//! written: it stays, or it is taken back. A value stays only while everybody who reads its
//! file was confirmed to; the same list of readers is shown, recorded, listed and compared.
use super::*;
use crate::v2::{
    adapter::planner::retire::Region,
    contract::{EntryKind, LocalPaths, Ownership, Plan},
};

/// The files with settings each landing on this machine reads.
pub(crate) struct Readers(Vec<(String, BTreeSet<PathBuf>)>);

impl Readers {
    pub fn new<'a>(
        host: &AdapterHost,
        landings: impl IntoIterator<Item = (&'a String, &'a Instance)>,
    ) -> Self {
        let files = |i: &Instance| -> BTreeSet<PathBuf> {
            let scope = host.scope(i).unwrap_or_default();
            scope.fields.into_iter().map(|f| f.path).collect()
        };
        let landings = landings.into_iter();
        Self(landings.map(|(id, i)| (id.clone(), files(i))).collect())
    }

    pub fn live(host: &AdapterHost, live: &effective::Ledger) -> Self {
        Self::new(host, live.landings.iter().map(|(id, l)| (id, &l.instance)))
    }

    /// Whose agent has a value once it stands in `path`: every landing that reads the file,
    /// whether it takes the connection or not, and everybody on record for the member.
    pub fn of(&self, path: &Path, recorded: Option<&Fragment>) -> BTreeSet<String> {
        let reads = self.0.iter().filter(|(_, files)| files.contains(path));
        reads
            .map(|(id, _)| id)
            .chain(recorded.into_iter().flat_map(|f| &f.readers))
            .cloned()
            .collect()
    }

    fn has(&self, id: &str) -> bool {
        self.0.iter().any(|(known, _)| known == id)
    }
}

/// What this machine wrote last, to compare a file with.
pub(crate) struct Released<'a> {
    pub live: &'a effective::Ledger,
    pub host: &'a AdapterHost,
    pub paths: &'a LocalPaths,
}

impl Released<'_> {
    fn evidence(&self, reader: &str, server: &str) -> Option<&String> {
        let key = EntryKey::new(reader, EntrySlot::Mcp, server);
        self.live.released.get(&key.to_string())
    }

    /// The approved connection a record is about as its adapter writes it, secrets by name.
    pub fn op(&self, path: &Path, f: &Fragment) -> Option<PlanOp> {
        let server = server(f)?;
        f.readers.iter().find_map(|id| {
            let mut landing = self.live.landings.get(id)?.clone();
            let target = &mut landing.target;
            target.mcp.retain(|m| m.id == server);
            target.always.clear();
            target.on_demand.clear();
            target.skills.clear();
            let target = landing.rendered(self.paths).ok()?;
            let rendered = self.host.render(&landing.instance, &target).ok()?;
            let mut ops = rendered.plan.ops.into_iter();
            ops.find(|op| op.op.path() == path && op.op.locator() == f.locator)
        })
    }

    /// The landings whose release still stands in `path` as it was written.
    pub fn standing(
        &self,
        path: &Path,
        f: &Fragment,
        node: Option<&NodeState>,
    ) -> Result<Vec<String>> {
        let Some(server) = server(f) else {
            return Ok(vec![]);
        };
        let once = |r: &&String| self.evidence(r, server).is_some();
        if !f.readers.iter().any(|r| once(&r)) {
            return Ok(vec![]);
        }
        let Some(op) = self.op(path, f) else {
            return Ok(vec![]);
        };
        let raw = transforms::fragment_sha256(&op.op, node)?;
        let mut out = Vec::new();
        for reader in f.readers.iter().filter(once) {
            if installed(self.live, reader, &op, &raw)? {
                out.push(reader.clone());
            }
        }
        Ok(out)
    }
}

/// The connection a member of a file on record holds.
pub(crate) fn server(f: &Fragment) -> Option<&str> {
    match f.sources.as_slice() {
        [source] if source.kind == EntryKind::Mcp && f.locator.is_some() => Some(&source.id),
        _ => None,
    }
}

/// A change of this machine's files, before and after which somebody reads them.
pub(crate) struct Keep<'a> {
    pub released: Released<'a>,
    pub owned: &'a Ownership,
    /// Who reads what once the change is made.
    pub readers: Readers,
    pub read: &'a dyn Fn(&Path) -> Result<Option<NodeState>>,
}

/// What became of the released values, in words, and what could not be done.
#[derive(Default)]
pub(crate) struct Kept {
    /// What is left to the person.
    steps: BTreeSet<String>,
    /// The members a value was taken out of, and what has to be done for them.
    pub taken_back: BTreeMap<(PathBuf, String), Option<String>>,
    /// Files left as they are although something in them was to change.
    pub left: Vec<Left>,
    /// The members the change renders itself.
    planned: BTreeSet<(PathBuf, String)>,
}
pub(crate) struct Left {
    pub path: PathBuf,
    pub error: crate::Error,
    /// A value could not be taken back: whoever is new must not come to read the file.
    pub remains: bool,
    /// What it holds for whom, before the change and after it: (landing, kind, entry).
    pub holds: BTreeSet<(String, EntryKind, String)>,
}

impl Kept {
    /// What was taken back and has to be released again, and what is left to the person.
    pub fn steps(&self) -> Vec<String> {
        let mut all = self.steps.clone();
        all.extend(self.taken_back.values().flatten().cloned());
        all.into_iter().collect()
    }

    /// What was taken out of these members is put back with this change.
    pub fn refilled(&mut self, places: &BTreeSet<(PathBuf, String)>) {
        self.taken_back.retain(|at, _| !places.contains(at));
    }

    /// For a change that cannot go on without the files it does not write.
    pub fn all_written(&self) -> Result<()> {
        self.left.first().map_or(Ok(()), |l| Err(l.error.clone()))
    }

    /// Say that `left` stays as it is, for a change that goes on without it.
    pub fn say_left(&mut self) {
        let said = self.left.iter().map(|l| l.error.message.clone());
        self.steps.extend(said);
    }
}

struct Place {
    path: PathBuf,
    pointer: String,
    server: String,
    readers: BTreeSet<String>,
    /// A landing that takes the connection here: it is released to that one, for all of them.
    taker: String,
}

impl Place {
    /// `why` in front of what to do now.
    fn again(&self, why: &str) -> String {
        let readers: Vec<&str> = self.readers.iter().map(String::as_str).collect();
        format!(
            "连接「{}」写在 {}，{why}；密钥先收回，对落点 {} 的连接「{}」重新放行一次以后 {} 才能用",
            self.server,
            self.path.display(),
            self.taker,
            self.server,
            readers.join("、"),
        )
    }
}

fn taker(f: &Fragment) -> String {
    f.readers.first().cloned().unwrap_or_default()
}

impl Keep<'_> {
    /// Do not replace a live credential with its handle on unrelated applies, and do not leave
    /// one where somebody reads it who was not confirmed to. Run only on the host after shared
    /// planning and ownership checks. A connection that is `moving` always goes back to the
    /// symbolic version first. [`Self::settle`] follows once the change is complete: what else
    /// goes with it decides what is left for a new reader.
    pub fn run(
        &self,
        plans: &[&Plan],
        changes: &mut Changeset,
        moving: &dyn Fn(&EntryKey) -> bool,
    ) -> Result<Kept> {
        let mut kept = Kept::default();
        if self.released.live.released.is_empty() {
            return Ok(kept);
        }
        for op in plans.iter().flat_map(|p| &p.ops) {
            self.planned(op, changes, moving, &mut kept)?;
        }
        Ok(kept)
    }

    /// Take back what the change leaves in a file somebody new comes to read.
    pub fn strangers(&self, changes: &mut Changeset, kept: &mut Kept) -> Result<()> {
        if self.released.live.released.is_empty() {
            return Ok(());
        }
        for (path, records) in self.owned {
            for f in records.iter().filter(|f| f.sha256.is_some()) {
                let at = (path.clone(), f.locator.clone().unwrap_or_default());
                if !kept.planned.contains(&at) {
                    self.unplanned(path, f, changes, kept)?;
                }
            }
        }
        Ok(())
    }

    fn known(&self, reader: &str) -> bool {
        // One that comes here with this change reads the file from now on only.
        self.released.live.landings.contains_key(reader) || !self.readers.has(reader)
    }

    /// A member this change renders.
    fn planned(
        &self,
        op: &PlanOp,
        changes: &mut Changeset,
        moving: &dyn Fn(&EntryKey) -> bool,
        kept: &mut Kept,
    ) -> Result<()> {
        let live = self.released.live;
        let [source] = op.sources.as_slice() else {
            return Ok(());
        };
        if source.kind != EntryKind::Mcp {
            return Ok(());
        }
        let FileOp::StructKey {
            format,
            path,
            pointer,
            ..
        } = &op.op
        else {
            return Ok(());
        };
        let Some(c) = changes.changes.iter_mut().find(|c| &c.path == path) else {
            return Ok(());
        };
        let Some(f) = c
            .fragments
            .iter_mut()
            .find(|f| f.locator.as_ref() == Some(pointer))
        else {
            return Ok(());
        };
        kept.planned.insert((path.clone(), pointer.clone()));
        let raw = transforms::fragment_sha256(&op.op, c.before.as_ref())?;
        let place = Place {
            path: path.clone(),
            pointer: pointer.clone(),
            server: source.id.clone(),
            readers: self.readers.of(path, Some(f)),
            taker: taker(f),
        };
        let (mut has, mut lacks) = (Vec::new(), Vec::new());
        for reader in &place.readers {
            match self.known(reader) && installed(live, reader, op, &raw)? {
                true => has.push(reader.as_str()),
                false => lacks.push(reader.as_str()),
            }
        }
        if has.is_empty() {
            // The connection is another one now: what was released was for the old one.
            let recorded = self.owned.get(path).into_iter().flatten();
            let old = recorded
                .filter(|o| o.locator == f.locator && o.sha256.is_some())
                .find(|o| server(o) == Some(&source.id));
            let Some(old) = old else {
                return Ok(());
            };
            let standing = self.released.standing(path, old, c.before.as_ref())?;
            if standing.is_empty() {
                return Ok(());
            }
            let was = self.released.op(path, old).ok_or_else(pending)?;
            let asks = matches!(&op.op, FileOp::StructKey { value: Some(value), .. }
                if !mcp_codec::find_secret_handles(value).is_empty());
            let why = "它的地址、命令或设置变了，原来的放行不算数";
            return self.taken(&place, &was, c.before.clone(), asks.then_some(why), c, kept);
        }
        let new = |id: &String| moving(&EntryKey::new(id, EntrySlot::Mcp, &source.id));
        let moves = f.readers.iter().any(new);
        if !lacks.is_empty() || moves || f.sources != op.sources {
            let why = match lacks.is_empty() {
                true => "这次的改动涉及它".to_owned(),
                false => stranger(&lacks),
            };
            return self.taken(&place, op, c.before.clone(), Some(&why), c, kept);
        }
        let Some(NodeState::File { content, .. }) = &c.before else {
            return Err(pending());
        };
        let text = |content| std::str::from_utf8(content).map_err(|_| pending());
        let mut restore = private::Op(op.op.clone());
        if let FileOp::StructKey { value, .. } = &mut restore.0 {
            *value = transforms::structured::extract(*format, text(content)?, pointer)?;
        }
        c.after = transforms::materialize(&restore.0, c.after.as_ref())?;
        f.sha256 = raw;
        // Nothing else changes in this file: keep the way the agent spells it.
        if let Some(NodeState::File { content: after, .. }) = &c.after {
            let parse =
                |content| transforms::structured::parse_document(*format, Some(text(content)?));
            if parse(after)? == parse(content)? {
                c.after.clone_from(&c.before);
            }
        }
        Ok(())
    }

    /// A member this change does not render, in a file somebody new may read.
    fn unplanned(
        &self,
        path: &Path,
        f: &Fragment,
        changes: &mut Changeset,
        kept: &mut Kept,
    ) -> Result<()> {
        let Some(server) = server(f) else {
            return Ok(());
        };
        let evidence = |r: &String| self.released.evidence(r, server);
        let Some(first) = f.readers.iter().find_map(evidence) else {
            return Ok(());
        };
        let place = Place {
            path: path.to_owned(),
            pointer: f.locator.clone().unwrap_or_default(),
            server: server.to_owned(),
            readers: self.readers.of(path, Some(f)),
            taker: taker(f),
        };
        let lacks: Vec<&str> = (place.readers.iter())
            .filter(|r| !self.known(r) || evidence(r) != Some(first))
            .map(String::as_str)
            .collect();
        if lacks.is_empty() {
            return Ok(());
        }
        let known = changes.changes.iter().position(|c| c.path == path);
        let node = match known {
            Some(at) => changes.changes[at].before.clone(),
            None => (self.read)(path)?,
        };
        let by_hand = || {
            format!(
                "连接「{server}」写在 {}，里面的内容和 Continuo 写的不一样，可能还有密钥；{}，请自己看一下这个文件",
                path.display(),
                stranger(&lacks)
            )
        };
        let Some(op) = self.released.op(path, f) else {
            kept.steps.insert(by_hand());
            return Ok(());
        };
        if self
            .released
            .standing(path, f, node.as_ref())
            .unwrap_or_default()
            .is_empty()
        {
            // By name, or edited by hand: only the second may hold a value.
            let named = match &op.op {
                FileOp::StructKey {
                    value: Some(value), ..
                } => Some(transforms::structured::canonical_digest(value)?),
                _ => None,
            };
            let now = transforms::fragment_sha256(&op.op, node.as_ref());
            if !now.is_ok_and(|now| now.is_none() || now == named) {
                kept.steps.insert(by_hand());
            }
            return Ok(());
        }
        let at = match known {
            Some(at) => at,
            None => {
                changes.changes.push(FileChange {
                    path: path.to_owned(),
                    before: node.clone(),
                    after: node.clone(),
                    fragments: self.owned.get(path).cloned().unwrap_or_default(),
                });
                changes.changes.len() - 1
            }
        };
        let c = &mut changes.changes[at];
        // Already gone with this change.
        let raw = transforms::fragment_sha256(&op.op, node.as_ref())?;
        if transforms::fragment_sha256(&op.op, c.after.as_ref())? != raw {
            return Ok(());
        }
        let after = c.after.clone();
        c.after = match transforms::materialize(&op.op, after.as_ref()) {
            Ok(named) => named,
            // The way the file is written does not let anybody take it out.
            Err(e) if Code::Blocked.is(&e) => {
                kept.left.push(Left {
                    path: path.to_owned(),
                    error: e,
                    remains: true,
                    holds: BTreeSet::new(),
                });
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let now = transforms::fragment_sha256(&op.op, c.after.as_ref())?;
        let mut mine = c.fragments.iter_mut();
        match mine.find(|g| g.locator == f.locator) {
            Some(g) => g.sha256 = now,
            None => c.fragments.push(Fragment {
                sha256: now,
                ..f.clone()
            }),
        }
        self.taken(&place, &op, after, Some(&stranger(&lacks)), c, kept)
    }

    /// `changes` restores older bytes and leaves the landings `after` has: a secret that is not
    /// in a file now does not come back with them, whoever it was released to then.
    pub fn restored(
        &self,
        after: &effective::Ledger,
        changes: &mut Changeset,
        kept: &mut Kept,
    ) -> Result<()> {
        let then = Released {
            live: after,
            ..self.released
        };
        for c in &mut changes.changes {
            for n in 0..c.fragments.len() {
                let f = &c.fragments[n];
                let Some(server) = server(f).filter(|_| f.sha256.is_some()) else {
                    continue;
                };
                let evidence = |live: &effective::Ledger| {
                    let mut readers = f.readers.iter();
                    let key = |r| EntryKey::new(r, EntrySlot::Mcp, server).to_string();
                    readers.any(|r| live.released.contains_key(&key(r)))
                };
                if !evidence(after) && !evidence(self.released.live) {
                    continue;
                }
                let place = Place {
                    path: c.path.clone(),
                    pointer: f.locator.clone().unwrap_or_default(),
                    server: server.to_owned(),
                    readers: self.readers.of(&c.path, Some(f)),
                    taker: taker(f),
                };
                let op = then.op(&c.path, f).ok_or_else(pending)?;
                let raw = transforms::fragment_sha256(&op.op, c.after.as_ref())?;
                let was = private::Node(c.after.clone());
                let named = transforms::materialize(&op.op, was.0.as_ref())?;
                let sha256 = transforms::fragment_sha256(&op.op, named.as_ref())?;
                if raw == sha256 || raw == transforms::fragment_sha256(&op.op, c.before.as_ref())? {
                    continue;
                }
                c.after = named;
                c.fragments[n].sha256 = sha256;
                let why = "恢复以前的内容不会把密钥也带回来";
                self.taken(&place, &op, was.0.clone(), Some(why), c, kept)?;
            }
        }
        Ok(())
    }

    /// `c` leaves the name of the secret where `was` holds the value: nothing of it is left in
    /// the bytes that are written (which the writer reads back), and nobody else may read what
    /// is still released in there. `why` asks for a new release.
    fn taken(
        &self,
        place: &Place,
        op: &PlanOp,
        was: Option<NodeState>,
        why: Option<&str>,
        c: &mut FileChange,
        kept: &mut Kept,
    ) -> Result<()> {
        let was = private::Node(was);
        if !gone(&op.op, was.0.as_ref(), c.after.as_ref())? {
            kept.left.push(Left {
                path: place.path.clone(),
                error: remains(&place.path, &place.server),
                remains: true,
                holds: BTreeSet::new(),
            });
            return Ok(());
        }
        if let Some(NodeState::File { mode, .. }) = &mut c.after {
            *mode = 0o600;
        }
        kept.taken_back.insert(
            (place.path.clone(), place.pointer.clone()),
            why.map(|why| place.again(why)),
        );
        Ok(())
    }

    /// A file others may read is not written with a value in it: it stays as it is, and so does
    /// one a value could not be taken out of. `stuck` are the members that were to go and that
    /// the person has to delete.
    pub fn settle(&self, changes: &mut Changeset, kept: &mut Kept, stuck: &[Region]) -> Result<()> {
        self.strangers(changes, kept)?;
        let stays = |(path, at): &&Region| {
            let at = (path.clone(), at.clone().unwrap_or_default());
            !kept.taken_back.contains_key(&at)
        };
        for (path, at) in stuck.iter().filter(stays).collect::<Vec<_>>() {
            let records = self.owned.get(path).into_iter().flatten();
            for f in records.filter(|f| f.sha256.is_some() && &f.locator == at) {
                let node = (self.read)(path)?;
                let standing = self.released.standing(path, f, node.as_ref())?;
                if let Some(server) = server(f).filter(|_| !standing.is_empty()) {
                    kept.steps.insert(format!(
                        "{} 里的连接「{server}」没能拿掉，放行过的密钥还在里面；手工删掉这一条以前，读这个文件的 agent 还能用它",
                        path.display()
                    ));
                }
            }
        }
        let stays = |c: &mut FileChange| {
            c.after.clone_from(&c.before);
            c.fragments = self.owned.get(&c.path).cloned().unwrap_or_default();
        };
        let holds = |c: &FileChange| {
            let before = self.owned.get(&c.path).into_iter().flatten();
            let all = before.chain(&c.fragments);
            all.flat_map(|f| f.readers.iter().map(move |r| (r, f)))
                .flat_map(|(r, f)| {
                    let sources = f.sources.iter();
                    sources.map(move |s| (r.clone(), s.kind, s.id.clone()))
                })
                .collect()
        };
        for c in &mut changes.changes {
            if let Some(left) = kept.left.iter_mut().find(|l| l.path == c.path) {
                left.holds = holds(c);
                stays(c);
                continue;
            }
            let Some(mode) = c.before.as_ref().and_then(NodeState::mode) else {
                continue;
            };
            if mode & 0o077 == 0 || !matches!(c.before, Some(NodeState::File { .. })) {
                continue;
            }
            let records = self.owned.get(&c.path).into_iter().flatten();
            let mut released = Vec::new();
            for f in records.filter(|f| f.sha256.is_some()) {
                let standing = self.released.standing(&c.path, f, c.after.as_ref());
                if !standing.unwrap_or_default().is_empty() {
                    released.extend(server(f).map(str::to_owned));
                }
            }
            if released.is_empty() {
                continue;
            }
            let step = open_to_others(&c.path, mode, &released);
            if c.is_noop() {
                kept.steps.insert(step);
                continue;
            }
            kept.left.push(Left {
                path: c.path.clone(),
                error: Code::Blocked.err(step).details(json!({
                    "reason": "native_mode",
                    "path": c.path,
                    "mode": format!("{mode:04o}"),
                })),
                remains: false,
                holds: holds(c),
            });
            stays(c);
        }
        let left = &kept.left;
        kept.taken_back
            .retain(|(path, _), _| left.iter().all(|l| &l.path != path));
        Ok(())
    }
}

fn stranger(ids: &[&str]) -> String {
    format!("落点 {} 也要读它，放行密钥时还没有它", ids.join("、"))
}

fn open_to_others(path: &Path, mode: u32, servers: &[String]) -> String {
    let path = path.display();
    format!(
        "{path} 里有放行过的密钥（连接「{}」），但它的权限是 {mode:04o}，别的账户也能读；这个文件这次不写。先把权限改成 0600（终端里 chmod 600 {path}），再看这些连接要不要重新放行",
        servers.join("」「")
    )
}

pub(super) fn remains(path: &Path, server: &str) -> crate::Error {
    let path_text = path.display();
    Code::Blocked
        .err(format!(
            "收回连接「{server}」的密钥以后，{path_text} 里还找得到它，所以没有写。打开这个文件，把「{server}」这一条里外多出来的那份密钥删掉，再试一次"
        ))
        .details(json!({"reason": "value_remains", "path": path, "entry": server}))
}

/// The values that stand where `named` has the name of a secret.
fn values(named: &Value, raw: &Value, out: &mut Vec<String>) {
    match (named, raw) {
        (Value::String(named), Value::String(raw)) => {
            let mut rest = named.as_str();
            let mut parts = vec![];
            while let Some((literal, tail)) = rest.split_once("${secret:") {
                let Some((_, tail)) = tail.split_once('}') else {
                    break;
                };
                parts.push(literal);
                rest = tail;
            }
            // Nothing stands for a name that is still there.
            if parts.is_empty() || named == raw {
                return;
            }
            parts.push(rest);
            let whole = || vec![raw.clone()];
            let mut found = Vec::new();
            let Some(mut left) = raw.strip_prefix(parts[0]) else {
                return out.extend(whole());
            };
            for (n, next) in parts[1..].iter().enumerate() {
                let end = match (n + 2 == parts.len(), next.is_empty()) {
                    (true, true) => Some(left.len()),
                    (true, false) => left.strip_suffix(next).map(str::len),
                    (false, _) => left.find(next),
                };
                let Some(end) = end else {
                    return out.extend(whole());
                };
                found.push(left[..end].to_owned());
                left = &left[(end + next.len()).min(left.len())..];
            }
            out.extend(found);
        }
        (Value::Object(named), Value::Object(raw)) => {
            for (key, value) in named {
                if let Some(raw) = raw.get(key) {
                    values(value, raw, out);
                }
            }
        }
        (Value::Array(named), Value::Array(raw)) => {
            for (value, raw) in named.iter().zip(raw) {
                values(value, raw, out);
            }
        }
        _ => {}
    }
}

/// How often `value` stands in the strings of `node`.
fn times(node: &Value, value: &str) -> usize {
    match node {
        Value::String(text) => text.matches(value).count(),
        Value::Array(items) => items.iter().map(|v| times(v, value)).sum(),
        Value::Object(map) => map.values().map(|v| times(v, value)).sum(),
        _ => 0,
    }
}

/// Whether the values `was` holds where `op` has names are not in `now`, wherever in the text:
/// also not in a second member of the same name, which nobody reads and everybody can see, nor
/// in a comment. What the same value stands for in other connections does not count.
pub(super) fn gone(op: &FileOp, was: Option<&NodeState>, now: Option<&NodeState>) -> Result<bool> {
    let FileOp::StructKey {
        format,
        pointer,
        value: Some(named),
        ..
    } = op
    else {
        return Ok(true);
    };
    let text = |node: Option<&NodeState>| match node {
        Some(NodeState::File { content, .. }) => {
            String::from_utf8(content.clone()).map_err(|_| pending())
        }
        _ => Ok(String::new()),
    };
    let was = zeroize::Zeroizing::new(text(was)?);
    let now = zeroize::Zeroizing::new(text(now)?);
    let raw = transforms::structured::extract(*format, &was, pointer)?;
    let Some(raw) = raw.map(private::Json) else {
        return Ok(true);
    };
    let mut found = Vec::new();
    values(named, &raw.0, &mut found);
    let found = zeroize::Zeroizing::new(found);
    Ok(found.iter().filter(|v| !v.is_empty()).all(|value| {
        let there = |text: &str| text.matches(value.as_str()).count();
        there(&now) <= there(&was).saturating_sub(times(&raw.0, value))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::contract::StructFormat;

    #[test]
    fn a_value_is_gone_only_when_no_copy_of_it_is_left() {
        let op = FileOp::StructKey {
            path: PathBuf::from("/x"),
            format: StructFormat::Yaml,
            pointer: "/m/press".into(),
            value: Some(
                json!({"url": "https://a.invalid/?a=${secret:one}&b=${secret:two}",
                "headers": {"A": "Bearer ${secret:one}", "B": "plain"}}),
            ),
        };
        let node = |text: &str| Some(NodeState::file(text));
        let member = |one: &str| {
            format!("  press:\n    url: https://a.invalid/?a={one}&b=TWO\n    headers: {{A: Bearer {one}, B: plain}}\n")
        };
        let was = format!("m:\n{}  own: {{A: ONE}}\n", member("ONE"));
        let named = "m:\n  press: {A: '${secret:one}'}\n";
        let check = |now: String| gone(&op, node(&was).as_ref(), node(&now).as_ref()).unwrap();
        assert!(check(format!("{named}  own: {{A: ONE}}\n")));
        assert!(check("m: {}\n".into()));
        for left in ["  own: {A: ONE, B: ONE}\n", "  own: {A: ONE}\n# TWO\n"] {
            assert!(!check(format!("{named}{left}")), "{left}");
        }
        assert!(!check(was.clone()));
        // Nothing was there.
        assert!(gone(&op, node("k: 1\n").as_ref(), node("k: ONE\n").as_ref()).unwrap());
    }

    #[test]
    fn values_are_what_stands_where_a_name_stood() {
        let of = |named: &str, raw: &str| {
            let mut out = Vec::new();
            values(&json!(named), &json!(raw), &mut out);
            out
        };
        assert_eq!(of("Bearer ${secret:a}", "Bearer x y"), ["x y"]);
        assert_eq!(of("${secret:a}", "x"), ["x"]);
        assert_eq!(of("?a=${secret:a}&b=${secret:b}#", "?a=1&b=2#"), ["1", "2"]);
        assert_eq!(of("plain", "other"), [""; 0]);
        assert_eq!(of("Bearer ${secret:a}", "Bearer ${secret:a}"), [""; 0]);
        // Not in the way it was written: all of it may be the value.
        assert_eq!(of("Bearer ${secret:a}", "Basic x"), ["Basic x"]);
    }
}
