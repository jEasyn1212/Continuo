//! What leaves this machine with a landing or with an entry, judged by files, links and keys,
//! never by target IDs (docs/m1-interfaces.md §12.21). `local.apply` removes it with the
//! target it writes, `layout.preview_switch` lists it before anything is decided, and both ask
//! the same rule as a round and `sync.decide` do (`planner::retire`).
use super::{effective_ops, targets, Ctx};
use crate::{
    v2::{
        adapter::{
            host::{AdapterHost, HostView},
            planner::retire::{retire, Region, Users},
        },
        contract::{
            api::KeptPackage, paths::physical_path, view, Changeset, Code, Instance, Ownership,
            Plan, ResolvedSkill,
        },
        effective::Ledger,
        layout::single::{self, Expansion, Fate, Retire, Selection},
        library::Reviewed,
        writer::Writer,
    },
    Result,
};
use serde_json::json;
use std::{collections::BTreeSet, path::Path};

fn same_root(a: &Instance, b: &Instance) -> bool {
    a.agent == b.agent && physical_path(&a.home) == physical_path(&b.home)
}

/// The landings of `ledger` as this machine approved them, without `skip`. One that cannot be
/// rendered now counts as using whatever it was ever recorded as reading.
fn approved(ctx: &Ctx, ledger: &Ledger, users: &mut Users, skip: &BTreeSet<String>) {
    let host = AdapterHost::new(ctx.env.home());
    let rendered = ledger.rendered(ctx.env.paths()).unwrap_or_default();
    for id in ledger.landings.keys().filter(|id| !skip.contains(*id)) {
        let landing = rendered.iter().find(|(_, t)| &t.id == id);
        let plan = landing.and_then(|(i, t)| host.render(i, t).ok());
        let skills = landing
            .map(|(_, t)| t.skills.as_slice())
            .unwrap_or_default();
        users.add(id, plan.as_ref().map(|r| &r.plan), skills);
    }
}

/// `local.apply` of one target: who uses each managed region, and the landings it takes over
/// from. `expansion` is the layout this machine follows; `None` renders what is approved.
pub(super) struct Applying {
    pub users: Users,
    /// Landings of the ledger the layout no longer has, whose files this target writes now (a
    /// new ID for the same root). They leave with this confirmation.
    pub replaced: BTreeSet<String>,
}

pub(super) fn applying(
    ctx: &Ctx,
    ledger: &Ledger,
    expansion: Option<&Expansion>,
    owned: &Ownership,
    target: &str,
    plan: &Plan,
    skills: &[ResolvedSkill],
) -> Result<Applying> {
    let mut users = Users::new(&Writer::new(ctx.env.paths()).receipts()?);
    users.add(target, Some(plan), skills);
    let mut replaced = BTreeSet::new();
    for (id, landing) in &ledger.landings {
        let Some(expansion) = expansion.filter(|_| id != target) else {
            continue;
        };
        let now = expansion.get(id).and_then(|l| l.target.as_ref());
        let stays = now.is_some_and(|t| {
            t.agent == landing.instance.agent
                && physical_path(&t.home) == physical_path(&landing.instance.home)
        });
        let taken = owned.iter().any(|(path, fragments)| {
            fragments.iter().any(|f| {
                f.sha256.is_some()
                    && f.readers.contains(id)
                    && users.renders(target, path, &f.locator)
            })
        });
        if stays || !taken {
            continue;
        }
        if expansion.get(id).is_some() {
            // Its new place is not written yet, so its old one cannot simply be taken.
            return Err(Code::Blocked
                .err("another target of this layout moves away from these files; both change together")
                .details(json!({
                    "target": target,
                    "moves": id,
                    "next": "run sync.run, then accept the change with sync.decide",
                })));
        }
        replaced.insert(id.clone());
    }
    let mut skip = replaced.clone();
    skip.insert(target.to_owned());
    approved(ctx, ledger, &mut users, &skip);
    Ok(Applying { users, replaced })
}

/// What becomes of the files of landings that leave, and the changes that carry it out.
pub(super) struct Fates {
    pub retire: Vec<Retire>,
    /// Skills that stay as a whole.
    pub kept: Vec<KeptPackage>,
    pub changes: Changeset,
}

/// What accepting the layout of `selection` in `library` does to the files of the landings that
/// leave (`leaving`, by ID) or move to another root: the same judgement as `sync.decide` makes.
/// `library` has its encrypted entries opened.
pub(super) fn fates(
    ctx: &Ctx,
    library: &Reviewed<'_>,
    selection: &Selection,
    owned: &Ownership,
    leaving: &BTreeSet<String>,
) -> Result<Fates> {
    let env = ctx.env;
    let ledger = effective_ops::ledger(env)?;
    let expansion = single::expand(library, env.home(), selection, &targets::rules())?;
    let (ready, absent) = targets::resolve_all(env, library, &expansion);
    let host = AdapterHost::new(env.home());
    let mut users = Users::new(&Writer::new(env.paths()).receipts()?);
    let (mut write, mut fields) = (Vec::new(), Vec::new());
    let mut add_scope = |instance: &Instance| -> Result<()> {
        let scope = host.scope(instance)?;
        write.extend(scope.write);
        fields.extend(scope.fields);
        Ok(())
    };
    // Landings that keep their files although the layout drops them: they cannot be rendered
    // now, this machine never approved them, or a landing that is not ready uses the same root.
    let mut stuck: BTreeSet<String> = leaving
        .iter()
        .filter(|id| !ledger.landings.contains_key(*id))
        .cloned()
        .collect();
    let mut moved = BTreeSet::new();
    let mut skip = leaving.clone();
    for (id, landing) in &ledger.landings {
        let next = ready.iter().find(|r| &r.target.id == id);
        if leaving.contains(id) {
            add_scope(&landing.instance)?;
            let taken = absent.iter().any(|(other, _)| {
                let target = expansion.get(other).and_then(|l| l.target.as_ref());
                target.is_some_and(|t| {
                    physical_path(&t.home) == physical_path(&landing.instance.home)
                })
            });
            if taken
                || host
                    .render(&landing.instance, &landing.target)?
                    .plan
                    .blocked()
            {
                stuck.insert(id.clone());
            }
        } else if next.is_some_and(|r| !same_root(&r.instance, &landing.instance)) {
            add_scope(&landing.instance)?;
            moved.insert(id.clone());
            skip.insert(id.clone());
        }
    }
    for r in &ready {
        let id = &r.target.id;
        if !ledger.landings.contains_key(id) || moved.contains(id) {
            let rendered = host.render(&r.instance, &r.target).ok();
            users.add(id, rendered.as_ref().map(|r| &r.plan), &r.target.skills);
        }
    }
    approved(ctx, &ledger, &mut users, &skip);

    let gives_up = |reader: &str, path: &Path, locator: &Option<String>| {
        leaving.contains(reader) || moved.contains(reader) && users.dropped(reader, path, locator)
    };
    let mut changes = Changeset::default();
    let retired = {
        let view = HostView::open(&write, &fields)?;
        retire(
            &mut changes,
            owned,
            &users,
            view.materializer(),
            &write,
            &fields,
            |reader, path, f| !stuck.contains(reader) && gives_up(reader, path, &f.locator),
        )?
    };
    let removed: BTreeSet<&Region> = retired.removed.iter().collect();
    let mut out = Vec::new();
    for (path, fragments) in owned {
        for f in fragments.iter().filter(|f| f.sha256.is_some()) {
            let going = single::readers(f, |r| gives_up(r, path, &f.locator));
            if going.is_empty() {
                continue;
            }
            let region = (path.clone(), f.locator.clone());
            let mut remaining = users.of(path, &f.locator);
            remaining.extend(single::readers(f, |r| {
                ledger.landings.contains_key(r) && !going.iter().any(|g| g == r)
            }));
            let fate = if removed.contains(&region) {
                Fate::Release
            } else if !remaining.is_empty() {
                Fate::DropReader
            } else if retired.edited.contains(&region)
                || retired.by_hand.contains(&region)
                || retired.keeps(path)
                || retired.folders.contains(path)
                || going.iter().any(|r| stuck.contains(r))
                || !view::allowed(&write, path)
            {
                Fate::Keep
            } else {
                // Recorded, but no longer there: nothing happens to it.
                continue;
            };
            out.push(single::retiring(path, f, fate, going, remaining));
        }
    }
    Ok(Fates {
        retire: out,
        kept: retired.kept,
        changes,
    })
}
