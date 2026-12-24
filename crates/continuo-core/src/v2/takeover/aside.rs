//! What a revert leaves alone because it cannot be written now: a file with a hard link, a
//! locked one, a directory nobody may write in or that is not there (docs/m1-interfaces.md
//! §12.37). The person mends the place first, or names it in `keep` and gets the rest back.
use super::*;
use crate::v2::adapter::host::{away, Obstacle};

const AWAY: &str =
    "这个目录现在不在，里面的内容看不到（可能是外接盘没插上，或者被挪走了）；把它放回来就能退";

/// A place that cannot be written now, and what helps, for the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unwritable {
    pub path: PathBuf,
    pub reason: String,
}

/// Per place, why it cannot be written, and the nodes that wait for it.
#[derive(Default)]
pub(super) struct Aside(BTreeMap<PathBuf, (String, BTreeSet<PathBuf>)>);

impl Aside {
    fn add(&mut self, place: &Path, why: &str, node: &Path) {
        let place = self.0.entry(place.to_path_buf());
        let (_, nodes) = place.or_insert_with(|| (why.to_owned(), BTreeSet::new()));
        nodes.insert(node.to_path_buf());
    }

    /// Whether the node at `path`, where nothing is now, is only out of sight with a directory
    /// that is not there. It waits for that one then, unless the takeover took the directory
    /// away itself or put a link in its place, or made it.
    pub fn away(&mut self, owned: &Ownership, nodes: &[store::BackedNode], path: &Path) -> bool {
        let there = Some(NodeState::Dir.sha256());
        let known = |dir: &Path| {
            let mut all = nodes.iter().filter(|n| n.path == dir);
            all.any(|n| n.before.is_none() || n.after_sha256 != there)
        };
        let Some(o) = away(owned, path).filter(|o| !known(&o.at)) else {
            return false;
        };
        self.add(&o.at, AWAY, path);
        true
    }

    /// Take out of `changes` what cannot be written, with everything below it. What is on record
    /// there stays on record: it is still as Continuo left it, or as somebody edited it.
    pub fn take(&mut self, host: &AdapterHost, changes: &mut Vec<FileChange>) {
        let all = Changeset {
            changes: std::mem::take(changes),
            ..Changeset::default()
        };
        let stuck = host.unwritable(&all).into_iter();
        let stuck: BTreeMap<PathBuf, Obstacle> = stuck.map(|(c, o)| (c.path.clone(), o)).collect();
        *changes = all.changes;
        changes.retain(|c| {
            let Some(o) = c.path.ancestors().find_map(|at| stuck.get(at)) else {
                return true;
            };
            self.add(&o.at, &o.why, &c.path);
            false
        });
    }

    pub fn places(&self) -> impl Iterator<Item = &PathBuf> {
        self.0.keys()
    }

    /// Whether the node at `path` waits for one of the places.
    pub fn holds(&self, path: &Path) -> bool {
        self.0.values().any(|(_, nodes)| nodes.contains(path))
    }

    /// What waits for `place`.
    pub fn behind(&self, place: &Path) -> impl Iterator<Item = &PathBuf> {
        self.0.get(place).into_iter().flat_map(|(_, nodes)| nodes)
    }

    pub fn listed(&self) -> Vec<Unwritable> {
        let row = |(path, (why, _)): (&PathBuf, &(String, BTreeSet<PathBuf>))| Unwritable {
            path: path.clone(),
            reason: why.clone(),
        };
        self.0.iter().map(row).collect()
    }
}

/// `path：reason`, one after the other.
pub(super) fn words<'a>(places: impl IntoIterator<Item = &'a Unwritable>) -> String {
    let each = places.into_iter();
    let each: Vec<String> = each
        .map(|u| format!("{}：{}", u.path.display(), u.reason))
        .collect();
    each.join("；")
}

impl RevertPreview {
    /// The refusal when nothing but places that cannot be written is in the way.
    pub(in crate::v2) fn only_unwritable(&self) -> Option<crate::Error> {
        if self.edited_copies.iter().any(|copy| copy.choice.is_none()) {
            return None;
        }
        let open = |path: &&PathBuf| !self.kept.contains(path) && !self.replaced.contains(path);
        let place = |path: &PathBuf| self.unwritable.iter().find(|u| &u.path == path);
        let open = self.external_conflicts.iter().filter(open);
        let open: Vec<&Unwritable> = open.map(place).collect::<Option<_>>()?;
        (!open.is_empty()).then(|| cannot_write(open))
    }
}

/// Nothing was written, and nothing is wrong with the batch.
pub(super) fn cannot_write<'a>(places: impl IntoIterator<Item = &'a Unwritable>) -> crate::Error {
    let places: Vec<&Unwritable> = places.into_iter().collect();
    let why = words(places.iter().copied());
    Code::Blocked
        .err(format!(
            "还不能退回，什么都没写。{why}。也可以对它选「留现在的」，其余的照常退回"
        ))
        .details(serde_json::json!({ "unwritable": places }))
}
