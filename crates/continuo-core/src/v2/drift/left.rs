//! What stayed at a place a landing left (docs/m1-interfaces.md §12.21): the layout dropped it
//! or it moved, and something of it could not go along. The effective ledger keeps the place and
//! the writer's records say what is there. Rounds, `local.status` and `local.apply` judge it
//! anew every time. What is no longer there loses its record without a question; the rest waits
//! for the person, who takes it away with `local.apply` or settles an edit with `local.reclaim`.
//! What cannot be seen now keeps its record until it can, or until the person lets go of it.
//!
//! One place that cannot be judged says nothing about any other: nothing here fails for all.
use crate::{
    v2::{
        adapter::{
            host::{AdapterHost, HostView},
            planner::retire::{away, released, removal, retire, Region, Retired, Unseen, Users},
            transforms::{self, structured, swap},
        },
        contract::{
            paths::{link_on_the_way, physical_path},
            view, Changeset, FieldRule, FileChange, FileOp, Fragment, Instance, InstanceScope,
            NodeState, Ownership, PathScope, Receipt,
        },
        effective::{held::read_node, Landing, Ledger},
        secrets::sealed::widened,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// A place a landing of this machine left, with every region it still has on record there.
#[derive(Debug, Clone)]
pub struct Left {
    pub place: Landing,
    pub regions: BTreeSet<Region>,
}

/// Whether a recorded region is still there. Only what can be read says no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    There,
    Gone,
    Unseen(Unseen),
}

fn writes(host: &AdapterHost, instance: &Instance) -> Vec<PathScope> {
    host.scope(instance).map(|s| s.write).unwrap_or_default()
}

/// The places of `ledger` something may be recorded at that nobody has now, the oldest first:
/// those landings left, and those of landings nobody writes. On such a one only a takeover that
/// was given back without it can have left anything.
fn places(ledger: &Ledger) -> Vec<Landing> {
    let mut all = ledger.left.clone();
    for (_, landing) in ledger.landings.iter().filter(|(id, l)| idle(ledger, id, l)) {
        if !all.iter().any(|p| p.same_place(landing)) {
            all.push(landing.place());
        }
    }
    all
}

fn idle(ledger: &Ledger, id: &str, landing: &Landing) -> bool {
    !ledger.started(id, &landing.instance)
}

/// Where the landings of this machine write now, by ID.
struct Now(BTreeMap<String, Vec<PathScope>>);

impl Now {
    fn new(ledger: &Ledger, host: &AdapterHost) -> Self {
        let landings = ledger.landings.iter();
        Self(
            landings
                .filter(|(id, l)| !idle(ledger, id, l))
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

    /// Whether `id` has `f` of `path` on record under the name the file has now.
    fn respelled(&self, owned: &Ownership, id: &String, path: &Path, f: &Fragment) -> bool {
        let owned = owned.iter().map(|(at, all)| (at, all.as_slice()));
        let scope = self.0.get(id);
        let now = scope.and_then(|now| respelled(owned, now, path));
        let mut now = now.into_iter().flatten().filter(|it| it.sha256.is_some());
        now.any(|it| it.locator == f.locator && it.readers.contains(id))
    }
}

/// What is on record for the file at `path` under the spelling a landing that writes `now` uses.
/// Where a disk does not tell upper case from lower, a directory whose name got other letters is
/// still found under the old one: that is the landing's own file and nothing it left behind.
pub fn respelled<'a>(
    mut owned: impl Iterator<Item = (&'a PathBuf, &'a [Fragment])>,
    now: &[PathScope],
    path: &Path,
) -> Option<&'a [Fragment]> {
    if view::allowed(now, path) {
        return None;
    }
    let same = |at: &Path| {
        at.as_os_str().eq_ignore_ascii_case(path)
            && view::allowed(now, at)
            && physical_path(at) == physical_path(path)
    };
    owned.find(|(at, _)| same(at)).map(|(_, all)| all)
}

/// Whether `path` was `place`'s.
fn within(place: &Landing, was: &[PathScope], path: &Path) -> bool {
    view::allowed(was, path) || path.starts_with(&place.instance.home)
}

/// Every place of `ledger` something is still recorded for that no landing has now, the newest
/// first.
pub fn left(ledger: &Ledger, owned: &Ownership, host: &AdapterHost) -> Vec<Left> {
    let mut out: Vec<Left> = Vec::new();
    let all = places(ledger);
    if all.is_empty() {
        return out;
    }
    let now = Now::new(ledger, host);
    let places: Vec<_> = (all.iter().rev())
        .map(|place| (place, writes(host, &place.instance)))
        .collect();
    for (place, was) in &places {
        let id = &place.target.id;
        // One root may have been left twice, with its skills in another directory each time.
        let others = |path: &Path| {
            let its =
                |(p, was): &(&Landing, Vec<_>)| &p.target.id == id && view::allowed(was, path);
            !view::allowed(was, path) && places.iter().any(its)
        };
        let mut regions = BTreeSet::new();
        let within = |p: &Path| within(place, was, p) && !others(p);
        for (path, fragments) in owned.iter().filter(|(p, _)| within(p)) {
            let live = fragments.iter().filter(|f| f.sha256.is_some());
            regions.extend(
                live.filter(|f| f.readers.contains(id) && !now.used(path, f))
                    .filter(|f| !now.respelled(owned, id, path, f))
                    .map(|f| (path.clone(), f.locator.clone())),
            );
        }
        for newer in out.iter().filter(|l| &l.place.target.id == id) {
            regions.retain(|r| !newer.regions.contains(r));
        }
        if !regions.is_empty() {
            out.push(Left {
                place: (*place).clone(),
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
        let still = left(next, owned, host).into_iter().rev();
        let still: Vec<_> = still.map(|l| l.place).collect();
        next.left.retain(|p| still.contains(p));
    }
}

/// Whether `node`, which has nothing where `op` looks, has nothing at all there: neither the
/// file nor the table the key was in says anything.
fn says_nothing(op: &FileOp, node: &NodeState) -> Option<bool> {
    let NodeState::File { content, .. } = node else {
        return None;
    };
    let text = std::str::from_utf8(content).ok()?;
    let FileOp::StructKey {
        format, pointer, ..
    } = op
    else {
        return Some(text.trim().is_empty());
    };
    let doc = structured::parse_document(*format, Some(text)).ok()?;
    if doc.as_object()?.is_empty() {
        return Some(true);
    }
    let mut at = &doc;
    let segments = structured::parse_pointer(pointer).ok()?;
    for name in &segments[..segments.len() - 1] {
        match at.get(name) {
            None => return Some(false),
            Some(table) if table.is_null() => return Some(true),
            // Something else is where the table was.
            Some(table) if !table.is_object() => return None,
            Some(table) => at = table,
        }
    }
    Some(false)
}

/// The directory of `place` is there, and nothing Continuo wrote for it there is any more.
pub fn emptied(place: &Landing, owned: &Ownership, host: &AdapterHost) -> bool {
    let mut regions = BTreeSet::new();
    for (path, all) in owned {
        let mine = |f: &&Fragment| f.sha256.is_some() && f.readers.contains(&place.target.id);
        if path.starts_with(&place.instance.home) {
            let mine = all.iter().filter(mine);
            regions.extend(mine.map(|f| (path.clone(), f.locator.clone())));
        }
    }
    let place = place.place();
    let all = Left { place, regions }.look(owned, host);
    let gone = |found: &Found| matches!(found, Found::Gone | Found::Unseen(Unseen::Empty(_)));
    !all.is_empty() && all.values().all(gone)
}

impl Left {
    /// Each region, and whether it is there.
    pub fn look(&self, owned: &Ownership, host: &AdapterHost) -> BTreeMap<Region, Found> {
        let scope = host.scope(&self.place.instance).unwrap_or_default();
        let view = HostView::open(&scope.write, &scope.fields).ok();
        let home = &self.place.instance.home;
        let link = link_on_the_way(host.user_home(), home).map(Unseen::Link);
        let gone = || away(&Ownership::new(), &home.join("it"));
        let hidden = link.or_else(|| gone().filter(|why| matches!(why, Unseen::Folder(_))));
        let see = |region: &Region| match &hidden {
            Some(why) => Found::Unseen(why.clone()),
            None => self.see(owned, region, host, view.as_ref(), &scope.fields),
        };
        let all = self.regions.iter();
        all.map(|r| (r.clone(), see(r))).collect()
    }

    fn see(
        &self,
        owned: &Ownership,
        region: &Region,
        host: &AdapterHost,
        view: Option<&HostView>,
        fields: &[FieldRule],
    ) -> Found {
        let (path, locator) = region;
        if let Some(link) = link_on_the_way(host.user_home(), path) {
            if &link != path || locator.is_some() || !swap::linked(owned, path) {
                return Found::Unseen(Unseen::Link(link));
            }
        }
        match fs::symlink_metadata(path) {
            Ok(_) if locator.is_none() => return Found::There,
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return away(owned, path).map_or(Found::Gone, Found::Unseen)
            }
            Err(_) => return Found::Unseen(Unseen::Unread(path.clone())),
        }
        let inside = || {
            let op = removal(path, locator.as_deref(), fields)?;
            let node = view?.materializer().current(&op).ok()??;
            Some(match transforms::fragment_sha256(&op, Some(&node)).ok()? {
                Some(_) => Found::There,
                None if says_nothing(&op, &node)? => Found::Unseen(Unseen::Empty(path.clone())),
                None => Found::Gone,
            })
        };
        inside().unwrap_or_else(|| Found::Unseen(Unseen::Unread(path.clone())))
    }

    /// Take away what is as Continuo wrote it, by the rules of [`retire`]. `found` is what
    /// [`Self::look`] saw, `users` are the landings of this machine, `scope` is what of this
    /// place may be opened and `home` the directory of the user.
    pub fn take(
        &self,
        found: &BTreeMap<Region, Found>,
        changes: &mut Changeset,
        owned: &Ownership,
        users: &Users,
        scope: &InstanceScope,
        home: &Path,
    ) -> Result<Retired> {
        let id = &self.place.target.id;
        let view = HostView::open(&scope.write, &scope.fields)?;
        retire(
            changes,
            owned,
            users,
            view.materializer(),
            &scope.write,
            &scope.fields,
            home,
            |reader, path, f| {
                let known = found.get(&(path.to_path_buf(), f.locator.clone()));
                reader == id && matches!(known, Some(Found::There | Found::Gone))
            },
        )
    }
}

/// Records given up because what they are about is gone, or somebody else's now, with the node
/// as it was then.
#[derive(Debug, Default)]
pub struct Forgotten(BTreeMap<PathBuf, (Option<NodeState>, Vec<Fragment>)>);

/// Drop from `owned` what no longer is left behind (by `target` alone, or by every landing):
/// what is certainly gone from the places `judged` holds for, and the claim to what another
/// landing has now. What a landing `writes_again` now finds its place free as well where nothing
/// can be seen because nothing is there; the new record is about the same place. Writing
/// anything else says nothing about it. A record whose node cannot be read stays.
pub fn forget(
    ledger: &Ledger,
    owned: &mut Ownership,
    host: &AdapterHost,
    target: Option<&str>,
    judged: impl Fn(&Landing) -> bool,
    writes_again: impl Fn(&str, &Region) -> bool,
) -> Forgotten {
    let mut out = Forgotten::default();
    let asked = |place: &Landing| target.is_none_or(|t| t == place.target.id);
    if !places(ledger).iter().any(asked) {
        return out;
    }
    let now = Now::new(ledger, host);
    let read = |path: &Path| match link_on_the_way(host.user_home(), path) {
        Some(link) if link != path => None,
        _ => read_node(path).ok(),
    };
    for place in ledger.left.iter().filter(|p| asked(p)) {
        let id = &place.target.id;
        let was = writes(host, &place.instance);
        for (path, fragments) in owned.iter_mut() {
            let mut claims = fragments.iter().filter(|f| f.sha256.is_some());
            if !within(place, &was, path)
                || now.writes(id, path)
                || !claims.any(|f| f.readers.contains(id) && now.used(path, f))
            {
                continue;
            }
            let Some(node) = read(path) else {
                continue;
            };
            for f in fragments.iter_mut().filter(|f| f.sha256.is_some()) {
                if now.used(path, f) {
                    f.readers.retain(|r| r != id);
                }
            }
            out.0.entry(path.clone()).or_insert((node, Vec::new()));
        }
    }
    for l in left(ledger, owned, host) {
        if !asked(&l.place) || !judged(&l.place) {
            continue;
        }
        let gone = |(region, found): &(Region, Found)| match found {
            Found::Gone => true,
            Found::Unseen(why) => why.free() && writes_again(&l.place.target.id, region),
            Found::There => false,
        };
        for (region, _) in l.look(owned, host).into_iter().filter(gone) {
            let (path, locator) = region;
            let (Some(fragments), Some(node)) = (owned.get_mut(&path), read(&path)) else {
                continue;
            };
            let at = |f: &Fragment| f.locator == locator && f.sha256.is_some();
            let Some(i) = fragments.iter().position(at) else {
                continue;
            };
            let released = released(&fragments[i]);
            fragments[i].readers.retain(|r| r != &l.place.target.id);
            let (_, records) = out.0.entry(path).or_insert((node, Vec::new()));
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
    pub fn record(&self, changes: &mut Changeset, owned: &Ownership) {
        for (path, (node, released)) in &self.0 {
            if let Some(change) = changes.changes.iter_mut().find(|c| &c.path == path) {
                for f in released {
                    if change.fragments.iter().all(|c| c.locator != f.locator) {
                        change.fragments.push(f.clone());
                    }
                }
                continue;
            }
            let mut fragments = owned.get(path).cloned().unwrap_or_default();
            fragments.extend(released.iter().cloned());
            changes.changes.push(FileChange {
                path: path.clone(),
                before: node.clone(),
                after: node.clone(),
                fragments,
            });
        }
    }
}

/// Take back into `owned` what `target` once had at `instance` and lost its record of when it
/// was gone, where it is there again exactly as Continuo wrote it and the target `renders` it.
/// What a person let go of stays theirs.
pub fn recall(
    owned: &mut Ownership,
    receipts: &[Receipt],
    host: &AdapterHost,
    target: &str,
    instance: &Instance,
    renders: impl Fn(&Path, &Option<String>) -> bool,
) {
    let mut known: BTreeMap<Region, (Fragment, bool)> = BTreeMap::new();
    for entry in receipts.iter().flat_map(|r| &r.entries) {
        known.retain(|(path, locator), (_, given_up)| {
            let same = |f: &&Fragment| &f.locator == locator;
            path != &entry.path
                || match entry.fragments.iter().find(same) {
                    // One nobody reads any more was given back to the agent (`own::put_back`).
                    Some(f) if f.sha256.is_none() && f.readers.is_empty() => false,
                    Some(f) => {
                        *given_up = f.sha256.is_none();
                        true
                    }
                    None => *given_up,
                }
        });
        for f in entry.fragments.iter().filter(|f| f.sha256.is_some()) {
            let region = (entry.path.clone(), f.locator.clone());
            known.insert(region, (f.clone(), false));
        }
    }
    let Ok(scope) = host.scope(instance) else {
        return;
    };
    let Ok(view) = HostView::open(&scope.write, &scope.fields) else {
        return;
    };
    // Every region this target gave up, and whether it is as it was; `None` when it is not there.
    let mut back: BTreeMap<Region, (Fragment, Option<bool>)> = BTreeMap::new();
    for ((path, locator), (f, given_up)) in known {
        if !given_up
            || !f.readers.iter().any(|r| r == target)
            || !view::allowed(&scope.write, &path)
            || !renders(&path, &locator)
        {
            continue;
        }
        let hidden = link_on_the_way(host.user_home(), &path).is_some_and(|link| link != path);
        let same = || {
            let op = removal(&path, locator.as_deref(), &scope.fields)?;
            let node = view.materializer().current(&op).ok()??;
            let whole = locator.is_none() && widened(&node, f.sha256.as_deref()?);
            let now = transforms::fragment_sha256(&op, Some(&node)).ok()??;
            Some(whole || Some(now) == f.sha256)
        };
        let same = if hidden { Some(false) } else { same() };
        back.insert((path, locator), (f, same));
    }
    // A skill is one thing: its folder says nothing without a file of it, and one that is not as
    // it was leaves all of it to the person.
    let folder = NodeState::Dir.sha256();
    let ours = |region: &Region| {
        let is_folder = |f: &Fragment| f.sha256.as_deref() == Some(folder.as_str());
        let top = (back.iter())
            .filter(|((at, _), (f, _))| is_folder(f) && region.0.starts_with(at))
            .map(|((at, _), _)| at)
            .min();
        let Some(top) = top else {
            return true;
        };
        let inside = || back.iter().filter(|((at, _), _)| at.starts_with(top));
        inside().all(|(_, (_, same))| *same != Some(false))
            && inside().any(|(_, (f, same))| *same == Some(true) && !is_folder(f))
    };
    for (region, (f, same)) in &back {
        if *same == Some(true) && ours(region) {
            let fragments = owned.entry(region.0.clone()).or_default();
            fragments.retain(|r| r.locator != region.1);
            fragments.push(Fragment {
                readers: vec![target.to_owned()],
                ..f.clone()
            });
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    /// `skills/fold` with a file, on record as Continuo's own.
    fn owned(skills: &Path) -> Ownership {
        let node = |node: &NodeState| Fragment {
            locator: None,
            sources: Vec::new(),
            readers: vec!["hermes".to_owned()],
            sha256: Some(node.sha256()),
            mode: None,
        };
        let fold = skills.join("fold");
        let doc = NodeState::file_mode(b"Fold once.\n".to_vec(), 0o600);
        [
            (fold.join("SKILL.md"), vec![node(&doc)]),
            (fold, vec![node(&NodeState::Dir)]),
        ]
        .into()
    }

    #[test]
    fn only_a_folder_that_can_be_read_says_something_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap().join("agent");
        let skills = home.join("skills");
        let fold = skills.join("fold");
        let doc = fold.join("SKILL.md");
        let owned = owned(&skills);
        fs::create_dir_all(&fold).unwrap();
        assert_eq!(away(&owned, &doc), None);

        // A folder nobody may list, or enter. The superuser reads everything.
        for mode in [0o300, 0o000] {
            fs::set_permissions(&fold, fs::Permissions::from_mode(mode)).unwrap();
            if fs::read_dir(&fold).is_err() {
                let unread = Some(Unseen::Unread(fold.clone()));
                assert_eq!(away(&owned, &doc), unread, "{mode:o}");
            }
        }
        fs::set_permissions(&fold, fs::Permissions::from_mode(0o700)).unwrap();

        // The folder Continuo made, with everything in it.
        fs::remove_dir(&fold).unwrap();
        assert_eq!(away(&owned, &doc), None);
        assert_eq!(away(&owned, &fold), None);
        // The one it was put into, or the agent: whatever was there may come back.
        for folder in [&skills, &home] {
            fs::remove_dir(folder).unwrap();
            let missing = Some(Unseen::Folder(folder.clone()));
            assert_eq!(away(&owned, &doc), missing);
            assert_eq!(away(&owned, &fold), missing);
        }
    }

    #[test]
    fn a_file_without_a_word_does_not_say_the_key_is_gone() {
        use crate::v2::contract::StructFormat::{Json, Toml, Yaml};
        let says = |format, text: &str| {
            let op = FileOp::StructKey {
                path: "/x/config".into(),
                format,
                pointer: "/mcp_servers/crane".into(),
                value: None,
            };
            says_nothing(&op, &NodeState::file_mode(text.as_bytes().to_vec(), 0o600))
        };
        for (format, text) in [
            (Yaml, ""),
            (Yaml, " \n"),
            (Yaml, "mcp_servers:\n"),
            (Yaml, "model: fictional\nmcp_servers: null\n"),
            (Json, "{}\n"),
            (Json, "{\"mcp_servers\": null}"),
            (Toml, "# only this\n"),
        ] {
            assert_eq!(says(format, text), Some(true), "{text:?}");
        }
        for (format, text) in [
            (Yaml, "model: fictional\n"),
            (Yaml, "mcp_servers: {}\n"),
            (Yaml, "mcp_servers: {mine: {command: q}}\n"),
            (Json, "{\"mcp_servers\": {}}"),
            (Toml, "[mcp_servers]\n"),
        ] {
            assert_eq!(says(format, text), Some(false), "{text:?}");
        }
        for (format, text) in [(Yaml, "mcp_servers: [crane]\n"), (Yaml, "mcp_servers: {cr")] {
            assert_eq!(says(format, text), None, "{text:?}");
        }
    }

    #[test]
    fn a_link_on_the_way_is_found_before_what_is_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("real/agent/skills")).unwrap();
        // The home of the user may itself be reached through a link.
        symlink(base.join("real"), base.join("home")).unwrap();
        let home = base.join("home");
        let doc = home.join("agent/skills/fold/SKILL.md");
        assert_eq!(link_on_the_way(&home, &doc), None);
        let fold = home.join("agent/skills/fold");
        symlink(base.join("nowhere"), &fold).unwrap();
        assert_eq!(link_on_the_way(&home, &doc), Some(fold.clone()));
        assert_eq!(link_on_the_way(&home, &fold), Some(fold));
    }
}
