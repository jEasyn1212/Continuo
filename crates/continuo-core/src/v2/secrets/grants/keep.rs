//! Who reads what is released, and what happens to a released value when something else is
//! written: it stays, or it is taken back. A value stays only while everybody who reads its
//! file was confirmed to; the same list of readers is shown, recorded, listed and compared.
use super::*;
use crate::v2::{
    adapter::planner::retire::Region,
    contract::{EntryKind, FieldRule, LocalPaths, Ownership, Plan, Receipt},
};
use std::cell::OnceCell;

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

/// What was released and never taken back, and what this machine wrote last, to compare a file
/// with.
pub(crate) struct Released<'a> {
    live: &'a effective::Ledger,
    host: &'a AdapterHost,
    pub(super) paths: &'a LocalPaths,
    receipts: OnceCell<Vec<Receipt>>,
}

impl<'a> Released<'a> {
    pub fn new(live: &'a effective::Ledger, host: &'a AdapterHost, paths: &'a LocalPaths) -> Self {
        Self {
            live,
            host,
            paths,
            receipts: OnceCell::new(),
        }
    }

    /// Oldest first.
    pub(super) fn receipts(&self) -> &[Receipt] {
        let read = || Writer::new(self.paths).receipts().unwrap_or_default();
        self.receipts.get_or_init(read)
    }

    /// The members of `owned`, and of what the person took out of Continuo's hands, that a
    /// value may still stand in.
    pub fn places(&self, owned: &Ownership) -> Vec<(PathBuf, Fragment)> {
        if self.live.released.is_empty() {
            return Vec::new();
        }
        let ours = (owned.iter()).flat_map(|(path, all)| all.iter().map(move |f| (path, f)));
        let ours = ours.map(|(path, f)| (path.clone(), f.clone()));
        let gone = crate::v2::drift::unmanaged(self.receipts()).into_iter();
        let gone = gone.map(|((path, _), f)| (path, Fragment { sha256: None, ..f }));
        ours.chain(gone).filter(|(_, f)| self.has(f)).collect()
    }

    /// Whether the value released for a connection may still be in a file once `changes` are
    /// made: then it stays on record, although its landing has nothing to do with it any more.
    pub fn lingers(
        &self,
        key: &str,
        owned: &Ownership,
        changes: &Changeset,
        read: &dyn Fn(&Path) -> Result<Option<NodeState>>,
    ) -> bool {
        let mut places = self.places(owned).into_iter();
        places.any(|(path, f)| {
            let mine = connection(&f).is_some_and(|server| {
                let mut keys = f.readers.iter().map(|r| released_as(r, &server));
                keys.any(|k| k == key)
            });
            let node = || match changes.changes.iter().find(|c| c.path == path) {
                Some(c) => Ok(c.after.clone()),
                None => read(&path),
            };
            mine && !matches!(self.found(&path, &f, &node()), Found::Nothing)
        })
    }

    pub(super) fn evidence(&self, reader: &str, server: &str) -> Option<&String> {
        self.live.released.get(&released_as(reader, server))
    }

    /// The settings of any file a landing reads here, or read before it left.
    pub(super) fn fields(&self) -> Vec<FieldRule> {
        let here = self.live.landings.values().chain(&self.live.left);
        let scopes = here.filter_map(|l| self.host.scope(&l.instance).ok());
        scopes.flat_map(|s| s.fields).collect()
    }

    /// Something was released for the connection `f` is about, and never taken back.
    pub(super) fn has(&self, f: &Fragment) -> bool {
        let evidence = |server: String| {
            let mut readers = f.readers.iter();
            readers.any(|r| self.evidence(r, &server).is_some())
        };
        connection(f).is_some_and(evidence)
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
        match self.op(path, f).filter(|_| self.has(f)) {
            Some(op) => self.standing_as(&op, f, node),
            None => Ok(vec![]),
        }
    }

    pub(super) fn standing_as(
        &self,
        op: &PlanOp,
        f: &Fragment,
        node: Option<&NodeState>,
    ) -> Result<Vec<String>> {
        let raw = transforms::fragment_sha256(&op.op, node)?;
        let mut out = Vec::new();
        for reader in &f.readers {
            if installed(self.live, reader, op, &raw)? {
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

/// The same, also for a member Continuo gave up, whose record says nothing but where it is.
pub(crate) fn connection(f: &Fragment) -> Option<String> {
    let at = f.locator.as_deref().filter(|_| f.sources.is_empty());
    let segments = at.and_then(|at| transforms::structured::parse_pointer(at).ok());
    match server(f) {
        Some(server) => Some(server.to_owned()),
        None => segments?.pop(),
    }
}

fn released_as(reader: &str, server: &str) -> String {
    EntryKey::new(reader, EntrySlot::Mcp, server).to_string()
}

/// A change of this machine's files, before and after which somebody reads them.
pub(crate) struct Keep<'a> {
    pub released: Released<'a>,
    pub owned: &'a Ownership,
    /// Who reads what once the change is made.
    pub readers: Readers,
    /// The entries that do not follow the library once the change is made.
    pub pins: BTreeSet<EntryKey>,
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
    /// A value could not be taken back.
    pub remains: bool,
    /// Who must not come to read the file while it does; everybody else goes on.
    pub strangers: BTreeSet<String>,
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
    /// Those of them that keep an earlier version of it.
    pinned: Vec<String>,
}

impl Place {
    /// `why` in front of what to do now.
    fn again(&self, why: &str) -> String {
        let readers: Vec<&str> = self.readers.iter().map(String::as_str).collect();
        // Nothing is released for a version the person went back to.
        let first = match self.pinned.is_empty() {
            true => "，".to_owned(),
            false => format!(
                "。它撤销以后停在以前的版本，先让落点 {} 的连接「{}」恢复跟随，再",
                self.pinned.join("、"),
                self.server
            ),
        };
        format!(
            "连接「{}」写在 {}，{why}；密钥先收回{first}对落点 {} 的连接「{}」重新放行一次以后 {} 才能用",
            self.server,
            self.path.display(),
            self.taker,
            self.server,
            readers.join("、"),
        )
    }
}

impl Keep<'_> {
    fn place(&self, path: &Path, f: &Fragment, server: &str) -> Place {
        let pinned = |id: &&String| {
            let key = EntryKey::new(id.as_str(), EntrySlot::Mcp, server);
            self.pins.contains(&key)
        };
        Place {
            path: path.to_owned(),
            pointer: f.locator.clone().unwrap_or_default(),
            server: server.to_owned(),
            readers: self.readers.of(path, Some(f)),
            taker: f.readers.first().cloned().unwrap_or_default(),
            pinned: f.readers.iter().filter(pinned).cloned().collect(),
        }
    }

    /// Those of `ids` that do not read `path` before this change.
    fn arriving(&self, path: &Path, ids: &[&str]) -> BTreeSet<String> {
        let now = Readers::live(self.released.host, self.released.live).of(path, None);
        let new = ids.iter().filter(|id| !now.contains(**id));
        new.map(|id| (*id).to_owned()).collect()
    }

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
        for (path, f) in self.released.places(self.owned) {
            let at = (path.clone(), f.locator.clone().unwrap_or_default());
            if !kept.planned.contains(&at) {
                self.unplanned(&path, &f, changes, kept)?;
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
        let place = self.place(path, f, &source.id);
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
        let Some(server) = connection(f) else {
            return Ok(());
        };
        let server = server.as_str();
        let evidence = |r: &String| self.released.evidence(r, server);
        let Some(first) = f.readers.iter().find_map(evidence) else {
            return Ok(());
        };
        let place = self.place(path, f, server);
        let lacks: Vec<&str> = (place.readers.iter())
            .filter(|r| !self.known(r) || evidence(r) != Some(first))
            .map(String::as_str)
            .collect();
        if lacks.is_empty() {
            return Ok(());
        }
        let known = changes.changes.iter().position(|c| c.path == path);
        let node = match known {
            Some(at) => Ok(changes.changes[at].before.clone()),
            None => (self.read)(path),
        };
        // It stays where it is: whoever is new waits outside, the others lose nothing.
        let stuck = |error: crate::Error, kept: &mut Kept| {
            let strangers = self.arriving(path, &lacks);
            if strangers.is_empty() {
                kept.steps.insert(error.message);
                return;
            }
            let ids: Vec<&str> = strangers.iter().map(String::as_str).collect();
            let message = format!(
                "落点 {} 也要读 {}，放行密钥时还没有它，所以先不让它加进来。{}",
                ids.join("、"),
                path.display(),
                error.message
            );
            kept.left.push(Left {
                path: path.to_owned(),
                error: Code::Blocked
                    .err(message)
                    .details(error.details.unwrap_or_default()),
                remains: true,
                strangers,
                holds: BTreeSet::new(),
            });
        };
        match self.released.found(path, f, &node) {
            Found::Nothing => return Ok(()),
            Found::Unsure(unsure) => {
                stuck(unsure.error(), kept);
                return Ok(());
            }
            Found::Standing(_) => {}
        }
        let (Some(op), Ok(node)) = (self.released.op(path, f), node) else {
            return Ok(());
        };
        let raw = transforms::fragment_sha256(&op.op, node.as_ref())?;
        let after = match known {
            Some(at) => changes.changes[at].after.clone(),
            None => node.clone(),
        };
        // Already gone with this change.
        if transforms::fragment_sha256(&op.op, after.as_ref())? != raw {
            return Ok(());
        }
        let named = match transforms::materialize(&op.op, after.as_ref()) {
            Ok(named) => named,
            // The way the file is written does not let anybody take it out.
            Err(e) if Code::Blocked.is(&e) => {
                stuck(e, kept);
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if let Some(lines) = leftover(&op.op, after.as_ref(), named.as_ref())? {
            stuck(remains(path, server, &lines), kept);
            return Ok(());
        }
        let at = match known {
            Some(at) => at,
            None => {
                changes.changes.push(FileChange {
                    path: path.to_owned(),
                    before: node.clone(),
                    after: node,
                    fragments: self.owned.get(path).cloned().unwrap_or_default(),
                });
                changes.changes.len() - 1
            }
        };
        let c = &mut changes.changes[at];
        c.after = named;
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
        let then = Released::new(after, self.released.host, self.released.paths);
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
                let place = self.place(&c.path, f, server);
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
        if let Some(lines) = leftover(&op.op, was.0.as_ref(), c.after.as_ref())? {
            let readers: Vec<&str> = place.readers.iter().map(String::as_str).collect();
            kept.left.push(Left {
                path: place.path.clone(),
                error: remains(&place.path, &place.server, &lines),
                remains: true,
                strangers: self.arriving(&place.path, &readers),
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
                let there = match self.released.found(path, f, &(self.read)(path)) {
                    Found::Nothing => continue,
                    Found::Standing(_) => "放行过的密钥还在里面",
                    Found::Unsure(_) => "里面可能还有放行过的密钥",
                };
                kept.steps.insert(format!(
                    "{} 里的连接「{}」没能拿掉，{there}；手工删掉这一条以前，读这个文件的 agent 还能用它",
                    path.display(),
                    server(f).unwrap_or_default()
                ));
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
                let after = Ok(c.after.clone());
                if !matches!(self.released.found(&c.path, f, &after), Found::Nothing) {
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
                strangers: BTreeSet::new(),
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
        "{path} 里有（或可能有）放行过的密钥（连接「{}」），但它的权限是 {mode:04o}，别的账户也能读；这个文件这次不写。先把权限改成 0600（终端里 chmod 600 {path}），再看这些连接要不要重新放行",
        servers.join("」「")
    )
}

pub(super) fn remains(path: &Path, server: &str, lines: &[usize]) -> crate::Error {
    let at = match lines.is_empty() {
        true => "别的地方".to_owned(),
        false => format!("第 {} 行", found::numbers(lines)),
    };
    let path_text = path.display();
    Code::Blocked
        .err(format!(
            "连接「{server}」的密钥收不回来：{path_text} {at}另有一份同样的内容，所以没有写。打开这个文件，把那一份删掉，再试一次"
        ))
        .details(json!({
            "reason": "value_remains", "path": path, "entry": server, "lines": lines,
        }))
}

/// The values that stand where `named` has the name of a secret, each with that name; without
/// one when the text around it is not what it was.
pub(super) fn values(named: &Value, raw: &Value, out: &mut Vec<(String, String)>) {
    match (named, raw) {
        (Value::String(named), Value::String(raw)) => {
            let mut rest = named.as_str();
            let (mut parts, mut names) = (vec![], vec![]);
            while let Some((literal, tail)) = rest.split_once("${secret:") {
                let Some((name, tail)) = tail.split_once('}') else {
                    break;
                };
                names.push(name.to_owned());
                parts.push(literal);
                rest = tail;
            }
            // Nothing stands for a name that is still there.
            if parts.is_empty() || named == raw {
                return;
            }
            parts.push(rest);
            let whole = || vec![(String::new(), raw.clone())];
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
                found.push((names[n].clone(), left[..end].to_owned()));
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
pub(super) fn times(node: &Value, value: &str) -> usize {
    match node {
        Value::String(text) => text.matches(value).count(),
        Value::Array(items) => items.iter().map(|v| times(v, value)).sum(),
        Value::Object(map) => map.values().map(|v| times(v, value)).sum(),
        _ => 0,
    }
}

/// The lines of `was` in which a value would still stand after `now` is written, of those `was`
/// holds where `op` has names; `None` when none of them does. A second member of the same name,
/// which nobody reads and everybody can see, and a comment count; what the same value stands
/// for in other settings does not.
pub(super) fn leftover(
    op: &FileOp,
    was: Option<&NodeState>,
    now: Option<&NodeState>,
) -> Result<Option<Vec<usize>>> {
    let FileOp::StructKey {
        format,
        pointer,
        value: Some(named),
        ..
    } = op
    else {
        return Ok(None);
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
        return Ok(None);
    };
    let file = private::Json(transforms::structured::parse_document(*format, Some(&now))?);
    let mut found = Vec::new();
    values(named, &raw.0, &mut found);
    let found = private::Pairs(found);
    let there = |text: &str, value: &str| text.matches(value).count();
    let left = found.0.iter().filter(|(_, value)| {
        !value.is_empty() && {
            let now = there(&now, value);
            now > there(&was, value).saturating_sub(times(&raw.0, value))
                || now > times(&file.0, value)
        }
    });
    let mut out = None;
    for (_, value) in left {
        let same = |n: &usize| {
            let line = was.lines().nth(n - 1).unwrap_or_default();
            now.lines().any(|other| other == line)
        };
        let lines = found::lines_of(&was, value);
        let all: &mut BTreeSet<usize> = out.get_or_insert_default();
        all.extend(lines.into_iter().filter(same));
    }
    Ok(out.map(|lines| lines.into_iter().collect()))
}

/// Whether one of the values `was` holds where `op` has names is in `now` all the same, in
/// another setting.
pub(super) fn elsewhere(
    op: &FileOp,
    was: Option<&NodeState>,
    now: Option<&NodeState>,
) -> Result<bool> {
    let FileOp::StructKey {
        format,
        pointer,
        value: Some(named),
        ..
    } = op
    else {
        return Ok(false);
    };
    let (Some(NodeState::File { content: was, .. }), Some(NodeState::File { content: now, .. })) =
        (was, now)
    else {
        return Ok(false);
    };
    let text = |content| std::str::from_utf8(content).map_err(|_| pending());
    let raw = transforms::structured::extract(*format, text(was)?, pointer)?;
    let mut found = Vec::new();
    if let Some(raw) = raw.map(private::Json) {
        values(named, &raw.0, &mut found);
    }
    let (found, now) = (private::Pairs(found), text(now)?);
    let mut found = found.0.iter().filter(|(_, value)| !value.is_empty());
    Ok(found.any(|(_, value)| now.contains(value.as_str())))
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
        let check =
            |was: &str, now: &str| leftover(&op, node(was).as_ref(), node(now).as_ref()).unwrap();
        let own = format!("{named}  own: {{A: ONE}}\n");
        assert_eq!(check(&was, &own), None);
        assert_eq!(check(&was, "m: {}\n"), None);
        for left in ["  own: {A: ONE, B: ONE}\n", "  own: {A: ONE}\n# TWO\n"] {
            assert!(check(&was, &format!("{named}{left}")).is_some(), "{left}");
        }
        assert_eq!(check(&was, &was), Some(vec![3, 4, 5]));
        // A copy nobody reads is named by its line, also when it was there before.
        let noted = format!("{was}# ONE\n");
        assert_eq!(check(&noted, &format!("{own}# ONE\n")), Some(vec![5, 6]));
        // Nothing was there.
        assert_eq!(check("k: 1\n", "k: ONE\n"), None);
    }

    #[test]
    fn values_are_what_stands_where_a_name_stood() {
        let of = |named: &str, raw: &str| {
            let mut out = Vec::new();
            values(&json!(named), &json!(raw), &mut out);
            let all = out.iter().map(|(name, value)| format!("{name}={value}"));
            all.collect::<Vec<_>>()
        };
        assert_eq!(of("Bearer ${secret:a}", "Bearer x y"), ["a=x y"]);
        assert_eq!(of("${secret:a}", "x"), ["a=x"]);
        let two = of("?a=${secret:a}&b=${secret:b}#", "?a=1&b=2#");
        assert_eq!(two, ["a=1", "b=2"]);
        assert_eq!(of("plain", "other"), [""; 0]);
        assert_eq!(of("Bearer ${secret:a}", "Bearer ${secret:a}"), [""; 0]);
        // Not in the way it was written: all of it may be the value.
        assert_eq!(of("Bearer ${secret:a}", "Basic x"), ["=Basic x"]);
    }
}
