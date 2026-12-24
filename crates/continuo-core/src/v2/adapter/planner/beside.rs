//! What landings want at the places they share: every Codex profile reads one `AGENTS.md` and
//! one skill directory. Such a place holds one content (docs/m1-interfaces.md §12.34).
use super::{super::host::MaterializeView, PhysicalPaths};
use crate::{
    v2::{
        adapter::transforms,
        contract::{EntryKind, FileOp, FragmentSource, Ownership, Plan, PlanOp},
        effects::Slot,
    },
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// A physical path and, inside a shared file, the region.
pub type Place = (PathBuf, Option<String>);

/// What one landing renders at a place.
#[derive(Debug, Clone)]
pub struct Want {
    pub op: FileOp,
    pub sources: Vec<FragmentSource>,
}

type Versions<'a> = BTreeSet<(Option<Slot>, &'a str, &'a str)>;

fn versions(sources: &[FragmentSource]) -> Versions<'_> {
    let slot = |kind: EntryKind| Slot::of(kind).first().copied();
    (sources.iter())
        .map(|s| (slot(s.kind), s.id.as_str(), s.sha256.as_str()))
        .collect()
}

/// A skill package: what counts is its version, not where a link leads or how it is installed.
fn package(op: &FileOp) -> bool {
    matches!(op, FileOp::Symlink { .. } | FileOp::Dir { .. })
}

impl Want {
    pub fn same(&self, other: &Want) -> bool {
        if package(&self.op) || package(&other.op) {
            return versions(&self.sources) == versions(&other.sources);
        }
        self.op == super::with_path(other.op.clone(), self.op.path().to_path_buf())
    }

    /// Entries that are not the same version in both.
    pub fn differs(&self, other: &Want) -> BTreeSet<(Slot, String)> {
        let (a, b) = (versions(&self.sources), versions(&other.sources));
        (a.symmetric_difference(&b))
            .filter_map(|(slot, id, _)| Some(((*slot)?, (*id).to_owned())))
            .collect()
    }

    /// Whether the place holds this already.
    pub fn is_there(&self, owned: &Ownership, view: &MaterializeView<'_>) -> Result<bool> {
        if package(&self.op) {
            let recorded = owned.get(self.op.path()).into_iter().flatten();
            let mut recorded = recorded.filter(|f| f.locator.is_none() && f.sha256.is_some());
            return Ok(recorded.any(|f| versions(&f.sources) == versions(&self.sources)));
        }
        let now = view.current(&self.op)?;
        let then = view.apply(&self.op, now.as_ref())?;
        let digest = |node| transforms::fragment_sha256(&self.op, node);
        Ok(digest(now.as_ref())? == digest(then.as_ref())?)
    }
}

/// Whether `planned` is on record at its place for `target` at the same version, and still there
/// as recorded: what may only be led elsewhere, never written anew.
pub fn stands(
    planned: &PlanOp,
    target: &str,
    owned: &Ownership,
    view: &MaterializeView<'_>,
) -> Result<bool> {
    let (op, recorded) = (&planned.op, owned.get(planned.op.path()));
    let whole = matches!(op, FileOp::Dir { .. });
    let now = match whole {
        true => None,
        false => transforms::fragment_sha256(op, view.current(op)?.as_ref())?,
    };
    Ok(recorded.into_iter().flatten().any(|f| {
        f.locator == op.locator()
            && f.sha256.is_some()
            && f.readers.iter().any(|r| r == target)
            && versions(&f.sources) == versions(&planned.sources)
            && (whole || f.sha256 == now)
    }))
}

pub fn wants(plan: &Plan) -> Result<BTreeMap<Place, Want>> {
    let paths = PhysicalPaths::from_fs();
    let mut out = BTreeMap::new();
    for PlanOp { op, sources } in &plan.ops {
        if !matches!(op, FileOp::Remove { .. }) {
            let want = Want {
                op: op.clone(),
                sources: sources.clone(),
            };
            out.insert((paths.resolve(op.path())?, op.locator()), want);
        }
    }
    Ok(out)
}
