//! The canvas's pointer and keys, read from egui once a frame into the
//! editor's [`CanvasInput`] (see `zigzag::editor::input`).

pub use zigzag::editor::input::{Button, CanvasInput, Mods, PerButton};

/// The canvas's pointer this frame, from its egui response.
pub fn read(resp: &eframe::egui::Response, ctx: &eframe::egui::Context) -> CanvasInput {
    use eframe::egui::PointerButton as Pb;
    let egui_button = |b: Button| match b {
        Button::Primary => Pb::Primary,
        Button::Secondary => Pb::Secondary,
        Button::Middle => Pb::Middle,
    };
    // (Each of `resp`'s answers reads the input itself: not from
    // inside `ctx.input`, which would take its lock twice.)
    let mut buttons = [PerButton::default(); 3];
    for b in Button::ALL {
        let e = egui_button(b);
        let (down, pressed, released) = ctx.input(|i| {
            (
                i.pointer.button_down(e),
                i.pointer.button_pressed(e),
                i.pointer.button_released(e),
            )
        });
        buttons[b.at()] = PerButton {
            clicked: resp.clicked_by(e),
            double_clicked: resp.double_clicked_by(e),
            triple_clicked: resp.triple_clicked_by(e),
            drag_started: resp.drag_started_by(e),
            dragged: resp.dragged_by(e),
            down,
            pressed,
            released,
        };
    }
    let keyboard_taken = ctx.egui_wants_keyboard_input();
    let mut read = CanvasInput::idle(resp.rect);
    ctx.input(|i| {
        read.press_origin = i.pointer.press_origin();
        read.press_start_time = i.pointer.press_start_time();
        read.latest = i.pointer.latest_pos();
        read.pointer = i.pointer.hover_pos();
        read.interact = i.pointer.interact_pos();
        read.decidedly_dragging = i.pointer.is_decidedly_dragging();
        read.mods = Mods {
            shift: i.modifiers.shift,
            alt: i.modifiers.alt,
            command: i.modifiers.command,
            ctrl: i.modifiers.ctrl,
        };
        read.space_held = i.key_down(eframe::egui::Key::Space);
        read.escape = i.key_pressed(eframe::egui::Key::Escape);
        read.scroll = i.smooth_scroll_delta;
        read.zoom = i.zoom_delta();
        for e in &i.events {
            if let eframe::egui::Event::MouseWheel { unit, .. } = e {
                read.wheel = Some(!matches!(unit, eframe::egui::MouseWheelUnit::Point));
            }
        }
        read.time = i.time;
    });
    CanvasInput {
        keyboard_taken,
        hovered: resp.hovered(),
        hover: resp.hover_pos(),
        at: resp.interact_pointer_pos(),
        down_on: resp.is_pointer_button_down_on(),
        fake_click: resp.clicked() && !resp.clicked_by(Pb::Primary),
        long_touched: resp.long_touched(),
        buttons,
        drag_started: resp.drag_started(),
        dragged: resp.dragged(),
        drag_stopped: resp.drag_stopped(),
        drag_delta: resp.drag_delta(),
        ..read
    }
}
