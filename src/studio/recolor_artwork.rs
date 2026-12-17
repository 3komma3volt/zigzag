//! Edit › Edit Colors › Recolor Artwork… (also in the Threads panel's
//! menu): new threads for the design, VectorCraft's Recolor Artwork made
//! for thread. Each thread of the design is a row, the thread it is now and
//! the one it becomes, as Convert Threads lists them; a row's arrow keeps
//! it as it is; click its new thread to choose another. Preserve keeps
//! white, black or grays. The presets under the rows fill them in one click
//! (the main color in other hues, Pastel, Vivid, Soft, Autumn), and Shuffle
//! deals a hue at random, the way Brother's Color Shuffling does. Every new
//! color is a thread of the chart chosen (Limit to).
//!
//! The canvas shows the new threads while the window is open, as ZigZag's
//! other dialogs preview: the plan already made, its colors swapped
//! (nothing is planned again until Recolor, which is one undo step; Cancel
//! leaves the design as it was). Matching to the chart runs off the UI
//! thread, the latest asked for winning. With objects selected, only they
//! change.
//!
//! The color math is `zigzag::recolor`'s.

use crate::app::Studio;
use crate::theme::{caption, pal_ui, space};
use crate::thread_match::{Found, nearest_n, search, thread_row, thread_row_parts};
use crate::threads::{Brand, label, named};
use eframe::egui::{self, Color32, Sense, Stroke, Vec2};
use std::sync::mpsc::{Receiver, channel};
use zigzag::design::Design;
use zigzag::recolor::{self, GlobalAdjust, Method, Preserve, Preset, Row, Thread};
use zigzag::{i18n::tr, trn};

/// Of the chart's threads nearest a new color, how many may be taken (to
/// keep threads apart and in order of lightness).
const CHOICES: usize = 5;
/// The window's width: Convert Threads'.
const WIDTH: f32 = 430.0;
/// A thread's row (two lines, as Convert Threads').
const ROW_H: f32 = 34.0;
/// Rows shown before they scroll.
const ROWS_SHOWN: f32 = 6.0;
/// A preset, and how many to a line.
const PRESET_H: f32 = 38.0;
const PRESETS_PER_LINE: usize = 4;

/// A preset as the window shows it.
#[derive(Clone, Debug)]
struct PresetItem {
    name: String,
    /// `None`: the threads as they are.
    preset: Option<Preset>,
    /// The new colors it gives, a chip each (not yet threads of the chart).
    chips: Vec<[u8; 3]>,
}

/// The Recolor Artwork window's state.
pub struct RecolorDialog {
    /// The design's threads in sewing order (the selection's, if any).
    pub threads: Vec<Thread>,
    /// The objects to recolor (shape UIDs): the selection when the window opened, else all.
    pub objects: Option<Vec<usize>>,
    /// Limit to: the chart every new color becomes a thread of.
    pub brand: Brand,
    pub preserve: Preserve,
    /// How a row's threads take its new color, and the change over them
    /// all: the preset's.
    method: Method,
    adjust: GlobalAdjust,
    pub rows: Vec<Row>,
    /// The preset the rows are as, if they haven't been changed since.
    pub preset: Option<usize>,
    /// Shuffle's next deal.
    seed: u64,
    /// The search in a row's thread menu.
    query: String,
    /// Which row's thread menu was last open (switching rows clears `query`).
    popup_row: Option<usize>,
    /// Cached nearest-8 spools for the open row popup when `query` is empty.
    popup_nearest: Option<((Brand, [u8; 3]), Vec<Found>)>,
    presets: Vec<PresetItem>,
    /// Each thread's new thread, as last worked out.
    pub result: Vec<[u8; 3]>,
    /// Which asking `result` answers, and the latest asked.
    got: u64,
    asked: u64,
    job: Option<Receiver<(u64, Vec<[u8; 3]>)>>,
    /// The plan with the new colors: (the plan's `replans`, `got`, it).
    shown: Option<(u64, u64, Design)>,
}

// (The layout is cloned; a copy waits on no work and keeps no picture.)
impl Clone for RecolorDialog {
    fn clone(&self) -> Self {
        Self {
            threads: self.threads.clone(),
            objects: self.objects.clone(),
            brand: self.brand,
            preserve: self.preserve,
            method: self.method,
            adjust: self.adjust,
            rows: self.rows.clone(),
            preset: self.preset,
            seed: self.seed,
            query: self.query.clone(),
            popup_row: None,
            popup_nearest: None,
            presets: self.presets.clone(),
            result: self.result.clone(),
            got: self.got,
            asked: self.asked,
            job: None,
            shown: None,
        }
    }
}

impl RecolorDialog {
    pub fn new(threads: Vec<Thread>, objects: Option<Vec<usize>>, brand: Brand) -> Self {
        let preserve = Preserve::default();
        let mut d = Self {
            rows: recolor::rows(&threads, preserve),
            result: threads.iter().map(|t| t.rgb).collect(),
            threads,
            objects,
            brand,
            preserve,
            method: Method::default(),
            adjust: GlobalAdjust::default(),
            preset: Some(0),
            seed: 1,
            query: String::new(),
            popup_row: None,
            popup_nearest: None,
            presets: Vec::new(),
            got: 0,
            asked: 0,
            job: None,
            shown: None,
        };
        d.make_presets();
        d
    }

    /// The rows again (after Preserve changes): new threads start over.
    fn regroup(&mut self) {
        self.rows = recolor::rows(&self.threads, self.preserve);
        self.method = Method::default();
        self.adjust = GlobalAdjust::default();
        self.preset = Some(0);
        self.make_presets();
    }

    /// The presets for the rows as they are, each with its chips.
    fn make_presets(&mut self) {
        let mut items = vec![PresetItem {
            name: tr("Original").to_string(),
            preset: None,
            chips: self.chips(&self.rows, Method::default(), GlobalAdjust::default()),
        }];
        for p in recolor::presets(&self.threads) {
            let mut rows = self.rows.clone();
            let (m, a) = recolor::fill(&self.threads, &mut rows, p);
            items.push(PresetItem { name: preset_name(p), preset: Some(p), chips: self.chips(&rows, m, a) });
        }
        self.presets = items;
    }

    /// The new colors `rows` give, a few of them, most stitches first.
    fn chips(&self, rows: &[Row], method: Method, adjust: GlobalAdjust) -> Vec<[u8; 3]> {
        let mut by: Vec<(usize, [u8; 3])> = rows
            .iter()
            .filter_map(|r| {
                let key = recolor::row_key(&self.threads, r, method)?;
                let i = r.threads.iter().copied().find(|&i| self.threads[i].rgb == key)?;
                let c = if r.excluded { key } else { adjust.apply(r.to.unwrap_or(key)) };
                Some((self.threads[i].stitches, c))
            })
            .collect();
        by.sort_by(|a, b| b.0.cmp(&a.0));
        by.into_iter().take(6).map(|x| x.1).collect()
    }

    /// Fill the rows from preset `k`.
    fn use_preset(&mut self, k: usize) {
        let Some(item) = self.presets.get(k) else { return };
        match item.preset {
            None => {
                for r in &mut self.rows {
                    r.to = None;
                    r.pinned = false;
                }
                self.method = Method::default();
                self.adjust = GlobalAdjust::default();
            }
            Some(p) => {
                let (m, a) = recolor::fill(&self.threads, &mut self.rows, p);
                self.method = m;
                self.adjust = a;
            }
        }
        self.preset = Some(k);
    }

    /// Shuffle: the main color in a hue at random.
    fn shuffle(&mut self) {
        let Some(h) = recolor::shuffle_hue(&self.threads, self.seed) else { return };
        self.seed += 1;
        let (m, a) = recolor::fill(&self.threads, &mut self.rows, Preset::Hue(h));
        self.method = m;
        self.adjust = a;
        self.preset = None;
    }

    /// Work the new threads out again, off the UI thread: the latest asked
    /// for is the one kept.
    fn ask(&mut self, ctx: Option<&egui::Context>) {
        self.asked += 1;
        let new = recolor::assign(&self.threads, &self.rows, self.method, self.adjust);
        if new.iter().all(|n| n.is_none()) {
            self.result = self.threads.iter().map(|t| t.rgb).collect();
            self.got = self.asked;
            self.job = None;
            return;
        }
        let mut pinned = vec![false; self.threads.len()];
        for row in self.rows.iter().filter(|r| !r.excluded && r.pinned && r.to.is_some()) {
            for &i in &row.threads {
                if let Some(p) = pinned.get_mut(i) {
                    *p = true;
                }
            }
        }
        let (tx, rx) = channel();
        let (threads, brand, n, ctx) = (self.threads.clone(), self.brand, self.asked, ctx.cloned());
        std::thread::spawn(move || {
            let nearest =
                |c: [u8; 3]| nearest_n(brand, c, CHOICES).into_iter().map(|(t, _)| t.rgb).collect();
            let _ = tx.send((n, recolor::snap_pinned(&threads, &new, &pinned, &nearest)));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        self.job = Some(rx);
    }

    /// Take the work done, if any is in.
    fn take(&mut self) {
        let Some(rx) = &self.job else { return };
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok((n, r)) => {
                    if n >= self.got {
                        self.got = n;
                        self.result = r;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if self.got == self.asked || disconnected {
            self.job = None;
        }
    }

    /// The swaps Recolor makes: (thread, new thread), those that change.
    pub fn swaps(&self) -> Vec<([u8; 3], [u8; 3])> {
        self.threads
            .iter()
            .zip(&self.result)
            .filter(|(t, c)| t.rgb != **c)
            .map(|(t, c)| (t.rgb, *c))
            .collect()
    }
}

/// A preset's name, in the language in use.
fn preset_name(p: Preset) -> String {
    match p {
        Preset::Hue(h) => match recolor::hue_name(h) {
            "Red" => tr("Red"),
            "Orange" => tr("Orange"),
            "Yellow" => tr("Yellow"),
            "Green" => tr("Green"),
            "Teal" => tr("Teal"),
            "Blue" => tr("Blue"),
            "Purple" => tr("Purple"),
            _ => tr("Pink"),
        },
        Preset::Pastel => tr("Pastel"),
        Preset::Vivid => tr("Vivid"),
        Preset::Soft => tr("Soft"),
        Preset::Autumn => tr("Autumn"),
    }
    .to_string()
}

/// A thread of chart `b` as a row shows it.
fn found(b: Brand, c: [u8; 3]) -> Found {
    let (brand, name, number) = named(b, c);
    Found { brand, rgb: c, name, number }
}

impl Studio {
    /// Open Recolor Artwork on the design's threads (the selection's, if
    /// anything is selected).
    pub fn open_recolor(&mut self) {
        let sel = self.sel_indices();
        let uids = (!sel.is_empty()).then(|| {
            sel.iter()
                .filter_map(|&i| self.ed.doc.shapes.get(i).map(|s| s.uid))
                .collect::<Vec<_>>()
        });
        let threads: Vec<Thread> = self
            .design_threads()
            .into_iter()
            .filter(|(_, objs, _)| sel.is_empty() || objs.iter().any(|i| sel.contains(i)))
            .map(|(rgb, _, stitches)| Thread { rgb, stitches })
            .collect();
        self.layout.recolor_dialog = Some(RecolorDialog::new(threads, uids, self.brand));
    }

    /// Make the plan with Recolor Artwork's new threads, if it's out of
    /// date (once a change, not a frame).
    pub fn recolor_preview(&mut self) {
        let replans = self.ed.replans;
        let Some(d) = self.layout.recolor_dialog.as_mut() else { return };
        if d.got == 0 || d.swaps().is_empty() {
            d.shown = None;
            return;
        }
        if d.shown.as_ref().is_none_or(|s| (s.0, s.1) != (replans, d.got)) {
            let swaps = d.swaps();
            let mut plan = self.ed.design.clone();
            for b in &mut plan.blocks {
                if let Some((_, to)) = swaps.iter().find(|(from, _)| *from == b.color) {
                    b.color = *to;
                }
            }
            d.shown = Some((replans, d.got, plan));
        }
    }

    /// The plan with Recolor Artwork's new threads, while the window is
    /// open, and the key its picture is kept by (apart from every key the
    /// plan itself is drawn by).
    pub fn recolor_shown(&self) -> Option<(u64, &Design)> {
        let s = self.layout.recolor_dialog.as_ref()?.shown.as_ref()?;
        Some(((1 << 63) | ((s.1 << 32) ^ s.0), &s.2))
    }

    /// The Recolor Artwork window.
    pub fn recolor_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.layout.recolor_dialog.take() else {
            return;
        };
        use crate::dialog;
        d.take();
        if d.asked == 0 {
            d.ask(Some(ctx));
        }
        let (mut ok, mut cancel, mut copy) = (false, false, false);
        let mut changed = false;
        let id = egui::Id::unique("recolor-artwork");
        dialog::show_with(ctx, id, dialog::Place::Top, 16, |ui| {
            let p = pal_ui(ui);
            ui.set_width(WIDTH);
            dialog::heading(ui, tr("Recolor Artwork"));
            let small = |ui: &mut egui::Ui, text: &str| {
                ui.label(egui::RichText::new(text).size(12.0).color(p.secondary));
            };
            ui.horizontal(|ui| {
                small(ui, tr("Limit to"));
                // (My Charts: only those; one chart, that one, no menu.)
                let shown = Brand::shown();
                if !d.brand.is_shown()
                    && let Some(&first) = shown.first()
                {
                    d.brand = first;
                    for r in &mut d.rows {
                        r.pinned = false;
                    }
                    changed = true;
                }
                if shown.len() == 1 {
                    ui.label(d.brand.chart_name());
                    return;
                }
                egui::ComboBox::from_id_salt("recolor-limit")
                    .selected_text(d.brand.chart_name())
                    .width(ui.available_width())
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        for b in shown {
                            if ui.selectable_label(d.brand == b, b.chart_name()).clicked() {
                                d.brand = b;
                                for r in &mut d.rows {
                                    r.pinned = false;
                                }
                                changed = true;
                            }
                        }
                    });
            });
            ui.horizontal(|ui| {
                small(ui, tr("Preserve"));
                let mut pr = d.preserve;
                ui.checkbox(&mut pr.white, tr("White"));
                ui.checkbox(&mut pr.black, tr("Black"));
                ui.checkbox(&mut pr.grays, tr("Grays"));
                if pr != d.preserve {
                    d.preserve = pr;
                    d.regroup();
                    changed = true;
                }
            });
            ui.add_space(space::XS);
            // ---- A row a thread: as it is, and what it becomes.
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut pick: Option<(usize, [u8; 3])> = None;
            if d.rows.is_empty() {
                caption(ui, tr("No threads to recolor."));
            }
            egui::ScrollArea::vertical()
                .id_salt("recolor-rows")
                .max_height(ROW_H * ROWS_SHOWN)
                .show(ui, |ui| {
                    for k in 0..d.rows.len() {
                        let i = d.rows[k].threads[0];
                        let (from, to) = (d.threads[i].rgb, d.result.get(i).copied().unwrap_or(d.threads[i].rgb));
                        let kept = d.rows[k].excluded;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = space::XS;
                            let half = (ui.available_width() - 20.0 - 2.0 * space::XS) / 2.0;
                            ui.allocate_ui(Vec2::new(half, ROW_H), |ui| {
                                ui.set_width(half);
                                if let Some(ft) = self.ed.doc.file_thread(from) {
                                    let title = self.thread_full_name(from);
                                    let num = (!ft.number.is_empty()).then_some(ft.number.as_str());
                                    thread_row_parts(ui, from, Some(ft.brand.as_str()), num, &ft.name, &title);
                                } else {
                                    thread_row(ui, &found(self.brand, from), false);
                                }
                            });
                            // The arrow: click to keep the thread (a dashed line, no head) or let it change.
                            let (r, arrow) = ui.allocate_exact_size(Vec2::new(20.0, ROW_H), Sense::click());
                            let col = if arrow.hovered() { p.text } else { p.tertiary };
                            let (a, b) = (r.left_center() + Vec2::new(3.0, 0.0), r.right_center() - Vec2::new(3.0, 0.0));
                            if kept {
                                ui.painter().add(egui::Shape::dashed_line(&[a, b], Stroke::new(1.0, col), 2.0, 2.0));
                            } else {
                                ui.painter().line_segment([a, b], Stroke::new(1.0, col));
                                ui.painter().line_segment([b, b + Vec2::new(-4.0, -3.0)], Stroke::new(1.0, col));
                                ui.painter().line_segment([b, b + Vec2::new(-4.0, 3.0)], Stroke::new(1.0, col));
                            }
                            let tip = if kept { tr("Let this thread change") } else { tr("Keep this thread") };
                            arrow.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, !kept, tip));
                            if arrow.on_hover_text(tip).clicked() {
                                d.rows[k].excluded = !kept;
                                d.preset = None;
                                changed = true;
                            }
                            ui.allocate_ui(Vec2::new(half, ROW_H), |ui| {
                                ui.set_width(half);
                                if kept {
                                    ui.multiply_opacity(0.4);
                                }
                                let r = thread_row(ui, &found(d.brand, to), false).on_hover_text(tr("Choose another"));
                                egui::Popup::menu(&r).show(|ui| {
                                    if d.popup_row != Some(k) {
                                        d.query.clear();
                                        d.popup_row = Some(k);
                                    }
                                    ui.set_width(250.0);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut d.query)
                                            .hint_text(tr("Find by name or number"))
                                            .desired_width(ui.available_width()),
                                    );
                                    ui.add_space(space::XS);
                                    let q = d.query.trim().to_string();
                                    let list: Vec<Found> = if q.is_empty() {
                                        let key = (d.brand, to);
                                        if d.popup_nearest.as_ref().is_none_or(|(k, _)| *k != key) {
                                            let near = nearest_n(d.brand, to, 8)
                                                .into_iter()
                                                .map(|(t, _)| t)
                                                .collect();
                                            d.popup_nearest = Some((key, near));
                                        }
                                        d.popup_nearest.as_ref().map(|(_, v)| v.clone()).unwrap_or_default()
                                    } else {
                                        search(&q, d.brand, 24).into_iter().filter(|t| t.brand == d.brand).take(8).collect()
                                    };
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    for t in &list {
                                        if thread_row(ui, t, false).clicked() {
                                            pick = Some((k, t.rgb));
                                            ui.close();
                                        }
                                    }
                                });
                            });
                        });
                    }
                });
            if let Some((k, c)) = pick {
                d.rows[k].to = Some(c);
                d.rows[k].pinned = true;
                d.rows[k].excluded = false;
                d.query.clear();
                d.preset = None;
                changed = true;
            }
            ui.spacing_mut().item_spacing.y = space::S;
            // ---- The presets.
            crate::theme::section_break(ui);
            ui.horizontal(|ui| {
                caption(ui, tr("Presets"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("Shuffle")).on_hover_text(tr("The main color in another hue, at random")).clicked() {
                        d.shuffle();
                        changed = true;
                    }
                });
            });
            let gap = space::XS;
            let w = (WIDTH - gap * (PRESETS_PER_LINE - 1) as f32) / PRESETS_PER_LINE as f32;
            let lines = d.presets.len().div_ceil(PRESETS_PER_LINE);
            let (area, _) = ui.allocate_exact_size(
                Vec2::new(WIDTH, lines as f32 * (PRESET_H + gap) - gap),
                Sense::hover(),
            );
            for k in 0..d.presets.len() {
                let r = egui::Rect::from_min_size(
                    area.min + Vec2::new((k % PRESETS_PER_LINE) as f32 * (w + gap), (k / PRESETS_PER_LINE) as f32 * (PRESET_H + gap)),
                    Vec2::new(w, PRESET_H),
                );
                let resp = ui.interact(r, id.with(("preset", k)), Sense::click());
                let on = d.preset == Some(k);
                let fill = if on { p.accent.gamma_multiply(0.18) } else if resp.hovered() { p.hover } else { Color32::TRANSPARENT };
                ui.painter().rect_filled(r, 5.0, fill);
                ui.painter().rect_stroke(r, 5.0, Stroke::new(1.0, if on { p.accent } else { p.separator }), egui::StrokeKind::Inside);
                let item = &d.presets[k];
                let inner = r.shrink2(Vec2::new(space::S, 6.0));
                // Its threads as a strip of chips, its name under them.
                let n = item.chips.len().max(1) as f32;
                let cw = inner.width() / n;
                for (j, c) in item.chips.iter().enumerate() {
                    let cr = egui::Rect::from_min_size(
                        egui::pos2(inner.left() + j as f32 * cw, inner.top()),
                        Vec2::new(cw, 10.0),
                    );
                    ui.painter().rect_filled(cr, 0.0, Color32::from_rgb(c[0], c[1], c[2]));
                }
                ui.painter().text(
                    egui::pos2(inner.left(), inner.bottom()),
                    egui::Align2::LEFT_BOTTOM,
                    &item.name,
                    egui::FontId::proportional(11.0),
                    if on { p.text } else { p.secondary },
                );
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &item.name));
                if resp.clicked() {
                    d.use_preset(k);
                    changed = true;
                }
            }
            let n = d.swaps().len();
            dialog::buttons(ui, |ui| {
                ok = dialog::primary(
                    ui,
                    &trn!("Recolor {n} Thread", "Recolor {n} Threads", n = n),
                    n > 0 && d.job.is_none(),
                )
                .clicked();
                cancel = dialog::secondary(ui, tr("Cancel")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape));
                dialog::apart(ui, |ui| {
                    copy = dialog::secondary(ui, tr("Copy List"))
                        .on_hover_text(tr("The threads in sewing order, as text: to buy or get out"))
                        .clicked();
                });
            });
        });
        if changed {
            d.ask(Some(ctx));
        }
        if copy {
            let text: String = d
                .result
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let (b, name, number) = named(d.brand, *c);
                    format!("{}. {} {}\n", i + 1, b.label(), label(name, number))
                })
                .collect();
            ctx.copy_text(text);
            self.ws.status = tr("Copied the list of threads.").into();
        }
        if ok {
            let n = self.recolor_objects(&d.swaps(), d.objects.as_deref());
            self.set_thread_chart(d.brand);
            self.ws.status = trn!("Recolored {n} thread.", "Recolored {n} threads.", n = n);
        } else if !cancel {
            self.layout.recolor_dialog = Some(d);
        }
    }

    /// Every object (of `only` UIDs, if given) in thread `from` to thread `to`,
    /// for each swap: one undo step. Returns how many threads changed.
    pub fn recolor_objects(&mut self, swaps: &[([u8; 3], [u8; 3])], only: Option<&[usize]>) -> usize {
        if swaps.is_empty() {
            return 0;
        }
        let _ = self.structural(|doc| {
            for s in &mut doc.shapes {
                if only.is_some_and(|o| !o.contains(&s.uid)) {
                    continue;
                }
                if let Some((_, to)) = swaps.iter().find(|(from, _)| *from == s.color) {
                    s.color = *to;
                }
            }
            Ok(())
        });
        self.ed.dirty = true;
        swaps.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// Wait for the window's work (done on other threads) to come in.
    fn settle(h: &mut Harness<'static, Studio>) {
        for _ in 0..200 {
            h.run_steps(1);
            if h.state().layout.recolor_dialog.as_ref().is_none_or(|d| d.job.is_none() && d.got == d.asked && d.asked > 0) {
                // (A window is measured, unseen, in its first frame.)
                h.run_steps(2);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the new threads never came");
    }

    /// Blue petals in three shades, a yellow centre, two greens of leaf.
    const FLOWER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="80mm" viewBox="0 0 80 80">
  <path d="M40 62 C30 52 18 56 12 60 C20 66 32 68 40 62 Z" fill="#1e6e28"/>
  <path d="M41 58 C50 48 62 50 68 54 C60 62 48 64 41 58 Z" fill="#5aaa46"/>
  <ellipse cx="40" cy="14" rx="9" ry="13" fill="#285ac8"/>
  <ellipse cx="40" cy="42" rx="9" ry="13" fill="#14287a"/>
  <ellipse cx="26" cy="28" rx="13" ry="9" fill="#285ac8"/>
  <ellipse cx="54" cy="28" rx="13" ry="9" fill="#14287a"/>
  <ellipse cx="40" cy="20" rx="4" ry="6" fill="#8cb4f0"/>
  <circle cx="40" cy="28" r="7" fill="#f5c81e"/>
</svg>"##;

    fn flower() -> Harness<'static, Studio> {
        // (A file each: these tests run side by side.)
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zigzag-recolor-{}-{n}.svg", std::process::id()));
        std::fs::write(&path, FLOWER).unwrap();
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1100.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(4);
        h
    }

    const PETALS: [[u8; 3]; 3] = [[0x28, 0x5a, 0xc8], [0x14, 0x28, 0x7a], [0x8c, 0xb4, 0xf0]];
    const STAY: [[u8; 3]; 3] = [[0x1e, 0x6e, 0x28], [0x5a, 0xaa, 0x46], [0xf5, 0xc8, 0x1e]];

    #[test]
    fn a_preset_previews_on_the_canvas_and_ok_recolors_the_petals_in_one_step() {
        let mut h = flower();
        h.state_mut().open_recolor();
        settle(&mut h);
        let rows = h.state().layout.recolor_dialog.as_ref().unwrap().rows.len();
        assert_eq!(rows, 6, "a row a thread");
        h.get_by_label("Purple").click();
        h.run_steps(1);
        settle(&mut h);
        // The canvas shows the new colors; the document hasn't changed.
        h.state_mut().recolor_preview();
        let shown: Vec<[u8; 3]> =
            h.state().recolor_shown().unwrap().1.blocks.iter().map(|b| b.color).collect();
        assert!(PETALS.iter().all(|c| !shown.contains(c)));
        assert!(STAY.iter().all(|c| shown.contains(c)));
        assert!(h.state().ed.undo.is_empty());
        h.get_by_label("Recolor 3 Threads").click();
        h.run_steps(3);
        assert!(h.state().layout.recolor_dialog.is_none());
        assert_eq!(h.state().ed.undo.len(), 1);
        let after: Vec<[u8; 3]> = h.state().design_threads().iter().map(|t| t.0).collect();
        assert!(STAY.iter().all(|c| after.contains(c)), "centre and leaves stay");
        assert!(PETALS.iter().all(|c| !after.contains(c)), "petals turned");
        let brand = h.state().brand;
        let turned: Vec<&[u8; 3]> = after.iter().filter(|c| !STAY.contains(c)).collect();
        assert!(turned.iter().all(|c| crate::threads::exact(brand, **c).is_some()), "each new thread a thread of the chart");
    }

    #[test]
    fn an_excluded_row_stays_and_cancel_changes_nothing() {
        let mut h = flower();
        h.state_mut().open_recolor();
        settle(&mut h);
        let d = h.state_mut().layout.recolor_dialog.as_mut().unwrap();
        let petals: Vec<usize> = (0..d.rows.len()).filter(|&k| PETALS.contains(&d.threads[d.rows[k].threads[0]].rgb)).collect();
        for &k in &petals {
            d.rows[k].excluded = true;
        }
        h.get_by_label("Pastel").click();
        h.run_steps(1);
        settle(&mut h);
        let d = h.state().layout.recolor_dialog.as_ref().unwrap();
        assert!(petals.iter().all(|&k| d.rows[k].excluded), "a preset keeps what's kept");
        for (t, c) in d.threads.iter().zip(&d.result) {
            let petal = PETALS.contains(&t.rgb);
            assert_eq!(petal, *c == t.rgb, "{:?} → {c:?}", t.rgb);
        }
        h.get_by_label("Cancel").click();
        h.run_steps(2);
        assert!(h.state().layout.recolor_dialog.is_none());
        assert!(h.state().ed.undo.is_empty());
        assert!(h.state().recolor_shown().is_none());
    }

    #[test]
    fn with_objects_selected_only_they_change() {
        let mut h = flower();
        // The leaves alone.
        h.state_mut().set_selection(&[0, 1]);
        h.state_mut().open_recolor();
        settle(&mut h);
        h.get_by_label("Autumn").click();
        h.run_steps(1);
        settle(&mut h);
        h.get_by_label("Recolor 2 Threads").click();
        h.run_steps(3);
        let after: Vec<[u8; 3]> = h.state().design_threads().iter().map(|t| t.0).collect();
        assert!(PETALS.iter().all(|c| after.contains(c)), "petals stay");
        assert!(!after.contains(&STAY[0]) && !after.contains(&STAY[1]), "leaves turned");
    }

    #[test]
    fn limit_to_lists_only_my_charts_and_every_new_thread_is_of_them() {
        use egui_kittest::kittest::Queryable;
        let mut h = flower();
        let isacord = Brand::from_id("isacord-polyester").unwrap();
        h.state_mut().set_my_charts(vec![isacord]);
        h.state_mut().open_recolor();
        settle(&mut h);
        // One chart: its name, no menu.
        assert!(h.query_by_label("Isacord Polyester").is_some());
        h.get_by_label("Purple").click();
        h.run_steps(1);
        settle(&mut h);
        let d = h.state().layout.recolor_dialog.as_ref().unwrap();
        assert_eq!(d.brand, isacord);
        for (t, c) in d.threads.iter().zip(&d.result) {
            if *c != t.rgb {
                assert!(crate::threads::exact(isacord, *c).is_some(), "{c:?} is an Isacord thread");
            }
        }
        h.state_mut().set_my_charts(Vec::new());
    }
}

