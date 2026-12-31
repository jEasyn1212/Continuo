//! `secret.revoke`: put the name of the secret back into the agent's file now, and forget the
//! release. Rests on what this machine wrote only, so it also works when nothing can be
//! released: the library is moving, a program was replaced, the device is not set up.
use super::found::{holds, numbers, quoted};
use super::keep::{released_as, remains, CLOSED};
use super::traces::Moved;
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
        "取消已记下的许可，写入或交接时不再写密钥",
    );
    let mut summary = vec![
        format!("不再允许配置 {target} 用密钥「{id}」，取消已记下的许可"),
        "它还没写进任何文件，这次也不改 agent 的文件".to_owned(),
    ];
    if *readers > 1 {
        summary.push("读同一处的其他配置，记下的也一起取消".into());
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
    /// What is off the record, by the file it was released into.
    gone: Vec<(traces::Trace, BTreeSet<String>)>,
    /// The landings that have the connection.
    users: BTreeSet<String>,
    notice: Option<String>,
    /// Whether the file still has the value anywhere. `None`: nobody can tell.
    remains: Option<bool>,
}

/// What became of the files of records that are not where they were written.
#[derive(Default)]
struct Elsewhere {
    /// What the person confirms.
    words: Vec<String>,
    /// Something of it is still there: that record stays.
    stays: Vec<(PathBuf, BTreeSet<usize>, String)>,
    gone: Vec<(traces::Trace, BTreeSet<String>)>,
}

/// A file made anew where another one was says nothing about that one: it is looked for itself.
fn elsewhere(
    guard: &crate::v2::contract::paths::PathGuard,
    released: &Released,
    path: &Path,
    records: &[(traces::Trace, Option<Moved>)],
) -> Elsewhere {
    let mut out = Elsewhere::default();
    for (trace, moved) in records {
        let (at, names) = (trace.at.display(), quoted(&trace.secrets));
        let was = format!("以前允许使用的密钥{names}写在原来的 {at} 里");
        let words = match moved {
            None => continue,
            Some(Moved::Lost) => {
                let other = match trace.at.exists() {
                    true => format!("，现在的 {at} 不是它"),
                    false => String::new(),
                };
                format!(
                    "{was}。那个目录已经不在原处{other}。只找了它原来的旁边有没有改了名的，和配置在用的目录，都不是；这台电脑上别的地方没有找。是你自己挪走的，先去那里把旧密钥删掉，再来确认。确认以后就当作已经处理，以后不再提醒"
                )
            }
            Some(Moved::To(to)) => {
                let now = format!("{was}，那个文件现在是 {}", to.display());
                match verify::read_node(guard, to) {
                    Ok(None) => format!(
                        "{now}，但是那里没有这个文件了。确认你已经处理掉它里面的密钥，以后不再提醒"
                    ),
                    Ok(node) => {
                        let has = released.has_any(path, trace, node.as_ref());
                        let lines: BTreeSet<usize> = has.values().flatten().copied().collect();
                        if !lines.is_empty() {
                            let words = format!(
                                "{now}，第 {} 行还有密钥。先打开它，把那几行里的密钥删掉，再收回一次",
                                numbers(&lines)
                            );
                            out.stays.push((to.clone(), lines, words));
                            continue;
                        }
                        match trace.secrets.iter().all(|id| has.contains_key(id)) {
                            true => format!("{now}，查过了，里面已经没有"),
                            false => format!(
                                "{now}，本机查不了里面还有没有。请自己打开它，确认已经删干净，以后不再提醒"
                            ),
                        }
                    }
                    Err(_) => {
                        let words = format!("{now}，现在读不到。等能读到了再收回一次");
                        out.stays.push((to.clone(), BTreeSet::new(), words));
                        continue;
                    }
                }
            }
        };
        out.words.push(words);
        out.gone.push((trace.clone(), trace.secrets.clone()));
    }
    out
}

const BACKUPS: &str = "Continuo 的备份里还有旧的密钥，只有这个账户能读，满 30 天清掉；交接时留的备份不会自动删。要彻底作废，得去服务那边换一个新密钥";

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
        let paused = live.available(target).is_err() && released.secrets(path, f).contains(id);
        (entry == Some(server) || paused) && !takes(server) && has()
    };
    let mine = |path: &Path, f: &Fragment| {
        let name = connection(f).filter(|_| f.readers.iter().any(|r| r == target))?;
        let named = entry.is_none_or(|e| e == name) && (takes(&name) || had(path, f, &name));
        named.then_some(name)
    };
    if landing.is_none() && !places.iter().any(|(path, f)| mine(path, f).is_some()) {
        return Err(Code::NotFound.err("这台电脑上没有这份配置"));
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
        return Err(Code::NotFound.err("这份配置没有连接在文件里用这个密钥"));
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
    // One nobody can do anything about now is in nobody's way. Where nothing is left, the one
    // that still has something on record is what there is to settle.
    let rank = |(path, f, _): &&(&PathBuf, &Fragment, String)| {
        let none = released.records(path).is_empty();
        let first = match look(path, f) {
            // It went, and what was written into it is on record somewhere else.
            (Ok(None), _) if none => 4,
            (_, found) => match found {
                Found::Unsure(it) if it.left() && it.named().is_some() => 0,
                Found::Standing(_) => 1,
                Found::Unsure(it) if it.named().is_some() || it.asks().is_some() => 1,
                Found::Unsure(_) => 2,
                Found::Nothing(_) => 3,
            },
        };
        (first, none)
    };
    let Some((path, f, name)) = all.iter().min_by_key(rank).cloned() else {
        return Err(Code::NotFound.err("还没允许这份配置用这个密钥"));
    };
    let pointer = f.locator.clone().unwrap_or_default();
    let readers = Readers::live(&host, live).of(path, Some(f));

    let fragments = owned.get(path).cloned().unwrap_or_default();
    let written = path.display();
    let (before, found) = look(path, f);
    let evidence = released.has(path, f);
    let records = match evidence {
        true => released.records(path),
        false => Vec::new(),
    };
    let missing = matches!(before, Ok(None));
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
    let mut remaining = None;
    let asked = matches!(&found, Found::Unsure(it) if it.asks().is_some() && it.back().is_none());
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
            remaining = Some(released.anywhere(path, f, after.as_ref(), &[(&op.op, node)]));
            let rest = match (apart.is_empty(), closed) {
                (true, true) => "只换允许时写的那一处".to_owned(),
                (true, false) => "密钥不再留在这个文件里".to_owned(),
                (false, _) => apart.join("；"),
            };
            (
                after,
                named,
                format!("修改 {written}：换回密钥的名字，{rest}"),
            )
        }
        // It may only be away for now: that it is not there says nothing.
        (None, _) if evidence && missing => {
            let said = format!("现在没有 {written} 这个文件，只取消许可记录");
            (None, None, said)
        }
        (None, Found::Unsure(unsure)) => match (unsure.asks(), unsure.named()) {
            (Some(asks), _) => {
                let kept = |lines| format!("第 {} 行按你自己的内容算，没有动", numbers(lines));
                apart.extend(unsure.back().map(kept));
                (None, None, asks)
            }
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
                true => format!("{written} 里已经没有这个密钥，只取消许可记录"),
                false => format!("只取消许可记录，不改 {written}；{}", apart.join("；")),
            };
            (None, None, said)
        }
        _ => (
            None,
            None,
            "密钥还没写进文件，只取消已经确认过的部分".to_owned(),
        ),
    };
    let remaining =
        remaining.unwrap_or_else(|| released.anywhere(path, f, after.as_ref().or(node), &[]));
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
        return Err(Code::NotFound.err("还没允许这个连接用这个密钥"));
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
        format!("收回配置 {target} 的 MCP 连接「{name}」的密钥"),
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
    // Only a person settles it: which secrets, and in which file.
    let strays = released.strays(path);
    let here: Vec<&traces::Trace> = (records.iter())
        .filter(|(_, moved)| moved.is_none())
        .map(|(trace, _)| trace)
        .collect();
    let old = here.iter().flat_map(|t| &t.secrets);
    let old: BTreeSet<String> = old.filter(|id| strays.contains(*id)).cloned().collect();
    let names = quoted(&old);
    if missing && !here.is_empty() {
        let all = quoted(&here.iter().flat_map(|t| t.secrets.clone()).collect());
        summary.push(format!(
            "以前允许使用的密钥{all}写在 {written} 里，这个文件现在不在。它要是只是挪开了，先放回来再收回；确认已经处理掉它里面的密钥，以后不再提醒"
        ));
    } else if (closed || asked) && !names.is_empty() {
        summary.push(format!(
            "以前写进这个文件的密钥{names}也说不准还在不在里面。确认以后就当作已经没有，以后不再提醒"
        ));
    } else if !names.is_empty() {
        summary.push(format!(
            "以前写进这个文件的密钥{names}，{written} 里也查过了，以后不再找"
        ));
    }
    let elsewhere = elsewhere(ctx.env.guard(), &released, path, &records);
    // What was written into another file says nothing about this one, nor this one about it.
    let whole = elsewhere.words.is_empty() && elsewhere.stays.is_empty();
    let remains = remaining.filter(|there| *there || whole);
    if let (true, Some((to, lines, words))) = (change.is_none(), elsewhere.stays.first()) {
        let details = json!({"reason": "value_remains", "path": to, "entry": name, "lines": lines});
        return Err(Code::Blocked.err(words.clone()).details(details));
    }
    summary.extend(elsewhere.words.iter().cloned());
    summary.extend(elsewhere.stays.iter().map(|(.., words)| words.clone()));
    let mut gone = elsewhere.gone;
    if evidence {
        let others = places
            .iter()
            .filter(|(p, g)| p == path && g.locator != f.locator);
        let used: BTreeSet<String> = others.flat_map(|(_, g)| released.uses(g)).collect();
        let mine = released.uses(f).into_iter().chain(strays);
        let mine: BTreeSet<String> = mine.filter(|id| !used.contains(id)).collect();
        gone.extend(here.into_iter().map(|t| (t.clone(), mine.clone())));
    }
    if takes(&name) && !behind {
        summary.push(format!(
            "再次允许用密钥之前，这几份配置用不了这个连接：{}",
            all.join("、")
        ));
    }
    summary.extend(written_once.then(|| BACKUPS.to_owned()));
    // What stays is said again once it is done.
    let stays = (!apart.is_empty()).then(|| format!("{written} {}", apart.join("；")));
    let unseen = closed.then(|| format!("{written}：{CLOSED}。请自己打开这个文件看一遍"));
    let notice: Vec<String> = (stays.into_iter())
        .chain(unseen)
        .chain(elsewhere.stays.into_iter().map(|(.., words)| words))
        .chain(written_once.then(|| BACKUPS.to_owned()))
        .collect();
    let notice = (!notice.is_empty()).then(|| notice.join("。"));
    summary.extend(ledger.as_ref().and_then(Ledger::lost));
    let mut effects = Effects::none();
    effects.push(
        EffectKind::McpConnection,
        path.to_str().map(str::to_owned),
        "不再允许用密钥，文件里把密钥换回它的名字",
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
        digest_json(&(path, &pointer, &named, &readers, &over, &gone, &summary))?,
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
            remains,
        }),
    })
}

fn said(remains: Option<bool>) -> &'static str {
    match remains {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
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
            // It was never written, and nobody looked at the file.
            return Ok(json!({
                "status": Status::Pending,
                "receipt": receipt,
                "targets": [target],
                "changed": false,
                "remains": said(None),
            }));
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
        remains,
    } = *state.downcast::<Revoke>().map_err(|_| pending())?;
    let mut writes = private::Writes::default();
    let changed = change.as_ref().is_some_and(|c| c.before != c.after);
    writes.0.changes.extend(change);
    let mut next = effective.ledger.clone();
    next.released.retain(|key, _| !over.contains(key));
    if !gone.is_empty() {
        traces::looked(&mut next, ctx.env.paths(), &gone)?;
    }
    if next != effective.ledger {
        let change = next.change(&tx.lock, &effective.node)?;
        writes.0.changes.push(change);
    }
    // This confirmed transaction can only withdraw the identified credential
    // from the reviewed file. The opaque landing reference stays untouched.
    let paused = users
        .iter()
        .any(|id| effective.ledger.available(id).is_err());
    let _by_hand = paused.then(|| tx.lock.by_hand());
    let receipt = match ledger {
        Some(mut ledger) => {
            ledger.forget(&path, &pointer)?;
            ledger.apply(ctx.env, &tx.lock, writes)
        }
        None => ledger::install(&Writer::new(tx.lock.paths()), &tx.lock, &writes.0),
    }
    .map_err(|_| reason("write_failed"))?;
    let mut out = json!({
        "status": Status::Pending,
        "receipt": receipt,
        "targets": users,
        "changed": changed,
        "remains": said(remains),
    });
    if let Some(notice) = notice {
        out["notice"] = json!(notice);
    }
    Ok(out)
}
