//! The Threads panel: the design's threads, once each (edit one and every
//! object in that thread follows), and real thread charts to pick from.
//! (The threads in the order sewn are the Sequence panel's.)

pub use zigzag::editor::threads::*;
use crate::app::Studio;
use crate::theme::{caption, pal_ui};
use crate::widgets::fmt_int;
use eframe::egui::{self, Color32, Sense, Stroke, Vec2};
use zigzag::{i18n::tr, tr, trn};

/// The thread of what's selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelThread {
    /// Nothing is selected.
    None,
    /// One thread, whether one layer has it or all of several do.
    One([u8; 3]),
    /// Several layers in different threads.
    Mixed,
}

impl Studio {
    /// The one object the thread picker was opened for, if it wasn't
    /// opened for the selection (see `picker_for`): a shape's outline.
    pub fn picker_outline(&self) -> Option<usize> {
        self.picker?;
        let uid = self.picker_for?;
        let o = self.ed.doc.shapes.iter().position(|s| s.uid == uid)?;
        // (Still the outline of the one shape selected: not after the
        // selection moved on, or in another document.)
        match self.subjects()[..] {
            [shape] if self.outline_index(shape) == Some(o) => Some(o),
            _ => None,
        }
    }

    /// Open the thread picker at `at`: for the selection, or for the one
    /// object `outline` names (its uid).
    pub fn open_picker(&mut self, at: egui::Pos2, outline: Option<usize>) {
        self.picker = Some(at);
        self.picker_for = outline;
    }

    /// Close the thread picker.
    pub fn close_picker(&mut self) {
        self.picker = None;
        self.picker_for = None;
    }

    /// The objects the thread picker colors: the outline it was opened
    /// for, or the selection (but for an outline selected along with its
    /// shape, whose thread is its own).
    pub fn picker_targets(&self) -> Vec<usize> {
        match self.picker_outline() {
            Some(o) => vec![o],
            None => self.subjects(),
        }
    }

    /// The selection's thread: one color only when every selected layer
    /// has it (showing the first one's would say they all do).
    pub fn selection_thread(&self) -> SelThread {
        let mut colors = self
            .subjects()
            .into_iter()
            .filter_map(|i| self.ed.doc.shapes.get(i).map(|s| s.color));
        match colors.next() {
            None => SelThread::None,
            Some(c) if colors.all(|d| d == c) => SelThread::One(c),
            Some(_) => SelThread::Mixed,
        }
    }
}

/// A swatch for a selection in several threads: no color of its own, and
/// a question mark (as Illustrator's fill swatch has for mixed fills).
pub fn paint_mixed(painter: &egui::Painter, r: egui::Rect, rounding: f32, p: &crate::theme::Pal) {
    painter.rect_filled(r, rounding, p.control);
    painter.rect_stroke(
        r,
        rounding,
        Stroke::new(1.0, p.control_border),
        egui::StrokeKind::Inside,
    );
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        crate::theme::semibold((r.height() * 0.66).clamp(9.0, 22.0)),
        p.text,
    );
}

/// A swatch for none: empty, with a red slash.
pub fn paint_none(painter: &egui::Painter, r: egui::Rect, rounding: f32, p: &crate::theme::Pal) {
    painter.rect_stroke(r, rounding, Stroke::new(1.0, p.tertiary), egui::StrokeKind::Inside);
    painter.line_segment(
        [
            r.left_bottom() + Vec2::new(4.0, -4.0),
            r.right_top() + Vec2::new(-4.0, 4.0),
        ],
        Stroke::new(1.0, p.error),
    );
}

pub fn swatch(ui: &mut egui::Ui, c: [u8; 3], size: f32, selected: bool) -> egui::Response {
    let p = pal_ui(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let painter = ui.painter();
    painter.rect_filled(r, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
    let border = if selected {
        Stroke::new(2.0, p.accent)
    } else {
        Stroke::new(1.0, Color32::from_black_alpha(45))
    };
    painter.rect_stroke(r, 3.0, border, egui::StrokeKind::Inside);
    if resp.hovered() {
        painter.rect_stroke(
            r.expand(1.0),
            4.0,
            Stroke::new(1.5, p.text),
            egui::StrokeKind::Outside,
        );
    }
    resp
}

/// A section header that folds what's under it away: a chevron and its
/// title, the whole row clickable. Flips `open` when clicked.
pub fn disclosure(ui: &mut egui::Ui, title: &str, open: &mut bool) -> egui::Response {
    let p = pal_ui(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let chev = egui::Rect::from_center_size(egui::pos2(r.left() + 5.0, r.center().y), Vec2::splat(9.0));
    crate::icons::paint(
        ui.painter(),
        chev,
        if *open {
            crate::icons::Icon::ChevronDown
        } else {
            crate::icons::Icon::ChevronRight
        },
        p.secondary,
    );
    ui.painter().text(
        egui::pos2(r.left() + 16.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(12.0),
        if resp.hovered() { p.text } else { p.secondary },
    );
    if resp.clicked() {
        *open = !*open;
    }
    resp
}

/// Content width of the thread color picker.
/// (Room for a maker's chart by name beside the palette's four icons:
/// "Marathon Polyester Colors".)
pub(crate) const PICKER_W: f32 = 300.0;

impl Studio {
    /// Illustrator-style color picker for the selection's thread: the
    /// nearest real threads, a palette to pick from, and a small custom
    /// color field. Edits apply to every selected object.
    pub fn thread_picker(&mut self, ui: &mut egui::Ui) {
        use crate::theme::space;
        let sel = self.picker_targets();
        let for_outline = self.picker_outline().is_some();
        let p = pal_ui(ui);
        ui.set_width(PICKER_W);
        ui.spacing_mut().item_spacing.y = space::S;
        // Space between sections, on top of the usual item spacing.
        let section = |ui: &mut egui::Ui| ui.add_space(space::M - space::S);

        let close = |s: &mut Self, ui: &mut egui::Ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                if crate::theme::icon_control(ui, crate::icons::Icon::Close, tr("Close"), false, 20.0)
                    .on_hover_text(tr("Close (Esc)"))
                    .clicked()
                {
                    s.close_picker();
                }
            });
        };
        let Some(&first) = sel.first() else {
            ui.horizontal(|ui| {
                crate::theme::caption(ui, tr("Select objects to choose their thread."));
                close(self, ui);
            });
            return;
        };
        let mut c = self.ed.doc.shapes[first].color;
        let before = c;
        // Several threads selected: there's no one color to show, and
        // whatever is picked goes to them all.
        let mixed = !for_outline && self.selection_thread() == SelThread::Mixed;
        let brand = self.brand;
        let mut picked = false;
        // At the top: the thread, and close.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::S;
            if mixed {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                paint_mixed(ui.painter(), r, 3.0, &p);
            } else {
                swatch(ui, c, 36.0, false);
            }
            // (Its name's room, less the close button's.)
            let w = ui.available_width() - 20.0 - space::S;
            ui.allocate_ui(Vec2::new(w, 36.0), |ui| {
                ui.set_width(w);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XS / 2.0;
                    ui.add_space(space::XS / 2.0);
                    if mixed {
                        ui.label(
                            egui::RichText::new(tr("Several threads"))
                                .size(13.0)
                                .color(p.text),
                        );
                        caption(
                            ui,
                            trn!(
                                "Pick one for the {n} selected layer",
                                "Pick one for all {n} selected layers",
                                n = sel.len()
                            ),
                        );
                        return;
                    }
                    let (by, name, number) = named(brand, c);
                    let b = by.label();
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("{b} {}", label(name, number)))
                                .size(13.0)
                                .color(p.text),
                        )
                        .truncate(),
                    );
                    caption(ui, format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]));
                });
            });
            close(self, ui);
        });
        crate::theme::section_break(ui);
        // (Search finds threads by name or number, in the chooser's place.)
        let hint = if for_outline { tr("Find outline color") } else { tr("Find color") };
        if let Some(t) = self.palette_section(ui, (!mixed).then_some(c), "picker", Some(hint)) {
            c = t;
            picked = true;
        }
        // The same thread in other makers' charts (of My Charts: with one,
        // none).
        if !mixed && !picked && Brand::shown().len() > 1 {
            crate::theme::section_break(ui);
            if let Some(t) = self.thread_matches(ui, c) {
                c = t;
                picked = true;
            }
        }
        crate::theme::section_break(ui);
        // Custom color: a disclosure row, flush with everything else.
        let mut open = self.palettes.custom_open;
        disclosure(ui, tr("Custom Color"), &mut open);
        self.palettes.custom_open = open;
        if open {
            crate::widgets::compact_color_picker(ui, &mut c);
        }
        // (Picking the first layer's own thread still changes the others.)
        if c != before || (mixed && picked) {
            for &i in &sel {
                self.ed.doc.shapes[i].color = c;
            }
        }
        // Each object back to its own color in the SVG.
        if sel
            .iter()
            .any(|&i| self.ed.doc.shapes[i].color != self.ed.doc.shapes[i].paint)
        {
            section(ui);
            if ui.button(tr("Use the SVG's Color")).clicked() {
                for &i in &sel {
                    self.ed.doc.shapes[i].color = self.ed.doc.shapes[i].paint;
                }
            }
        }
    }

    /// Distinct thread colors in sewing order: (color, objects using it, stitches).
    pub fn design_threads(&self) -> Vec<([u8; 3], Vec<usize>, usize)> {
        zigzag::editor::threads::in_design(&self.ed)
    }

    /// A thread's name and number: the file's own where objects in it are
    /// still in the color a machine file gave them, else the chart's.
    pub(crate) fn thread_title(&self, c: [u8; 3]) -> String {
        if let Some(t) = self.ed.doc.file_thread(c) {
            return file_thread_label(t);
        }
        let (_, name, number) = named(self.brand, c);
        label(name, number)
    }

    /// A thread with its maker, as on a thread list: "Madeira Rayon Light
    /// Blue (1147)".
    pub(crate) fn thread_full_name(&self, c: [u8; 3]) -> String {
        if let Some(t) = self.ed.doc.file_thread(c) {
            let number = (!t.number.is_empty()).then_some(t.number.as_str());
            let detail = label(&t.name, number);
            return [t.brand.as_str(), detail.as_str()]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" ");
        }
        let (by, name, number) = named(self.brand, c);
        format!("{} {}", by.label(), label(name, number))
    }

    /// Every object opened from a machine file back in the thread the file
    /// gave it: one undo step.
    pub fn restore_original_colors(&mut self) {
        let mut n = 0;
        let _ = self.structural(|doc| {
            n = doc.restore_original_colors();
            Ok(())
        });
        if n > 0 {
            self.ed.dirty = true;
        }
        self.ws.status = if n == 0 {
            tr("Every object is already in its file's colors.").into()
        } else {
            trn!(
                "Put {n} object back in its file's color.",
                "Put {n} objects back in their file's colors.",
                n = n
            )
        };
    }

    /// Snap every thread in the design to the nearest color in `palette`.
    pub fn match_to_palette(&mut self, palette: &[[u8; 3]]) -> usize {
        if palette.is_empty() {
            return 0;
        }
        let mut cache: std::collections::HashMap<[u8; 3], [u8; 3]> = Default::default();
        let mut changed = 0;
        for s in &mut self.ed.doc.shapes {
            let c = *cache.entry(s.color).or_insert_with(|| {
                *palette
                    .iter()
                    .min_by(|a, b| {
                        zigzag::formats::perceptual_distance(s.color, **a)
                            .total_cmp(&zigzag::formats::perceptual_distance(s.color, **b))
                    })
                    .unwrap()
            });
            if c != s.color {
                s.color = c;
                changed += 1;
            }
        }
        changed
    }

    /// Each thread the design uses, once: how many objects and stitches.
    /// Click a row to select its objects, its swatch to change the thread
    /// everywhere it's used. In the Compact layout, or a narrow panel in
    /// either, they're outlined side by side, as many to a line as fit,
    /// and named when they're pointed at.
    fn color_list(&mut self, ui: &mut egui::Ui) {
        let p = pal_ui(ui);
        let threads = self.design_threads();
        if threads.is_empty() {
            caption(ui, tr("No threads yet."));
        }
        // (A DST or EXP says nothing of its threads: say so, or they'd be
        // taken for the designer's.)
        if self.ed.doc.colors_missing_from_file() {
            caption(
                ui,
                tr("The file gave no thread colors: these stand in for them. The design's color chart has the real ones."),
            );
            ui.add_space(crate::theme::space::S);
        }
        let selected: Vec<usize> = self.sel_indices();
        let mut select = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut open_picker = None;
        use crate::theme::{LIST_SWATCH, ROW_H, space};
        let counts = |objects: &[usize], stitches: usize| {
            format!("{} · {}", objects.len(), fmt_int(stitches))
        };
        // Side by side: all as wide as the widest needs, so they line up,
        // and sharing what's left of the line.
        let inline = crate::theme::compact(ui.ctx()) || crate::theme::narrow(ui);
        let font = egui::FontId::proportional(11.0);
        let (columns, width) = if inline {
            let widest = threads
                .iter()
                .map(|(_, objects, stitches)| {
                    let text = counts(objects, *stitches);
                    ui.painter().layout_no_wrap(text, font.clone(), p.text).size().x
                })
                .fold(0.0, f32::max);
            let least = space::XS + LIST_SWATCH + space::XS + widest + space::XS + 2.0;
            let all = ui.available_width();
            let columns = (((all + space::XS) / (least + space::XS)) as usize).max(1);
            (columns, (all - (columns - 1) as f32 * space::XS) / columns as f32)
        } else {
            (1, ui.available_width())
        };
        let lines = threads.len().div_ceil(columns);
        let pitch = if inline { ROW_H + space::XS } else { ROW_H };
        let height = (lines as f32 * pitch - (pitch - ROW_H)).max(0.0);
        let (area, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        for (k, (c, objects, stitches)) in threads.iter().enumerate() {
            let rect = egui::Rect::from_min_size(
                area.min
                    + Vec2::new(
                        (k % columns) as f32 * (width + space::XS),
                        (k / columns) as f32 * pitch,
                    ),
                Vec2::new(width, ROW_H),
            );
            // (Same row layout as the sewing-order list, when they're rows.)
            let resp = ui.interact(rect, ui.make_persistent_id(("thread", *c)), Sense::click());
            let on = !selected.is_empty()
                && objects.iter().all(|i| selected.contains(i))
                && selected.len() == objects.len();
            if on {
                ui.painter()
                    .rect_filled(rect, 5.0, p.accent.gamma_multiply(0.18));
            } else if resp.hovered() {
                ui.painter().rect_filled(rect, 5.0, p.hover);
            }
            if inline {
                ui.painter().rect_stroke(
                    rect,
                    5.0,
                    Stroke::new(1.0, if on { p.accent } else { p.separator }),
                    egui::StrokeKind::Inside,
                );
            }
            let sw = egui::Rect::from_min_size(
                egui::pos2(rect.left() + space::XS, rect.center().y - LIST_SWATCH / 2.0),
                Vec2::splat(LIST_SWATCH),
            );
            let swr = ui.interact(
                sw,
                ui.make_persistent_id(("thread-swatch", *c)),
                Sense::click(),
            );
            let painter = ui.painter();
            painter.rect_filled(sw, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
            painter.rect_stroke(
                sw,
                3.0,
                Stroke::new(
                    if swr.hovered() { 1.5 } else { 1.0 },
                    if swr.hovered() {
                        p.text
                    } else {
                        Color32::from_black_alpha(40)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let title = self.thread_title(*c);
            if inline {
                painter.text(
                    egui::pos2(rect.right() - space::XS - 1.0, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    counts(objects, *stitches),
                    font.clone(),
                    if on { p.text } else { p.secondary },
                );
            } else {
                painter.text(
                    egui::pos2(sw.right() + space::S, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    title.as_str(),
                    egui::FontId::proportional(12.0),
                    if on { p.accent } else { p.text },
                );
                painter.text(
                    egui::pos2(rect.right() - space::XS, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    counts(objects, *stitches),
                    font.clone(),
                    p.secondary,
                );
            }
            // (Its name first, where it isn't written.)
            let tip = |what: &str| {
                if inline { [title.as_str(), what].join("\n") } else { what.to_string() }
            };
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, title.as_str())
            });
            if swr
                .on_hover_text(tip(tr("Change this thread everywhere it's used")))
                .clicked()
            {
                select = Some(objects.clone());
                // Just left of the dock, level with the row.
                let w = PICKER_W + 2.0 * space::M;
                open_picker = Some(egui::pos2(
                    area.left() - space::M - space::S - w,
                    rect.top() - space::M,
                ));
            } else if resp
                .on_hover_text(tip(&trn!(
                    "Select the {n} object sewn in this thread",
                    "Select the {n} objects sewn in this thread",
                    n = objects.len()
                )))
                .clicked()
            {
                select = Some(objects.clone());
            }
        }
        if let Some(at) = open_picker {
            // The picker edits the selection: every object in this thread.
            self.open_picker(at, None);
        }
        if let Some(v) = select {
            self.set_selection(&v);
        }
    }

    pub fn threads_body(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = crate::theme::space::S;

        // ---- The design's threads, once each. (In the order they're
        // sewn, block by block: the Sequence panel.)
        // (Nothing under the list: Group Colors is in the panel's menu,
        // since a design's colors are most often grouped already, and
        // Simplify Design… is in the Object menu.)
        self.color_list(ui);
        // ---- A palette to pick from (off by default: the thread picker
        // has the same palettes; the panel's menu shows it).
        if !self.dock.show_palette {
            return;
        }
        let selected: Vec<usize> = self.sel_indices();
        ui.spacing_mut().item_spacing.y = crate::theme::space::S;
        crate::theme::section_break(ui);
        let has_sel = !selected.is_empty();
        let current = selected.first().map(|&i| self.ed.doc.shapes[i].color);
        if let Some(c) = self.palette_section(ui, current, "threads", None) {
            if has_sel {
                for &i in &selected {
                    self.ed.doc.shapes[i].color = c;
                }
            } else {
                self.ws.status = tr("Select objects first, then click a thread to use it.").into();
            }
        }
        if ui
            .add(egui::Button::new(tr("Match All to Palette")).small())
            .on_hover_text(tr("Change every color in the design to the nearest one in this palette"))
            .clicked()
        {
            self.match_all_to_palette();
        }
    }

    /// Every color in the design to the nearest in the chosen palette.
    pub fn match_all_to_palette(&mut self) {
        let src = self.palettes.source;
        let colors: Vec<[u8; 3]> = self
            .palettes
            .colors(src, self.brand)
            .iter()
            .map(|&(c, _)| c)
            .collect();
        let n = self.match_to_palette(&colors);
        let name = self.palettes.name(src);
        self.ws.status = if colors.is_empty() {
            tr!("{name} has no colors yet.", name = name)
        } else if n == 0 {
            tr!("Every color is already in {name}.", name = name)
        } else {
            trn!("Matched {n} object to {name}.", "Matched {n} objects to {name}.", n = n, name = name)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread is found by its color (that's all a shape keeps), so no
    /// two threads in a chart share one: picked, each keeps its own number.
    #[test]
    fn each_thread_in_a_chart_has_a_color_of_its_own() {
        for b in Brand::all() {
            let c = chart(b);
            for (i, t) in c.iter().enumerate() {
                let first = c.iter().position(|u| u.0 == t.0).unwrap();
                assert_eq!(first, i, "{b:?}: {:?} and {:?} share {:?}", c[first].2, t.2, t.0);
            }
            for t in &c {
                assert_eq!(named(b, t.0), (b, t.1, t.2), "{b:?} {:?}", t.2);
            }
        }
    }
    use eframe::egui::Vec2;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use std::path::PathBuf;

    fn studio() -> Harness<'static, Studio> {
        let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1500.0))
            .build_ui_state(
                |ui, s: &mut Studio| s.frame(ui),
                Studio::with_file(Some(path), None),
            );
        h.run_steps(4);
        h
    }

    #[test]
    fn the_threads_panel_lists_each_thread_once() {
        let mut h = studio();
        // Each thread once, though Ultramarine is sewn twice (the blocks
        // in the order sewn are the Sequence panel's); a row selects
        // everything in that thread.
        assert!(h.query_by_label("By Color").is_none());
        assert!(h.query_by_label("1 Ultramarine (406)").is_none());
        assert_eq!(h.query_all_by_label("Ultramarine (406)").count(), 1);
        h.get_by_label("Pumpkin (126)").click();
        h.run_steps(2);
        let sun = h.state().ed.names.iter().position(|n| n == "sun").unwrap();
        assert_eq!(h.state().sel_indices(), vec![sun]);
        // Group Colors is in the panel's menu, not under the list (the
        // colors are most often grouped already); Simplify Design… is the
        // Object menu's.
        assert!(h.query_by_label("Group Colors").is_none());
        assert!(h.query_by_label("Simplify…").is_none());
        // (The panels settle first: the selection changed what's above.)
        h.run_steps(4);
        h.get_by_label("Threads menu").click();
        h.run_steps(4);
        assert!(h.query_by_label("Group Colors").is_some());
    }

    /// A design opened from a machine file names its threads as the file
    /// did, can be put back in them after recoloring, and says when the
    /// file gave no colors.
    #[test]
    fn a_files_own_threads_are_named_and_put_back() {
        let mut h = studio();
        let svg = |a: &str, b: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="-20 -10 40 20">
  <g id="color_1"><path id="stitches_1_1_manual" d="M-15,0 L-5,0 L-5,5" fill="none" stroke="#9ab8d8" stroke-width="0.4" data-zigzag-thread="{a}"/></g>
  <g id="color_2"><path id="stitches_2_1_manual" d="M5,0 L15,0 L15,5" fill="none" stroke="#202020" stroke-width="0.4" data-zigzag-thread="{b}"/></g>
</svg>"##
            )
        };
        let doc = zigzag::document::Document::from_svg(
            &svg("#9ab8d8;Madeira Rayon;1147;Light Blue", "#202020;Gunold Poly40;61425;"),
            "t",
            None,
        )
        .unwrap();
        h.state_mut().set_document(doc);
        h.run_steps(4);
        assert!(h.query_by_label("Light Blue (1147)").is_some());
        assert!(h.query_by_label("61425").is_some());
        assert_eq!(h.state().thread([0x9a, 0xb8, 0xd8]).name, "Madeira Rayon Light Blue (1147)");
        assert!(h.query_by_label_contains("The file gave no thread colors").is_none());
        // Nothing to put back yet: the menu doesn't offer it.
        h.get_by_label("Threads menu").click();
        h.run_steps(4);
        assert!(h.query_by_label("Restore Original Colors").is_none());
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        // Recolored, it's the chart's thread; put back, the file's again,
        // as one undo step.
        let _ = h.state_mut().structural(|d| {
            d.shapes[0].color = [237, 23, 31];
            Ok(())
        });
        h.run_steps(4);
        assert!(h.query_by_label("Light Blue (1147)").is_none());
        h.get_by_label("Threads menu").click();
        h.run_steps(4);
        h.get_by_label("Restore Original Colors").click();
        h.run_steps(4);
        assert_eq!(h.state().ed.doc.shapes[0].color, [0x9a, 0xb8, 0xd8]);
        assert!(h.query_by_label("Light Blue (1147)").is_some());
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(4);
        assert_eq!(h.state().ed.doc.shapes[0].color, [237, 23, 31]);
        // A DST's stand-ins are said to be.
        let doc = zigzag::document::Document::from_svg(&svg("none", "none"), "t", None).unwrap();
        h.state_mut().set_document(doc);
        h.run_steps(4);
        assert!(h.query_by_label_contains("The file gave no thread colors").is_some());
    }

    /// In the Compact layout the threads are side by side, lined up, and
    /// click as the rows do. They're named for screen readers, and when
    /// they're pointed at.
    #[test]
    fn compact_threads_are_side_by_side() {
        let mut h = studio();
        let names = ["Ultramarine (406)", "Pumpkin (126)", "Red (800)"];
        let at = |h: &Harness<'_, Studio>| names.map(|n| h.get_by_label(n).rect());
        let rows = at(&h);
        assert!(rows[0].bottom() <= rows[1].top() && rows[1].bottom() <= rows[2].top());
        h.state_mut().prefs.compact = true;
        h.run_steps(6);
        let [a, b, c] = at(&h);
        assert_eq!((a.top(), a.size()), (b.top(), b.size()));
        assert!(a.right() < b.left() && b.right() < 1400.0, "{a:?} {b:?}");
        assert!(c.top() > a.bottom() && c.left() == a.left(), "{a:?} {c:?}");
        // Clicked: what's sewn in it.
        h.get_by_label("Pumpkin (126)").click();
        h.run_steps(4);
        let sun = h.state().ed.names.iter().position(|n| n == "sun").unwrap();
        assert_eq!(h.state().sel_indices(), vec![sun]);
        // Its swatch: the picker, for it all.
        let red = at(&h)[2];
        let swatch = red.left_center() + Vec2::new(10.0, 0.0);
        h.hover_at(swatch);
        h.run_steps(2);
        h.drag_at(swatch);
        h.run_steps(1);
        h.drop_at(swatch);
        h.run_steps(5);
        let swoosh = h.state().ed.names.iter().position(|n| n == "swoosh").unwrap();
        assert_eq!(h.state().sel_indices(), vec![swoosh]);
        assert!(h.query_by_label("Close").is_some(), "the picker's open");
    }

    #[test]
    fn dark_navy_is_named_blue_not_green() {
        let (_, name, _) = nearest(Brand::Brother, [8, 8, 72]);
        assert!(!name.contains("Green"), "{name}");
    }

    #[test]
    fn the_tool_strip_swatch_opens_a_color_picker_for_the_selection() {
        let mut h = studio();
        // Just the picker's swatches (the Threads panel shows the same ones).
        h.state_mut().dock.toggle(crate::dock::PanelId::Threads);
        h.state_mut().set_selection(&[0, 1]);
        h.run_steps(2);
        // (The two are in different threads.)
        h.get_by_label("Thread Color: several").click();
        h.run_steps(2);
        let (c, name, number) = chart(Brand::Brother)[10];
        h.get_by_label(&label(name, number)).click();
        // (Picked, the thread's matches in other charts show: the picker
        // settles over a few frames.)
        h.run_steps(6);
        assert_eq!(h.state().ed.doc.shapes[0].color, c);
        assert_eq!(
            h.state().ed.doc.shapes[1].color,
            c,
            "applies to the whole selection"
        );
        assert_eq!(h.state().ed.undo.len(), 1);
        h.get_by_label("Use the SVG's Color").click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[0].color, h.state().ed.doc.shapes[0].paint);

        // Make a palette from the design, add the current thread with +.
        h.get_by_label("Palette menu").click();
        h.run_steps(2);
        h.get_by_label("New Palette from This Design").click();
        h.run_steps(2);
        assert_eq!(h.state().palettes.mine.len(), 1);
        let n = h.state().palettes.mine[0].colors.len();
        assert_eq!(n, 3, "the design's three threads");
        // (One layer, so there is a current thread to add.)
        h.state_mut().set_selection(&[0]);
        h.state_mut().ed.doc.shapes[0].color = [1, 2, 3];
        h.run_steps(2);
        h.get_by_label("Add Color").click();
        h.run_steps(2);
        assert_eq!(h.state().palettes.mine[0].colors.len(), n + 1);
        // The close button closes the picker.
        h.get_by_label("Close").click();
        h.run_steps(2);
        assert!(h.query_by_label("Add Color").is_none());
    }

    #[test]
    fn a_selection_in_several_threads_shows_no_one_color() {
        let mut h = studio();
        h.state_mut().dock.toggle(crate::dock::PanelId::Threads);
        let at = |h: &Harness<'_, Studio>, name: &str| {
            h.state().ed.names.iter().position(|n| n == name).unwrap()
        };
        let (disc, sun, ring) = (at(&h, "disc"), at(&h, "sun"), at(&h, "ring"));
        assert_eq!(h.state().selection_thread(), SelThread::None);
        // The disc and the ring are one thread: that's the color shown.
        h.state_mut().set_selection(&[disc, ring]);
        h.run_steps(2);
        let navy = h.state().ed.doc.shapes[disc].color;
        assert_eq!(h.state().selection_thread(), SelThread::One(navy));
        assert!(h.query_by_label("Thread Color").is_some());
        assert!(h.query_by_label("Thread Color: several").is_none());
        // The disc and the sun aren't: a question mark, not the disc's
        // color, in the tool strip and in the bar under the design.
        let (c, name, number) = chart(Brand::Brother)[10];
        h.state_mut().ed.doc.shapes[disc].color = c;
        h.state_mut().set_selection(&[disc, sun]);
        h.run_steps(2);
        assert_eq!(h.state().selection_thread(), SelThread::Mixed);
        assert!(h.query_by_label("Thread Color").is_none());
        assert!(h.query_by_label("Thread color: several").is_some());
        // Its picker says so, and marks no thread as the current one.
        h.get_by_label("Thread Color: several").click();
        h.run_steps(2);
        assert!(h.query_by_label("Several threads").is_some());
        assert!(
            h.query_by_label("Pick one for all 2 selected layers")
                .is_some()
        );
        // Picking the thread the first layer already has still gives it
        // to the other.
        h.get_by_label(&label(name, number)).click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[sun].color, c);
        assert_eq!(h.state().selection_thread(), SelThread::One(c));
        assert!(h.query_by_label("Several threads").is_none());
    }

    /// A palette made from a thread kit holds just that kit's threads,
    /// named as the maker names them, and Match All keeps the design to
    /// them.
    #[test]
    fn a_palette_from_a_thread_kit() {
        let mut h = studio();
        h.state_mut().dock.toggle(crate::dock::PanelId::Threads);
        h.state_mut().set_selection(&[0]);
        h.run_steps(2);
        h.get_by_label("Thread Color").click();
        h.run_steps(2);
        h.get_by_label("Palette menu").click();
        h.run_steps(2);
        h.get_by_label("New Palette from Thread Kit").click();
        h.run_steps(2);
        h.get_by_label("Brother 12 Colors").click();
        h.run_steps(3);
        let p = &h.state().palettes;
        assert_eq!(p.mine.len(), 1);
        assert_eq!(p.mine[0].name, "Brother 12 Colors");
        assert_eq!(p.mine[0].colors.len(), 12);
        assert_eq!(p.source, crate::palettes::Source::Mine(0));
        // Swatches are named as threads, not hex codes.
        assert!(h.query_by_label("Flesh Pink (124)").is_some());
        assert!(h.query_by_label("Clay Brown (339)").is_some());

        // Linen is in Brother's 40 set though not in the PEC chart.
        let forty = crate::kits::KITS
            .iter()
            .find(|k| k.name == "Brother 40 Colors")
            .unwrap();
        let linen = crate::threads::brother_thread("307").unwrap().0;
        assert!(forty.colors().contains(&linen));

        // Match All: every object sews in a thread from the kit.
        h.state_mut().match_all_to_palette();
        h.run_steps(2);
        let kit = h.state().palettes.mine[0].colors.clone();
        assert!(
            h.state().ed.doc.shapes.iter().all(|s| kit.contains(&s.color)),
            "every thread is one you have"
        );
    }

    /// A thread is named by the chart it's in exactly, whichever chart is
    /// in use; a color in none, by the nearest in the chart in use.
    #[test]
    fn a_brother_thread_stays_brothers_with_madeiras_chart_in_use() {
        let black = chart(Brand::Brother).into_iter().find(|t| t.2 == Some("900")).unwrap().0;
        assert_eq!(named(Brand::Madeira, black).0, Brand::Brother);
        assert_eq!(named(Brand::Madeira, black).2, Some("900"));
        let madeira = chart(Brand::Madeira)[0].0;
        assert_eq!(named(Brand::Brother, madeira).0, Brand::Madeira);
        let odd = [1, 2, 3];
        assert!(chart(Brand::Madeira).iter().all(|t| t.0 != odd));
        assert_eq!(named(Brand::Madeira, odd).0, Brand::Madeira, "the nearest, in the chart in use");
        let ws = zigzag::formats::worksheet::thread(zigzag::formats::worksheet::Chart::Madeira, black);
        assert_eq!((ws.0, ws.2), ("Brother", Some("900")), "and on the worksheet");
    }

    #[test]
    fn threads_group_objects_by_color_and_match_to_a_chart() {
        let mut h = studio();
        let threads = h.state().design_threads();
        // disc and ring share #2f4858.
        assert_eq!(threads.len(), 3);
        assert_eq!(threads[0].1.len(), 2);

        h.state_mut().palettes.source = crate::palettes::Source::Chart(Brand::Janome);
        h.run_steps(1);
        // The palette is off in the panel by default; its menu shows it.
        assert!(h.query_by_label("Match All to Palette").is_none());
        h.state_mut().dock.show_palette = true;
        h.run_steps(2);
        h.get_by_label("Match All to Palette").click();
        h.run_steps(3);
        assert!(h.state().ws.status.contains("Matched"), "{}", h.state().ws.status);
        for s in &h.state().ed.doc.shapes {
            assert!(
                chart(Brand::Janome).iter().any(|(c, _, _)| *c == s.color),
                "{:?} is a Janome thread",
                s.color
            );
        }
        assert_eq!(h.state().ed.undo.len(), 1, "one undo step");
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().design_threads().len(), 3);
        assert_eq!(h.state().ed.doc.shapes[0].color, [0x2f, 0x48, 0x58]);
    }
}
