//! Which secrets a release wrote into a file and nobody saw gone since, by name alone. The record
//! goes by the file: whichever connection or landing it was, whoever has the connection now, and
//! under whatever name its directory goes, all of them are looked for in it. One is taken off
//! only once the file has none of its values, or a person looked where this machine cannot.
use super::{keep::Released, *};
use crate::v2::{
    adapter::host::AdapterHost,
    contract::{
        paths::{identity, physical_path},
        Fragment, LocalPaths, Receipt,
    },
};

/// Stands for whatever was released before there was this record. No library has it, so nobody
/// but a person can say that it is gone.
const UNKNOWN: &str = "";

/// What was released into one file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    /// Its directory, which keeps this when it gets another name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dir: Option<u64>,
    pub secrets: BTreeSet<String>,
}
pub type Traces = BTreeMap<PathBuf, Trace>;

fn dir(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path.parent()?).ok()?;
    Some(identity(&meta).1).filter(|id| *id != 0)
}

/// Whether the record at `at` is about the file at `path`.
fn same(at: &Path, trace: &Trace, path: &Path) -> bool {
    let physical = physical_path(path);
    at == physical
        || at.file_name() == path.file_name() && trace.dir.is_some() && trace.dir == dir(&physical)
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
        let unknown = || Trace {
            dir: None,
            secrets: [UNKNOWN.to_owned()].into(),
        };
        let receipts = Writer::new(paths).receipts()?;
        let files = written(paths, &receipts).into_iter();
        live.released_secrets = Some(files.map(|at| (at, unknown())).collect());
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
    let trace = record(live, paths)?.entry(physical_path(path)).or_default();
    trace.dir = dir(path);
    trace.secrets.extend(secrets);
    Ok(())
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
                let there = all.iter().filter(|(at, trace)| same(at, trace, old));
                let secrets: BTreeSet<String> =
                    there.flat_map(|(_, t)| t.secrets.iter().cloned()).collect();
                if !secrets.is_empty() {
                    more.push((physical_path(new), secrets));
                }
            }
        }
    }
    for (at, secrets) in more {
        let trace = all.entry(at.clone()).or_default();
        trace.dir = dir(&at);
        trace.secrets.extend(secrets);
    }
}

/// `next` takes the place of `now` with an older state. What was released since is on record as
/// before, but for the files `restored` says are what they were before any of it.
pub(crate) fn carry(
    next: &mut effective::Ledger,
    now: &effective::Ledger,
    restored: impl Fn(&Path) -> bool,
) {
    let Some(all) = &now.released_secrets else {
        next.released_secrets = None;
        return;
    };
    let mut kept = next.released_secrets.take().unwrap_or_default();
    kept.retain(|at, _| !restored(at));
    for (at, trace) in all.iter().filter(|(at, _)| !restored(at)) {
        let into = kept.entry(at.clone()).or_default();
        into.dir = trace.dir;
        into.secrets.extend(trace.secrets.iter().cloned());
    }
    next.released_secrets = Some(kept);
}

/// Take off what is not in a file any more once it is as `read` says, however it came to be
/// there. What a connection with a release on record takes now stays.
pub(crate) fn settle(
    next: &mut effective::Ledger,
    host: &AdapterHost,
    paths: &LocalPaths,
    env: Option<&ServiceEnv>,
    read: &dyn Fn(&Path) -> Result<Option<NodeState>>,
) {
    let gone: Vec<(PathBuf, BTreeSet<String>)> = {
        let released = Released::new(next, host, paths, env);
        let files = next.released_secrets.iter().flatten();
        let gone = files.filter_map(|(at, _)| {
            let strays = released.strays(at);
            let clean = !strays.is_empty() && released.clean(at, &strays, &read(at));
            clean.then(|| (at.clone(), strays))
        });
        gone.collect()
    };
    for (path, secrets) in gone {
        forget(next, &path, |id| !secrets.contains(id));
    }
}

/// Of the file at `path` only the secrets `stays` is true for are on record any longer.
pub(super) fn forget(live: &mut effective::Ledger, path: &Path, stays: impl Fn(&String) -> bool) {
    let Some(all) = &mut live.released_secrets else {
        return;
    };
    all.retain(|at, trace| {
        if same(at, trace, path) {
            trace.secrets.retain(&stays);
        }
        !trace.secrets.is_empty()
    });
}

/// The same for a person who looked at the file: a record is made if there was none.
pub(super) fn looked(
    live: &mut effective::Ledger,
    paths: &LocalPaths,
    path: &Path,
    stays: impl Fn(&String) -> bool,
) -> Result<()> {
    record(live, paths)?;
    forget(live, path, stays);
    Ok(())
}

impl Released<'_> {
    /// Every secret on record for the file at `path`.
    fn traced(&self, path: &Path) -> BTreeSet<String> {
        let Some(all) = &self.live.released_secrets else {
            // Older than the record.
            let written = written(self.paths, self.receipts());
            let unknown = written.contains(&physical_path(path));
            return unknown.then(|| UNKNOWN.to_owned()).into_iter().collect();
        };
        let here = all.iter().filter(|(at, trace)| same(at, trace, path));
        here.flat_map(|(_, trace)| trace.secrets.iter().cloned())
            .collect()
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

    /// Whether `node`, the file at `path`, has none of the secrets `ids`, as far as anybody can
    /// say. What was the person's own before a release is no release.
    fn clean(&self, path: &Path, ids: &BTreeSet<String>, node: &Result<Option<NodeState>>) -> bool {
        let node = match node {
            Ok(Some(node)) => node,
            // With its directory gone nobody knows what is in it.
            Ok(None) => return path.parent().is_some_and(Path::is_dir),
            Err(_) => return false,
        };
        let all = self.connections(path);
        let with = all.iter().rfind(|(_, _, has)| *has).or(all.last());
        let Some((_, f, _)) = with else {
            return false;
        };
        self.none_of(path, f, ids, node)
    }
}
