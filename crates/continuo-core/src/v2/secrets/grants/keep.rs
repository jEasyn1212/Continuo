//! Who reads what is released, and what happens to a released value when something else is
//! written: it stays, or it is taken back. A value stays only while everybody who reads its
//! file was confirmed to; the same list of readers is shown, recorded, listed and compared.
use super::*;
use crate::v2::{
    adapter::planner::retire::Region,
    contract::{paths::physical_path, EntryKind, FieldRule, LocalPaths, Ownership, Plan, Receipt},
};
use found::{longer, numbers, perhaps, vague, Apart, Rest, WHOSE};
use known::{member, Known, Library};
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
    pub(super) live: &'a effective::Ledger,
    host: &'a AdapterHost,
    pub(super) paths: &'a LocalPaths,
    /// The machine, where its library may be opened.
    pub(super) env: Option<&'a ServiceEnv>,
    receipts: OnceCell<Vec<Receipt>>,
    fields: OnceCell<Vec<FieldRule>>,
    here: OnceCell<Vec<(PathBuf, Fragment)>>,
    /// Opened once: each time asks for the key of this device.
    pub(super) library: OnceCell<Option<Library<'a>>>,
    /// By file and member.
    pub(super) known: RefCell<BTreeMap<(PathBuf, Option<String>), Rc<Known>>>,
    /// By file ([`Self::strays`]).
    pub(super) strays: RefCell<BTreeMap<PathBuf, BTreeSet<String>>>,
}

impl<'a> Released<'a> {
    pub fn new(
        live: &'a effective::Ledger,
        host: &'a AdapterHost,
        paths: &'a LocalPaths,
        env: Option<&'a ServiceEnv>,
    ) -> Self {
        Self {
            live,
            host,
            paths,
            env,
            receipts: OnceCell::new(),
            fields: OnceCell::new(),
            here: OnceCell::new(),
            library: OnceCell::new(),
            known: RefCell::default(),
            strays: RefCell::default(),
        }
    }

    /// Oldest first.
    pub(super) fn receipts(&self) -> &[Receipt] {
        let read = || Writer::new(self.paths).receipts().unwrap_or_default();
        self.receipts.get_or_init(read)
    }

    /// The members of `owned` that a value may still stand in, and those Continuo once had a
    /// connection in with a release on record: a value may be there however it was given up.
    /// The last of them have no digest.
    pub fn places(&self, owned: &Ownership) -> Vec<(PathBuf, Fragment)> {
        if self.live.nothing_released() {
            return Vec::new();
        }
        let mut out = BTreeMap::new();
        let mut note = |path: &PathBuf, f: &Fragment, sha256: Option<String>| {
            if self.has(path, f) {
                let at = (path.clone(), f.locator.clone());
                let f = f.clone();
                out.insert(at, Fragment { sha256, ..f });
            }
        };
        for entry in self.receipts().iter().flat_map(|r| &r.entries) {
            for f in entry.fragments.iter().filter(|f| f.sha256.is_some()) {
                note(&entry.path, f, None);
            }
        }
        for (path, all) in owned {
            for f in all.iter().filter(|f| f.sha256.is_some()) {
                note(path, f, f.sha256.clone());
            }
        }
        // A file may have been given another name since something was released into it.
        let files = self.fields().iter().map(|field| &field.path);
        let files: BTreeSet<&PathBuf> = files
            .chain(
                self.live
                    .released_secrets
                    .iter()
                    .flatten()
                    .map(|trace| &trace.at),
            )
            .collect();
        for path in files {
            let Some(f) = self.bearer(path) else {
                continue;
            };
            let known = |(p, at): &(PathBuf, Option<String>)| {
                *at == f.locator && (p == path || physical_path(p) == physical_path(path))
            };
            if !out.keys().any(known) {
                out.insert((path.clone(), f.locator.clone()), f);
            }
        }
        let out = out.into_iter();
        out.map(|((path, _), f)| (path, f)).collect()
    }

    /// [`Self::places`] by what this machine recorded last.
    pub(super) fn here(&self) -> &[(PathBuf, Fragment)] {
        self.here.get_or_init(|| {
            let owned = Writer::new(self.paths).ownership().unwrap_or_default();
            self.places(&owned)
        })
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
            mine && !matches!(self.found(&path, &f, &node()), Found::Nothing(_))
        })
    }

    pub(super) fn evidence(&self, reader: &str, server: &str) -> Option<&String> {
        self.live.released.get(&released_as(reader, server))
    }

    /// The settings of any file a landing reads here, or read before it left.
    pub(super) fn fields(&self) -> &[FieldRule] {
        self.fields.get_or_init(|| {
            let here = self.live.landings.values().chain(&self.live.left);
            let scopes = here.filter_map(|l| self.host.scope(&l.instance).ok());
            scopes.flat_map(|s| s.fields).collect()
        })
    }

    /// Something was released into the file at `path`, and `f` is the connection that answers for
    /// it: the one it was released for, or the last of the file when no other does.
    pub fn has(&self, path: &Path, f: &Fragment) -> bool {
        self.evident(f) || self.bears(path, f)
    }

    /// Something was released for the connection `f` is about, and never taken back.
    pub(crate) fn evident(&self, f: &Fragment) -> bool {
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
        match self.op(path, f).filter(|_| self.evident(f)) {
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

pub(super) fn released_as(reader: &str, server: &str) -> String {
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
    /// Where a value is or was, and who comes to read the file now: they are told what of it
    /// is the person's own.
    watch: BTreeMap<(PathBuf, String), (Fragment, BTreeSet<String>)>,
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
    /// Those of them that read the file once the change is made.
    here: BTreeSet<String>,
    /// A landing that takes the connection here: it is released to that one, for all of them.
    taker: String,
    /// Those of them that keep an earlier version of it.
    pinned: Vec<String>,
}

impl Place {
    /// `why` in front of what to do now.
    fn again(&self, why: &str) -> String {
        let readers: Vec<&str> = self.here.iter().map(String::as_str).collect();
        // Nothing is released for a version the person went back to.
        let first = match self.pinned.is_empty() {
            true => "，".to_owned(),
            false => format!(
                "。它撤回后停在以前的版本，先让配置 {} 的连接「{}」重新跟着更新。然后",
                self.pinned.join("、"),
                self.server
            ),
        };
        format!(
            "连接「{}」写在 {}，{why}；密钥先收回{first}给配置 {} 的连接「{}」再允许一次，{} 才能用",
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
        let here = self.readers.of(path, None);
        let mut takers = f.readers.iter();
        let taker = takers.find(|id| here.contains(*id)).or(f.readers.first());
        Place {
            path: path.to_owned(),
            pointer: f.locator.clone().unwrap_or_default(),
            server: server.to_owned(),
            readers: self.readers.of(path, Some(f)),
            here,
            taker: taker.cloned().unwrap_or_default(),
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
        if self.released.live.nothing_released() {
            return Ok(kept);
        }
        for op in plans.iter().flat_map(|p| &p.ops) {
            self.planned(op, changes, moving, &mut kept)?;
        }
        Ok(kept)
    }

    /// Take back what the change leaves in a file somebody new comes to read.
    pub fn strangers(&self, changes: &mut Changeset, kept: &mut Kept) -> Result<()> {
        if self.released.live.nothing_released() {
            return Ok(());
        }
        let mut places = self.released.places(self.owned);
        // What somebody comes to read may be one of those files under another name.
        let known: BTreeSet<PathBuf> = places.iter().map(|(path, _)| path.clone()).collect();
        let files: BTreeSet<&PathBuf> = self.readers.0.iter().flat_map(|(_, all)| all).collect();
        for path in files.into_iter().filter(|path| !known.contains(*path)) {
            places.extend(self.released.bearer(path).map(|f| (path.clone(), f)));
        }
        for (path, f) in places {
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
        let at = (path.clone(), pointer.clone());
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
            // It is not what was written: [`Self::strangers`] looks what is left of it.
            if standing.is_empty() {
                return Ok(());
            }
            kept.planned.insert(at);
            let was = self.released.op(path, old).ok_or_else(pending)?;
            let asks = matches!(&op.op, FileOp::StructKey { value: Some(value), .. }
                if !mcp_codec::find_secret_handles(value).is_empty());
            let why = "它的地址、命令或设置变了，原来的许可已失效";
            let why = asks.then_some(why);
            return self.taken(&place, old, &was, c.before.clone(), why, c, kept);
        }
        kept.planned.insert(at);
        let new = |id: &String| moving(&EntryKey::new(id, EntrySlot::Mcp, &source.id));
        let moves = f.readers.iter().any(new);
        if !lacks.is_empty() || moves || f.sources != op.sources {
            let why = match lacks.is_empty() {
                true => "这次的改动涉及它".to_owned(),
                false => stranger(&lacks),
            };
            let f = f.clone();
            return self.taken(&place, &f, op, c.before.clone(), Some(&why), c, kept);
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
        let first = f.readers.iter().find_map(evidence);
        if first.is_none() && !self.released.bears(path, f) {
            return Ok(());
        }
        let place = self.place(path, f, server);
        let lacks: Vec<&str> = (place.readers.iter())
            .filter(|r| first.is_none() || !self.known(r) || evidence(r) != first)
            .map(String::as_str)
            .collect();
        if lacks.is_empty() {
            return Ok(());
        }
        let arriving = self.arriving(path, &lacks);
        if !arriving.is_empty() {
            let at = (path.to_owned(), place.pointer.clone());
            kept.watch.insert(at, (f.clone(), arriving));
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
                "配置 {} 也要读 {}，上次允许用密钥时还没有它，所以先不让它加进来。{}",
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
        // No connection there has a release: what the change takes out is gone.
        let then = known.filter(|_| first.is_none());
        let then = then.map(|at| Ok(changes.changes[at].after.clone()));
        match self.released.found(path, f, then.as_ref().unwrap_or(&node)) {
            Found::Nothing(_) => return Ok(()),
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
        let more = [(&op.op, node.as_ref())];
        let rest = |after: Option<&NodeState>| {
            let rest = self.released.rest(path, f, node.as_ref(), after, &more);
            (!rest.lines.is_empty() || rest.closed).then(|| remains(path, server, &rest))
        };
        // Already gone with this change, but for what stands beside it.
        if transforms::fragment_sha256(&op.op, after.as_ref())? != raw {
            if let Some(e) = rest(after.as_ref()) {
                stuck(e, kept);
            }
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
        if let Some(e) = rest(named.as_ref()) {
            stuck(e, kept);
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
        self.taken(&place, f, &op, after, Some(&stranger(&lacks)), c, kept)
    }

    /// `changes` restores older bytes and leaves the landings `after` has: a secret that is not
    /// in a file now does not come back with them, whoever it was released to then.
    pub fn restored(
        &self,
        after: &effective::Ledger,
        changes: &mut Changeset,
        kept: &mut Kept,
    ) -> Result<()> {
        let Released {
            host, paths, env, ..
        } = self.released;
        let then = Released::new(after, host, paths, env);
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
                let f = c.fragments[n].clone();
                self.taken(&place, &f, &op, was.0.clone(), Some(why), c, kept)?;
            }
        }
        Ok(())
    }

    /// `c` leaves the name of the secret where `was` holds the value: nothing of it is left in
    /// the bytes that are written (which the writer reads back), and nobody else may read what
    /// is still released in there. `why` asks for a new release.
    #[allow(clippy::too_many_arguments)]
    fn taken(
        &self,
        place: &Place,
        f: &Fragment,
        op: &PlanOp,
        was: Option<NodeState>,
        why: Option<&str>,
        c: &mut FileChange,
        kept: &mut Kept,
    ) -> Result<()> {
        let was = private::Node(was);
        let more = [(&op.op, was.0.as_ref()), (&op.op, c.before.as_ref())];
        let (now, after) = (c.before.as_ref(), c.after.as_ref());
        let rest = self.released.rest(&place.path, f, now, after, &more);
        let readers: Vec<&str> = place.readers.iter().map(String::as_str).collect();
        let arriving = self.arriving(&place.path, &readers);
        // Who reads the file already loses nothing by what nobody can look for.
        if !rest.lines.is_empty() || rest.closed && !arriving.is_empty() {
            kept.left.push(Left {
                path: place.path.clone(),
                error: remains(&place.path, &place.server, &rest),
                remains: true,
                strangers: arriving,
                holds: BTreeSet::new(),
            });
            return Ok(());
        }
        if !arriving.is_empty() {
            let at = (place.path.clone(), place.pointer.clone());
            kept.watch.insert(at, (f.clone(), arriving));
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
                    Found::Nothing(_) => continue,
                    Found::Standing(_) => "允许使用的密钥还在里面",
                    Found::Unsure(_) => "里面可能还有允许使用的密钥",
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
                if !matches!(self.released.found(&c.path, f, &after), Found::Nothing(_)) {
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
        self.tell(changes, kept);
        Ok(())
    }

    /// A connection goes with the change, and what was copied out of it stays.
    fn copies(&self, changes: &Changeset, kept: &mut Kept) {
        for (path, f) in self.released.places(self.owned) {
            let change = changes.changes.iter().find(|c| c.path == path);
            let (Some(c), Some(server)) = (change, connection(&f)) else {
                continue;
            };
            let Some((format, at)) = self.released.shape(&path, &f) else {
                continue;
            };
            let there = |node: &Option<NodeState>| member(format, &at, node.as_ref()).is_some();
            if !there(&c.before) || there(&c.after) {
                continue;
            }
            let (now, after) = (c.before.as_ref(), c.after.as_ref());
            let rest = self.released.rest(&path, &f, now, after, &[]);
            if !rest.lines.is_empty() {
                kept.steps.insert(format!(
                    "连接「{server}」从 {} 拿掉以后，它的密钥还在里面：{}",
                    path.display(),
                    copies(&rest)
                ));
            }
        }
    }

    /// Whoever comes to read a file reads what the person has there themselves, too.
    pub fn tell(&self, changes: &Changeset, kept: &mut Kept) {
        self.copies(changes, kept);
        let mut all: BTreeMap<_, BTreeSet<String>> = BTreeMap::new();
        for ((path, _), (f, ids)) in &kept.watch {
            if kept.left.iter().any(|l| &l.path == path) {
                continue;
            }
            let after = match changes.changes.iter().find(|c| &c.path == path) {
                Some(c) => Ok(c.after.clone()),
                None => (self.read)(path),
            };
            let Ok(after) = after.map(private::Node) else {
                continue;
            };
            let Apart { own, .. } = self
                .released
                .rest(path, f, None, after.0.as_ref(), &[])
                .apart;
            if !own.is_empty() {
                let servers = all.entry((path, ids, own)).or_default();
                servers.extend(connection(f));
            }
        }
        for ((path, ids, own), servers) in all {
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            let servers: Vec<String> = servers.into_iter().collect();
            kept.steps.insert(format!(
                "{} 第 {} 行还有和连接「{}」的密钥同样的内容，允许使用密钥以前就在那里，是你自己的，所以不动；配置 {} 也读得到",
                path.display(),
                numbers(&own),
                servers.join("」「"),
                ids.join("、")
            ));
        }
    }
}

fn stranger(ids: &[&str]) -> String {
    format!("配置 {} 也要读它，上次允许用密钥时还没有它", ids.join("、"))
}

fn open_to_others(path: &Path, mode: u32, servers: &[String]) -> String {
    let path = path.display();
    format!(
        "{path} 里有（或可能有）允许使用的密钥（连接「{}」），但它的权限是 {mode:04o}，别的账户也能读；这个文件这次不写。先把权限改成 0600（终端里 chmod 600 {path}），再看这些连接要不要再允许一次",
        servers.join("」「")
    )
}

/// The value stands in lines only the person can change, which `lines` names.
pub(super) const REMAINS: &str = "value_remains";
/// The value is too much like other text to be released.
pub(super) const COMMON: &str = "secret_too_common";

/// `e` tells the person what to change about a value.
pub(super) fn says_what(e: &crate::Error) -> bool {
    let details = e.details.as_ref();
    details.is_some_and(|d| d["reason"] == REMAINS || d["reason"] == COMMON)
}

/// Why the value of `server` is not taken out, or why nobody can say that it is.
pub(super) fn remains(path: &Path, server: &str, rest: &Rest) -> crate::Error {
    let file = path.display();
    let details = json!({
        "reason": REMAINS, "path": path, "entry": server, "lines": rest.lines,
    });
    if rest.lines.is_empty() {
        return Code::Blocked
            .err(format!(
                "连接「{server}」写在 {file}。{CLOSED}。等能解开了再试一次；或者自己打开这个文件，确认没有以后取消密钥使用许可（命令行是 secret.revoke）"
            ))
            .details(details);
    }
    let first = rest.first.as_ref();
    let first = first.map_or(String::new(), |other| format!("；或者先收回「{other}」"));
    Code::Blocked
        .err(format!(
            "连接「{server}」的密钥收不回来，所以没有写 {file}：{}，再试一次{first}",
            copies(rest)
        ))
        .details(details)
}

/// Where else the value stands, and what to do about it.
fn copies(rest: &Rest) -> String {
    let theirs: BTreeSet<usize> = rest.longer.values().flatten().copied().collect();
    let extra = rest.lines.iter().copied().filter(|l| !theirs.contains(l));
    let (own, extra): (BTreeSet<usize>, BTreeSet<usize>) =
        extra.partition(|line| rest.back.contains(line));
    let (unclear, extra): (BTreeSet<usize>, BTreeSet<usize>) =
        (extra.into_iter()).partition(|line| rest.vague.contains(line));
    let mut said = longer(&rest.longer);
    said.extend(vague(&unclear));
    if !extra.is_empty() {
        said.push(format!(
            "第 {} 行另有一份同样的内容，打开这个文件，把那一份删掉",
            numbers(&extra)
        ));
    }
    if !own.is_empty() {
        said.push(format!("{}。{WHOSE}", perhaps(&own)));
    }
    said.join("；")
}

/// What is said where there is another value that this device cannot open.
pub(super) const CLOSED: &str =
    "这个密钥在知识库里重新加密过，或者存了新值还没发布，可能换了值，本机现在解不开，说不准文件里还有没有手写的那个值";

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

#[cfg(test)]
mod tests {
    use super::*;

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
