//! `secret.revoke`: put the name of the secret back into the agent's file now, and forget the
//! release. Rests on what this machine wrote only, so it also works when nothing can be
//! released: the library is moving, a program was replaced, the device is not set up.
use super::found::{holds, numbers, quoted};
use super::keep::{released_as, remains, CLOSED};
use super::*;
use crate::v2::takeover::verify;

pub fn handler() -> Handler {
    Handler::Mutate { prepare, commit }
}

/// What is recorded for landings that are not to be written yet is only forgotten.
struct Forget {
    ledger: Ledger,
    at: String,
    target: String,
}

fn forget(
    env: &ServiceEnv,
    ledger: Ledger,
    target: &str,
    id: &str,
    entry: Option<&str>,
) -> Result<Prepared> {
    let found = ledger.recorded_with(target, id, entry);
    let [(at, readers, _)] = found.as_slice() else {
        // The record has no names: they are those of the connections in the library.
        let mut names = connections(env).unwrap_or_default();
        names.retain(|name| {
            let name = ledger::hashed(name);
            found.iter().any(|(_, _, entry)| *entry == name)
        });
        return Err(ambiguous(names));
    };
    let binding = ConfirmationBinding::new(
        "secret.revoke",
        vec![target.into(), id.into(), "ahead".into()],
        ledger.revision().to_owned(),
        "",
        at.clone(),
    );
    let mut effects = Effects::none();
    effects.push(
        EffectKind::McpConnection,
        None,
        "取消记下的放行，应用或接管时不再写密钥",
    );
    let mut summary = vec![
        format!("取消为落点 {target} 记下的放行：密钥「{id}」"),
        "它还没写进任何文件，这次也不改 agent 的文件".to_owned(),
    ];
    if *readers > 1 {
        summary.push("读同一处的其他落点，记下的也一起取消".into());
    }
    let (at, target) = (at.clone(), target.to_owned());
    Ok(Prepared {
        binding,
        effects,
        summary,
        details: Vec::new(),
        state: Box::new(Forget { ledger, at, target }),
    })
}

/// Of the library as it is here, whatever state it is in.
fn connections(env: &ServiceEnv) -> Result<BTreeSet<String>> {
    let files = crate::format_v1::inventory(&resolve::library(env)?)?;
    let name = |p: &String| Some(p.strip_prefix("mcp/")?.strip_suffix(".toml")?.to_owned());
    Ok(files.iter().filter_map(name).collect())
}

struct Revoke {
    ledger: Option<Ledger>,
    effective: effective::Loaded,
    change: Option<FileChange>,
    path: PathBuf,
    pointer: String,
    /// The releases that are over.
    over: BTreeSet<String>,
    /// The secrets that are not in the file any more.
    gone: BTreeSet<String>,
    /// The landings that have the connection.
    users: BTreeSet<String>,
    notice: Option<String>,
}

const BACKUPS: &str = "Continuo 的备份里还有旧的密钥，只有这个账户能读，满 30 天清掉；接管时留的备份不会自动删。要彻底作废，得去服务那边换一个新密钥";

fn prepare(ctx: &Ctx, params: &Value) -> Result<Prepared> {
    let id = params["id"].as_str().ok_or_else(pending)?;
    let target = params["target"].as_str().ok_or_else(pending)?;
    let entry = params["entry"].as_str();
    let writer = Writer::new(ctx.env.paths());
    let effective = effective::Ledger::load(ctx.env.paths(), &writer)
        .map_err(|_| reason("effective_ledger"))?;
    let live = &effective.ledger;
    // Unreadable or not ours any more: nothing is known to fall back on, so nothing is lost.
    let ledger = Ledger::load(ctx.env).ok();
    let takeover = load_state(ctx.env.paths()).map_err(|_| reason("takeover_state"))?;
    if !live.open_by_name(target, &takeover) {
        match ledger {
            Some(ledger) if !ledger.recorded_with(target, id, entry).is_empty() => {
                return forget(ctx.env, ledger, target, id, entry);
            }
            _ => {}
        }
    }
    let host = ctx.env.adapters();
    let owned = writer.ownership()?;
    let released = Released::new(live, &host, ctx.env.paths(), Some(ctx.env));
    let places = released.places(&owned);
    let landing = live.landings.get(target);
    let takes = |server: &str| {
        let mut all = landing.iter().flat_map(|l| &l.target.mcp);
        all.any(|m| m.id == server && secret_ids(&m.fields).contains(id))
    };
    // One that left, or gave the connection up, may have left the value behind.
    let had = |path: &Path, f: &Fragment, server: &str| {
        let has = || released.evidence(target, server).is_some() || released.bears(path, f);
        entry == Some(server) && !takes(server) && has()
    };
    let mine = |path: &Path, f: &Fragment| {
        let name = connection(f).filter(|_| f.readers.iter().any(|r| r == target))?;
        let named = entry.is_none_or(|e| e == name) && (takes(&name) || had(path, f, &name));
        named.then_some(name)
    };
    if landing.is_none() && !places.iter().any(|(path, f)| mine(path, f).is_some()) {
        return Err(Code::NotFound.err("这台电脑上没有这个落点"));
    }
    let on_record = |path: &Path, f: &Fragment| {
        let mut places = places.iter();
        places.any(|(p, g)| p == path && g.locator == f.locator)
    };
    let ours = (owned.iter())
        .flat_map(|(path, all)| all.iter().map(move |f| (path, f)))
        .filter(|(path, f)| f.sha256.is_some() && !on_record(path, f));
    let all = places.iter().map(|(path, f)| (path, f)).chain(ours);
    let mut all: Vec<_> = all
        .filter_map(|(path, f)| Some((path, f, mine(path, f)?)))
        .collect();
    // A value goes even when no record can be kept: releasing it again says what is wrong.
    let ledger = Ledger::or_afresh(ctx.env).ok();
    if all.is_empty() {
        return Err(Code::NotFound.err("这个落点没有连接在文件里用这个密钥"));
    }
    if all.len() > 1 {
        // Where nothing was released there is nothing to take back.
        all.retain(|(path, f, _)| {
            let at = f.locator.as_deref().unwrap_or_default();
            released.has(path, f) || ledger.as_ref().is_some_and(|l| l.has(path, at))
        });
    }
    let servers: BTreeSet<&str> = all.iter().map(|(.., name)| name.as_str()).collect();
    if servers.len() > 1 {
        return Err(ambiguous(servers));
    }
    let look = |path: &Path, f: &Fragment| {
        let before = verify::read_node(ctx.env.guard(), path);
        let found = released.found(path, f, &before);
        (before, found)
    };
    // Of two files with it, one no landing uses goes first, then one that still has the value.
    // One nobody can do anything about now is in nobody's way.
    let rank = |(path, f, _): &&(&PathBuf, &Fragment, String)| match look(path, f).1 {
        Found::Unsure(it) if it.left() && it.named().is_some() => 0,
        Found::Standing(_) => 1,
        Found::Unsure(it) if it.named().is_some() || it.asks().is_some() => 1,
        Found::Unsure(_) => 2,
        Found::Nothing(_) => 3,
    };
    let Some((path, f, name)) = all.iter().min_by_key(rank).cloned() else {
        return Err(Code::NotFound.err("这个密钥没有放行给这个落点"));
    };
    let pointer = f.locator.clone().unwrap_or_default();
    let readers = Readers::live(&host, live).of(path, Some(f));

    let fragments = owned.get(path).cloned().unwrap_or_default();
    let written = path.display();
    let (before, found) = look(path, f);
    let evidence = released.has(path, f);
    let node = before.as_ref().ok().and_then(Option::as_ref);
    let was = released.op(path, f).and_then(|op| {
        let raw = transforms::fragment_sha256(&op.op, node).ok()?;
        let intact = f.sha256.is_some() && raw == f.sha256;
        let ours = intact || matches!(found, Found::Standing(_));
        ours.then_some((op, raw))
    });
    // Nothing to do where the name stands already.
    let swap = match was {
        Some((op, raw)) => {
            let after = transforms::materialize(&op.op, node)
                .map_err(|e| theirs(e, || about(reason("native_changed"), "path", json!(path))))?;
            let named = transforms::fragment_sha256(&op.op, after.as_ref())?;
            (named != raw).then_some((op, after, named))
        }
        None => None,
    };
    // Names of variables are no secrets: none of them is in a backup.
    let mut written_once = evidence;
    let mut apart = Vec::new();
    let mut closed = false;
    let asked = matches!(&found, Found::Unsure(unsure) if unsure.asks().is_some());
    let behind = matches!(&found, Found::Unsure(unsure) if unsure.left());
    let (after, named, said) = match (swap, found) {
        (Some((op, after, named)), _) => {
            written_once = holds(&op.op, node);
            let rest = released.rest(path, f, node, after.as_ref(), &[(&op.op, node)]);
            if !rest.lines.is_empty() {
                return Err(remains(path, &name, &rest));
            }
            apart = rest.apart.words();
            closed = rest.closed;
            let rest = match (apart.is_empty(), closed) {
                (true, true) => "只换放行时写的那一处".to_owned(),
                (true, false) => "密钥不再留在这个文件里".to_owned(),
                (false, _) => apart.join("；"),
            };
            (
                after,
                named,
                format!("修改 {written}：换回密钥的名字，{rest}"),
            )
        }
        (None, Found::Unsure(unsure)) => match (unsure.asks(), unsure.named()) {
            (Some(asks), _) => (None, None, asks),
            (None, Some((after, named))) => {
                apart = unsure.apart().words();
                closed = unsure.closed();
                let mut said = format!(
                    "修改 {written}：只把第 {} 行里的密钥换回它的名字。{}",
                    numbers(&unsure.lines().iter().copied().collect()),
                    unsure.others()
                );
                for words in &apart {
                    said = format!("{said}；{words}");
                }
                (Some(after.clone()), named.cloned(), said)
            }
            (None, None) => return Err(unsure.error()),
        },
        (None, Found::Nothing(rest)) if evidence => {
            apart = rest.words();
            let said = match apart.is_empty() {
                true => format!("{written} 里已经没有这个密钥，只取消放行记录"),
                false => format!("只取消放行记录，不改 {written}；{}", apart.join("；")),
            };
            (None, None, said)
        }
        _ => (
            None,
            None,
            "密钥还没写进文件，只取消已经确认过的部分".to_owned(),
        ),
    };
    let before = before.unwrap_or_default();
    let change = after.map(|mut after| {
        if let NodeState::File { mode, .. } = &mut after {
            *mode = 0o600;
        }
        let mut fragments = fragments.clone();
        let mut mine = fragments.iter_mut();
        let mine = mine.find(|g| g.locator == f.locator && g.sha256.is_some());
        if let (Some(g), Some(_)) = (mine, &named) {
            g.sha256.clone_from(&named);
        }
        FileChange {
            path: path.clone(),
            before: before.clone(),
            after: Some(after),
            fragments,
        }
    });
    if change.is_none() && !evidence && !ledger.as_ref().is_some_and(|l| l.has(path, &pointer)) {
        return Err(Code::NotFound.err("这个密钥没有放行给这个连接"));
    }

    // Where the value is in another file too, that release is not over.
    let mut over: BTreeSet<String> = readers.iter().map(|r| released_as(r, &name)).collect();
    let mut others = BTreeSet::new();
    for (other, g) in &places {
        let same = other == path && g.locator == f.locator;
        let keys = g.readers.iter().map(|r| released_as(r, &name));
        let keys: Vec<String> = keys.filter(|key| over.contains(key)).collect();
        if same || keys.is_empty() || connection(g).as_ref() != Some(&name) {
            continue;
        }
        if !matches!(look(other, g).1, Found::Nothing(_)) {
            others.insert(other.display().to_string());
            over.retain(|key| !keys.contains(key));
        }
    }

    // Others only read the file: they lose nothing they had.
    let users: BTreeSet<String> = f.readers.iter().cloned().collect();
    let all: Vec<&str> = users.iter().map(String::as_str).collect();
    let mut summary = vec![
        format!("收回落点 {target} 的 MCP 连接「{name}」的密钥"),
        said.clone(),
    ];
    if !others.is_empty() {
        let others: Vec<String> = others.into_iter().collect();
        summary.push(format!(
            "这个连接还写在 {}，那里的密钥要再收回一次",
            others.join("、")
        ));
    }
    let used = match behind {
        true => released.secrets(path, f),
        false => landing.map_or_else(BTreeSet::new, |l| secret_ids(&landing_fields(l, &name))),
    };
    if used.len() > 1 {
        let used: Vec<&str> = used.iter().map(String::as_str).collect();
        summary.push(format!("这个连接用到的密钥一起收回：{}", used.join("、")));
    }
    if closed {
        summary.push(format!("{CLOSED}。请自己打开这个文件看一遍"));
    }
    // The file has none of them now, or the person is asked to look: that settles it.
    let strays = released.strays(path);
    if closed || asked {
        let names = quoted(&strays);
        if !names.is_empty() {
            summary.push(format!(
                "以前放行进这个文件的密钥{names}也说不准还在不在里面。确认以后就当作已经没有，以后不再提醒"
            ));
        }
    }
    let gone: BTreeSet<String> = match evidence {
        true => {
            let others = places
                .iter()
                .filter(|(p, g)| p == path && g.locator != f.locator);
            let used: BTreeSet<String> = others.flat_map(|(_, g)| released.uses(g)).collect();
            let mine = released.uses(f).into_iter().chain(strays);
            mine.filter(|id| !used.contains(id)).collect()
        }
        false => BTreeSet::new(),
    };
    if takes(&name) && !behind {
        summary.push(format!(
            "重新放行以前，这几个落点用不了这个连接：{}",
            all.join("、")
        ));
    }
    summary.extend(written_once.then(|| BACKUPS.to_owned()));
    // What stays is said again once it is done.
    let stays = (!apart.is_empty()).then(|| format!("{written} {}", apart.join("；")));
    let unseen = closed.then(|| format!("{written}：{CLOSED}。请自己打开这个文件看一遍"));
    let notice: Vec<String> = (stays.into_iter())
        .chain(unseen)
        .chain(written_once.then(|| BACKUPS.to_owned()))
        .collect();
    let notice = (!notice.is_empty()).then(|| notice.join("。"));
    summary.extend(ledger.as_ref().and_then(Ledger::lost));
    let mut effects = Effects::none();
    effects.push(
        EffectKind::McpConnection,
        path.to_str().map(str::to_owned),
        "收回放行过的密钥，文件里换回密钥的名字",
    );
    let binding = ConfirmationBinding::new(
        "secret.revoke",
        vec![target.into(), id.into(), name.clone()],
        digest_json(&(
            ledger.as_ref().map(Ledger::revision),
            node_sha256(&effective.node),
            node_sha256(&before),
            &fragments,
        ))?,
        "",
        digest_json(&(path, &pointer, &named, &readers, &over, &gone, &said))?,
    );
    let details = vec![format!("在配置里的位置 {pointer}")];
    let (path, change) = (path.clone(), change);
    Ok(Prepared {
        binding,
        effects,
        summary,
        details,
        state: Box::new(Revoke {
            ledger,
            effective,
            change,
            path,
            pointer,
            over,
            gone,
            users,
            notice,
        }),
    })
}

fn landing_fields(landing: &effective::Landing, server: &str) -> Value {
    let mut all = landing.target.mcp.iter();
    let found = all.find(|m| m.id == server);
    found.map_or(Value::Null, |m| m.fields.clone())
}

fn commit(ctx: &Ctx, tx: Tx, prepared: Prepared, proof: Option<Confirmation>) -> Result<Value> {
    if !ctx.caller.can_confirm()
        || proof.as_ref().map(Confirmation::binding) != Some(prepared.binding.digest()?.as_str())
    {
        return Err(Code::NeedsLocalConfirmation.err(WAIT));
    }
    let state = match prepared.state.downcast::<Forget>() {
        Ok(state) => {
            let Forget {
                mut ledger,
                at,
                target,
            } = *state;
            ledger.drop_recorded(&at);
            let receipt = ledger
                .apply(ctx.env, &tx.lock, private::Writes::default())
                .map_err(|_| reason("write_failed"))?;
            return Ok(json!({"status": Status::Pending, "receipt": receipt, "targets": [target]}));
        }
        Err(state) => state,
    };
    let Revoke {
        ledger,
        effective,
        change,
        path,
        pointer,
        over,
        gone,
        users,
        notice,
    } = *state.downcast::<Revoke>().map_err(|_| pending())?;
    let mut writes = private::Writes::default();
    writes.0.changes.extend(change);
    let mut next = effective.ledger.clone();
    next.released.retain(|key, _| !over.contains(key));
    if !gone.is_empty() {
        traces::looked(&mut next, ctx.env.paths(), &path, |id| !gone.contains(id))?;
    }
    if next != effective.ledger {
        let change = next.change(ctx.env.paths(), &effective.node)?;
        writes.0.changes.push(change);
    }
    let receipt = match ledger {
        Some(mut ledger) => {
            ledger.forget(&path, &pointer)?;
            ledger.apply(ctx.env, &tx.lock, writes)
        }
        None => ledger::install(&Writer::new(tx.lock.paths()), &tx.lock, &writes.0),
    }
    .map_err(|_| reason("write_failed"))?;
    let mut out = json!({"status": Status::Pending, "receipt": receipt, "targets": users});
    if let Some(notice) = notice {
        out["notice"] = json!(notice);
    }
    Ok(out)
}
