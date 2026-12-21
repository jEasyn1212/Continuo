//! When to fetch (plan-m1 C4): once when the App starts, then every 5 minutes; a local save
//! is debounced for about 30 seconds, and consecutive saves restart the wait; an explicit
//! action runs at once. A failed fetch backs off exponentially, capped, and never prompts for
//! credentials (background Git runs with `GIT_TERMINAL_PROMPT=0` and `GIT_ASKPASS`).
//!
//! Pure: callers feed events with their own clock and run what `due` returns.

pub const FETCH_EVERY: u64 = 5 * 60;
pub const SAVE_DEBOUNCE: u64 = 30;
pub const MAX_BACKOFF: u64 = 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// Fetch, integrate and run a round.
    Fetch,
    /// Commit and push the debounced local saves (A6 `sync.run`), then a round.
    Publish,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cadence {
    next_fetch: Option<u64>,
    save_at: Option<u64>,
    failures: u32,
}

impl Cadence {
    /// App start: fetch immediately.
    pub fn start(now: u64) -> Self {
        Self {
            next_fetch: Some(now),
            save_at: None,
            failures: 0,
        }
    }

    /// A local save; another save within the window restarts it.
    pub fn saved(&mut self, now: u64) {
        self.save_at = Some(now + SAVE_DEBOUNCE);
    }

    /// The person asked to sync now.
    pub fn explicit(&mut self, now: u64) {
        self.next_fetch = Some(now);
        if self.save_at.is_some() {
            self.save_at = Some(now);
        }
    }

    /// What is due at `now`, publishing first.
    pub fn due(&self, now: u64) -> Option<Due> {
        if self.save_at.is_some_and(|t| t <= now) {
            return Some(Due::Publish);
        }
        if self.next_fetch.is_some_and(|t| t <= now) {
            return Some(Due::Fetch);
        }
        None
    }

    /// Seconds until something is due.
    pub fn wait(&self, now: u64) -> Option<u64> {
        [self.save_at, self.next_fetch]
            .into_iter()
            .flatten()
            .min()
            .map(|t| t.saturating_sub(now))
    }

    pub fn published(&mut self, now: u64) {
        self.save_at = None;
        self.fetched(now);
    }

    pub fn fetched(&mut self, now: u64) {
        self.failures = 0;
        self.next_fetch = Some(now + FETCH_EVERY);
    }

    /// A failed fetch (offline, remote down): back off 5, 10, 20, … minutes up to an hour.
    pub fn failed(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        let factor = 1u64 << self.failures.saturating_sub(1).min(8);
        self.next_fetch = Some(now + (FETCH_EVERY * factor).min(MAX_BACKOFF));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_then_every_five_minutes() {
        let mut c = Cadence::start(100);
        assert_eq!(c.due(100), Some(Due::Fetch));
        c.fetched(100);
        assert_eq!(c.due(399), None);
        assert_eq!(c.due(400), Some(Due::Fetch));
        assert_eq!(c.wait(100), Some(300));
    }

    #[test]
    fn saves_are_debounced_and_restarted() {
        let mut c = Cadence::start(0);
        c.fetched(0);
        c.saved(10);
        c.saved(25);
        assert_eq!(c.due(40), None, "the second save restarted the wait");
        assert_eq!(c.due(55), Some(Due::Publish));
        c.published(55);
        assert_eq!(c.due(56), None);
        c.saved(60);
        c.explicit(61);
        assert_eq!(c.due(61), Some(Due::Publish));
    }

    #[test]
    fn failures_back_off_to_an_hour() {
        let mut c = Cadence::start(0);
        c.failed(0);
        assert_eq!(c.wait(0), Some(300));
        c.failed(0);
        assert_eq!(c.wait(0), Some(600));
        for _ in 0..10 {
            c.failed(0);
        }
        assert_eq!(c.wait(0), Some(MAX_BACKOFF));
        c.fetched(0);
        assert_eq!(c.wait(0), Some(FETCH_EVERY));
    }
}
