//! What leaves this machine with a landing or with an entry, judged by files, links and keys,
//! never by target IDs (docs/m1-interfaces.md §12.21). `local.apply` removes it with the
//! target it writes, `layout.preview_switch` lists it before anything is decided, and both ask
//! the same rule as a round and `sync.decide` do (`planner::retire`).
use super::{
    effective_ops,
    import_ops::check_scope,
    native_ops,
    repo_ops::text,
    state::{active, held_back},
    targets::{self, Approved},
    Ctx, ServiceEnv,
};
use crate::{
    v2::{
        adapter::{
            host::HostView,
            planner::retire::{retire, Region, Retired, Users},
            transforms,
        },
        contract::{
            api::{Change, KeptPackage, PlanPreview},
            digest_json,
            paths::physical_path,
            view, Changeset, Code, ConfirmationBinding, Effects, FileChange, Instance, Ownership,
            Plan, ResolvedSkill,
        },
        diff::Differ,
        drift::left::{self, Found, Left},
        effective::{standing::Standing, Landing, Ledger},
        layout::single::{self, Expansion, Fate, Retire, Selection},
        library::Reviewed,
        sync::graded,
        takeover::store::load_state,
        writer::Writer,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

fn same_root(a: &Instance, b: &Instance) -> bool {
    a.agent == b.agent && physical_path(&a.home) == physical_path(&b.home)
}

/// The landings of `ledger` as this machine approved them, without `skip`. One that cannot be
/// rendered now counts as using whatever it was ever recorded as reading.
pub(super) fn approved(
    env: &ServiceEnv,
    ledger: &Ledger,
    users: &mut Users,
    skip: &BTreeSet<String>,
) {
    let host = env.adapters();
    let rendered = ledger.rendered(env.paths()).unwrap_or_default();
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
    approved(ctx.env, ledger, &mut users, &skip);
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
    let host = env.adapters();
    let mut users = Users::new(&Writer::new(env.paths()).receipts()?);
    let (mut write, mut fields) = (Vec::new(), Vec::new());
    let mut add_scope = |instance: &Instance| -> Result<()> {
        let scope = host.scope(instance)?;
        write.extend(scope.write);
        fields.extend(scope.fields);
        Ok(())
    };
    let given_back = load_state(env.paths())?;
    // Landings that keep their files although the layout drops them: they cannot be rendered
    // now, this machine never approved them or they are not open to it, or a landing that is not
    // ready uses the same root.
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
                || Standing::of(&ledger, &given_back, id, &landing.instance) != Standing::Open
                || !targets::judged(env, landing)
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
    approved(env, &ledger, &mut users, &skip);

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

/// One place a landing left, and what can become of what stayed there
/// (docs/m1-interfaces.md §12.21, 离开以后留下的内容).
pub(super) struct Place {
    pub left: Left,
    /// What can go now, and what stays with why.
    pub retired: Retired,
    /// Paths nobody can tell are there or not.
    pub unread: BTreeSet<PathBuf>,
    /// Why nothing here can be judged now.
    pub waits: Option<crate::Error>,
}

/// Why nothing at `place` may be taken away now; `None` when it may.
pub(super) fn unjudged(env: &ServiceEnv, place: &Landing) -> Option<crate::Error> {
    if targets::judged(env, place) {
        return None;
    }
    if let Some(stopped) = targets::stopped(env, &place.instance) {
        return Some(env.adapters().refusal(&stopped));
    }
    let why = "the agent of this target cannot be judged on this machine now; what it left stays";
    Some(Code::Blocked.err(why).details(json!({
        "target": place.target.id,
        "home": place.instance.home,
        "next": "make the agent and its directory available again, then repeat this",
    })))
}

/// Take what `target` left behind and nobody changed out of `changes`, place by place. `owned`
/// no longer has what is gone (`left::forget`), and `users` are the landings of this machine.
pub(super) fn take(
    env: &ServiceEnv,
    ledger: &Ledger,
    owned: &Ownership,
    users: &Users,
    target: &str,
    changes: &mut Changeset,
) -> Result<Vec<Place>> {
    let host = env.adapters();
    let mut out = Vec::new();
    for left in left::left(ledger, owned, &host) {
        if left.place.target.id != target {
            continue;
        }
        let mut place = Place {
            waits: unjudged(env, &left.place),
            retired: Retired::default(),
            unread: BTreeSet::new(),
            left,
        };
        if place.waits.is_none() {
            for s in &host.scope(&place.left.place.instance)?.write {
                check_scope(env, s)?;
            }
            let found = place.left.look(&host);
            let unread = found.iter().filter(|(_, found)| **found == Found::Unknown);
            place.unread = unread.map(|((path, _), _)| path.clone()).collect();
            place.retired = place.left.take(&found, changes, owned, users, &host)?;
        }
        out.push(place);
    }
    Ok(out)
}

impl Place {
    /// Something here can go now, once somebody confirms it.
    pub fn removable(&self) -> bool {
        !self.retired.removed.is_empty()
    }

    /// What stays, and what the person can do about it.
    pub fn steps(&self) -> Vec<String> {
        let mut steps = native_ops::retired_steps(&self.retired);
        steps.extend(self.unread.iter().map(|path| {
            format!(
                "{} 读不到，没法判断还在不在，这次不动。先让它所在的目录能读，再试一次",
                path.display()
            )
        }));
        if !steps.is_empty() {
            let target = &self.left.place.target.id;
            steps.push(format!(
                "处理好以后，对落点 {target} 再写入一次（命令行是 local.apply），能移除的会列出来等你确认"
            ));
        }
        if self.waits.is_some() {
            steps.push(format!(
                "{} 的 agent 现在没法判断（不在、没答上版本，或版本不认识），那里留下的内容这次不动",
                self.left.place.instance.home.display()
            ));
        }
        steps
    }
}

/// What every landing that is gone from a place left there, as it could be taken away now. An
/// error says why one landing cannot be looked at.
pub(super) fn places(env: &ServiceEnv, ledger: &Ledger) -> Result<Vec<(Landing, Result<Place>)>> {
    let mut out = Vec::new();
    if ledger.left.is_empty() {
        return Ok(out);
    }
    let host = env.adapters();
    let mut owned = Writer::new(env.paths()).ownership()?;
    left::forget(ledger, &mut owned, &host, None, |place| {
        targets::tellable(env, place)
    });
    let users = users(env, ledger)?;
    let mut seen = BTreeSet::new();
    let behind = left::left(ledger, &owned, &host);
    for l in &behind {
        let id = &l.place.target.id;
        if !seen.insert(id) {
            continue;
        }
        let mut changes = Changeset::default();
        match take(env, ledger, &owned, &users, id, &mut changes) {
            Ok(all) => out.extend(all.into_iter().map(|p| (p.left.place.clone(), Ok(p)))),
            Err(e) => out.push((l.place.clone(), Err(e))),
        }
    }
    Ok(out)
}

/// [`places`] in a round's report: where something still is, and whether it can go now.
pub(super) fn summary(env: &ServiceEnv, ledger: &Ledger) -> Result<Vec<Value>> {
    let rows = places(env, ledger)?.into_iter().map(|(at, place)| {
        json!({
            "target": at.target.id,
            "home": at.instance.home,
            "removable": place.is_ok_and(|p| p.removable()),
        })
    });
    Ok(rows.collect())
}

/// The landings of this machine as they use its files.
fn users(env: &ServiceEnv, ledger: &Ledger) -> Result<Users> {
    let mut users = Users::new(&Writer::new(env.paths()).receipts()?);
    approved(env, ledger, &mut users, &BTreeSet::new());
    Ok(users)
}

/// Whether the layout this machine follows has `target`. While C4 holds the worktree back, a
/// landing the layout brings can only be waiting.
fn laid_out(ctx: &Ctx, ledger: &Ledger, target: &str) -> Result<bool> {
    let env = ctx.env;
    if held_back(env, &active(env)?.state)?.is_some() {
        return Ok(ledger.held.iter().any(|h| h.key.target == target));
    }
    let library = Approved::load(env)?;
    let view = library.view()?;
    Ok(library.expansion(env, &view)?.get(target).is_some())
}

/// `local.plan` and `local.apply` of a landing that is no longer in the layout and left
/// something here: that goes, and nothing is written.
pub(super) struct Departure {
    pub preview: PlanPreview,
    pub binding: ConfirmationBinding,
    pub changes: Changeset,
    pub stays: Vec<String>,
    /// The ledger without the places nothing is left at.
    pub ledger: Option<FileChange>,
}

/// `None` when `params` name no such landing.
pub(super) fn departed(ctx: &Ctx, params: &Value) -> Result<Option<Departure>> {
    let env = ctx.env;
    let Some(target) = text(params, "target") else {
        return Ok(None);
    };
    let loaded = Ledger::load(env.paths(), &Writer::new(env.paths()))?;
    let ledger = &loaded.ledger;
    if ledger.landings.contains_key(target)
        || ledger.left.iter().all(|l| l.target.id != target)
        || laid_out(ctx, ledger, target)?
    {
        return Ok(None);
    }
    let writer = Writer::new(env.paths());
    let host = env.adapters();
    let mut owned = writer.ownership()?;
    let forgotten = left::forget(ledger, &mut owned, &host, Some(target), |place| {
        targets::tellable(env, place)
    });
    let users = users(env, ledger)?;
    let mut changes = Changeset::default();
    let mut places = take(env, ledger, &owned, &users, target, &mut changes)?;
    forgotten.record(&mut changes, &owned)?;
    if changes.changes.is_empty() && !places.is_empty() {
        let waits = places.iter().all(|p| p.waits.is_some());
        if let Some(why) = places[0].waits.take().filter(|_| waits) {
            return Err(why);
        }
    }
    native_ops::check_nodes(ctx, &changes)?;
    let confidential = native_ops::confidential(ctx)?;
    let mut rest = transforms::derive_effects(&changes, &owned);
    rest.extend(transforms::fragment_effects(&changes, &owned));
    let effects = graded(&changes, &owned, Effects::none(), rest, &confidential)?;
    let at: Vec<_> = (places.iter())
        .map(|p| (&p.left.place, &p.left.regions))
        .collect();
    let binding = ConfirmationBinding::new(
        "local.apply",
        vec![target.to_owned(), "left".to_owned()],
        native_ops::before_digest(&changes, &owned)?,
        digest_json(&at)?,
        changes.digest()?,
    );
    let mut files = Differ::new(env.home(), confidential).files(&changes, &owned);
    files.retain(|f| f.change != Change::Unchanged);
    let mut next = ledger.clone();
    let recorded = left::after(&owned, &changes);
    left::keep(&mut next, [], &recorded, &host);
    let layout = places.first().map(|p| p.left.place.target.layout.clone());
    let steps: Vec<String> = places.iter().flat_map(Place::steps).collect();
    Ok(Some(Departure {
        stays: steps.clone(),
        ledger: (&next != ledger)
            .then(|| next.change(env.paths(), &loaded.node))
            .transpose()?,
        preview: PlanPreview {
            layout: layout.unwrap_or_default(),
            targets: vec![target.to_owned()],
            binding: binding.digest()?,
            tier: effects.tier(),
            effects,
            degradations: Vec::new(),
            budget: Default::default(),
            manual_steps: steps,
            kept_packages: places.into_iter().flat_map(|p| p.retired.kept).collect(),
            files,
        },
        binding,
        changes,
    }))
}
