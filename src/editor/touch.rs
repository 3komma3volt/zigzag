//! Touches and the Pencil, made into what the canvas tools read
//! ([`CanvasInput`]) as egui makes it of a mouse, by the same rules: a
//! press that stays within [`CLICK_DIST`] and [`CLICK_TIME`] is a click
//! (two within [`DOUBLE_CLICK_GAP`], a double click), one that goes
//! further or longer is a drag, and a touch held still for
//! [`LONG_TOUCH_TIME`] is a long touch (the tools' right-click). The
//! Pencil's hover is the pointer over the canvas, as a mouse's is.
//!
//! A window hands it each touch as it comes ([`Touches::event`]) and asks
//! for the frame's input once a frame ([`Touches::frame`]). A touch the
//! system takes back (a second finger made it a pinch) is called off: it
//! reads as Escape, so a tool lets go of what it was doing rather than
//! finishing it.

use super::input::{Button, CanvasInput, Mods, PerButton};
use epaint::emath::{Pos2, Rect, Vec2};

/// Further than this from where it went down (points), a press is a drag.
pub const CLICK_DIST: f32 = 6.0;
/// Held longer than this (seconds), a press is a drag.
pub const CLICK_TIME: f64 = 0.8;
/// A second click within this (seconds) of the first is a double click.
pub const DOUBLE_CLICK_GAP: f64 = 0.3;
/// A touch held still this long (seconds) is a long touch.
pub const LONG_TOUCH_TIME: f64 = 0.5;

/// What touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Finger,
    Pencil,
}

/// What a touch did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// It came down.
    Began,
    Moved,
    /// It lifted.
    Ended,
    /// The system took it back (it became part of a gesture).
    Cancelled,
    /// The Pencil hovers over the screen, not touching it.
    Hover,
    /// It hovers no longer.
    HoverEnded,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    kind: Kind,
    phase: Phase,
    at: Pos2,
    time: f64,
}

/// A press under way.
#[derive(Clone, Copy, Debug)]
struct Press {
    kind: Kind,
    origin: Pos2,
    start: f64,
    /// It has gone further than a click's distance at some point.
    went_far: bool,
    /// It's a drag (began on a frame before this one, or this one).
    dragging: bool,
    long_touched: bool,
}

/// The touches over the canvas, one at a time (the window takes a second
/// finger for its own gestures).
#[derive(Clone, Debug, Default)]
pub struct Touches {
    events: Vec<Event>,
    press: Option<Press>,
    kind: Option<Kind>,
    /// Where the touch (or the hovering Pencil) last was.
    at: Option<Pos2>,
    hover: Option<Pos2>,
    /// A finger lifted last frame: where it was is let go of this frame
    /// (it showed as hovered there for the frame it lifted, as a mouse
    /// released would).
    lifted: bool,
    /// The clicks just made: when and where the last was, and how many in
    /// a row.
    last_click: Option<(f64, Pos2, u8)>,
}

impl Touches {
    /// A touch (or the Pencil, hovering) did `phase` at `at` (points, in the
    /// canvas's own coordinates) at `time` (seconds, any steady clock).
    pub fn event(&mut self, kind: Kind, phase: Phase, at: Pos2, time: f64) {
        self.kind = Some(kind);
        self.events.push(Event { kind, phase, at, time });
    }

    /// Whether a touch is down (the window keeps drawing frames while one is).
    pub fn active(&self) -> bool {
        self.press.is_some() || !self.events.is_empty() || self.lifted
    }

    /// What touched last.
    pub fn kind(&self) -> Option<Kind> {
        self.kind
    }

    /// The frame's input over `rect` at `time`: what the touches since the
    /// last frame came to, with the keyboard's `mods`.
    pub fn frame(&mut self, rect: Rect, time: f64, mods: Mods) -> CanvasInput {
        let mut input = CanvasInput::idle(rect);
        input.mods = mods;
        input.time = time;
        let mut primary = PerButton::default();
        if std::mem::take(&mut self.lifted) && self.press.is_none() {
            self.at = self.hover;
        }
        let was_at = self.at;
        let was_dragging = self.press.is_some_and(|p| p.dragging);
        let mut released_at: Option<Pos2> = None;
        let mut released_origin: Option<Pos2> = None;
        for e in std::mem::take(&mut self.events) {
            match e.phase {
                Phase::Began => {
                    self.press = Some(Press {
                        kind: e.kind,
                        origin: e.at,
                        start: e.time,
                        went_far: false,
                        dragging: false,
                        long_touched: false,
                    });
                    self.at = Some(e.at);
                    primary.pressed = true;
                }
                Phase::Moved => {
                    self.at = Some(e.at);
                    if let Some(p) = &mut self.press
                        && p.origin.distance(e.at) > CLICK_DIST
                    {
                        p.went_far = true;
                    }
                }
                Phase::Ended => {
                    self.at = Some(e.at);
                    self.lifted = true;
                    if let Some(p) = self.press.take() {
                        primary.released = true;
                        released_at = Some(e.at);
                        released_origin = Some(p.origin);
                        let far = p.went_far || p.origin.distance(e.at) > CLICK_DIST;
                        let click = !p.dragging && !far && e.time - p.start <= CLICK_TIME && !p.long_touched;
                        if p.dragging || (!click && !p.long_touched) {
                            if !p.dragging {
                                // Fast single-frame swipe: emit drag_started, dragged
                                // and delta so drag-driven tools don't lose the swipe.
                                primary.drag_started = true;
                                input.drag_started = true;
                                primary.dragged = true;
                                input.dragged = true;
                                input.drag_delta = e.at - p.origin;
                            }
                            input.drag_stopped = true;
                        }
                        if click {
                            primary.clicked = true;
                            let n = match self.last_click {
                                Some((t, at, n))
                                    if e.time - t <= DOUBLE_CLICK_GAP && at.distance(e.at) <= CLICK_DIST * 2.0 =>
                                {
                                    if n >= 3 { 1 } else { n + 1 }
                                }
                                _ => 1,
                            };
                            primary.double_clicked = n == 2;
                            primary.triple_clicked = n == 3;
                            self.last_click = Some((e.time, e.at, n));
                        }
                    }
                }
                Phase::Cancelled => {
                    if let Some(p) = self.press.take() {
                        // (Called off: a tool lets go of what it's doing.)
                        input.escape = true;
                        primary.released = true;
                        input.drag_stopped = was_dragging || p.dragging;
                    }
                    self.at = self.hover;
                }
                Phase::Hover => {
                    self.hover = Some(e.at);
                    if self.press.is_none() {
                        self.at = Some(e.at);
                    }
                }
                Phase::HoverEnded => {
                    self.hover = None;
                    if self.press.is_none() {
                        self.at = None;
                    }
                }
            }
        }
        // A finger held still long enough is a long touch (checked before
        // `held > CLICK_TIME` so a frame hitch past 0.8s doesn't turn a
        // stationary long-press into a drag); a press that moved far or a
        // non-finger press held past CLICK_TIME is a drag.
        if let Some(p) = &mut self.press {
            let held = time - p.start;
            if !p.dragging && !p.long_touched && !p.went_far && p.kind == Kind::Finger && held >= LONG_TOUCH_TIME {
                p.long_touched = true;
                input.long_touched = true;
            }
            if !p.dragging && !p.long_touched && (p.went_far || held > CLICK_TIME) {
                p.dragging = true;
                primary.drag_started = true;
                input.drag_started = true;
            }
            primary.down = true;
            input.down_on = true;
            input.press_origin = Some(p.origin);
            input.press_start_time = Some(p.start);
            input.decidedly_dragging = p.dragging;
            if p.dragging {
                primary.dragged = true;
                input.dragged = true;
                if let (Some(a), Some(b)) = (was_at, self.at)
                    && was_dragging
                {
                    input.drag_delta = b - a;
                } else if let Some(b) = self.at {
                    input.drag_delta = b - p.origin;
                }
            }
        } else if released_origin.is_some() {
            input.press_origin = released_origin;
        }
        let pos = self.at.or(released_at);
        let inside = pos.is_some_and(|q| rect.contains(q));
        input.latest = pos;
        input.pointer = pos;
        input.hovered = inside;
        input.hover = pos.filter(|_| inside);
        let interacting = self.press.is_some() || released_at.is_some();
        input.interact = pos.filter(|_| interacting);
        input.at = input.interact.or(released_at);
        input.buttons[Button::Primary.at()] = primary;
        input.drag_delta = if input.dragged { input.drag_delta } else { Vec2::ZERO };
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 500.0))
    }

    fn frame(t: &mut Touches, time: f64) -> CanvasInput {
        t.frame(rect(), time, Mods::default())
    }

    #[test]
    fn a_tap_is_a_click_and_two_are_a_double_click() {
        let mut t = Touches::default();
        let at = Pos2::new(100.0, 100.0);
        t.event(Kind::Finger, Phase::Began, at, 0.0);
        let i = frame(&mut t, 0.0);
        assert!(i.primary_pressed() && i.primary_down() && !i.clicked());
        t.event(Kind::Finger, Phase::Ended, at + Vec2::new(2.0, 0.0), 0.1);
        let i = frame(&mut t, 0.1);
        assert!(i.clicked() && !i.double_clicked() && !i.drag_started() && !i.drag_stopped());
        assert_eq!(i.interact_pointer_pos(), Some(at + Vec2::new(2.0, 0.0)));
        t.event(Kind::Finger, Phase::Began, at, 0.2);
        t.event(Kind::Finger, Phase::Ended, at, 0.25);
        let i = frame(&mut t, 0.25);
        assert!(i.clicked() && i.double_clicked());
        // (Long after: a click of its own again.)
        t.event(Kind::Finger, Phase::Began, at, 2.0);
        t.event(Kind::Finger, Phase::Ended, at, 2.05);
        assert!(!frame(&mut t, 2.05).double_clicked());
    }

    #[test]
    fn a_press_that_moves_is_a_drag() {
        let mut t = Touches::default();
        let at = Pos2::new(100.0, 100.0);
        t.event(Kind::Pencil, Phase::Began, at, 0.0);
        frame(&mut t, 0.0);
        t.event(Kind::Pencil, Phase::Moved, at + Vec2::new(3.0, 0.0), 0.02);
        let i = frame(&mut t, 0.02);
        assert!(!i.drag_started() && !i.dragged(), "within a click's distance");
        t.event(Kind::Pencil, Phase::Moved, at + Vec2::new(20.0, 0.0), 0.04);
        let i = frame(&mut t, 0.04);
        assert!(i.drag_started() && i.drag_started_by(Button::Primary) && i.dragged());
        assert!(i.decidedly_dragging);
        assert_eq!(i.press_origin, Some(at));
        t.event(Kind::Pencil, Phase::Moved, at + Vec2::new(30.0, 5.0), 0.06);
        let i = frame(&mut t, 0.06);
        assert!(!i.drag_started() && i.dragged());
        assert_eq!(i.drag_delta(), Vec2::new(10.0, 5.0));
        t.event(Kind::Pencil, Phase::Ended, at + Vec2::new(30.0, 5.0), 0.08);
        let i = frame(&mut t, 0.08);
        assert!(i.drag_stopped() && !i.clicked() && !i.primary_down());
    }

    #[test]
    fn a_finger_held_still_is_a_long_touch_once() {
        let mut t = Touches::default();
        let at = Pos2::new(50.0, 50.0);
        t.event(Kind::Finger, Phase::Began, at, 0.0);
        assert!(!frame(&mut t, 0.3).long_touched);
        let i = frame(&mut t, 0.6);
        assert!(i.long_touched && i.secondary_clicked() && !i.dragged());
        assert!(!frame(&mut t, 0.7).long_touched, "once");
        t.event(Kind::Finger, Phase::Ended, at, 0.9);
        let i = frame(&mut t, 0.9);
        assert!(!i.clicked(), "a long touch isn't a click as well");
        // (The Pencil held still is a press, not a long touch: it may be
        // about to draw.)
        t.event(Kind::Pencil, Phase::Began, at, 5.0);
        assert!(!frame(&mut t, 5.6).long_touched);
    }

    #[test]
    fn a_touch_taken_back_is_called_off() {
        let mut t = Touches::default();
        let at = Pos2::new(10.0, 10.0);
        t.event(Kind::Finger, Phase::Began, at, 0.0);
        t.event(Kind::Finger, Phase::Moved, at + Vec2::new(40.0, 0.0), 0.05);
        assert!(frame(&mut t, 0.05).dragged());
        t.event(Kind::Finger, Phase::Cancelled, at + Vec2::new(40.0, 0.0), 0.1);
        let i = frame(&mut t, 0.1);
        assert!(i.escape && i.drag_stopped() && !i.clicked() && !i.primary_down());
        assert!(!t.active());
    }

    #[test]
    fn the_pencil_hovering_is_the_pointer() {
        let mut t = Touches::default();
        t.event(Kind::Pencil, Phase::Hover, Pos2::new(70.0, 80.0), 0.0);
        let i = frame(&mut t, 0.0);
        assert!(i.hovered() && i.hover_pos() == Some(Pos2::new(70.0, 80.0)));
        assert!(i.interact_pointer_pos().is_none() && !i.primary_down());
        t.event(Kind::Pencil, Phase::HoverEnded, Pos2::new(70.0, 80.0), 0.1);
        assert!(frame(&mut t, 0.1).hover_pos().is_none());
    }

    #[test]
    fn finger_lift_clears_hover_and_single_frame_swipe_starts_drag() {
        let mut t = Touches::default();
        let a = Pos2::new(40.0, 40.0);
        t.event(Kind::Finger, Phase::Began, a, 0.0);
        let _ = frame(&mut t, 0.0);
        t.event(Kind::Finger, Phase::Ended, a, 0.05);
        let end = frame(&mut t, 0.05);
        assert!(end.clicked() && end.hover_pos() == Some(a) && end.press_origin == Some(a));
        assert!(t.active(), "a frame more, to let go of where it lifted");
        let idle = frame(&mut t, 0.1);
        assert!(!idle.hovered() && idle.hover_pos().is_none(), "no sticky hover after finger lifts");

        // Fast single-frame swipe: Began + Moved + Ended in one frame.
        let b = Pos2::new(120.0, 40.0);
        t.event(Kind::Finger, Phase::Began, a, 1.0);
        t.event(Kind::Finger, Phase::Moved, b, 1.01);
        t.event(Kind::Finger, Phase::Ended, b, 1.02);
        let swipe = frame(&mut t, 1.02);
        assert!(swipe.drag_started_by(Button::Primary) && swipe.drag_stopped());
        assert_eq!(swipe.press_origin, Some(a));
    }
}
