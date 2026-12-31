//! A release for a landing nobody applied yet, or that the person gave back. Nothing may be
//! written there, so it is only recorded: which connection, where it goes and who reads it. The
//! apply or the takeover that opens the landing says what it puts where and writes the value in
//! the same transaction ([`Due`]). A recorded release for something else than what is written
//! then does not count; it has to be given again.
use super::{ledger::Ledger, *};
use crate::v2::contract::Plan;

/// What an apply or a takeover of `opening` puts into the files of these landings.
pub struct Due {
    env: ServiceEnv,
    opening: BTreeSet<String>,
    ledger: Ledger,
    /// `None`: nothing can be judged now.
    batch: Option<Batch>,
    /// Among `Batch::ahead`, with who reads the place then.
    found: Vec<(usize, BTreeSet<String>)>,
    /// What was recorded and is not written, in words.
    steps: BTreeSet<String>,
}

const CHANGED: &str = "允许后，它的内容、要写的地方或读它的配置变了";

/// Whether something is recorded for one of `opening`. Unreadable: nothing in it counts, and a
/// release would say so.
pub fn waits(env: &ServiceEnv, opening: &BTreeSet<String>) -> bool {
    let ledger = Ledger::load(env);
    ledger.is_ok_and(|ledger| opening.iter().any(|id| ledger.is_recorded(id)))
}

/// `None`: nothing is recorded for any of `opening`.
pub fn due(env: &ServiceEnv, opening: &BTreeSet<String>) -> Result<Option<Due>> {
    if !waits(env, opening) {
        return Ok(None);
    }
    let mut ledger = Ledger::load(env)?;
    let batch = match host(env).and_then(|host| Batch::read(env, host)) {
        Ok(batch) => Some(batch),
        // An agent did not say its version: the caller asks again, nothing is lost.
        Err(e) if Code::ProbeFailed.is(&e) => return Err(e),
        Err(_) => None,
    };
    let mut steps = BTreeSet::new();
    match &batch {
        Some(batch) => {
            // Another landing's release of the same connection says nothing about this place.
            let recorded =
                |id: &String, server: &str| opening.contains(id) && ledger.recorded(id, server);
            for route in batch.ahead.iter().filter(|r| takes(r, opening)) {
                let mut takers = route.takers.keys();
                if takers.any(|id| recorded(id, &route.server)) && !ledger.ready(route)? {
                    let more = (0..route.asks.slots.len())
                        .map(|n| ledger.approved(route, n))
                        .collect::<Result<Vec<_>>>()?;
                    let new = ledger.newcomers(route)?;
                    steps.insert(match (more.contains(&true), new.is_empty()) {
                        (_, false) => route
                            .not_now(&format!("允许以后，读这个文件的又多了：{}", new.join("、"))),
                        (true, _) => route.not_now("它还有别的密钥没得到允许"),
                        (false, _) => route.not_now(CHANGED),
                    });
                }
            }
            for stopped in batch.stopped.iter().filter(|s| opening.contains(&s.target)) {
                for (server, _) in stopped
                    .uses
                    .iter()
                    .filter(|(s, _)| recorded(&stopped.target, s))
                {
                    steps.insert(format!(
                        "这次不写已允许连接「{server}」用的密钥。现在无法核对它的去向，先写密钥的名字，写完后请再允许一次"
                    ));
                }
            }
            ledger.retain(batch)?;
        }
        None => {
            steps.insert(
                "有些密钥已允许使用，还没写入。库还没同步完或本机密钥没设好，现在无法核对，这次只写密钥的名字，写完后请再允许一次"
                    .to_owned(),
            );
        }
    }
    Ok(Some(Due {
        env: env.clone(),
        opening: opening.clone(),
        ledger,
        batch,
        found: Vec::new(),
        steps,
    }))
}

fn takes(route: &Route, opening: &BTreeSet<String>) -> bool {
    route.takers.keys().any(|id| opening.contains(id))
}

impl Route {
    fn not_now(&self, why: &str) -> String {
        format!(
            "已允许连接「{}」用的密钥这次不写进 {}：{why}。先写密钥的名字，写完后请再允许一次",
            self.server,
            self.path.display()
        )
    }
}

impl Due {
    /// Keep what `plans` render exactly as it was confirmed, for nobody but `readers` who were.
    pub(crate) fn settle(&mut self, plans: &[&Plan], readers: &Readers) -> Result<()> {
        let Some(batch) = &self.batch else {
            return Ok(());
        };
        for (n, route) in batch.ahead.iter().enumerate() {
            if !takes(route, &self.opening) || !self.ledger.ready(route)? {
                continue;
            }
            let wanted = digest_json(&route.asks.op)?;
            let mut ops = plans.iter().flat_map(|p| &p.ops);
            let there = ops.find(|op| {
                op.op.path() == route.path && op.op.locator().as_ref() == Some(&route.pointer)
            });
            let mut now = readers.of(&route.path, None);
            let opened = route.takers.keys().filter(|id| self.opening.contains(*id));
            now.extend(opened.cloned());
            let same = there.is_some_and(|op| digest_json(op).is_ok_and(|now| now == wanted));
            if same && self.ledger.confirmed(route, &now)? {
                self.found.push((n, now));
            } else {
                self.steps.insert(route.not_now(CHANGED));
            }
        }
        Ok(())
    }

    fn routes(&self) -> impl Iterator<Item = &Route> {
        let all = self.batch.iter().flat_map(|b| &b.ahead).enumerate();
        all.filter(|(n, _)| self.found.iter().any(|(at, _)| at == n))
            .map(|(_, route)| route)
    }

    /// The members a value goes into.
    pub(crate) fn places(&self) -> BTreeSet<(PathBuf, String)> {
        self.routes()
            .map(|r| (r.path.clone(), r.pointer.clone()))
            .collect()
    }

    /// What is written where, for the confirmation.
    pub(crate) fn summary(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (n, readers) in &self.found {
            let Some(route) = self.batch.as_ref().and_then(|b| b.ahead.get(*n)) else {
                continue;
            };
            let slots = &route.asks.slots;
            for id in slots.iter().map(|s| &s.id).collect::<BTreeSet<_>>() {
                let mine: Vec<usize> = (0..slots.len()).filter(|n| &slots[*n].id == id).collect();
                out.push(format!(
                    "这次一起写进已允许使用的密钥「{id}」：连接「{}」，去向 {}",
                    route.server, route.display
                ));
                out.extend(route.placed(&mine));
            }
            let readers: Vec<&str> = readers.iter().map(String::as_str).collect();
            if readers.len() > 1 {
                out.push(format!(
                    "这几份配置都读 {}，都用得到上面的密钥：{}",
                    route.path.display(),
                    readers.join("、")
                ));
            }
            out.extend(route.looking_on());
        }
        out
    }

    /// What was released and is not written now, and what to do about it.
    pub(crate) fn steps(&self) -> Vec<String> {
        self.steps.iter().cloned().collect()
    }

    /// Said in place of what tells that such a connection still waits for its secrets.
    pub(crate) fn effects(&self, effects: &mut Effects) {
        for route in self.routes() {
            effects.0.retain(|e| {
                e.kind != EffectKind::SecretDestination
                    || e.entry.as_ref() != Some(&route.server)
                    || e.path.as_deref() != route.path.to_str()
            });
            for slot in &route.asks.slots {
                effects.push(
                    EffectKind::SecretDestination,
                    route.path.to_str().map(str::to_owned),
                    format!(
                        "已允许使用的密钥「{}」一起写进连接「{}」的{}",
                        slot.id,
                        route.server,
                        slot.words()
                    ),
                );
            }
        }
    }

    /// Binds the confirmation to what was released, where it goes and who reads it.
    pub(crate) fn digest(&self) -> Result<String> {
        let batch = self.batch.as_ref();
        let found: Vec<_> = (self.found.iter())
            .filter_map(|(n, readers)| {
                let route = batch?.ahead.get(*n)?;
                Some((&route.fingerprint, readers, &route.beside))
            })
            .collect();
        digest_json(&(found, &self.steps))
    }

    /// Put the values into `changes`, which hold their names, and the release into both ledgers.
    pub(crate) fn fill(mut self, lock: &TxLock, changes: &mut Vec<FileChange>) -> Result<()> {
        let Some(batch) = &self.batch else {
            return Ok(());
        };
        if self.found.is_empty() {
            return Ok(());
        }
        let paths = self.env.paths();
        let at = effective::ledger_path(paths);
        let (mut live, node) = match changes.iter().position(|c| c.path == at) {
            Some(n) => {
                let change = changes.remove(n);
                (
                    effective::Ledger::parse(paths, &change.after)?,
                    change.before,
                )
            }
            None => {
                let now = effective::Ledger::load(paths, &Writer::new(paths))?;
                (now.ledger, now.node)
            }
        };
        for (n, readers) in &self.found {
            let route = batch.ahead.get(*n).ok_or_else(pending)?;
            batch.check_release(&self.env, [route]).map_err(changed)?;
            let mut files = changes.iter_mut();
            let c = files.find(|c| c.path == route.path).ok_or_else(pending)?;
            let mut members = c.fragments.iter_mut();
            let f = members
                .find(|f| f.locator.as_ref() == Some(&route.pointer))
                .ok_or_else(pending)?;
            let (after, sha256) = batch.filled(lock, route, &c.after).map_err(diagnostic)?;
            f.sha256 = sha256;
            let installed = digest_json(&f.sha256)?;
            c.after = Some(after);
            let basis = batch.basis(route)?;
            let (opening, asleep) = (&self.opening, &batch.asleep);
            self.ledger
                .written(route, readers, opening, asleep, &installed, basis)?;
            let evidence = digest_json(&(&route.asks.op, &installed))?;
            for reader in readers {
                let key = EntryKey::new(reader, EntrySlot::Mcp, &route.server);
                live.released.insert(key.to_string(), evidence.clone());
            }
            let secrets = route.asks.slots.iter().map(|s| s.id.clone());
            traces::note(&mut live, paths, &route.path, secrets)?;
        }
        changes.push(live.change(lock, &node)?);
        changes.extend(self.ledger.change()?);
        Ok(())
    }
}
