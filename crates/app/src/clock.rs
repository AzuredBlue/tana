//! The wall clock for texts that count time ("Synced 5 min ago", "Episode 4 airs in 3 h"), and
//! when the next of them drawn in a frame will read differently.
//!
//! Nothing animates while the window is idle, so such a text would go stale. Each frame, the
//! screens note when their texts change (to the minute, hour or day they are written in), and
//! the app arms one coarse timer for the earliest of those moments: one repaint then, none in
//! between.

use std::cell::Cell;

thread_local! {
    /// The earliest moment (Unix seconds) a text drawn this frame changes; `i64::MAX`: none.
    static NEXT: Cell<i64> = const { Cell::new(i64::MAX) };
}

/// Now, in Unix seconds (follows the virtual clock of scripted runs).
pub fn now() -> i64 {
    tana_kit::app::wall_clock()
}

/// Starts a frame: forgets the moments noted by the last one.
pub fn begin_frame() {
    NEXT.set(i64::MAX);
}

/// The earliest moment noted since `begin_frame`.
pub fn next_change() -> Option<i64> {
    Some(NEXT.get()).filter(|&t| t != i64::MAX)
}

fn note(at: i64) {
    NEXT.set(NEXT.get().min(at));
}

/// The unit a text about `secs` seconds is written in: minutes below an hour, hours below a
/// day (two for countdowns, which say "tomorrow"), then days.
fn unit(secs: i64, hours_up_to: i64) -> i64 {
    if secs < 3600 {
        60
    } else if secs < hours_up_to {
        3600
    } else {
        86_400
    }
}

/// A text says how long ago `at` was ("just now", "5 min ago", "3 days ago").
pub fn since(at: i64, now: i64) {
    let age = (now - at).max(0);
    let u = unit(age, 86_400);
    note(now + u - age % u);
}

/// A text counts down to `at` in hours or days ("airs in 5 h", "airs in 3 days").
pub fn until(at: i64, now: i64) {
    let left = at - now;
    if left > 0 {
        let u = unit(left, 2 * 86_400).max(3600);
        note(now + left % u + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noted(f: impl FnOnce()) -> Option<i64> {
        begin_frame();
        f();
        next_change()
    }

    #[test]
    fn ago_texts_change_on_their_unit() {
        // 30 s old: "just now" until it is a minute old
        assert_eq!(noted(|| since(970, 1000)), Some(1030));
        // 5 min 10 s: "5 min ago" until 6 min
        assert_eq!(noted(|| since(0, 310)), Some(360));
        // 2 h 1 s: hourly
        assert_eq!(noted(|| since(0, 7201)), Some(10_800));
        // 3 days: daily
        assert_eq!(noted(|| since(0, 3 * 86_400 + 5)), Some(4 * 86_400));
    }

    #[test]
    fn countdowns_change_when_the_count_drops() {
        // 5 h 20 min left: "5 h" until 4 h 59 min 59 s left
        let left = 5 * 3600 + 1200;
        assert_eq!(noted(|| until(left, 0)), Some(1201));
        // 3 days 2 h left: "3 days" until under 3 days
        let left = 3 * 86_400 + 7200;
        assert_eq!(noted(|| until(left, 0)), Some(7201));
        // aired already: nothing to wait for
        assert_eq!(noted(|| until(0, 10)), None);
    }

    #[test]
    fn the_earliest_wins() {
        assert_eq!(
            noted(|| {
                since(0, 7201);
                since(970, 1000);
            }),
            Some(1030)
        );
    }
}
