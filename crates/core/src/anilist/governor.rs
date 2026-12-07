//! Decides when each AniList request may go out. Pure: times are seconds on a monotonic clock
//! passed in by the caller, so the rules are tested without sleeping.

use std::collections::VecDeque;

/// Requests per minute until AniList reports its own figure.
const DEFAULT_LIMIT: u32 = 30;
/// Requests per minute left unused, for things the user starts by hand.
const RESERVE: u32 = 5;
/// The shortest gap between two requests.
pub const MIN_GAP: f64 = 1.0;
/// The longest the caller sleeps for a turn; a longer wait is reported instead.
pub const MAX_PACING_WAIT: f64 = 5.0;
/// Pause when `X-RateLimit-Remaining` falls to this or less.
const LOW_REMAINING: f64 = 3.0;
const LOW_REMAINING_PAUSE: f64 = 60.0;
/// Pause after a 429 that names no wait, and the most a 429 may impose.
const BLOCK_FALLBACK: f64 = 60.0;
const BLOCK_MAX: f64 = 120.0;
/// After this many failures in a row, requests pause 60 s, doubling to 15 min.
const FAILURES_BEFORE_BREAKER: u32 = 3;
const BREAKER_START: f64 = 60.0;
const BREAKER_MAX: f64 = 900.0;

/// The rate-limit figures of one answer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RateHeaders {
    pub limit: Option<f64>,
    pub remaining: Option<f64>,
    /// Seconds.
    pub retry_after: Option<f64>,
    /// Epoch seconds.
    pub reset: Option<f64>,
}

/// What is holding requests back.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Cause {
    /// tana's own budget of requests per minute.
    #[default]
    Pacing,
    /// AniList answered 429.
    RateLimited,
    /// AniList says little of the quota is left.
    QuotaLow,
    /// Several requests in a row failed.
    Failing,
}

/// Why a request may not go out now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wait {
    /// Seconds until it may.
    pub seconds: f64,
    pub cause: Cause,
}

#[derive(Debug)]
pub struct Governor {
    limit: u32,
    next_slot: f64,
    /// When each request of the last minute went out, oldest first.
    sent: VecDeque<f64>,
    blocked_until: f64,
    /// What set `blocked_until`.
    blocked_by: Cause,
    failures: u32,
}

impl Default for Governor {
    fn default() -> Self {
        Self {
            limit: DEFAULT_LIMIT,
            next_slot: 0.0,
            sent: VecDeque::new(),
            blocked_until: 0.0,
            blocked_by: Cause::Pacing,
            failures: 0,
        }
    }
}

impl Governor {
    /// Requests allowed in any rolling minute.
    pub fn budget(&self) -> usize {
        self.limit.saturating_sub(RESERVE).max(1) as usize
    }

    fn block(&mut self, now: f64, seconds: f64, why: Cause) {
        if now + seconds >= self.blocked_until {
            self.blocked_until = now + seconds;
            self.blocked_by = why;
        }
    }

    /// Takes a turn. Returns how long to sleep before sending (zero to 5 s), or `Err` with the
    /// wait when it is longer than that, or AniList is blocked. An error takes no turn.
    pub fn acquire(&mut self, now: f64) -> Result<f64, Wait> {
        self.turn(now, self.budget())
    }

    /// A turn for something the user started by hand: it may use the reserve too.
    pub fn acquire_by_hand(&mut self, now: f64) -> Result<f64, Wait> {
        self.turn(now, self.limit.max(1) as usize)
    }

    fn turn(&mut self, now: f64, budget: usize) -> Result<f64, Wait> {
        if now < self.blocked_until {
            return Err(Wait { seconds: self.blocked_until - now, cause: self.blocked_by });
        }
        while self.sent.front().is_some_and(|&at| now - at >= 60.0) {
            self.sent.pop_front();
        }
        let mut slot = now.max(self.next_slot);
        if self.sent.len() >= budget {
            // The slot opens when the request `budget` places back turns a minute old.
            let idx = self.sent.len() - budget;
            slot = slot.max(self.sent[idx] + 60.0);
        }
        let wait = slot - now;
        if wait > MAX_PACING_WAIT {
            return Err(Wait { seconds: wait, cause: Cause::Pacing });
        }
        self.sent.push_back(slot);
        self.next_slot = slot + MIN_GAP;
        Ok(wait)
    }

    /// Reads the figures of an answer: adopts the reported limit, counts what AniList says is
    /// used (other programs share the address), and pauses when little is left. Returns how many
    /// of the used requests were not tana's.
    pub fn note_response(&mut self, now: f64, h: &RateHeaders) -> usize {
        let mut others = 0;
        if let Some(limit) = h.limit.filter(|&l| l > 0.0) {
            self.limit = limit as u32;
        }
        if let Some(remaining) = h.remaining.filter(|&r| r >= 0.0) {
            let used = (f64::from(self.limit) - remaining).max(0.0) as usize;
            while self.sent.len() < used {
                let at = self.sent.partition_point(|&s| s <= now);
                self.sent.insert(at, now);
                others += 1;
            }
            if remaining <= LOW_REMAINING {
                self.block(now, LOW_REMAINING_PAUSE, Cause::QuotaLow);
            }
        }
        others
    }

    /// Records a 429 and returns the seconds to wait (capped at 120).
    pub fn note_rate_limited(&mut self, now: f64, wall: f64, h: &RateHeaders) -> f64 {
        let asked = h
            .retry_after
            .or_else(|| h.reset.map(|r| r - wall))
            .unwrap_or(BLOCK_FALLBACK);
        let wait = asked.clamp(1.0, BLOCK_MAX);
        self.block(now, wait, Cause::RateLimited);
        wait
    }

    pub fn note_success(&mut self) {
        self.failures = 0;
    }

    /// Records a failed call. After a few in a row, requests pause for a growing while; returns
    /// that pause when one starts.
    pub fn note_failure(&mut self, now: f64) -> Option<f64> {
        self.failures = self.failures.saturating_add(1);
        if self.failures < FAILURES_BEFORE_BREAKER {
            return None;
        }
        let exp = (self.failures - FAILURES_BEFORE_BREAKER).min(10) as i32;
        let wait = (BREAKER_START * 2f64.powi(exp)).min(BREAKER_MAX);
        self.block(now, wait, Cause::Failing);
        Some(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_a_second_apart() {
        let mut g = Governor::default();
        assert_eq!(g.acquire(10.0), Ok(0.0));
        assert_eq!(g.acquire(10.0), Ok(1.0));
        assert!((g.acquire(10.2).unwrap() - 1.8).abs() < 1e-9);
    }

    #[test]
    fn budget_is_limit_minus_reserve() {
        let mut g = Governor::default();
        assert_eq!(g.budget(), 25);
        g.note_response(0.0, &RateHeaders { limit: Some(90.0), ..Default::default() });
        assert_eq!(g.budget(), 85);
    }

    #[test]
    fn a_minute_never_holds_more_than_the_budget() {
        let mut g = Governor::default();
        // 25 requests, one second apart.
        for i in 0..25 {
            assert!(g.acquire(i as f64 * 1.5).is_ok());
        }
        // The 26th must wait for the first (sent at 0) to be a minute old.
        let err = g.acquire(40.0).unwrap_err();
        assert!((err.seconds - 20.0).abs() < 1e-9);
        // Once it is, it goes.
        assert!(g.acquire(60.0).is_ok());
    }

    #[test]
    fn a_short_wait_is_slept_a_long_one_is_reported() {
        let mut g = Governor::default();
        for i in 0..25 {
            g.acquire(i as f64 * 1.5).unwrap();
        }
        // First request is 57 s old at t=57: slot at 60, 3 s away.
        let w = g.acquire(57.0).unwrap();
        assert!((w - 3.0).abs() < 1e-9);
    }

    #[test]
    fn low_remaining_pauses_a_minute() {
        let mut g = Governor::default();
        g.acquire(0.0).unwrap();
        g.note_response(0.5, &RateHeaders { limit: Some(30.0), remaining: Some(3.0), ..Default::default() });
        let err = g.acquire(5.0).unwrap_err();
        assert!((err.seconds - 55.5).abs() < 1e-9);
        assert!(g.acquire(61.0).is_ok());
    }

    /// A long run of requests, a second apart.
    #[test]
    fn a_long_run_of_requests_stops_on_tanas_own_budget() {
        let mut g = Governor::default();
        for i in 0..25 {
            let at = f64::from(i);
            g.acquire(at).unwrap();
            let left = f64::from(29 - i);
            assert_eq!(g.note_response(at, &RateHeaders { limit: Some(30.0), remaining: Some(left), ..Default::default() }), 0);
        }
        let held = g.acquire(25.0).unwrap_err();
        assert_eq!((held.cause, held.seconds), (Cause::Pacing, 35.0));
        // A search typed by the user still goes out, on the reserve.
        assert!(g.acquire_by_hand(25.0).is_ok());
    }

    #[test]
    fn a_quota_others_used_up_is_told_apart() {
        let mut g = Governor::default();
        g.acquire(0.0).unwrap();
        let others = g.note_response(0.0, &RateHeaders { limit: Some(30.0), remaining: Some(2.0), ..Default::default() });
        assert_eq!(others, 27);
        assert_eq!(g.acquire(1.0).unwrap_err().cause, Cause::QuotaLow);
        // A 429 that lasts longer takes over.
        g.note_rate_limited(1.0, 0.0, &RateHeaders { retry_after: Some(90.0), ..Default::default() });
        assert_eq!(g.acquire(2.0).unwrap_err().cause, Cause::RateLimited);
    }

    #[test]
    fn healthy_remaining_does_not_pause() {
        let mut g = Governor::default();
        g.acquire(0.0).unwrap();
        g.note_response(0.5, &RateHeaders { limit: Some(30.0), remaining: Some(29.0), ..Default::default() });
        assert!(g.acquire(2.0).is_ok());
    }

    #[test]
    fn what_anilist_reports_as_used_counts() {
        let mut g = Governor::default();
        g.acquire(0.0).unwrap();
        g.note_response(0.5, &RateHeaders { limit: Some(30.0), remaining: Some(8.0), ..Default::default() });
        // 22 used of a budget of 25: three more fit, then a long wait.
        assert!(g.acquire(2.0).is_ok());
        assert!(g.acquire(3.0).is_ok());
        assert!(g.acquire(4.0).is_ok());
        assert!(g.acquire(5.0).is_err());
    }

    #[test]
    fn a_rate_limit_blocks_until_its_wait_passes() {
        let mut g = Governor::default();
        let w = g.note_rate_limited(10.0, 10.0, &RateHeaders { retry_after: Some(2.0), ..Default::default() });
        assert_eq!(w, 2.0);
        // `post` sleeps this wait before retrying: acquiring sooner is refused outright.
        assert_eq!(g.acquire(10.0).unwrap_err().seconds, 2.0);
        assert!(g.acquire(12.0).is_ok());
    }

    #[test]
    fn retry_after_is_obeyed_and_capped() {        let mut g = Governor::default();
        let w = g.note_rate_limited(0.0, 1000.0, &RateHeaders { retry_after: Some(40.0), ..Default::default() });
        assert_eq!(w, 40.0);
        assert_eq!(g.acquire(10.0).unwrap_err().seconds, 30.0);
        let w = g.note_rate_limited(100.0, 1000.0, &RateHeaders { retry_after: Some(900.0), ..Default::default() });
        assert_eq!(w, 120.0);
        let w = g.note_rate_limited(300.0, 1000.0, &RateHeaders::default());
        assert_eq!(w, 60.0);
        let w = g.note_rate_limited(400.0, 1000.0, &RateHeaders { reset: Some(1030.0), ..Default::default() });
        assert_eq!(w, 30.0);
    }

    #[test]
    fn repeated_failures_back_off_and_double() {
        let mut g = Governor::default();
        assert_eq!(g.note_failure(0.0), None);
        assert_eq!(g.note_failure(0.0), None);
        assert_eq!(g.note_failure(0.0), Some(60.0));
        assert_eq!(g.note_failure(100.0), Some(120.0));
        for _ in 0..10 {
            g.note_failure(1000.0);
        }
        assert_eq!(g.note_failure(1000.0), Some(900.0));
        g.note_success();
        assert_eq!(g.note_failure(5000.0), None);
    }
}
