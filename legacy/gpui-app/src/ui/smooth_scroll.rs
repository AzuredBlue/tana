//! Smooth wheel scrolling. gpui applies a mouse-wheel notch (`ScrollDelta::Lines`) at once, so a
//! notch teleports the content. `SmoothScroll` takes those events before gpui does, keeps the
//! distance still to travel, and moves a share of it each frame (exponential ease-out). Touchpad
//! input (`ScrollDelta::Pixels`) is already smooth and goes through untouched.
//!
//! It costs nothing at rest: frames are only requested while some distance remains.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    Canvas, HitboxBehavior, ListState, Point, ScrollDelta, ScrollHandle, ScrollWheelEvent, Styled,
    canvas, px,
};

/// Pixels a wheel line is worth (a notch is three lines).
const LINE_PX: f32 = 32.0;
/// The ease-out time constant: about 95% of a notch is travelled after three of these.
const TAU_SECS: f32 = 0.045;
/// Stop and snap when this little is left.
const SNAP_PX: f32 = 0.5;
/// A frame after a stall counts as at most this long.
const MAX_DT_SECS: f32 = 0.05;
const FIRST_DT_SECS: f32 = 1.0 / 60.0;

/// One frame of the ease: how far to move now and what remains. Frame-rate independent.
pub fn step(remaining: f32, dt_secs: f32) -> (f32, f32) {
    if remaining.abs() <= SNAP_PX {
        return (remaining, 0.0);
    }
    let applied = remaining * (1.0 - (-dt_secs / TAU_SECS).exp());
    if (remaining - applied).abs() <= SNAP_PX {
        return (remaining, 0.0);
    }
    (applied, remaining - applied)
}

/// The distance a wheel event adds to what remains, in scroll-position pixels (positive scrolls
/// down), or `None` when it is not a vertical notch and should go through untouched.
pub fn notch_distance(delta: &ScrollDelta) -> Option<f32> {
    match delta {
        ScrollDelta::Lines(lines) if lines.y != 0.0 => Some(-lines.y * LINE_PX),
        _ => None,
    }
}

#[derive(Default)]
struct Anim {
    remaining: f32,
    last_frame: Option<Instant>,
}

/// The animation state of one scroll area. Cheap to clone; clones share the state.
#[derive(Clone, Default)]
pub struct SmoothScroll(Rc<RefCell<Anim>>);

impl SmoothScroll {
    /// Adds a distance to travel (positive scrolls down); a notch during an animation retargets
    /// it. A reversal drops what was left of the other direction.
    pub fn add(&self, distance: f32) {
        let mut anim = self.0.borrow_mut();
        if anim.remaining.signum() != distance.signum() {
            anim.remaining = 0.0;
        }
        if anim.remaining == 0.0 {
            anim.last_frame = None;
        }
        anim.remaining += distance;
    }

    /// Runs one frame: moves through `scroll` (which takes a distance, returns the distance it
    /// really moved) and says whether another frame is due.
    fn frame(&self, scroll: &dyn Fn(f32) -> f32) -> bool {
        let mut anim = self.0.borrow_mut();
        if anim.remaining == 0.0 {
            return false;
        }
        let now = Instant::now();
        let dt = anim.last_frame.map_or(FIRST_DT_SECS, |t| (now - t).as_secs_f32().min(MAX_DT_SECS));
        anim.last_frame = Some(now);
        let (applied, left) = step(anim.remaining, dt);
        let moved = scroll(applied);
        // At an end of the content: nothing more to travel.
        anim.remaining = if (moved - applied).abs() > 0.01 { 0.0 } else { left };
        #[cfg(debug_assertions)]
        if std::env::var_os("TANA_LOG_SCROLL").is_some() {
            eprintln!("[scroll] step {moved:+.1} px, {:.1} px left", anim.remaining);
        }
        anim.remaining != 0.0
    }

    /// Place this before the scroll area in a `relative` parent. It covers the parent, runs the
    /// animation in prepaint (so the area lays out at its new position the same frame) and
    /// catches wheel notches over it. `scroll` moves the area and returns what it moved.
    pub fn element(&self, scroll: impl Fn(f32) -> f32 + 'static) -> Canvas<gpui::Hitbox> {
        let (frame, wheel) = (self.clone(), self.clone());
        canvas(
            move |bounds, window, _| {
                if frame.frame(&scroll) {
                    window.request_animation_frame();
                }
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    if let Some(distance) = notch_distance(&event.delta) {
                        wheel.add(distance);
                        cx.stop_propagation();
                        window.refresh();
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

/// Moves a `ScrollHandle` area by `distance` (positive scrolls down), clamped to its content.
pub fn handle_scroller(handle: &ScrollHandle) -> impl Fn(f32) -> f32 + 'static {
    let handle = handle.clone();
    move |distance| {
        let offset = handle.offset();
        let position = -f32::from(offset.y);
        let max = f32::from(handle.max_offset().height);
        let new = (position + distance).clamp(0.0, max.max(0.0));
        handle.set_offset(Point { x: offset.x, y: px(-new) });
        new - position
    }
}

/// Moves a `gpui::list` by `distance` (positive scrolls down), clamped to its measured content.
pub fn list_scroller(state: &ListState) -> impl Fn(f32) -> f32 + 'static {
    let state = state.clone();
    move |distance| {
        let position = -f32::from(state.scroll_px_offset_for_scrollbar().y);
        let max = f32::from(state.max_offset_for_scrollbar().height);
        let new = (position + distance).clamp(0.0, max.max(0.0));
        state.scroll_by(px(new - position));
        new - position
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn run(mut remaining: f32, dt: f32) -> (Vec<f32>, f32) {
        let mut steps = Vec::new();
        while remaining != 0.0 && steps.len() < 200 {
            let (applied, left) = step(remaining, dt);
            steps.push(applied);
            remaining = left;
        }
        (steps.clone(), steps.iter().sum())
    }

    #[test]
    fn a_notch_arrives_whole_over_several_frames() {
        let (steps, total) = run(96.0, 1.0 / 60.0);
        assert!((total - 96.0).abs() < 1e-3, "total {total}");
        assert!((8..=20).contains(&steps.len()), "{} frames", steps.len());
        // The last step is the snap to the end and may be a little larger.
        let eased = &steps[..steps.len() - 1];
        assert!(eased.windows(2).all(|w| w[1] <= w[0] + 1e-4), "ease-out: steps shrink");
        assert!(steps[0] < 96.0 * 0.5, "no teleport");
    }

    #[test]
    fn the_travel_does_not_depend_on_the_frame_rate() {
        let (_, at60) = run(96.0, 1.0 / 60.0);
        let (_, at144) = run(96.0, 1.0 / 144.0);
        assert!((at60 - at144).abs() < 1e-3);
        // After 100 ms the distance covered is the same at either rate.
        let after = |dt: f32| {
            let (mut remaining, mut moved) = (96.0_f32, 0.0_f32);
            for _ in 0..(0.1 / dt).round() as usize {
                let (applied, left) = step(remaining, dt);
                moved += applied;
                remaining = left;
            }
            moved
        };
        assert!((after(1.0 / 60.0) - after(1.0 / 120.0)).abs() < 3.0);
    }

    #[test]
    fn scrolling_up_is_negative_and_symmetric() {
        let (_, total) = run(-96.0, 1.0 / 60.0);
        assert!((total + 96.0).abs() < 1e-3);
    }

    #[test]
    fn notches_add_up_and_a_reversal_restarts() {
        let s = SmoothScroll::default();
        s.add(96.0);
        s.add(96.0);
        assert_eq!(s.0.borrow().remaining, 192.0);
        s.add(-96.0);
        assert_eq!(s.0.borrow().remaining, -96.0);
    }

    #[test]
    fn only_vertical_notches_are_taken() {
        let lines = |y| ScrollDelta::Lines(point(0.0, y));
        assert_eq!(notch_distance(&lines(-3.0)), Some(96.0));
        assert_eq!(notch_distance(&lines(3.0)), Some(-96.0));
        assert_eq!(notch_distance(&lines(0.0)), None);
        assert_eq!(notch_distance(&ScrollDelta::Pixels(point(px(0.), px(-40.)))), None);
    }

    #[test]
    fn reaching_the_end_stops_the_animation() {
        let s = SmoothScroll::default();
        s.add(500.0);
        // A scroller that is already at the bottom moves nothing.
        assert!(!s.frame(&|_| 0.0));
        assert_eq!(s.0.borrow().remaining, 0.0);
    }
}
