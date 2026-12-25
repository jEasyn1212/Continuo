//! Why nothing is written for an agent whose version is not known, not supported or was not
//! said this time, and what the person can do about it. A round, `local.status`, `local.plan`,
//! `local.apply`, `sync.decide` and the takeover preview all say it with these words.
use super::{probes::REPLACED, AdapterHost, AdapterStatus, Program};
use crate::{
    v2::{
        contract::{Adapter, Code, Instance},
        effects::Reason,
    },
    Error,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{collections::BTreeSet, path::Path};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stopped {
    pub agent: String,
    /// `no_answer`, `version_unknown` or `version_unsupported`, like the reason of an entry
    /// that waits for it; `asking` only where a page looks.
    #[serde(flatten)]
    pub reason: Reason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What is wrong, without a full stop.
    pub what: String,
    /// What to do, in whole sentences.
    pub next: String,
}

/// An agent that is written for although its version is newer than every one it was tried with.
/// Nothing waits for that and nobody has to do anything; only the page of the landing says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Newer {
    pub agent: String,
    pub version: String,
    /// In whole sentences.
    pub what: String,
}

impl AdapterHost {
    /// For an operation that cannot go on without that agent.
    pub fn refusal(&self, stopped: &Stopped) -> Error {
        if stopped.reason == Reason::NoAnswer {
            return self.explain(self.probes.no_answer());
        }
        let mut details = json!(stopped);
        details["next"] = json!(format!("{}{AGAIN}", stopped.next));
        Code::Blocked
            .err(format!("{}，没有做任何改动", stopped.what))
            .details(details)
    }

    /// `probe_failed` with the agents that did not answer by name, and what to do about it.
    /// Every other error stays as it is.
    pub fn explain(&self, error: Error) -> Error {
        let silent = self.probes.silence();
        if !Code::ProbeFailed.is(&error) || silent.is_empty() {
            return error;
        }
        let what: Vec<String> = silent.keys().map(|a| self.unheard(a)).collect();
        let next: BTreeSet<String> = silent.keys().map(|a| self.ask_again(a)).collect();
        let next: String = next.into_iter().collect();
        let mut details = match error.details {
            Some(Value::Object(details)) => details,
            _ => Map::new(),
        };
        details.insert("reason".into(), json!("no_answer"));
        details.insert("next".into(), json!(next));
        Code::ProbeFailed
            .err(format!("{}，没有做任何改动", what.join("，")))
            .details(Value::Object(details))
    }

    /// What people call `agent`.
    pub(in crate::v2) fn name(&self, agent: &str) -> String {
        match self.resolve(agent) {
            AdapterStatus::Available(adapter) => Adapter::info(&adapter).name.clone(),
            AdapterStatus::Missing { .. } => agent.to_owned(),
        }
    }

    /// `instance` has the version its agent says now; `None` when it may be written.
    pub fn stopped(&self, instance: &Instance) -> Option<Stopped> {
        let AdapterStatus::Available(adapter) = self.resolve(&instance.agent) else {
            return None;
        };
        let name = &Adapter::info(&adapter).name;
        let version = &instance.version;
        let (reason, what, next) = if self.asking(instance) {
            (
                Reason::Asking,
                format!("正在问 {name} 的版本"),
                "问到以后这里会自己更新。".into(),
            )
        } else if self.silent(instance) {
            (
                Reason::NoAnswer,
                self.unheard(&instance.agent),
                self.ask_again(&instance.agent),
            )
        } else if !adapter.is_version_read_only(version.as_deref()) {
            return None;
        } else if let Some(version) = version {
            let supported = adapter.supported_versions().unwrap_or("别的版本");
            (
                Reason::VersionUnsupported,
                format!("这台电脑上的 {name} 是 {version}，Continuo 支持的是 {supported}"),
                format!("把 {name} 或 Continuo 更新到对得上的版本。"),
            )
        } else {
            let what = format!("认不出 {name} 的版本");
            (Reason::VersionUnknown, what, self.find_it(instance, name))
        };
        Some(Stopped {
            agent: instance.agent.clone(),
            reason,
            version: version.clone(),
            what,
            next,
        })
    }

    /// `instance` has the version its agent says now; `None` when it was tried, and when nothing
    /// is written for it ([`Self::stopped`]).
    pub fn newer(&self, instance: &Instance) -> Option<Newer> {
        let AdapterStatus::Available(adapter) = self.resolve(&instance.agent) else {
            return None;
        };
        let version = instance.version.as_ref()?;
        let name = &Adapter::info(&adapter).name;
        // Reading a file back only shows that it was written, not that this version looks there.
        adapter.is_newer_than_tried(version).then(|| Newer {
            agent: instance.agent.clone(),
            version: version.clone(),
            what: format!("{name} {version}：这个版本比我们试过的新，写入照常。要是 {name} 没有读到这里的内容，可能是它换了位置，请先更新 Continuo；写错了可以在这里退回。"),
        })
    }

    fn find_it(&self, instance: &Instance, name: &str) -> String {
        let agent = &instance.agent;
        match self.program(agent) {
            Some(Program::Refused { path, why }) => {
                format!("{} 不能运行：{why}。先改好它。", path.display())
            }
            Some(Program::Found { path }) => format!(
                "{} 答的不是版本号。更新或重装 {name}。",
                path.display()
            ),
            _ if self.packaged(agent) => {
                format!("主目录里装的那一份读不出版本。更新或重装 {name}。")
            }
            _ => format!(
                "这台电脑上有它的配置，但找不到它的程序：只找 ~/.local/bin、/opt/homebrew/bin 和 /usr/local/bin。装在别处的，在 ~/.local/bin 里放一个指向它的链接；用 volta 或 asdf 装的，{}。已经卸载的，把 {} 移走，就会跳过它。",
                real(agent),
                self.shown(&instance.home)
            ),
        }
    }

    fn replaced(&self, agent: &str) -> bool {
        self.probes.silence().get(agent) == Some(&REPLACED)
    }

    fn unheard(&self, agent: &str) -> String {
        let name = self.name(agent);
        match self.replaced(agent) {
            true => format!("问过 {name} 的版本以后，它的程序又换了"),
            false => format!("这次没有问到 {name} 的版本"),
        }
    }

    fn ask_again(&self, agent: &str) -> String {
        if self.replaced(agent) {
            return "它可能正在更新，等更新完再试一次。".into();
        }
        let Some(Program::Found { path }) = self.program(agent) else {
            return "电脑忙的时候会这样，再试一次就好。".into();
        };
        let path_ = path.display();
        match forwards(&path) {
            true => format!(
                "{path_} 是 volta、asdf 这类工具的转发程序，在这里问不出版本。把它换成指向真正程序的链接：{}。",
                real(agent)
            ),
            false => format!(
                "电脑忙的时候会这样，再试一次就好。一直这样的话，在终端里运行 {path_} --version，看它答不答得出来；用 volta 或 asdf 装的，{}。",
                real(agent)
            ),
        }
    }
}

const AGAIN: &str = "改好以后再试一次。";

/// How to link to a program one of the version managers installed.
fn real(agent: &str) -> String {
    let name = super::version_probe::installs(agent).map_or(agent, |(name, _)| name);
    format!(
        "要链到真正的程序，不要链到它们的转发程序（真正的在哪，运行 volta which {name} 或 asdf which {name} 就能看到）"
    )
}

/// Whether `program` leads to one of the small programs with which volta, asdf and mise start
/// the version that is wanted where they are run. Asked with nothing of the person's
/// environment, they find none.
pub(super) fn forwards(program: &Path) -> bool {
    let Ok(real) = program.canonicalize() else {
        return false;
    };
    let named = |part: Option<&std::ffi::OsStr>, names: &[&str]| {
        part.is_some_and(|part| names.iter().any(|name| part == *name))
    };
    named(real.file_name(), &["volta-shim", "mise"])
        || named(real.parent().and_then(Path::file_name), &["shims"])
}
