//! `secret.revoke`: put the name of the secret back into the agent's file now, and forget the
//! release. Rests on what this machine wrote only, so it also works when nothing can be
//! released: the library is moving, a program was replaced, the device is not set up.
use super::keep::{gone, remains, server};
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
    server: String,
    readers: BTreeSet<String>,
    /// Those of them that have the connection.
    users: BTreeSet<String>,
}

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
    let ledger = Ledger::load(ctx.env).ok();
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
    let found = owned.iter().flat_map(|(path, fragments)| {
        let mine = fragments.iter().filter(|f| {
            f.sha256.is_some()
                && f.readers.iter().any(|r| r == target)
                && server(f).is_some_and(takes)
        });
        mine.map(move |f| (path, fragments, f))
    });
    let mut found: Vec<_> = found.collect();
    if found.is_empty() {
        return Err(
            Code::NotFound.err("no connection of this landing has this secret in a file here")
        );
    }
    if found.len() > 1 {
        // Where nothing was released there is nothing to take back.
        found.retain(|(path, _, f)| {
            let key = server(f).map(|s| EntryKey::new(target, EntrySlot::Mcp, s).to_string());
            let at = f.locator.as_deref().unwrap_or_default();
            key.is_some_and(|key| live.released.contains_key(&key))
                || ledger.as_ref().is_some_and(|l| l.has(path, at))
        });
    }
    let servers: BTreeSet<&str> = found.iter().filter_map(|(_, _, f)| server(f)).collect();
    if servers.len() > 1 {
        return Err(ambiguous(servers));
    }
    let Some(&(path, fragments, f)) = found.first() else {
        return Err(Code::NotFound.err("this secret is not released for this landing"));
    };
    let name = server(f).ok_or_else(pending)?.to_owned();
    let pointer = f.locator.clone().unwrap_or_default();
    let readers = Readers::live(&host, live).of(path, Some(f));

    let edited = || about(reason("native_changed"), "path", json!(path));
    let released = Released {
        live,
        host: &host,
        paths: ctx.env.paths(),
    };
    let op = released.op(path, f).ok_or_else(edited)?.op;
    let before = verify::read_node(ctx.env.guard(), path)?;
    let raw = transforms::fragment_sha256(&op, before.as_ref()).map_err(|_| edited())?;
    if raw != f.sha256 {
        return Err(edited());
    }
    let mut after = transforms::materialize(&op, before.as_ref()).map_err(|e| theirs(e, edited))?;
    let named = transforms::fragment_sha256(&op, after.as_ref())?;
    let change = if raw == named {
        None
    } else {
        if !gone(&op, before.as_ref(), after.as_ref())? {
            return Err(remains(path, &name));
        }
        if let Some(NodeState::File { mode, .. }) = &mut after {
            *mode = 0o600;
        }
        let mut fragments = fragments.clone();
        for g in fragments.iter_mut().filter(|g| g.locator == f.locator) {
            g.sha256.clone_from(&named);
        }
        Some(FileChange {
            path: path.clone(),
            before: before.clone(),
            after,
            fragments,
        })
    };
    if change.is_none() && !ledger.as_ref().is_some_and(|l| l.has(path, &pointer)) {
        return Err(Code::NotFound.err("this secret is not released for this connection"));
    }

    let written = path.display();
    // Others only read the file: they lose nothing they had.
    let users: BTreeSet<String> = f.readers.iter().cloned().collect();
    let all: Vec<&str> = users.iter().map(String::as_str).collect();
    let mut summary = vec![format!("收回落点 {target} 的 MCP 连接「{name}」的密钥")];
    summary.push(match &change {
        Some(_) => format!("修改 {written}：换回密钥的名字，密钥不再留在这个文件里"),
        None => "密钥还没写进文件，只取消已经确认过的部分".to_owned(),
    });
    let used = secret_ids(&landing_fields(landing, &name));
    if used.len() > 1 {
        let used: Vec<&str> = used.iter().map(String::as_str).collect();
        summary.push(format!("这个连接用到的密钥一起收回：{}", used.join("、")));
    }
    summary.push(format!(
        "重新放行以前，这几个落点用不了这个连接：{}",
        all.join("、")
    ));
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
            fragments,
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
        server,
        readers,
        users,
    } = *state.downcast::<Revoke>().map_err(|_| pending())?;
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
    Ok(json!({"status": Status::Pending, "receipt": receipt, "targets": users}))
}
