//! What stayed at a place a landing left (docs/m1-interfaces.md §12.21): the layout dropped it
//! or it moved, and something of it could not go along. The effective ledger keeps the place and
//! the writer's records say what is there. Rounds, `local.status` and `local.apply` judge it
//! anew every time. What is no longer there loses its record without a question; the rest waits
//! for the person, who takes it away with `local.apply` or settles an edit with `local.reclaim`.
use crate::{
    v2::{
        adapter::{
            host::{AdapterHost, HostView},
            planner::retire::{released, removal, retire, Region, Retired, Users},
            transforms,
        },
        contract::{
            view, Changeset, FieldRule, FileChange, Fragment, Instance, Ownership, PathScope,
        },
        effective::{held::read_node, Landing, Ledger},
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Result as Io},
    path::Path,
};

/// A place a landing of this machine left, with every region it still has on record there.
#[derive(Debug, Clone)]
pub struct Left {
    pub place: Landing,
    pub regions: BTreeSet<Region>,
}

/// Whether a recorded region is still there. Only what can be read says no.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    There,
    Gone,
    Unknown,
}

fn writes(host: &AdapterHost, instance: &Instance) -> Vec<PathScope> {
    host.scope(instance).map(|s| s.write).unwrap_or_default()
}

/// Where the landings of this machine write now, by ID.
struct Now(BTreeMap<String, Vec<PathScope>>);

impl Now {
    fn new(ledger: &Ledger, host: &AdapterHost) -> Self {
        let landings = ledger.landings.iter();
        Self(
            landings
                .map(|(id, l)| (id.clone(), writes(host, &l.instance)))
                .collect(),
        )
    }

    /// Whether a recorded reader of `f` has it where it is now. Such a landing keeps it or gives
    /// it up; nobody else left it behind.
    fn used(&self, path: &Path, f: &Fragment) -> bool {
        let mut scopes = f.readers.iter().filter_map(|r| self.0.get(r));
        scopes.any(|scope| view::allowed(scope, path))
    }

    fn writes(&self, id: &str, path: &Path) -> bool {
        let scope = self.0.get(id);
        scope.is_some_and(|scope| view::allowed(scope, path))
    }
}

/// Whether `path` was `place`'s.
fn within(place: &Landing, was: &[PathScope], path: &Path) -> bool {
    view::allowed(was, path) || path.starts_with(&place.instance.home)
}

/// Every place of `ledger` something is still recorded for that no landing has now, the newest
/// first.
pub fn left(ledger: &Ledger, owned: &Ownership, host: &AdapterHost) -> Vec<Left> {
    let mut out: Vec<Left> = Vec::new();
    if ledger.left.is_empty() {
        return out;
    }
    let now = Now::new(ledger, host);
    for place in ledger.left.iter().rev() {
        let id = &place.target.id;
        let was = writes(host, &place.instance);
        let mut regions = BTreeSet::new();
        for (path, fragments) in owned.iter().filter(|(p, _)| within(place, &was, p)) {
            let live = fragments.iter().filter(|f| f.sha256.is_some());
            regions.extend(
                live.filter(|f| f.readers.contains(id) && !now.used(path, f))
                    .map(|f| (path.clone(), f.locator.clone())),
            );
        }
        for newer in out.iter().filter(|l| &l.place.target.id == id) {
            regions.retain(|r| !newer.regions.contains(r));
        }
        if !regions.is_empty() {
            out.push(Left {
                place: place.clone(),
                regions,
            });
        }
    }
    out
}

/// `owned` as `changes` leaves it.
pub fn after(owned: &Ownership, changes: &Changeset) -> Ownership {
    let mut owned = owned.clone();
    for c in &changes.changes {
        owned.insert(c.path.clone(), c.fragments.clone());
    }
    owned
}

/// `next` keeps the places it has and `places` as long as `owned` has something there.
pub fn keep(
    next: &mut Ledger,
    places: impl IntoIterator<Item = Landing>,
    owned: &Ownership,
    host: &AdapterHost,
) {
    for place in places {
        next.left.retain(|p| !p.same_place(&place));
        next.left.push(place);
    }
    if !next.left.is_empty() {
        let mut still = left(next, owned, host);
        still.reverse();
        next.left = still.into_iter().map(|l| l.place).collect();
    }
}

/// Nothing is at `path`, and that is certain: the folder it was in can be read, or is itself
/// certainly gone. `home` is the agent's own directory. Where even the folder that one was in is
/// missing, a disk may just not be there.
pub fn missing(path: &Path, home: &Path) -> bool {
    let gone = fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let Some(parent) = path.parent().filter(|_| gone) else {
        return false;
    };
    match fs::read_dir(parent).and_then(|all| all.collect::<Io<Vec<_>>>()) {
        Ok(_) => true,
        Err(e) => e.kind() == ErrorKind::NotFound && path != home && missing(parent, home),
    }
}

impl Left {
    /// Each region, and whether it is there.
    pub fn look(&self, host: &AdapterHost) -> BTreeMap<Region, Found> {
        let scope = host.scope(&self.place.instance).unwrap_or_default();
        let view = HostView::open(&scope.write, &scope.fields).ok();
        let see = |region: &Region| self.see(region, view.as_ref(), &scope.fields);
        let all = self.regions.iter();
        all.map(|r| (r.clone(), see(r))).collect()
    }

    fn see(&self, region: &Region, view: Option<&HostView>, fields: &[FieldRule]) -> Found {
        let (path, locator) = region;
        match fs::symlink_metadata(path) {
            Ok(_) if locator.is_none() => return Found::There,
            Ok(_) => {}
            Err(_) if missing(path, &self.place.instance.home) => return Found::Gone,
            Err(_) => return Found::Unknown,
        }
        let inside = || {
            let op = removal(path, locator.as_deref(), fields)?;
            let node = view?.materializer().current(&op).ok()??;
            transforms::fragment_sha256(&op, Some(&node)).ok()
        };
        match inside() {
            Some(Some(_)) => Found::There,
            Some(None) => Found::Gone,
            None => Found::Unknown,
        }
    }

    /// Take away what is as Continuo wrote it, by the rules of [`retire`]. `found` is what
    /// [`Self::look`] saw, and `users` are the landings of this machine.
    pub fn take(
        &self,
        found: &BTreeMap<Region, Found>,
        changes: &mut Changeset,
        owned: &Ownership,
        users: &Users,
        host: &AdapterHost,
    ) -> Result<Retired> {
        let id = &self.place.target.id;
        let scope = host.scope(&self.place.instance)?;
        let view = HostView::open(&scope.write, &scope.fields)?;
        retire(
            changes,
            owned,
            users,
            view.materializer(),
            &scope.write,
            &scope.fields,
            |reader, path, f| {
                let known = found.get(&(path.to_path_buf(), f.locator.clone()));
                reader == id && known.is_some_and(|found| *found != Found::Unknown)
            },
        )
    }
}

/// Records given up because what they are about is gone, or somebody else's now.
#[derive(Debug, Default)]
pub struct Forgotten(BTreeMap<std::path::PathBuf, Vec<Fragment>>);

/// Drop from `owned` what no longer is left behind (by `target` alone, or by every landing):
/// what is certainly gone from the places `judged` holds for, and the claim to what another
/// landing has now.
pub fn forget(
    ledger: &Ledger,
    owned: &mut Ownership,
    host: &AdapterHost,
    target: Option<&str>,
    judged: impl Fn(&Landing) -> bool,
) -> Forgotten {
    let mut out = Forgotten::default();
    let asked = |place: &Landing| target.is_none_or(|t| t == place.target.id);
    if !ledger.left.iter().any(asked) {
        return out;
    }
    let now = Now::new(ledger, host);
    for place in ledger.left.iter().filter(|p| asked(p)) {
        let id = &place.target.id;
        let was = writes(host, &place.instance);
        for (path, fragments) in owned.iter_mut() {
            if !within(place, &was, path) || now.writes(id, path) {
                continue;
            }
            for f in fragments.iter_mut().filter(|f| f.sha256.is_some()) {
                if f.readers.contains(id) && now.used(path, f) {
                    f.readers.retain(|r| r != id);
                    out.0.entry(path.clone()).or_default();
                }
            }
        }
    }
    for l in left(ledger, owned, host) {
        if !asked(&l.place) || !judged(&l.place) {
            continue;
        }
        let found = l.look(host);
        let gone = found.iter().filter(|(_, found)| **found == Found::Gone);
        for (region, _) in gone {
            let (path, locator) = region;
            let Some(fragments) = owned.get_mut(path) else {
                continue;
            };
            let at = |f: &Fragment| &f.locator == locator && f.sha256.is_some();
            let Some(i) = fragments.iter().position(at) else {
                continue;
            };
            let released = released(&fragments[i]);
            fragments[i].readers.retain(|r| r != &l.place.target.id);
            let records = out.0.entry(path.clone()).or_default();
            if fragments[i].readers.is_empty() {
                fragments.remove(i);
                records.push(released);
            }
        }
    }
    out
}

impl Forgotten {
    /// Write that down with `changes`, planned with the `owned` [`forget`] left.
    pub fn record(&self, changes: &mut Changeset, owned: &Ownership) -> Result<()> {
        for (path, released) in &self.0 {
            if let Some(change) = changes.changes.iter_mut().find(|c| &c.path == path) {
                for f in released {
                    if change.fragments.iter().all(|c| c.locator != f.locator) {
                        change.fragments.push(f.clone());
                    }
                }
                continue;
            }
            let node = read_node(path)?;
            let mut fragments = owned.get(path).cloned().unwrap_or_default();
            fragments.extend(released.iter().cloned());
            changes.changes.push(FileChange {
                path: path.clone(),
                before: node.clone(),
                after: node,
                fragments,
            });
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::missing;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn only_a_folder_that_can_be_read_says_something_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let home = base.join("disk/agent");
        let skill = home.join("skills/fold");
        let doc = skill.join("SKILL.md");
        fs::create_dir_all(&skill).unwrap();
        fs::write(&doc, "Fold once.\n").unwrap();
        assert!(!missing(&doc, &home));
        assert!(missing(&skill.join("other.md"), &home));

        // A folder nobody may list, or enter.
        for mode in [0o300, 0o000] {
            fs::set_permissions(&skill, fs::Permissions::from_mode(mode)).unwrap();
            // The superuser reads everything.
            if fs::read_dir(&skill).is_err() {
                assert!(!missing(&skill.join("other.md"), &home), "{mode:o}");
            }
        }
        fs::set_permissions(&skill, fs::Permissions::from_mode(0o700)).unwrap();

        // The whole folder, up to the agent's own directory.
        fs::remove_dir_all(&skill).unwrap();
        assert!(missing(&doc, &home));
        fs::remove_dir_all(&home).unwrap();
        assert!(missing(&doc, &home));
        assert!(missing(&home, &home));
        // The disk it was on.
        fs::remove_dir(base.join("disk")).unwrap();
        assert!(!missing(&doc, &home));
        assert!(!missing(&home, &home));

        // A link that leads nowhere now.
        std::os::unix::fs::symlink(base.join("away"), base.join("disk")).unwrap();
        assert!(!missing(&doc, &home));
        fs::create_dir_all(base.join("away/agent")).unwrap();
        assert!(missing(&doc, &home));
    }
}
