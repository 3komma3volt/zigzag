//! Dialogs, after VectorCraft's: no title bar, a heading in the window's
//! top band, dimmed body text, and one row of buttons at the bottom right
//! (the default in the accent color, the others quiet; a destructive
//! choice like Don't Save set apart to the left of Cancel). Every modal
//! dialog in the studio is drawn with these, so they all look alike.

use crate::theme::{pal_ui, space};
use eframe::egui::{self, Color32, CornerRadius, Response, Sense, Vec2};

/// Inside the dialog's frame.
const MARGIN: i8 = 22;
/// Between the heading and the body, and the body and the buttons: the
/// same, so the dialog's three parts sit evenly.
const GAP_BELOW_HEADING: f32 = 16.0;
const GAP_ABOVE_BUTTONS: f32 = 16.0;
/// Buttons: height, least width, corner radius, label size.
pub const BUTTON_H: f32 = 28.0;
const BUTTON_MIN_W: f32 = 72.0;
const BUTTON_RADIUS: u8 = 6;
const BUTTON_TEXT: f32 = 13.0;
/// Between buttons.
const BUTTON_GAP: f32 = space::S;
/// How wide a dialog's text may run before it wraps.
pub const MAX_W: f32 = 420.0;
pub const MIN_W: f32 = 320.0;

/// Where a dialog opens.
#[derive(Clone, Copy)]
pub enum Place {
    /// The middle of the window, the rest of the app dimmed: a question
    /// that has to be answered (Save Changes).
    Center,
    /// Near the top, nothing dimmed: a tool with a live preview on the
    /// canvas that you want to see (Round Corners, Simplify).
    Top,
    /// At the top left, over the left dock and beside the tool strip, with
    /// no dimming: for a dialog too big to sit over the design it previews
    /// on.
    TopLeft,
}

/// Where a place is in the window: the corner or edge it's measured from,
/// how far from it, and whether the rest of the app dims behind.
fn place_at(place: Place) -> (egui::Align2, Vec2, bool) {
    match place {
        Place::Center => (egui::Align2::CENTER_CENTER, Vec2::ZERO, true),
        Place::Top => (egui::Align2::CENTER_TOP, Vec2::new(0.0, 90.0), false),
        Place::TopLeft => (egui::Align2::LEFT_TOP, Vec2::new(56.0, 64.0), false),
    }
}

/// A modal dialog with the studio's look; `add` draws its contents (start
/// with [`heading`]).
pub fn show<R>(
    ctx: &egui::Context,
    id: egui::Id,
    place: Place,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    show_with(ctx, id, place, MARGIN, |ui| {
        ui.set_min_width(MIN_W);
        ui.set_max_width(MAX_W);
        add(ui)
    })
}

/// [`show`] for a dialog that sets its own width, with `margin` inside its
/// frame.
///
/// A dialog can be dragged, by its heading or anywhere that isn't a
/// control, off whatever it's covering (a tool's dialog opens over the
/// design it changes); it's kept inside the window, and opens where it was
/// left for as long as the app runs.
pub fn show_with<R>(
    ctx: &egui::Context,
    id: egui::Id,
    place: Place,
    margin: i8,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    let p = crate::theme::pal(ctx);
    let frame = egui::Frame::window(&ctx.global_style())
        .fill(p.toolbar)
        .stroke(egui::Stroke::new(1.0, p.separator))
        .corner_radius(CornerRadius::same(12))
        // (The margin is inside what's dragged, below.)
        .inner_margin(egui::Margin::ZERO);
    let (align, at, dim) = place_at(place);
    let moved_id = id.with("dialog-moved");
    let moved: Vec2 = ctx.data(|d| d.get_temp(moved_id)).unwrap_or_default();
    // (An area that's anchored stays where it's put, so where it's put is
    // the dialog's place and how far it's been dragged from it.)
    let mut modal = egui::Modal::new(id)
        .frame(frame)
        .area(egui::Modal::default_area(id).anchor(align, at + moved));
    if !dim {
        modal = modal.backdrop_color(Color32::TRANSPARENT);
    }
    let mut dragged = None;
    let shown = modal.show(ctx, |ui| {
        // The whole dialog, margin and all, takes the drag; the controls
        // drawn on it take theirs first.
        let all = ui.scope_builder(egui::UiBuilder::new().sense(Sense::drag()), |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::same(margin))
                .show(ui, add)
                .inner
        });
        if all.response.dragged_by(egui::PointerButton::Primary) {
            dragged = Some(all.response.drag_delta());
        }
        all.inner
    });
    if let Some(by) = dragged {
        // No further than the window's edges (where it's drawn is kept
        // inside them anyway; this keeps what's remembered the same, so a
        // drag back takes hold at once).
        let screen = ctx.content_rect();
        let size = shown.response.rect.size();
        let home = align.align_size_within_rect(size, screen).min + at;
        let least = screen.min - home;
        let most = screen.max - size - home;
        let to = (moved + by).min(most).max(least);
        ctx.data_mut(|d| d.insert_temp(moved_id, to));
    }
    shown
}

/// Where a titled window opens: `offset` from the `align` corner or edge
/// of the app's window. From there it's dragged like any dialog, and it
/// opens where it was left for as long as the app runs.
pub fn opens<'a>(
    window: egui::Window<'a>,
    ctx: &egui::Context,
    align: egui::Align2,
    offset: Vec2,
) -> egui::Window<'a> {
    window
        .pivot(align)
        .default_pos(align.pos_in_rect(&ctx.content_rect()) + offset)
}

/// The dialog's heading (wraps when long).
pub fn heading(ui: &mut egui::Ui, text: &str) {
    let p = pal_ui(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .font(crate::theme::semibold(15.0))
                .color(p.text),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(GAP_BELOW_HEADING - ui.spacing().item_spacing.y);
}

/// A line of explanation under the heading, dimmed.
pub fn body(ui: &mut egui::Ui, text: &str) {
    let p = pal_ui(ui);
    ui.add(egui::Label::new(egui::RichText::new(text).size(13.0).color(p.secondary)).wrap());
}

/// The row of buttons along the bottom, right to left: add the default
/// button first, then Cancel, then any set apart with [`apart`].
pub fn buttons<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space(GAP_ABOVE_BUTTONS - ui.spacing().item_spacing.y);
    // As wide as what's above it and as tall as the buttons (a right-to-left
    // layout would otherwise take all the room there is, and the dialog
    // could never be narrower than its widest allowed size).
    let row = Vec2::new(ui.min_rect().width().max(MIN_W), BUTTON_H);
    ui.allocate_ui_with_layout(
        row,
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = BUTTON_GAP;
            add(ui)
        },
    )
    .inner
}

/// A button (or a few) set apart from the rest, at the row's other end:
/// the one that isn't an answer to the question so much as a way out of
/// it (Don't Save, Reset, Show Log). Call it last, inside [`buttons`].
pub fn apart<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // (Whatever room is left of the buttons already there, filled from
    // its left edge.)
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = BUTTON_GAP;
        add(ui)
    })
    .inner
}

/// The default button (Enter): the accent color.
pub fn primary(ui: &mut egui::Ui, label: &str, enabled: bool) -> Response {
    let p = pal_ui(ui);
    let fg = if enabled { Color32::WHITE } else { p.tertiary };
    let (rect, resp, galley) = allocate(ui, label, fg, enabled);
    let bg = match (enabled, resp.hovered(), resp.is_pointer_button_down_on()) {
        (false, ..) => p.control,
        (true, _, true) => p.accent.gamma_multiply(0.8),
        (true, true, false) => p.accent.gamma_multiply(1.1),
        (true, false, false) => p.accent,
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), bg);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    resp
}

/// Any other button: filled quietly, no border.
pub fn secondary(ui: &mut egui::Ui, label: &str) -> Response {
    let p = pal_ui(ui);
    let (rect, resp, galley) = allocate(ui, label, p.text, true);
    let r = CornerRadius::same(BUTTON_RADIUS);
    ui.painter().rect_filled(rect, r, p.control);
    if resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, r, p.pressed);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, r, p.hover);
    }
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

fn allocate(
    ui: &mut egui::Ui,
    label: &str,
    color: Color32,
    enabled: bool,
) -> (egui::Rect, Response, std::sync::Arc<egui::Galley>) {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(BUTTON_TEXT),
        color,
    );
    let w = (galley.size().x + 32.0).max(BUTTON_MIN_W);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, BUTTON_H), sense);
    (rect, resp, galley)
}

#[cfg(test)]
mod tests {
    use crate::app::Studio;
    use eframe::egui::{self, Pos2, Vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn drag(h: &mut Harness<'_, Studio>, from: Pos2, to: Pos2) {
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=4 {
            h.hover_at(from + (to - from) * (k as f32 / 4.0));
            h.run_steps(1);
        }
        h.drop_at(to);
        h.run_steps(3);
    }

    /// A dialog opens over the design; dragged by its heading it goes where
    /// it's put, no further than the window's edge, and opens there again.
    #[test]
    fn a_dialog_is_dragged_by_its_heading_and_opens_where_it_was_left() {
        let size = Vec2::new(1200.0, 800.0);
        let mut h = Harness::builder()
            .with_size(size)
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(None, None));
        h.run_steps(2);
        h.state_mut().run_action(crate::commands::Action::ContactSupport);
        h.run_steps(3);
        let at = |h: &Harness<'_, Studio>| h.get_by_label("Contact Support").rect();
        let home = at(&h);
        let by = Vec2::new(-180.0, 60.0);
        drag(&mut h, home.center(), home.center() + by);
        let moved = at(&h);
        assert!((moved.min - home.min - by).length() < 2.0, "{home:?} -> {moved:?}");
        // What's on it still works where it is now.
        h.get_by_label("Message").type_text("Still here.");
        h.run_steps(2);
        assert_eq!(h.state().support.message, "Still here.");
        // Closed and opened again: where it was left.
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(!h.state().support.open);
        h.state_mut().run_action(crate::commands::Action::ContactSupport);
        h.run_steps(3);
        assert!((at(&h).min - moved.min).length() < 2.0, "{moved:?} -> {:?}", at(&h));
        // Thrown at a corner, all of it stays in the window…
        let from = at(&h).center();
        drag(&mut h, from, from + Vec2::new(3000.0, 3000.0));
        let screen = egui::Rect::from_min_size(Pos2::ZERO, size);
        let send = h.get_by_label("Send").rect();
        assert!(screen.contains_rect(send), "{send:?}");
        // …and a drag back takes hold at once (it isn't remembered as
        // further out than it went).
        let from = at(&h);
        drag(&mut h, from.center(), from.center() - Vec2::new(100.0, 100.0));
        assert!((from.min - at(&h).min - Vec2::new(100.0, 100.0)).length() < 2.0, "{from:?} -> {:?}", at(&h));
    }
}
