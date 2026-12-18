//! Tool groups, Illustrator-style. A slot in the tool strip holds a group
//! (Direct Selection's: with the Lasso; the Pen's: Pen, Curvature, Satin Column, Add
//! Anchor Point, Delete Anchor Point, Anchor Point; the Brush's: Brush,
//! Blob Brush, Smooth, Path Eraser, Join; the shapes'; the Shape Builder's:
//! with the Eraser, the Scissors and the Knife; the Eyedropper's: with Measure; Type's: with Type on a
//! Path), showing the one last used. Press and hold it, or right-click,
//! for the flyout: each tool with its icon and key, a square beside the one
//! in the slot; release or click on one to take it. Option-click the slot to
//! step through the group. The strip at the flyout's right edge tears the
//! group off into a small floating toolbar of its own.

use crate::app::{Studio, Tool};
pub use zigzag::editor::tools::strip::*;
use crate::icons::{self, Icon};
use crate::theme::pal_ui;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use zigzag::i18n::{tr, trc};
use zigzag::tr;

/// One tool in a group's flyout.
struct Item {
    icon: Icon,
    /// Its name, "Pen Tool", and its label on a button, "Pen".
    name: String,
    label: &'static str,
    key: String,
    /// The one the slot shows.
    in_slot: bool,
    /// The tool in use.
    active: bool,
}

/// The open flyout and the torn-off toolbars.
#[derive(Default)]
pub struct Flyouts {
    /// The group whose flyout is open, where (its top left), and whether it
    /// was opened by holding the button down (then releasing on an item takes it).
    open: Option<(Group, Pos2, bool)>,
    /// Torn-off groups and where they float (top left).
    pub torn: Vec<(Group, Pos2)>,
}

/// How long the button is held before its flyout opens (seconds).
const HOLD: f64 = 0.35;

impl Studio {
    fn group_items(&self, g: Group) -> Vec<Item> {
        let in_slot = slot_tool(&self.ws.view_tools, g);
        match g {
            Group::Shape => crate::shapes::KINDS
                .iter()
                .map(|&k| Item {
                    icon: k.icon(),
                    // (`ShapeKind::name` is also a key: translated here.)
                    name: tr!("{tool} Tool", tool = tr(k.name())),
                    label: tr(k.name()),
                    key: self.shortcut_label(crate::shortcuts::Target::Shape(k)),
                    in_slot: self.ws.shapes.kind == k,
                    active: self.ws.tool == Tool::Shape && self.ws.shapes.kind == k,
                })
                .collect(),
            _ => g
                .tools()
                .iter()
                .map(|&(t, name, _, icon)| Item {
                    icon,
                    name: tr!("{tool} Tool", tool = trc("tool", name)),
                    label: trc("tool", name),
                    key: self.shortcut_label(crate::shortcuts::Target::Action(
                        crate::commands::Action::Tool(t),
                    )),
                    in_slot: in_slot == t,
                    active: self.ws.tool == t,
                })
                .collect(),
        }
    }

    /// Take tool `k` of group `g`.
    fn choose(&mut self, g: Group, k: usize) {
        match g {
            Group::Shape => {
                self.ws.shapes.kind = crate::shapes::KINDS[k];
                self.set_tool(Tool::Shape);
            }
            _ => self.set_tool(g.tools()[k].0),
        }
    }

    /// How tool `t` is reached in the tool strip, for a lesson: the name
    /// of the button to press, and, where its group's slot shows another
    /// of the group, its row in the flyout that button opens.
    pub(crate) fn tool_route(&self, t: Tool) -> Option<(String, Option<String>)> {
        if let Some(g) = Group::of(t) {
            let items = self.group_items(g);
            let k = g.tools().iter().position(|e| e.0 == t)?;
            let slot = items.iter().find(|i| i.in_slot)?;
            let row = (!items[k].in_slot).then(|| items[k].name.clone());
            return Some((slot.label.to_string(), row));
        }
        match t {
            Tool::Shape => {
                let items = self.group_items(Group::Shape);
                items.iter().find(|i| i.in_slot).map(|i| (i.label.to_string(), None))
            }
            Tool::Rotate => Some((trc("tool", "Rotate").to_string(), None)),
            _ => crate::commands::TOOLS
                .iter()
                .find(|x| x.0 == t)
                .map(|x| (self.strip_label(t, x.1).to_string(), None)),
        }
    }

    /// The same for one of the Shapes tool's shapes: the slot's button
    /// (named for the shape it shows), and the shape's row in its flyout
    /// where the slot shows another.
    pub(crate) fn shape_route(&self, kind: crate::shapes::ShapeKind) -> Option<(String, Option<String>)> {
        let items = self.group_items(Group::Shape);
        let k = crate::shapes::KINDS.iter().position(|x| *x == kind)?;
        let slot = items.iter().find(|i| i.in_slot)?;
        let row = (!items[k].in_slot).then(|| items[k].name.clone());
        Some((slot.label.to_string(), row))
    }

    /// A group's slot in the tool strip: the tool it shows, a small
    /// triangle for the group behind it, and the ways to reach the rest.
    pub fn group_button(&mut self, ui: &mut egui::Ui, g: Group) {
        let p = pal_ui(ui);
        let items = self.group_items(g);
        let k = items.iter().position(|i| i.in_slot).unwrap_or(0);
        let item = &items[k];
        let label = item.label;
        let tip = if item.key.is_empty() {
            tr!("{tool} · hold or right-click for the group", tool = label)
        } else {
            tr!(
                "{tool} ({key}) · hold or right-click for the group",
                tool = label,
                key = &item.key
            )
        };
        let r = crate::theme::icon_control(ui, item.icon, label, item.active, 30.0).on_hover_text(tip);
        // Illustrator's mark for a tool group: a small triangle at the corner.
        let c = r.rect.right_bottom() + Vec2::new(-4.0, -4.0);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![c, c + Vec2::new(-4.0, 0.0), c + Vec2::new(0.0, -4.0)],
            p.secondary,
            Stroke::NONE,
        ));
        let at = Pos2::new(r.rect.right() + 6.0, r.rect.top() - 4.0);
        let alt = ui.input(|i| i.modifiers.alt);
        let open_here = self.flyouts.open.is_some_and(|(o, _, _)| o == g);
        if r.secondary_clicked() {
            self.flyouts.open = if open_here {
                None
            } else {
                Some((g, at, false))
            };
        } else if r.clicked() && !open_here {
            if alt {
                // Option-click: the next tool in the group.
                self.choose(g, (k + 1) % items.len());
            } else {
                self.choose(g, k);
            }
        }
        // Held down: the flyout opens under the pointer, to slide onto a tool.
        if r.is_pointer_button_down_on() && !open_here {
            let held = ui.input(|i| i.pointer.press_start_time().map(|t| i.time - t));
            match held {
                Some(h) if h >= HOLD => self.flyouts.open = Some((g, at, true)),
                Some(_) => ui.ctx().request_repaint(),
                None => {}
            }
        }
        if self.flyouts.open.is_some_and(|(o, _, _)| o == g) {
            self.flyout(ui.ctx(), g, r.rect, &items);
        }
    }

    /// The open flyout beside its button.
    fn flyout(&mut self, ctx: &egui::Context, g: Group, button: Rect, items: &[Item]) {
        let Some((_, at, by_hold)) = self.flyouts.open else {
            return;
        };
        let mut chosen = None;
        let mut tear = false;
        const ROW: f32 = 28.0;
        const STRIP: f32 = 14.0;
        let released = ctx.input(|i| i.pointer.primary_released());
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let area = egui::Area::new(egui::Id::unique(("tool-flyout", g as u8)))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .show(ctx, |ui| {
                let p = pal_ui(ui);
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(4))
                    .corner_radius(6)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            // The tools, one a row.
                            let rows = ui
                                .vertical(|ui| {
                                    for (k, it) in items.iter().enumerate() {
                                        let (r, resp) = ui.allocate_exact_size(
                                            Vec2::new(250.0, ROW),
                                            Sense::click(),
                                        );
                                        resp.widget_info(|| {
                                            egui::WidgetInfo::selected(
                                                egui::Role::MenuItem,
                                                true,
                                                it.in_slot,
                                                &it.name,
                                            )
                                        });
                                        let over = pointer.is_some_and(|q| r.contains(q));
                                        if over {
                                            ui.painter().rect_filled(r, 4.0, p.accent);
                                        }
                                        let ink = if over {
                                            Color32::WHITE
                                        } else if it.active {
                                            p.accent
                                        } else {
                                            p.text
                                        };
                                        // The square beside the one in the slot.
                                        if it.in_slot {
                                            ui.painter().rect_filled(
                                                Rect::from_center_size(
                                                    Pos2::new(r.left() + 10.0, r.center().y),
                                                    Vec2::splat(5.0),
                                                ),
                                                0.0,
                                                if over { Color32::WHITE } else { p.secondary },
                                            );
                                        }
                                        icons::paint(
                                            ui.painter(),
                                            Rect::from_center_size(
                                                Pos2::new(r.left() + 32.0, r.center().y),
                                                Vec2::splat(16.0),
                                            ),
                                            it.icon,
                                            ink,
                                        );
                                        let mut name_end = r.right() - 8.0;
                                        if !it.key.is_empty() {
                                            let k = ui.painter().text(
                                                Pos2::new(r.right() - 8.0, r.center().y),
                                                egui::Align2::RIGHT_CENTER,
                                                format!("({})", it.key),
                                                egui::FontId::proportional(12.5),
                                                ink,
                                            );
                                            name_end = k.left() - 8.0;
                                        }
                                        let cut = row_name(
                                            ui.painter(),
                                            Pos2::new(r.left() + 50.0, r.center().y),
                                            &it.name,
                                            name_end,
                                            ink,
                                        );
                                        let resp =
                                            if cut { resp.on_hover_text(&it.name) } else { resp };
                                        // Clicked, or (held open) the button let go over it.
                                        if resp.clicked() || (by_hold && released && over) {
                                            chosen = Some(k);
                                        }
                                    }
                                })
                                .response
                                .rect;
                            // The tear-off strip down the right edge.
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(STRIP, rows.height()),
                                Sense::click(),
                            );
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Tear Off"))
                            });
                            let over = pointer.is_some_and(|q| r.contains(q));
                            ui.painter().rect_filled(
                                r.shrink2(Vec2::new(1.0, 0.0)),
                                3.0,
                                if over { p.hover } else { p.header },
                            );
                            let c = r.center();
                            ui.painter().add(egui::Shape::convex_polygon(
                                vec![
                                    c + Vec2::new(-2.0, -4.0),
                                    c + Vec2::new(3.0, 0.0),
                                    c + Vec2::new(-2.0, 4.0),
                                ],
                                if over { p.text } else { p.secondary },
                                Stroke::NONE,
                            ));
                            if resp
                                .on_hover_text(tr("Tear off: the group as a toolbar of its own"))
                                .clicked()
                                || (by_hold && released && over)
                            {
                                tear = true;
                            }
                        });
                    });
            });
        let rect = area.response.rect;
        if let Some(k) = chosen {
            self.choose(g, k);
            self.flyouts.open = None;
        } else if tear {
            if !self.flyouts.torn.iter().any(|(t, _)| *t == g) {
                self.flyouts
                    .torn
                    .push((g, rect.right_top() + Vec2::new(8.0, 0.0)));
            }
            self.flyouts.open = None;
        } else {
            // Let go anywhere else (when held open), a click outside, or Esc closes it.
            let outside_press = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|q| !rect.contains(q) && !button.contains(q))
            });
            let let_go_outside = by_hold
                && released
                && pointer.is_some_and(|q| !rect.contains(q) && !button.contains(q));
            let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            if outside_press || let_go_outside || esc {
                self.flyouts.open = None;
            } else if by_hold && released {
                // Let go on the button itself: it stays open to click in.
                self.flyouts.open = Some((g, at, false));
            }
        }
    }

    /// The torn-off groups: small floating toolbars, dragged by their top
    /// bar, closed with ×.
    pub fn torn_toolbars(&mut self, ctx: &egui::Context) {
        let mut close = None;
        let mut take = None;
        for (n, &(g, at)) in self.flyouts.torn.clone().iter().enumerate() {
            let items = self.group_items(g);
            let area = egui::Area::new(egui::Id::unique(("torn-toolbar", g as u8)))
                .order(egui::Order::Middle)
                .fixed_pos(at)
                .constrain(true)
                .show(ctx, |ui| {
                    let p = pal_ui(ui);
                    egui::Frame::popup(ui.style())
                        .inner_margin(egui::Margin::same(3))
                        .corner_radius(6)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
                            let w = items.len() as f32 * 32.0 - 2.0;
                            // The bar to drag it by, and × to put it away.
                            let (bar, resp) =
                                ui.allocate_exact_size(Vec2::new(w, 12.0), Sense::click_and_drag());
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, g.title())
                            });
                            if resp.hovered() || resp.dragged() {
                                ui.painter().rect_filled(bar, 3.0, p.hover);
                            }
                            crate::icons::grip_dots(
                                ui.painter(),
                                bar.center(),
                                false,
                                if resp.hovered() || resp.dragged() {
                                    p.secondary
                                } else {
                                    p.tertiary
                                },
                            );
                            if resp.dragged() {
                                let d = resp.drag_delta();
                                if let Some(t) = self.flyouts.torn.get_mut(n) {
                                    t.1 += d;
                                }
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            } else if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                            }
                            let x = Rect::from_center_size(
                                Pos2::new(bar.right() - 7.0, bar.center().y),
                                Vec2::splat(10.0),
                            );
                            let xr = ui.interact(
                                x,
                                ui.make_persistent_id(("torn-close", g as u8)),
                                Sense::click(),
                            );
                            xr.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    tr!("Close {group}", group = g.title()),
                                )
                            });
                            icons::paint(
                                ui.painter(),
                                x.shrink(1.5),
                                Icon::Close,
                                if xr.hovered() { p.text } else { p.tertiary },
                            );
                            if xr.clicked() {
                                close = Some(n);
                            }
                            ui.horizontal(|ui| {
                                for (k, it) in items.iter().enumerate() {
                                    let label = it.label;
                                    let tip = if it.key.is_empty() {
                                        it.name.clone()
                                    } else {
                                        format!("{} ({})", it.name, it.key)
                                    };
                                    if crate::theme::icon_control(ui, it.icon, label, it.active, 30.0)
                                        .on_hover_text(tip)
                                        .clicked()
                                    {
                                        take = Some((g, k));
                                    }
                                }
                            });
                        });
                });
            let _ = area;
        }
        if let Some(n) = close {
            self.flyouts.torn.remove(n);
        }
        if let Some((g, k)) = take {
            self.choose(g, k);
        }
    }
}

/// How wide menu rows are.
pub const MENU_W: f32 = 250.0;

/// What a menu row shows at its left.
#[derive(Clone, Copy)]
pub enum RowIcon {
    None,
    Icon(Icon),
    /// A stitch type's own icon.
    Kind(zigzag::params::Kind),
    Brush(zigzag::stitch::satin::SatinBrush),
    /// What the thread does after an object, as the layers' rows show it.
    Mark(crate::dock::Mark),
    FillStyle(zigzag::stitch::fill::Texture),
}

pub fn menu_icon(icon: crate::tool_options::MenuIcon) -> RowIcon {
    use crate::tool_options::MenuIcon;
    match icon {
        MenuIcon::Kind(k) => RowIcon::Kind(k),
        MenuIcon::Brush(b) => RowIcon::Brush(b),
    }
}

impl RowIcon {
    pub fn paint(self, painter: &egui::Painter, r: Rect, ink: Color32) {
        use zigzag::stitch::satin::SatinBrush;
        match self {
            Self::None => {}
            Self::Icon(i) => icons::paint(painter, r, i, ink),
            Self::Kind(k) => crate::widgets::draw_kind_icon(painter, r, k, ink),
            Self::Mark(m) => crate::dock::paint_mark(painter, r, m, ink),
            Self::FillStyle(t) => crate::dock::paint_fill_style(painter, r, t, ink),
            Self::Brush(b) => {
                let at = r.center();
                let size = r.width() * 0.41;
                match b {
                    SatinBrush::Round => {
                        painter.circle_filled(at, size * 0.82, ink);
                    }
                    SatinBrush::Oval => {
                        painter.add(egui::Shape::ellipse_filled(at, Vec2::new(size, size * 0.68), ink));
                    }
                    SatinBrush::Flat => {
                        let v = Vec2::new(size * 0.68, -size * 0.68);
                        painter.line_segment([at - v, at + v], egui::Stroke::new(size * 0.8, ink));
                    }
                    SatinBrush::Tapered => {
                        painter.add(zigzag::editor::tools::brush::brush_preview(
                            b,
                            &[r.left_center(), r.right_center()],
                            size,
                            ink,
                        ));
                    }
                }
            }
        }
    }
}

/// One row of a menu, in the tool flyouts' style: an icon, the name, its key
/// at the right, a small square beside the current choice; the row under
/// the pointer fills blue with white text. (Right-click menus, the task
/// bar's menus.)
pub fn menu_row(
    ui: &mut egui::Ui,
    icon: RowIcon,
    label: &str,
    key: &str,
    current: bool,
    enabled: bool,
) -> egui::Response {
    menu_row_told(ui, icon, label, key, current, enabled, "")
}

/// A [`menu_row`] that says `tip` when it's pointed at. (Given here, not
/// added to the row after: a row whose name is cut short says its name
/// too, and a control never shows two tips at once.)
pub fn menu_row_told(
    ui: &mut egui::Ui,
    icon: RowIcon,
    label: &str,
    key: &str,
    current: bool,
    enabled: bool,
    tip: &str,
) -> egui::Response {
    let p = pal_ui(ui);
    // A menu as wide as its rows: they set it (a popup would let a row
    // take all the room it offers).
    let w = MENU_W.max(ui.min_rect().width());
    let (r, resp) = ui.allocate_exact_size(
        Vec2::new(w, 26.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::MenuItem, enabled, current, label));
    let over = enabled && resp.hovered();
    if over {
        ui.painter().rect_filled(r, 4.0, p.accent);
    }
    let ink = if !enabled {
        p.tertiary
    } else if over {
        Color32::WHITE
    } else {
        p.text
    };
    if current {
        ui.painter().rect_filled(
            Rect::from_center_size(Pos2::new(r.left() + 9.0, r.center().y), Vec2::splat(5.0)),
            0.0,
            if over { Color32::WHITE } else { p.secondary },
        );
    }
    let ir = Rect::from_center_size(Pos2::new(r.left() + 28.0, r.center().y), Vec2::splat(15.0));
    icon.paint(ui.painter(), ir, ink);
    let mut name_end = r.right() - 8.0;
    if let RowIcon::Brush(brush) = icon {
        let wave: Vec<_> = (0..=48)
            .map(|i| {
                let t = i as f32 / 48.0;
                Pos2::new(
                    name_end - 76.0 + 72.0 * t,
                    r.center().y - 6.0 * (t * std::f32::consts::TAU).sin(),
                )
            })
            .collect();
        ui.painter().add(zigzag::editor::tools::brush::brush_preview(
            brush, &wave, 6.5, ink,
        ));
        name_end -= 88.0;
    }
    if !key.is_empty() {
        let k = ui.painter().text(
            Pos2::new(r.right() - 8.0, r.center().y),
            egui::Align2::RIGHT_CENTER,
            key,
            egui::FontId::proportional(12.0),
            if over { Color32::WHITE } else { p.secondary },
        );
        name_end = k.left() - 8.0;
    }
    let cut = row_name(
        ui.painter(),
        Pos2::new(r.left() + 44.0, r.center().y),
        label,
        name_end,
        ink,
    );
    match (cut, tip.is_empty()) {
        (true, true) => resp.on_hover_text(label),
        (true, false) => resp.on_hover_text([label, tip].join("\n")),
        (false, false) => resp.on_hover_text(tip),
        (false, true) => resp,
    }
}

/// A menu row's name from `at` (its left, at the row's middle), shortened
/// with "…" where it would reach `end` (its key): a translation can be
/// longer than the row has room for. True if it was shortened.
fn row_name(painter: &egui::Painter, at: Pos2, text: &str, end: f32, ink: Color32) -> bool {
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.into(), egui::FontId::proportional(13.0), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((end - at.x).max(0.0));
    let galley = painter.layout_job(job);
    let top = at.y - galley.size().y / 2.0;
    let cut = galley.elided;
    painter.galley(Pos2::new(at.x, top), galley, ink);
    cut
}

/// A small heading over a group of menu rows.
pub fn menu_heading(ui: &mut egui::Ui, text: &str) {
    let p = pal_ui(ui);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(egui::RichText::new(text).size(11.0).color(p.secondary));
    });
}

/// A thin line between groups of menu rows.
pub fn menu_separator(ui: &mut egui::Ui) {
    let p = pal_ui(ui);
    let (r, _) = ui.allocate_exact_size(Vec2::new(MENU_W, 7.0), Sense::hover());
    ui.painter().hline(
        (r.left() + 6.0)..=(r.right() - 6.0),
        r.center().y,
        Stroke::new(1.0, p.separator),
    );
}

impl Studio {
    /// A menu row for action `a`: its name and shortcut from the command
    /// table, enabled as the action is. True when clicked (it has run).
    pub fn action_row(
        &mut self,
        ui: &mut egui::Ui,
        a: crate::commands::Action,
        label: &str,
        icon: RowIcon,
    ) -> bool {
        let key = crate::commands::all_actions()
            .iter()
            .find(|(x, _, _)| *x == a)
            .and_then(|&(_, _, sc)| self.shortcut_for_action(a, sc))
            .map(|sc| ui.ctx().format_shortcut(&sc.egui()))
            .unwrap_or_default();
        let current = self.action_checked(a).unwrap_or(false);
        if menu_row(ui, icon, label, &key, current, self.action_enabled(a)).clicked() {
            self.run_action(a);
            ui.close();
            return true;
        }
        false
    }
}
