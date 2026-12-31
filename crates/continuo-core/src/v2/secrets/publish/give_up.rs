//! The person's part in an interrupted publication (`sync.repair`): give it up, or push it once
//! more after somebody took the remote back. `transaction` settles everything else by itself.
use super::transaction::{Found, GivenUp, Stop};
use super::*;

/// Where `main` goes when the operation is given up.
enum Main {
    /// Its commit is not on `main`.
    Stays,
    /// To the commit before it.
    Before(String),
    /// Also there, with what was saved after it.
    Saved(RepoChangeset),
}

/// What a person confirms, computed again under the lock before anything changes.
pub(crate) struct GiveUp {
    pub binding: ConfirmationBinding,
    pub effects: Effects,
    pub summary: Vec<String>,
    pub details: Vec<String>,
    again: bool,
    main: Main,
    child: Option<String>,
    /// `None`: the remote could not be asked.
    found: Option<Found>,
}

/// How to take back an operation that did arrive.
pub(super) fn opposite(operation: &str) -> &'static str {
    match operation {
        "device.approve" => "要取消信任，另外移除这台设备",
        "device.revoke" => "要重新信任，让那台设备再申请一次，再批准",
        "secret.publish" => "不想要的密钥，另外移除",
        "secret.forget" => "还要用这个密钥，重新填写再发布",
        "library.encrypt" => "要改回明文，新建一条不加密的，再删掉这条",
        "import.batch_commit" => "不想要的内容，在知识库里删除",
        "recovery.create" => "要换口令，再创建一次",
        "device.request" => "不想加入，让可信设备不要批准",
        _ => "要撤销，另外做一次相反的操作",
    }
}

impl Vault<'_> {
    /// `again`: push it once more instead of giving it up; only after the remote was taken back.
    pub(crate) fn give_up_plan(&self, lock: &TxLock, again: bool) -> Result<GiveUp> {
        self.current(lock)?;
        let pending = self.state.pending.as_ref().filter(|p| p.open());
        let pending = pending.ok_or_else(|| {
            Code::NotFound
                .err("没有推送时断了、还没核对完的操作")
                .details(json!({"next": "sync.run"}))
        })?;
        let title = pending.title();
        let operation = pending.operation.as_deref().unwrap_or_default();
        let head = self.head()?;
        let child = self.child(pending, &head)?;
        let mut tip = None;
        let found = match &child {
            None => Some(Found::Nothing),
            Some(child) => match self.s.remote_tip(lock) {
                Ok(now) => {
                    let found = self.judge(child, now.as_deref())?;
                    tip = now;
                    Some(found)
                }
                Err(_) => None,
            },
        };
        // It was there, and nobody can say now whether it still is: that decides what is right.
        if let (None, Some(child)) = (&found, &child) {
            if self.seen(child)? {
                return Err(Code::Blocked
                    .err(format!(
                        "「{title}」推上去过，现在连不上私有仓库，看不出它还在不在，所以没有做任何改动。先联网同步一次：还在就会收尾，不在了再决定"
                    ))
                    .details(json!({
                        "reason": "publication_unasked",
                        "operation": pending.operation,
                        "next": "sync.run",
                    })));
            }
        }
        if matches!(found, Some(Found::Arrived(_))) {
            return Err(Code::Blocked
                .err(match again {
                    true => {
                        format!("「{title}」已经在私有仓库里了，不用再推。先同步一次，把它收尾")
                    }
                    false => format!(
                        "「{title}」已经推上去了，放弃不了。先同步一次，把它收尾；{}",
                        opposite(operation)
                    ),
                })
                .details(json!({
                    "reason": "publication_arrived",
                    "operation": pending.operation,
                    "undo": opposite(operation),
                    "next": "sync.run",
                })));
        }
        let taken_back = matches!(found, Some(Found::Lost(Stop::TakenBack)));
        let replaced = matches!(found, Some(Found::Lost(Stop::Replaced)));
        let lost = taken_back || replaced;
        if again && replaced {
            return Err(Code::Blocked
                .err(format!(
                    "私有仓库又变了，已经不在这次操作之前，「{title}」不能再推一次。可以放弃它，同步以后再重做"
                ))
                .details(json!({
                    "reason": "publication_unsettled",
                    "operation": pending.operation,
                    "next": "sync.repair",
                    "action": "give_up",
                    "stop": Stop::Replaced,
                })));
        }
        if again && !taken_back {
            return Err(Code::Blocked
                .err("只有推上去过、又被退回的操作才能这样再推一次。先同步一次")
                .details(json!({"next": "sync.run"})));
        }

        let mut left = BTreeSet::new();
        let main = match &child {
            Some(child) if pending.enrollment.is_none() && !again => {
                if *child == head {
                    Main::Before(pending.parent.clone())
                } else {
                    let plain = operation == "import.batch_commit";
                    let (changes, out) =
                        self.s
                            .saved_since(&pending.parent, &head, Some(child), plain)?;
                    left = out;
                    match changes.changes.is_empty() {
                        true => Main::Before(pending.parent.clone()),
                        false => Main::Saved(changes),
                    }
                }
            }
            _ => Main::Stays,
        };

        let mut effects = Effects::none();
        if lost {
            effects.push(
                EffectKind::RemoteChange,
                None,
                match again {
                    true => "把这次操作的内容再推到私有仓库",
                    false => "以私有仓库现在的内容为准，接受它丢过这次操作",
                },
            );
        }
        let mut summary = vec![match again {
            true => format!("把上次的「{title}」再推一次；内容和你当时确认的一样"),
            false => format!("放弃上次的「{title}」，回到做它之前"),
        }];
        if taken_back {
            summary.push(
                "它推上去过，后来私有仓库被退回到这次操作之前；确认是你或你信任的人退回的".into(),
            );
        }
        if replaced {
            summary.push(
                "它推上去过，后来私有仓库变了，现在里面没有它；确认是你或你信任的人改的".into(),
            );
        }
        if !again {
            if let ("device.revoke", Some(child)) = (operation, &child) {
                let now = self.list(child)?.map(|l| l.devices).unwrap_or_default();
                let before = self.list(&pending.parent)?.map(|l| l.devices);
                let kept = before.into_iter().flatten();
                let kept = kept.filter(|d| now.iter().all(|n| n.id != d.id));
                summary.extend(
                    kept.map(|d| format!("设备「{}」仍然受信任，还能解开密钥和加密内容", d.id)),
                );
            }
            if let Main::Saved(changes) = &main {
                let n = changes.changes.len();
                summary.push(format!("后来在这台电脑上保存的内容留下，共 {n} 个文件："));
                summary.extend(changes.paths().map(str::to_owned));
            }
            if !left.is_empty() {
                summary.push(format!(
                    "后来这几个加密的改动不能带过来，要重做：{}",
                    left.iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join("、")
                ));
            }
            summary.push("没发布的密钥和还没加密的原文都在；换下来的历史另外留在这台电脑上".into());
            if matches!(found, None | Some(Found::Waiting(_))) {
                summary.push(format!(
                    "还不能确定它有没有推上去。万一已经到了，下次同步会告诉你；到时{}",
                    opposite(operation)
                ));
            }
        }
        let details = vec![
            format!("这次操作的提交 {}", child.as_deref().unwrap_or("还没有")),
            format!("它之前的提交 {}", pending.parent),
            format!("本机现在的提交 {head}"),
            format!(
                "私有仓库现在的提交 {}",
                tip.as_deref().unwrap_or("没有问到")
            ),
        ];
        let how = match &main {
            Main::Stays => None,
            Main::Before(to) => Some(to.clone()),
            Main::Saved(changes) => Some(changes.digest()?),
        };
        let binding = ConfirmationBinding::new(
            "sync.repair",
            vec![
                self.repo.repo_id.clone(),
                ["give_up", "publish_again"][usize::from(again)].into(),
                operation.to_owned(),
            ],
            digest_json(&(&self.original, &head, self.remote()?))?,
            &pending.parent,
            digest_json(&(how, tip, lost, &left))?,
        );
        Ok(GiveUp {
            binding,
            effects,
            summary,
            details,
            again,
            main,
            child,
            found,
        })
    }

    pub(crate) fn give_up(
        &mut self,
        lock: &TxLock,
        shown: &GiveUp,
        proof: &Confirmation,
    ) -> Result<Value> {
        let plan = self.give_up_plan(lock, shown.again)?;
        if proof.binding() != plan.binding.digest()? {
            return Err(Code::ConfirmationStale.err("这次操作的情况变了，请重新核对"));
        }
        let pending = self.state.pending.as_mut().ok_or_else(blocked)?;
        let (operation, parent) = (pending.operation.clone(), pending.parent.clone());
        if plan.again {
            pending.stop = None;
            self.save(lock)?;
            self.s.accept_rewind(lock, &parent)?;
            let settled = self.settle(lock)?;
            return Ok(json!({"settled": settled, "active_changed": false}));
        }
        let from = self.head()?;
        let (to, kept) = match &plan.main {
            Main::Stays => (from.clone(), 0),
            Main::Before(to) => (to.clone(), 0),
            Main::Saved(changes) => (self.s.save_on_base(lock, changes)?, changes.changes.len()),
        };
        // From here on it is given up, also when this stops halfway: the next round goes on.
        let pending = self.state.pending.as_mut().ok_or_else(blocked)?;
        pending.stop = None;
        pending.enrollment = plan.child;
        pending.given_up = Some(GivenUp {
            from,
            to: to.clone(),
        });
        self.save(lock)?;
        self.go_back(lock)?;
        let certain = match plan.found {
            None | Some(Found::Waiting(_)) => false,
            Some(found) => {
                self.forget(lock, found)?;
                true
            }
        };
        Ok(json!({
            "given_up": operation,
            "commit": to,
            "kept": kept,
            "certain": certain,
            "active_changed": false,
        }))
    }

    fn go_back(&self, lock: &TxLock) -> Result<()> {
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        match &pending.given_up {
            Some(moves) if self.head()? == moves.from => {
                self.s.step_back(lock, &moves.from, &moves.to)
            }
            _ => Ok(()),
        }
    }

    /// The first round after the person gave it up: finish that, and look whether it arrived
    /// nevertheless. Then it is part of the library like any commit of another device, and
    /// nothing of it is finished here. Returns its commit.
    pub(super) fn let_go(&mut self, lock: &TxLock) -> Result<Option<String>> {
        self.go_back(lock)?;
        let found = self.look(lock)?;
        self.forget(lock, found)
    }

    fn forget(&mut self, lock: &TxLock, found: Found) -> Result<Option<String>> {
        let pending = self.state.pending.as_ref().ok_or_else(blocked)?;
        if matches!(found, Found::Lost(_)) {
            self.s.accept_rewind(lock, &pending.parent)?;
        }
        // It was this device that approved, so the list that says so is no forgery. Whether
        // that list is used is still asked like for any other.
        if let (Found::Arrived(child), Some(id)) = (&found, &pending.approved_id) {
            if self.attempted(pending, child)? {
                let list = self.list(child)?.ok_or_else(blocked)?;
                if let Some(d) = list.devices.iter().find(|d| d.id == *id) {
                    self.state.issued.insert(id.clone(), digest_json(d)?);
                }
            }
        }
        self.state.pending = None;
        self.save(lock)?;
        Ok(match found {
            Found::Arrived(child) => Some(child),
            _ => None,
        })
    }
}
