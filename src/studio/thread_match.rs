//! Threads across makers: finding a thread by its catalog number (as a
//! bought design's color sheet gives it: "Madeira 1147"), the nearest
//! thread in each other maker's chart, and converting a whole design's
//! threads to one chart, every swap shown first.
//!
//! Matches are by how alike two threads look on screen (CIEDE2000 ΔE between
//! the charts' colors), not makers' cross-reference tables: listed nearest
//! first, for the eye to judge.

use crate::app::Studio;
use crate::theme::{caption, pal_ui};
use crate::threads::{Brand, chart, label, named, nearest};
use eframe::egui::{self, Color32, Sense, Vec2};
use zigzag::formats::perceptual_distance;
use zigzag::formats::thread_library::normalize_number;
use zigzag::{i18n::tr, trn};

/// One thread in one chart.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub brand: Brand,
    pub rgb: [u8; 3],
    pub name: &'static str,
    pub number: Option<&'static str>,
}

impl Found {
    /// "Marathon Rayon Pumpkin (1044)".
    pub fn title(&self) -> String {
        format!("{} {}", self.brand.label(), label(self.name, self.number))
    }
}

/// The palette open in the picker, which its search looks in first.
#[derive(Clone, Copy, Debug)]
pub enum Open<'a> {
    Chart(Brand),
    /// One of your palettes: its colors.
    Mine(&'a [[u8; 3]]),
}

impl Open<'_> {
    fn has(&self, t: &Found) -> bool {
        match self {
            Open::Chart(b) => t.brand == *b,
            Open::Mine(colors) => colors.contains(&t.rgb),
        }
    }
}

/// What a search found: the threads, the open palette's first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Searched {
    pub threads: Vec<Found>,
    /// How many of `threads`, from the first, are in the open palette.
    pub here: usize,
}

/// `search_in` with the chart in use open.
pub fn search(query: &str, in_use: Brand, limit: usize) -> Vec<Found> {
    search_in(query, Open::Chart(in_use), in_use, limit).threads
}

/// Threads a search names: a maker or line ("madeira", "marathon rayon",
/// "poly"), a catalog number ("1147", "0700"), a color's name ("pumpkin"),
/// in any mix. With a number, the threads of that number (in the makers
/// named, if any); with only names, those whose name has every word. In
/// My Charts, unless a maker is named (to look up a bought design's thread
/// sheet). The open palette's first (one of your own: its threads, from
/// whichever chart), then the chart in use's, then the rest. At most
/// `limit`.
struct IndexedThread {
    rgb: [u8; 3],
    name: &'static str,
    lname: String,
    number: Option<&'static str>,
    norm_number: Option<String>,
}

struct ChartIndex {
    brand: Brand,
    chart_words: Vec<String>,
    entries: Vec<IndexedThread>,
}

fn search_index() -> &'static [ChartIndex] {
    static INDEX: std::sync::OnceLock<Vec<ChartIndex>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| {
        Brand::all_slice()
            .iter()
            .copied()
            .map(|brand| {
                let chart_words = brand
                    .chart_name()
                    .split_whitespace()
                    .map(|w| w.to_lowercase())
                    .collect();
                let entries = chart(brand)
                    .into_iter()
                    .map(|(rgb, name, number)| IndexedThread {
                        rgb,
                        name,
                        lname: name.to_lowercase(),
                        number,
                        norm_number: number.map(normalize_number),
                    })
                    .collect();
                ChartIndex {
                    brand,
                    chart_words,
                    entries,
                }
            })
            .collect()
    })
}

pub fn search_in(query: &str, open: Open, in_use: Brand, limit: usize) -> Searched {
    type Key = (String, Option<Brand>, Vec<[u8; 3]>, Brand, usize, u64);
    type Memo = Option<(Key, Searched)>;
    thread_local! {
        // (Asked every frame the results show; worked out once a query.)
        static MEMO: std::cell::RefCell<Memo> = const { std::cell::RefCell::new(None) };
    }
    let generation = Brand::shown_generation();
    let key: Key = match open {
        Open::Chart(b) => (query.to_string(), Some(b), Vec::new(), in_use, limit, generation),
        Open::Mine(c) => (query.to_string(), None, c.to_vec(), in_use, limit, generation),
    };
    if let Some(v) = MEMO.with(|m| m.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return v;
    }
    let v = search_uncached(query, open, in_use, limit);
    MEMO.with(|m| *m.borrow_mut() = Some((key, v.clone())));
    v
}

fn run_search(
    index: &[ChartIndex],
    maker_words: &[&String],
    name_words: &[&String],
    want: &[String],
    open: Open,
    in_use: Brand,
    limit: usize,
) -> Searched {
    // (Every chart the makers named allow: one outside My Charts is
    // looked in only for the open palette's threads, unless named.)
    let mut charts: Vec<&ChartIndex> = index
        .iter()
        .filter(|ci| {
            maker_words
                .iter()
                .all(|w| ci.chart_words.iter().any(|c| c.starts_with(w.as_str())))
        })
        .collect();
    charts.sort_by_key(|ci| ci.brand != in_use);
    // The open palette's, the chart in use's, the rest.
    let mut tiers: [Vec<Found>; 3] = Default::default();
    for ci in charts {
        let b = ci.brand;
        let listed = !maker_words.is_empty() || b.is_shown();
        let maybe_open = match open {
            Open::Chart(o) => o == b,
            Open::Mine(_) => true,
        };
        if !listed && !maybe_open {
            continue;
        }
        for e in &ci.entries {
            let by_number = want.is_empty()
                || e.norm_number.as_ref().is_some_and(|k| want.contains(k));
            if !by_number {
                continue;
            }
            if !name_words.iter().all(|w| e.lname.contains(w.as_str())) {
                continue;
            }
            let t = Found { brand: b, rgb: e.rgb, name: e.name, number: e.number };
            let tier = if open.has(&t) {
                0
            } else if !listed {
                continue;
            } else if b == in_use {
                1
            } else {
                2
            };
            if tiers[tier].len() < limit {
                tiers[tier].push(t);
            }
        }
    }
    let here = tiers[0].len();
    let mut threads: Vec<Found> = tiers.into_iter().flatten().collect();
    threads.truncate(limit);
    Searched { here: here.min(threads.len()), threads }
}

fn search_uncached(query: &str, open: Open, in_use: Brand, limit: usize) -> Searched {
    let words: Vec<String> = query
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.is_empty() {
        return Searched::default();
    }
    let index = search_index();
    let names_chart = |w: &str| {
        index
            .iter()
            .any(|ci| ci.chart_words.iter().any(|cw| cw.starts_with(w)))
    };
    let exact_chart_word = |w: &str| {
        index
            .iter()
            .any(|ci| ci.chart_words.iter().any(|cw| cw == w))
    };
    let (numbers, rest): (Vec<&String>, Vec<&String>) =
        words.iter().partition(|w| w.chars().any(|c| c.is_ascii_digit()));
    // ("madeira" names charts; "sky blue" names threads; "madeira sky" both.
    // A maker word on its own lists nothing, whereas short color prefixes
    // like "co" (coral/cobalt) or "br" (brown/bright) still match thread names.)
    let (maker_words, name_words): (Vec<&String>, Vec<&String>) =
        rest.iter().partition(|w| names_chart(w));
    let want: Vec<String> = numbers.iter().map(|n| normalize_number(n)).collect();
    if numbers.is_empty() && name_words.is_empty() {
        if maker_words.iter().all(|w| exact_chart_word(w)) {
            return Searched::default();
        }
        return run_search(index, &[], &rest, &want, open, in_use, limit);
    }
    let primary = run_search(index, &maker_words, &name_words, &want, open, in_use, limit);
    if !primary.threads.is_empty()
        || maker_words.is_empty()
        || maker_words.iter().all(|w| exact_chart_word(w))
    {
        return primary;
    }
    // Fall back to treating ambiguous non-exact prefixes as color-name words
    // (e.g. "dark br" when the user means "dark brown").
    run_search(index, &[], &rest, &want, open, in_use, limit)
}

/// The nearest thread to `c` in chart `b`, and how far (ΔE).
pub fn nearest_in(b: Brand, c: [u8; 3]) -> (Found, f64) {
    let (rgb, name, number) = nearest(b, c);
    (Found { brand: b, rgb, name, number }, perceptual_distance(c, rgb))
}

/// The `n` nearest threads to `c` in chart `b`, nearest first, with ΔE.
pub fn nearest_n(b: Brand, c: [u8; 3], n: usize) -> Vec<(Found, f64)> {
    zigzag::editor::threads::nearest_n(b, c, n)
        .into_iter()
        .map(|((rgb, name, number), de)| (Found { brand: b, rgb, name, number }, de))
        .collect()
}

/// The thread `c` is in other charts of My Charts: the nearest in each,
/// nearest first. Leaves out the chart `c` is a thread of.
pub fn matches(c: [u8; 3]) -> Vec<(Found, f64)> {
    type Memo = Option<(([u8; 3], u64), Vec<(Found, f64)>)>;
    let key = (c, Brand::shown_generation());
    thread_local! {
        // (Shown every frame the picker's open; worked out once a color.)
        static MEMO: std::cell::RefCell<Memo> = const { std::cell::RefCell::new(None) };
    }
    if let Some(v) = MEMO.with(|m| {
        m.borrow()
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    }) {
        return v;
    }
    let shown = Brand::shown();
    let own = shown.iter().copied().find(|&b| crate::threads::exact(b, c).is_some());
    let mut v: Vec<(Found, f64)> = shown
        .into_iter()
        .filter(|&b| Some(b) != own)
        .map(|b| nearest_in(b, c))
        .collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    MEMO.with(|m| *m.borrow_mut() = Some((key, v.clone())));
    v
}

/// A thread as a row: swatch, maker and number, name. Returns the row's
/// response (clickable).
pub(crate) fn thread_row(ui: &mut egui::Ui, t: &Found, show_brand: bool) -> egui::Response {
    thread_row_parts(
        ui,
        t.rgb,
        show_brand.then_some(t.brand.label()),
        t.number,
        t.name,
        &t.title(),
    )
}

pub(crate) fn thread_row_parts(
    ui: &mut egui::Ui,
    rgb: [u8; 3],
    brand: Option<&str>,
    number: Option<&str>,
    name: &str,
    a11y: &str,
) -> egui::Response {
    use crate::theme::space;
    let p = pal_ui(ui);
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_H), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 5.0, p.hover);
    }
    let sw = egui::Rect::from_min_size(
        egui::pos2(rect.left() + space::XS, rect.center().y - 9.0),
        Vec2::splat(18.0),
    );
    ui.painter().rect_filled(sw, 3.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    ui.painter().rect_stroke(
        sw,
        3.0,
        egui::Stroke::new(1.0, Color32::from_black_alpha(45)),
        egui::StrokeKind::Inside,
    );
    let x = sw.right() + space::S;
    let mut job = egui::text::LayoutJob::default();
    let body = egui::FontId::proportional(12.0);
    if let Some(brand) = brand.filter(|s| !s.is_empty()) {
        job.append(
            &format!("{brand} "),
            0.0,
            egui::TextFormat::simple(body.clone(), p.text),
        );
    }
    if let Some(k) = number.filter(|s| !s.is_empty()) {
        job.append(k, 0.0, egui::TextFormat::simple(crate::theme::semibold(12.0), p.text));
    }
    let top = ui.painter().layout_job(job);
    let clip = egui::Rect::from_min_max(egui::pos2(x, rect.top()), rect.max);
    let painter = ui.painter().with_clip_rect(clip);
    painter.galley(egui::pos2(x, rect.top() + 3.0), top, p.text);
    let name = if name.is_empty() { "—" } else { name };
    painter.text(
        egui::pos2(x, rect.bottom() - 3.0),
        egui::Align2::LEFT_BOTTOM,
        name,
        egui::FontId::proportional(11.0),
        p.secondary,
    );
    let title = a11y.to_string();
    resp.widget_info(move || egui::WidgetInfo::labeled(egui::Role::Button, true, title.clone()));
    resp
}

/// The Convert Threads window's state.
#[derive(Clone, Debug)]
pub struct ConvertDialog {
    /// The chart to convert to.
    pub to: Brand,
    /// Each design thread's choice among its nearest (0: the nearest).
    pub picks: Vec<([u8; 3], usize)>,
    /// Cached nearest choices for `(to, rgb)` so the dialog doesn't recompute
    /// CIEDE2000 across the whole target chart every frame.
    cache: std::collections::HashMap<(Brand, [u8; 3]), Vec<(Found, f64)>>,
}

/// A thread's row: two lines.
const ROW_H: f32 = 34.0;

/// How many of the nearest a design thread may be swapped for, to choose.
const CHOICES: usize = 5;

impl Studio {
    /// The picker's search: a field `width` wide, and the threads it finds
    /// on a layer of their own over the picker (darker, so it reads as
    /// one), not pushing it taller. Returns a picked thread's color.
    pub fn thread_search(&mut self, ui: &mut egui::Ui, hint: &str, width: f32) -> Option<[u8; 3]> {
        let p = pal_ui(ui);
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.palettes.query)
                .hint_text(hint)
                .margin(egui::Margin::symmetric(crate::palettes::FIELD_MARGIN as i8, 0))
                .desired_width(width - 2.0 * crate::palettes::FIELD_MARGIN)
                // (As tall as the icons' buttons beside it.)
                .min_size(Vec2::new(width, ui.spacing().interact_size.y))
                .align(egui::Align2::LEFT_CENTER),
        );
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, hint));
        if std::mem::take(&mut self.palettes.search_focus) {
            field.request_focus();
        }
        // (Escape clears what's typed, then puts the palette's chooser
        // back, before it closes the picker.)
        // (Shown only while searching: Escape is the search's, wherever the
        // keyboard is.)
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.palettes.query.is_empty() {
                self.palettes.searching = false;
            } else {
                self.palettes.query.clear();
                field.request_focus();
            }
        }
        self.palettes.search_rect = None;
        let q = self.palettes.query.trim().to_string();
        if q.is_empty() {
            return None;
        }
        let open = match self.palettes.source {
            crate::palettes::Source::Chart(b) => Open::Chart(b),
            crate::palettes::Source::Mine(i) => Open::Mine(
                self.palettes.mine.get(i).map_or(&[][..], |m| &m.colors[..]),
            ),
        };
        let Searched { threads: found, here } = search_in(&q, open, self.brand, 6);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut picked = None;
        let fill = if p.dark {
            Color32::from_gray(20)
        } else {
            Color32::from_gray(228)
        };
        let area = egui::Area::new(ui.make_persistent_id("thread-search-results"))
            .order(egui::Order::Tooltip)
            .fixed_pos(field.rect.left_bottom() + Vec2::new(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, p.separator))
                    .corner_radius(6.0)
                    .inner_margin(4.0)
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 4],
                        blur: 12,
                        spread: 0,
                        color: Color32::from_black_alpha(60),
                    })
                    .show(ui, |ui| {
                        ui.set_width(field.rect.width() - 8.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if found.is_empty() {
                            ui.add_space(4.0);
                            caption(ui, tr("No thread by that name or number."));
                            ui.add_space(4.0);
                        }
                        for (k, t) in found.iter().enumerate() {
                            // (The open palette's, then other charts'.)
                            if k == here && k > 0 {
                                ui.add_space(3.0);
                                ui.separator();
                                ui.add_space(3.0);
                            }
                            if thread_row(ui, t, true).clicked() || (enter && k == 0) {
                                picked = Some(t.rgb);
                            }
                        }
                    });
            });
        self.palettes.search_rect = Some(area.response.rect);
        // Found: the palette's chooser again.
        if picked.is_some() {
            self.palettes.query.clear();
            self.palettes.search_rect = None;
            self.palettes.searching = false;
        }
        picked
    }

    /// The thread's matches in other makers' charts, nearest first, in a
    /// section that folds away (a few rows tall, the rest scrolled to).
    /// Returns a clicked one's color.
    pub fn thread_matches(&mut self, ui: &mut egui::Ui, c: [u8; 3]) -> Option<[u8; 3]> {
        use crate::theme::space;
        let mut open = !self.palettes.matches_folded;
        crate::threads::disclosure(ui, tr("In Other Threads"), &mut open);
        self.palettes.matches_folded = !open;
        if !open {
            return None;
        }
        let all = matches(c);
        let mut picked = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("thread-matches")
            .max_height(ROW_H * 4.0)
            .auto_shrink([false, true])
            .show_rows(ui, ROW_H, all.len(), |ui, range| {
                for (t, _) in &all[range] {
                    if thread_row(ui, t, true).on_hover_text(tr("Use this thread")).clicked() {
                        picked = Some(t.rgb);
                    }
                }
            });
        ui.spacing_mut().item_spacing.y = space::S;
        picked
    }

    /// Threads panel › Convert Threads…: open the window.
    pub fn open_convert(&mut self) {
        let to = self.brand;
        self.layout.convert_dialog = Some(ConvertDialog {
            to,
            picks: self.design_threads().iter().map(|t| (t.0, 0)).collect(),
            cache: Default::default(),
        });
    }

    /// The Convert Threads window: every thread of the design, and what it
    /// becomes in the chart chosen; convert them all in one step.
    pub fn convert_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.layout.convert_dialog.take() else {
            return;
        };
        use crate::dialog;
        use crate::theme::space;
        let (mut ok, mut cancel, mut copy) = (false, false, false);
        // (The design's threads may change under it: follow them.)
        let threads: Vec<[u8; 3]> = self.design_threads().iter().map(|t| t.0).collect();
        d.picks.retain(|(c, _)| threads.contains(c));
        for c in &threads {
            if !d.picks.iter().any(|(k, _)| k == c) {
                d.picks.push((*c, 0));
            }
        }
        let from_brand = self.brand;
        let doc = &self.ed.doc;
        let id = egui::Id::unique("convert-threads");
        dialog::show_with(ctx, id, dialog::Place::Top, 16, |ui| {
            let p = pal_ui(ui);
            ui.set_width(430.0);
            dialog::heading(ui, tr("Convert Threads"));
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr("Convert to")).size(12.0).color(p.secondary));
                // (One chart in My Charts: that one, no menu.)
                let shown = Brand::shown();
                if !d.to.is_shown() {
                    let next = shown.first().copied().unwrap_or(d.to);
                    if next != d.to {
                        d.to = next;
                        for pick in &mut d.picks {
                            pick.1 = 0;
                        }
                    }
                }
                if shown.len() == 1 {
                    ui.label(d.to.chart_name());
                    return;
                }
                egui::ComboBox::from_id_salt("convert-to")
                    .selected_text(d.to.chart_name())
                    .width(ui.available_width())
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        for b in shown {
                            if ui.selectable_label(d.to == b, b.chart_name()).clicked() {
                                if d.to != b {
                                    d.to = b;
                                    for pick in &mut d.picks {
                                        pick.1 = 0;
                                    }
                                }
                            }
                        }
                    });
            });
            ui.add_space(space::XS);
            ui.spacing_mut().item_spacing.y = 0.0;
            // Ensure each design thread's choices are cached once for `d.to`.
            for &(c, _) in &d.picks {
                d.cache
                    .entry((d.to, c))
                    .or_insert_with(|| nearest_n(d.to, c, CHOICES));
            }
            let mut n = 0usize;
            egui::ScrollArea::vertical()
                .id_salt("convert-rows")
                .max_height(380.0)
                .show(ui, |ui| {
                    for (c, pick) in d.picks.iter_mut() {
                        let choices = &d.cache[&(d.to, *c)];
                        let Some((to, _)) = choices.get(*pick).or(choices.first()).cloned() else {
                            continue;
                        };
                        if to.rgb != *c {
                            n += 1;
                        }
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = space::XS;
                            let half = (ui.available_width() - 12.0 - 2.0 * space::XS) / 2.0;
                            ui.allocate_ui(Vec2::new(half, 34.0), |ui| {
                                ui.set_width(half);
                                if let Some(ft) = doc.file_thread(*c) {
                                    let title = self.thread_full_name(*c);
                                    let num = (!ft.number.is_empty()).then_some(ft.number.as_str());
                                    thread_row_parts(ui, *c, Some(ft.brand.as_str()), num, &ft.name, &title);
                                } else {
                                    let (fb, fname, fnum) = named(from_brand, *c);
                                    let from = Found { brand: fb, rgb: *c, name: fname, number: fnum };
                                    thread_row(ui, &from, true);
                                }
                            });
                            let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 34.0), Sense::hover());
                            crate::icons::paint(
                                ui.painter(),
                                egui::Rect::from_center_size(r.center(), Vec2::splat(9.0)),
                                crate::icons::Icon::ChevronRight,
                                p.tertiary,
                            );
                            ui.allocate_ui(Vec2::new(half, 34.0), |ui| {
                                ui.set_width(half);
                                // (Its maker is the one chosen above: the number has the room.)
                                let r = thread_row(ui, &to, false)
                                    .on_hover_text(tr("Choose another"));
                                egui::Popup::menu(&r).show(|ui| {
                                    ui.set_min_width(240.0);
                                    for (k, (t, _)) in choices.iter().enumerate() {
                                        if ui.selectable_label(k == *pick, label(t.name, t.number)).clicked() {
                                            *pick = k;
                                            ui.close();
                                        }
                                    }
                                });
                            });
                        });
                    }
                });
            ui.spacing_mut().item_spacing.y = space::S;
            dialog::buttons(ui, |ui| {
                ok = dialog::primary(
                    ui,
                    &trn!("Convert {n} Thread", "Convert {n} Threads", n = n),
                    n > 0,
                )
                .clicked();
                cancel = dialog::secondary(ui, tr("Cancel")).clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Escape));
                copy = dialog::secondary(ui, tr("Copy List"))
                    .on_hover_text(tr("The threads to get out, as text: to buy or check against your spools"))
                    .clicked();
            });
        });
        if copy || ok {
            let swaps: Vec<([u8; 3], Found)> = d
                .picks
                .iter()
                .filter_map(|(c, k)| {
                    let v = d.cache.get(&(d.to, *c))?;
                    v.get(*k).or(v.first()).map(|t| (*c, t.0.clone()))
                })
                .collect();
            if copy {
                let text: String = swaps
                    .iter()
                    .map(|(c, t)| format!("{} → {}\n", self.thread_full_name(*c), t.title()))
                    .collect();
                ctx.copy_text(text);
                self.ws.status = tr("Copied the list of threads.").into();
            }
            if ok {
                let changed = self.convert_threads(&swaps);
                self.set_thread_chart(d.to);
                self.ws.status = trn!(
                    "Converted {n} thread to {chart}.",
                    "Converted {n} threads to {chart}.",
                    n = changed,
                    chart = d.to.chart_name()
                );
            }
        }
        if !ok && !cancel {
            self.layout.convert_dialog = Some(d);
        }
    }

    /// Every object in thread `from` to thread `to`, for each swap: one
    /// undo step. Returns how many threads changed.
    pub fn convert_threads(&mut self, swaps: &[([u8; 3], Found)]) -> usize {
        let swaps: Vec<([u8; 3], [u8; 3])> = swaps
            .iter()
            .filter(|(c, t)| *c != t.rgb)
            .map(|(c, t)| (*c, t.rgb))
            .collect();
        if swaps.is_empty() {
            return 0;
        }
        let _ = self.structural(|doc| {
            for s in &mut doc.shapes {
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
    use zigzag::formats::thread_library;

    fn line(id: &str) -> Brand {
        Brand::from_id(id).unwrap()
    }

    #[test]
    fn a_thread_is_found_by_maker_and_number() {
        let f = search("madeira 1147", Brand::Brother, 6);
        assert!(!f.is_empty());
        assert!(f.iter().all(|t| t.brand.label().starts_with("Madeira") && t.number.is_some_and(|k| k == "1147")));
        // Leading zeros as printed or not.
        let a = search("isacord 700", Brand::Brother, 6);
        let b = search("Isacord 0700", Brand::Brother, 6);
        assert_eq!(a, b);
        assert_eq!(a[0].number, Some("0700"));
        // A line narrows it.
        let r = search("marathon rayon 1044", Brand::Brother, 6);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].brand, line("marathon-rayon"));
    }

    #[test]
    fn a_number_alone_finds_it_in_every_chart_the_one_in_use_first() {
        let m = line("marathon-rayon");
        let f = search("1001", m, 20);
        assert_eq!(f[0].brand, m);
        assert!(f.len() > 1);
    }

    /// The picker's search looks in the palette open in it first, not the
    /// design's chart: Enter picks what's in front.
    #[test]
    fn the_open_palette_comes_first() {
        let m = line("marathon-rayon");
        let isacord = line("isacord-polyester");
        // The design in Isacord, Marathon Rayon open: Rayon's 1044 first,
        // then the rest.
        let s = search_in("1044", Open::Chart(m), isacord, 20);
        assert_eq!(s.here, 1, "{s:?}");
        assert_eq!(s.threads[0].brand, m);
        assert!(s.threads.len() > 1);
        assert!(s.threads[1..].iter().all(|t| t.brand != m));
        // Another chart's thread is still found from Rayon.
        let s = search_in("madeira 1147", Open::Chart(m), isacord, 6);
        assert_eq!(s.here, 0);
        assert!(!s.threads.is_empty());
        // One of your palettes: its threads first, whichever chart.
        let (_, isa) = thread_library::by_id("isacord-polyester").unwrap();
        let t = isa.find("0010").unwrap();
        let mine = [[1, 2, 3], t.rgb];
        let s = search_in("0010", Open::Mine(&mine), Brand::Brother, 40);
        assert!(s.here >= 1, "{s:?}");
        assert_eq!(s.threads[0].rgb, t.rgb);
        assert!(s.threads.len() > s.here);
        // Even from a chart that isn't one of My Charts.
        crate::threads::set_shown(&[m]);
        let s = search_in("0010", Open::Mine(&mine), m, 40);
        assert!(s.threads[..s.here].iter().any(|f| f.brand == isacord), "{s:?}");
        assert!(s.threads[s.here..].iter().all(|f| f.brand == m), "{s:?}");
        crate::threads::set_shown(&[]);
        // Nothing found in it: no divider.
        let s = search_in("zzzz", Open::Chart(m), isacord, 6);
        assert_eq!(s, Searched::default());
    }

    #[test]
    fn a_thread_is_found_by_its_name() {
        let f = search("marathon pumpkin", Brand::Brother, 6);
        assert!(f.iter().any(|t| t.number == Some("1333")), "{f:?}");
        assert!(search("madeira", Brand::Brother, 6).is_empty(), "a maker alone lists nothing");
    }

    #[test]
    fn matches_leave_out_the_threads_own_chart_nearest_first() {
        let (_, rayon) = thread_library::by_id("marathon-rayon").unwrap();
        let t = rayon.find("1044").unwrap();
        let m = matches(t.rgb);
        assert!(m.iter().all(|(f, _)| f.brand != line("marathon-rayon")));
        assert!(m.windows(2).all(|w| w[0].1 <= w[1].1));
        assert_eq!(m.len(), Brand::all().len() - 1);
    }

    /// My Charts: search, matches and names keep to them; a maker named
    /// is still found (a bought design's thread sheet).
    #[test]
    fn my_charts_limit_search_matches_and_names() {
        let isacord = line("isacord-polyester");
        let rayon = line("marathon-rayon");
        // (0010 is a number in other charts too.)
        assert!(search("0010", Brand::Brother, 40).iter().any(|t| t.brand != isacord));
        crate::threads::set_shown(&[isacord]);
        let f = search("0010", isacord, 40);
        assert!(!f.is_empty() && f.iter().all(|t| t.brand == isacord), "{f:?}");
        let f = search("madeira 1147", isacord, 20);
        assert!(!f.is_empty() && f.iter().all(|t| t.brand != isacord), "{f:?}");
        // A Brother thread exactly, named from Isacord.
        let brother = chart(Brand::Brother)[5];
        assert_eq!(named(isacord, brother.0).0, isacord);
        // Two charts: the other one only.
        crate::threads::set_shown(&[isacord, rayon]);
        let t = thread_library::by_id("marathon-rayon").unwrap().1.find("1044").unwrap();
        let m = matches(t.rgb);
        assert_eq!(m.iter().map(|(f, _)| f.brand).collect::<Vec<_>>(), vec![isacord]);
        crate::threads::set_shown(&[]);
        assert_eq!(named(isacord, brother.0).0, Brand::Brother, "all charts: Brother's own");
        assert_eq!(matches(t.rgb).len(), Brand::all().len() - 1);
    }

    /// Settings › Threads: the chart in use is one of My Charts, the
    /// picker shows only them, and Convert has no menu with one.
    #[test]
    fn my_charts_in_the_app() {
        use eframe::egui::Vec2;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1100.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(4);
        let isacord = line("isacord-polyester");
        h.state_mut().prefs.thread_chart = Brand::Brother;
        h.state_mut().palettes.source = crate::palettes::Source::Chart(Brand::Janome);
        h.state_mut().set_my_charts(vec![isacord]);
        assert_eq!(h.state().brand, isacord);
        assert_eq!(h.state().palettes.source, crate::palettes::Source::Chart(isacord));
        // Choosing a chart that isn't one of them keeps the one in use.
        h.state_mut().set_thread_chart(Brand::Madeira);
        assert_eq!(h.state().brand, isacord);
        h.state_mut().open_convert();
        h.run_steps(3);
        assert!(h.query_by_label("Isacord Polyester").is_some());
        assert_eq!(h.state().layout.convert_dialog.as_ref().unwrap().to, isacord);
        h.state_mut().layout.convert_dialog = None;
        // Back to every chart: the one chosen.
        h.state_mut().set_my_charts(Vec::new());
        assert_eq!(h.state().brand, Brand::Madeira);
        // Kept as ids, a chart not known here left out.
        let v = serde_json::json!(["isacord-polyester", "nope", "isacord-polyester", "janome"]);
        assert_eq!(crate::threads::charts_from_json(&v), vec![isacord, Brand::Janome]);
        assert_eq!(crate::threads::charts_to_json(&[isacord]), serde_json::json!(["isacord-polyester"]));
    }

    #[test]
    fn a_search_result_is_picked_over_the_picker_and_leaves_it_open() {
        use eframe::egui::Vec2;
        use egui_kittest::Harness;
        use egui_kittest::kittest::{NodeT, Queryable};
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1100.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(4);
        h.state_mut().set_selection(&[0]);
        h.state_mut().open_picker(egui::pos2(64.0, 96.0), None);
        h.run_steps(3);
        // The search icon puts a field in the palette chooser's place.
        h.get_by_label("Find color").click();
        h.run_steps(2);
        assert!(h.state().palettes.searching);
        h.query_all_by_label("Find color")
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput)
            .unwrap()
            .type_text("marathon rayon 1044");
        h.run_steps(3);
        let want = search("marathon rayon 1044", Brand::Brother, 6)[0].clone();
        h.get_by_label(&want.title()).click();
        h.run_steps(3);
        assert_eq!(h.state().ed.doc.shapes[0].color, want.rgb);
        assert!(h.state().picker.is_some(), "still open");
        assert!(h.state().palettes.query.is_empty());
        assert!(!h.state().palettes.searching, "found: the chooser again");
        // Escape clears what's typed, then puts the chooser back, and
        // only then closes the picker.
        h.get_by_label("Find color").click();
        h.run_steps(2);
        h.query_all_by_label("Find color")
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput)
            .unwrap()
            .type_text("pumpkin");
        h.run_steps(2);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(h.state().palettes.query.is_empty() && h.state().palettes.searching);
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert!(!h.state().palettes.searching);
        assert!(h.state().picker.is_some(), "Escape left the search, not the picker");
    }

    #[test]
    fn the_palette_shows_swatches_until_switched_to_a_list() {
        use eframe::egui::Vec2;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1100.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(4);
        h.state_mut().set_selection(&[0]);
        h.state_mut().open_picker(egui::pos2(64.0, 96.0), None);
        h.run_steps(3);
        assert!(!h.state().palettes.as_list, "swatches by default");
        h.get_all_by_label("List").next().unwrap().click();
        h.run_steps(2);
        assert!(h.state().palettes.as_list);
        h.get_all_by_label("Swatches").next().unwrap().click();
        h.run_steps(2);
        assert!(!h.state().palettes.as_list);
    }

    #[test]
    fn convert_threads_swaps_every_thread_in_one_undo_step() {
        use eframe::egui::Vec2;
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/badge.svg"));
        let mut h = Harness::builder()
            .with_size(Vec2::new(1400.0, 1100.0))
            .build_ui_state(|ui, s: &mut Studio| s.frame(ui), Studio::with_file(Some(path), None));
        h.run_steps(4);
        let to = line("marathon-polyester");
        h.state_mut().open_convert();
        h.state_mut().layout.convert_dialog.as_mut().unwrap().to = to;
        h.run_steps(2);
        let n = h.state().design_threads().len();
        assert!(n > 1);
        h.get_by_label(&format!("Convert {n} Threads")).click();
        h.run_steps(3);
        assert!(h.state().layout.convert_dialog.is_none());
        let threads = h.state().design_threads();
        assert!(threads.iter().all(|t| crate::threads::exact(to, t.0).is_some()), "every thread is Marathon Polyester now");
        assert_eq!(h.state().brand, to, "and named in it");
        assert_eq!(h.state().ed.undo.len(), 1);
    }

    #[test]
    fn short_color_prefixes_match_thread_names_while_exact_makers_stay_empty() {
        for prefix in ["br", "co", "ma", "ro", "si"] {
            let found = search(prefix, Brand::Brother, 8);
            assert!(!found.is_empty(), "prefix {prefix:?} should find matching thread names");
            assert!(
                found.iter().all(|f| f.name.to_lowercase().contains(prefix)),
                "prefix {prefix:?} matched unexpected thread: {found:?}"
            );
        }
        assert!(search("madeira", Brand::Brother, 8).is_empty());
        assert!(search("brother", Brand::Brother, 8).is_empty());
    }
}
