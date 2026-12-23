//! When the App syncs by itself (plan-m1 C4): once when it starts, then every 5 minutes, and
//! about 30 seconds after a local save; consecutive saves restart that wait. A failed round
//! backs off exponentially, capped, saves or not, and never prompts for credentials
//! (background Git runs with `GIT_TERMINAL_PROMPT=0` and `GIT_ASKPASS`). A round that gave way
//! to another operation is tried again soon when a save is waiting for it.
//!
//! Pure: callers feed events with their own clock and run one round for what `begin` returns.

pub const FETCH_EVERY: u64 = 5 * 60;
pub const SAVE_DEBOUNCE: u64 = 30;
pub const MAX_BACKOFF: u64 = 60 * 60;
/// How often a save is tried again, `SAVE_DEBOUNCE` apart, when the round gave way.
pub const SAVE_RETRIES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// A full round: fetch, integrate, apply and push.
    Fetch,
    /// The same round before its time, for a local save. Without anything to push there is no
    /// reason for it.
    Publish,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cadence {
    next_fetch: u64,
    /// Asked for since the last round began, whatever the schedule says.
    asked: bool,
    save_at: Option<u64>,
    /// The round now under way takes a save along.
    saving: bool,
    retries: u32,
    failures: u32,
}

impl Cadence {
    /// App start: fetch immediately.
    pub fn start(now: u64) -> Self {
        Self {
            next_fetch: now,
            ..Self::default()
        }
    }

    /// A local save; another save within the window restarts it. A remote that is failing is
    /// not asked any sooner: the next round takes the save along.
    pub fn saved(&mut self, now: u64) {
        if self.failures == 0 {
            self.save_at = Some(now + SAVE_DEBOUNCE);
            self.retries = 0;
        }
    }

    /// A round is wanted now.
    pub fn explicit(&mut self) {
        self.asked = true;
    }

    /// What is due at `now`.
    pub fn due(&self, now: u64) -> Option<Due> {
        if self.asked || self.next_fetch <= now {
            return Some(Due::Fetch);
        }
        self.save_at.filter(|t| *t <= now).map(|_| Due::Publish)
    }

    /// Seconds until something is due.
    pub fn wait(&self, now: u64) -> u64 {
        if self.asked {
            return 0;
        }
        let next = self.save_at.unwrap_or(u64::MAX).min(self.next_fetch);
        next.saturating_sub(now)
    }

    /// The round for what is due begins, and takes every save made so far along. One of the
    /// four below says how it ended.
    pub fn begin(&mut self, now: u64) -> Option<Due> {
        let due = self.due(now)?;
        self.asked = false;
        self.saving = self.save_at.take().is_some();
        Some(due)
    }

    /// The remote answered.
    pub fn fetched(&mut self, now: u64) {
        self.failures = 0;
        self.next_fetch = now + FETCH_EVERY;
    }

    /// Offline, remote down: back off 5, 10, 20, … minutes up to an hour.
    pub fn failed(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        let factor = 1u64 << self.failures.saturating_sub(1).min(8);
        self.next_fetch = now + (FETCH_EVERY * factor).min(MAX_BACKOFF);
        self.save_at = None;
    }

    /// There was nothing to do, or it was not the moment for it.
    pub fn skipped(&mut self, now: u64) {
        if self.next_fetch <= now {
            self.next_fetch = now + FETCH_EVERY;
        }
    }

    /// Another operation was at work.
    pub fn gave_way(&mut self, now: u64) {
        self.skipped(now);
        if self.saving && self.save_at.is_none() && self.retries < SAVE_RETRIES {
            self.retries += 1;
            self.save_at = Some(now + SAVE_DEBOUNCE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that has just fetched.
    fn idle(now: u64) -> Cadence {
        let mut c = Cadence::start(now);
        assert_eq!(c.begin(now), Some(Due::Fetch));
        c.fetched(now);
        c
    }

    #[test]
    fn start_then_every_five_minutes() {
        let mut c = Cadence::start(100);
        assert_eq!(c.wait(100), 0);
        assert_eq!(c.begin(100), Some(Due::Fetch));
        c.fetched(110);
        assert_eq!(c.wait(110), 300);
        assert_eq!(c.due(409), None);
        assert_eq!(c.due(410), Some(Due::Fetch));
        c.begin(410);
        c.skipped(410);
        assert_eq!(c.wait(410), 300);
    }

    #[test]
    fn consecutive_saves_lead_to_one_round() {
        let mut c = idle(0);
        for at in [10, 25, 40] {
            c.saved(at);
        }
        assert_eq!(c.begin(69), None, "the last save restarted the wait");
        assert_eq!(c.wait(40), 30);
        assert_eq!(c.begin(70), Some(Due::Publish));
        c.fetched(75);
        assert_eq!(c.wait(75), 300, "nothing is left to push");

        // Nothing to push after all: the regular round is not put off.
        c.saved(100);
        assert_eq!(c.begin(130), Some(Due::Publish));
        c.skipped(130);
        assert_eq!(c.wait(130), 245);

        // A save during a round waits for its own.
        c.saved(340);
        assert_eq!(c.begin(375), Some(Due::Fetch));
        c.saved(380);
        c.fetched(385);
        assert_eq!(c.wait(385), 25);
    }

    #[test]
    fn a_save_that_gave_way_is_tried_again_three_times() {
        let mut c = idle(0);
        c.saved(10);
        for at in [40, 70, 100, 130] {
            assert_eq!(c.wait(at - 1), 1);
            assert_eq!(c.begin(at), Some(Due::Publish));
            c.gave_way(at);
        }
        assert_eq!(c.wait(130), 170, "back to the usual times");
        // Without a save there is nothing to hurry for; a new save starts over.
        assert_eq!(c.begin(300), Some(Due::Fetch));
        c.gave_way(300);
        assert_eq!(c.wait(300), 300);
        c.saved(310);
        c.begin(340);
        c.gave_way(340);
        assert_eq!(c.wait(340), 30);
        // The regular round gives way with a save on board: the save is what is retried.
        let mut c = idle(0);
        c.saved(290);
        assert_eq!(c.begin(300), Some(Due::Fetch));
        c.gave_way(300);
        assert_eq!(c.wait(300), 30);
    }

    #[test]
    fn failures_back_off_to_an_hour_and_a_save_changes_nothing() {
        let mut c = idle(0);
        c.saved(0);
        c.begin(30);
        for minutes in [5, 10, 20, 40, 60, 60] {
            c.failed(30);
            assert_eq!(c.wait(30), minutes * 60);
            c.saved(31);
            assert_eq!(c.wait(30), minutes * 60);
        }
        c.begin(30 + MAX_BACKOFF);
        c.gave_way(30 + MAX_BACKOFF);
        c.saved(40 + MAX_BACKOFF);
        assert_eq!(c.wait(30 + MAX_BACKOFF), 300);
        c.fetched(0);
        assert_eq!(c.wait(0), FETCH_EVERY);
        c.saved(0);
        assert_eq!(c.wait(0), SAVE_DEBOUNCE);
        // A save made while the round failed waits with the rest.
        c.begin(30);
        c.saved(31);
        c.failed(32);
        assert_eq!(c.wait(32), 300);
    }

    #[test]
    fn asked_for_during_a_round_is_not_lost() {
        let mut c = idle(0);
        c.explicit();
        assert_eq!((c.wait(1), c.begin(1)), (0, Some(Due::Fetch)));
        c.explicit();
        c.skipped(2);
        assert_eq!(c.begin(2), Some(Due::Fetch));
        c.fetched(3);
        assert_eq!(c.wait(3), 300);
    }
}
