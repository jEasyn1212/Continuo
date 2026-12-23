//! One answer per agent and operation. Preview, confirmation and commit of an operation all
//! rest on what an agent said when it was first asked: a launcher that is slow once can neither
//! make a confirmed plan look changed nor drop an agent from it. Whether the version is still
//! the same is asked again before anything is written ([`Probes::settle`]).
use super::version_probe::{self, Answer};
use crate::{
    v2::{
        contract::{error::Code, PathGuard},
        programs::Programs,
    },
    Error, Result,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// How long an agent may take to say its version when somebody only looks.
const LOOKING: Duration = Duration::from_secs(2);
/// And when something is about to be written: a busy machine is no reason to stop.
const WRITING: Duration = Duration::from_secs(8);

type Heard = BTreeMap<String, Answer>;

/// How agents are asked for their versions. The default asks every time and remembers nothing.
#[derive(Debug, Clone)]
pub struct Probes {
    patience: Duration,
    /// Other directories in the place of the shared ones ([`Programs`]).
    shared: Option<Vec<PathBuf>>,
    heard: Option<Arc<Mutex<Heard>>>,
}

impl Default for Probes {
    fn default() -> Self {
        Self {
            patience: LOOKING,
            shared: None,
            heard: None,
        }
    }
}

impl Probes {
    /// For one operation: every agent is asked at most once.
    pub fn for_operation(writes: bool) -> Self {
        Self {
            patience: if writes { WRITING } else { LOOKING },
            heard: Some(Arc::default()),
            ..Self::default()
        }
    }

    /// The same for one operation of the machine this one is about.
    pub fn next_operation(&self, writes: bool) -> Self {
        Self {
            shared: self.shared.clone(),
            ..Self::for_operation(writes)
        }
    }

    /// Test seam: look for programs in `shared` instead of the directories every account
    /// shares. No environment variable, setting or request parameter does this.
    #[doc(hidden)]
    pub fn looking_in(mut self, shared: impl IntoIterator<Item = PathBuf>) -> Self {
        self.shared = Some(shared.into_iter().collect());
        self
    }

    pub(super) fn programs(&self, home: &Path) -> Programs {
        match &self.shared {
            Some(shared) => Programs::with_shared(home, shared.clone()),
            None => Programs::of(home),
        }
    }

    fn heard(&self) -> Option<MutexGuard<'_, Heard>> {
        let heard = self.heard.as_ref()?;
        Some(heard.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn run(&self, agent: &str, guard: &PathGuard) -> Option<Answer> {
        let programs = self.programs(guard.home());
        match agent {
            "claude-code" => Some(version_probe::claude(guard, &programs, self.patience)),
            "hermes" => Some(version_probe::hermes(guard, &programs, self.patience)),
            "codex" => Some(version_probe::codex(guard, &programs, self.patience)),
            _ => None,
        }
    }

    /// `None` for an agent whose version is not asked for.
    pub fn ask(&self, agent: &str, guard: &PathGuard) -> Option<Answer> {
        if let Some(known) = self.heard().and_then(|heard| heard.get(agent).cloned()) {
            return Some(known);
        }
        let answer = self.run(agent, guard)?;
        if let Some(mut heard) = self.heard() {
            heard.insert(agent.to_owned(), answer.clone());
        }
        Some(answer)
    }

    /// Whether `agent` was asked in this operation and did not answer.
    pub fn silent(&self, agent: &str) -> bool {
        self.silence().contains_key(agent)
    }

    /// Every agent that did not answer in this operation, and why.
    pub fn silence(&self) -> BTreeMap<String, &'static str> {
        let heard = self.heard();
        let all = heard.iter().flat_map(|heard| heard.iter());
        all.filter_map(|(agent, answer)| match answer {
            Answer::Silent(why) => Some((agent.clone(), *why)),
            _ => None,
        })
        .collect()
    }

    /// Before anything is written: ask every agent that said a version once more. A version that
    /// is another one now refuses with `changed`. One that does not answer this time refuses a
    /// plan somebody `confirmed`, because nobody can say whether it still holds; without a
    /// confirmation the agent is silent from here on, its targets wait and the result is true.
    pub fn settle(&self, guard: &PathGuard, confirmed: bool, changed: Code) -> Result<bool> {
        let before = self.heard().map(|heard| heard.clone()).unwrap_or_default();
        let mut different = Vec::new();
        let mut silent = BTreeMap::new();
        for (agent, answer) in before {
            let Answer::Version(version) = answer else {
                continue;
            };
            let now = match self.run(&agent, guard) {
                None => continue,
                Some(Answer::Version(now)) if now == version => continue,
                Some(now) => now,
            };
            match &now {
                Answer::Version(now) => {
                    different.push(json!({"agent": agent, "before": version, "now": now}))
                }
                Answer::Unknown => {
                    different.push(json!({"agent": agent, "before": version, "now": null}))
                }
                Answer::Silent(why) => {
                    silent.insert(agent.clone(), *why);
                }
            }
            if let Some(mut heard) = self.heard() {
                heard.insert(agent, now);
            }
        }
        if !different.is_empty() {
            return Err(changed
                .err("an agent has another version than the plan was made for; preview again")
                .details(json!({ "versions": different })));
        }
        if confirmed && !silent.is_empty() {
            return Err(self.no_answer());
        }
        Ok(!silent.is_empty())
    }

    /// A plan that looks different from the one shown proves nothing while an agent did not
    /// answer: `plan_changed` and `confirmation_stale` become `probe_failed` then.
    pub fn or_silent(&self, error: Error) -> Error {
        let different = Code::PlanChanged.is(&error) || Code::ConfirmationStale.is(&error);
        match different && !self.silence().is_empty() {
            true => self.no_answer(),
            false => error,
        }
    }

    pub fn no_answer(&self) -> Error {
        Code::ProbeFailed
            .err("an agent did not say its version, so nothing was written; try again")
            .details(json!({ "agents": self.silence() }))
    }
}
