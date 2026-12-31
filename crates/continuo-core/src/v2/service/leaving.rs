//! What leaves this machine with a landing or with an entry, judged by files, links and keys,
//! never by target IDs (docs/m1-interfaces.md §12.21). `local.apply` removes it with the
//! target it writes, `layout.preview_switch` lists it before anything is decided, and both ask
//! the same rule as a round and `sync.decide` do (`planner::retire`).
use super::{
    effective_ops,
    import_ops::{check_scope, portable},
    native_ops,
    repo_ops::text,
    state::{active, expand_path, held_back, trusted_staging, HeldBack},
    targets::{self, Approved},
    Ctx, ServiceEnv,
};
use crate::{
    v2::{
        adapter::{
            host::HostView,
            planner::retire::{retire, Region, Retired, Unseen, Users},
            transforms,
        },
        contract::{
            api::{Change, KeptPackage, PlanPreview},
            digest_json,
            paths::{link_on_the_way, physical_path},
            view, Changeset, Code, ConfirmationBinding, EffectKind, Effects, EntryKind, FileChange,
            FileOp, Fragment, Instance, InstanceScope, Ownership, PathScope, Plan, ResolvedSkill,
        },
        diff::Differ,
        drift::left::{self, Found, Left},
        effective::{held::read_node, standing::Standing, Landing, Ledger},
        layout::single::{self, Expansion, Fate, Retire, Selection},
        library::Reviewed,
        secrets::grants,
        sync::{graded, links_into},
        takeover::store::load_state,
        writer::Writer,
    },
    Result,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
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
                .err("同一套里的另一份配置正要从这些文件搬走，两边要一起改")
                .details(json!({
                    "target": target,
                    "moves": id,
                    "next": "先运行一次同步（sync.run），再接受那个改动（sync.decide）",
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
    let mut add_scope = |instance: &Instance| {
        let scope = openable(env, host.scope(instance).unwrap_or_default());
        write.extend(scope.write);
        fields.extend(scope.fields);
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
            add_scope(&landing.instance);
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
            add_scope(&landing.instance);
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
            env.home(),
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
                || retired.hides(&region)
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
    /// What nobody can tell is there or not, and why.
    pub unseen: BTreeMap<Region, Unseen>,
    /// Why nothing here can be judged now.
    pub waits: Option<crate::Error>,
    /// The landing is still there and nobody writes it: a takeover was given back without this.
    pub rests: bool,
}

/// Why nothing at `place` may be taken away now; `None` when it may.
pub(super) fn unjudged(env: &ServiceEnv, place: &Landing) -> Option<crate::Error> {
    if targets::judged(env, place) {
        return None;
    }
    if let Some(stopped) = targets::stopped(env, &place.instance) {
        return Some(env.adapters().refusal(&stopped));
    }
    let host = env.adapters();
    if let Some(o) = host.root_obstacle(&place.instance.home) {
        return Some(host.barred(&place.target.id, &place.instance.agent, &o));
    }
    let why = format!(
        "现在无法判断配置 {} 的 agent 状态，它留下的内容这次不动",
        place.target.id
    );
    Some(Code::Blocked.err(why).details(json!({
        "target": place.target.id,
        "home": place.instance.home,
        "next": "让这个 agent 和它的目录恢复正常，再试一次",
    })))
}

/// What of `scope` this machine may open and can. The rest is not looked at, and what is
/// recorded there stays.
pub(super) fn openable(env: &ServiceEnv, scope: InstanceScope) -> InstanceScope {
    let part = |s: &PathScope, files: Vec<String>, trees: Vec<String>| PathScope {
        files,
        trees,
        ..s.clone()
    };
    let opens = |s: &PathScope| {
        check_scope(env, s).is_ok() && HostView::open(std::slice::from_ref(s), &[]).is_ok()
    };
    let mut write = Vec::new();
    for s in &scope.write {
        if opens(s) {
            write.push(s.clone());
            continue;
        }
        let files = s.files.iter().map(|f| part(s, vec![f.clone()], Vec::new()));
        let trees = s.trees.iter().map(|t| part(s, Vec::new(), vec![t.clone()]));
        write.extend(files.chain(trees).filter(opens));
    }
    InstanceScope { write, ..scope }
}

/// Take what `target` left behind and nobody changed out of `changes`, place by place. `owned`
/// no longer has what is gone (`left::forget`), and `users` are the landings of this machine.
/// A place that cannot be judged says so and stops nothing else.
pub(super) fn take(
    env: &ServiceEnv,
    ledger: &Ledger,
    owned: &Ownership,
    users: &Users,
    target: &str,
    changes: &mut Changeset,
) -> Vec<Place> {
    let host = env.adapters();
    let mut out = Vec::new();
    for left in left::left(ledger, owned, &host) {
        if left.place.target.id != target {
            continue;
        }
        let found = left.look(owned, &host);
        let unseen = |(region, found): (&Region, &Found)| match found {
            Found::Unseen(why) => Some((region.clone(), why.clone())),
            _ => None,
        };
        let mut place = Place {
            unseen: found.iter().filter_map(unseen).collect(),
            retired: Retired::default(),
            waits: None,
            rests: (ledger.landings.get(target)).is_some_and(|l| l.same_place(&left.place)),
            left,
        };
        // Whatever the agent is now, nothing of this place can be seen.
        if place.unseen.len() < found.len() {
            place.waits = unjudged(env, &place.left.place);
            if place.waits.is_none() {
                let scope = host.scope(&place.left.place.instance).unwrap_or_default();
                let scope = openable(env, scope);
                let mut next = changes.clone();
                let taken = (place.left).take(&found, &mut next, owned, users, &scope, env.home());
                match taken {
                    Ok(retired) => {
                        *changes = next;
                        place.unseen.extend(retired.unseen.iter().cloned());
                        place.retired = retired;
                    }
                    Err(_) => {
                        let unread = |r: &Region| (r.clone(), Unseen::Unread(r.0.clone()));
                        place.unseen.extend(found.keys().map(unread));
                    }
                }
            }
        }
        out.push(place);
    }
    out
}

impl Place {
    /// Something here can go now, once somebody confirms it.
    pub fn removable(&self) -> bool {
        !self.rests && !self.retired.removed.is_empty()
    }

    /// What stays, and what the person can do about it.
    pub fn steps(&self) -> Vec<String> {
        let target = &self.left.place.target.id;
        let shown = Retired {
            unseen: Vec::new(),
            ..self.retired.clone()
        };
        let mut steps = native_ops::retired_steps(&shown);
        let unseen: BTreeSet<&Unseen> = self.unseen.values().collect();
        steps.extend(unseen.into_iter().map(|why| {
            let mut step = format!("{}。{}", why.why(), why.until());
            if why.final_if_asked() {
                let path = why.path().display();
                step += &format!("；确定不要了，就对配置 {target} 的 {path} 选「不再管理这一处」（命令行是 local.reclaim，path 写这个路径，action 写 unmanage），文件和链接都不动");
            }
            step
        }));
        if self.rests {
            let seen = self.left.regions.iter();
            let seen = seen.filter(|region| !self.unseen.contains_key(region));
            let paths: BTreeSet<&Path> = seen.map(|(path, _)| path.as_path()).collect();
            let inside = |path: &Path| path.ancestors().skip(1).any(|up| paths.contains(up));
            steps.extend(paths.iter().filter(|path| !inside(path)).map(|path| {
                format!(
                    "{} 是交接时写的，整批还原时没动，记录还留着。不要了就自己删掉，下一次同步会去掉记录",
                    path.display()
                )
            }));
            steps.push(format!(
                "想接着用，就重新写入配置 {target}（命令行是 local.apply），或重新交给 Continuo"
            ));
        } else if !steps.is_empty() {
            steps.push(format!(
                "处理好以后，对配置 {target} 再写入一次（命令行是 local.apply），能移除的会列出来等你确认"
            ));
        }
        steps.extend(self.waiting());
        steps
    }

    /// Why nothing here can be judged now, in the words of the person who reads it.
    pub fn waiting(&self) -> Option<String> {
        self.waits.as_ref().map(|_| {
            format!(
                "{} 的 agent 现在没法判断（不在、没答上版本，或版本不认识），那里留下的内容这次不动。让它恢复正常，再试一次",
                self.left.place.instance.home.display()
            )
        })
    }
}

/// What every landing that is gone from a place left there, as it could be taken away now.
pub(super) fn places(env: &ServiceEnv, ledger: &Ledger) -> Result<Vec<Place>> {
    let mut out = Vec::new();
    let host = env.adapters();
    let mut owned = Writer::new(env.paths()).ownership()?;
    left::forget(
        ledger,
        &mut owned,
        &host,
        None,
        |place| targets::judged(env, place),
        |_, _| false,
    );
    let left = left::left(ledger, &owned, &host);
    if left.is_empty() {
        return Ok(out);
    }
    let users = users(env, ledger)?;
    let mut seen = BTreeSet::new();
    for l in left {
        let id = l.place.target.id;
        if seen.insert(id.clone()) {
            let mut changes = Changeset::default();
            out.extend(take(env, ledger, &owned, &users, &id, &mut changes));
        }
    }
    Ok(out)
}

/// A link that keeps the active worktree at the version this machine approved, although nothing
/// may wait for a decision: a newer one would change what is read there, nobody writes it, and
/// a round could not point it at a copy either.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Holding {
    pub path: PathBuf,
    pub reason: String,
    pub next: String,
}

pub(super) fn holding(env: &ServiceEnv, back: &HeldBack) -> Result<Vec<Holding>> {
    let state = active(env)?.state;
    let changed = trusted_staging(env, &state).changed(&back.checkout, &back.head)?;
    let owned = Writer::new(env.paths()).ownership()?;
    let links = links_into(&state.repo, &changed, &owned, env.home());
    if links.is_empty() {
        return Ok(Vec::new());
    }
    // What the landings rounds write have there, and from where: those follow the decisions.
    let (host, given_back) = (env.adapters(), load_state(env.paths())?);
    let mut live: BTreeSet<(PathBuf, PathBuf)> = BTreeSet::new();
    for (instance, target) in back.ledger.rendered(env.paths())? {
        let standing = Standing::of(&back.ledger, &given_back, &target.id, &instance);
        if matches!(
            standing,
            Standing::GivenBack | Standing::NotStarted | Standing::Abandoned
        ) {
            continue;
        }
        let away = host.left_skills(&instance)?;
        let ops = host.render(&instance, &target)?.plan.ops.into_iter();
        live.extend(ops.filter_map(|p| match p.op {
            FileOp::Symlink { path, target } => Some((path, target)),
            _ => None,
        }));
        live.retain(|(path, _)| away.as_ref().is_none_or(|dir| !path.starts_with(dir)));
    }
    let shown = |path: &Path| portable(env.home(), path);
    let mut out = Vec::new();
    for (path, leads) in links {
        let source = leads.as_ref().map(|rel| state.repo.join(rel));
        let link = link_on_the_way(env.home(), &path).filter(|link| *link != path);
        // No decision writes behind a link the person made.
        let follows = |source| link.is_none() && live.contains(&(path.clone(), source));
        if source.is_some_and(follows) {
            continue;
        }
        // Something else is where its directory was, or nobody may look into it.
        let instead = path.parent().and_then(|dir| host.root_obstacle(dir));
        let (reason, next) = match (link, leads) {
            (Some(link), _) => (
                format!("{} 现在是一个链接，Continuo 不顺着它改里面的东西", shown(&link)),
                format!(
                    "把 {} 移走、原来的目录放回来，或者删掉 {}",
                    shown(&link),
                    shown(&path)
                ),
            ),
            (None, None) => (
                "它现在读不到，没法判断指向哪里".to_owned(),
                match instead {
                    Some(o) => host.words(&o),
                    None => "先让它能正常读取，或者删掉它".to_owned(),
                },
            ),
            (None, Some(_)) => (
                "它没有配置在用，Continuo 这次也没能替它换成固定副本：它被改过，或者那里的 agent 现在没法判断"
                    .to_owned(),
                "删掉它，或者让它指到别处；agent 暂时不能用的，先让它恢复正常".to_owned(),
            ),
        };
        out.push(Holding { path, reason, next });
    }
    Ok(out)
}

/// `links` in one sentence for the person.
pub(super) fn held_by(env: &ServiceEnv, links: &[Holding]) -> String {
    let each = links.iter().map(|l| {
        let path = portable(env.home(), &l.path);
        format!("{path}（{}。{}）", l.reason, l.next)
    });
    let each: Vec<String> = each.collect();
    format!(
        "知识库的新版本先没有在这台电脑上生效：有 {} 个以前装的链接还指着它，更新会改掉那里读到的内容。处理好再同步一次：{}",
        links.len(),
        each.join("；")
    )
}

/// [`places`] in a round's report: where something still is, and whether it can go now.
pub(super) fn summary(env: &ServiceEnv, ledger: &Ledger) -> Result<Vec<Value>> {
    let rows = places(env, ledger)?.into_iter().map(|place| {
        json!({
            "target": place.left.place.target.id,
            "home": place.left.place.instance.home,
            "removable": place.removable(),
        })
    });
    Ok(rows.collect())
}

/// `local.reclaim` with `unmanage` of what a landing left where nobody can see it: Continuo lets
/// go of the records, and touches neither files nor links. The landing does not write there
/// either when it comes back.
pub(super) struct Release {
    pub target: String,
    pub binding: ConfirmationBinding,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub changes: Changeset,
    /// The connections among it that a secret was released for.
    pub released: BTreeSet<String>,
}

/// `None` when `params` name nothing of the kind: a region, everything below a path, or
/// everything one link, missing folder or empty file hides.
pub(super) fn release(ctx: &Ctx, params: &Value) -> Result<Option<Release>> {
    let env = ctx.env;
    let (Some(target), Some(path)) = (text(params, "target"), text(params, "path")) else {
        return Ok(None);
    };
    let path = expand_path(env, path)?;
    let locator = text(params, "locator");
    let ledger = effective_ops::ledger(env)?;
    let host = env.adapters();
    let owned = Writer::new(env.paths()).ownership()?;
    let named = |(at, of): &Region, why: &Unseen| match locator {
        Some(_) => at == &path && of.as_deref() == locator,
        None => at.starts_with(&path) || why.path() == path,
    };
    let mut picked: BTreeMap<Region, Unseen> = BTreeMap::new();
    let left = left::left(&ledger, &owned, &host).into_iter();
    for left in left.filter(|l| l.place.target.id == target) {
        for (region, found) in left.look(&owned, &host) {
            match found {
                Found::Unseen(why) if why.final_if_asked() && named(&region, &why) => {
                    picked.insert(region, why);
                }
                _ => {}
            }
        }
    }
    if picked.is_empty() {
        return Ok(None);
    }
    let mut changes: BTreeMap<PathBuf, FileChange> = BTreeMap::new();
    let mut record = |path: &Path, behind: bool| -> Result<()> {
        if !changes.contains_key(path) {
            // Behind a link there is nothing of this machine's own to look at.
            let node = if behind { None } else { read_node(path)? };
            let stays = |f: &&Fragment| !picked.contains_key(&(path.to_owned(), f.locator.clone()));
            let recorded = owned.get(path).into_iter().flatten();
            changes.insert(
                path.to_owned(),
                FileChange {
                    path: path.to_owned(),
                    before: node.clone(),
                    after: node,
                    fragments: recorded.filter(stays).cloned().collect(),
                },
            );
        }
        Ok(())
    };
    for ((path, _), why) in &picked {
        if let Unseen::Link(link) = why {
            record(link, false)?;
            record(path, link != path)?;
        } else {
            record(path, false)?;
        }
    }
    let changes = Changeset {
        changes: changes.into_values().collect(),
        reverts: None,
        links: Vec::new(),
    };
    let mut effects = Effects::none();
    let mut summary = vec![format!(
        "以后不再管配置 {target} 离开以后留在这里的内容，文件和链接都不动。那里可能还留着："
    )];
    let released = grants::Released::new(&ledger, &host, env.paths(), Some(env));
    let mut secrets = Vec::new();
    let mut entries = BTreeSet::new();
    for (path, of) in picked.keys() {
        effects.push(
            EffectKind::LayoutChange,
            Some(path.display().to_string()),
            "Continuo 以后不写这一处，现有的内容不动",
        );
        let mut all = owned.get(path).into_iter().flatten();
        let f = all.find(|f| &f.locator == of && f.sha256.is_some());
        summary.push(what_was(path, f));
        let holds = f.filter(|f| released.has(path, f));
        let entry = holds.and_then(grants::connection);
        if let (Some(f), Some(entry)) = (holds, entry) {
            let ids: Vec<String> = released.secrets(path, f).into_iter().collect();
            secrets.push(format!(
                "{} 里可能还有允许连接「{entry}」用的密钥{}。去掉记录不会清掉它，看不到的时候也不再提醒。等这个文件又能读到、密钥还在里面时，会再告诉你怎么收回。要彻底作废，得去对应的服务换一个新密钥",
                path.display(),
                match ids.is_empty() {
                    true => String::new(),
                    false => format!("（{}）", ids.join("、")),
                }
            ));
            entries.insert(entry);
        }
    }
    summary.extend(secrets.iter().cloned());
    if !entries.is_empty() {
        summary.push(format!(
            "以后不能直接退回这次写入。要等文件又看得到，先取消连接{}的密钥使用许可，再退回",
            quoted(&entries)
        ));
    }
    let reasons: BTreeSet<&Unseen> = picked.values().collect();
    summary.extend(reasons.iter().map(|why| why.why()));
    summary.push("配置以后换回来，也不会再写这些地方".to_owned());
    let asked: Vec<_> = (picked.iter())
        .map(|(region, why)| (region, why.why()))
        .collect();
    Ok(Some(Release {
        target: target.to_owned(),
        binding: ConfirmationBinding::new(
            "local.reclaim",
            vec![target.to_owned(), "left".to_owned()],
            native_ops::before_digest(&changes, &owned)?,
            digest_json(&(&asked, &secrets))?,
            changes.digest()?,
        ),
        effects: effects.dedup(),
        summary,
        changes,
        released: entries,
    }))
}

/// Connections in one sentence.
pub(super) fn quoted(entries: &BTreeSet<String>) -> String {
    let all: Vec<String> = entries.iter().map(|entry| format!("「{entry}」")).collect();
    all.join("、")
}

/// What was written at `path`, in the words of the person who may still have it there.
fn what_was(path: &Path, f: Option<&Fragment>) -> String {
    let path = path.display();
    let source = f.and_then(|f| f.sources.first());
    match (f.and_then(|f| f.locator.as_deref()), source) {
        (Some(at), _) if at.starts_with('/') => {
            let name = f.and_then(grants::connection);
            format!("{path} 里的连接「{}」", name.unwrap_or_default())
        }
        (Some(_), _) => format!("{path} 里 Continuo 写的指令"),
        (None, Some(s)) if s.kind == EntryKind::Skill => format!("{path}（技能「{}」）", s.id),
        (None, Some(s)) if s.kind == EntryKind::Note => {
            format!("{path}（用到再读的文字「{}」）", s.id)
        }
        _ => path.to_string(),
    }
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
    /// Connections that go, by name.
    pub connections: Vec<String>,
    pub stays: Vec<String>,
    /// The ledger without the places nothing is left at.
    pub ledger: Option<crate::v2::effective::Staged>,
}

/// The selected layout no longer contains this landing. There is no trustworthy
/// rendering to retire. Only release its ownership, including at missing paths.
/// The per-file traces of issued credentials remain evidence for secret.revoke.
fn abandon(ctx: &Ctx, target: &str) -> Result<Departure> {
    let env = ctx.env;
    let lock = ctx
        .lock
        .ok_or_else(|| Code::NotFound.err("没有这份配置记录"))?;
    let writer = Writer::new(env.paths());
    let loaded = Ledger::load(env.paths(), &writer)?;
    let (head, ids) = targets::selected_ids(env, lock)?;
    if ids.contains(target) || loaded.ledger.available(target).is_ok() {
        return Err(
            Code::Blocked.err("只有配置已经移出当前这套、记录丢失或损坏时，才能放弃它的记录")
        );
    }
    let owned = writer.ownership()?;
    let mut changes = Changeset::default();
    let mut effects = Effects::none();
    let mut summary = vec![
        format!("放弃配置 {target} 的损坏记录。以后 Continuo 不再替这份配置管理这些文件，现有文件和链接原样保留。"),
        "把这份配置加回来后，要重新交给 Continuo 才会继续写入。".to_owned(),
        "文件里可能还有以前允许使用的密钥。密钥使用许可记录会保留，需要时请另行取消许可。".to_owned(),
    ];
    effects.push(EffectKind::Takeover, None, summary[0].clone());
    for (path, current) in &owned {
        let mut fragments = current.clone();
        fragments.retain_mut(|f| {
            let had = f.readers.iter().any(|r| r == target);
            f.readers.retain(|r| r != target);
            !had || !f.readers.is_empty()
        });
        if fragments == *current {
            continue;
        }
        let node = crate::v2::takeover::verify::read_node(env.guard(), path)?;
        summary.push(format!("保留 {}", path.display()));
        changes.changes.push(FileChange {
            path: path.clone(),
            before: node.clone(),
            after: node,
            fragments,
        });
    }
    native_ops::check_nodes(ctx, &changes)?;
    let mut next = loaded.ledger;
    next.rebuilding(target);
    next.close(target);
    next.resumed.remove(target);
    next.abandoned.insert(target.to_owned());
    next.left.retain(|l| l.target.id != target);
    let staged = next.stage(env.paths(), &loaded.node, &native_ops::confidential(ctx)?)?;
    let binding = ConfirmationBinding::new(
        "local.apply",
        vec![target.to_owned(), "abandon".into(), head],
        native_ops::before_digest(&changes, &owned)?,
        digest_json(&crate::v2::contract::node_sha256(&loaded.node))?,
        changes.digest()?,
    );
    Ok(Departure {
        preview: PlanPreview {
            layout: String::new(),
            targets: vec![target.to_owned()],
            binding: binding.digest()?,
            tier: effects.tier(),
            effects,
            degradations: Vec::new(),
            budget: Default::default(),
            manual_steps: summary.clone(),
            kept_packages: Vec::new(),
            files: Vec::new(),
        },
        binding,
        changes,
        connections: Vec::new(),
        stays: summary,
        ledger: Some(staged),
    })
}

/// `None` when `params` name no such landing.
pub(super) fn departed(ctx: &Ctx, params: &Value) -> Result<Option<Departure>> {
    let env = ctx.env;
    if text(params, "action") == Some("abandon") {
        let id =
            text(params, "target").ok_or_else(|| Code::InvalidParams.err("请指定要放弃的配置"))?;
        return abandon(ctx, id).map(Some);
    }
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
    let forgotten = left::forget(
        ledger,
        &mut owned,
        &host,
        Some(target),
        |place| targets::judged(env, place),
        |_, _| false,
    );
    let users = users(env, ledger)?;
    let mut changes = Changeset::default();
    let mut places = take(env, ledger, &owned, &users, target, &mut changes);
    forgotten.record(&mut changes, &owned);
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
    let mut next = ledger.clone();
    let recorded = left::after(&owned, &changes);
    left::keep(&mut next, [], &recorded, &host);
    let staged_ledger = (&next != ledger)
        .then(|| next.stage(env.paths(), &loaded.node, &confidential))
        .transpose()?;
    let mut files = Differ::new(env.home(), confidential).files(&changes, &owned);
    files.retain(|f| f.change != Change::Unchanged);
    let layout = places.first().map(|p| p.left.place.target.layout.clone());
    let steps: Vec<String> = places.iter().flat_map(Place::steps).collect();
    Ok(Some(Departure {
        connections: (places.iter())
            .flat_map(|p| p.retired.connections())
            .collect(),
        stays: steps.clone(),
        ledger: staged_ledger,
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
