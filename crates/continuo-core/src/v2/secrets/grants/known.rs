//! The values of a connection, for looking whether any of them is in the file. This machine's own
//! copies say what was released: the file before and after each release. The library says what
//! its secrets are and were: a person may have written a new value before it was released, and
//! where a copy is gone nothing else says what was. So does a value this device keeps until it is
//! published. A secret that has one version and was released needs nothing opened.
//! Kept in memory for one operation; none of it leaves this module but as a place in a file.
use super::{
    found::{text, variable},
    keep::{connection, server, values, Released},
    spots::{spots, Key, Spot},
    *,
};
use crate::v2::{
    adapter::planner::retire::removal,
    contract::{Receipt, ReceiptEntry, StructFormat},
    git::control::read_blobs,
    secrets::publish::Reader,
    writer::SwitchOutcome,
};
use std::cell::OnceCell;
use zeroize::Zeroizing;

/// One value that is looked for.
pub(super) struct Token {
    /// The secret it is.
    pub name: String,
    pub text: Zeroizing<String>,
    /// The settings that had it before the release: those are the person's own.
    pub own: BTreeSet<Key>,
    /// In how many places the connection has it.
    pub times: usize,
    /// Where it was before the release nobody knows ([`Self::bare`]).
    pub guessed: bool,
    /// The library has it since the release: only a person can have written it.
    pub ahead: bool,
    /// This device has it, and it is not published yet: only a person can have written it.
    pub draft: bool,
    /// Such a one that other text has as well ([`common`]): where it stands nobody can say
    /// whether it is meant.
    pub vague: bool,
}

impl Token {
    /// One nobody knows more about.
    pub fn bare(name: &str, text: &str) -> Self {
        Self {
            name: name.to_owned(),
            text: Zeroizing::new(text.to_owned()),
            own: BTreeSet::new(),
            times: 1,
            guessed: true,
            ahead: false,
            draft: false,
            vague: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Known {
    pub tokens: Vec<Token>,
    /// Everything that was released is among them.
    pub sure: bool,
    /// There was or is yet another value, in the library or kept here until it is published, and
    /// this device cannot open it now: a person may have written that one.
    pub closed: bool,
}

/// What this machine kept of one release.
struct Kept {
    /// Which of the receipts it is.
    at: usize,
    /// The file before it, and where in it Continuo's own members are. `None` when no copy says
    /// what the person had there.
    text: Option<Zeroizing<String>>,
    ours: Vec<String>,
    values: private::Pairs,
}

impl Kept {
    /// The settings of the person that had `value` then, as far as a copy says.
    fn own(&self, format: StructFormat, value: &str) -> BTreeSet<Key> {
        let text = self.text.as_ref().map_or("", |text| text.as_str());
        let keys = spots(format, text, value).into_iter();
        keys.flat_map(|spot| spot.keys)
            .filter(|key| !self.ours.iter().any(|at| key.within(at)))
            .collect()
    }
}

/// One time this machine put a value in the file.
struct Release<'r> {
    /// Which of the receipts it is.
    at: usize,
    receipt: &'r Receipt,
    entry: &'r ReceiptEntry,
    /// The connection with it, and before.
    sha256: &'r String,
    was: Option<&'r String>,
}

/// The connection in `node` with its digest.
pub(super) fn member(
    format: StructFormat,
    pointer: &str,
    node: Option<&NodeState>,
) -> Option<(private::Json, String)> {
    let Some(NodeState::File { content, .. }) = node else {
        return None;
    };
    let text = std::str::from_utf8(content).ok()?;
    let member = transforms::structured::extract(format, text, pointer).ok()??;
    let member = private::Json(member);
    let sha256 = transforms::structured::canonical_digest(&member.0).ok()?;
    Some((member, sha256))
}

/// A value shorter than this is easily a part of something else.
const SHORT: usize = 8;

/// Nobody finds `value` again among other text: it is a word like any other, or one of those
/// Continuo writes `around` it.
pub(super) fn common(around: [&str; 2], value: &str) -> bool {
    value.chars().count() < SHORT || around.iter().any(|text| text.contains(value))
}

fn named(member: &Value) -> bool {
    !mcp_codec::find_secret_handles(member).is_empty()
}

/// The values that stand in `raw` where `named` has their names.
pub(super) fn tokens(named: &Value, raw: &Value) -> private::Pairs {
    let mut all = private::Pairs(Vec::new());
    values(named, raw, &mut all.0);
    all.0
        .retain(|(_, value)| !value.is_empty() && !variable(value) && !value.contains("${secret:"));
    all
}

impl Released<'_> {
    /// How the file at `path` is written, and where in it `f` is.
    pub(super) fn shape(&self, path: &Path, f: &Fragment) -> Option<(StructFormat, String)> {
        let at = f.locator.as_deref().filter(|at| at.starts_with('/'))?;
        if let Some(FileOp::StructKey { format, .. }) = removal(path, Some(at), self.fields()) {
            return Some((format, at.to_owned()));
        }
        // No landing reads it any more.
        let format = match path.extension()?.to_str()? {
            "json" => StructFormat::Json,
            "toml" => StructFormat::Toml,
            "yaml" | "yml" => StructFormat::Yaml,
            _ => return None,
        };
        Some((format, at.to_owned()))
    }

    pub(super) fn known(&self, path: &Path, f: &Fragment) -> Rc<Known> {
        let at = (path.to_owned(), f.locator.clone());
        let known = self.known.borrow().get(&at).cloned();
        known.unwrap_or_else(|| {
            let known = Rc::new(self.learn(path, f));
            self.known.borrow_mut().insert(at, known.clone());
            known
        })
    }

    fn learn(&self, path: &Path, f: &Fragment) -> Known {
        let Some((format, at)) = self.shape(path, f) else {
            return Known::default();
        };
        let op = self.op(path, f);
        let symbolic = match op.as_ref().map(|op| &op.op) {
            Some(FileOp::StructKey { value, .. }) => value.as_ref(),
            _ => None,
        };
        // The connection as it is written now is what was released, by its record.
        let stands = |sha256: &String| {
            let sha256 = Some(sha256.clone());
            let mut readers = f.readers.iter();
            op.as_ref().is_some_and(|op| {
                readers.any(|r| installed(self.live, r, op, &sha256).unwrap_or(false))
            })
        };
        let digest = symbolic.and_then(|v| transforms::structured::canonical_digest(v).ok());
        let writer = Writer::new(self.paths);
        // Newest first.
        let mut kept: Vec<Kept> = Vec::new();
        // `None` before anything was found.
        let (mut sure, mut lost) = (None, false);
        for release in Self::releases(self.paths, self.receipts(), path, &at)
            .iter()
            .rev()
        {
            let before = writer.backed_up(&release.receipt.id, path).ok().flatten();
            let before = private::Node(before);
            let Some(raw) = self.image(format, path, &at, release.sha256) else {
                if digest.as_ref() != Some(release.sha256) {
                    (sure, lost) = (sure.or(Some(false)), true);
                }
                continue;
            };
            // That one was taken back.
            if named(&raw.0) {
                continue;
            }
            let was = member(format, &at, before.0.as_ref()).map(|(member, _)| member);
            let was = was.filter(|was| named(&was.0));
            let was = was.or_else(|| self.image(format, path, &at, release.was?));
            let (all, exact) = match (was.filter(|was| named(&was.0)), symbolic) {
                (Some(was), _) => (tokens(&was.0, &raw.0), true),
                (None, Some(symbolic)) => (tokens(symbolic, &raw.0), stands(release.sha256)),
                (None, None) => (private::Pairs(Vec::new()), false),
            };
            // None: only names of variables were written.
            if all.0.is_empty() && !exact || all.0.iter().any(|(name, _)| name.is_empty()) {
                (sure, lost) = (sure.or(Some(false)), true);
                continue;
            }
            sure = sure.or(Some(true));
            // Of the release itself the file says the same about everything else.
            let after = || writer.baseline(&release.receipt.id, path).ok().flatten();
            let before = private::Node(before.0.clone().or_else(after));
            let text = match &before.0 {
                Some(NodeState::File { content, .. }) => String::from_utf8(content.clone()).ok(),
                // There was no file, or its copy is gone.
                _ => release.entry.before.is_none().then(String::new),
            };
            let ours = release.entry.fragments.iter();
            let ours = ours.filter(|g| g.sha256.is_some());
            kept.push(Kept {
                at: release.at,
                text: text.map(Zeroizing::new),
                ours: ours.filter_map(|g| g.locator.clone()).collect(),
                values: all,
            });
        }
        let mut out = Known {
            sure: sure == Some(true),
            ..Known::default()
        };
        for (n, one) in kept.iter().enumerate() {
            let mut count: BTreeMap<(&String, &String), usize> = BTreeMap::new();
            for (name, value) in &one.values.0 {
                *count.entry((name, value)).or_default() += 1;
            }
            for ((name, value), times) in count {
                let mut known = out.tokens.iter();
                if known.any(|t| &t.name == name && *t.text == *value) {
                    continue;
                }
                let (own, guessed) = self.own(path, format, &kept[n..], value);
                out.tokens.push(Token {
                    name: name.clone(),
                    text: Zeroizing::new(value.clone()),
                    own,
                    times,
                    guessed,
                    ahead: false,
                    draft: false,
                    vague: false,
                });
            }
        }

        // What the library has or had as well.
        lost |= !out.sure;
        let mut ids = symbolic.map(secret_ids).unwrap_or_default();
        ids.extend(self.uses(f));
        ids.extend(out.tokens.iter().map(|t| t.name.clone()));
        // What else was released into this file. One nobody can look for any more may still be
        // there, however the connection itself stands.
        let mut earlier = self.strays(path);
        earlier.retain(|id| !ids.contains(id));
        ids.extend(earlier.iter().cloned());
        let mut looked = true;
        let open = || self.env.and_then(Library::open);
        let library = self.library.get_or_init(open);
        let mut whole = !ids.is_empty();
        let around = symbolic.map_or(String::new(), Value::to_string);
        for id in &ids {
            let known = out.tokens.iter().any(|t| &t.name == id);
            let all = library.as_ref().and_then(|library| library.versions(id));
            let changed = all.as_ref().is_some_and(|all| all.len() > 1);
            let draft = library
                .as_ref()
                .map_or(Ok(None), |library| library.draft(id));
            if known && !lost && !changed && matches!(draft, Ok(None)) {
                continue;
            }
            let values = (all.as_ref()).and_then(|all| library.as_ref()?.values(all));
            let stray = earlier.contains(id);
            if values.is_none() {
                whole = false;
                looked &= !stray;
                out.closed |= changed || stray;
            }
            if draft.is_err() {
                whole = false;
                looked &= !stray;
                out.closed = true;
            }
            let places = |value: &Value| value.to_string().matches(&handle(id)).count();
            let times = symbolic.map_or(1, places).max(1);
            let values = values.unwrap_or_default();
            // Without the copies nobody knows which was released: the newest is called new only
            // where there is another value.
            let differ = values.iter().any(|value| *value != values[0]);
            let ahead = |n: usize| match lost || stray {
                true => differ && n == 0,
                false => changed,
            };
            let values = values.into_iter().enumerate();
            let values = values.map(|(n, value)| (value, ahead(n), false));
            let draft = draft.unwrap_or_default().map(|value| (value, false, true));
            for (value, ahead, draft) in values.chain(draft) {
                if let Some(known) = out.tokens.iter_mut().find(|t| t.text == value) {
                    // The copies of another release do not say whose it was before that one.
                    if stray {
                        known.own.clear();
                        known.guessed = true;
                    }
                    continue;
                }
                let (own, guessed) = match lost || stray {
                    true => (BTreeSet::new(), true),
                    false => self.own(path, format, &kept, &value),
                };
                let vague = draft && common([&around, &at], &value);
                out.tokens.push(Token {
                    name: id.clone(),
                    text: value,
                    own,
                    times,
                    guessed,
                    ahead,
                    draft,
                    vague,
                });
            }
        }
        if lost {
            out.sure = whole;
        }
        out.sure &= looked;
        if let Some(text) = self.given_back(path) {
            for token in &mut out.tokens {
                let all = spots(format, &text, &token.text).into_iter();
                token.own.extend(all.flat_map(|spot| spot.keys));
            }
        }
        out
    }

    /// The file at `path` as a takeover given back left it, when that is, by the digests of both,
    /// how it was before anything was released into a file of its name, and nothing was since. A
    /// setting that has a value there had it from the person: they have their own back.
    fn given_back(&self, path: &Path) -> Option<Zeroizing<String>> {
        let record = ledger::record_path(self.paths);
        let connection = |g: &Fragment| g.sha256.is_some() && server(g).is_some();
        // One in another directory may have been copied here.
        let named = |e: &&ReceiptEntry| e.path.file_name() == path.file_name();
        let released = |r: &Receipt| {
            let mut all = r.entries.iter().filter(named);
            r.entries.iter().any(|e| e.path == record)
                && all.any(|e| e.fragments.iter().any(connection))
        };
        let receipts = self.receipts();
        let first = receipts.iter().position(released)?;
        let mut earlier: BTreeSet<&String> = BTreeSet::new();
        for (n, r) in receipts[..=first].iter().enumerate() {
            let here = r.entries.iter().find(|e| e.path == path);
            earlier.extend(here.and_then(|e| e.before.as_ref()));
            let after = here.and_then(|e| e.after.as_ref());
            earlier.extend(after.filter(|_| n < first));
        }
        let same = |r: &Receipt| {
            let mut all = r.entries.iter().filter(|e| e.path == path);
            all.any(|e| e.after.as_ref().is_some_and(|a| earlier.contains(a)))
        };
        let whole = OnceCell::new();
        for r in receipts[first + 1..].iter().rev() {
            // A release may leave the very bytes the person had: the digests alone say nothing.
            if same(r) && whole.get_or_init(|| self.whole()).contains(&r.id) {
                let node = Writer::new(self.paths).baseline(&r.id, path).ok()?;
                return text(private::Node(node).0.as_ref());
            }
            if released(r) {
                return None;
            }
        }
        None
    }

    /// The receipts of takeovers given back as a whole, by the operation on record for each: the
    /// revert a person asked for, and what took back a takeover that failed. A revert that was
    /// itself undone is none; where the records do not tell, there are none.
    fn whole(&self) -> BTreeSet<&String> {
        let receipts = self.receipts();
        let mut out = BTreeSet::new();
        for done in Writer::new(self.paths)
            .switch_receipts()
            .unwrap_or_default()
        {
            let since = receipts.iter().skip(done.switch.receipts_before);
            let mut own = since.filter(|r| r.changeset == done.switch.changeset);
            let Some(own) = own.next() else {
                continue;
            };
            match (done.switch.kind.as_str(), done.outcome) {
                ("local.takeover_revert", SwitchOutcome::Completed) => {
                    out.insert(&own.id);
                }
                ("local.takeover", SwitchOutcome::RolledBack) => {
                    let undid = |r: &&Receipt| r.reverts.as_ref() == Some(&own.id);
                    out.extend(receipts.iter().filter(undid).map(|r| &r.id));
                }
                _ => {}
            }
        }
        out
    }

    /// The settings that had `value` before the first of the releases `kept`, newest first: what
    /// is put there while one of them stands is none of the person's own. Once Continuo wrote
    /// the file without any of it, whatever has it later is theirs. Whether nobody can say it,
    /// because a copy that would is gone, is the second: then none is called theirs.
    fn own(
        &self,
        path: &Path,
        format: StructFormat,
        kept: &[Kept],
        value: &str,
    ) -> (BTreeSet<Key>, bool) {
        let Some(last) = kept.first() else {
            return (BTreeSet::new(), false);
        };
        if last.text.is_none() {
            return (BTreeSet::new(), true);
        }
        let (mut own, mut since) = (last.own(format, value), last.at);
        for one in &kept[1..] {
            if own.is_empty() {
                break;
            }
            let mut later = self.receipts()[one.at + 1..since].iter();
            if later.any(|r| self.gone(r, path, format, one, value)) {
                break;
            }
            if one.text.is_none() {
                return (BTreeSet::new(), true);
            }
            let had = one.own(format, value);
            own.retain(|key| had.contains(key));
            since = one.at;
        }
        (own, false)
    }

    /// `receipt` left neither a value of the release `one` nor `value` in the file.
    fn gone(
        &self,
        receipt: &Receipt,
        path: &Path,
        format: StructFormat,
        one: &Kept,
        value: &str,
    ) -> bool {
        let wrote = |e: &ReceiptEntry| e.path == path && e.written;
        let node = (receipt.entries.iter().any(wrote)).then(|| {
            let writer = Writer::new(self.paths);
            writer.baseline(&receipt.id, path).ok().flatten()
        });
        let node = private::Node(node.flatten());
        let Some(NodeState::File { content, .. }) = &node.0 else {
            return false;
        };
        let Ok(text) = std::str::from_utf8(content) else {
            return false;
        };
        let mut all = one.values.0.iter().map(|(_, v)| v.as_str()).chain([value]);
        all.all(|value| {
            let own = one.own(format, value);
            let theirs = |spot: Spot| !spot.keys.is_empty() && spot.keys.is_subset(&own);
            spots(format, text, value).into_iter().all(theirs)
        })
    }

    /// The secrets the connection `f` takes, as the landings that have or had it say.
    pub(super) fn uses(&self, f: &Fragment) -> BTreeSet<String> {
        let server = connection(f);
        let all = self.live.landings.values().chain(&self.live.left);
        let mine = all.filter(|l| f.readers.contains(&l.target.id));
        let mine = mine.flat_map(|l| &l.target.mcp);
        mine.filter(|m| Some(&m.id) == server.as_ref())
            .flat_map(|m| secret_ids(&m.fields))
            .collect()
    }

    /// The times a value was written at `pointer`, oldest first. Only a release writes there and
    /// in its own record; what was only put back or taken out is seen by what it says.
    pub(crate) fn was_release(
        paths: &crate::v2::contract::LocalPaths,
        receipts: &[Receipt],
        path: &Path,
        pointer: &str,
        digest: Option<&String>,
    ) -> bool {
        Self::releases(paths, receipts, path, pointer)
            .iter()
            .any(|r| Some(r.sha256) == digest)
    }

    fn releases<'r>(
        paths: &crate::v2::contract::LocalPaths,
        receipts: &'r [Receipt],
        path: &Path,
        pointer: &str,
    ) -> Vec<Release<'r>> {
        let record = ledger::record_path(paths);
        let mut out: Vec<Release> = Vec::new();
        let mut was = None;
        for (at, receipt) in receipts.iter().enumerate() {
            let Some(entry) = receipt.entries.iter().find(|e| e.path == path) else {
                continue;
            };
            let mut fragments = entry.fragments.iter();
            let here = fragments.find(|g| g.locator.as_deref() == Some(pointer));
            let now = here.and_then(|g| g.sha256.as_ref());
            if now != was {
                let released = receipt.entries.iter().any(|e| e.path == record);
                if let Some(sha256) = now.filter(|_| released) {
                    out.push(Release {
                        at,
                        receipt,
                        entry,
                        sha256,
                        was,
                    });
                }
                was = now;
            }
        }
        out
    }

    /// The connection at `pointer` whose digest is `sha256`, from any copy this machine kept.
    fn image(
        &self,
        format: StructFormat,
        path: &Path,
        pointer: &str,
        sha256: &String,
    ) -> Option<private::Json> {
        let writer = Writer::new(self.paths);
        let all: Vec<(&str, &ReceiptEntry)> = (self.receipts().iter())
            .filter_map(|r| Some((r.id.as_str(), r.entries.iter().find(|e| e.path == path)?)))
            .collect();
        let has = |node: Option<NodeState>| {
            let node = private::Node(node);
            let found = member(format, pointer, node.0.as_ref());
            found
                .filter(|(_, now)| now == sha256)
                .map(|(member, _)| member)
        };
        all.iter().enumerate().find_map(|(n, (id, entry))| {
            let at = |g: &&Fragment| g.locator.as_deref() == Some(pointer);
            let here = entry.fragments.iter().find(at)?;
            if here.sha256.as_ref() != Some(sha256) {
                return None;
            }
            // As it was written, or as it was when the file was written next.
            has(writer.baseline(id, path).ok().flatten()).or_else(|| {
                let (id, _) = all[n + 1..].iter().find(|(_, e)| e.written)?;
                has(writer.backed_up(id, path).ok().flatten())
            })
        })
    }
}

/// How the library writes the secret `id` where its value goes.
pub(super) fn handle(id: &str) -> String {
    format!("${{secret:{id}}}")
}

/// The secrets of the library as this machine has it, with everything they were.
pub(super) struct Library<'e> {
    env: &'e ServiceEnv,
    staging: Staging,
    head: String,
    reader: OnceCell<Option<Reader>>,
    /// What is not published yet, by secret; `None` when this machine cannot read its record.
    drafts: Option<BTreeMap<String, Vec<u8>>>,
}

impl<'e> Library<'e> {
    fn open(env: &'e ServiceEnv) -> Option<Self> {
        let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
        let head = staging.head().ok()??;
        Some(Self {
            env,
            staging,
            head,
            reader: OnceCell::new(),
            drafts: Reader::drafts(env).ok(),
        })
    }

    fn reader(&self) -> Option<&Reader> {
        let open = || Reader::open(self.env).ok();
        self.reader.get_or_init(open).as_ref()
    }

    /// This device's key, if it was needed before in this operation.
    pub fn opened(&self) -> Option<&Reader> {
        self.reader.get()?.as_ref()
    }

    /// The new value of the secret `id` that waits here to be published, if there is one. An
    /// error when nobody can tell now which it is.
    fn draft(&self, id: &str) -> Result<Option<Zeroizing<String>>> {
        let drafts = self.drafts.as_ref().ok_or_else(pending)?;
        let Some(cipher) = drafts.get(id) else {
            return Ok(None);
        };
        let value = self.reader().ok_or_else(pending)?.decrypt(cipher)?;
        let value = std::str::from_utf8(&value).map_err(|_| pending())?;
        Ok(Some(Zeroizing::new(value.to_owned())))
    }

    /// (commit, object) of every version of the secret `id`, newest first; nothing is opened.
    /// One that was only encrypted again for other devices counts too: nobody can tell.
    fn versions(&self, id: &str) -> Option<Vec<(String, String)>> {
        let path = format!("secrets/{id}.age");
        let args = [
            "rev-list",
            "--full-history",
            "--topo-order",
            &self.head,
            "--",
            &path,
        ];
        let dir = self.staging.dir();
        let commits = Git::default().run(dir, &args, None).ok()?;
        let commits = std::str::from_utf8(&commits).ok()?;
        let asked: String = commits.lines().map(|c| format!("{c}:{path}\n")).collect();
        if asked.is_empty() {
            return Some(Vec::new());
        }
        let args = ["cat-file", "--batch-check=%(objectname)"];
        let found = Git::default()
            .run(dir, &args, Some(asked.as_bytes()))
            .ok()?;
        let found = std::str::from_utf8(&found).ok()?.lines();
        let mut out: Vec<(String, String)> = Vec::new();
        for (commit, object) in commits.lines().zip(found) {
            // `<commit>:<path> missing` where it was deleted.
            let known = object.contains(' ') || out.iter().any(|(_, o)| o == object);
            if !known {
                out.push((commit.to_owned(), object.to_owned()));
            }
        }
        Some(out)
    }

    /// What `versions` of a secret say, in their order. `None` when this device cannot open one
    /// that somebody may have written here.
    fn values(&self, versions: &[(String, String)]) -> Option<Vec<Zeroizing<String>>> {
        let reader = self.reader()?;
        let objects: Vec<&str> = versions.iter().map(|(_, object)| object.as_str()).collect();
        let max = crate::v2::secrets::MAX as u64;
        let ciphers = read_blobs(&Git::default(), self.staging.dir(), &objects, max).ok()?;
        let mut out = Vec::new();
        for (commit, object) in versions {
            let Ok(value) = reader.decrypt(ciphers.get(object)?) else {
                // Written before this device was on the list: it never had this one.
                match self.staging.show(commit, LIST).ok()? {
                    Some(list) if !out.is_empty() && !reader.names(&list)? => continue,
                    _ => return None,
                }
            };
            let value = std::str::from_utf8(&value).ok()?;
            out.push(Zeroizing::new(value.to_owned()));
        }
        (!out.is_empty()).then_some(out)
    }
}

/// The file ends up as the person had it, byte for byte, every time. Whether that is a takeover
/// given back is told by what was done, not by the bytes.
#[cfg(test)]
#[test]
fn only_a_takeover_given_back_puts_back_what_was_the_persons() {
    use crate::v2::{
        contract::{EntryKind, FragmentSource, Layer, LegacyDirs},
        writer::{Switch, SwitchNode},
    };
    use std::os::unix::fs::PermissionsExt;
    const MINE: &str = "mine";

    struct Bench {
        home: PathBuf,
        env: ServiceEnv,
        lock: TxLock,
        writer: Writer,
        writes: std::cell::Cell<usize>,
        _temp: tempfile::TempDir,
    }
    impl Bench {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path().canonicalize().unwrap();
            let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
            for dir in ["one", "other"] {
                std::fs::create_dir(home.join(dir)).unwrap();
            }
            Self {
                lock: env.lock().unwrap(),
                writer: Writer::new(env.paths()),
                writes: Default::default(),
                _temp: temp,
                home,
                env,
            }
        }
        fn node(&self, path: &Path) -> Option<NodeState> {
            let mode = std::fs::metadata(path).ok()?.permissions().mode() & 0o777;
            Some(NodeState::file_mode(std::fs::read(path).unwrap(), mode))
        }
        /// `text` in the file of `dir`, with the connection in it, and the record of releases.
        fn change(&self, dir: &str, text: &str, connection: bool, record: bool) -> Changeset {
            self.writes.set(self.writes.get() + 1);
            let file = |path: PathBuf, text: String, fragments| FileChange {
                before: self.node(&path),
                after: Some(NodeState::file_mode(text.into_bytes(), 0o600)),
                path,
                fragments,
            };
            let source = FragmentSource {
                kind: EntryKind::Mcp,
                id: "press".into(),
                layer: Layer::Common,
                sha256: sha256_hex(b"press"),
            };
            let ours = Fragment {
                locator: Some("/mcp_servers/press".into()),
                sources: vec![source],
                readers: Vec::new(),
                sha256: Some(sha256_hex(text.as_bytes())),
                mode: None,
            };
            let ours = Vec::from_iter(connection.then_some(ours));
            let mut changes = vec![file(
                self.home.join(dir).join("config.toml"),
                text.into(),
                ours,
            )];
            if record {
                let path = ledger::record_path(self.env.paths());
                changes.push(file(path, self.writes.get().to_string(), Vec::new()));
            }
            Changeset {
                changes,
                ..Changeset::default()
            }
        }
        fn write(&self, changes: &Changeset) -> String {
            let _by_hand = self.lock.by_hand();
            self.writer.apply(&self.lock, changes).unwrap().unwrap().id
        }
        fn undo(&self, id: &str) {
            self.write(&self.writer.rollback_plan(id).unwrap());
        }
        /// `changes` as the operation `kind`, which is undone again unless it is completed.
        fn switch(&self, kind: &str, changes: &Changeset, outcome: SwitchOutcome) {
            let switch = Switch {
                id: uuid::Uuid::new_v4().to_string(),
                kind: kind.into(),
                plan: String::new(),
                worktree: self.home.join("library"),
                from: None,
                to: None,
                changeset: changes.digest().unwrap(),
                receipts_before: self.writer.receipts().unwrap().len(),
                nodes: Vec::new(),
                links: Vec::new(),
                held: Vec::new(),
                ledger: SwitchNode {
                    path: effective::Ledger::path(self.env.paths()),
                    before: None,
                    after: None,
                },
                record: None,
            };
            self.writer.begin_switch(&self.lock, &switch).unwrap();
            let id = self.write(changes);
            if outcome == SwitchOutcome::RolledBack {
                self.undo(&id);
            }
            self.writer
                .finish_switch(&self.lock, &switch, outcome, 0)
                .unwrap();
        }
        fn found(&self) -> Option<String> {
            let live = effective::Ledger::default();
            let host = AdapterHost::new(&self.home);
            let released = Released::new(&live, &host, self.env.paths(), None);
            let text = released.given_back(&self.home.join("one/config.toml"))?;
            Some(text.to_string())
        }
    }
    use SwitchOutcome::{Completed, RolledBack};
    const REVERT: &str = "local.takeover_revert";

    // Taken over, released, and what `then` does.
    let after = |then: &dyn Fn(&Bench)| {
        let bench = Bench::new();
        let file = bench.home.join("one/config.toml");
        std::fs::write(&file, MINE).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let taken = bench.change("one", "ours", true, false);
        bench.switch("local.takeover", &taken, Completed);
        bench.write(&bench.change("one", "released", true, true));
        then(&bench);
        bench.found()
    };
    let revert =
        |b: &Bench, outcome| b.switch(REVERT, &b.change("one", MINE, false, true), outcome);
    let theirs = Some(MINE.to_owned());
    // The person gives it back, whatever is written into the file later but a release.
    assert_eq!(after(&|b| revert(b, Completed)), theirs);
    let and_applied = |b: &Bench| {
        revert(b, Completed);
        b.write(&b.change("one", "applied", true, false));
    };
    assert_eq!(after(&and_applied), theirs);
    // The next takeover would write what was released before it, and fails.
    let and_failed = |b: &Bench| {
        revert(b, Completed);
        let next = b.change("one", "released", true, true);
        b.switch("local.takeover", &next, RolledBack);
        let now = std::fs::read(b.home.join("one/config.toml")).unwrap();
        assert_eq!(now, MINE.as_bytes());
    };
    assert_eq!(after(&and_failed), theirs);

    // The same bytes, written by anything else.
    for (connection, record) in [(true, true), (false, true), (true, false), (false, false)] {
        let same = |b: &Bench| {
            b.write(&b.change("one", MINE, connection, record));
        };
        assert_eq!(after(&same), None, "{connection} {record}");
    }
    for kind in ["round", "decide", "undo", "local.takeover"] {
        let same = |b: &Bench| b.switch(kind, &b.change("one", MINE, false, true), Completed);
        assert_eq!(after(&same), None, "{kind}");
    }
    let rolled_back = |b: &Bench| {
        let last = b.writer.receipts().unwrap().pop().unwrap();
        b.undo(&last.id);
    };
    assert_eq!(after(&rolled_back), None);
    // Given back, which was undone; and released again afterwards, here or under the same name.
    assert_eq!(after(&|b| revert(b, RolledBack)), None);
    for dir in ["one", "other"] {
        let again = |b: &Bench| {
            revert(b, Completed);
            b.write(&b.change(dir, MINE, true, true));
        };
        assert_eq!(after(&again), None, "{dir}");
    }
}
