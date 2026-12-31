// Old commits of the remote that were wrong and are not any more. `format_v1::Fault` lists what
// may be passed over, and it takes the person at this machine to do so. Everything else that is
// wrong in the history stops it for good, and then the error says what a person can do.

/// Old mistakes the person at this machine agreed to pass over, while the newest version was
/// `tip`. It says nothing about a history without that commit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Skipped {
    tip: String,
    slips: BTreeSet<Passed>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Passed {
    commit: String,
    path: String,
    fault: Fault,
}

/// What is to be passed over: every place, and what the person is told about it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Slips {
    all: BTreeSet<Passed>,
    pub rows: Vec<Row>,
}

/// One thing that is wrong from `made` on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    /// Where a name may be told.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub kind: String,
    pub why: String,
    #[serde(flatten)]
    pub made: LastChange,
    /// In words, for a dialog.
    #[serde(skip)]
    pub words: String,
    #[serde(skip)]
    of: Passed,
}

/// The reviewed request to pass over [`Slips`].
#[derive(Clone, Debug)]
pub(crate) struct SkipPlan {
    pub binding: ConfirmationBinding,
    pub slips: Slips,
    pub tip: String,
}

type Found = Vec<(String, Slip)>;

/// What a file of the library is called in the interface, `None` where its name is not told.
fn thing(path: &str) -> Option<String> {
    if !scan::known(path) || crate::v2::contract::redact::suspect(path.as_bytes()).is_some() {
        return None;
    }
    let (deleted, live) = match path.strip_prefix("deleted/") {
        Some(rest) => ("的删除标记", rest),
        None => ("", path),
    };
    let (kind, rest) = live.split_once('/')?;
    let kind = match kind {
        "notes" => "笔记",
        "skills" | "skills.d" | "vendor" => "技能",
        "mcp" => "连接",
        "sets" => "分组",
        "layouts" => "配置方案",
        _ => return None,
    };
    let id = rest.split(['/', '.']).next().unwrap_or_default();
    Some(format!("{kind}「{id}」{deleted}"))
}

/// What is wrong with a file that is never passed over.
fn refused_for(rule: &str, path: &str) -> &'static str {
    match rule {
        scan::FORMAT if path.starts_with("mcp/") => {
            "格式不对，连接里可能写着密钥，读不懂就没法确认没有"
        }
        scan::FORMAT if path.starts_with("layouts/") => {
            "格式不对，这套配置里可能写着某台电脑的路径，读不懂就无法排除这种情况"
        }
        "secret_value" => "里面像是有明文的密钥或口令",
        "absolute_path" => "写了某台电脑上的完整路径",
        "symlink" => "是一个指向别处的链接",
        "submodule" => "是嵌套的 Git 仓库",
        "unreviewed_binary" => "是没有审过的程序或二进制文件",
        "unexpected_executable" => "被标成了可以直接运行",
        "unknown_path" => "不在知识库认识的位置",
        "git_metadata" => "是 Git 自己的文件",
        "gitattributes" => "会改变 Git 处理文件的方式",
        "too_large" => "太大了",
        "invalid_ciphertext" => "应该是加密内容，读出来却不是",
        "repo_mismatch" => "换成了另一个库的标识",
        scan::UNSEALED => "原来是整份加密的，变成了明文",
        _ => "格式不对，而且不是可以跳过的那几种",
    }
}

const SKIP: &str = "skip_history";

/// How many of the places that stop a history are listed.
const SHOWN: usize = 20;

impl Staging {
    /// The day of `commit` on the calendar of this machine.
    fn day(&self, commit: &str) -> Result<String> {
        let args = ["log", "-1", "--date=format-local:%Y-%m-%d", "--format=%cd"];
        let day = trim(self.run(&[&args[..], &[commit, "--"]].concat(), None)?)?;
        let mut parts = day.split('-').map(|n| n.trim_start_matches('0'));
        match (parts.next(), parts.next(), parts.next()) {
            (Some(y), Some(m), Some(d)) => Ok(format!("{y} 年 {m} 月 {d} 日")),
            _ => Ok(day),
        }
    }

    fn made(&self, commit: &str) -> Result<LastChange> {
        self.last_change(commit, &[])?
            .ok_or_else(|| Code::GitFailed.err("a commit of the history is missing"))
    }

    /// When and how `made` came about, in words.
    fn when(&self, made: &LastChange) -> Result<String> {
        let day = self.day(&made.commit)?;
        Ok(match made.outside {
            true => format!("{day}，没有经过 Continuo"),
            false => format!("{day}，用 Continuo 存的，记录里没有写是哪台电脑"),
        })
    }

    /// Check commits that came from the remote. Err: something in them is never passed over.
    fn slips(&self, host: &scan::Host, base: Option<&str>, tip: &str) -> Result<Found> {
        let mut found = scan::past(&self.git, &self.dir, base, tip, host)?;
        self.check_deletions(base, tip, Some(&mut found))?;
        let mut seen = BTreeSet::new();
        found.retain(|(commit, slip)| seen.insert((commit.clone(), slip.path.clone(), slip.fault)));
        Ok(found)
    }

    /// Those of `found` that `tip` still has.
    fn still_wrong(&self, tip: &str, found: &Found) -> Result<Found> {
        let now = grouped(&self.entries(tip)?);
        Ok((found.iter())
            .filter(|(commit, slip)| match slip.fault {
                Fault::Digest => false,
                Fault::Removed => !now.contains_key(&slip.path),
                _ => commit == tip,
            })
            .cloned()
            .collect())
    }

    /// One row for every place that went wrong, not for every commit after it.
    fn rows(&self, found: &Found) -> Result<Vec<Row>> {
        let at: BTreeSet<_> = found
            .iter()
            .map(|(commit, slip)| (commit.as_str(), slip.path.as_str(), slip.fault))
            .collect();
        let mut rows = Vec::new();
        for (commit, slip) in found {
            let before = self.parents(commit)?;
            if (before.iter()).any(|p| at.contains(&(p, &slip.path, slip.fault))) {
                continue;
            }
            let made = self.made(commit)?;
            // An entry that went is known by its key, not by one of its files.
            let name = match (slip.fault, slip.path.split_once('/')) {
                (Fault::Removed, Some(("notes", id))) => thing(&format!("notes/{id}.md")),
                (Fault::Removed, Some(("skills", id))) => thing(&format!("skills.d/{id}.toml")),
                (Fault::Removed, _) => thing(&format!("{}.toml", slip.path)),
                _ => thing(&slip.path),
            };
            rows.push(Row {
                words: format!(
                    "{}{}（{}）",
                    name.as_deref().unwrap_or("一个名字不便显示的文件"),
                    slip.why,
                    self.when(&made)?
                ),
                path: name.map(|_| slip.path.clone()),
                kind: json!(slip.fault).as_str().unwrap_or_default().to_owned(),
                why: slip.why.clone(),
                made,
                of: passed_one(commit, slip),
            });
        }
        Ok(rows)
    }

    /// What this machine may pass over in the history of `tip`.
    fn passed_over(&self, tip: &str) -> Result<BTreeSet<Passed>> {
        let record = self.remote_record()?.and_then(|state| state.skipped);
        Ok(match record {
            Some(skipped)
                if full_oid(&skipped.tip)
                    && self.resolve(&skipped.tip).ok().as_ref() == Some(&skipped.tip)
                    && self.ancestor(&skipped.tip, tip)? =>
            {
                skipped.slips
            }
            _ => BTreeSet::new(),
        })
    }

    /// Check what came from the remote. What it had wrong and the person at this machine was not
    /// asked about yet comes back; where `tip` still has it, and where something is never passed
    /// over, it is an error.
    fn received_history(
        &self,
        lock: &TxLock,
        id: &str,
        base: Option<&str>,
        tip: &str,
    ) -> Result<Slips> {
        let mut host = self.scan_host(lock, id);
        host.received = true;
        let checked = match self.library_id(tip) {
            Ok(own) if own == id => self.slips(&host, base, tip),
            Ok(_) => Err(Code::RepoMismatch
                .err("library ID changed")
                .details(json!({ "commit": tip }))),
            Err(e) => Err(e.details(json!({ "findings": [scan::Finding {
                path: "continuo.toml".into(),
                rule: scan::FORMAT.into(),
                commit: Some(tip.into()),
            }]}))),
        };
        let found = checked.or_else(|e| Err(self.refused(&host, base, tip, e)?))?;
        let still = self.still_wrong(tip, &found)?;
        if !still.is_empty() {
            // The one that is there now, where the same thing went wrong more than once.
            let mut last = BTreeMap::new();
            for row in self.rows(&found)? {
                let of = &row.of;
                if (still.iter()).any(|(_, s)| s.path == of.path && s.fault == of.fault) {
                    last.insert((of.path.clone(), of.fault), row);
                }
            }
            return Err(self.still_wrong_error(last.into_values().collect()));
        }
        let passed = self.passed_over(tip)?;
        let new: Found = found
            .into_iter()
            .filter(|(commit, slip)| !passed.contains(&passed_one(commit, slip)))
            .collect();
        Ok(Slips {
            rows: self.rows(&new)?,
            all: new
                .iter()
                .map(|(commit, slip)| passed_one(commit, slip))
                .collect(),
        })
    }

    fn still_wrong_error(&self, rows: Vec<Row>) -> crate::Error {
        let first = rows.first().map_or("", |row| &row.words);
        let what = match rows.len() {
            0 | 1 => first.to_owned(),
            n => format!("{first}，另外还有 {} 处", n - 1),
        };
        let fix = match rows.iter().all(|row| row.of.fault == Fault::Removed) {
            true => "请到仓库网页上把那一次删除退回去；真要删，再到 Continuo 里删",
            false => "请到仓库网页上把它改对，或者退回那一次改动",
        };
        Code::ScanRejected
            .err(format!(
                "私有仓库里最新的一版有错：{what}。{fix}，然后再同步。改好以前不收取也不推送，这台电脑上的内容不变"
            ))
            .details(json!({ "reason": "history_slip", "now": true, "slips": rows }))
    }

    /// The error for `slips` nobody agreed to pass over yet.
    fn unasked(slips: &Slips) -> crate::Error {
        Code::ScanRejected
            .err(format!(
                "私有仓库的历史里有 {} 处写坏过，最新的一版已经是对的。在这台电脑上确认跳过它们以后，就能接着同步",
                slips.rows.len()
            ))
            .details(json!({
                "reason": "history_slip", "now": false, "slips": slips.rows,
                "next": "sync.repair", "action": SKIP,
            }))
    }

    /// `e` stopped the check of `base..tip`. Path names and Git diagnostics from an untrusted
    /// tree can themselves contain credentials: only what this code words itself goes on.
    fn refused(
        &self,
        host: &scan::Host,
        base: Option<&str>,
        tip: &str,
        e: crate::Error,
    ) -> Result<crate::Error> {
        let reason = e.details.as_ref().map(|d| d["reason"].clone());
        if Code::ScanRejected.is(&e) && reason.as_ref().is_some_and(|r| r == "non_nfc") {
            return Ok(e);
        }
        let findings = findings_of(&e);
        if findings.is_empty() {
            return Ok(match Code::RepoMismatch.is(&e) {
                true => Code::RepoMismatch.err("library ID changed in history"),
                false => Code::ScanRejected.err("isolated history failed the publication checks"),
            });
        }
        let unsealed = reason.is_some_and(|r| r == scan::UNSEALED);
        let line = e.details.as_ref().map(|d| d["line"].clone());
        let mut rows = Vec::new();
        let mut first = String::new();
        for found in findings.iter().take(SHOWN) {
            let Some(commit) = &found.commit else {
                continue;
            };
            let rule = if unsealed {
                scan::UNSEALED
            } else {
                &found.rule
            };
            let made = self.made(commit)?;
            let name = thing(&found.path);
            if rows.is_empty() {
                first = format!(
                    "{}{}（{}）",
                    match (&name, found.path.as_str()) {
                        (Some(name), _) => name.as_str(),
                        (None, "continuo.toml") => "知识库的设置文件 continuo.toml ",
                        (None, "(commit message)") => "一次提交的说明文字",
                        _ => "一个文件",
                    },
                    refused_for(rule, &found.path),
                    self.when(&made)?
                );
            }
            let path = (name.is_some() || found.path == "continuo.toml").then_some(&found.path);
            rows.push(json!({
                "path": path, "rule": rule,
                "commit": made.commit, "at": made.at, "outside": made.outside,
            }));
        }
        let bad = findings.iter().filter_map(|f| f.commit.clone()).collect();
        let back = self.way_back(host, base, tip, bad)?;
        let key = match findings.iter().any(|f| f.rule == "secret_value") {
            true => "先到发放那个密钥的网站把它作废、换一个新的：看过仓库的人都可能已经拿到它。",
            _ if unsealed || findings.iter().any(|f| f.path.starts_with("mcp/")) => {
                "里面写过密钥的话，先去把那些密钥作废：看过仓库的人都可能已经拿到它们。"
            }
            false => "",
        };
        let way = match &back {
            Some(commit) => format!(
                "要接着用，请自己在 Git 里把仓库的 main 退回到 {}的那次提交（提交号在详细里），再把后来的改动重做一遍",
                self.day(commit)?
            ),
            None => "从仓库的第一次提交起就有这样的问题，没有可以退回去的地方，这一版没有办法接着用这个仓库".into(),
        };
        let more = match findings.len() {
            0 | 1 => String::new(),
            n => format!("，另外还有 {} 处", n - 1),
        };
        let code = match e.code.as_str() {
            "repo_mismatch" => Code::RepoMismatch,
            "invalid_format_v1" => Code::InvalidFormat,
            _ => Code::ScanRejected,
        };
        let mut details = json!({
            "reason": if unsealed { scan::UNSEALED } else { "history_refused" },
            "refused": rows,
            "back": back.map(|commit| self.made(&commit)).transpose()?,
        });
        if let Some(line) = line.filter(|_| unsealed) {
            details["line"] = line;
        }
        Ok(code
            .err(format!(
                "私有仓库的历史里，{first}{more}。这一类不能跳过，在最新的一版里改好也不行，Continuo 也不会改写仓库的历史。{key}{way}"
            ))
            .details(details))
    }

    /// The newest version of the remote before anything in `bad` that this machine would take.
    /// `None`: there is none.
    fn way_back(
        &self,
        host: &scan::Host,
        base: Option<&str>,
        tip: &str,
        mut bad: BTreeSet<String>,
    ) -> Result<Option<String>> {
        let range = base.map_or_else(|| tip.to_owned(), |base| format!("{base}..{tip}"));
        let chain = trim(self.run(&["rev-list", "--first-parent", &range, "--"], None)?)?;
        for commit in chain.lines() {
            let mut holds = false;
            for bad in &bad {
                holds = holds || self.ancestor(bad, commit)?;
            }
            if holds {
                continue;
            }
            match self.slips(host, base, commit) {
                Ok(found) if self.still_wrong(commit, &found)?.is_empty() => {
                    return Ok(Some(commit.to_owned()))
                }
                Ok(_) => {}
                Err(e) => bad.extend(findings_of(&e).into_iter().filter_map(|f| f.commit)),
            }
        }
        Ok(base.map(str::to_owned))
    }

    /// What there is to pass over in what the remote has now, for the person at this machine.
    pub(crate) fn skip_plan(&self, lock: &TxLock, id: &str) -> Result<SkipPlan> {
        self.check_lock(lock)?;
        let url =
            (self.remote_url()?).ok_or_else(|| Code::NotFound.err("configure a remote first"))?;
        let tip = self.remote_tip(lock)?.ok_or_else(missing_main)?;
        let (destination, trusted) = self.recorded(&url)?;
        if destination.repo_id != id {
            return Err(Code::RepoMismatch.err("remote approval belongs to another library"));
        }
        if let Some(trusted) = &trusted {
            if !self.ancestor(trusted, &tip)? {
                return Err(
                    Code::PushRejected.err("remote main is not a descendant of the trusted commit")
                );
            }
        }
        let mut slips = self.received_history(lock, id, trusted.as_deref(), &tip)?;
        if slips.rows.is_empty() {
            // A check of the whole history stops at what is below the baseline as well, where this
            // machine lost what it had been told.
            slips = self.received_history(lock, id, None, &tip)?;
        }
        if slips.rows.is_empty() {
            return Err(Code::NotFound.err("私有仓库的历史里没有需要跳过的错误，直接同步就行"));
        }
        let binding = ConfirmationBinding::new(
            "sync.repair",
            vec![id.into(), SKIP.into()],
            digest_json(&(&trusted, &self.passed_over(&tip)?))?,
            &tip,
            digest_json(&(&destination, &slips))?,
        );
        Ok(SkipPlan {
            binding,
            slips,
            tip,
        })
    }

    /// Remember for this machine that `proof` agreed to [`skip_plan`](Self::skip_plan), if the
    /// remote still says the same. Receiving is the next round's.
    pub(crate) fn skip_history(
        &self,
        lock: &TxLock,
        id: &str,
        proof: &Confirmation,
    ) -> Result<SkipPlan> {
        let plan = self.skip_plan(lock, id)?;
        require_confirmation(&plan.binding, proof)?;
        self.pass_over(lock, &plan.slips, &plan.tip)?;
        Ok(plan)
    }

    fn pass_over(&self, lock: &TxLock, slips: &Slips, tip: &str) -> Result<()> {
        let mut all = self.passed_over(tip)?;
        all.extend(slips.all.iter().cloned());
        let mut state = self.remote_record()?.ok_or_else(unapproved)?;
        state.skipped = Some(Skipped {
            tip: tip.into(),
            slips: all,
        });
        self.save_remote(lock, &state)
    }
}

fn passed_one(commit: &str, slip: &Slip) -> Passed {
    Passed {
        commit: commit.to_owned(),
        path: slip.path.clone(),
        fault: slip.fault,
    }
}

fn findings_of(e: &crate::Error) -> Vec<scan::Finding> {
    let Some(details) = &e.details else {
        return Vec::new();
    };
    match details["commit"].as_str() {
        Some(commit) if Code::RepoMismatch.is(e) => vec![scan::Finding {
            path: "continuo.toml".into(),
            rule: e.code.clone(),
            commit: Some(commit.into()),
        }],
        _ => serde_json::from_value(details["findings"].clone()).unwrap_or_default(),
    }
}
