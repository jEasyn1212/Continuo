//! Which secrets a release wrote into a file, by name alone. The record goes by the file:
//! whichever connection or landing it was, whoever has the connection now, and under whatever
//! name its directory goes, all of them are looked for in it. One is taken off in two cases only:
//! Continuo itself writes the file without it, or a person confirms that it is gone. That a file
//! is away or has none of it for now says nothing: it may come back as it was.
use super::{
    keep::Released,
    spots::{spots, Spot},
    *,
};
use crate::v2::{
    adapter::host::AdapterHost,
    contract::{
        paths::{identity, physical_path},
        Fragment, LocalPaths, Receipt,
    },
};
use std::os::unix::fs::DirEntryExt;

/// Stands for whatever was released before there was this record. No library has it, so nobody
/// but a person can say that it is gone.
const UNKNOWN: &str = "";

/// What was released into one file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    /// Where it was when it was written.
    pub at: PathBuf,
    /// Its directory, which keeps this when it gets another name. There may be another one with
    /// the old name by now, and a record of each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dir: Option<u64>,
    pub secrets: BTreeSet<String>,
}
pub type Traces = Vec<Trace>;

fn dir(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path.parent()?).ok()?;
    Some(identity(&meta).1).filter(|id| *id != 0)
}

impl Trace {
    /// It is about the file at `path`, and no other one.
    fn is(&self, path: &Path) -> bool {
        let physical = physical_path(path);
        self.at.file_name() == path.file_name() && self.dir.is_some() && self.dir == dir(&physical)
    }

    /// It has to be looked for in the file at `path`: that one, or what is where it was, which may
    /// be a copy of it.
    fn concerns(&self, path: &Path) -> bool {
        self.at == physical_path(path) || self.is(path)
    }

    /// Nobody knows of another directory.
    fn here(&self, path: &Path) -> bool {
        self.dir.is_none() || self.is(path)
    }
}

/// Where the file of a record is that is not where it was.
pub(super) enum Moved {
    /// Its directory has another name.
    To(PathBuf),
    Lost,
}

/// The files a release was written into, as the receipts say.
fn written(paths: &LocalPaths, receipts: &[Receipt]) -> BTreeSet<PathBuf> {
    let record = ledger::record_path(paths);
    let releases = |r: &&Receipt| r.entries.iter().any(|e| e.path == record);
    let all = receipts.iter().filter(releases).flat_map(|r| &r.entries);
    let connection = |f: &Fragment| f.sha256.is_some() && keep::server(f).is_some();
    all.filter(|e| e.fragments.iter().any(connection))
        .map(|e| physical_path(&e.path))
        .collect()
}

/// The record of `live`. An older ledger has none: every file it may have written into counts.
fn record<'l>(live: &'l mut effective::Ledger, paths: &LocalPaths) -> Result<&'l mut Traces> {
    if live.released_secrets.is_none() {
        let unknown = |at| Trace {
            at,
            dir: None,
            secrets: [UNKNOWN.to_owned()].into(),
        };
        let receipts = Writer::new(paths).receipts()?;
        let files = written(paths, &receipts).into_iter();
        live.released_secrets = Some(files.map(unknown).collect());
    }
    Ok(live.released_secrets.get_or_insert_default())
}

/// `secrets` are written into the file at `path`.
pub(super) fn note(
    live: &mut effective::Ledger,
    paths: &LocalPaths,
    path: &Path,
    secrets: impl IntoIterator<Item = String>,
) -> Result<()> {
    add(record(live, paths)?, path, secrets);
    Ok(())
}

fn add(all: &mut Traces, path: &Path, secrets: impl IntoIterator<Item = String>) {
    let at = physical_path(path);
    let known = all
        .iter()
        .position(|t| t.is(path))
        .or_else(|| all.iter().position(|t| t.at == at && t.here(path)));
    let n = known.unwrap_or_else(|| {
        all.push(Trace::default());
        all.len() - 1
    });
    let trace = &mut all[n];
    (trace.dir, trace.at) = (dir(&at), at);
    trace.secrets.extend(secrets);
}

/// A landing that goes to another directory may find its files there already: what was released
/// into the old ones is looked for in the new ones as well.
pub(crate) fn follow(next: &mut effective::Ledger, before: &effective::Ledger, host: &AdapterHost) {
    let Some(all) = &mut next.released_secrets else {
        return;
    };
    let files = |i: &Instance| -> BTreeSet<PathBuf> {
        let scope = host.scope(i).unwrap_or_default();
        scope.fields.into_iter().map(|f| f.path).collect()
    };
    let mut more: Vec<(PathBuf, BTreeSet<String>)> = Vec::new();
    for (id, landing) in &next.landings {
        let Some(old) = before.landings.get(id) else {
            continue;
        };
        if !old.moved_to(&landing.instance) {
            continue;
        }
        let (from, to) = (files(&old.instance), files(&landing.instance));
        for new in to.difference(&from) {
            let name = |old: &&PathBuf| old.file_name() == new.file_name();
            for old in from.iter().filter(name) {
                let there = all.iter().filter(|trace| trace.concerns(old));
                let secrets: BTreeSet<String> =
                    there.flat_map(|t| t.secrets.iter().cloned()).collect();
                if !secrets.is_empty() {
                    more.push((new.clone(), secrets));
                }
            }
        }
    }
    for (at, secrets) in more {
        add(all, &at, secrets);
    }
}

/// `next` takes the place of `now` with an older state: what either has on record stays so.
pub(crate) fn carry(next: &mut effective::Ledger, now: &effective::Ledger) {
    let Some(all) = &now.released_secrets else {
        next.released_secrets = None;
        return;
    };
    let mut kept = next.released_secrets.take().unwrap_or_default();
    for trace in all {
        let same = |t: &&mut Trace| t.at == trace.at && t.dir == trace.dir;
        match kept.iter_mut().find(same) {
            Some(known) => known.secrets.extend(trace.secrets.iter().cloned()),
            None => kept.push(trace.clone()),
        }
    }
    next.released_secrets = Some(kept);
}

/// Take off what `changes` themselves write away: a value the file had until now, and has nowhere
/// once it is written, which the writer reads back. It is the very file of the record.
pub(crate) fn settle(
    next: &mut effective::Ledger,
    host: &AdapterHost,
    paths: &LocalPaths,
    env: Option<&ServiceEnv>,
    changes: &Changeset,
) {
    let gone: Vec<(Trace, BTreeSet<String>)> = {
        let released = Released::new(next, host, paths, env);
        let mut gone = Vec::new();
        for c in changes.changes.iter().filter(|c| c.before != c.after) {
            for trace in next.released_secrets.iter().flatten() {
                if !trace.is(&c.path) {
                    continue;
                }
                let has = |node: Option<&NodeState>| released.has_any(&c.path, trace, node);
                let (was, stays) = (has(c.before.as_ref()), has(c.after.as_ref()));
                let written = |id: &&String| {
                    let was = was.get(*id).is_some_and(|lines| !lines.is_empty());
                    was && stays.get(*id).is_some_and(BTreeSet::is_empty)
                };
                let secrets = trace.secrets.iter().filter(written).cloned().collect();
                gone.push((trace.clone(), secrets));
            }
        }
        gone
    };
    let Some(all) = &mut next.released_secrets else {
        return;
    };
    for (trace, secrets) in gone {
        drop_from(all, &trace, &secrets);
    }
}

/// `secrets` are not on record any longer for the file `trace` is about.
fn drop_from(all: &mut Traces, trace: &Trace, secrets: &BTreeSet<String>) {
    all.retain_mut(|t| {
        if t.at == trace.at && t.dir == trace.dir {
            t.secrets.retain(|id| !secrets.contains(id));
        }
        !t.secrets.is_empty()
    });
}

/// A person confirmed that the files of these records have none of the secrets named with each.
pub(super) fn looked(
    live: &mut effective::Ledger,
    paths: &LocalPaths,
    gone: &[(Trace, BTreeSet<String>)],
) -> Result<()> {
    let all = record(live, paths)?;
    for (trace, secrets) in gone {
        drop_from(all, trace, secrets);
    }
    Ok(())
}

impl Released<'_> {
    /// Every secret on record for the file at `path`.
    fn traced(&self, path: &Path) -> BTreeSet<String> {
        let all = self.traces(path).into_iter();
        all.flat_map(|trace| trace.secrets).collect()
    }

    /// The records of what has to be looked for in the file at `path`.
    fn traces(&self, path: &Path) -> Vec<Trace> {
        let Some(all) = &self.live.released_secrets else {
            // Older than the record.
            let at = physical_path(path);
            let unknown = written(self.paths, self.receipts()).contains(&at);
            let unknown = unknown.then(|| Trace {
                at,
                dir: None,
                secrets: [UNKNOWN.to_owned()].into(),
            });
            return unknown.into_iter().collect();
        };
        let all = all.iter().filter(|trace| trace.concerns(path));
        all.cloned().collect()
    }

    /// The same, those about another file than the one at `path` with where that is now.
    pub(super) fn records(&self, path: &Path) -> Vec<(Trace, Option<Moved>)> {
        let all = self.traces(path).into_iter();
        all.map(|trace| {
            let moved = (!trace.here(path)).then(|| self.moved(&trace));
            (trace, moved)
        })
        .collect()
    }

    /// Looked for among the files landings read, and next to where its directory was.
    fn moved(&self, trace: &Trace) -> Moved {
        let known = self.fields().iter().map(|field| &field.path);
        if let Some(path) = known.into_iter().find(|path| trace.is(path)) {
            return Moved::To(path.clone());
        }
        let beside = || {
            let (name, parent) = (trace.at.file_name()?, trace.at.parent()?.parent()?);
            let mut all = std::fs::read_dir(parent).ok()?.flatten();
            let dir = all.find(|e| {
                Some(e.ino()) == trace.dir && e.file_type().is_ok_and(|kind| kind.is_dir())
            });
            Some(Moved::To(dir?.path().join(name)))
        };
        beside().unwrap_or(Moved::Lost)
    }

    /// The lines of `node`, a file that `trace` concerns and that is or was at `path`, with each
    /// of its secrets, whoever wrote them there. One nobody can look for is not among them.
    pub(super) fn has_any(
        &self,
        path: &Path,
        trace: &Trace,
        node: Option<&NodeState>,
    ) -> BTreeMap<String, BTreeSet<usize>> {
        let text = match node {
            None => Some(""),
            Some(NodeState::File { content, .. }) => std::str::from_utf8(content).ok(),
            Some(_) => None,
        };
        let Some(text) = text else {
            return BTreeMap::new();
        };
        let mut out: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        let mut unsure = BTreeSet::new();
        for (_, f, _) in self.connections(path) {
            let Some((format, _)) = self.shape(path, &f) else {
                continue;
            };
            let known = self.known(path, &f);
            let (uses, strays) = (self.uses(&f), self.strays(path));
            for id in &trace.secrets {
                let named = known.tokens.iter().any(|t| &t.name == id);
                let answers = uses.contains(id) || strays.contains(id);
                if !named && !answers {
                    continue;
                }
                // One that has the same value as another is known by the name of that one.
                let mine = known.tokens.iter().filter(|t| !named || &t.name == id);
                let lines = mine.flat_map(|t| spots(format, text, &t.text));
                let lines: BTreeSet<usize> = lines.map(|spot: Spot| spot.line).collect();
                let sure = known.sure && !known.closed;
                if sure || !lines.is_empty() {
                    out.entry(id.clone()).or_default().extend(lines);
                }
                if !sure && uses.contains(id) {
                    unsure.insert(id.clone());
                }
            }
        }
        out.retain(|id, lines| !lines.is_empty() || !unsure.contains(id));
        out
    }

    /// The connections recorded last in the file at `path`: where each is, and whether one of
    /// its landings has a release on record. The last one is the one written last.
    fn connections(&self, path: &Path) -> Vec<(PathBuf, Fragment, bool)> {
        let physical = physical_path(path);
        let at = |matches: &dyn Fn(&Path) -> bool| {
            let mut out: Vec<(PathBuf, Fragment, bool)> = Vec::new();
            let mut asked: BTreeMap<&PathBuf, bool> = BTreeMap::new();
            for entry in self.receipts().iter().flat_map(|r| &r.entries) {
                let named = entry.path.file_name() == path.file_name();
                if !named
                    || !*asked
                        .entry(&entry.path)
                        .or_insert_with(|| matches(&entry.path))
                {
                    continue;
                }
                for f in &entry.fragments {
                    let known = out.iter().position(|(_, g, _)| g.locator == f.locator);
                    let was = known.map(|n| out.remove(n));
                    if keep::connection(f).is_none() || was.is_none() && f.sha256.is_none() {
                        continue;
                    }
                    // Of one Continuo gave up the record says only where it is.
                    let f = match was {
                        Some((_, was, _)) if keep::server(f).is_none() => Fragment {
                            sha256: None,
                            ..was
                        },
                        _ => f.clone(),
                    };
                    if keep::server(&f).is_some() {
                        let has = self.evident(&f);
                        out.push((entry.path.clone(), f, has));
                    }
                }
            }
            out
        };
        let here = at(&|p| p == path || physical_path(p) == physical);
        match here.is_empty() {
            false => here,
            // Nothing was written here yet: the file had another name.
            true => at(&|_| true),
        }
    }

    /// The secrets released into the file at `path` that no connection with a release on record
    /// there takes now: nobody else looks for them.
    pub(super) fn strays(&self, path: &Path) -> BTreeSet<String> {
        let known = self.strays.borrow().get(path).cloned();
        known.unwrap_or_else(|| {
            let mut all = self.traced(path);
            if !all.is_empty() {
                for (at, f, has) in self.connections(path) {
                    if has && physical_path(&at) == physical_path(path) {
                        let uses = self.uses(&f);
                        all.retain(|id| !uses.contains(id));
                    }
                }
            }
            self.strays
                .borrow_mut()
                .insert(path.to_owned(), all.clone());
            all
        })
    }

    /// The connection that answers for the strays of the file at `path` when none in it has a
    /// release on record: the one written last.
    pub(super) fn bearer(&self, path: &Path) -> Option<Fragment> {
        if self.strays(path).is_empty() {
            return None;
        }
        let mut all = self.connections(path);
        let here = |at: &Path| physical_path(at) == physical_path(path);
        if all.iter().any(|(at, _, has)| *has && here(at)) {
            return None;
        }
        let (at, f, _) = all.pop()?;
        Some(match here(&at) {
            true => f,
            // On record under the old name only.
            false => Fragment { sha256: None, ..f },
        })
    }

    /// Whether `f` answers for the strays of its file although none of its landings has a release
    /// on record.
    pub(super) fn bears(&self, path: &Path, f: &Fragment) -> bool {
        self.bearer(path).is_some_and(|b| b.locator == f.locator)
    }
}
