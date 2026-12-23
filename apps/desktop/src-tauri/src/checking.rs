//! While the App is open it looks at the remote by itself: when it opens, then every five
//! minutes, later and later while that fails (docs/sync.md; the times are core's `Cadence`).
//! Each look is an ordinary `sync.run` as a background caller: it has nobody to ask, never
//! waits for another operation, and leaves everything that needs a decision for the person.
//! One thread does them one after the other, so they cannot pile up.
use continuo_core::{
    v2::{
        contract::{Caller, Code, Policy},
        service::{envelope, Service, ServiceEnv},
        sync::cadence::Cadence,
    },
    Result,
};
use serde_json::{json, Value};
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant, SystemTime},
};

struct Plan {
    cadence: Cadence,
    /// The person moved the next look while one was under way; that one no longer does.
    moved: bool,
}

pub struct Checks {
    opened: Instant,
    plan: Mutex<Plan>,
    sooner: Condvar,
    last: Mutex<Value>,
}

/// `None` when this was not the moment to look, which is not a failure either: there is no
/// library or no remote, nobody has read yet what is applied without asking, or another
/// operation is at work.
pub fn look(env: &ServiceEnv) -> Option<Result<Value>> {
    let service = Service::new(env.clone());
    let call = |method| service.call(&Caller::background(Policy::FULL), method, json!({}));
    let ready = |s: Value| s["remote_configured"] == true && s["disclosure"].is_null();
    if !call("sync.status").is_ok_and(ready) {
        return None;
    }
    match call("sync.run") {
        Err(e) if Code::Busy.is(&e) || Code::Syncing.is(&e) => None,
        done => Some(done),
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Checks {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            opened: Instant::now(),
            plan: Mutex::new(Plan {
                cadence: Cadence::start(0),
                moved: false,
            }),
            sooner: Condvar::new(),
            last: Mutex::new(Value::Null),
        })
    }

    /// Until the App quits; `told` hears of every look that took place.
    pub fn start(self: Arc<Self>, env: ServiceEnv, told: impl Fn() + Send + 'static) {
        thread::spawn(move || loop {
            self.wait();
            let result = look(&env);
            let looked = result.is_some();
            self.ended(result);
            if looked {
                told();
            }
        });
    }

    fn now(&self) -> u64 {
        self.opened.elapsed().as_secs()
    }

    fn wait(&self) {
        let mut plan = held(&self.plan);
        while let Some(seconds @ 1..) = plan.cadence.wait(self.now()) {
            let woken = self.sooner.wait_timeout(plan, Duration::from_secs(seconds));
            plan = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
        plan.moved = false;
    }

    fn ended(&self, result: Option<Result<Value>>) {
        let now = self.now();
        // Conflicts are for the person to settle; the remote answered.
        let answered = |e: &continuo_core::Error| {
            (e.details.as_ref()).is_some_and(|details| !details["source"].is_null())
        };
        let mut plan = held(&self.plan);
        match &result {
            _ if plan.moved => {}
            Some(Err(e)) if !answered(e) => plan.cadence.failed(now),
            _ => plan.cadence.fetched(now),
        }
        drop(plan);
        if let Some(result) = result {
            self.note(envelope(result));
        }
    }

    fn note(&self, mut answer: Value) {
        let at = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |t| t.as_secs());
        *held(&self.last) = json!({"at": at, "error": answer["error"].take()});
    }

    /// What the person did in the App can make the next look later or due now.
    pub fn after(&self, method: &str, answer: &Value) {
        if answer["ok"] != true {
            return;
        }
        let mut plan = held(&self.plan);
        match method {
            "sync.run" => {
                plan.cadence.fetched(self.now());
                self.note(answer.clone());
            }
            "sync.acknowledge" => plan.cadence.explicit(self.now()),
            _ => return,
        }
        plan.moved = true;
        self.sooner.notify_all();
    }

    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        held(&self.plan).cadence.wait(self.now()) > Some(0)
    }

    /// How the last look ended: `{at, error}`, `null` before the first one.
    pub fn last(&self) -> Value {
        held(&self.last).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use continuo_core::Error;

    fn failed(code: &str) -> Option<Result<Value>> {
        Some(Err(Error::new(code, "no")))
    }

    #[test]
    fn looks_follow_each_other_and_a_failing_remote_is_asked_less_often() {
        let checks = Checks::new();
        let wait = || {
            let mut plan = held(&checks.plan);
            plan.moved = false;
            plan.cadence.wait(checks.now()).unwrap()
        };
        let about = |minutes: u64| (minutes * 60 - 5..=minutes * 60).contains(&wait());
        assert_eq!(wait(), 0, "one look when the App opens");
        checks.ended(Some(Ok(json!({}))));
        assert!(about(5));
        assert!(checks.last()["error"].is_null() && checks.last()["at"].is_u64());
        for minutes in [5, 10, 20, 40, 60, 60] {
            checks.ended(failed("git_failed"));
            assert!(about(minutes), "{minutes}");
        }
        assert_eq!(checks.last()["error"]["code"], "git_failed");

        // Not the moment to look: nothing was learned, and the next one is not put off.
        checks.ended(None);
        assert!(about(5));
        assert_eq!(checks.last()["error"]["code"], "git_failed");

        // The person's own sync says the remote answers again; one that failed says nothing.
        checks.ended(failed("git_failed"));
        checks.ended(failed("git_failed"));
        checks.after("sync.run", &json!({"ok": false}));
        checks.after("library.write", &json!({"ok": true}));
        assert!(about(10));
        checks.after("sync.run", &json!({"ok": true, "data": {}}));
        assert!(about(5));
        assert!(checks.last()["error"].is_null());

        // A conflict waits for the person, and the remote is still looked at as usual.
        for _ in 0..3 {
            let stop = Error::new("blocked", "review").details(json!({"source": {}}));
            checks.ended(Some(Err(stop)));
            assert!(about(5));
        }

        // Read while a look was under way that still found it unread.
        checks.after("sync.acknowledge", &json!({"ok": true}));
        checks.ended(None);
        assert_eq!(wait(), 0);
        checks.wait();
    }
}
