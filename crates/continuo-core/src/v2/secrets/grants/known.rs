//! What was released for a connection, for looking whether any of it is still in the file. This
//! machine's own copies say it: the file before and after each release. Where one of them is
//! gone, the library says what its secrets are and were, as far as this device can open them.
//! Kept in memory for one operation; none of it leaves this module but as a place in a file.
use super::{
    found::variable,
    keep::{connection, values, Released},
    spots::{spots, Key, Spot},
    *,
};
use crate::v2::{
    adapter::planner::retire::removal,
    contract::{Receipt, ReceiptEntry, StructFormat},
    secrets::publish::Reader,
};
use zeroize::Zeroizing;

/// One released value.
pub(super) struct Token {
    /// The secret it is.
    pub name: String,
    pub text: Zeroizing<String>,
    /// The settings that had it before it was released: those are the person's own.
    pub own: BTreeSet<Key>,
    /// In how many places the connection had it.
    pub times: usize,
    /// Where it was before it was released nobody knows ([`Self::bare`]).
    pub guessed: bool,
    /// The oldest release that says what is `own`, by its receipt; the first of all receipts
    /// when none before it says more.
    since: usize,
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
            since: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct Known {
    pub tokens: Vec<Token>,
    /// Everything that was released is among them.
    pub sure: bool,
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
        let mut out = Known::default();
        // `None` before anything was found.
        let (mut sure, mut lost) = (None, false);
        for release in self.releases(path, &at).iter().rev() {
            let entry = release.entry;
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
                Some(NodeState::File { content, .. }) => std::str::from_utf8(content).ok(),
                _ => None,
            };
            let ours = entry.fragments.iter().filter(|g| g.sha256.is_some());
            let ours: Vec<&String> = ours.filter_map(|g| g.locator.as_ref()).collect();
            let own = |value: &str| -> BTreeSet<Key> {
                let spots = spots(format, text.unwrap_or_default(), value).into_iter();
                let keys = spots.flat_map(|spot| spot.keys);
                keys.filter(|key| !ours.iter().any(|at| key.within(at)))
                    .collect()
            };
            // A person may have put it in other places while it was there. Once the file was
            // written without it, whatever has it later is theirs.
            let gone = |receipt: &Receipt, value: &str, own: &BTreeSet<Key>| {
                let wrote = |e: &ReceiptEntry| e.path == path && e.written;
                let node = (receipt.entries.iter().any(wrote))
                    .then(|| writer.baseline(&receipt.id, path).ok().flatten());
                let node = private::Node(node.flatten());
                let Some(NodeState::File { content, .. }) = &node.0 else {
                    return false;
                };
                let theirs = |spot: Spot| !spot.keys.is_empty() && spot.keys.is_subset(own);
                std::str::from_utf8(content)
                    .is_ok_and(|text| spots(format, text, value).into_iter().all(theirs))
            };
            let mut count: BTreeMap<(&String, &String), usize> = BTreeMap::new();
            for (name, value) in &all.0 {
                *count.entry((name, value)).or_default() += 1;
            }
            for ((name, value), times) in count {
                let mut known = out.tokens.iter_mut();
                match known.find(|t| &t.name == name && *t.text == *value) {
                    Some(token) if release.at < token.since => {
                        let own = own(value);
                        let mut later = self.receipts()[release.at + 1..token.since].iter();
                        token.since = match later.any(|r| gone(r, value, &own)) {
                            true => 0,
                            false => {
                                token.own.retain(|key| own.contains(key));
                                release.at
                            }
                        };
                    }
                    Some(_) => {}
                    None => out.tokens.push(Token {
                        name: name.clone(),
                        text: Zeroizing::new(value.clone()),
                        own: own(value),
                        times,
                        guessed: false,
                        since: release.at,
                    }),
                }
            }
        }
        out.sure = sure == Some(true);
        if !out.sure || lost {
            let mut ids = symbolic.map(secret_ids).unwrap_or_default();
            ids.extend(self.uses(f));
            ids.extend(out.tokens.iter().map(|t| t.name.clone()));
            let all = self.env.and_then(|env| library(env, &ids));
            for (name, text) in all.iter().flatten() {
                if !out.tokens.iter().any(|t| *t.text == **text) {
                    out.tokens.push(Token::bare(name, text));
                }
            }
            out.sure = all.is_some();
        }
        out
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
    fn releases(&self, path: &Path, pointer: &str) -> Vec<Release<'_>> {
        let record = ledger::file(self.paths);
        let mut out: Vec<Release> = Vec::new();
        let mut was = None;
        for (at, receipt) in self.receipts().iter().enumerate() {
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

/// Every value the secrets `ids` have or had in the library. `None` when nobody can say: there
/// are none, or this device cannot open one that it may have written here.
fn library(env: &ServiceEnv, ids: &BTreeSet<String>) -> Option<Vec<(String, Zeroizing<String>)>> {
    let reader = Reader::open(env).ok().filter(|_| !ids.is_empty())?;
    let staging = Staging::new(env.paths(), Git::default()).with_guard(env.guard().clone());
    let head = staging.head().ok()??;
    let mut out = Vec::new();
    for id in ids {
        let path = format!("secrets/{id}.age");
        let args = ["rev-list", "--full-history", &head, "--", &path];
        let commits = Git::default().run(staging.dir(), &args, None).ok()?;
        let mut found = false;
        for commit in std::str::from_utf8(&commits).ok()?.lines() {
            let Some(cipher) = staging.show(commit, &path).ok()? else {
                continue;
            };
            let Ok(value) = reader.decrypt(&cipher) else {
                // Written before this device was on the list: it never had this one.
                match staging.show(commit, LIST).ok()? {
                    Some(list) if !reader.names(&list)? => continue,
                    _ => return None,
                }
            };
            found = true;
            let value = std::str::from_utf8(&value).ok()?;
            out.push((id.clone(), Zeroizing::new(value.to_owned())));
        }
        if !found {
            return None;
        }
    }
    Some(out)
}
