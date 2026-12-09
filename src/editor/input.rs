//! The pointer and keys on the canvas, for one frame: what the canvas's
//! tools read to know where the pointer is and what it's doing.
//!
//! Made once a frame by the window from what it knows of the pointer and
//! keys (the studio reads egui's; a native app its own touches and
//! clicks), so the tools never ask a window themselves.
//! Its questions are named as egui's `Response` names them, and mean the
//! same. Positions are on the screen, in the window's points, as the
//! canvas's [`View`](super::view::View) takes them; its plain math types
//! (`emath`) carry no UI with them.

use epaint::emath::{Pos2, Rect, Vec2};

/// A pointer's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
}

impl Button {
    pub const ALL: [Button; 3] = [Button::Primary, Button::Secondary, Button::Middle];

    pub fn at(self) -> usize {
        self as usize
    }
}

/// The modifier keys held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    /// Option on a Mac.
    pub alt: bool,
    /// ⌘ on a Mac, Ctrl elsewhere.
    pub command: bool,
    pub ctrl: bool,
}

/// Each button's state on the canvas, this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct PerButton {
    pub clicked: bool,
    pub double_clicked: bool,
    pub triple_clicked: bool,
    pub drag_started: bool,
    pub dragged: bool,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
}

/// The pointer on the canvas this frame.
#[derive(Clone, Debug)]
pub struct CanvasInput {
    /// The canvas, on the screen.
    pub rect: Rect,
    pub hovered: bool,
    pub hover: Option<Pos2>,
    pub at: Option<Pos2>,
    /// Where the button now down went down, wherever that was.
    pub press_origin: Option<Pos2>,
    /// When it went down (seconds, the window's clock).
    pub press_start_time: Option<f64>,
    /// Where the pointer was last seen, on the canvas or not.
    pub latest: Option<Pos2>,
    /// Over the canvas or not: where the pointer is now.
    pub pointer: Option<Pos2>,
    /// Over the canvas or not: where the pointer is while a button is
    /// down or has just come up (egui's pointer `interact_pos`).
    pub interact: Option<Pos2>,
    /// A press is far enough along to be a drag rather than a click.
    pub decidedly_dragging: bool,
    pub down_on: bool,
    pub fake_click: bool,
    pub long_touched: bool,
    pub buttons: [PerButton; 3],
    /// A drag began, goes on, or ended (by whatever button).
    pub drag_started: bool,
    pub dragged: bool,
    pub drag_stopped: bool,
    pub drag_delta: Vec2,
    /// The modifier keys held.
    pub mods: Mods,
    /// Space is held (with a tool, a pan), and Escape was pressed.
    pub space_held: bool,
    pub escape: bool,
    /// A text field has the keyboard: keys are typing, not gestures.
    pub keyboard_taken: bool,
    /// Scrolled this frame (points), and pinched (a factor, 1 for none).
    pub scroll: Vec2,
    pub zoom: f32,
    /// The scrolling this frame came from a mouse's wheel (true) or a
    /// trackpad (false), if there was any.
    pub wheel: Option<bool>,
    /// The window's clock (seconds).
    pub time: f64,
}

impl CanvasInput {
    /// Nothing happening over `rect`: no pointer, no buttons, no keys.
    pub fn idle(rect: Rect) -> Self {
        CanvasInput {
            rect,
            hovered: false,
            hover: None,
            at: None,
            press_origin: None,
            press_start_time: None,
            latest: None,
            pointer: None,
            interact: None,
            decidedly_dragging: false,
            down_on: false,
            fake_click: false,
            long_touched: false,
            buttons: Default::default(),
            drag_started: false,
            dragged: false,
            drag_stopped: false,
            drag_delta: Vec2::ZERO,
            mods: Mods::default(),
            space_held: false,
            escape: false,
            keyboard_taken: false,
            scroll: Vec2::ZERO,
            zoom: 1.0,
            wheel: None,
            time: 0.0,
        }
    }

    /// The pointer is over the canvas (and nothing above it).
    pub fn hovered(&self) -> bool {
        self.hovered
    }

    /// Where the pointer is over the canvas, if it is.
    pub fn hover_pos(&self) -> Option<Pos2> {
        self.hover
    }

    /// Where the pointer is while it presses, drags, or has just clicked
    /// or let go on the canvas.
    pub fn interact_pointer_pos(&self) -> Option<Pos2> {
        self.at
    }

    /// A button went down on the canvas and is still down.
    pub fn is_pointer_button_down_on(&self) -> bool {
        self.down_on
    }

    /// A click (the primary button's, or a tap).
    pub fn clicked(&self) -> bool {
        self.fake_click || self.clicked_by(Button::Primary)
    }

    pub fn clicked_by(&self, b: Button) -> bool {
        self.buttons[b.at()].clicked
    }

    /// A right-click, or a long touch.
    pub fn secondary_clicked(&self) -> bool {
        self.long_touched || self.clicked_by(Button::Secondary)
    }

    pub fn double_clicked(&self) -> bool {
        self.buttons[Button::Primary.at()].double_clicked
    }

    pub fn triple_clicked(&self) -> bool {
        self.buttons[Button::Primary.at()].triple_clicked
    }

    /// A drag began on the canvas this frame (any button).
    pub fn drag_started(&self) -> bool {
        self.drag_started
    }

    pub fn drag_started_by(&self, b: Button) -> bool {
        self.buttons[b.at()].drag_started
    }

    /// A drag that began on the canvas is going on (any button).
    pub fn dragged(&self) -> bool {
        self.dragged
    }

    pub fn dragged_by(&self, b: Button) -> bool {
        self.buttons[b.at()].dragged
    }

    /// A drag that began on the canvas ended this frame.
    pub fn drag_stopped(&self) -> bool {
        self.drag_stopped
    }

    /// How far the pointer moved this frame while dragging.
    pub fn drag_delta(&self) -> Vec2 {
        self.drag_delta
    }

    /// The button is down, wherever it went down.
    pub fn button_down(&self, b: Button) -> bool {
        self.buttons[b.at()].down
    }

    pub fn primary_down(&self) -> bool {
        self.button_down(Button::Primary)
    }

    /// The button went down this frame.
    pub fn button_pressed(&self, b: Button) -> bool {
        self.buttons[b.at()].pressed
    }

    pub fn primary_pressed(&self) -> bool {
        self.button_pressed(Button::Primary)
    }

    /// The button came up this frame.
    pub fn button_released(&self, b: Button) -> bool {
        self.buttons[b.at()].released
    }

    pub fn primary_released(&self) -> bool {
        self.button_released(Button::Primary)
    }

    pub fn any_released(&self) -> bool {
        Button::ALL.iter().any(|&b| self.button_released(b))
    }
}
