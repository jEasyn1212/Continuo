//! `secret.revoke`: put the name of the secret back into the agent's file now, and forget the
//! release. Rests on what this machine wrote only, so it also works when nothing can be
//! released: the library is moving, a program was replaced, the device is not set up.
use super::found::{holds, numbers};
use super::keep::{elsewhere, leftover, remains, server};
use super::*;
use crate::v2::takeover::verify;

pub fn handler() -> Handler {
    Handler::Mutate { prepare, commit }
}

struct Revoke {
    ledger: Option<Ledger>,
    effective: effective::Loaded,
    change: Option<FileChange>,
    path: PathBuf,
    pointer: String,
    server: String,
    readers: BTreeSet<String>,
    /// Those of them that have the connection.
    users: BTreeSet<String>,
    notice: Option<&'static str>,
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
    let host = ctx.env.adapters();
    let landing = live
        .landings
        .get(target)
        .ok_or_else(|| Code::NotFound.err("this landing is not on this machine"))?;
    let takes = |server: &str| {
        let mut all = landing.target.mcp.iter();
        entry.is_none_or(|e| e == server)
            && all.any(|m| m.id == server && secret_ids(&m.fields).contains(id))
    };
    let owned = writer.ownership()?;
    let released = Released::new(live, &host, ctx.env.paths());
    // What the person took out of Continuo's hands, too: only the value goes.
    let gone = released.places(&owned).into_iter();
    let gone: Vec<_> = gone.filter(|(_, f)| f.sha256.is_none()).collect();
    let ours = (owned.iter())
        .flat_map(|(path, all)| all.iter().map(move |f| (path, f)))
        .filter(|(_, f)| f.sha256.is_some());
    let found = ours.chain(gone.iter().map(|(path, f)| (path, f)));
    let found = found
        .filter(|(_, f)| f.readers.iter().any(|r| r == target) && server(f).is_some_and(takes));
    // A value goes even when no record can be kept: releasing it again says what is wrong.
    let ledger = Ledger::or_afresh(ctx.env).ok();
    let mut found: Vec<_> = found.collect();
    if found.is_empty() {
        return Err(
            Code::NotFound.err("no connection of this landing has this secret in a file here")
        );
    }
    if found.len() > 1 {
        // Where nothing was released there is nothing to take back.
        found.retain(|(path, f)| {
            let at = f.locator.as_deref().unwrap_or_default();
            released.has(f) || ledger.as_ref().is_some_and(|l| l.has(path, at))
        });
    }
    let servers: BTreeSet<&str> = found.iter().filter_map(|(_, f)| server(f)).collect();
    if servers.len() > 1 {
        return Err(ambiguous(servers));
    }
    let Some(&(path, f)) = found.first() else {
        return Err(Code::NotFound.err("this secret is not released for this landing"));
    };
    let name = server(f).ok_or_else(pending)?.to_owned();
    let pointer = f.locator.clone().unwrap_or_default();
    let readers = Readers::live(&host, live).of(path, Some(f));

    let fragments = owned.get(path).cloned().unwrap_or_default();
    let written = path.display();
    let before = verify::read_node(ctx.env.guard(), path);
    let evidence = released.has(f);
    let found = released.found(path, f, &before);
    let node = before.as_ref().ok().and_then(Option::as_ref);
    let was = released.op(path, f).and_then(|op| {
        let raw = transforms::fragment_sha256(&op.op, node).ok()?;
        let intact = f.sha256.is_some() && raw == f.sha256;
        let ours = intact || matches!(found, Found::Standing(_));
        ours.then_some((op, raw))
    });
    // Names of variables are no secrets: none of them is in a backup.
    let mut written_once = evidence;
    let nothing = match evidence {
        true => format!("{written} 里已经没有这个密钥，只取消放行记录"),
        false => "密钥还没写进文件，只取消已经确认过的部分".to_owned(),
    };
    let (after, named, said) = match (was, found) {
        (Some((op, raw)), _) => {
            let after = transforms::materialize(&op.op, node)
                .map_err(|e| theirs(e, || about(reason("native_changed"), "path", json!(path))))?;
            let named = transforms::fragment_sha256(&op.op, after.as_ref())?;
            if named == raw {
                (None, named, nothing)
            } else {
                written_once = holds(&op.op, node);
                if let Some(lines) = leftover(&op.op, node, after.as_ref())? {
                    return Err(remains(path, &name, &lines));
                }
                let rest = match elsewhere(&op.op, node, after.as_ref())? {
                    true => "这个文件的别的设置里还有同样的内容，那不是这个连接的，不动",
                    false => "密钥不再留在这个文件里",
                };
                (
                    after,
                    named,
                    format!("修改 {written}：换回密钥的名字，{rest}"),
                )
            }
        }
        (None, Found::Unsure(unsure)) => {
            let Some((after, named)) = unsure.named() else {
                return Err(unsure.error());
            };
            let said = format!(
                "修改 {written}：只把第 {} 行里的密钥换回它的名字。这一条的其他内容不是 Continuo 写的，都留着",
                numbers(unsure.lines())
            );
            (Some(after.clone()), Some(named.to_owned()), said)
        }
        (None, _) => (None, None, nothing),
    };
    let before = before.unwrap_or_default();
    let change = after.map(|mut after| {
        if let NodeState::File { mode, .. } = &mut after {
            *mode = 0o600;
        }
        let mut fragments = fragments.clone();
        let mut mine = fragments.iter_mut();
        if let Some(g) = mine.find(|g| g.locator == f.locator && g.sha256.is_some()) {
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
        return Err(Code::NotFound.err("this secret is not released for this connection"));
    }

    // Others only read the file: they lose nothing they had.
    let users: BTreeSet<String> = f.readers.iter().cloned().collect();
    let all: Vec<&str> = users.iter().map(String::as_str).collect();
    let mut summary = vec![
        format!("收回落点 {target} 的 MCP 连接「{name}」的密钥"),
        said,
    ];
    let used = secret_ids(&landing_fields(landing, &name));
    if used.len() > 1 {
        let used: Vec<&str> = used.iter().map(String::as_str).collect();
        summary.push(format!("这个连接用到的密钥一起收回：{}", used.join("、")));
    }
    summary.push(format!(
        "重新放行以前，这几个落点用不了这个连接：{}",
        all.join("、")
    ));
    let notice = written_once.then_some(BACKUPS);
    summary.extend(notice.map(str::to_owned));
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
        digest_json(&(path, &pointer, &named, &readers))?,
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
            server: name,
            readers,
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
    let Revoke {
        ledger,
        effective,
        change,
        path,
        pointer,
        server,
        readers,
        users,
        notice,
    } = *prepared.state.downcast::<Revoke>().map_err(|_| pending())?;
    let mut writes = private::Writes::default();
    writes.0.changes.extend(change);
    let mut next = effective.ledger.clone();
    for reader in &readers {
        let key = EntryKey::new(reader, EntrySlot::Mcp, &server);
        next.released.remove(&key.to_string());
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
