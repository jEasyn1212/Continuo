//! While the App is open it syncs by itself: when it opens, every five minutes, and about 30
//! seconds after something was saved, less and less often while the remote fails
//! (docs/sync.md; the times are core's `Cadence`). Each round is an ordinary `sync.run` as a
//! background caller: it has nobody to ask, never waits for another operation, and leaves
//! everything that needs a decision for the person. One thread runs them one after the other,
//! so they cannot pile up. Quitting does not wait for one: the first round after opening the
//! App again catches up.
use continuo_core::{
    v2::{
        contract::{operation, Caller, Code, Policy},
        service::{envelope, Service, ServiceEnv},
        sync::cadence::{Cadence, Due},
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant, SystemTime},
};

pub struct Checks {
    opened: Instant,
    plan: Mutex<Cadence>,
    sooner: Condvar,
    last: Mutex<Value>,
}

pub enum Look {
    /// There is no library or no remote, nobody has read yet what is applied without asking,
    /// or what was saved left nothing to push.
    NotNow,
    /// Another operation was at work.
    GaveWay,
    Ended(Result<Value>),
}

pub fn look(env: &ServiceEnv, due: Due) -> Look {
    let service = Service::new(env.clone());
    let call = |method| service.call(&Caller::background(Policy::FULL), method, json!({}));
    let ready = |s: Value| {
        s["remote_configured"] == true
            && s["disclosure"].is_null()
            && (due == Due::Fetch || s["unpushed"] != 0)
    };
    if !call("sync.status").is_ok_and(ready) {
        return Look::NotNow;
    }
    match call("sync.run") {
        Err(e) if Code::Busy.is(&e) || Code::Syncing.is(&e) => Look::GaveWay,
        done => Look::Ended(done),
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Checks {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            opened: Instant::now(),
            plan: Mutex::new(Cadence::start(0)),
            sooner: Condvar::new(),
            last: Mutex::new(Value::Null),
        })
    }

    /// Until the App quits; `told` hears of every round that took place.
    pub fn start(self: Arc<Self>, env: ServiceEnv, told: impl Fn() + Send + 'static) {
        thread::spawn(move || loop {
            let look = look(&env, self.wait());
            let ended = matches!(look, Look::Ended(_));
            self.ended(look);
            if ended {
                told();
            }
        });
    }

    fn now(&self) -> u64 {
        self.opened.elapsed().as_secs()
    }

    fn wait(&self) -> Due {
        let mut plan = held(&self.plan);
        loop {
            if let Some(due) = plan.begin(self.now()) {
                return due;
            }
            let wait = Duration::from_secs(plan.wait(self.now()));
            let woken = self.sooner.wait_timeout(plan, wait);
            plan = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn ended(&self, look: Look) {
        let now = self.now();
        // Conflicts are for the person to settle; the remote answered.
        let answered = |e: &continuo_core::Error| {
            (e.details.as_ref()).is_some_and(|details| !details["source"].is_null())
        };
        let mut plan = held(&self.plan);
        match &look {
            Look::NotNow => plan.skipped(now),
            Look::GaveWay => plan.gave_way(now),
            Look::Ended(Err(e)) if !answered(e) => plan.failed(now),
            Look::Ended(_) => plan.fetched(now),
        }
        drop(plan);
        if let Look::Ended(result) = look {
            self.note(envelope(result));
        }
    }

    fn note(&self, mut answer: Value) {
        let at = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |t| t.as_secs());
        *held(&self.last) = json!({"at": at, "error": answer["error"].take()});
    }

    /// What the person did in the App can move the next round. `read`: it was the first-use
    /// text that they acknowledged.
    pub fn after(&self, method: &str, read: bool, answer: &Value) {
        if answer["ok"] != true || !operation(method).is_some_and(|o| o.access.write) {
            return;
        }
        let now = self.now();
        let mut plan = held(&self.plan);
        match method {
            "sync.run" => plan.fetched(now),
            "sync.acknowledge" if read => plan.explicit(),
            // Whether it left a commit to push is asked when the round is due.
            _ => plan.saved(now),
        }
        drop(plan);
        if method == "sync.run" {
            self.note(answer.clone());
        }
        self.sooner.notify_all();
    }

    #[cfg(test)]
    pub fn waits(&self) -> u64 {
        held(&self.plan).wait(self.now())
    }

    /// How the last round ended: `{at, error}`, `null` before the first one.
    pub fn last(&self) -> Value {
        held(&self.last).clone()
    }
}

#[cfg(test)]
mod tests {
    //! When rounds are due is tested with core's `Cadence` and its own clock.
    use super::*;
    use continuo_core::Error;

    fn failed(code: &str) -> Look {
        Look::Ended(Err(Error::new(code, "no")))
    }

    #[test]
    fn how_a_round_ended_and_what_the_person_did_moves_the_next_one() {
        let checks = Checks::new();
        let about = |seconds: u64| (seconds - 5..=seconds).contains(&checks.waits());
        assert_eq!(checks.waits(), 0, "one round when the App opens");
        assert!(checks.last().is_null());
        checks.wait();
        checks.ended(Look::Ended(Ok(json!({}))));
        assert!(about(300));
        assert!(checks.last()["error"].is_null() && checks.last()["at"].is_u64());

        // A save, but neither a read nor something that was refused.
        let (yes, no) = (json!({"ok": true, "data": {}}), json!({"ok": false}));
        checks.after("library.read", false, &yes);
        checks.after("library.write", false, &no);
        assert!(about(300));
        checks.after("library.write", false, &yes);
        assert!(about(30));

        checks.ended(failed("git_failed"));
        checks.ended(failed("git_failed"));
        checks.after("library.write", false, &yes);
        assert!(about(600));
        // Nothing was learned about the remote.
        checks.ended(Look::NotNow);
        checks.ended(Look::GaveWay);
        checks.after("sync.run", false, &no);
        assert!(about(600));
        assert_eq!(checks.last()["error"]["code"], "git_failed");
        // The person's own sync says the remote answers again.
        checks.after("sync.run", false, &yes);
        assert!(about(300));
        assert!(checks.last()["error"].is_null());

        // A conflict waits for the person, and the remote is still looked at as usual.
        for _ in 0..3 {
            let stop = Error::new("blocked", "review").details(json!({"source": {}}));
            checks.ended(Look::Ended(Err(stop)));
            assert!(about(300));
        }

        // Read while a round was under way that still found it unread.
        checks.after("sync.acknowledge", true, &yes);
        checks.ended(Look::NotNow);
        assert_eq!(checks.waits(), 0);
        assert_eq!(checks.wait(), Due::Fetch);
    }
}
