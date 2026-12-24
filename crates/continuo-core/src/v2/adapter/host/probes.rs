//! One answer per agent and operation. Preview, confirmation and commit of an operation all
//! rest on what an agent said when it was first asked: a launcher that is slow once can neither
//! make a confirmed plan look changed nor drop an agent from it.
//!
//! An operation that holds the transaction lock never waits for a program there. What it needs
//! and does not know yet is noted ([`UNASKED`]), asked for once the lock is free, all agents at
//! the same time ([`Probes::ask_needed`]), and the operation looks again. Before anything is
//! written every version is asked once more ([`Probes::settle`]), and under the lock only
//! whether the programs that answered are still the ones that are there ([`Probes::replaced`]).
pub(crate) use super::asks::Want;
use super::{
    asks::{self, ASKING},
    version_probe::{self, Answer, Basis, Source},
};
use crate::{
    v2::{
        contract::{cancel, error::Code, PathGuard},
        programs::Programs,
    },
    Error, Result,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// How long an agent may take to say its version, whoever asks. Hermes from its source needs
/// about three seconds on a busy machine.
pub(super) const PATIENCE: Duration = Duration::from_secs(10);

/// Needed under the lock and not known there: asked for as soon as the lock is free.
const UNASKED: &str = "unasked";
/// Its program was replaced after it answered, twice in a row.
pub(super) const REPLACED: &str = "replaced";

/// What an agent said, and what the program was that said it (`None` when no program was asked).
#[derive(Debug, Clone)]
struct Told {
    answer: Answer,
    by: Option<Basis>,
}

type Heard = BTreeMap<String, Told>;

/// How agents are asked for their versions. The default asks every time and remembers nothing.
#[derive(Debug, Clone)]
pub struct Probes {
    want: Want,
    patience: Duration,
    /// Whether the operation holds the lock while it looks, and so never waits there.
    ahead: bool,
    /// Other directories in the place of the shared ones ([`Programs`]).
    shared: Option<Vec<PathBuf>>,
    heard: Option<Arc<Mutex<Heard>>>,
}

impl Default for Probes {
    fn default() -> Self {
        Self {
            want: Want::Fresh,
            patience: PATIENCE,
            ahead: false,
            shared: None,
            heard: None,
        }
    }
}

impl Probes {
    /// For one operation that may write: every agent is asked, and at most once.
    pub fn for_operation() -> Self {
        Self::default().next_operation(Want::Fresh, false)
    }

    /// The same for one operation of the machine this one is about; `ahead` for one that takes
    /// the lock and asks before it.
    pub(crate) fn next_operation(&self, want: Want, ahead: bool) -> Self {
        Self {
            want,
            patience: self.patience,
            ahead,
            shared: self.shared.clone(),
            heard: Some(Arc::default()),
        }
    }

    /// Test seam: look for programs in `shared` instead of the directories every account
    /// shares. No environment variable, setting or request parameter does this.
    #[doc(hidden)]
    pub fn looking_in(mut self, shared: impl IntoIterator<Item = PathBuf>) -> Self {
        self.shared = Some(shared.into_iter().collect());
        self
    }

    /// Test seam: another limit than [`PATIENCE`], for an agent that a test holds still.
    #[doc(hidden)]
    pub fn waiting(mut self, patience: Duration) -> Self {
        self.patience = patience;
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

    fn hear(&self, agent: String, told: Told) {
        if let Some(mut heard) = self.heard() {
            heard.insert(agent, told);
        }
    }

    /// `None` for an agent whose version is not asked for.
    fn source(&self, agent: &str, guard: &PathGuard) -> Option<Source> {
        let programs = self.programs(guard.home());
        Some(match agent {
            "claude-code" => version_probe::claude(guard, &programs),
            "hermes" => version_probe::hermes(guard, &programs),
            "codex" => version_probe::codex(guard, &programs),
            _ => return None,
        })
    }

    /// Get the answer, however long it takes.
    fn put(&self, source: Source) -> Told {
        match source {
            Source::Said(answer) => Told { answer, by: None },
            Source::Ask(question) => {
                // Before it starts: one replaced while it answers is another one afterwards.
                let by = Some(question.look().0);
                let answer = asks::ask(question, self.patience, self.want);
                Told { answer, by }
            }
        }
    }

    /// `None` for an agent whose version is not asked for.
    pub fn ask(&self, agent: &str, guard: &PathGuard) -> Option<Answer> {
        if let Some(known) = self.heard().and_then(|heard| heard.get(agent).cloned()) {
            return Some(known.answer);
        }
        let told = match self.source(agent, guard)? {
            Source::Ask(question) if self.ahead => {
                let by = Some(question.look().0);
                match asks::at_once(&question, self.want) {
                    Some(answer) => Told { answer, by },
                    // A page does not wait for it afterwards either ([`Probes::start_asking`]).
                    None => Told {
                        answer: Answer::Silent(match self.want {
                            Want::Shown => ASKING,
                            _ => UNASKED,
                        }),
                        by: None,
                    },
                }
            }
            source => cancel::uncancellable(|| self.put(source)),
        };
        let answer = told.answer.clone();
        self.hear(agent.to_owned(), told);
        Some(answer)
    }

    /// Whether `agent` was asked in this operation and did not answer.
    pub fn silent(&self, agent: &str) -> bool {
        self.silence().contains_key(agent)
    }

    /// The agents whose version a page has to wait for: it reads again a moment later.
    pub fn asking(&self) -> Vec<String> {
        let silence = self.silence().into_iter();
        let asking = silence.filter(|(_, why)| *why == ASKING);
        asking.map(|(agent, _)| agent).collect()
    }

    /// Once a page has given the lock back: ask those it goes without, for the next time it
    /// reads. Nobody waits here.
    pub(crate) fn start_asking(&self, guard: &PathGuard) {
        for agent in self.asking() {
            if let Some(Source::Ask(question)) = self.source(&agent, guard) {
                asks::ask(question, self.patience, Want::Shown);
            }
        }
    }

    /// Every agent that did not answer in this operation, and why.
    pub fn silence(&self) -> BTreeMap<String, &'static str> {
        let heard = self.heard();
        let all = heard.iter().flat_map(|heard| heard.iter());
        all.filter_map(|(agent, told)| match &told.answer {
            Answer::Silent(why) => Some((agent.clone(), *why)),
            _ => None,
        })
        .collect()
    }

    /// The agents this operation needed and could not wait for ([`UNASKED`]). What was worked
    /// out without their answers does not count; [`Probes::ask_anew`] is next.
    pub(crate) fn needed(&self) -> BTreeSet<String> {
        self.saying(|answer| *answer == Answer::Silent(UNASKED))
    }

    /// Ask all of `agents` now, whatever they said before. Never under the lock.
    pub(crate) fn ask_anew(&self, agents: &BTreeSet<String>, guard: &PathGuard) -> Result<()> {
        for (agent, told) in self.ask_all(agents, guard)? {
            self.hear(agent, told);
        }
        Ok(())
    }

    /// Before the lock is taken to write: ask every agent that said a version once more, and
    /// those of `also` nobody asked yet. A version that is another one now refuses with
    /// `changed`. One that does not answer this time refuses a plan somebody `confirmed`,
    /// because nobody can say whether it still holds; without a confirmation the agent is silent
    /// from here on, its targets wait and the result is true.
    pub(crate) fn settle(
        &self,
        guard: &PathGuard,
        confirmed: bool,
        changed: Code,
        also: &BTreeSet<String>,
    ) -> Result<bool> {
        let before = self.heard().map(|heard| heard.clone()).unwrap_or_default();
        let mut agents = self.saying(|answer| {
            matches!(answer, Answer::Version(_)) || *answer == Answer::Silent(UNASKED)
        });
        agents.extend(also.iter().filter(|a| !before.contains_key(*a)).cloned());
        let mut different = Vec::new();
        let mut silenced = false;
        for (agent, now) in self.ask_all(&agents, guard)? {
            if let Some(Answer::Version(version)) = before.get(&agent).map(|told| &told.answer) {
                let is = match &now.answer {
                    Answer::Version(now) => Some(now),
                    _ => None,
                };
                if matches!(now.answer, Answer::Silent(_)) {
                    silenced = true;
                } else if is != Some(version) {
                    different.push(json!({"agent": agent, "before": version, "now": is}));
                }
            }
            self.hear(agent, now);
        }
        if !different.is_empty() {
            return Err(changed
                .err("an agent has another version than the plan was made for; preview again")
                .details(json!({ "versions": different })));
        }
        if confirmed && silenced {
            return Err(self.no_answer());
        }
        Ok(silenced)
    }

    /// Under the lock: the agents whose version cannot be relied on any more, because the
    /// program or the installation that said it is not the one that is there now. Looks at files
    /// only and starts nothing.
    pub(crate) fn replaced(&self, guard: &PathGuard) -> BTreeSet<String> {
        let heard = self.heard().map(|heard| heard.clone()).unwrap_or_default();
        let said = heard
            .into_iter()
            .filter(|(_, told)| matches!(told.answer, Answer::Version(_)));
        let other = said.filter(|(agent, told)| match self.source(agent, guard) {
            None => false,
            Some(Source::Said(now)) => told.by.is_some() || now != told.answer,
            Some(Source::Ask(question)) => told.by != Some(question.look().0),
        });
        other.map(|(agent, _)| agent).collect()
    }

    /// Replaced again right after it was asked again: nothing is written for `agents` this time.
    pub(crate) fn give_up(&self, agents: BTreeSet<String>) {
        for agent in agents {
            let answer = Answer::Silent(REPLACED);
            self.hear(agent, Told { answer, by: None });
        }
    }

    /// As if `agent` had not been asked in this operation.
    #[cfg(test)]
    pub(crate) fn forget(&self, agent: &str) {
        self.heard().unwrap().remove(agent);
    }

    /// The agents that said something of this kind.
    fn saying(&self, kind: impl Fn(&Answer) -> bool) -> BTreeSet<String> {
        let heard = self.heard();
        let all = heard.iter().flat_map(|heard| heard.iter());
        all.filter(|(_, told)| kind(&told.answer))
            .map(|(agent, _)| agent.clone())
            .collect()
    }

    /// Every one of `agents` at the same time, until the call is cancelled.
    fn ask_all(&self, agents: &BTreeSet<String>, guard: &PathGuard) -> Result<Vec<(String, Told)>> {
        let token = cancel::current();
        let told = std::thread::scope(|scope| {
            let ask = |agent: &String| {
                let (agent, token) = (agent.clone(), token.clone());
                scope.spawn(move || {
                    let source = self.source(&agent, guard)?;
                    Some((agent, cancel::within(token, || self.put(source))))
                })
            };
            let asked: Vec<_> = agents.iter().map(ask).collect();
            let answers = asked.into_iter().map(|one| match one.join() {
                Ok(told) => told,
                Err(panic) => std::panic::resume_unwind(panic),
            });
            answers.flatten().collect()
        });
        if let Some(token) = token {
            token.check()?;
        }
        Ok(told)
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
